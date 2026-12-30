//! Synthetic filesystem/configuration tests. No game DLL is loaded or GPU used.
use anyhow::Result;
use rtx_fg_manager::{
    cleanup, cloud, core, deployment, encore, encore_upgrade, presets, scanner, transfusion,
};
use std::{collections::BTreeMap, fs};

fn pe(dll: bool, identity: u8) -> Vec<u8> {
    let mut bytes = vec![0; 512];
    bytes[..2].copy_from_slice(b"MZ");
    bytes[60..64].copy_from_slice(&128u32.to_le_bytes());
    bytes[128..132].copy_from_slice(b"PE\0\0");
    bytes[132..134].copy_from_slice(&0x8664u16.to_le_bytes());
    bytes[148..150].copy_from_slice(&240u16.to_le_bytes());
    bytes[150..152].copy_from_slice(&(if dll { 0x2000u16 } else { 2 }).to_le_bytes());
    bytes[152..154].copy_from_slice(&0x20bu16.to_le_bytes());
    bytes[511] = identity;
    bytes
}

fn context(profile: &str) -> presets::Context {
    presets::Context {
        scheme: encore_upgrade::SCHEME.into(),
        profile: profile.into(),
        delta: false,
        delta_capable: false,
        delta_six: false,
    }
}

fn fixture(custom: bool) -> Result<(tempfile::TempDir, core::DeploymentTarget)> {
    let temp = tempfile::tempdir()?;
    let exe = temp.path().join("RTXFG-Encore-Transaction-Test.exe");
    fs::write(&exe, pe(false, 0))?;
    let target = if custom {
        let folder = temp.path().join("独立插件目录");
        fs::create_dir(&folder)?;
        core::DeploymentTarget::custom(&exe, &folder)
    } else {
        core::DeploymentTarget::for_game(&exe)
    };
    Ok((temp, target))
}

fn old_install(target: &core::DeploymentTarget) -> Result<()> {
    core::deploy_prepared_context_at(
        target, transfusion::BACKEND, &["version.dll".into()], None,
        BTreeMap::from([
            ("version.dll".into(), pe(true, 1)),
            (transfusion::CONFIG.into(), b"\xef\xbb\xbf{\r\n// keep my settings\r\n\"configVersion\":3,\"frameGeneration\":{\"mode\":\"fixed\",\"multiplier\":3,\"dynamicTargetFrameRate\":237},\"overlay\":{\"showOverlay\":true},\"menuState\":{\"menuKey\":123},\"vendor\":{\"keep\":true}}".to_vec()),
        ]), Some("1.4.5"), Some(&context(transfusion::PROFILE)),
    )?;
    Ok(())
}

fn ordered_ownership_rounds(rounds: usize) -> Result<()> {
    let (_one, a) = fixture(false)?;
    let (_two, b) = fixture(true)?;
    let guard = a.directory.join("unrelated.ini");
    fs::write(&guard, b"unchanged")?;
    for _ in 0..rounds {
        // Two different games must be installable at the same time.
        let ready = std::sync::Barrier::new(2);
        std::thread::scope(|scope| -> Result<()> {
            let other = scope.spawn(|| {
                ready.wait();
                install_120(&b)
            });
            ready.wait();
            install_120(&a)?;
            other.join().unwrap()?;
            Ok(())
        })?;
        let config = fs::read(a.directory.join(encore::CONFIG))?;
        let locked = rtx_fg_manager::win::game_lock(&a.directory)?;
        // Both public operations run on a different thread from the holder.
        // Windows named mutexes can otherwise be re-entered on the same thread.
        std::thread::scope(|scope| -> Result<()> {
            let repeat = scope.spawn(|| install_120(&a));
            let uninstall = scope.spawn(|| cleanup::clean_at(&a));
            cleanup::clean_at(&b)?;
            for result in [repeat.join().unwrap(), uninstall.join().unwrap()] {
                assert!(
                    result
                        .unwrap_err()
                        .to_string()
                        .contains("另一个管理器正在操作该游戏")
                );
            }
            Ok(())
        })?;
        assert_eq!(fs::read(a.directory.join(encore::CONFIG))?, config);
        assert!(!b.directory.join("version.dll").exists());
        drop(locked);
        cleanup::clean_at(&a)?;
        for target in [&a, &b] {
            assert!(core::record(&target.directory)?.is_none());
            assert!(!target.directory.join("version.dll").exists());
            assert!(!target.directory.join(encore::CONFIG).exists());
        }
        assert_eq!(fs::read(&guard)?, b"unchanged");
    }
    Ok(())
}

