//! Local fixtures exercise both INI files and the actual signed standalone package.
use anyhow::{Result, ensure};
use rtx_fg_manager::{
    cleanup, cloud,
    core::{self, DeploymentTarget},
    mfg_unlock as ada, neural_runtime,
    presets::{self, Values},
    recommendation_presets as cards,
    recommendations::{self, GameIdentity, Recipe},
    runtime_files::{
        self,
        renodx::{self, Route},
    },
    scanner::Game,
};
use std::{fs, path::Path, sync::atomic::AtomicBool};

fn fixture(folder: &Path) -> Result<DeploymentTarget> {
    fs::create_dir_all(folder)?;
    let exe = folder.join("Game.exe");
    let mut pe = vec![0u8; 512];
    pe[..2].copy_from_slice(b"MZ");
    pe[60..64].copy_from_slice(&128u32.to_le_bytes());
    pe[128..132].copy_from_slice(b"PE\0\0");
    pe[132..134].copy_from_slice(&0x8664u16.to_le_bytes());
    pe[148..150].copy_from_slice(&240u16.to_le_bytes());
    pe[150..152].copy_from_slice(&2u16.to_le_bytes());
    pe[152..154].copy_from_slice(&0x20bu16.to_le_bytes());
    fs::write(&exe, pe)?;
    let target = core::DeploymentTarget::for_game(&exe);
    Ok(target)
}
fn fixture32(folder: &Path) -> Result<DeploymentTarget> {
    let target = fixture(folder)?;
    let mut image = fs::read(&target.game_exe)?;
    image[132..134].copy_from_slice(&0x14cu16.to_le_bytes());
    image[148..150].copy_from_slice(&224u16.to_le_bytes());
    image[152..154].copy_from_slice(&0x10bu16.to_le_bytes());
    fs::write(&target.game_exe, image)?;
    Ok(target)
}

fn game(t: &DeploymentTarget) -> Game {
    Game {
        exe: t.game_exe.to_string_lossy().into_owned(),
        ..Default::default()
    }
}
fn settings(values: &[(&str, &str)]) -> Values {
    values
        .iter()
        .map(|&(key, value)| (key.to_string(), value.to_string()))
        .collect()
}
fn deploy(t: &DeploymentTarget, entry: &str, values: &Values) -> Result<()> {
    deploy_with(t, ada::SCHEME, entry, values)
}

fn deploy_with(t: &DeploymentTarget, scheme: &str, entry: &str, values: &Values) -> Result<()> {
    let entries = vec![entry.into()];
    let catalog = cloud::bundled();
    let p = cloud::prepare(
        &catalog,
        scheme,
        2,
        &entries,
        &AtomicBool::new(false),
        |_| {},
    )?;
    assert_eq!(
        p.backend,
        if scheme == ada::SCHEME {
            ada::BACKEND
        } else {
            ada::x86::BACKEND
        }
    );
    let c = presets::Context::new(scheme, &p.policy, &t.game_exe);
    core::deploy_prepared_context_at_with_overrides(
        t,
        &p.backend,
        &entries,
        None,
        p.files,
        Some(&p.version),
        Some(&c),
        Some(values),
        p.upstream_version.as_deref(),
    )?;
    Ok(())
}
fn capture(t: &DeploymentTarget) -> Result<Recipe> {
    capture_scheme(t, ada::SCHEME)
}

fn capture_scheme(t: &DeploymentTarget, scheme: &str) -> Result<Recipe> {
    let r = recommendations::installed_recipe(
        &game(t),
        GameIdentity::new("steam:2012510".into(), "Stormgate".into())?,
        &cloud::bundled(),
        String::new(),
        String::new(),
    )?;
    assert_eq!(r.patch_version, ada::VERSION);
    assert_eq!(r.scheme, scheme);
    r.check_runtime_selection()?;
    let p = &r.presets.as_ref().unwrap().values;
    assert!(!p.contains_key("ada_language") && !p.contains_key("ada_overlay"));
    Ok(serde_json::from_slice(&serde_json::to_vec(&r)?)?)
}
fn replay(t: &DeploymentTarget, recipe: &Recipe, action: cards::Action) -> Result<()> {
    cards::execute_with_options(
        &game(t),
        &cloud::bundled(),
        recipe,
        action,
        cards::InstallOptions {
            series: 2,
            language: "zh-CN",
        },
        &AtomicBool::new(false),
        |_| {},
    )?;
    Ok(())
}
fn clean(t: &DeploymentTarget) -> Result<()> {
    cleanup::clean_at(t)?;
    ensure!(core::record(&t.directory)?.is_none());
    let files: Vec<_> = fs::read_dir(&t.directory)?
        .map(|f| f.unwrap().file_name())
        .collect();
    assert_eq!(files, ["Game.exe"]);
    Ok(())
}

