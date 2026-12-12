//! Offline installation through the cloud package path, using maintainer-supplied signed fixtures.
use anyhow::{Context, Result, ensure};
use rtx_fg_manager::{
    cleanup, cloud, core, delta, optiscaler_nr, presets, recommendation_presets, rtxmfg_upgrade,
    transfer, upstream040,
};
use std::{fs, path::Path, sync::atomic::AtomicBool};

fn payload(c: &cloud::Catalog, scheme: &str, entry: &str) -> Result<cloud::Prepared> {
    cloud::prepare_with_progress(
        c,
        scheme,
        1,
        &[entry.into()],
        &AtomicBool::new(false),
        |p| {
            assert_ne!(
                p.transfer.phase,
                transfer::Phase::Downloading,
                "fixture cache incomplete"
            );
        },
    )
}

fn install(
    target: &core::DeploymentTarget,
    scheme: &str,
    entry: &str,
    package: cloud::Prepared,
) -> Result<()> {
    let context = presets::Context::new(scheme, &package.policy, &target.game_exe);
    core::deploy_prepared_context_at_with_overrides(
        target,
        &package.backend,
        &[entry.into()],
        None,
        package.files,
        Some(&package.version),
        Some(&context),
        Some(&presets::Values::new()),
        package.upstream_version.as_deref(),
    )?;
    Ok(())
}

#[test]
#[ignore = "requires the staged Encore 2.7.0, OptiScaler 0.10.10 and Streamline archives"]
fn signed_4353_install_share_and_clean() -> Result<()> {
    ensure!(std::env::var("LOCALAPPDATA")?.ends_with("v4353\\test-profile"));
    let catalog = cloud::bundled();
    for (scheme, entry, version) in [
        (optiscaler_nr::SCHEME, "dxgi.dll", "0.10.10"),
        (rtx_fg_manager::encore::SCHEME, "version.dll", "2.7.0"),
    ] {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        let exe = dir.join("GraphicsFixture.exe");
        fs::copy(std::env::current_exe()?, &exe)?;
        let target = core::DeploymentTarget::for_game(&exe);
        let pkg = payload(&catalog, scheme, entry)?;
        assert_eq!(
            pkg.upstream_version.as_deref().unwrap_or(&pkg.version),
            version
        );
        install(&target, scheme, entry, pkg)?;
        assert!(dir.join(entry).is_file());
        if scheme == optiscaler_nr::SCHEME {
            assert!(dir.join("OptiScaler/streamline/sl.dlss_g.dll").is_file());
            assert!(!dir.join("nvngx.dll_dlssnr.dll").exists());
            let context = presets::Context::new(scheme, &catalog.scheme_policies[scheme], &exe);
            core::apply_parameters_at(
                &target,
                &context,
                &presets::Values::from([("ampere_fg_kernel".into(), "Quality".into())]),
            )?;
            fs::write(dir.join("OptiScaler.log"), b"[info] OptiScaler v0.10.10")?;
        }
        let shared = recommendation_presets::capture(&target, &catalog, scheme, version)?;
        shared.validate(scheme, version)?;
        if scheme == optiscaler_nr::SCHEME {
            assert_eq!(shared.values["ampere_fg_kernel"], "Quality");
        }
        let original = dir.join("player.txt");
        fs::write(&original, b"keep")?;
        assert!(cleanup::clean_outcome_at(&target)?.complete);
        assert!(core::record(dir)?.is_none());
        assert_eq!(fs::read(original)?, b"keep");
        assert_eq!(fs::read_dir(dir)?.count(), 2, "{scheme}");
    }
    Ok(())
}