#[test]
fn separate_games_make_progress_while_same_directory_is_exclusive() -> Result<()> {
    ordered_ownership_rounds(1)
}

#[test]
#[ignore = "extended filesystem race with two isolated games"]
fn repeated_concurrent_install_and_restore() -> Result<()> {
    ordered_ownership_rounds(100)
}

#[test]
fn encore_full_uninstall_removes_empty_workspace_and_allows_reinstall() -> Result<()> {
    for custom in [false, true] {
        let (_temp, target) = fixture(custom)?;
        for _ in 0..2 {
            install_120(&target)?;
            let own = target.directory.join(core::OWN);
            assert!(own.join("cache").is_dir() && own.join("logs").is_dir());
            fs::write(own.join("logs/frame_timing.txt"), b"old managed log")?;
            let logs = target.directory.join("rtx-encore-logs");
            fs::create_dir(&logs)?;
            fs::write(logs.join("rtx-encore.log"), b"session")?;
            assert!(cleanup::clean_outcome_at(&target)?.complete);
            assert!(!own.exists(), "empty manager workspace must be removed");
            assert!(!target.directory.join(encore::CONFIG).exists());
            assert!(!logs.exists());
            assert!(!target.directory.join("rtx-encore-runtimes").exists());
            assert_eq!(core::status_at(&target), "未部署");
        }
    }
    Ok(())
}

#[test]
fn full_uninstall_keeps_unknown_files_and_backups_but_prunes_empty_children() -> Result<()> {
    let (_temp, target) = fixture(false)?;
    install_120(&target)?;
    let own = target.directory.join(core::OWN);
    fs::write(own.join("original.dll.backup"), b"original backup")?;
    let logs = target.directory.join("rtx-encore-logs");
    fs::create_dir(&logs)?;
    fs::write(logs.join("rtx-encore.log"), b"session")?;
    fs::write(logs.join("manual-capture.csv"), b"keep capture")?;
    assert!(cleanup::clean_outcome_at(&target)?.complete);
    assert!(core::record(&target.directory)?.is_none());
    assert!(!own.join("cache").exists() && !own.join("logs").exists());
    assert_eq!(
        fs::read(own.join("original.dll.backup"))?,
        b"original backup"
    );
    assert_eq!(fs::read(logs.join("manual-capture.csv"))?, b"keep capture");
    assert!(!target.directory.join(encore::CONFIG).exists());
    install_120(&target)?;
    assert!(cleanup::clean_outcome_at(&target)?.complete);
    assert_eq!(
        fs::read(own.join("original.dll.backup"))?,
        b"original backup"
    );
    Ok(())
}

