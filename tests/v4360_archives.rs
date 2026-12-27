//! Opt-in offline tests. Preload the verified archives in an isolated profile.
//! Use copies of this test runner as PE fixtures. No plugin or game is executed.
#![cfg(windows)]
use anyhow::{Context, Result, ensure};
use rtx_fg_manager::{
    anr, cleanup, cloud, core, delta, mfg_plugin, optiscaler_nr, presets, recommendation_presets,
    recommendations::{self, GameIdentity, PatchPlan, Recipe},
    rtxmfg, rtxmfg_upgrade,
    runtime_files::opti_accel,
    scanner::Game,
    transfer,
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

const QA: &str = "RTXFG_OFFLINE_ARCHIVE_TESTS";
fn isolated() -> Result<()> {
    ensure!(
        std::env::var_os(QA).is_some_and(|path| Path::new(&path)
            == Path::new(&std::env::var_os("LOCALAPPDATA").unwrap_or_default())
            && Path::new(&path).is_absolute()),
        "Set {QA} and LOCALAPPDATA to the same isolated fixture directory"
    );
    Ok(())
}

fn fixture(scheme: &str) -> Result<(tempfile::TempDir, core::DeploymentTarget)> {
    let temp = tempfile::tempdir()?;
    let exe = if matches!(scheme, cloud::DELTA_SCHEME | cloud::DELTA_041_SCHEME) {
        temp.path()
            .join("DeltaForce/Binaries/Win64")
            .join(delta::GAME)
    } else {
        temp.path().join("GraphicsFixture.exe")
    };
    fs::create_dir_all(exe.parent().unwrap())?;
    fs::copy(std::env::current_exe()?, &exe)?;
    let target = core::DeploymentTarget::for_game(&exe);
    fs::write(target.directory.join("player.txt"), b"player")?;
    Ok((temp, target))
}

fn deploy(c: &cloud::Catalog, t: &core::DeploymentTarget, scheme: &str, entry: &str) -> Result<()> {
    deploy_with_extra(c, t, scheme, entry, None)
}

fn deploy_with_extra(
    c: &cloud::Catalog,
    t: &core::DeploymentTarget,
    scheme: &str,
    entry: &str,
    extra: Option<rtxmfg::supplement::Plan>,
) -> Result<()> {
    let mut pkg = cloud::prepare_for_host(
        c,
        scheme,
        1,
        &[entry.to_string()],
        rtx_fg_manager::mfg_nightly::HostPlan::for_targets(
            scheme,
            c.selected(scheme).release(),
            &[entry.to_string()],
            std::slice::from_ref(t),
        )?,
        &AtomicBool::new(false),
        |p| {
            assert_ne!(
                p.transfer.phase,
                transfer::Phase::Downloading,
                "fixture cache incomplete"
            )
        },
    )?;
    let context = presets::Context::new(scheme, &pkg.policy, &t.game_exe);
    let release = pkg.upstream_version.as_deref().unwrap_or(&pkg.version);
    assert_eq!(release, c.selected(scheme).release());
    if let Some(plan) = extra {
        let files = plan.prepare(
            t,
            release,
            entry == mfg_plugin::ENTRY,
            true,
            &AtomicBool::new(false),
            &mut |p| assert_ne!(p.phase, transfer::Phase::Downloading),
        )?;
        files.append_to(&mut pkg.files, &AtomicBool::new(false))?;
    }
    core::deploy_prepared_context_at_with_overrides(
        t,
        &pkg.backend,
        &[entry.into()],
        None,
        pkg.files,
        Some(&pkg.version),
        Some(&context),
        Some(&presets::Values::new()),
        pkg.upstream_version.as_deref(),
    )?;
    let status = core::status_at(t);
    ensure!(
        status.starts_with("已部署") && status.contains(release),
        "status: {status} for {scheme} {release}"
    );
    assert!(t.directory.join(entry).is_file());
    Ok(())
}

fn clean(t: &core::DeploymentTarget, additional: usize) -> Result<()> {
    ensure!(cleanup::clean_outcome_at(t)?.complete, "incomplete cleanup");
    assert!(core::record(&t.directory)?.is_none());
    assert_eq!(fs::read(t.directory.join("player.txt"))?, b"player");
    let left = fs::read_dir(&t.directory)?
        .map(|f| f.map(|f| f.path()))
        .collect::<std::io::Result<Vec<PathBuf>>>()?;
    ensure!(left.len() == additional + 2, "unexpected files: {left:?}");
    Ok(())
}

fn menu_digest(version: &str) -> Result<String> {
    let manifest = match version {
        "1.7.3" => include_str!("../rust/assets/mfg-optiscaler-menu.json"),
        "1.8.0" => include_str!("../rust/assets/mfg-optiscaler-menu-180.json"),
        "1.8.1" => include_str!("../rust/assets/mfg-optiscaler-menu-181.json"),
        "1.8.2" => {
            return Ok(cloud::bundled()
                .selected(rtxmfg_upgrade::SCHEME)
                .files
                .iter()
                .find(|a| a.name == rtx_fg_manager::mfg_host::PAYLOAD)
                .context("missing bilingual host")?
                .sha256
                .clone());
        }
        _ => anyhow::bail!("no paired host"),
    };
    let package: cloud::Package = serde_json::from_str(manifest)?;
    assert_eq!(package.files.len(), 1);
    Ok(package.files[0].sha256.clone())
}

#[test]
#[ignore = "requires signed bilingual hosts and matching MFG archives"]
fn signed_mfg_menu_versions_and_language() -> Result<()> {
    isolated()?;
    let id = rtxmfg_upgrade::SCHEME;
    let c = cloud::bundled();
    for version in ["1.7.3", "1.8.0", "1.8.1", "1.8.2"] {
        let catalog = c.for_release(id, version);
        let (_temp, mut t) = fixture(id)?;
        t.mfg_host_entry = "dbghelp.dll";
        let ini = t.directory.join(if version == "1.7.3" {
            rtxmfg::UI_CONFIG
        } else {
            rtxmfg::MOD_UI_CONFIG
        });
        for language in ["zh-CN", "en"] {
            t.mfg_menu_language = Some(language);
            deploy(&catalog, &t, id, mfg_plugin::ENTRY)?;
            assert_eq!(
                core::digest(&t.directory.join("dbghelp.dll"))?,
                menu_digest(version)?
            );
            assert!(fs::read_to_string(&ini)?.contains(&format!("Language={language}")));
        }
        let cfg = t.directory.join("OptiScaler.ini");
        let player_ini = fs::read(&cfg)?;
        let kept =
            rtx_fg_manager::diagnostics::edit_ini(&player_ini, "FrameGen", "FGOutput", "XeFG")?;
        let kept = rtx_fg_manager::diagnostics::edit_ini(&kept, "XeFG", "InterpolationCount", "3")?;
        fs::write(&cfg, &kept)?;
        let (_, observed) = presets::inspect_at(&t, &catalog)?.context("no preset")?;
        assert_eq!(observed["rtx_asi_output"], "XeFG");
        assert_eq!(observed["rtx_asi_xefg"], "3");
        assert_eq!(observed["rtx_asi_language"], "en");
        assert_eq!(
            observed.contains_key("rtx_asi_scene_mode"),
            version != "1.7.3"
        );
        clean(&t, 0)?;
        assert!(deploy(&catalog, &t, id, "dbghelp.dll").is_err());
        assert!(!t.directory.join("dbghelp.dll").exists());
    }
    Ok(())
}

#[test]
#[ignore = "requires signed MFG, RenoDX runtime caches and an RTX workstation"]
fn signed_mfg_extras_are_optional_separate_and_reversible() -> Result<()> {
    use rtxmfg::supplement::{Plan, Status, inspect};
    isolated()?;
    let id = rtxmfg_upgrade::SCHEME;
    let baseline = cloud::bundled();
    for version in ["1.8.0", "1.8.1"] {
        let c = baseline.for_release(id, version);
        for plan in [Plan::WithSuperResolution, Plan::FrameGeneration] {
            let entry = mfg_plugin::ENTRY;
            let (_temp, mut t) = fixture(id)?;
            t.mfg_host_entry = "dbghelp.dll";
            let dir = &t.directory;
            let sr = dir.join("nvngx_dlss.dll");
            let has_sr = plan == Plan::FrameGeneration;
            if has_sr {
                fs::write(&sr, b"original game SR")?;
            }
            assert_eq!(inspect(&t, version, true)?, Status::Offer(plan));
            eprintln!("MFG {version} {plan:?}");
            let folder = dir.join(rtxmfg::supplement::FOLDER);
            let ini = dir.join(rtxmfg::MOD_UI_CONFIG);
            deploy_with_extra(&c, &t, id, entry, Some(plan))?;
            let ui = fs::read_to_string(&ini)?;
            assert!(ui.contains(&format!("StreamlinePath={}", rtxmfg::supplement::FOLDER)));
            assert!(ui.contains("Enabled=1"));
            assert_eq!(ui.contains("DriverFiles=0"), !has_sr);
            assert_eq!(inspect(&t, version, true)?, Status::Installed);
            assert_eq!(fs::read_dir(&folder)?.count(), if has_sr { 7 } else { 10 });
            assert!(folder.join("sl.dlss_g.dll").exists());
            assert!(folder.join("nvngx_dlssg.dll").exists());
            assert!(!dir.join("sl.interposer.dll").exists());
            assert!(!dir.join(rtxmfg::INTERPOSER).exists());
            assert_eq!(folder.join("nvngx_dlss.dll").exists(), !has_sr);
            assert_ne!(
                core::digest(&folder.join("sl.interposer.dll"))?,
                rtxmfg::INTERPOSER_HASH
            );
            assert_eq!(
                core::digest(&dir.join(rtxmfg::PLUGIN_INTERPOSER))? == rtxmfg::INTERPOSER_HASH,
                !has_sr
            );
            assert!(!dir.join("MFGUnlock-Streamline").exists());
            deploy(&c, &t, id, entry)?;
            assert!(folder.join("sl.dlss_g.dll").is_file());
            clean(&t, usize::from(has_sr))?;
            assert!(!folder.exists());
            if has_sr {
                assert_eq!(fs::read(&sr)?, b"original game SR");
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires signed MFG 1.8.1 + host and a local RTX workstation"]
fn signed_mfg_manual_menu_saves_survive_reapply_and_restore() -> Result<()> {
    use rtx_fg_manager::{
        diagnostics::{edit_ini, ini_value},
        rtxmfg::supplement::{Plan, Status},
    };
    isolated()?;
    let id = rtxmfg_upgrade::SCHEME;
    let base = cloud::bundled();
    let catalog = base.for_release(id, "1.8.1");
    let (_temp, mut t) = fixture(id)?;
    t.mfg_host_entry = "dbghelp.dll";
    let cfg = t.directory.join("OptiScaler.ini");
    let prior=b"\xef\xbb\xbf[Plugins]\r\nLoadAsiPlugins=false\r\n[FrameGen]\r\nFGInput=auto\r\nFGOutput=auto\r\nFGNvngxReplacement=auto\r\n[Menu]\r\nScale=1.0\r\n";
    fs::write(&cfg, prior)?;
    let ui = t.directory.join(rtxmfg::MOD_UI_CONFIG);
    let json = t.directory.join(rtxmfg::MOD_CONFIG);
    deploy_with_extra(
        &catalog,
        &t,
        id,
        mfg_plugin::ENTRY,
        Some(Plan::WithSuperResolution),
    )?;
    let mut host = fs::read(&cfg)?;
    for (s, k, v) in [
        ("FrameGen", "FGOutput", "XeFG"),
        ("XeFG", "InterpolationCount", "3"),
        ("Menu", "Scale", "1.40"),
        ("NewExtension", "FutureKey", "keep-me"),
    ] {
        host = edit_ini(&host, s, k, v)?;
    }
    fs::write(&cfg, &host)?;
    let mut menu = fs::read(&ui)?;
    for (s, k, v) in [
        ("Overlay", "Language", "en"),
        ("SceneFeed", "OptiDlssMode", "quality"),
        ("SceneFeed", "Enabled", "0"),
        ("Keybinds", "Unknown", "70"),
    ] {
        menu = edit_ini(&menu, s, k, v)?;
    }
    fs::write(&ui, &menu)?;
    let mut value: serde_json::Value = serde_json::from_slice(&fs::read(&json)?)?;
    value["playerCustom"] = serde_json::json!("untouched");
    value["followGame"] = serde_json::json!(false);
    value["mode"] = serde_json::json!("fixed");
    value["multiplier"] = serde_json::json!(4);
    let original = serde_json::to_vec_pretty(&value)?;
    fs::write(&json, &original)?;
    assert_eq!(
        rtxmfg::supplement::inspect(&t, "1.8.1", true)?,
        Status::Installed
    );
    deploy(&catalog, &t, id, mfg_plugin::ENTRY)?;
    assert_eq!(fs::read(&json)?, original);
    assert_eq!(fs::read(&cfg)?, host);
    assert_eq!(fs::read(&ui)?, menu);
    let (_, actual) = presets::inspect_at(&t, &catalog)?.context("read ASI menu")?;
    assert_eq!(actual["rtx_asi_language"], "en");
    assert_eq!(actual["rtx_mode"], "4");
    assert_eq!(actual["rtx_asi_xefg"], "3");
    let context = presets::Context::new(id, &catalog.scheme_policies[id], &t.game_exe);
    let edits = presets::Values::from([
        ("rtx_mode".into(), "5".into()),
        ("rtx_asi_scene_mode".into(), "balanced".into()),
        ("rtx_asi_xefg".into(), "5".into()),
    ]);
    core::apply_parameters_at(&t, &context, &edits)?;
    assert_eq!(
        fs::read(&cfg)?,
        edit_ini(&host, "XeFG", "InterpolationCount", "5")?
    );
    assert_eq!(
        fs::read(&ui)?,
        edit_ini(&menu, "SceneFeed", "OptiDlssMode", "balanced")?
    );
    value["multiplier"] = serde_json::json!(5);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&fs::read(&json)?)?,
        value
    );
    // Simulate losing power after JSON and menu writes, before OptiScaler.ini.
    // Never roll back even the first file if the game has rewritten another one.
    {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        use rtx_fg_manager::rtxmfg_settings::recover_locked;
        let journal = t.directory.join(core::OWN).join("mfg-settings.json");
        let inputs = [
            (rtxmfg::CONFIG, &json, &original),
            (rtxmfg::UI_CONFIG, &ui, &menu),
            ("OptiScaler.ini", &cfg, &host),
        ];
        let mut changes = Vec::new();
        for (name, path, before) in inputs {
            changes.push(serde_json::json!({
                "name": name, "before": STANDARD.encode(before),
                "after": STANDARD.encode(fs::read(path)?),
            }));
        }
        fs::write(
            &journal,
            serde_json::to_vec(&serde_json::json!({
                "schema": 1, "exe": t.game_exe, "directory": t.directory, "edits": changes,
            }))?,
        )?;
        let after_json = fs::read(&json)?;
        let after_ui = fs::read(&ui)?;
        fs::write(&cfg, &host)?;
        let changed = edit_ini(&after_ui, "Keybinds", "Unknown", "71")?;
        fs::write(&ui, &changed)?;
        assert!(recover_locked(&t).is_err());
        assert!(journal.exists());
        assert_eq!(fs::read(&json)?, after_json);
        assert_eq!(fs::read(&ui)?, changed);
        fs::write(&ui, &after_ui)?;
        recover_locked(&t)?;
        assert!(!journal.exists());
        for (_, path, before) in inputs {
            assert_eq!(&fs::read(path)?, before);
        }
        core::apply_parameters_at(&t, &context, &edits)?;
        assert_eq!(fs::read(&json)?, after_json);
        assert_eq!(fs::read(&ui)?, after_ui);
        assert_eq!(
            fs::read(&cfg)?,
            edit_ini(&host, "XeFG", "InterpolationCount", "5")?
        );
    }
    let path = t
        .directory
        .join(rtxmfg::supplement::FOLDER)
        .join("RTXFG-Streamline-LICENSE.txt");
    let license = fs::read(&path)?;
    fs::write(&path, b"player file")?;
    let cleaned = cleanup::clean_outcome_at(&t)?;
    assert!(!cleaned.complete);
    assert_eq!(fs::read(&path)?, b"player file");
    fs::write(&path, license)?;
    clean(&t, 1)?;
    let restored_bytes = fs::read(&cfg)?;
    assert!(restored_bytes.starts_with(b"\xef\xbb\xbf[Plugins]\r\nLoadAsiPlugins=false\r\n"));
    let (final_ini, _) = rtx_fg_manager::diagnostics::decode_ini(&restored_bytes)?;
    for (s, k, v) in [
        ("FrameGen", "FGInput", "auto"),
        ("FrameGen", "FGOutput", "XeFG"),
        ("XeFG", "InterpolationCount", "5"),
        ("Plugins", "LoadAsiPlugins", "false"),
        ("Menu", "Scale", "1.40"),
        ("NewExtension", "FutureKey", "keep-me"),
    ] {
        assert_eq!(ini_value(&final_ini, s, k)?.as_deref(), Some(v));
    }
    Ok(())
}

#[test]
#[ignore = "requires the signed runtime caches and an RTX workstation"]
fn signed_mfg_plan_rechecks_native_input_and_foreign_components() -> Result<()> {
    use rtxmfg::supplement::{Plan, Status, inspect};
    isolated()?;
    let id = rtxmfg_upgrade::SCHEME;
    let (_temp, t) = fixture(id)?;
    let plan = Plan::WithSuperResolution;
    assert_eq!(inspect(&t, "1.8.1", false)?, Status::Unsupported);
    assert_eq!(inspect(&t, "1.8.1", true)?, Status::Offer(plan));
    let try_prepare = || {
        plan.prepare(
            &t,
            "1.8.1",
            true,
            true,
            &AtomicBool::new(false),
            &mut |_| panic!("should reject before downloads"),
        )
    };
    let private = t.directory.join(rtxmfg::supplement::FOLDER);
    fs::create_dir_all(&private)?;
    fs::write(private.join("user.txt"), "external")?;
    assert_eq!(inspect(&t, "1.8.1", true)?, Status::External);
    assert!(try_prepare().is_err());
    assert_eq!(fs::read_to_string(private.join("user.txt"))?, "external");
    fs::write(t.directory.join("sl.dlss_g.dll"), "native")?;
    assert_eq!(inspect(&t, "1.8.1", true)?, Status::Native);
    assert!(try_prepare().is_err());
    assert!(core::record(&t.directory)?.is_none());
    Ok(())
}

#[test]
#[ignore = "requires the signed MFG, OptiScaler and Streamline caches and an RTX workstation"]
fn signed_mfg_verified_manual_files_are_never_shared_or_owned() -> Result<()> {
    use rtxmfg::supplement::{FOLDER, Plan, Status, inspect};
    isolated()?;
    let c = cloud::bundled();
    let id = rtxmfg_upgrade::SCHEME;
    let version = "1.8.1";
    let (_seed, blank) = fixture(id)?;
    let cancel = AtomicBool::new(false);
    let mut files = std::collections::BTreeMap::new();
    Plan::WithSuperResolution
        .prepare(&blank, version, true, true, &cancel, &mut |p| {
            assert_ne!(p.phase, transfer::Phase::Downloading)
        })?
        .append_to(&mut files, &cancel)?;
    for folder in [
        FOLDER,
        "OptiScaler/MFGUnlock-Streamline",
        "MFGUnlock-Streamline",
    ] {
        let (_tmp, mut target) = fixture(id)?;
        target.mfg_host_entry = "dbghelp.dll";
        let manual = target.directory.join(folder);
        fs::create_dir_all(&manual)?;
        for (name, bytes) in &files {
            if name.ends_with(".dll") {
                fs::write(manual.join(Path::new(name).file_name().unwrap()), bytes)?;
            }
        }
        let dll = manual.join("sl.interposer.dll");
        let mut bytes = fs::read(&dll)?;
        bytes[0] ^= 1;
        fs::write(&dll, &bytes)?;
        assert_eq!(inspect(&target, version, true)?, Status::External);
        bytes[0] ^= 1;
        fs::write(&dll, &bytes)?;
        assert_eq!(inspect(&target, version, true)?, Status::Installed);
        deploy(&c.for_release(id, version), &target, id, mfg_plugin::ENTRY)?;
        let ui = target.directory.join(rtxmfg::MOD_UI_CONFIG);
        assert!(fs::read_to_string(&ui)?.contains(&format!("StreamlinePath={folder}")));
        let record = core::record(&target.directory)?.unwrap();
        assert!(
            !record
                .hashes
                .keys()
                .any(|n| n.contains("MFGUnlock-Streamline"))
        );
        let card = share(&c, &target)?;
        assert!(!card.mfg_asi.as_ref().unwrap().supplement);
        assert!(!serde_json::to_string(&card)?.contains("MFGUnlock-Streamline"));
        let contents = fs::read(&ui)?;
        let edited = rtx_fg_manager::diagnostics::edit_ini(
            &contents,
            "SceneFeed",
            "StreamlinePath",
            "custom-runtime",
        )?;
        fs::write(&ui, &edited)?;
        assert!(!share(&c, &target)?.mfg_asi.as_ref().unwrap().supplement);
        fs::write(&ui, contents)?;
        clean(&target, 1)?;
        for (name, bytes) in &files {
            if name.ends_with(".dll") {
                assert_eq!(
                    &fs::read(manual.join(Path::new(name).file_name().unwrap()))?,
                    bytes
                );
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires the signed bilingual and 4.3.63 MFG 1.8.1 host in a dedicated profile"]
fn signed_mfg_refreshes_only_its_own_english_host() -> Result<()> {
    isolated()?;
    let id = rtxmfg_upgrade::SCHEME;
    let bundled = cloud::bundled();
    let c = bundled.for_release(id, "1.8.1");
    let p = c.selected(id);
    let archive = rtx_fg_manager::assets::cache_root()?
        .join("cloud")
        .join(format!("{}.zip", p.sha256));
    let old_host = cloud::unpack(p, &fs::read(archive)?)?
        .remove("OptiScaler.dll")
        .context("original host")?;
    let (_temp, mut t) = fixture(id)?;
    t.mfg_menu_language = Some("zh-CN");
    t.mfg_host_entry = "dbghelp.dll";
    let dir = &t.directory;
    let entry = mfg_plugin::ENTRY;
    let mut pkg = cloud::prepare_for_host(
        &c,
        id,
        1,
        &[entry.into()],
        true,
        &AtomicBool::new(false),
        |p| assert_ne!(p.transfer.phase, transfer::Phase::Downloading),
    )?;
    let current = pkg
        .files
        .insert("OptiScaler.dll".into(), old_host.clone())
        .context("current host")?;
    let context = presets::Context::new(id, &pkg.policy, &t.game_exe);
    core::deploy_prepared_context_at_with_overrides(
        &t,
        &pkg.backend,
        &[entry.into()],
        None,
        pkg.files,
        Some(&pkg.version),
        Some(&context),
        Some(&presets::Values::new()),
        pkg.upstream_version.as_deref(),
    )?;
    let host = dir.join("dbghelp.dll");
    assert_eq!(core::digest(&host)?, core::hash(&old_host));
    let asi = core::digest(&dir.join(entry))?;
    let ini = dir.join("OptiScaler.ini");
    let mut settings = fs::read(&ini)?;
    settings.extend_from_slice(b"\r\n[Player]\r\nKeep=1\r\n");
    fs::write(&ini, &settings)?;
    deploy(&c, &t, id, entry)?;
    assert_eq!(core::digest(&host)?, core::hash(&current));
    assert_eq!(fs::read(&ini)?, settings);
    assert_eq!(core::digest(&dir.join(entry))?, asi);
    clean(&t, 0)?;
    Ok(())
}

#[test]
#[ignore = "requires MFG 1.8.1 and runtime ZIPs on an RTX workstation"]
fn signed_mfg_add_extras_later_without_reinstall() -> Result<()> {
    use rtxmfg::supplement::Plan;
    isolated()?;
    let id = rtxmfg_upgrade::SCHEME;
    let baseline = cloud::bundled();
    let c = baseline.for_release(id, "1.8.1");
    {
        let entry = mfg_plugin::ENTRY;
        let plan = Plan::WithSuperResolution;
        let (_temp, t) = fixture(id)?;
        let dir = &t.directory;
        deploy(&c, &t, id, entry)?;
        assert!(
            !dir.join(rtxmfg::supplement::FOLDER)
                .join("nvngx_dlss.dll")
                .exists()
        );
        let hash = core::digest(&dir.join(entry))?;
        let ini = dir.join(rtxmfg::MOD_UI_CONFIG);
        let text = fs::read_to_string(&ini)?;
        fs::write(&ini, format!("{text}\n[Test]\nCustom=1\n"))?;
        deploy_with_extra(&c, &t, id, entry, Some(plan))?;
        assert!(
            dir.join(rtxmfg::supplement::FOLDER)
                .join("nvngx_dlss.dll")
                .is_file()
        );
        assert_eq!(core::digest(&dir.join(entry))?, hash);
        let text = fs::read_to_string(&ini)?;
        assert!(text.contains("Custom=1") && text.contains("StreamlinePath="));
        assert!(!dir.join("RTXMFG-Streamline").exists());
        clean(&t, 0)?;
    }
    Ok(())
}

fn game(t: &core::DeploymentTarget) -> Game {
    Game {
        exe: t.game_exe.to_string_lossy().into_owned(),
        title: "Fixture".into(),
        ..Default::default()
    }
}

fn share(c: &cloud::Catalog, t: &core::DeploymentTarget) -> Result<Recipe> {
    recommendations::installed_recipe(
        &game(t),
        GameIdentity::new("steam:292030".into(), "The Witcher 3".into())?,
        c,
        "RTX 3060".into(),
        String::new(),
    )
}

fn round_trip_card(json: &str) -> Result<Recipe> {
    if std::env::var("RTXFG_TEST_SHARE_API").as_deref() == Ok("1") {
        use std::{
            io::Write,
            process::{Command, Stdio},
        };
        let mut node = Command::new("node")
            .args([
                "--disable-warning=ExperimentalWarning",
                "recommendations/tests/mfg-asi-roundtrip.mjs",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        node.stdin
            .take()
            .context("local test API")?
            .write_all(json.as_bytes())?;
        let output = node.wait_with_output()?;
        ensure!(output.status.success(), "local API round trip failed");
        eprintln!("Verified ASI share through the in-memory recommendation service");
        Ok(serde_json::from_slice(&output.stdout)?)
    } else {
        Ok(serde_json::from_str(json)?)
    }
}

#[test]
#[ignore = "requires signed 1.8.2 host, SR and Streamline packages in an isolated profile"]
fn signed_mfg_182_sr_pairs_and_game_menu_round_trip() -> Result<()> {
    use rtx_fg_manager::{
        diagnostics::{edit_ini, ini_value},
        recommendation_presets::Action,
    };
    isolated()?;
    let catalog = cloud::bundled();
    let id = rtxmfg_upgrade::SCHEME;
    let c = catalog.for_release(id, "1.8.2");
    let (_a, mut author) = fixture(id)?;
    author.mfg_host_entry = "dbghelp.dll";
    author.mfg_menu_language = Some("zh-CN");
    deploy(&c, &author, id, mfg_plugin::ENTRY)?;
    let cfg = author.directory.join("OptiScaler.ini");
    let sr = "OptiScaler/streamline/nvngx_dlss.dll";
    let plugin = "OptiScaler/streamline/sl.dlss.dll";
    let lic = "OptiScaler/streamline/NVIDIA-LICENSE.txt";
    let mut ini = fs::read(&cfg)?;
    let configured = ini_value(
        &String::from_utf8(ini.clone())?,
        "Libraries",
        "NvngxDlssPath",
    )?;
    assert_eq!(configured.as_deref(), Some(sr));
    for (key, value) in [
        ("LiveSwitching", "false"),
        ("Overlap", "AfterCapture"),
        ("OverlapMaxFrames", "4"),
    ] {
        ini = edit_ini(&ini, "FrameGen", key, value)?;
    }
    fs::write(&cfg, ini)?;
    let json = author.directory.join(rtxmfg::MOD_CONFIG);
    let mut content: serde_json::Value = serde_json::from_slice(&fs::read(&json)?)?;
    for (key, n) in [
        ("dlssQuality", 7),
        ("dlssDynamicLow", 42),
        ("dlssDynamicHigh", 81),
    ] {
        content[key] = serde_json::json!(n);
    }
    fs::write(json, serde_json::to_vec(&content)?)?;
    let mut card = share(&c, &author)?;
    card.notes = "[**先开启抗锯齿**](#fg-blue)".into();
    let card = round_trip_card(&serde_json::to_string(&card)?)?;
    assert_eq!(card.notes, "[**先开启抗锯齿**](#fg-blue)");
    let host = card.mfg_asi.as_ref().context("ASI metadata")?;
    assert_eq!(host.host, "dbghelp.dll");
    assert!(!host.supplement);
    let expected = [
        ("rtx_asi_live", "false"),
        ("rtx_asi_overlap", "aftercapture"),
        ("rtx_asi_overlap_max", "4"),
        ("rtx_dlss_quality", "7"),
        ("rtx_dlss_low", "42"),
        ("rtx_dlss_high", "81"),
    ];
    let values = &card.presets.as_ref().context("share presets")?.values;
    for (key, value) in expected {
        assert_eq!(values[key], value);
    }
    assert!(!values.contains_key("rtx_feed_quality"));
    let older = PatchPlan::select(&card, &cloud::bundled(), id, "1.8.1", &author.game_exe)?;
    assert!(
        older.recipe.presets.is_none()
            || !older
                .recipe
                .presets
                .unwrap()
                .values
                .keys()
                .any(|k| rtxmfg::is_182_key(k))
    );
    for (native_model, native_plugin) in
        [(false, false), (true, false), (false, true), (true, true)]
    {
        eprintln!("MFG 1.8.2 ASI replay native model={native_model} plugin={native_plugin}");
        let (_b, t) = fixture(id)?;
        let dir = &t.directory;
        let native_files = [
            ("nvngx_dlss.dll", native_model),
            ("sl.dlss.dll", native_plugin),
        ];
        for (file, exists) in native_files {
            if exists {
                fs::write(dir.join(file), file)?;
            }
        }
        let mut recipient = game(&t);
        recipient
            .extra
            .insert("mfg_menu_language".into(), serde_json::json!("en"));
        recommendation_presets::execute(
            &recipient,
            &c,
            &card,
            Action::Selected {
                patch: true,
                parameters: true,
                runtimes: true,
            },
            1,
            &AtomicBool::new(false),
            |p| assert_ne!(p.transfer.phase, transfer::Phase::Downloading),
        )?;
        assert!(!dir.join(rtxmfg::supplement::FOLDER).exists());
        assert_eq!(
            core::digest(&dir.join("dbghelp.dll"))?,
            menu_digest("1.8.2")?
        );
        for (path, needed) in [
            (sr, !native_model),
            (plugin, !native_plugin),
            (lic, !native_model),
        ] {
            assert_eq!(dir.join(path).exists(), needed, "{path}");
            if needed {
                assert_eq!(
                    core::digest(&dir.join(path))?,
                    core::digest(&author.directory.join(path))?
                );
            }
        }
        let text = fs::read_to_string(dir.join("OptiScaler.ini"))?;
        assert_eq!(
            ini_value(&text, "Libraries", "NvngxDlssPath")?.as_deref() == Some(sr),
            !native_model
        );
        let (_, actual) = presets::inspect_at(&t, &c)?.context("no ASI preset")?;
        assert_eq!(actual["rtx_asi_language"], "en");
        for (key, value) in expected {
            assert_eq!(actual[key], value);
        }
        clean(&t, usize::from(native_model) + usize::from(native_plugin))?;
        for (file, exists) in native_files {
            if exists {
                assert_eq!(fs::read(dir.join(file))?, file.as_bytes());
            }
        }
    }
    let (_b, mut t) = fixture(id)?;
    t.mfg_host_entry = "dbghelp.dll";
    fs::create_dir_all(t.directory.join("OptiScaler/streamline"))?;
    let borrowed = t.directory.join(sr);
    fs::write(&borrowed, b"player SR")?;
    assert!(deploy(&c, &t, id, mfg_plugin::ENTRY).is_err());
    assert_eq!(fs::read(&borrowed)?, b"player SR");
    assert!(!t.directory.join("dbghelp.dll").exists());
    fs::copy(author.directory.join(sr), &borrowed)?;
    deploy(&c, &t, id, mfg_plugin::ENTRY)?;
    clean(&t, 1)?;
    assert_eq!(
        core::digest(&borrowed)?,
        core::digest(&author.directory.join(sr))?
    );
    clean(&author, 0)
}

#[test]
#[ignore = "requires signed standalone MFG 1.8.2 in an isolated profile"]
fn signed_mfg_182_standalone_shares_independent_scene_quality() -> Result<()> {
    use rtx_fg_manager::{diagnostics::edit_ini, recommendation_presets::Action};
    isolated()?;
    let id = rtxmfg_upgrade::SCHEME;
    let catalog = cloud::bundled();
    let c = catalog.for_release(id, "1.8.2");
    let (_a, author) = fixture(id)?;
    let (_b, recipient) = fixture(id)?;
    deploy(&c, &author, id, "version.dll")?;
    let ini = author.directory.join(rtxmfg::MOD_UI_CONFIG);
    fs::write(
        &ini,
        edit_ini(&fs::read(&ini)?, "SceneFeed", "DlssMode", "dynamic")?,
    )?;
    let card = round_trip_card(&serde_json::to_string(&share(&c, &author)?)?)?;
    assert!(card.mfg_asi.is_none());
    assert_eq!(
        card.presets.as_ref().unwrap().values["rtx_feed_quality"],
        "dynamic"
    );
    recommendation_presets::execute(
        &game(&recipient),
        &c,
        &card,
        Action::Selected {
            patch: true,
            parameters: true,
            runtimes: true,
        },
        1,
        &AtomicBool::new(false),
        |p| assert_ne!(p.transfer.phase, transfer::Phase::Downloading),
    )?;
    let (_, actual) = presets::inspect_at(&recipient, &c)?.context("standalone settings")?;
    assert_eq!(actual["rtx_feed_quality"], "dynamic");
    assert!(!recipient.directory.join("OptiScaler").exists());
    assert!(!recipient.directory.join("MFGUnlock-Streamline").exists());
    clean(&recipient, 0)?;
    clean(&author, 0)
}

#[test]
#[ignore = "requires the signed MFG host and runtime caches in an isolated RTX profile"]
fn signed_mfg_game_menu_share_replays_host_settings_and_optional_files() -> Result<()> {
    use rtx_fg_manager::{
        diagnostics::edit_ini,
        recommendation_presets::Action,
        recommendation_runtimes,
        rtxmfg::supplement::{FOLDER, Plan},
    };
    isolated()?;
    let c = cloud::bundled();
    let id = rtxmfg_upgrade::SCHEME;
    let (_a, mut author) = fixture(id)?;
    author.mfg_host_entry = "dbghelp.dll";
    author.mfg_menu_language = Some("en");
    deploy_with_extra(
        &c.for_release(id, "1.8.1"),
        &author,
        id,
        mfg_plugin::ENTRY,
        Some(Plan::WithSuperResolution),
    )?;
    for (name, edits) in [
        (
            "OptiScaler.ini",
            vec![
                ("FrameGen", "FGOutput", "XeFG"),
                ("FrameGen", "Enabled", "true"),
                ("XeFG", "InterpolationCount", "3"),
                ("XeFG", "DynamicMFG", "true"),
                ("XeFG", "FramerateTargetDMFG", "143.500000"),
                ("XeFG", "RoundingDMFG", "2"),
                ("Framerate", "FramerateLimit", "239.760000"),
                ("Menu", "Scale", "1.40"),
            ],
        ),
        (
            rtxmfg::MOD_UI_CONFIG,
            vec![
                ("SceneFeed", "OptiDlssMode", "balanced"),
                ("Keybinds", "Unknown", "70"),
            ],
        ),
    ] {
        let file = author.directory.join(name);
        let mut bytes = fs::read(&file)?;
        for (s, k, v) in edits {
            bytes = edit_ini(&bytes, s, k, v)?;
        }
        fs::write(file, bytes)?;
    }
    let mut card = share(&c, &author)?;
    // Recreate a 4.3.64 card. New clients never export the legacy request.
    assert!(!card.mfg_asi.as_ref().unwrap().supplement);
    card.mfg_asi.as_mut().unwrap().supplement = true;
    card.check_runtime_selection()?;
    let json = serde_json::to_string(&card)?;
    assert!(
        !json.contains("rtx_asi_language")
            && !json.contains("rtx_asi_plugins")
            && !json.contains("Keybinds")
            && !json.contains("1.40")
            && !json.contains("rtx_xemfg")
            && !json.contains("StreamlinePath")
    );
    let card = round_trip_card(&json)?;
    let host = card.mfg_asi.as_ref().unwrap();
    assert!(
        card.runtimes
            .as_ref()
            .unwrap()
            .components
            .iter()
            .all(|c| c.kind != "sr" && c.kind != "fg" && c.kind != "streamline")
    );
    assert_eq!(host.host, "dbghelp.dll");
    assert!(host.supplement);
    let saved = &card.presets.as_ref().unwrap().values;
    assert_eq!(saved["rtx_asi_output"], "XeFG");
    assert_eq!(saved["rtx_asi_xefg"], "3");
    assert_eq!(saved["rtx_asi_scene_mode"], "balanced");
    assert_eq!(saved["rtx_asi_xe_target"], "143.5");
    assert_eq!(saved["rtx_asi_fps_limit"], "239.76");
    let older = PatchPlan::select(&card, &c, id, "1.8.0", &author.game_exe)?;
    assert!(!older.recipe.mfg_asi.as_ref().unwrap().supplement);
    assert!(older.recipe.presets.is_some());
    let legacy = PatchPlan::select(&card, &c, id, "1.7.3", &author.game_exe)?;
    assert!(!legacy.recipe.mfg_asi.as_ref().unwrap().supplement);
    assert!(legacy.recipe.presets.is_none());
    for (native, with_sr, with_runtime) in [
        (false, false, true),
        (false, true, true),
        (true, true, true),
        (false, false, false),
    ] {
        eprintln!("Replay signed ASI share: native={native} sr={with_sr} runtimes={with_runtime}");
        let (_b, receiver) = fixture(id)?;
        let dir = &receiver.directory;
        if with_sr {
            fs::write(dir.join("nvngx_dlss.dll"), b"original SR")?;
        }
        if native {
            fs::write(dir.join("nvngx_dlssg.dll"), b"original FG")?;
        }
        let mut recipient = game(&receiver);
        recipient
            .extra
            .insert("mfg_menu_language".into(), serde_json::json!("zh-CN"));
        let preview = recommendation_runtimes::preview(&card, &recipient.deployment_targets());
        assert!(!preview.keys().any(|(k, _)| k == "mfg-asi-sl"));
        let perform = |action| {
            recommendation_presets::execute(
                &recipient,
                &c,
                &card,
                action,
                1,
                &AtomicBool::new(false),
                |p| assert_ne!(p.transfer.phase, transfer::Phase::Downloading),
            )
        };
        let action = Action::Selected {
            patch: true,
            parameters: true,
            runtimes: with_runtime,
        };
        perform(action)?;
        assert_eq!(
            core::digest(&dir.join("dbghelp.dll"))?,
            menu_digest("1.8.1")?
        );
        assert!(!dir.join("dxgi.dll").exists());
        assert!(!dir.join(FOLDER).exists());
        assert!(dir.join("OptiScaler/streamline/sl.dlss.dll").is_file());
        assert_eq!(
            dir.join("OptiScaler/streamline/nvngx_dlss.dll").is_file(),
            !with_sr
        );
        let (_, actual) = presets::inspect_at(&receiver, &c)?.context("installed ASI")?;
        assert_eq!(actual["rtx_asi_output"], "XeFG");
        assert_eq!(actual["rtx_asi_xefg"], "3");
        assert_eq!(actual["rtx_asi_xe_dynamic"], "true");
        assert_eq!(actual["rtx_asi_xe_target"], "143.5");
        assert_eq!(actual["rtx_asi_xe_round"], "2");
        assert_eq!(actual["rtx_asi_fps_limit"], "239.76");
        assert_eq!(actual["rtx_asi_enabled"], "true");
        assert_eq!(actual["rtx_asi_language"], "zh-CN");
        assert_eq!(actual["rtx_asi_plugins"], "true");
        if !native && !with_sr {
            assert_eq!(actual["rtx_asi_scene_mode"], "balanced");
        }
        if native {
            assert_eq!(fs::read(dir.join("nvngx_dlssg.dll"))?, b"original FG");
        }
        if with_sr {
            assert_eq!(fs::read(dir.join("nvngx_dlss.dll"))?, b"original SR");
        }
        let opti = dir.join("OptiScaler.ini");
        let changed = edit_ini(&fs::read(&opti)?, "Menu", "Scale", "2.0")?;
        fs::write(
            &opti,
            edit_ini(&changed, "XeFG", "InterpolationCount", "1")?,
        )?;
        perform(Action::ParametersOnly)?;
        assert_eq!(fs::read(&opti)?, changed);
        clean(&receiver, usize::from(native) + usize::from(with_sr))?;
        assert!(!dir.join(FOLDER).exists());
    }
    clean(&author, 0)
}

#[test]
#[ignore = "requires the signed MFG archive, including companion files"]
fn signed_unrecorded_mfg_keeps_other_projects_files() -> Result<()> {
    isolated()?;
    let c = cloud::bundled();
    let id = rtxmfg_upgrade::SCHEME;
    let (_temp, t) = fixture(id)?;
    let dir = &t.directory;
    let package = cloud::prepare_for_host(
        &c,
        id,
        1,
        &["version.dll".into()],
        true,
        &AtomicBool::new(false),
        |p| assert_ne!(p.transfer.phase, transfer::Phase::Downloading),
    )?;
    fs::write(dir.join("winmm.dll"), &package.files["version.dll"])?;
    let ini = dir.join(core::INI);
    fs::write(&ini, b"[Keep]\r\nname=player\r\n")?;
    fs::create_dir_all(dir.join(rtxmfg::MOD_FOLDER))?;
    fs::write(dir.join(rtxmfg::MOD_CONFIG), b"{}")?;
    clean(&t, 1)?;
    assert_eq!(fs::read(&ini)?, b"[Keep]\r\nname=player\r\n");
    Ok(())
}

#[test]
#[ignore = "requires the complete signed ANR and Encore archives"]
fn lost_markers_do_not_claim_another_projects_settings() -> Result<()> {
    isolated()?;
    let c = cloud::bundled();
    for (scheme, entry) in [
        (anr::SCHEME, "dxgi.dll"),
        (rtx_fg_manager::encore::SCHEME, "version.dll"),
    ] {
        let (_temp, t) = fixture(scheme)?;
        deploy(&c, &t, scheme, entry)?;
        let dir = &t.directory;
        fs::remove_file(dir.join(core::OWN).join(core::MARKER))?;
        let ini = dir.join(core::INI);
        let unrelated = b"[Keep]\r\nname=player\r\n";
        fs::write(&ini, unrelated)?;
        clean(&t, 1)?;
        assert_eq!(fs::read(&ini)?, unrelated);
    }
    Ok(())
}

#[test]
#[ignore = "requires the signed MFG and companion archives"]
fn selected_share_installs_only_target_and_rejects_mismatched_parts() -> Result<()> {
    isolated()?;
    let c = cloud::bundled();
    let id = rtxmfg_upgrade::SCHEME;
    let (_temp, t) = fixture(id)?;
    let dir = &t.directory;
    let (_other, receiver) = fixture(id)?;
    let game = game(&receiver);
    for entry in ["version.dll", mfg_plugin::ENTRY] {
        deploy(&c.for_release(id, "1.7.3"), &t, id, entry)?;
        let mut recipe = share(&c, &t)?;
        recipe.check_runtime_selection()?;
        assert_eq!(recipe.patch_version, "1.7.3");
        let values = &mut recipe.presets.as_mut().context("MFG settings")?.values;
        values.insert("rtx_mode".into(), "3".into());
        let upgraded = PatchPlan::select(&recipe, &c, id, "1.8.1", &receiver.game_exe)?;
        assert_eq!(upgraded.recipe.entries, [entry]);
        assert!(upgraded.recipe.presets.is_some());
        let perform = |r: &Recipe, action| {
            recommendation_presets::execute(&game, &c, r, action, 1, &AtomicBool::new(false), |p| {
                assert_ne!(p.transfer.phase, transfer::Phase::Downloading)
            })
        };
        perform(
            &upgraded.recipe,
            recommendation_presets::Action::InstallAndApply,
        )?;
        let actual = share(&c, &receiver)?;
        assert_eq!(actual.patch_version, "1.8.1");
        assert_eq!(actual.presets.unwrap().values["rtx_mode"], "3");
        let installed = receiver.directory.join(rtxmfg::MOD_CONFIG);
        let hash = core::digest(&installed)?;
        assert!(perform(&recipe, recommendation_presets::Action::ParametersOnly).is_err());
        assert_eq!(core::digest(&installed)?, hash);
        assert_eq!(
            core::record(dir)?.unwrap().upstream_version.as_deref(),
            Some("1.7.3")
        );
        clean(&receiver, 0)?;
        clean(&t, 0)?;
    }
    Ok(())
}

#[test]
#[ignore = "requires the signed local cache and an NVIDIA RTX testing workstation"]
fn signed_scene_feed_respects_game_files_across_reinstalls() -> Result<()> {
    isolated()?;
    let c = cloud::bundled();
    let id = rtxmfg_upgrade::SCHEME;
    let sl = rtxmfg::PLUGIN_INTERPOSER;
    for (entry, native) in [
        ("version.dll", false),
        ("version.dll", true),
        (mfg_plugin::ENTRY, false),
        (mfg_plugin::ENTRY, true),
    ] {
        let (_temp, mut t) = fixture(id)?;
        t.mfg_host_entry = "winhttp.dll";
        let dir = &t.directory;
        let originals = ["sl.interposer.dll", "sl.dlss_g.dll", "nvngx_dlss.dll"];
        if native {
            for file in originals {
                fs::write(dir.join(file), file)?;
            }
        }
        for n in 0..2 {
            eprintln!("MFG {entry} native={native} cycle={n}");
            deploy(&c, &t, id, entry)?;
            assert!(dir.join(rtxmfg::MOD_CONFIG).is_file());
            assert!(!dir.join(rtxmfg::CONFIG).exists());
            let plugin = entry == mfg_plugin::ENTRY;
            assert_eq!(dir.join(rtxmfg::INTERPOSER).exists(), !native && !plugin);
            if plugin {
                assert!(dir.join("winhttp.dll").is_file());
                assert!(!dir.join("dxgi.dll").exists());
                let cfg = fs::read_to_string(dir.join("OptiScaler.ini"))?;
                let text = cfg.replace([' ', '\t'], "");
                assert!(text.contains("LoadAsiPlugins=true"));
                assert!(text.contains("FGOutput=DLSSG"));
                assert!(text.contains("FGNvngxReplacement=None"));
                if !native {
                    let ui = fs::read_to_string(dir.join(rtxmfg::MOD_UI_CONFIG))?;
                    assert!(ui.contains("OptiDlssMode=performance"));
                }
                assert!(text.contains(if native {
                    "FGInput=DLSSG"
                } else {
                    "FGInput=Plugin"
                }));
                assert_eq!(text.contains("CustomFGInput=MFGUnlocker"), !native);
                assert!(dir.join("OptiScaler/streamline/sl.dlss_g.dll").is_file());
                assert_eq!(
                    core::digest(&dir.join(sl))? == rtxmfg::INTERPOSER_HASH,
                    !native
                );
            } else {
                assert!(!dir.join("OptiScaler").exists());
                assert!(!dir.join("OptiScaler.ini").exists());
                if !native {
                    assert_eq!(
                        core::digest(&dir.join(rtxmfg::INTERPOSER))?,
                        rtxmfg::INTERPOSER_HASH
                    );
                }
            }
            if !native {
                assert!(!dir.join("sl.interposer.dll").exists());
            }
            let version = c.selected(id).release();
            recommendation_presets::capture(&t, &c, id, version)?.validate(id, version)?;
            clean(&t, if native { originals.len() } else { 0 })?;
            if native {
                for file in originals {
                    assert_eq!(fs::read_to_string(dir.join(file))?, file);
                }
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires the signed MFG 1.8 and OptiScaler assets on an RTX test machine"]
fn dlss_sr_alone_keeps_its_input_and_unrelated_fg_inputs_do_not_need_plugin_feed() -> Result<()> {
    isolated()?;
    let c = cloud::bundled();
    let id = rtxmfg_upgrade::SCHEME;
    for (original, input) in [
        ("nvngx_dlss.dll", "Upscaler"),
        ("sl.dlss.dll", "Upscaler"),
        ("libxess_fg.dll", "XeFG"),
        ("ffx_fsr3_x64.dll", "FSRFG"),
    ] {
        let (_temp, t) = fixture(id)?;
        let dir = &t.directory;
        fs::write(dir.join(original), b"game original")?;
        if input == "Upscaler" {
            deploy(&c, &t, id, "version.dll")?;
            assert!(!dir.join(rtxmfg::INTERPOSER).exists());
            clean(&t, 1)?;
        }
        deploy(&c, &t, id, mfg_plugin::ENTRY)?;
        let cfg = fs::read_to_string(dir.join("OptiScaler.ini"))?.replace([' ', '\t'], "");
        assert!(cfg.contains(&format!("FGInput={input}")), "{original}");
        assert!(!cfg.contains("CustomFGInput=MFGUnlocker"));
        assert!(!dir.join("sl.interposer.dll").exists());
        assert!(!dir.join(rtxmfg::INTERPOSER).exists());
        assert_ne!(
            core::digest(&dir.join(rtxmfg::PLUGIN_INTERPOSER))?,
            rtxmfg::INTERPOSER_HASH
        );
        clean(&t, 1)?;
        assert_eq!(fs::read(dir.join(original))?, b"game original");
    }
    // A non-manager DLL in the private folder must not be replaced or adopted.
    let (_temp, t) = fixture(id)?;
    let path = t.directory.join(rtxmfg::INTERPOSER);
    fs::create_dir_all(path.parent().unwrap())?;
    fs::write(&path, b"external runtime")?;
    let err = deploy(&c, &t, id, "version.dll").unwrap_err();
    assert!(format!("{err:#}").contains("未覆盖"));
    assert_eq!(fs::read(path)?, b"external runtime");
    assert!(core::record(&t.directory)?.is_none());
    assert!(!t.directory.join("version.dll").exists());
    assert!(!t.directory.join(rtxmfg::MOD_CONFIG).exists());
    Ok(())
}

#[test]
#[ignore = "requires the signed local 1.7.3 and 1.8 archives"]
fn upgrade_mfg_before_first_launch_preserves_the_menu_and_uninstalls_cleanly() -> Result<()> {
    isolated()?;
    let c = cloud::bundled();
    let id = rtxmfg_upgrade::SCHEME;
    let (_temp, t) = fixture(id)?;
    let dir = &t.directory;
    deploy(&c.for_release(id, "1.7.3"), &t, id, "version.dll")?;
    let json = fs::read(dir.join(rtxmfg::CONFIG))?;
    let menu = dir.join(rtxmfg::UI_CONFIG);
    let mut text = fs::read_to_string(&menu).unwrap_or_default();
    text.push_str("\n[UserTest]\nKeepMe=yes\n");
    fs::write(&menu, text)?;
    let log = dir.join(rtxmfg::log_paths(&t.game_exe)[0].file_name().unwrap());
    fs::write(&log, "old runtime")?;
    deploy(&c, &t, id, "version.dll")?;
    assert_eq!(fs::read(dir.join(rtxmfg::MOD_CONFIG))?, json);
    assert!(fs::read_to_string(dir.join(rtxmfg::MOD_UI_CONFIG))?.contains("KeepMe=yes"));
    assert!(!menu.exists() && !log.exists() && !dir.join(rtxmfg::CONFIG).exists());
    clean(&t, 0)?;
    Ok(())
}

#[test]
#[ignore = "requires the signed MFG 1.8.0, 1.8.1 and OptiScaler assets on an RTX workstation"]
fn signed_mfg_181_vulkan_and_180_upgrade() -> Result<()> {
    isolated()?;
    let c = cloud::bundled();
    let id = rtxmfg_upgrade::SCHEME;
    let old = c.for_release(id, "1.8.0");
    let latest = c.for_release(id, "1.8.1");
    for entry in ["dinput8.dll", mfg_plugin::ENTRY] {
        for upgrade in [true, false] {
            let (_temp, mut t) = fixture(id)?;
            t.mfg_host_entry = "winmm.dll";
            let dir = &t.directory;
            if upgrade {
                deploy(&old, &t, id, entry)?;
                let ini = dir.join(rtxmfg::MOD_UI_CONFIG);
                let text = fs::read_to_string(&ini)?;
                fs::write(&ini, format!("{text}\n[Test]\nCustom=1\n"))?;
            } else {
                let exe = dir.join("TestGame_Vulkan.exe");
                fs::rename(&t.game_exe, &exe)?;
                t.game_exe = exe;
                if entry == mfg_plugin::ENTRY {
                    assert!(deploy(&old, &t, id, entry).is_err());
                    assert!(core::record(dir)?.is_none());
                }
            }
            deploy(&latest, &t, id, entry)?;
            let plugin = entry == mfg_plugin::ENTRY;
            let sl = if plugin {
                rtxmfg::PLUGIN_INTERPOSER
            } else {
                rtxmfg::INTERPOSER
            };
            assert_eq!(core::digest(&dir.join(sl))?, rtxmfg::INTERPOSER_HASH);
            let ini = fs::read_to_string(dir.join(rtxmfg::MOD_UI_CONFIG))?;
            if upgrade {
                assert!(ini.contains("Custom=1"));
            }
            if plugin {
                assert_eq!(core::digest(&dir.join("winmm.dll"))?, menu_digest("1.8.1")?);
                let cfg = fs::read_to_string(dir.join("OptiScaler.ini"))?.replace([' ', '\t'], "");
                assert!(cfg.contains("FGInput=Plugin") && cfg.contains("FGNvngxReplacement=None"));
                assert!(ini.contains(if upgrade {
                    "OptiDlssMode=quality"
                } else {
                    "OptiDlssMode=performance"
                }));
            }
            if cfg!(windows) && upgrade {
                t.game_exe = dir.join("graphicsfixture.EXE");
            }
            clean(&t, 0)?;
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires the signed ANR and OptiScaler archives and the system Vulkan runtime"]
fn signed_anr_to_opti_with_previous_host() -> Result<()> {
    isolated()?;
    let c = cloud::bundled();
    let (_temp, t) = fixture(anr::SCHEME)?;
    let dir = &t.directory;
    let host = dir.join("OptiScaler");
    let loader = host.join("custom/Apex Neural Rendering FG/dlssg/anr-vkloader.dll");
    let vk = PathBuf::from(std::env::var_os("WINDIR").context("Windows directory")?)
        .join("System32/vulkan-1.dll");
    deploy(&c, &t, anr::SCHEME, "version.dll")?;
    fs::create_dir_all(loader.parent().unwrap())?;
    fs::copy(&vk, &loader)?;
    clean(&t, 0).context("ANR uninstall")?;
    // A previous manager may have dropped its receipt leaving this file.
    fs::create_dir_all(loader.parent().unwrap())?;
    fs::copy(&vk, &loader)?;
    let owned = host.join("personal.txt");
    fs::write(&owned, b"player-owned")?;
    assert!(deploy(&c, &t, optiscaler_nr::SCHEME, "dxgi.dll").is_err());
    assert!(core::record(dir)?.is_none());
    assert_eq!(fs::read(&owned)?, b"player-owned");
    assert_eq!(core::digest(&vk)?, core::digest(&loader)?);
    fs::remove_file(owned)?;
    deploy(&c, &t, optiscaler_nr::SCHEME, "dxgi.dll")?;
    assert!(!loader.exists());
    clean(&t, 0).context("OptiScaler uninstall after former ANR loader")?;
    fs::create_dir_all(host.join("plugins"))?;
    deploy(&c, &t, optiscaler_nr::SCHEME, "dxgi.dll")?;
    clean(&t, 0).context("OptiScaler uninstall after empty plugins folder")
}

#[test]
#[ignore = "requires every signed release archive and private runtime cache"]
fn all_historical_archives_install_share_and_restore() -> Result<()> {
    isolated()?;
    let c = cloud::bundled();
    let mut failures = Vec::new();
    let mut total = 0;
    for project in c.schemes() {
        let id = &project.scheme_id;
        for pkg in std::iter::once(project).chain(
            c.history
                .get(id)
                .into_iter()
                .flatten()
                .filter_map(|g| g.first()),
        ) {
            let ver = pkg.release();
            let selected = c.for_release(id, ver);
            let entries = selected.proxies(id);
            let entry = entries
                .iter()
                .find(|p| *p == "version.dll")
                .unwrap_or(&entries[0]);
            eprintln!("Testing {id} {ver} {entry}");
            total += 1;
            let result = (|| -> Result<()> {
                let (_temp, t) = fixture(id)?;
                deploy(&selected, &t, id, entry)?;
                if id == optiscaler_nr::SCHEME && opti_accel::supported_version(ver) {
                    let ext = opti_accel::Component::prepare(
                        ver,
                        false,
                        &AtomicBool::new(false),
                        &mut |p| assert_ne!(p.phase, transfer::Phase::Downloading),
                    )?;
                    ext.install(&t)?;
                    assert!(opti_accel::installed(&t)?);
                }
                let recipe = share(&c, &t).context("share")?;
                assert_eq!(&recipe.scheme, id);
                assert_eq!(recipe.patch_version, ver);
                recipe
                    .presets
                    .as_ref()
                    .context("capture")?
                    .validate(id, ver)?;
                let original = serde_json::to_value(&recipe)?;
                for dest in c.releases(id) {
                    let dest_id = &dest.scheme_id;
                    let to = dest.release();
                    let plan = PatchPlan::select(&recipe, &c, dest_id, to, &t.game_exe)
                        .with_context(|| format!("switch -> {dest_id} {to}"))?;
                    plan.check_catalog(&c)?;
                    ensure!(plan.recipe.patch_version == to && &plan.recipe.scheme == dest_id);
                    ensure!(
                        plan.recipe.presets.is_some()
                            || to == "0.4.0"
                            || (ver == "0.3.5" || to == "0.3.5")
                                && c.project(id) == cloud::DELTA_041_SCHEME,
                        "unexpected parameter loss {id} {ver} -> {dest_id} {to}"
                    );
                    plan.recipe.check_runtime_selection()?;
                }
                let restored = PatchPlan::select(&recipe, &c, id, ver, &t.game_exe)?;
                assert!(restored.notices.is_empty());
                assert_eq!(original, serde_json::to_value(&restored.recipe)?);
                clean(&t, 0)?;
                Ok(())
            })();
            if let Err(error) = result {
                eprintln!("Failed {id} {ver}: {error:#}");
                failures.push(format!("{id} {ver}: {error:#}"));
            }
        }
    }
    ensure!(
        total >= 40 && failures.is_empty(),
        "{} / {total} failed: {}",
        failures.len(),
        failures.join("\n")
    );
    Ok(())
}