#[test]
#[ignore = "requires the previous catalog and signed Encore 2.5.3/2.7.0 archives"]
fn signed_4353_encore_upgrade_share_reinstall() -> Result<()> {
    use rtx_fg_manager::{encore, encore_components, jsonc::Document};
    let root = std::path::PathBuf::from(std::env::var("RTXFG_COMPONENT_QA")?);
    ensure!(std::env::var("LOCALAPPDATA")?.ends_with("v4353\\test-profile"));
    let old: cloud::Catalog =
        serde_json::from_slice(&fs::read(root.join("before/rust/cloud-catalog.json"))?)?;
    let current = cloud::bundled();
    let scheme = encore::SCHEME;
    let previous = payload(&old, scheme, "version.dll")?;
    assert_eq!(previous.version, "2.5.3");
    let mut stale = old.clone();
    stale.retain_bundled_versions();
    assert_eq!(stale.selected(scheme).version, "2.7.0");
    let tmp = tempfile::tempdir_in(root)?;
    let mut shared_values = None;
    for entry in [
        "version.dll",
        "winhttp.dll",
        "winmm.dll",
        "dinput8.dll",
        "dxgi.dll",
        "rtx-encore.asi",
    ] {
        let pkg = payload(&current, scheme, entry)?;
        assert_eq!(pkg.version, "2.7.0");
        assert_eq!(
            encore::read(&pkg.files[encore::CONFIG])?["rrPerformance"],
            "1"
        );
        let dir = tmp.path().join(entry.replace('.', "-"));
        fs::create_dir(&dir)?;
        let exe = dir.join("GraphicsFixture.exe");
        fs::copy(std::env::current_exe()?, &exe)?;
        let target = core::DeploymentTarget::for_game(&exe);
        let config = dir.join(encore::CONFIG);
        let context = presets::Context::new(scheme, &pkg.policy, &exe);
        let install = |p: &cloud::Prepared, values: &presets::Values, intel| {
            encore_components::deploy(
                &target,
                p,
                &[entry.to_owned()],
                p.files.clone(),
                &context,
                values,
                encore_components::Components {
                    patch: true,
                    intel,
                    sr: false,
                    rr: false,
                    fg: false,
                    nr: false,
                    streamline: false,
                    added_fg: false,
                },
            )
        };
        let empty = presets::Values::new();
        if entry == "version.dll" {
            install(&previous, &empty, true)?;
            let bytes = encore::configure_for_version(
                &fs::read(&config)?,
                &presets::Values::from([("dlssRrPreset".into(), "f".into())]),
                Some("2.5.3"),
            )?;
            let bytes = Document::parse(&bytes)?.set(
                &["dlssPresets".into(), "rrEncore192".into()],
                serde_json::json!(false),
            )?;
            fs::write(&config, bytes)?;
            install(&pkg, &empty, false)?;
            assert!(dir.join(encore::INTEL_FILES[0]).is_file());
            let snapshot = recommendation_presets::capture(&target, &current, scheme, "2.7.0")?;
            snapshot.validate(scheme, "2.7.0")?;
            assert_eq!(snapshot.values["rrPerformance"], "0");
            assert_eq!(snapshot.values["dlssRrPreset"], "f");
            assert_eq!(snapshot.defaults["rrPerformance"], "1");
            shared_values = Some(snapshot.values);
        } else {
            install(&pkg, shared_values.as_ref().unwrap(), false)?;
            assert!(!dir.join(encore::INTEL_FILES[0]).exists());
        }
        assert_eq!(
            core::hash(&fs::read(dir.join(entry))?),
            core::hash(&pkg.files[entry])
        );
        let bytes = fs::read(&config)?;
        assert!(!String::from_utf8_lossy(&bytes).contains("rrEncore192"));
        let read = encore::read_for_version(&bytes, Some("2.7.0"))?;
        assert_eq!(read["rrPerformance"], "0");
        assert_eq!(read["dlssRrPreset"], "f");
        fs::create_dir_all(dir.join("rtx-encore-logs"))?;
        fs::write(
            dir.join("rtx-encore-logs/rtx-encore.log"),
            b"RTX Encore 2.7.0",
        )?;
        fs::write(dir.join("keep.txt"), b"unrelated")?;
        assert!(cleanup::clean_outcome_at(&target)?.complete);
        assert!(!dir.join(core::OWN).exists());
        assert_eq!(fs::read_dir(&dir)?.count(), 2, "{entry}");
        if entry == "version.dll" {
            install(&pkg, &empty, false)?;
            let fresh = encore::read(&fs::read(&config)?)?;
            assert_eq!(fresh["rrPerformance"], "1");
            assert_eq!(fresh["dlssRrPreset"], "game");
            assert!(cleanup::clean_outcome_at(&target)?.complete);
        }
        assert_eq!(fs::read(dir.join("keep.txt"))?, b"unrelated");
        println!("verified {entry}");
    }
    Ok(())
}