fn encore_files(proxy: &str) -> BTreeMap<String, Vec<u8>> {
    BTreeMap::from([
        (proxy.into(), pe(true, 2)),
        (encore::CONFIG.into(), br#"{"configVersion":4,"frameGeneration":{"mode":"game","multiplier":4},"overlay":{"showOverlay":false}}"#.to_vec()),
        (encore::NOTICES.into(), b"RTX Encore third-party license notices fixture\n".to_vec()),
    ])
}

fn install_120(target: &core::DeploymentTarget) -> Result<String> {
    let mut files = encore_files("version.dll");
    files.insert("version.dll".into(), pe(true, 3));
    for name in encore::INTEL_FILES {
        files.insert(
            name.into(),
            if name.ends_with(".dll") {
                pe(true, 9)
            } else {
                b"Intel license".to_vec()
            },
        );
    }
    core::deploy_prepared_context_at_with_overrides(
        target,
        encore::BACKEND,
        &["version.dll".into()],
        None,
        files,
        Some("1.2.0"),
        Some(&context(encore::PROFILE)),
        None,
        Some("1.2.0"),
    )
}

#[test]
fn encore130_multi_directory_upgrade_keeps_individual_settings_and_cleans_owned_files() -> Result<()>
{
    let (_temp, first) = fixture(false)?;
    let plugin = first.directory.join("plugins");
    fs::create_dir(&plugin)?;
    let second = core::DeploymentTarget::custom(&first.game_exe, &plugin);
    for (i, target) in [&first, &second].into_iter().enumerate() {
        install_120(target)?;
        let bytes = format!(
            "{{\n// directory {i}\n\"configVersion\":4,\"neuralRendering\":{{\"core\":{{\"nrEngine\":\"opendlss\",\"nrEnabled\":true}},\"appearance\":{{\"nrIntensity\":{}}}}},\"menuState\":{{\"menuKey\":36}},\"vendor\":{i}}}",
            if i == 0 { "0.5" } else { "1.5" }
        );
        fs::write(target.directory.join(encore::CONFIG), bytes)?;
        fs::write(
            target.directory.join("other-plugin.dll"),
            b"keep unrelated plugin",
        )?;
    }
    for target in [&first, &second] {
        let mut files = encore_files("version.dll");
        files.insert("version.dll".into(), pe(true, 4));
        for name in encore::INTEL_FILES {
            files.insert(
                name.into(),
                if name.ends_with(".dll") {
                    pe(true, 9)
                } else {
                    b"Intel license".to_vec()
                },
            );
        }
        let message = core::deploy_prepared_context_at_with_overrides(
            target,
            encore::BACKEND,
            &["version.dll".into()],
            None,
            files,
            Some("1.3.0"),
            Some(&context(encore::PROFILE)),
            None,
            Some("1.3.0"),
        )?;
        assert!(message.contains("OpenNR"));
        assert!(core::status_at(target).starts_with("已部署"));
        let path = target.directory.join(encore::CONFIG);
        let current = fs::read(&path)?;
        assert_eq!(encore::read(&current)?["nrEnabled"], "0");
        assert_eq!(encore::read(&current)?["menuKey"], "36");
        core::apply_parameters_at(
            target,
            &context(encore::PROFILE),
            &BTreeMap::from([
                ("nrEnabled".into(), "1".into()),
                ("nrFoveation".into(), "1".into()),
            ]),
        )?;
        assert_eq!(encore::read(&fs::read(path)?)?["nrEnabled"], "1");
    }
    assert_eq!(
        encore::read(&fs::read(first.directory.join(encore::CONFIG))?)?["nrIntensity"],
        "0.5"
    );
    assert_eq!(
        encore::read(&fs::read(second.directory.join(encore::CONFIG))?)?["nrIntensity"],
        "1.5"
    );
    for target in [&second, &first] {
        assert!(cleanup::clean_outcome_at(target)?.complete);
        assert!(!target.directory.join(encore::CONFIG).exists());
        assert_eq!(
            fs::read(target.directory.join("other-plugin.dll"))?,
            b"keep unrelated plugin"
        );
    }
    Ok(())
}

#[test]
fn intel_private_runtimes_upgrade_preserve_config_and_uninstall_by_ownership() -> Result<()> {
    for upgrade_old in [false, true] {
        let (_temp, target) = fixture(false)?;
        if upgrade_old {
            let mut old_files = encore_files("version.dll");
            old_files.insert(encore::CONFIG.into(), br#"{"configVersion":4,"frameGeneration":{"mode":"game","multiplier":4,"flipMeteringBypass":false},"unknown":true}"#.to_vec());
            core::deploy_prepared_context_at_with_overrides(
                &target,
                encore::BACKEND,
                &["version.dll".into()],
                None,
                old_files,
                Some("1.1.4"),
                Some(&context(encore::PROFILE)),
                None,
                Some("1.1.4"),
            )?;
        }
        let config = target.directory.join(encore::CONFIG);
        let old = if upgrade_old {
            Some(fs::read(&config)?)
        } else {
            None
        };
        fs::write(
            target.directory.join("libxess.dll"),
            b"game original Intel runtime",
        )?;
        install_120(&target)?;
        if let Some(before) = old {
            assert_eq!(fs::read(&config)?, before);
        }
        let record = core::record(&target.directory)?.unwrap();
        record.validate()?;
        assert_eq!(record.hashes.len(), 7);
        for name in encore::INTEL_FILES {
            assert!(target.directory.join(name).is_file());
        }
        let logs = target.directory.join("rtx-encore-logs");
        fs::create_dir_all(&logs)?;
        fs::write(logs.join("rtx-encore_frames_12345.jsonl"), b"generated")?;
        fs::write(logs.join("rtx-encore_frames_user.jsonl"), b"manual")?;
        assert!(cleanup::clean_outcome_at(&target)?.complete);
        for name in encore::INTEL_FILES {
            assert!(!target.directory.join(name).exists());
        }
        assert!(!target.directory.join("rtx-encore-runtimes").exists());
        assert!(!logs.join("rtx-encore_frames_12345.jsonl").exists());
        assert_eq!(
            fs::read(logs.join("rtx-encore_frames_user.jsonl"))?,
            b"manual"
        );
        assert_eq!(
            fs::read(target.directory.join("libxess.dll"))?,
            b"game original Intel runtime"
        );
    }
    Ok(())
}

#[test]
fn intel_unknown_or_replaced_runtime_is_not_overwritten_or_deleted() -> Result<()> {
    let (_temp, target) = fixture(false)?;
    upgrade(&target, "version.dll", &BTreeMap::new())?;
    let path = target.directory.join(encore::INTEL_FILES[0]);
    fs::create_dir_all(path.parent().unwrap())?;
    fs::write(&path, b"user runtime")?;
    assert!(install_120(&target).is_err());
    assert_eq!(fs::read(&path)?, b"user runtime");
    fs::remove_file(&path)?;
    install_120(&target)?;
    fs::write(&path, b"changed after installation")?;
    assert!(!cleanup::clean_outcome_at(&target)?.complete);
    assert_eq!(fs::read(&path)?, b"changed after installation");
    assert!(!target.directory.join(encore::INTEL_FILES[1]).exists());
    let plan = rtx_fg_manager::cleanup_pending::prepare_at(&target, None)?;
    assert_eq!(plan.paths().collect::<Vec<_>>(), vec![path.as_path()]);
    rtx_fg_manager::cleanup_pending::delete_confirmed(&plan)?;
    assert!(cleanup::retry_pending_at(&target)?.complete);
    assert!(!target.directory.join("rtx-encore-runtimes").exists());
    assert!(core::record(&target.directory)?.is_none());
    Ok(())
}

fn upgrade(
    target: &core::DeploymentTarget,
    proxy: &str,
    overrides: &presets::Values,
) -> Result<String> {
    core::deploy_prepared_context_at_with_overrides(
        target,
        encore::BACKEND,
        &[proxy.into()],
        None,
        encore_files(proxy),
        Some("1.0.0"),
        Some(&context(encore::PROFILE)),
        Some(overrides),
        Some("1.0.0-beta.2"),
    )
}

#[test]
fn migration_keeps_disk_settings_and_comments_and_accepts_only_explicit_overrides() -> Result<()> {
    let (_temp, target) = fixture(true)?;
    old_install(&target)?;
    let old_config = target.directory.join(transfusion::CONFIG);
    // A game-side edit after installation is legitimate, even though the
    // installation record still has the first configuration digest.
    let edited = String::from_utf8(fs::read(&old_config)?[3..].to_vec())?.replace("237", "165");
    fs::write(&old_config, edited.as_bytes())?;
    fs::write(
        target.directory.join("other-plugin.dll"),
        b"keep unrelated mod",
    )?;
    upgrade(
        &target,
        "dinput8.dll",
        &BTreeMap::from([("tf_target".into(), "144".into())]),
    )?;
    let text = fs::read_to_string(target.directory.join(encore::CONFIG))?;
    assert!(text.contains("// keep my settings\r\n"));
    assert!(text.contains("\"vendor\":{\"keep\":true}"));
    assert!(text.contains("\"menuKey\":123"));
    let values = encore::read(text.as_bytes())?;
    assert_eq!(values["tf_mode"], "3");
    assert_eq!(values["tf_target"], "144");
    assert_eq!(values["tf_overlay"], "1");
    assert!(!old_config.exists());
    assert!(!target.directory.join("version.dll").exists());
    assert_eq!(fs::read(target.directory.join("dinput8.dll"))?, pe(true, 2));
    assert_eq!(
        fs::read(target.directory.join("other-plugin.dll"))?,
        b"keep unrelated mod"
    );
    let record = core::record(&target.directory)?.unwrap();
    assert_eq!(record.backend, encore::BACKEND);
    assert_eq!(record.upstream_version.as_deref(), Some("1.0.0-beta.2"));
    assert_eq!(record.game_exe.as_deref(), target.game_exe.to_str());
    assert_eq!(record.hashes.len(), 3);
    assert!(!encore_upgrade::has_pending(&target.directory)?);
    assert!(core::status_at(&target).contains("1.0.0-beta.2"));
    Ok(())
}

#[test]
fn stable_scheme_id_does_not_apply_new_protocol_or_mislabel_old_dll() -> Result<()> {
    let (_temp, target) = fixture(false)?;
    old_install(&target)?;
    let before = fs::read(target.directory.join(transfusion::CONFIG))?;
    assert!(
        core::apply_parameters_at(&target, &context(encore::PROFILE), &BTreeMap::new()).is_err()
    );
    assert_eq!(
        fs::read(target.directory.join(transfusion::CONFIG))?,
        before
    );
    let mut catalog = cloud::bundled();
    catalog
        .scheme_policies
        .get_mut(encore_upgrade::SCHEME)
        .unwrap()
        .parameter_profile = encore::PROFILE.into();
    for p in &mut catalog.packages {
        if p.scheme_id == encore_upgrade::SCHEME {
            p.label = "RTX Encore · future release".into();
        }
    }
    let game = scanner::Game {
        exe: target.game_exe.display().to_string(),
        ..Default::default()
    };
    let snapshot = deployment::inspect(&game, &catalog);
    assert!(snapshot.details[0].contains("DLSSG-Transfusion · 1.4.5.3"));
    assert!(!snapshot.details[0].contains("future release"));
    assert!(!snapshot.can_apply(encore_upgrade::SCHEME));
    upgrade(&target, "version.dll", &BTreeMap::new())?;
    let snapshot = deployment::inspect(&game, &catalog);
    assert!(snapshot.can_apply(encore_upgrade::SCHEME));
    assert!(snapshot.details[0].contains("1.0.0-beta.2"));
    Ok(())
}

#[test]
fn repeated_encore_install_uses_latest_disk_document_and_does_not_replace_dll() -> Result<()> {
    let (_temp, target) = fixture(false)?;
    upgrade(&target, "version.dll", &BTreeMap::new())?;
    let config = target.directory.join(encore::CONFIG);
    let updated = encore::configure(
        &fs::read(&config)?,
        &BTreeMap::from([
            ("tf_mode".into(), "3".into()),
            ("tf_target".into(), "237".into()),
        ]),
    )?;
    fs::write(&config, &updated)?;
    upgrade(&target, "version.dll", &BTreeMap::new())?;
    assert_eq!(fs::read(&config)?, updated);
    upgrade(
        &target,
        "version.dll",
        &BTreeMap::from([("tf_overlay".into(), "1".into())]),
    )?;
    let values = encore::read(&fs::read(&config)?)?;
    assert_eq!(values["tf_mode"], "3");
    assert_eq!(values["tf_target"], "237");
    assert_eq!(values["tf_overlay"], "1");
    let mut different = encore_files("version.dll");
    different.insert("version.dll".into(), pe(true, 3));
    assert!(
        core::deploy_prepared_context_at_with_overrides(
            &target,
            encore::BACKEND,
            &["version.dll".into()],
            None,
            different.clone(),
            Some("1.0.0"),
            Some(&context(encore::PROFILE)),
            None,
            Some("1.0.0-beta.2"),
        )
        .is_err()
    );
    assert_eq!(fs::read(target.directory.join("version.dll"))?, pe(true, 2));
    let before_upgrade = fs::read(&config)?;
    core::deploy_prepared_context_at_with_overrides(
        &target,
        encore::BACKEND,
        &["version.dll".into()],
        None,
        different,
        Some("1.0.0"),
        Some(&context(encore::PROFILE)),
        None,
        Some("1.0.0-beta.3"),
    )?;
    assert_eq!(fs::read(target.directory.join("version.dll"))?, pe(true, 3));
    assert_eq!(fs::read(&config)?, before_upgrade);
    Ok(())
}

#[test]
fn supported_entries_deploy_prepared_bytes_and_bink_originals_survive_removal() -> Result<()> {
    for proxy in encore::ENTRIES {
        let (_temp, target) = fixture(false)?;
        let hooked = match proxy {
            "binkw64.dll" => Some("binkw64Hooked.dll"),
            "bink2w64.dll" => Some("bink2w64Hooked.dll"),
            _ => None,
        };
        if let Some(name) = hooked {
            assert!(upgrade(&target, proxy, &BTreeMap::new()).is_err());
            fs::write(target.directory.join(name), pe(true, 7))?;
        }
        upgrade(&target, proxy, &BTreeMap::new())?;
        assert_eq!(fs::read(target.directory.join(proxy))?, pe(true, 2));
        assert!(target.directory.join(encore::NOTICES).is_file());
        cleanup::clean_outcome_at(&target)?;
        assert!(!target.directory.join(proxy).exists());
        assert!(!target.directory.join(encore::CONFIG).exists());
        assert!(!target.directory.join(encore::NOTICES).exists());
        if let Some(name) = hooked {
            assert_eq!(fs::read(target.directory.join(name))?, pe(true, 7));
        }
    }
    assert!(core::deployment_names(encore::BACKEND, &["unknown.asi".into()]).is_err());
    assert!(
        core::deployment_names(encore::BACKEND, &["version.dll".into(), "dxgi.dll".into()]).is_ok()
    );
    Ok(())
}

#[test]
fn unknown_files_and_changed_old_dll_block_upgrade_without_touching_originals() -> Result<()> {
    for collision in [encore::CONFIG, encore::NOTICES, "dinput8.dll"] {
        let (_temp, target) = fixture(false)?;
        old_install(&target)?;
        let marker = target.directory.join(core::OWN).join(core::MARKER);
        let before = fs::read(&marker)?;
        fs::write(target.directory.join(collision), b"unrelated user file")?;
        assert!(upgrade(&target, "dinput8.dll", &BTreeMap::new()).is_err());
        assert_eq!(fs::read(&marker)?, before);
        assert_eq!(fs::read(target.directory.join("version.dll"))?, pe(true, 1));
        assert_eq!(
            fs::read(target.directory.join(collision))?,
            b"unrelated user file"
        );
        assert!(!encore_upgrade::has_pending(&target.directory)?);
    }
    let (_temp, target) = fixture(false)?;
    old_install(&target)?;
    fs::write(target.directory.join("version.dll"), pe(true, 8))?;
    assert!(upgrade(&target, "version.dll", &BTreeMap::new()).is_err());
    assert_eq!(fs::read(target.directory.join("version.dll"))?, pe(true, 8));
    Ok(())
}

#[test]
fn cleanup_retains_modified_notice_and_unrecognized_files_inside_logs() -> Result<()> {
    let (_temp, target) = fixture(false)?;
    upgrade(&target, "version.dll", &BTreeMap::new())?;
    fs::write(
        target.directory.join(encore::NOTICES),
        b"user edited notices",
    )?;
    let logs = target.directory.join("rtx-encore-logs");
    fs::create_dir(&logs)?;
    fs::write(logs.join("rtx-encore.log"), b"owned session")?;
    fs::write(logs.join("rtx-encore-status.json"), b"{}")?;
    fs::write(logs.join("rtx-encore_perf.csv"), b"owned metrics")?;
    let trace = "rtx-encore_xefg-timing-3536.csv";
    let trace_header = b"# RTX Encore XeFG timing trace, schema 2. QPC ticks\n";
    fs::write(logs.join(trace), trace_header)?;
    let retained_traces: [(&str, &[u8]); 6] = [
        ("rtx-encore_xefg-timing-7.csv", b"mine"),
        (
            "rtx-encore_xefg-timing-8.csv",
            b"user data with a long header, not an Encore trace",
        ),
        ("rtx-encore_xefg-timing-0.csv", trace_header),
        ("rtx-encore_xefg-timing-4294967296.csv", trace_header),
        ("rtx-encore_xefg-timing-hello.csv", trace_header),
        ("rtx-encore_xefg-timing-3536.csv.bak", trace_header),
    ];
    for (name, contents) in retained_traces {
        fs::write(logs.join(name), contents)?;
    }
    let rotated = "rtx-encore.log.previous-20261009-015707-625-12888.log";
    fs::write(logs.join(rotated), b"owned rotated session")?;
    let dump = "rtx-encore-13512-134365138303574349.dump1.dmp";
    fs::write(logs.join(dump), b"generated crash dump")?;
    let extra = [
        "rtx-encore.gpu-bootstrap.log",
        "rtx-encore.log.previous-legacy.log",
        "rtx-encore-13512-134365138303574349.calls.log",
        "rtx-encore-13512-134365138303574349.exit.dmp",
        "rtx-encore-13512-134365138303574349.gpu.dmp",
        "rtx-encore-13512-134365138303574349.hang.dmp",
    ];
    for name in extra {
        fs::write(logs.join(name), b"generated diagnostic")?;
    }
    let retained_dumps = [
        "manual-capture.dmp",
        "rtx-encore-user.dump1.dmp",
        "rtx-encore-13512-134365138303574349.dmp",
        "rtx-encore-13512-134365138303574349.dump1.dmp.backup",
    ];
    for name in retained_dumps {
        fs::write(logs.join(name), b"user capture")?;
    }
    fs::write(
        logs.join("rtx-encore.log.previous-user-notes.log"),
        b"user notes",
    )?;
    fs::write(logs.join("unrelated.log"), b"user log")?;
    fs::create_dir(logs.join("user-data"))?;
    fs::write(
        logs.join("user-data/rtx-encore.log"),
        b"not owned nested file",
    )?;
    let outcome = cleanup::clean_outcome_at(&target)?;
    assert!(outcome.complete);
    assert!(!target.directory.join("version.dll").exists());
    assert!(!logs.join("rtx-encore.log").exists());
    assert!(!logs.join("rtx-encore-status.json").exists());
    assert!(!logs.join("rtx-encore_perf.csv").exists());
    assert!(!logs.join(trace).exists());
    for (name, contents) in retained_traces {
        assert_eq!(fs::read(logs.join(name))?, contents);
    }
    assert!(!logs.join(rotated).exists());
    assert!(!logs.join(dump).exists());
    for name in extra {
        assert!(!logs.join(name).exists(), "{name}");
    }
    for name in retained_dumps {
        assert_eq!(fs::read(logs.join(name))?, b"user capture");
    }
    assert_eq!(
        fs::read(logs.join("rtx-encore.log.previous-user-notes.log"))?,
        b"user notes"
    );
    assert_eq!(fs::read(logs.join("unrelated.log"))?, b"user log");
    assert_eq!(
        fs::read(logs.join("user-data/rtx-encore.log"))?,
        b"not owned nested file"
    );
    assert_eq!(
        fs::read(target.directory.join(encore::NOTICES))?,
        b"user edited notices"
    );
    Ok(())
}

#[test]
fn old_record_without_full_version_remains_readable() -> Result<()> {
    let (_temp, target) = fixture(false)?;
    old_install(&target)?;
    let marker = target.directory.join(core::OWN).join(core::MARKER);
    let text = fs::read_to_string(&marker)?;
    assert!(!text.contains("upstream_version"));
    let record = core::record(&target.directory)?.unwrap();
    assert!(record.upstream_version.is_none());
    record.validate()?;
    Ok(())
}