#[test]
fn x86_only_suggests_an_api_when_all_targets_agree() -> Result<()> {
    fn with_import(target: &DeploymentTarget, import: &[u8]) -> Result<()> {
        let mut data = fs::read(&target.game_exe)?;
        data.resize(1024, 0);
        data[134..136].copy_from_slice(&1u16.to_le_bytes());
        data[256..260].copy_from_slice(&0x1000u32.to_le_bytes());
        data[260..264].copy_from_slice(&40u32.to_le_bytes());
        data[388..392].copy_from_slice(&0x1000u32.to_le_bytes());
        data[392..396].copy_from_slice(&512u32.to_le_bytes());
        data[396..400].copy_from_slice(&512u32.to_le_bytes());
        data[524..528].copy_from_slice(&0x1040u32.to_le_bytes());
        data[576..592].fill(0);
        data[576..576 + import.len()].copy_from_slice(import);
        fs::write(&target.game_exe, data)?;
        Ok(())
    }
    let tmp = tempfile::tempdir()?;
    let a = fixture32(&tmp.path().join("renderer-a"))?;
    let b = fixture32(&tmp.path().join("renderer-b"))?;
    let mut g = game(&a);
    g.targets = vec![g.exe.clone(), b.game_exe.to_string_lossy().into_owned()];
    let catalog = cloud::bundled();
    let suggest = || rtx_fg_manager::deployment::inspect(&g, &catalog).dxvk_entry;
    with_import(&a, b"D3D11.dll")?;
    assert_eq!(suggest(), None);
    with_import(&b, b"d3d11.DLL")?;
    assert_eq!(suggest(), Some("d3d11.dll"));
    with_import(&b, b"d3d9.dll")?;
    assert_eq!(suggest(), None);
    with_import(&a, b"D3D9.dll")?;
    assert_eq!(suggest(), Some("d3d9.dll"));
    Ok(())
}

#[test]
#[ignore = "requires the signed x86 package and pinned runtimes"]
fn signed_dxvk_reinstall_stops_on_a_foreign_proxy_and_cleanup_spares_modified_files() -> Result<()>
{
    use ada::x86;
    let tmp = tempfile::tempdir()?;
    let target = fixture32(&tmp.path().join("classic"))?;
    let d = &target.directory;
    deploy_with(&target, x86::SCHEME, "d3d9.dll", &Values::new())?;
    let helper = d.join(x86::HELPER);
    let other = d.join("dxgi.dll");
    fs::write(&other, b"another mod")?;
    let entries = ["d3d9.dll".to_string()];
    assert!(core::preflight_for_scheme(&target, &entries, x86::SCHEME).is_err());
    let preserved = [
        helper.join("winmm.dll"),
        helper.join("user-settings.ini"),
        d.join("ReShade.ini"),
        d.join("Game.save"),
        d.join("Game_d3d9.log"),
    ];
    for path in &preserved {
        fs::write(path, b"external content")?;
    }
    fs::write(d.join(x86::LOG), b"patch log")?;
    cleanup::clean_at(&target)?;
    assert_eq!(fs::read(other)?, b"another mod");
    for path in &preserved {
        assert_eq!(fs::read(path)?, b"external content", "{}", path.display());
    }
    for path in [
        d.join("d3d9.dll"),
        d.join("vulkan-1.dll"),
        d.join(x86::LOG),
        helper.join("MFGUnlockHelper64.exe"),
        helper.join("libxell.dll"),
    ] {
        assert!(!path.exists(), "{}", path.display());
    }
    Ok(())
}

#[test]
fn x86_requires_one_compatible_entry_and_an_unoccupied_game_directory() -> Result<()> {
    use ada::x86;
    let dir = tempfile::tempdir()?;
    let native = fixture(&dir.path().join("native"))?;
    let target = fixture32(&dir.path().join("classic"))?;
    let entries = vec!["d3d9.dll".to_owned()];
    let check = |t: &DeploymentTarget, p: &[String]| core::preflight_for_scheme(t, p, x86::SCHEME);
    assert!(check(&native, &entries).is_err());
    assert!(target.validate_for_scheme(ada::SCHEME).is_err());
    check(&target, &entries)?;
    check(&target, &["d3d11.dll".into()])?;
    for invalid in [
        vec![],
        vec!["dxgi.dll".into()],
        vec!["d3d11.dll".into(), "d3d9.dll".into()],
    ] {
        assert!(check(&target, &invalid).is_err());
    }
    for file in [
        "d3d11.dll",
        "dxgi.dll",
        "d3d9.dll",
        "vulkan-1.dll",
        x86::LOG,
        x86::HELPER,
    ] {
        let path = target.directory.join(file);
        fs::write(&path, b"owner")?;
        assert!(check(&target, &entries).is_err(), "{file}");
        assert_eq!(fs::read(&path)?, b"owner");
        fs::remove_file(path)?;
    }
    fs::write(target.directory.join("EasyAntiCheat.exe"), b"fixture")?;
    let msg = check(&target, &entries).unwrap_err().to_string();
    assert!(msg.contains(x86::BLOCKED), "{msg}");
    assert!(core::record(&target.directory)?.is_none());
    Ok(())
}