#[test]
#[ignore = "requires the 4.3.49 signed fixture cache and the previous catalog"]
fn signed_upgrade_share_and_uninstall() -> Result<()> {
    ensure!(std::env::var("LOCALAPPDATA")?.ends_with("v4349\\test-profile"));
    let previous: cloud::Catalog =
        serde_json::from_slice(&fs::read(std::env::var("RTXFG_4349_PREVIOUS")?)?)?;
    let current = cloud::bundled();
    let cases = [
        (upstream040::SCHEME, "version.dll", Some("0.4.2"), "0.4.3"),
        (
            cloud::DELTA_041_SCHEME,
            "version.dll",
            Some("0.4.2"),
            "0.4.3",
        ),
        (
            rtxmfg_upgrade::SCHEME,
            "version.dll",
            Some("1.7.2"),
            "1.7.3",
        ),
        (optiscaler_nr::SCHEME, "dxgi.dll", Some("0.9.98"), "0.10.0"),
    ];
    for (scheme, entry, old_version, new_version) in cases {
        let temp = tempfile::tempdir()?;
        let is_delta = scheme == cloud::DELTA_041_SCHEME;
        let folder = if is_delta {
            temp.path().join("DeltaForce/Binaries/Win64")
        } else {
            temp.path().to_owned()
        };
        fs::create_dir_all(&folder)?;
        let dir = folder.as_path();
        let exe_name = if is_delta {
            delta::GAME
        } else {
            "GraphicsFixture.exe"
        };
        let exe = dir.join(exe_name);
        fs::copy(std::env::current_exe()?, &exe)?;
        let target = core::DeploymentTarget::for_game(&exe);
        if let Some(old_version) = old_version {
            let old = payload(&previous, scheme, entry)?;
            assert_eq!(old.version, old_version);
            install(&target, scheme, entry, old)?;
            if scheme == upstream040::SCHEME || is_delta {
                let context =
                    presets::Context::new(scheme, &previous.scheme_policies[scheme], &exe);
                core::apply_parameters_at(
                    &target,
                    &context,
                    &presets::Values::from([("optimized".into(), "2".into())]),
                )?;
            }
        }
        let new = payload(&current, scheme, entry)?;
        assert_eq!(new.version, new_version);
        if scheme == optiscaler_nr::SCHEME && old_version.is_some() {
            // Standalone OptiScaler changes versions via uninstall then install.
            // A direct replacement must preserve the old installation and settings.
            let original_ini = fs::read(dir.join(optiscaler_nr::CONFIG))?;
            let attempt = install(&target, scheme, entry, payload(&current, scheme, entry)?);
            assert!(attempt.unwrap_err().to_string().contains("先卸载"));
            let old = core::record(dir)?.context("Previous OptiScaler record lost")?;
            assert_eq!(old.payload_version.as_deref(), old_version);
            assert_eq!(fs::read(dir.join(optiscaler_nr::CONFIG))?, original_ini);
            assert!(cleanup::clean_outcome_at(&target)?.complete);
        }
        install(&target, scheme, entry, new)?;
        let installed = core::record(dir)?.context("Missing deployment record")?;
        assert_eq!(installed.payload_version.as_deref(), Some(new_version));
        if scheme == upstream040::SCHEME || is_delta {
            assert!(
                upstream040::RR_COMPONENTS
                    .iter()
                    .all(|name| dir.join(name).is_file())
            );
            let context = presets::Context::new(scheme, &current.scheme_policies[scheme], &exe);
            core::apply_parameters_at(
                &target,
                &context,
                &presets::Values::from([("rr_mode".into(), "Mixed".into())]),
            )?;
            let version = installed.upstream_version.as_deref().unwrap_or(new_version);
            if is_delta {
                assert_eq!(version, delta::DELTA_043);
                core::apply_parameters_at(
                    &target,
                    &context,
                    &presets::Values::from([
                        ("fg_engine".into(), "DLSS".into()),
                        ("max_generated_frames".into(), "5".into()),
                    ]),
                )?;
                let ini = fs::read_to_string(dir.join(core::INI))?;
                assert!(ini.contains("DeltaForceGeneratedFrames=5"));
                assert!(ini.contains("DeltaForcePrivateStreamline=1"));
            }
            let snap = recommendation_presets::capture(&target, &current, scheme, version)?;
            snap.validate(scheme, version)?;
            assert_eq!(snap.values["optimized"], "2");
            assert_eq!(snap.values["rr_mode"], "Mixed");
        } else if scheme == optiscaler_nr::SCHEME {
            assert!(
                dir.join(Path::new("OptiScaler/streamline/sl.dlss_g.dll"))
                    .is_file()
            );
            assert!(!dir.join("nvngx.dll_dlssnr.dll").exists());
            let ini = fs::read_to_string(dir.join(optiscaler_nr::CONFIG))?;
            assert!(ini.contains("LinuxCuModuleBridge=auto"));
            fs::write(dir.join("OptiScaler.log"), b"OptiScaler v0.10.0\n")?;
        }
        fs::write(dir.join("user.txt"), b"keep")?;
        assert!(cleanup::clean_outcome_at(&target)?.complete, "{scheme}");
        assert!(core::record(dir)?.is_none());
        let mut remaining = fs::read_dir(dir)?
            .map(|e| e.map(|e| e.file_name()))
            .collect::<std::io::Result<Vec<_>>>()?;
        remaining.sort();
        assert_eq!(remaining, [exe_name, "user.txt"], "{scheme}");
    }
    Ok(())
}
