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
    let pkg = cloud::prepare_for_host(
        c,
        scheme,
        1,
        &[entry.to_string()],
        t.mfg_host_entry != rtx_fg_manager::mfg_nightly::EXISTING_ONLY,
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
                let host = latest
                    .selected(id)
                    .files
                    .iter()
                    .find(|f| f.name == "OptiScaler.dll")
                    .unwrap();
                assert_eq!(core::digest(&dir.join("winmm.dll"))?, host.sha256);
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