#[test]
#[ignore = "requires the signed 32-bit DXVK bundle and isolated NVIDIA and Intel caches"]
fn signed_dxvk_helper_install_apply_share_restore() -> Result<()> {
    use ada::x86;
    let dir = tempfile::tempdir()?;
    let t = fixture32(&dir.path().join("author"))?;
    let receiver = fixture32(&dir.path().join("receiver"))?;
    let catalog = cloud::bundled();
    let ctx = presets::Context::new(
        x86::SCHEME,
        &catalog.scheme_policies[x86::SCHEME],
        &t.game_exe,
    );
    for entry in x86::PROXIES {
        let values = settings(&[
            ("ada_method", "Xmx"),
            ("ada_force", "4"),
            ("ada_language", "en"),
            ("ada_jitter", "0"),
            ("ada_sr", "1"),
            ("ada_scene_fg", "0"),
            ("ada_hdr", "2"),
        ]);
        deploy_with(&t, x86::SCHEME, entry, &values)?;
        let status = rtx_fg_manager::deployment::inspect(&game(&t), &catalog);
        assert!(
            status.x86 && status.can_apply(x86::SCHEME),
            "{:?}",
            status.details
        );
        let d = &t.directory;
        assert!(d.join(entry).is_file());
        assert_eq!(d.join("dxgi.dll").exists(), entry == "d3d11.dll");
        assert_eq!(d.join("d3d9.dll").exists(), entry == "d3d9.dll");
        assert_eq!(d.join("d3d11.dll").exists(), entry == "d3d11.dll");
        assert!(d.join("vulkan-1.dll").is_file());
        for name in [
            "winmm.dll",
            "MFGUnlockHelper64.exe",
            "libxess_fg.dll",
            "libxell.dll",
            "MFGUnlock-Streamline/sl.common.dll",
            "MFGUnlock-Streamline/nvngx_dlss.dll",
            "MFGUnlock-Streamline/nvngx_dlssg.dll",
        ] {
            assert!(!d.join(name).exists());
            assert!(d.join(x86::HELPER).join(name).is_file(), "{name}");
        }
        let actual = x86::read_at(&t)?;
        for (k, v) in &values {
            assert_eq!(&actual[k], v, "{k}");
        }
        assert_eq!(actual["ada_add_fg"], "1");
        assert_eq!(actual["ada_sr_mode"], "dlaa");
        let recipe = capture_scheme(&t, x86::SCHEME)?;
        assert_eq!(recipe.entries, [entry]);
        assert!(recipe.runtimes.is_none());
        assert_eq!(recipe.presets.as_ref().unwrap().profile, x86::PROFILE);
        core::apply_parameters_at(&t, &ctx, &settings(&[("ada_force", "3"), ("ada_hdr", "1")]))?;
        assert_eq!(x86::read_at(&t)?["ada_force"], "3");
        assert_eq!(x86::read_at(&t)?["ada_hdr"], "1");
        assert!(core::apply_parameters_at(&t, &ctx, &settings(&[("ada_add_fg", "0")])).is_err());
        replay(&t, &recipe, cards::Action::ParametersOnly)?;
        assert_eq!(x86::read_at(&t)?["ada_force"], "4");
        replay(&receiver, &recipe, cards::Action::InstallAndApply)?;
        let received = x86::read_at(&receiver)?;
        assert_eq!(received["ada_language"], "zh-CN");
        assert_eq!(received["ada_jitter"], "0");
        assert_eq!(received["ada_method"], "Xmx");
        assert_eq!(received["ada_scene_fg"], "0");
        assert_eq!(received["ada_force"], "4");
        fs::write(d.join(x86::LOG), b"per run")?;
        fs::write(d.join(x86::HELPER).join("MFGUnlock-Core.log"), b"per run")?;
        clean(&t)?;
        clean(&receiver)?;
    }
    Ok(())
}

#[test]
#[ignore = "requires both the archived 2.0.0 and current signed standalone"]
fn signed_legacy_recipe_keeps_original_archive_and_new_fields_are_versioned() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let t = fixture(dir.path())?;
    let catalog = cloud::bundled();
    let previous = catalog.for_release(ada::SCHEME, "2.0.0");
    let entries = vec!["dxgi.dll".into()];
    let p = cloud::prepare(
        &previous,
        ada::SCHEME,
        2,
        &entries,
        &AtomicBool::new(false),
        |_| {},
    )?;
    assert_eq!(p.version, "2.0.0");
    let ctx = presets::Context::new(ada::SCHEME, &p.policy, &t.game_exe);
    let values = presets::defaults(ada::PROFILE, &p.policy.defaults);
    core::deploy_prepared_context_at_with_overrides(
        &t,
        &p.backend,
        &entries,
        None,
        p.files,
        Some(&p.version),
        Some(&ctx),
        Some(&values),
        p.upstream_version.as_deref(),
    )?;
    core::apply_parameters_at(&t, &ctx, &values)?;
    let ini = dir.path().join(ada::CONFIG);
    let original = fs::read_to_string(&ini)?;
    assert!(!original.lines().any(|l| l.starts_with("FrameGeneration=")
        || l.starts_with("Jitter=")
        || l.starts_with("Force=")));
    assert!(core::apply_parameters_at(&t, &ctx, &settings(&[("ada_jitter", "0")])).is_err());
    assert_eq!(fs::read_to_string(&ini)?, original);
    let r = recommendations::installed_recipe(
        &game(&t),
        GameIdentity::new("steam:2012510".into(), "Stormgate".into())?,
        &catalog,
        String::new(),
        String::new(),
    )?;
    assert_eq!(r.available_version(&catalog)?, "2.0.0");
    assert!(
        !r.presets
            .as_ref()
            .unwrap()
            .values
            .contains_key("ada_scene_fg")
    );
    let hash = core::digest(&dir.path().join("dxgi.dll"))?;
    clean(&t)?;
    replay(&t, &r, cards::Action::InstallAndApply)?;
    assert_eq!(core::digest(&dir.path().join("dxgi.dll"))?, hash);
    clean(&t)?;
    let switch =
        recommendations::PatchPlan::select(&r, &catalog, ada::SCHEME, ada::VERSION, &t.game_exe)?;
    replay(&t, &switch.recipe, cards::Action::InstallAndApply)?;
    assert_ne!(core::digest(&dir.path().join("dxgi.dll"))?, hash);
    assert_eq!(
        capture(&t)?.presets.as_ref().unwrap().values["ada_scene_fg"],
        "1"
    );
    clean(&t)?;
    Ok(())
}

fn recorded_standalone(dir: &Path) -> Result<DeploymentTarget> {
    recorded_entry(dir, "dxgi.dll")
}

