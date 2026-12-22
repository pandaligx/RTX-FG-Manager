//! Opt-in offline tests. Preload the verified archives in an isolated profile.
//! Use copies of this test runner as PE fixtures. No plugin or game is executed.
#![cfg(windows)]
use anyhow::{Context, Result, ensure};
use rtx_fg_manager::{
    cleanup, cloud, core, delta, mfg_plugin, optiscaler_nr, presets, recommendation_presets,
    rtxmfg, rtxmfg_upgrade, runtime_files::opti_accel, transfer,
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
            recommendation_presets::capture(&t, &c, id, "1.8.0")?.validate(id, "1.8.0")?;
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
#[ignore = "requires the signed MFG 1.8.0 and OptiScaler assets on an RTX test machine"]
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
#[ignore = "requires the signed local 1.7.3 and 1.8.0 archives"]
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
                let snapshot =
                    recommendation_presets::capture(&t, &c, id, ver).context("capture")?;
                snapshot.validate(id, ver).context("share")?;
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
        total >= 39 && failures.is_empty(),
        "{} / {total} failed: {}",
        failures.len(),
        failures.join("\n")
    );
    Ok(())
}