fn recorded_entry(dir: &Path, entry: &str) -> Result<DeploymentTarget> {
    let t = fixture(dir)?;
    let folder = dir.join(core::OWN);
    fs::create_dir(&folder)?;
    let files = [
        (ada::CONFIG, "[Backend]\nSelected=DLSSG"),
        (ada::CORE, "[RenoDX.MFGUnlock]\nEnabled=1"),
        (ada::NOTICES, "release notices"),
        (entry, "standalone fixture"),
    ];
    let hashes = files.map(|(n, s)| (n, core::hash(s.as_bytes())));
    let record = serde_json::json!({
        "schema":3,"backend":ada::BACKEND,"scheme_id":ada::SCHEME,
        "payload_version":"2.0.0","upstream_version":"2.0.0",
        "proxy":entry,"proxies":[entry],
        "hashes": std::collections::BTreeMap::from(hashes),
    });
    core::atomic_json(&folder.join(core::MARKER), &record)?;
    for (name, content) in files {
        fs::write(dir.join(name), content)?;
    }
    Ok(t)
}

#[test]
fn original_game_video_library_is_not_a_renodx_leftover() -> Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path();
    let bink = dir.join("bink2w64.dll");
    fs::write(&bink, b"original game video decoder")?;
    let target = recorded_entry(dir, "d3d12.dll")?;
    fs::write(
        dir.join("MFGUnlock-Core.log1"),
        "INFO | Initializing crosire's ReShade version '2.0.0.0' (64-bit) loaded from 'C:\\Game\\D3D12.dll' into 'C:\\Game\\crs-video.exe'\nINFO | MFG Unlock core: started",
    )?;
    fs::write(dir.join("MFGUnlock-Core.log2"), "unrelated log")?;
    let result = cleanup::clean_outcome_at(&target)?;
    assert!(
        result.complete && result.notice.is_none(),
        "{}",
        result.message
    );
    assert_eq!(fs::read(bink)?, b"original game video decoder");
    assert!(!dir.join("MFGUnlock-Core.log1").exists());
    assert_eq!(fs::read(dir.join("MFGUnlock-Core.log2"))?, b"unrelated log");
    assert!(!dir.join("d3d12.dll").exists());
    Ok(())
}

#[test]
#[ignore = "requires the signed standalone, FG and SDK ZIPs in an isolated cache"]
fn signed_miles_native_upgrade_share_restore() -> Result<()> {
    use runtime_files::NativeComponent as N;
    let root = tempfile::tempdir()?;
    let apps = root.path().join("steamapps");
    let source = std::env::var_os("RTXFG_TEST_SL_COMMON").expect("SDK fixture");
    let old = fs::read(source)?;
    let mut targets = Vec::new();
    let names = [
        "sl.common.dll",
        "sl.dlss_g.dll",
        "sl.interposer.dll",
        "nvngx_dlssg.dll",
    ];
    for role in ["author", "receiver"] {
        let dir = apps.join(role).join("steamapps/common/Miles");
        let base = fixture(&dir)?;
        let exe = dir.join("MilesMorales.exe");
        fs::rename(base.game_exe, &exe)?;
        fs::write(
            dir.join("../../appmanifest_1817190.acf"),
            "\"appid\" \"1817190\"\n\"installdir\" \"Miles\"",
        )?;
        for name in names {
            fs::write(dir.join(name), &old)?;
        }
        fs::write(dir.join("bink2w64.dll"), "original")?;
        assert!(rtx_fg_manager::scanner::is_steam_miles(&exe));
        targets.push(DeploymentTarget::for_game(&exe));
    }
    let cancel = AtomicBool::new(false);
    let author = &targets[0];
    let group = std::slice::from_ref(author);
    assert!(runtime_files::miles_streamline_pair(
        Some(ada::SCHEME),
        Some("2.0.0")
    ));
    assert!(runtime_files::miles_streamline_pair(
        Some(ada::SCHEME),
        Some("2.1.1")
    ));
    assert!(!runtime_files::miles_streamline_pair(
        Some(ada::SCHEME),
        Some("9.9.9")
    ));
    assert_eq!(Route::inspect(author), Route::Native);
    // Reproduce 4.3.62's partial native update, before a matched host is recorded.
    runtime_files::install_native_streamline(group, false, &cancel, &mut |_| {})?;
    assert_eq!(fs::read(author.directory.join("sl.interposer.dll"))?, old);
    deploy(
        author,
        "d3d12.dll",
        &settings(&[("ada_method", "DLSSG"), ("ada_force", "4")]),
    )?;
    assert_eq!(
        runtime_files::installed_package_version(author, "streamline")?,
        None
    );
    for part in [N::FrameGeneration, N::Streamline] {
        part.prepare(group, true, false, &cancel, &mut |_| {})?;
        part.install(group, false, &cancel, &mut |_| {})?;
    }
    let recipe = capture(author)?;
    replay(&targets[1], &recipe, cards::Action::InstallAndApply)?;
    for t in &targets {
        assert!(t.directory.join("d3d12.dll").is_file());
        assert!(
            fs::read_to_string(t.directory.join(ada::CORE))?
                .replace('\r', "")
                .contains("[MFGUNLOCK]\nEarlyLoad=1")
        );
        for component in [N::FrameGeneration, N::Streamline] {
            assert_eq!(
                runtime_files::installed_package_version(t, component.kind())?.as_deref(),
                Some(component.version())
            );
        }
        assert_eq!(
            core::digest(&t.directory.join("sl.interposer.dll"))?,
            "b1d7395aebd7b9722841d64dcf7433680020b6a8e421f851c16d5ba0c2182edf"
        );
        let result = cleanup::clean_outcome_at(t)?;
        assert!(
            result.complete && result.notice.is_none(),
            "{}",
            result.message
        );
        for name in names {
            assert_eq!(core::digest(&t.directory.join(name))?, core::hash(&old));
        }
        assert_eq!(fs::read(t.directory.join("bink2w64.dll"))?, b"original");
        assert_eq!(fs::read_dir(&t.directory)?.count(), names.len() + 2);
    }
    Ok(())
}

#[test]
fn renamed_standalone_can_be_removed_without_reactivating_it() -> Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path();
    let t = recorded_standalone(dir)?;
    let original = dir.join("dxgi.dll");
    let moved = dir.join("dxgi.dll.76470818");
    fs::rename(&original, &moved)?;
    fs::write(
        dir.join("MFGAdaUnlock.session"),
        "936 0 1 134425666826440449",
    )?;
    fs::write(dir.join("MFGUnlock-Core.log"), "fixture")?;
    assert_eq!(core::status_at(&t), "补丁入口已被重命名");
    let status = rtx_fg_manager::deployment::inspect(&game(&t), &cloud::bundled());
    assert_eq!(status.installed, 0);
    assert!(!status.can_apply(ada::SCHEME));
    assert!(status.issues()[0].kind().can_recover());
    assert!(moved.is_file() && !original.exists());
    clean(&t)
}

#[test]
fn renamed_standalone_after_reinstall_uses_the_last_write_not_the_old_creation_time() -> Result<()>
{
    use std::time::{Duration, SystemTime};

    for (name, suffix) in [
        ("version.dll", "2397189020"),
        ("dxgi.dll", "76470818"),
        ("winmm.dll", "827943022"),
        ("dinput8.dll", "4294967295"),
        ("d3d11.dll", "3245651"),
        ("d3d12.dll", "3456789012"),
    ] {
        let root = tempfile::tempdir()?;
        let dir = root.path();
        let t = recorded_entry(dir, name)?;
        let entry = dir.join(name);
        let notice = dir.join(ada::NOTICES);
        let written = SystemTime::now() - Duration::from_secs(5);
        fs::File::options()
            .write(true)
            .open(&notice)?
            .set_modified(written)?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::FileTimesExt;
            let times = fs::FileTimes::new().set_created(written - Duration::from_secs(172));
            fs::File::options()
                .write(true)
                .open(&notice)?
                .set_times(times)?;
        }
        fs::File::options()
            .write(true)
            .open(&entry)?
            .set_modified(written + Duration::from_millis(7))?;
        let moved = dir.join(format!("{name}.{suffix}"));
        fs::rename(&entry, &moved)?;
        assert_eq!(core::status_at(&t), ada::RENAMED, "{name}.{suffix}");
        assert!(moved.exists() && !entry.exists());
        clean(&t)?;
    }
    Ok(())
}

#[test]
#[cfg(windows)]
fn locked_numbered_entry_keeps_ownership_proof_for_retry() -> Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    let root = tempfile::tempdir()?;
    let dir = root.path();
    let t = recorded_standalone(dir)?;
    let moved = dir.join("dxgi.dll.2397189020");
    fs::rename(dir.join("dxgi.dll"), &moved)?;
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&moved)?;
    assert!(cleanup::clean_at(&t).is_err());
    assert!(dir.join(ada::NOTICES).is_file());
    assert_eq!(core::status_at(&t), ada::RENAMED);
    drop(held);
    clean(&t)
}

#[test]
fn standalone_detection_warns_without_changing_the_single_entry_rule() -> Result<()> {
    let root = tempfile::tempdir()?;
    let t = fixture(root.path())?;
    let entries = cloud::bundled().proxies(ada::SCHEME);
    assert_eq!(entries[0], "dxgi.dll");
    assert_eq!(entries.len(), 6);
    assert!(ada::preflight(&t, true, &[]).is_err());
    assert!(ada::preflight(&t, true, &["unrelated.dll".into()]).is_err());
    assert!(ada::preflight(&t, true, &["d3d11.dll".into(), "d3d12.dll".into()]).is_err());
    for name in &entries {
        ada::preflight(&t, true, std::slice::from_ref(name))?;
    }
    fs::write(t.directory.join("HoYoKProtect.sys"), "fixture")?;
    assert!(Route::inspect_with_protection(&t).1);
    for name in ["d3d11.dll", "d3d12.dll"] {
        ada::preflight(&t, true, &[name.into()])?;
        assert!(!t.directory.join(name).exists());
    }
    assert!(ada::preflight(&t, true, &["d3d11.dll".into(), "d3d12.dll".into()]).is_err());
    fs::write(t.directory.join("ReShade64.dll"), "unmanaged")?;
    assert!(ada::preflight(&t, true, &["d3d11.dll".into()]).is_err());
    assert_eq!(fs::read(t.directory.join("HoYoKProtect.sys"))?, b"fixture");
    Ok(())
}

#[test]
fn numbered_backups_and_unrelated_files_stay_when_ownership_is_unclear() -> Result<()> {
    for case in [
        "copy",
        "other",
        "multiple",
        "mixed_width",
        "date",
        "short",
        "overflow",
        "older",
        "later",
        "notice_changed",
        "long",
        "different",
        "unrecorded",
    ] {
        let root = tempfile::tempdir()?;
        let dir = root.path();
        let t = recorded_standalone(dir)?;
        let original = dir.join("dxgi.dll");
        let candidate = dir.join(match case {
            "other" => "version.dll.76470818",
            "long" => "dxgi.dll.76470818.bak",
            "date" => "dxgi.dll.20261224",
            "short" => "dxgi.dll.1",
            "overflow" => "dxgi.dll.4294967296",
            "older" | "later" | "notice_changed" => "dxgi.dll.2397189020",
            _ => "dxgi.dll.76470818",
        });
        if case == "copy" {
            fs::copy(&original, &candidate)?;
        } else {
            fs::rename(&original, &candidate)?;
        }
        if case == "multiple" {
            fs::copy(&candidate, dir.join("dxgi.dll.12341234"))?;
        } else if case == "mixed_width" {
            fs::copy(&candidate, dir.join("dxgi.dll.2397189020"))?;
        } else if matches!(case, "older" | "later") {
            let gap = std::time::Duration::from_secs(600);
            let time = fs::metadata(dir.join(ada::NOTICES))?.modified()?;
            fs::File::options()
                .write(true)
                .open(&candidate)?
                .set_modified(if case == "older" {
                    time - gap
                } else {
                    time + gap
                })?;
        } else if case == "notice_changed" {
            fs::write(dir.join(ada::NOTICES), "not the patch notice")?;
        } else if case == "different" {
            fs::write(&candidate, "different content")?;
        } else if case == "unrecorded" {
            fs::remove_file(dir.join(core::OWN).join(core::MARKER))?;
        }
        let before = fs::read(&candidate)?;
        assert_ne!(core::status_at(&t), "补丁入口已被重命名", "{case}");
        if case != "unrecorded" {
            let result = cleanup::clean_outcome_at(&t)?;
            if case == "notice_changed" {
                // A changed recorded component needs an explicit review. The
                // pending receipt and the unverified DLL must both survive.
                assert!(!result.complete && result.notice.is_none());
                assert!(result.message.contains(ada::NOTICES));
                assert!(core::record(dir)?.unwrap().cache_pending);
                assert_eq!(fs::read(dir.join(ada::NOTICES))?, b"not the patch notice");
            } else if matches!(
                case,
                "multiple" | "mixed_width" | "different" | "older" | "later"
            ) {
                assert!(result.complete && result.notice.is_some(), "{case}");
                let name = candidate.file_name().unwrap().to_str().unwrap();
                assert!(result.message.contains(name));
            }
        } else {
            let _ = cleanup::clean_at(&t);
        }
        assert_eq!(fs::read(&candidate)?, before, "{case}");
        if case == "multiple" {
            assert!(dir.join("dxgi.dll.12341234").is_file());
        } else if case == "mixed_width" {
            assert!(dir.join("dxgi.dll.2397189020").is_file());
        }
    }
    Ok(())
}

#[test]
fn verified_numbered_entry_never_claims_a_second_dll_with_identical_bytes() -> Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path();
    let t = recorded_entry(dir, "version.dll")?;
    let other = dir.join("winmm.dll");
    fs::copy(dir.join("version.dll"), &other)?;
    let moved = dir.join("version.dll.2397189020");
    fs::rename(dir.join("version.dll"), &moved)?;
    assert_eq!(core::status_at(&t), ada::RENAMED);
    let result = cleanup::clean_outcome_at(&t)?;
    assert!(result.complete && result.notice.is_some());
    assert!(result.message.contains("winmm.dll"));
    assert!(!moved.exists());
    assert_eq!(fs::read(&other)?, b"standalone fixture");
    Ok(())
}

#[test]
fn separate_ini_preserves_unmanaged_settings_and_selects_only_one_engine() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let t = fixture(dir.path())?;
    let config = b"[Other]\r\nDoNotChange=foo\r\n[Backend]\r\nSelected=DLSSG\r\n";
    let mut main = config.to_vec();
    let mut core_ini = b"[RenoDX.MFGUnlock]\r\nForceMultiplier=4.000000\r\n".to_vec();
    for (method, flag, backend) in [
        ("Xmx", "1", "DLSSG"),
        ("XeMFG", "0", "XeMFG"),
        ("DLSSG", "0", "DLSSG"),
    ] {
        let v = settings(&[
            ("ada_method", method),
            ("ada_xe_factor", "6"),
            ("ada_language", "en"),
        ]);
        main = ada::configure(&main, &v, false)?;
        core_ini = ada::configure(&core_ini, &v, true)?;
        fs::write(dir.path().join(ada::CONFIG), &main)?;
        fs::write(dir.path().join(ada::CORE), &core_ini)?;
        let s = String::from_utf8(main.clone())?;
        assert!(s.contains("DoNotChange=foo") && s.contains(&format!("Selected={backend}")));
        assert!(s.contains(&format!("XmxGenerator={flag}")));
        assert!(!s.contains("ForceMultiplier"));
        let v = ada::read_at(&t)?;
        assert_eq!(v["ada_method"], method);
        assert_eq!(v["ada_force"], "4");
        assert_eq!(v["ada_xe_factor"], "6");
        assert_eq!(ada::enabled("ada_xe_factor", &v), method == "XeMFG");
        assert_eq!(ada::enabled("ada_force", &v), method != "XeMFG");
    }
    let v = settings(&[("ada_method", "DLSSG"), ("ada_dynamic", "1")]);
    assert!(ada::enabled("ada_target", &v) && !ada::enabled("ada_force", &v));
    for (k, v) in [
        ("ada_method", "Unsupported"),
        ("ada_force", "8"),
        ("ada_language", "en\nLoad=1"),
    ] {
        assert!(ada::configure(config, &settings(&[(k, v)]), false).is_err());
    }
    Ok(())
}

#[test]
fn preflight_protects_foreign_mods_and_private_runtime_files() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let t = fixture(dir.path())?;
    assert_eq!(Route::inspect(&t), Route::PrivateWithSr);
    for file in [
        "ReShade.ini",
        "ReShade64.dll",
        "MFGUnlocker.asi",
        "MFGUnlock-Core.log",
        "MFGAdaUnlock.session",
        "MFGAdaUnlock.starting",
        "MFGAdaUnlock.safe-mode",
    ] {
        let path = dir.path().join(file);
        fs::write(&path, b"existing")?;
        assert!(ada::preflight(&t, true, &["dxgi.dll".into()]).is_err());
        assert_eq!(fs::read(&path)?, b"existing");
        fs::remove_file(path)?;
    }
    let folder = dir.path().join(ada::PRIVATE);
    fs::create_dir(&folder)?;
    fs::write(folder.join("sl.common.dll"), b"foreign")?;
    assert_eq!(Route::inspect(&t), Route::PrivateWithSr);
    assert!(renodx::preflight(&t, Route::PrivateWithSr).is_err());
    fs::write(dir.path().join("libxell.dll"), b"game")?;
    assert!(renodx::intel_preflight(&t).is_err());
    fs::write(dir.path().join("sl.interposer.dll"), b"native")?;
    assert_eq!(Route::inspect(&t), Route::GameStreamline);
    assert!(renodx::preflight(&t, Route::PrivateWithSr).is_err());
    Ok(())
}

#[test]
#[ignore = "requires an isolated cache with the reviewed standalone and runtime ZIPs"]
fn signed_entries_reinstall_apply_share_and_preserve_user_files() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let t = fixture(dir.path())?;
    let catalog = cloud::bundled();
    assert!(
        cloud::prepare(
            &catalog,
            ada::SCHEME,
            2,
            &["dxgi.dll".into(), "version.dll".into()],
            &AtomicBool::new(false),
            |_| {}
        )
        .is_err()
    );
    let ctx = presets::Context::new(
        ada::SCHEME,
        &catalog.scheme_policies[ada::SCHEME],
        &t.game_exe,
    );
    for entry in ada::PROXIES {
        deploy(
            &t,
            entry,
            &settings(&[
                ("ada_force", "4"),
                ("ada_language", "en"),
                ("ada_overlay", "1"),
            ]),
        )?;
        assert!(dir.path().join(entry).is_file());
        assert_eq!(ada::read_at(&t)?["ada_force"], "4");
        let recipe = capture(&t)?;
        assert_eq!(recipe.entries, [entry]);
        assert_eq!(recipe.presets.as_ref().unwrap().values["ada_force"], "4");
        core::apply_parameters_at(&t, &ctx, &settings(&[("ada_force", "6"), ("ada_hdr", "2")]))?;
        assert_eq!(ada::read_at(&t)?["ada_force"], "6");
        deploy(&t, entry, &Values::new())?;
        assert_eq!(ada::read_at(&t)?["ada_force"], "6");
        replay(&t, &recipe, cards::Action::ParametersOnly)?;
        let now = ada::read_at(&t)?;
        assert_eq!(now["ada_force"], "4");
        assert_eq!(now["ada_language"], "en");
        assert_eq!(now["ada_overlay"], "1");
        fs::write(t.directory.join("MFGUnlock-Core.log"), "fixture")?;
        fs::write(t.directory.join("MFGUnlock-Core.log.prev"), "previous")?;
        fs::write(
            t.directory.join("MFGAdaUnlock.session"),
            "936 0 1 134425666826440449",
        )?;
        fs::write(t.directory.join("MFGAdaUnlock.starting"), "936")?;
        fs::write(t.directory.join("MFGAdaUnlock.safe-mode"), "0")?;
        clean(&t)?;
        replay(&t, &recipe, cards::Action::InstallOnly)?;
        let now = ada::read_at(&t)?;
        assert_eq!(now["ada_language"], "zh-CN");
        assert_eq!(now["ada_force"], "0");
        // Exercise both ordinary and renamed uninstalls for each signed host.
        let moved = t.directory.join(format!("{entry}.2397189020"));
        fs::rename(t.directory.join(entry), &moved)?;
        assert_eq!(core::status_at(&t), ada::RENAMED, "{entry}");
        clean(&t)?;
    }
    deploy(&t, "dxgi.dll", &Values::new())?;
    let foreign = dir.path().join("libxell.dll");
    fs::write(&foreign, b"game runtime")?;
    assert!(capture(&t)?.runtimes.unwrap().components.is_empty());
    fs::copy(dir.path().join("dxgi.dll"), dir.path().join("winmm.dll"))?;
    cleanup::clean_at(&t)?;
    assert!(dir.path().join("winmm.dll").exists());
    assert_eq!(fs::read(&foreign)?, b"game runtime");
    fs::remove_file(&foreign)?;
    fs::remove_file(dir.path().join("winmm.dll"))?;
    deploy(&t, "dxgi.dll", &Values::new())?;
    fs::rename(dir.path().join("dxgi.dll"), dir.path().join("version.dll"))?;
    fs::write(dir.path().join("ReShade.ini"), "[User]\nKey=1")?;
    let contents = [
        ("MFGAdaUnlock.session", "936 0 1 134425666826440449 custom"),
        ("MFGAdaUnlock.starting", "private"),
        ("MFGAdaUnlock.safe-mode", "[local]"),
        ("Other.session", "936 0 1 134425666826440449"),
    ];
    for (name, text) in contents {
        fs::write(dir.path().join(name), text)?;
    }
    cleanup::clean_at(&t)?;
    for (name, text) in contents {
        assert_eq!(fs::read_to_string(dir.path().join(name))?, text);
    }
    assert!(!dir.path().join("version.dll").exists());
    assert_eq!(
        fs::read_to_string(dir.path().join("ReShade.ini"))?,
        "[User]\nKey=1"
    );
    Ok(())
}

#[test]
#[ignore = "requires an isolated cache with the reviewed standalone and runtime ZIPs"]
fn signed_missing_dlss_intel_and_neural_author_recipient_roundtrip() -> Result<()> {
    let root = tempfile::tempdir()?;
    let t = fixture(&root.path().join("author"))?;
    let receiver = fixture(&root.path().join("receiver"))?;
    let cancel = AtomicBool::new(false);
    let route = Route::inspect(&t);
    assert_eq!(route, Route::PrivateWithSr);
    let files = renodx::PrivateSet::prepare(&t, route, false, &cancel, &mut |_| {})?;
    deploy(
        &t,
        "version.dll",
        &settings(&[
            ("ada_method", "Xmx"),
            ("ada_force", "4"),
            ("ada_add_fg", "1"),
            ("ada_nr", "1"),
            ("ada_language", "en"),
            ("ada_overlay", "1"),
        ]),
    )?;
    files.install(&t)?;
    let targets = std::slice::from_ref(&t);
    runtime_files::install_version(
        targets,
        "xemfg",
        renodx::INTEL_VERSION,
        false,
        &cancel,
        &mut |_| {},
    )?;
    neural_runtime::install_many(targets, "310.9.16", false, &cancel, &mut |_| {})?;
    assert_eq!(Route::inspect(&t), route);
    assert!(renodx::installed(&t)?);
    let recipe = capture(&t)?;
    let runtimes = recipe.runtimes.as_ref().unwrap();
    let mut kinds = runtimes
        .components
        .iter()
        .map(|c| c.kind.as_str())
        .collect::<Vec<_>>();
    kinds.sort();
    assert_eq!(kinds, ["nr", renodx::KIND, "xell", "xess_fg"]);
    // The game can move its entry after a successful launch, before cleanup.
    fs::rename(
        t.directory.join("version.dll"),
        t.directory.join("version.dll.76470818"),
    )?;
    assert_eq!(core::status_at(&t), ada::RENAMED);
    clean(&t)?;
    replay(&receiver, &recipe, cards::Action::InstallAndApply)?;
    let current = ada::read_at(&receiver)?;
    for (key, val) in [
        ("ada_method", "Xmx"),
        ("ada_force", "4"),
        ("ada_add_fg", "1"),
        ("ada_nr", "1"),
        ("ada_overlay", "0"),
        ("ada_language", "zh-CN"),
    ] {
        assert_eq!(current[key], val, "{key}");
    }
    assert!(
        receiver
            .directory
            .join(ada::PRIVATE)
            .join("sl.dlss.dll")
            .is_file()
    );
    assert!(!receiver.directory.join("sl.interposer.dll").exists());
    runtimes.verify_installed(std::slice::from_ref(&receiver))?;
    let copy = capture(&receiver)?;
    assert_eq!(recipe.presets, copy.presets);
    assert_eq!(recipe.runtimes, copy.runtimes);
    let dest = std::slice::from_ref(&receiver);
    runtime_files::remove_many(dest, renodx::KIND)?;
    assert!(!renodx::installed(&receiver)?);
    assert!(!receiver.directory.join(ada::PRIVATE).exists());
    assert!(receiver.directory.join("version.dll").is_file());
    runtime_files::install_version(
        dest,
        renodx::KIND,
        renodx::VERSION,
        false,
        &cancel,
        &mut |_| {},
    )?;
    runtimes.verify_installed(dest)?;
    clean(&receiver)?;
    replay(&receiver, &recipe, cards::Action::InstallOnly)?;
    assert!(!receiver.directory.join(ada::PRIVATE).exists());
    assert!(!receiver.directory.join("libxell.dll").exists());
    assert!(!receiver.directory.join("nvngx_dlssnr.dll").exists());
    clean(&receiver)?;
    let foreign = receiver.directory.join("libxess_fg.dll");
    fs::write(&foreign, b"unrecognized game DLL")?;
    assert!(replay(&receiver, &recipe, cards::Action::InstallAndApply).is_err());
    assert!(!receiver.directory.join("version.dll").exists());
    assert_eq!(fs::read(&foreign)?, b"unrecognized game DLL");
    Ok(())
}

#[test]
#[ignore = "requires an isolated cache with the reviewed standalone and runtime ZIPs"]
fn signed_recognized_external_set_does_not_change_ownership() -> Result<()> {
    let root = tempfile::tempdir()?;
    let t = fixture(root.path())?;
    let cancel = AtomicBool::new(false);
    deploy(
        &t,
        "dxgi.dll",
        &settings(&[("ada_add_fg", "1"), ("ada_method", "Xmx")]),
    )?;
    let targets = std::slice::from_ref(&t);
    for (k, v) in [
        (renodx::KIND, renodx::VERSION),
        ("xemfg", renodx::INTEL_VERSION),
    ] {
        runtime_files::install_version(targets, k, v, false, &cancel, &mut |_| {})?;
    }
    let author = capture(&t)?;
    let external = [ada::PRIVATE, "libxell.dll", "libxess_fg.dll"];
    let stash = tempfile::tempdir()?;
    for item in external {
        fs::rename(t.directory.join(item), stash.path().join(item))?;
    }
    clean(&t)?;
    for item in external {
        fs::rename(stash.path().join(item), t.directory.join(item))?;
    }
    replay(&t, &author, cards::Action::InstallAndApply)?;
    let copied = capture(&t)?;
    assert_eq!(author.runtimes, copied.runtimes);
    assert!(!runtime_files::inspect(&t, "xemfg").managed);
    cleanup::clean_at(&t)?;
    assert!(
        t.directory
            .join(ada::PRIVATE)
            .join("sl.interposer.dll")
            .is_file()
    );
    assert!(t.directory.join("libxess_fg.dll").is_file());
    assert!(t.directory.join("libxell.dll").is_file());
    Ok(())
}
