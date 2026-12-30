//! Regression coverage for the game-settings lifetime across uninstall/reinstall.
use super::*;
use rtx_fg_manager::{presets, recommendation_presets as shared, recommendations};

#[test]
fn late_preset_read_cannot_cancel_new_probe_after_target_change() {
    let (_dir, mut c) = controller();
    let exe = "A.exe".to_string();
    c.games = vec![Game {
        exe: exe.clone(),
        ..Default::default()
    }];
    let old = c.begin_preset_read(&exe).unwrap();
    // A rescan can replace the deployment directory without changing the EXE.
    c.status_epoch += 1;
    c.preset_reads.remove(&exe);
    let latest = c.begin_preset_read(&exe).unwrap();
    c.channel.send(Event::PresetReadFailed(
        exe.clone(),
        "old".into(),
        true,
        old,
    ));
    c.events();
    assert!(
        c.preset_read_pending(&exe),
        "an obsolete reply cleared the new pending probe"
    );
    assert!(c.warning.is_none());
    assert!(!c.running_games.contains(&exe));
    assert!(c.finish_preset_read(&exe, latest));
    assert!(!c.finish_preset_read(&exe, latest));
    c.close();
    c.tick_close();
}

#[test]
fn interleaved_preset_reads_and_cancelled_update_have_single_owners() {
    use rtx_fg_manager::encore;
    let (_dir, mut c) = controller();
    c.games = ["A.exe", "B.exe"]
        .map(|exe| Game {
            exe: exe.into(),
            ..Default::default()
        })
        .into();
    let key = |exe: &str| (exe.to_owned(), encore::SCHEME.to_owned());
    let read = |exe: &str, ticket: PresetReadId, value: &str| Event::PresetRead {
        exe: exe.into(),
        values: Some((
            encore::SCHEME.into(),
            presets::Values::from([("fgFlowScale".into(), value.into())]),
        )),
        profile: Some(encore::PROFILE.into()),
        running: false,
        ticket,
        consistent: true,
    };
    let deliver = |c: &mut Controller, event| {
        // The worker completes before the UI drains its queue. No timers or
        // assumptions about thread scheduling are needed to create either order.
        let channel = c.channel.clone();
        std::thread::spawn(move || channel.send(event))
            .join()
            .unwrap();
        c.events();
    };
    for _ in 0..100 {
        c.focus = Some("A.exe".into());
        let a = c.begin_preset_read("A.exe").unwrap();
        assert!(c.begin_preset_read("A.exe").is_none());
        c.focus = Some("B.exe".into());
        let b = c.begin_preset_read("B.exe").unwrap();
        deliver(&mut c, read("B.exe", b, "75"));
        deliver(&mut c, read("A.exe", a, "33"));
        assert_eq!(c.focus.as_deref(), Some("B.exe"));
        assert_eq!(c.disk_presets[&key("B.exe")]["fgFlowScale"], "75");
        assert_eq!(c.disk_presets[&key("A.exe")]["fgFlowScale"], "33");

        c.focus = Some("A.exe".into());
        let obsolete = c.begin_preset_read("A.exe").unwrap();
        c.status_epoch += 1;
        let new = c.begin_preset_read("A.exe").unwrap();
        deliver(&mut c, read("A.exe", obsolete, "100"));
        assert!(c.preset_read_pending("A.exe"));
        deliver(&mut c, read("A.exe", new, "50"));
        // A second read in the same epoch needs its own identity as well.
        let next = c.begin_preset_read("A.exe").unwrap();
        deliver(
            &mut c,
            Event::PresetReadFailed("A.exe".into(), "stale".into(), true, new),
        );
        assert!(c.preset_read_pending("A.exe"));
        assert_eq!(c.disk_presets[&key("A.exe")]["fgFlowScale"], "50");
        deliver(&mut c, read("A.exe", next, "80"));
        deliver(&mut c, read("A.exe", obsolete, "100"));
        deliver(&mut c, read("A.exe", next, "33"));
        assert_eq!(c.disk_presets[&key("A.exe")]["fgFlowScale"], "80");
        assert!(c.running_games.is_empty() && c.warning.is_none() && c.preset_reads.is_empty());

        c.checking = true;
        c.update_busy = true;
        let first = c.update_cancel.clone();
        c.cancel_update();
        c.update_cancel = Arc::new(AtomicBool::new(false));
        let retry = c.update_cancel.clone();
        c.checking = true;
        c.update_busy = true;
        deliver(
            &mut c,
            Event::Checked(Err(anyhow::anyhow!("obsolete source")), false, first),
        );
        assert!(c.update_busy && c.checking && c.warning.is_none());
        deliver(&mut c, Event::Checked(Ok(None), true, retry));
        assert!(!c.update_busy && !c.checking && c.warning.is_none());
    }
    let ticket = c.begin_preset_read("A.exe").unwrap();
    c.close();
    deliver(&mut c, read("A.exe", ticket, "100"));
    assert_eq!(c.disk_presets[&key("A.exe")]["fgFlowScale"], "80");
    c.tick_close();
}

#[test]
fn miles_renodx_preselection_is_local_to_one_eligible_target() {
    use runtime_files::{NativeComponent as N, renodx::Route};
    let option = DlssgInstallOption {
        mfg_warning: false,
        exe: "miles".into(),
        game: "Miles".into(),
        patch_label: "RenoDX".into(),
        miles_profile: true,
        renodx: Some(Route::Native),
        anti_cheat: false,
        yanyun: None,
        unavailable: BTreeMap::new(),
    };
    let options = [
        DlssgInstallOption {
            exe: "another".into(),
            miles_profile: false,
            ..option.clone()
        },
        DlssgInstallOption {
            exe: "delta".into(),
            renodx: None,
            ..option.clone()
        },
        DlssgInstallOption {
            exe: "protected".into(),
            anti_cheat: true,
            ..option.clone()
        },
        DlssgInstallOption {
            exe: "private".into(),
            renodx: Some(Route::Private),
            ..option.clone()
        },
        DlssgInstallOption {
            exe: "partial".into(),
            unavailable: BTreeMap::from([(N::Streamline, "blocked".into())]),
            ..option.clone()
        },
        option,
    ];
    let selected = NativeSelections::for_dialog(&options);
    assert_eq!(
        selected.runtimes,
        BTreeMap::from([(
            "miles".into(),
            BTreeSet::from([N::FrameGeneration, N::Streamline])
        )])
    );
    assert!(selected.renodx_fg.is_empty());
}

fn controller() -> (tempfile::TempDir, Controller) {
    let dir = tempfile::tempdir().unwrap();
    let c = Controller::new(
        dir.path().into(),
        json!({"language":"zh-CN", "games":[], "auto_update":false}),
        None,
        Some(dir.path().join("test.json")),
    );
    (dir, c)
}

fn changed_parameter(profile: &str, defaults: &presets::Values) -> (String, String) {
    presets::parameters(profile)
        .into_iter()
        .filter(|p| shared::shareable(profile, p.key))
        .find_map(|p| {
            p.choices.iter().find_map(|(value, _)| {
                defaults
                    .get(p.key)
                    .filter(|old| old != value)
                    .map(|_| (p.key.to_owned(), (*value).to_owned()))
            })
        })
        .expect("each shareable protocol has an editable value")
}

fn snapshot(status: &str, installed: usize) -> Box<rtx_fg_manager::deployment::Snapshot> {
    let mut s = rtx_fg_manager::deployment::Snapshot::default();
    s.status = status.into();
    s.total = 2;
    s.installed = installed;
    Box::new(s)
}

#[test]
fn incomplete_or_stale_uninstall_never_resets_any_scheme() {
    let (_dir, mut c) = controller();
    c.games = vec![Game {
        exe: "A.exe".into(),
        ..Default::default()
    }];
    let schemes = c
        .catalog
        .schemes()
        .into_iter()
        .map(|p| p.scheme_id.clone())
        .collect::<BTreeSet<_>>();
    for scheme in schemes {
        let policy = &c.catalog.scheme_policies[&scheme];
        let mut values = presets::defaults(&policy.parameter_profile, &policy.defaults);
        let (key, value) = changed_parameter(&policy.parameter_profile, &values);
        values.insert(key, value);
        c.channel
            .send(Event::PresetApplied("A.exe".into(), scheme, values));
    }
    c.events();
    let original = c.games[0].extra.clone();
    c.status_epoch += 1;
    c.channel.send(Event::Deployments(
        c.status_epoch - 1,
        "A.exe".into(),
        snapshot("未部署", 0),
    ));
    for (status, installed) in [
        ("需检查", 0),
        ("补丁已移除，缓存待清理", 0),
        ("部分已部署", 1),
        ("已部署", 2),
    ] {
        c.channel.send(Event::Deployments(
            c.status_epoch,
            "A.exe".into(),
            snapshot(status, installed),
        ));
    }
    c.events();
    assert_eq!(c.games[0].extra, original);
    c.close();
    c.tick_close();
}

fn undeployed_for(scheme: &str) -> Box<rtx_fg_manager::deployment::Snapshot> {
    let mut state = snapshot("未部署", 0);
    if scheme == rtx_fg_manager::mfg_unlock::x86::SCHEME {
        state.x86 = true;
        state.dxvk_entry = Some("d3d11.dll");
    }
    state
}

#[test]
fn empty_library_rows_load_defaults_without_persisting_unused_schemes() {
    use rtx_fg_manager::encore;
    let (_data, mut c) = controller();
    c.games = (0..24)
        .map(|n| Game {
            exe: format!("local-{n}.exe"),
            ..Default::default()
        })
        .collect();
    c.migrate_presets();
    for g in &c.games {
        c.channel.send(Event::Deployments(
            c.status_epoch,
            g.exe.clone(),
            undeployed_for(encore::SCHEME),
        ));
    }
    c.events();
    assert_eq!(c.deployments.len(), 24);
    assert!(
        c.games
            .iter()
            .all(|g| !g.extra.contains_key("preset_options_v2"))
    );
    let exe = c.games[0].exe.clone();
    c.focus = Some(exe.clone());
    let defaults = c.preset_values_for(&exe, encore::SCHEME);
    assert_eq!(defaults["fgFlowScale"], "100");
    c.set_selection(encore::SCHEME.into(), 1, vec!["version.dll".into()]);
    c.set_game_option(&exe, "fgFlowScale", "50");
    assert_eq!(c.preset_values(&exe)["fgFlowScale"], "50");
    c.reset_uninstalled_presets(&exe);
    assert_eq!(c.preset_values(&exe)["fgFlowScale"], "50");
    c.discard_presets(None);
    assert_eq!(c.preset_values(&exe)["fgFlowScale"], "100");
    assert!(
        c.games[1..]
            .iter()
            .all(|g| !g.extra.contains_key("preset_options_v2"))
    );
    c.close();
    c.tick_close();
}

#[test]
fn upgrade_batches_automatic_rows_and_keeps_edits_unknown_and_installed_profiles() -> Result<()> {
    use rtx_fg_manager::encore::SCHEME;
    let (_dir, mut c) = controller();
    // Controller::new starts an empty scan. Its delayed RefreshDone must not
    // complete the simulated upgrade scan before the last row is delivered.
    finish(&mut c)?;
    c.games = ["A.exe", "B.exe", "Installed.exe"]
        .into_iter()
        .map(|exe| Game {
            exe: exe.into(),
            extra: [
                (
                    "preset_options_v2".into(),
                    json!({(SCHEME):{"nrPlacement":"after-sr"}, "future-version":{"unknown":"1"}}),
                ),
                (
                    "preset_dirty".into(),
                    json!({(SCHEME):false,"future-version":false}),
                ),
                (
                    "preset_dirty_keys".into(),
                    json!({(SCHEME):[],"future-version":[]}),
                ),
            ]
            .into_iter()
            .collect(),
            ..Default::default()
        })
        .collect();
    c.refresh_busy = true;
    c.save();
    let original = c.state["games"].clone();
    for g in c.games.clone() {
        let s = if g.exe == "Installed.exe" {
            snapshot("已部署", 1)
        } else {
            undeployed_for(SCHEME)
        };
        c.channel.send(Event::Deployments(c.status_epoch, g.exe, s));
        c.events();
        assert_eq!(c.state["games"], original, "do not serialize per game");
    }
    c.channel.send(Event::RefreshDone);
    c.events();
    for i in 0..3 {
        let saved = &c.state["games"][i]["preset_options_v2"];
        assert_eq!(saved["future-version"]["unknown"], "1");
        if i == 2 {
            assert_eq!(saved[SCHEME]["nrPlacement"], "after-sr");
        } else {
            assert!(saved.get(SCHEME).is_none());
            assert_eq!(
                c.preset_values_for(&c.games[i].exe, SCHEME)["nrPlacement"],
                "present"
            );
        }
    }
    c.refresh_busy = true;
    c.channel.send(Event::Deployments(
        c.status_epoch,
        "Installed.exe".into(),
        undeployed_for(SCHEME),
    ));
    c.events();
    c.close();
    assert!(
        c.state["games"][2]["preset_options_v2"]
            .get(SCHEME)
            .is_none()
    );
    c.tick_close();
    Ok(())
}

#[test]
fn encore_defaults_follow_selected_or_installed_version_not_stale_snapshots() {
    use rtx_fg_manager::encore::SCHEME;
    let (_data, mut c) = controller();
    let exe = "EncoreDefaults.exe";
    c.catalog = cloud::bundled();
    c.games = vec![Game {
        exe: exe.into(),
        ..Default::default()
    }];
    c.focus = Some(exe.into());
    c.set_selection(SCHEME.into(), 1, vec!["version.dll".into()]);
    c.channel.send(Event::Deployments(
        c.status_epoch,
        exe.into(),
        undeployed_for(SCHEME),
    ));
    c.events();
    let check = |c: &Controller, version: &str, placement: &str, precision: &str| {
        assert_eq!(c.encore_preset_version(exe), Some(version));
        let values = c.preset_values(exe);
        assert_eq!(values["nrPlacement"], placement);
        assert_eq!(values["nrPrecision"], precision);
        assert_eq!(values["nrEnabled"], "0");
    };
    for (version, placement, precision) in [
        ("2.8.0", "present", "fast"),
        ("2.7.0", "after-sr", "exact"),
        ("2.8.0", "present", "fast"),
    ] {
        c.choose_release(SCHEME.into(), version.into());
        check(&c, version, placement, precision);
        c.reset_uninstalled_presets(exe);
        check(&c, version, placement, precision);
    }
    let mut installed = snapshot("已部署", 1);
    installed.schemes.insert(SCHEME.into());
    installed
        .parameter_versions
        .insert(SCHEME.into(), BTreeSet::from(["2.7.0".into()]));
    c.deployments.insert(exe.into(), *installed);
    let disk = rtx_fg_manager::encore::defaults_for_version(Some("2.7.0"));
    c.disk_presets.insert((exe.into(), SCHEME.into()), disk);
    c.set_game_option(exe, "reset", "1");
    check(&c, "2.7.0", "after-sr", "exact");
    assert_eq!(c.current_package().release(), "2.8.0");
    c.close();
    c.tick_close();
}

#[test]
#[ignore = "requires isolated signed Encore 2.7.0 and 2.8.0 archives"]
fn encore_signed_manual_picker_upgrades_and_fresh_reinstall() -> Result<()> {
    use rtx_fg_manager::{
        encore,
        encore_components::Components,
        encore_install::{Frames, Reconstruction},
    };
    let profile = PathBuf::from(std::env::var("LOCALAPPDATA")?);
    anyhow::ensure!(profile.file_name().is_some_and(|p| p == "profile"));
    let (_data, mut c) = controller();
    let tmp = tempfile::tempdir_in(profile.parent().context("no isolated folder")?)?;
    let path = tmp.path().join("Game.exe");
    std::fs::copy(std::env::current_exe()?, &path)?;
    let exe = path.display().to_string();
    c.games = vec![Game {
        exe: exe.clone(),
        ..Default::default()
    }];
    c.catalog = cloud::bundled();
    c.focus = Some(exe.clone());
    c.set_selection(encore::SCHEME.into(), 1, vec!["version.dll".into()]);
    let config = tmp.path().join(encore::CONFIG);
    let install =
        |c: &mut Controller, version: &str, previous: bool, engine: Reconstruction| -> Result<_> {
            c.choose_release(encore::SCHEME.into(), version.into());
            c.request_patch(false);
            finish(c)?;
            let mut choices = c
                .patch_install_plan
                .as_ref()
                .context("no Encore picker")?
                .choices
                .clone();
            assert_eq!(choices.len(), 1);
            let pick = &mut choices[0];
            assert_eq!(pick.version.as_deref(), Some(version));
            assert_eq!(pick.installed, previous);
            pick.frames = Some(Frames::None);
            pick.reconstruction = Some(engine);
            pick.screen = true;
            pick.components = Components {
                patch: true,
                intel: false,
                sr: false,
                rr: false,
                nr: false,
                fg: false,
                added_fg: false,
                streamline: false,
            };
            c.confirm = None;
            c.confirm_patch_options(choices, NativeSelections::default())?;
            finish(c)?;
            let t = c.games[0].deployment_target(&path);
            assert_eq!(
                core::record(&t.directory)?
                    .context("no receipt")?
                    .upstream_version
                    .as_deref(),
                Some(version)
            );
            encore::read_for_version(&std::fs::read(&config)?, Some(version))
        };
    let old = install(&mut c, "2.7.0", false, Reconstruction::Mwsr)?;
    assert_eq!(old["nrPlacement"], "after-sr");
    assert_eq!(old["nrPrecision"], "exact");
    let upgraded = install(&mut c, "2.8.0", true, Reconstruction::None)?;
    assert_eq!(upgraded["nrPrecision"], "exact");
    assert_eq!(upgraded["nrPlacement"], "after-sr");
    assert_eq!(upgraded["dlssWithoutGameDlssEngine"], "mwsr");
    c.request_patch(true);
    finish(&mut c)?;
    assert!(!config.exists());
    let fresh = install(&mut c, "2.8.0", false, Reconstruction::MwsrQuality)?;
    for (key, value) in [
        ("nrPlacement", "present"),
        ("nrPrecision", "fast"),
        ("nrEnabled", "0"),
        ("fgFlowScale", "100"),
        ("dlssgQuickWarmup", "1"),
        ("smoothMotionLowLatency", "0"),
        ("dlssWithoutGameDlssEngine", "mwsr-quality"),
    ] {
        assert_eq!(fresh[key], value, "{key}");
    }
    c.request_patch(true);
    finish(&mut c)?;
    assert_eq!(std::fs::read_dir(tmp.path())?.count(), 1);
    assert!(path.is_file());
    c.close();
    c.tick_close();
    Ok(())
}

#[test]
fn every_scheme_preserves_new_manual_edits_but_discard_and_restart_return_to_defaults() {
    let (_dir, mut c) = controller();
    let schemes = c
        .catalog
        .schemes()
        .into_iter()
        .map(|p| p.scheme_id.clone())
        .collect::<BTreeSet<_>>();
    for scheme in schemes {
        c.games = vec![Game {
            exe: "A.exe".into(),
            ..Default::default()
        }];
        c.focus = Some("A.exe".into());
        c.set_selection(
            scheme.clone(),
            1,
            c.catalog.proxies(&scheme).into_iter().take(1).collect(),
        );
        c.channel.send(Event::Deployments(
            c.status_epoch,
            "A.exe".into(),
            undeployed_for(&scheme),
        ));
        c.events();
        assert_eq!(c.cloud_scheme(), scheme);
        let defaults = c.preset_values("A.exe");
        let (key, value) = changed_parameter(&c.parameter_profile(), &defaults);
        c.set_game_option("A.exe", &key, &value);
        assert_eq!(c.explicit_preset_values("A.exe", &scheme)[&key], value);
        c.channel.send(Event::Deployments(
            c.status_epoch,
            "A.exe".into(),
            undeployed_for(&scheme),
        ));
        c.events();
        assert_eq!(
            c.preset_values("A.exe")[&key],
            value,
            "new edit lost: {scheme}"
        );
        assert!(c.preset_dirty("A.exe"));
        c.discard_presets(Some(("A.exe", &scheme)));
        assert_eq!(
            c.preset_values("A.exe"),
            defaults,
            "discard restored old installation: {scheme}"
        );
    }
    let persisted = c.state.clone();
    c.close();
    c.tick_close();
    let restart = tempfile::tempdir().unwrap();
    let mut c = Controller::new(
        restart.path().into(),
        persisted,
        None,
        Some(restart.path().join("test.json")),
    );
    c.focus = Some("A.exe".into());
    assert!(c.first_pending_preset().is_none());
    c.close();
    c.tick_close();
}

#[test]
fn completed_uninstall_discards_old_drafts_and_rejects_stale_completion() {
    let (_dir, mut c) = controller();
    c.games = vec![Game {
        exe: "A.exe".into(),
        ..Default::default()
    }];
    c.focus = Some("A.exe".into());
    let schemes = c
        .catalog
        .schemes()
        .into_iter()
        .map(|p| p.scheme_id.clone())
        .collect::<Vec<_>>();
    for scheme in schemes {
        c.set_selection(
            scheme.clone(),
            1,
            c.catalog.proxies(&scheme).into_iter().take(1).collect(),
        );
        c.channel.send(Event::Deployments(
            c.status_epoch,
            "A.exe".into(),
            undeployed_for(&scheme),
        ));
        c.events();
        assert_eq!(c.cloud_scheme(), scheme);
        let defaults = c.preset_values("A.exe");
        let (key, value) = changed_parameter(&c.parameter_profile(), &defaults);
        c.set_game_option("A.exe", &key, &value);
        c.status_epoch += 1;
        c.channel
            .send(Event::Uninstalled(c.status_epoch - 1, "A.exe".into()));
        c.events();
        assert_eq!(c.preset_values("A.exe")[&key], value);
        c.channel
            .send(Event::Uninstalled(c.status_epoch, "A.exe".into()));
        c.events();
        assert_eq!(
            c.preset_values("A.exe"),
            defaults,
            "old draft survived: {scheme}"
        );
        assert!(!c.preset_dirty("A.exe"));
        c.discard_presets(None);
        assert_eq!(c.preset_values("A.exe"), defaults);
    }
    c.close();
    c.tick_close();
}

fn finish(c: &mut Controller) -> Result<()> {
    let until = Instant::now() + Duration::from_secs(240);
    loop {
        c.events();
        if !c.busy && !c.refresh_busy && !c.refresh_pending && c.preset_reads.is_empty() {
            break;
        }
        anyhow::ensure!(
            Instant::now() < until,
            "operation timed out: {}",
            c.progress
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    anyhow::ensure!(c.warning.is_none(), "{:?}", c.warning);
    Ok(())
}

#[test]
#[cfg(windows)]
#[ignore = "requires isolated signed OptiScaler .17 and .19 archives and their paired addons"]
fn optiscaler_signed_legacy_reinstall_matches_host_and_gpu() -> Result<()> {
    use rtx_fg_manager::{optiscaler_nr as opti, recommendation_runtimes as runtimes};
    use runtime_files::{opti_accel, opti_streamline};
    let profile = PathBuf::from(std::env::var("LOCALAPPDATA")?);
    anyhow::ensure!(profile.file_name().is_some_and(|p| p == "profile"));
    let (_data, mut c) = controller();
    let tmp = tempfile::tempdir_in(profile.parent().context("no isolated folder")?)?;
    let path = tmp.path().join("Game.exe");
    std::fs::copy(std::env::current_exe()?, &path)?;
    let exe = path.display().to_string();
    let t = core::DeploymentTarget::for_game(&path);
    let saved = t.directory.join("sl.interposer.dll");
    std::fs::write(&saved, b"native")?;
    c.games = vec![Game {
        exe: exe.clone(),
        ..Default::default()
    }];
    c.catalog = cloud::bundled();
    c.focus = Some(exe.clone());
    c.devices.clear();
    c.set_selection(opti::SCHEME.into(), 1, vec!["version.dll".into()]);
    let addon = || NativeSelections {
        opti_accel: BTreeSet::from([exe.clone()]),
        ..Default::default()
    };
    c.gpu = "NVIDIA GeForce RTX 4060 Ti".into();
    c.request_patch(false);
    finish(&mut c)?;
    assert!(!c.patch_install_plan.as_ref().unwrap().opti_options[0].2);
    c.confirm = None;
    assert!(c.confirm_patch_options(vec![], addon()).is_err());
    assert!(!c.busy && !t.directory.join("version.dll").exists());
    c.patch_install_plan = None;
    c.gpu = "NVIDIA GeForce RTX 3060".into();
    let mut previous = None;
    for (version, other) in [("0.10.17", "0.10.19"), ("0.10.19", "0.10.17")] {
        c.choose_release(opti::SCHEME.into(), version.into());
        c.request_patch(false);
        finish(&mut c)?;
        assert!(c.patch_install_plan.as_ref().unwrap().opti_options[0].2);
        c.confirm = None;
        c.confirm_patch_options(vec![], addon())?;
        finish(&mut c)?;
        assert_eq!(
            core::record(&t.directory)?
                .unwrap()
                .upstream_version
                .as_deref(),
            Some(version)
        );
        let digest = core::digest(&t.directory.join("version.dll"))?;
        assert_ne!(previous.as_ref(), Some(&digest));
        previous = Some(digest);
        assert!(opti_streamline::installed(&t)? && opti_accel::installed(&t)?);
        assert!(opti_accel::preflight(&t, other).is_err());
        assert_eq!(
            c.opti_field_available(&exe, "ampere_mfg_mode"),
            version == opti::AUTO_FG_VERSION
        );
        if version == opti::AUTO_FG_VERSION {
            let settings = [
                ("opti_mfg_unlock", "true"),
                ("opti_mfg_device", "turing-ampere"),
                ("ampere_mfg_mode", "Internal"),
                ("ampere_mfg_frames", "5"),
                ("opti_dlssg_ratio", "3"),
            ];
            for (key, value) in settings {
                c.set_game_option(&exe, key, value);
            }
            c.apply_focused_parameters();
            finish(&mut c)?;
            let snapshot = rtx_fg_manager::recommendation_presets::capture(
                &t,
                &c.catalog,
                opti::SCHEME,
                version,
            )?;
            for (key, value) in settings {
                assert_eq!(snapshot.values[key], value);
            }
            assert!(opti::internal_fg(&snapshot.values, true));
            assert_eq!(snapshot.defaults["ampere_mfg_mode"], "External");
            let log = t.directory.join("OptiScaler.log");
            std::fs::write(&log, "[startup] OptiScaler v0.10.19")?;
        }
        let manifest = runtimes::capture(&t)?;
        let ext = manifest
            .components
            .iter()
            .find(|e| e.kind == opti_accel::KIND)
            .context("missing addon")?;
        assert_eq!(ext.versions, [version]);
        assert_eq!(ext.package_version.as_deref(), Some(version));
        c.request_patch(true);
        finish(&mut c)?;
        assert_eq!(std::fs::read(&saved)?, b"native");
        assert!(!t.directory.join("OptiScaler.log").exists());
        assert!(core::record(&t.directory)?.is_none());
        assert!(
            !t.directory.join("version.dll").exists() && !t.directory.join("OptiScaler").exists()
        );
    }
    c.close();
    c.tick_close();
    Ok(())
}

#[test]
#[ignore = "requires the signed x86 DXVK bundle and pinned NVIDIA and Intel archives"]
fn signed_x86_controller_uses_only_the_selected_32_bit_renderer() -> Result<()> {
    use rtx_fg_manager::mfg_unlock::x86;
    let (_data, mut c) = controller();
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("Vintage.exe");
    let exe = path.display().to_string();
    let mut pe = vec![0; 512];
    pe[..2].copy_from_slice(b"MZ");
    pe[60..64].copy_from_slice(&128u32.to_le_bytes());
    pe[128..132].copy_from_slice(b"PE\0\0");
    pe[132..134].copy_from_slice(&0x14cu16.to_le_bytes());
    pe[148..150].copy_from_slice(&224u16.to_le_bytes());
    pe[150..152].copy_from_slice(&2u16.to_le_bytes());
    pe[152..154].copy_from_slice(&0x10bu16.to_le_bytes());
    std::fs::write(&path, pe)?;
    c.games = vec![Game {
        exe: exe.clone(),
        ..Default::default()
    }];
    c.focus = Some(exe.clone());
    c.devices.clear();
    c.gpu = "NVIDIA GeForce RTX 3060".into();
    c.refresh();
    finish(&mut c)?;
    assert_eq!(c.cloud_scheme(), x86::SCHEME);
    assert_eq!(c.parameter_profile(), x86::PROFILE);
    assert!(c.proxies().is_empty());
    c.request_patch(false);
    assert!(c.warning.take().is_some());
    assert!(!c.busy);
    assert!(core::record(dir.path())?.is_none());
    c.set_selection(x86::SCHEME.into(), 1, vec!["d3d11.dll".into()]);
    c.set_game_option(&exe, "ada_force", "4");
    assert_eq!(c.proxies(), ["d3d11.dll"]);
    c.request_patch(false);
    finish(&mut c)?;
    let target = c.games[0].deployment_target(&path);
    let record = core::record(&target.directory)?.context("missing x86 receipt")?;
    assert_eq!(record.backend, x86::BACKEND);
    assert_eq!(record.proxy, "d3d11.dll");
    assert_eq!(x86::read_at(&target)?["ada_force"], "4");
    assert_eq!(x86::read_at(&target)?["ada_language"], "zh-CN");
    assert!(!dir.path().join("d3d9.dll").exists());
    assert!(dir.path().join("dxgi.dll").is_file());
    c.request_patch(true);
    finish(&mut c)?;
    assert!(core::record(&target.directory)?.is_none());
    assert_eq!(std::fs::read_dir(dir.path())?.count(), 1);
    assert!(path.is_file());
    c.close();
    c.tick_close();
    Ok(())
}

#[test]
#[ignore = "requires the signed standalone OptiScaler ZIP and both mirrored runtimes"]
fn optiscaler_manual_options_follow_each_game_directory() -> Result<()> {
    let (_data, mut c) = controller();
    let root = tempfile::tempdir()?;
    let mut paths = Vec::new();
    for name in ["Base", "SL", "NR", "Both"] {
        let dir = root.path().join(name);
        std::fs::create_dir(&dir)?;
        let exe = dir.join("Game.exe");
        std::fs::copy(std::env::current_exe()?, &exe)?;
        std::fs::write(dir.join("sl.interposer.dll"), b"game-owned")?;
        paths.push(exe.display().to_string());
    }
    let game = Game {
        exe: paths[0].clone(),
        targets: paths.clone(),
        ..Default::default()
    };
    c.games = vec![game.clone()];
    c.focus = Some(game.exe.clone());
    c.devices.clear();
    c.gpu = "NVIDIA GeForce RTX 3060".into();
    c.set_selection(
        rtx_fg_manager::optiscaler_nr::SCHEME.into(),
        1,
        vec!["version.dll".into()],
    );
    c.request_patch(false);
    finish(&mut c)?;
    let plan = c
        .patch_install_plan
        .as_ref()
        .context("missing OptiScaler dialog")?;
    assert_eq!(plan.opti_options.len(), paths.len());
    assert!(plan.choices.is_empty() && plan.dlssg_options.is_empty());
    assert!(c.selected_native_components.opti_nr.is_empty());
    assert!(c.selected_native_components.opti_accel.is_empty());
    c.confirm = None;
    c.confirm_patch_options(
        vec![],
        NativeSelections {
            opti_nr: BTreeSet::from([paths[2].clone(), paths[3].clone()]),
            opti_accel: if cfg!(windows) {
                BTreeSet::from([paths[1].clone(), paths[3].clone()])
            } else {
                BTreeSet::new()
            },
            ..Default::default()
        },
    )?;
    finish(&mut c)?;
    for (index, exe) in paths.iter().enumerate() {
        let t = game.deployment_target(std::path::Path::new(exe));
        assert!(t.directory.join("version.dll").is_file());
        assert!(runtime_files::opti_streamline::installed(&t)?);
        assert_eq!(t.directory.join("nvngx_dlssnr.dll").exists(), index >= 2);
        assert_eq!(
            runtime_files::opti_accel::installed(&t)?,
            cfg!(windows) && index % 2 == 1
        );
        let saved = t.directory.join("nr-presets");
        std::fs::create_dir_all(&saved)?;
        std::fs::write(saved.join("雪景.ini"), b"user preset")?;
        std::fs::write(
            t.directory.join("OptiScaler.log"),
            if index == 0 {
                b"OptiScaler v0.10.11"
            } else {
                b"OptiScaler v0.10.16"
            },
        )?;
    }
    c.request_patch(true);
    finish(&mut c)?;
    for t in game.deployment_targets() {
        assert_eq!(
            std::fs::read(t.directory.join("nr-presets/雪景.ini"))?,
            b"user preset"
        );
        assert!(!t.directory.join("OptiScaler.log").exists());
        assert!(
            !t.directory.join("OptiScaler").exists()
                && !t.directory.join("nvngx_dlssnr.dll").exists()
        );
        assert_eq!(
            std::fs::read(t.directory.join("sl.interposer.dll"))?,
            b"game-owned"
        );
    }
    Ok(())
}

#[test]
fn mfg_only_confirms_protected_games_without_offering_an_extra_bundle() {
    let (_data, mut c) = controller();
    c.catalog = cloud::bundled();
    let scheme = rtx_fg_manager::rtxmfg_upgrade::SCHEME;
    let exe = "Game.exe".to_owned();
    c.games = vec![Game {
        exe: exe.clone(),
        targets: vec![exe.clone()],
        ..Default::default()
    }];
    c.focus = Some(exe.clone());
    c.set_selection(
        scheme.into(),
        1,
        vec![rtx_fg_manager::mfg_plugin::ENTRY.into()],
    );
    assert!(!c.has_patch_options(&exe, scheme));
    c.games[0].anti = true;
    assert!(c.has_patch_options(&exe, scheme));
    let options = vec![DlssgInstallOption {
        exe: exe.clone(),
        game: String::new(),
        patch_label: "MFG Unlocker".into(),
        mfg_warning: true,
        renodx: None,
        yanyun: None,
        miles_profile: false,
        anti_cheat: true,
        unavailable: BTreeMap::new(),
    }];
    let paths = BTreeSet::from([exe.clone()]);
    c.patch_install_plan = Some(PatchInstallPlan {
        fingerprint: c.patch_options_fingerprint(&paths),
        paths,
        choices: vec![],
        opti_options: vec![],
        dlssg_options: options,
    });
    let invalid = NativeSelections {
        runtimes: BTreeMap::from([(
            exe,
            [runtime_files::NativeComponent::FrameGeneration].into(),
        )]),
        ..Default::default()
    };
    assert!(c.confirm_patch_options(vec![], invalid).is_err());
    assert!(!c.busy);
    c.close();
    c.tick_close();
}

#[test]
#[ignore = "requires the isolated signed MFG and Streamline cache on RTX"]
fn mfg_batch_uses_host_streamline_only_and_restores() -> Result<()> {
    anyhow::ensure!(
        std::env::var("RTXFG_OFFLINE_ARCHIVE_TESTS")? == std::env::var("LOCALAPPDATA")?
    );
    let (_data, mut c) = controller();
    c.catalog = cloud::bundled();
    let root = tempfile::tempdir()?;
    let mut paths = vec![];
    for name in ["extra", "default", "native"] {
        let dir = root.path().join(name);
        std::fs::create_dir(&dir)?;
        let exe = dir.join("Game.exe");
        std::fs::copy(std::env::current_exe()?, &exe)?;
        if name == "native" {
            std::fs::write(dir.join("sl.dlss_g.dll"), b"game-owned")?;
            std::fs::write(dir.join("sl.dlss.dll"), b"native plugin")?;
        }
        if name == "default" {
            std::fs::write(dir.join("nvngx_dlss.dll"), b"native model")?;
        }
        paths.push(exe.display().to_string());
    }
    let mut game = Game {
        exe: paths[0].clone(),
        targets: paths.clone(),
        ..Default::default()
    };
    game.extra
        .insert("mfg_host_entry".into(), json!("dbghelp.dll"));
    game.extra
        .insert("mfg_menu_language".into(), json!("zh-CN"));
    c.games = vec![game.clone()];
    c.focus = Some(game.exe.clone());
    let mfg = rtx_fg_manager::rtxmfg_upgrade::SCHEME;
    c.set_selection(mfg.into(), 1, vec!["version.dll".into()]);
    assert!(!c.has_patch_options(&game.exe, mfg));
    c.set_selection(
        mfg.into(),
        1,
        vec![rtx_fg_manager::mfg_plugin::ENTRY.into()],
    );
    assert!(!c.has_patch_options(&game.exe, mfg));
    c.request_patch(false);
    finish(&mut c)?;
    assert!(c.patch_install_plan.is_none());
    for exe in &paths {
        let t = game.deployment_target(std::path::Path::new(exe));
        assert!(t.directory.join("dbghelp.dll").is_file());
        assert!(
            t.directory
                .join(rtx_fg_manager::mfg_plugin::ENTRY)
                .is_file()
        );
        assert!(
            !t.directory
                .join(rtx_fg_manager::rtxmfg::supplement::FOLDER)
                .exists()
        );
        assert!(!t.directory.join(".rtx-fg-runtimes").exists());
        let private = t.directory.join("OptiScaler/streamline");
        assert_eq!(private.join("nvngx_dlss.dll").exists(), *exe != paths[1]);
        assert_eq!(private.join("sl.dlss.dll").exists(), *exe != paths[2]);
    }
    // The player saves a different generator, ratio and language in-game,
    // then opens the manager's presets. No automatic rewrite is permitted.
    use rtx_fg_manager::{diagnostics, rtxmfg};
    let ini = root.path().join("extra/OptiScaler.ini");
    let ui = root.path().join("extra").join(rtxmfg::MOD_UI_CONFIG);
    let mut player = std::fs::read(&ini)?;
    for (s, k, v) in [
        ("FrameGen", "FGOutput", "XeFG"),
        ("XeFG", "InterpolationCount", "3"),
        ("Menu", "Scale", "1.25"),
    ] {
        player = diagnostics::edit_ini(&player, s, k, v)?;
    }
    std::fs::write(&ini, &player)?;
    let mut menu = std::fs::read(&ui)?;
    for (s, k, v) in [
        ("Overlay", "Language", "en"),
        ("SceneFeed", "OptiDlssMode", "balanced"),
        ("Keybinds", "Custom", "71"),
    ] {
        menu = diagnostics::edit_ini(&menu, s, k, v)?;
    }
    std::fs::write(&ui, &menu)?;
    c.inspect(game.exe.clone());
    finish(&mut c)?;
    let actual = c.preset_values(&game.exe);
    assert_eq!(actual["rtx_asi_output"], "XeFG");
    assert_eq!(actual["rtx_asi_xefg"], "3");
    assert_eq!(actual["rtx_asi_scene_mode"], "balanced");
    assert_eq!(c.mfg_language(&c.games[0]), "en");
    assert!(!c.preset_dirty(&game.exe));
    assert_eq!(std::fs::read(&ini)?, player);
    c.set_game_option(&game.exe, "rtx_asi_xefg", "5");
    assert!(c.preset_dirty(&game.exe));
    // Simulate a second save after the preset editor was opened.
    player = diagnostics::edit_ini(&player, "Menu", "Scale", "1.50")?;
    std::fs::write(&ini, &player)?;
    c.apply_focused_parameters();
    finish(&mut c)?;
    assert_eq!(
        std::fs::read(&ini)?,
        diagnostics::edit_ini(&player, "XeFG", "InterpolationCount", "5")?
    );
    assert_eq!(std::fs::read(&ui)?, menu);
    assert!(!c.preset_dirty(&game.exe));
    c.request_patch(true);
    finish(&mut c)?;
    for (n, exe) in paths.iter().enumerate() {
        let t = game.deployment_target(std::path::Path::new(exe));
        assert_eq!(std::fs::read_dir(&t.directory)?.count(), [1, 2, 3][n]);
    }
    assert_eq!(
        std::fs::read(root.path().join("native/sl.dlss_g.dll"))?,
        b"game-owned"
    );
    assert_eq!(
        std::fs::read(root.path().join("native/sl.dlss.dll"))?,
        b"native plugin"
    );
    assert_eq!(
        std::fs::read(root.path().join("default/nvngx_dlss.dll"))?,
        b"native model"
    );
    c.request_patch(false);
    finish(&mut c)?;
    assert!(c.patch_install_plan.is_none());
    c.request_patch(true);
    finish(&mut c)?;
    for (n, exe) in paths.iter().enumerate() {
        let t = game.deployment_target(std::path::Path::new(exe));
        assert_eq!(std::fs::read_dir(&t.directory)?.count(), [1, 2, 3][n]);
    }
    c.close();
    c.tick_close();
    Ok(())
}

#[test]
fn native_runtime_choices_require_standard_or_delta_dlssg_042() {
    let (_data, mut c) = controller();
    // Exercise both implementations even when the offline menu hides Delta.
    c.catalog = cloud::bundled();
    assert!(c.has_patch_options("", upstream040::SCHEME));
    assert!(c.has_patch_options("", cloud::DELTA_041_SCHEME));
    for other in [
        upstream040::PIPO_SCHEME,
        cloud::DELTA_SCHEME,
        rtx_fg_manager::anr::SCHEME,
    ] {
        assert!(!c.has_patch_options("", other));
    }
    for p in &mut c.catalog.packages {
        if dlssg_native_options(&p.scheme_id) {
            p.upstream_version = Some("0.4.1".into());
        }
    }
    assert!(!c.has_patch_options("", upstream040::SCHEME));
    assert!(!c.has_patch_options("", cloud::DELTA_041_SCHEME));
    let path = "without-native-plugins.exe".to_owned();
    let paths = BTreeSet::from([path.clone()]);
    c.patch_install_plan = Some(PatchInstallPlan {
        fingerprint: c.patch_options_fingerprint(&paths),
        paths,
        choices: vec![],
        opti_options: vec![],
        dlssg_options: vec![DlssgInstallOption {
            mfg_warning: false,
            renodx: None,
            anti_cheat: false,
            exe: path.clone(),
            game: "Game".into(),
            patch_label: "Dlssg_for_sm86".into(),
            miles_profile: false,
            yanyun: None,
            unavailable: BTreeMap::from([(
                runtime_files::NativeComponent::Streamline,
                "未检测到游戏自带的对应组件".into(),
            )]),
        }],
    });
    assert!(
        c.confirm_patch_options(
            vec![],
            NativeSelections {
                runtimes: BTreeMap::from([(
                    path,
                    BTreeSet::from([runtime_files::NativeComponent::Streamline]),
                )]),
                ..Default::default()
            }
        )
        .is_err()
    );
    assert!(c.selected_native_components.runtimes.is_empty());
    assert!(c.selected_native_components.yanyun.is_empty());
    assert!(!c.busy);
    c.close();
    c.tick_close();
}

#[test]
#[ignore = "requires the standard 0.4.2 archive and native SDK in an isolated cache"]
fn standard_patch_streamline_opt_in_round_trip() -> Result<()> {
    native_runtime_round_trip(upstream040::SCHEME, false)
}

#[test]
#[ignore = "requires the Delta 0.4.2 archive and native SDK in an isolated cache"]
fn delta_patch_streamline_opt_in_round_trip() -> Result<()> {
    native_runtime_round_trip(cloud::DELTA_041_SCHEME, false)
}

#[test]
#[ignore = "requires the signed Delta patch and official Streamline SDK in an isolated cache"]
fn miles_patch_streamline_opt_in_round_trip() -> Result<()> {
    native_runtime_round_trip(cloud::DELTA_041_SCHEME, true)
}

fn native_runtime_round_trip(scheme: &str, miles: bool) -> Result<()> {
    use runtime_files::NativeComponent;
    let sdk =
        std::fs::read(std::env::var_os("RTXFG_TEST_SL_COMMON").context("missing fixture SDK")?)?;
    let mut original = sdk.clone();
    original.extend_from_slice(b"original game plugin");
    let (_data, mut c) = controller();
    let game_dir = tempfile::tempdir()?;
    let base = if miles {
        let apps = game_dir.path().join("steamapps");
        std::fs::create_dir_all(apps.join("common"))?;
        std::fs::write(
            apps.join("appmanifest_1817190.acf"),
            "\"appid\" \"1817190\"\n\"installdir\" \"Native\"",
        )?;
        apps.join("common")
    } else {
        game_dir.path().to_path_buf()
    };
    let mut targets = Vec::new();
    for renderer in ["Native", "WithoutStreamline"] {
        let folder = base.join(renderer);
        std::fs::create_dir(&folder)?;
        let exe = folder.join(if miles && renderer == "Native" {
            "MilesMorales.exe"
        } else {
            "TestGame.exe"
        });
        std::fs::copy(std::env::current_exe()?, &exe)?;
        targets.push(exe.display().to_string());
    }
    let native = base.join("Native");
    let plugin = native.join("sl.common.dll");
    let interposer = native.join("sl.interposer.dll");
    let native_dlls = [
        (NativeComponent::SuperResolution, "nvngx_dlss.dll"),
        (NativeComponent::RayReconstruction, "nvngx_dlssd.dll"),
        (NativeComponent::FrameGeneration, "nvngx_dlssg.dll"),
    ];
    for (_, name) in native_dlls {
        std::fs::write(native.join(name), &original)?;
    }
    std::fs::write(&plugin, &original)?;
    let original_entry: &[u8] = if miles {
        &original
    } else {
        b"original game interposer"
    };
    std::fs::write(&interposer, original_entry)?;
    if miles {
        std::fs::write(native.join("sl.dlss_g.dll"), &original)?;
    }
    let game = Game {
        exe: targets[0].clone(),
        targets: targets.clone(),
        ..Default::default()
    };
    c.focus = Some(game.exe.clone());
    c.games = vec![game.clone()];
    c.set_selection(scheme.into(), 1, vec!["version.dll".into()]);
    for kinds in [
        BTreeSet::new(),
        BTreeSet::from([NativeComponent::FrameGeneration]),
        BTreeSet::from(NativeComponent::ALL),
    ] {
        let opt_in = kinds.contains(&NativeComponent::Streamline);
        c.request_patch(false);
        finish(&mut c)?;
        let choices = &c
            .patch_install_plan
            .as_ref()
            .context("no installation dialog")?
            .dlssg_options;
        assert!(
            choices
                .iter()
                .any(|o| o.exe == targets[0] && o.unavailable.is_empty())
        );
        assert!(
            choices
                .iter()
                .any(|o| o.exe == targets[1] && o.unavailable.len() == NativeComponent::ALL.len())
        );
        assert!(c.selected_native_components.runtimes.is_empty());
        assert!(c.selected_native_components.yanyun.is_empty());
        // Launcher metadata may arrive between the probe and the click.
        c.games[0]
            .extra
            .insert("name_identity".into(), json!({"title": "Localized game"}));
        let mut checked = NativeSelections::default();
        if !kinds.is_empty() {
            checked.runtimes.insert(targets[0].clone(), kinds.clone());
        }
        c.confirm = None; // The native dialog consumes the pending prompt on opening.
        c.confirm_patch_options(vec![], checked)?;
        finish(&mut c)?;
        let deploy = game.deployment_targets();
        for t in &deploy {
            assert!(t.directory.join("version.dll").is_file());
        }
        assert_eq!(
            core::digest(&plugin)?,
            core::hash(if opt_in { &sdk } else { &original })
        );
        assert_eq!(
            runtime_files::installed_package_version(
                &game.deployment_target(std::path::Path::new(&targets[0])),
                "streamline"
            )?
            .as_deref(),
            opt_in.then_some(runtime_files::NATIVE_STREAMLINE_VERSION)
        );
        assert!(!base.join("WithoutStreamline/sl.common.dll").exists());
        for (kind, name) in native_dlls {
            let updated = kinds.contains(&kind);
            assert_eq!(
                core::digest(&native.join(name))? != core::hash(&original),
                updated
            );
            if updated {
                assert!(
                    win::file_version(&native.join(name))?
                        .0
                        .starts_with(kind.version())
                );
            }
            assert!(!base.join("WithoutStreamline").join(name).exists());
        }
        if miles && opt_in {
            assert_eq!(
                core::digest(&interposer)?,
                "b1d7395aebd7b9722841d64dcf7433680020b6a8e421f851c16d5ba0c2182edf"
            );
        } else {
            assert_eq!(std::fs::read(&interposer)?, original_entry);
        }
        c.request_patch(true);
        finish(&mut c)?;
        assert_eq!(core::digest(&plugin)?, core::hash(&original));
        assert_eq!(std::fs::read(&interposer)?, original_entry);
        for (_, name) in native_dlls {
            assert_eq!(core::digest(&native.join(name))?, core::hash(&original));
        }
        for t in &deploy {
            assert!(!t.directory.join("version.dll").exists());
            assert!(!t.directory.join(".rtx-fg-runtimes").exists());
        }
    }
    c.request_patch(false);
    finish(&mut c)?;
    assert!(c.selected_native_components.runtimes.is_empty());
    assert!(c.selected_native_components.yanyun.is_empty());
    assert!(c.patch_install_plan.is_some());
    c.cancel_patch();
    assert!(c.patch_install_plan.is_none() && !native.join("version.dll").exists());
    c.close();
    c.tick_close();
    Ok(())
}

#[test]
#[ignore = "explicit six-package download and signed-file deployment in isolated LOCALAPPDATA; no DLL execution"]
fn all_current_signed_schemes_share_uninstall_and_manual_reinstall() -> Result<()> {
    let root = PathBuf::from(std::env::var("RTXFG_PRESET_QA")?);
    anyhow::ensure!(
        std::env::var("LOCALAPPDATA")?.contains("v4327-presets"),
        "isolated cache required"
    );
    let catalog = cloud::bundled();
    let schemes = catalog
        .schemes()
        .into_iter()
        .map(|p| p.scheme_id.clone())
        .collect::<BTreeSet<_>>();
    assert_eq!(schemes.len(), 6);
    let mut report = Vec::new();
    for scheme in schemes {
        let (_data, mut c) = controller();
        eprintln!("{scheme}: download and initial installation");
        let game_dir = tempfile::tempdir_in(&root)?;
        let mut paths = Vec::new();
        for name in ["DX12", "Alternative"] {
            let dir = game_dir.path().join(name);
            std::fs::create_dir(&dir)?;
            let exe = dir.join("IsolatedPresetGame.exe");
            std::fs::copy(std::env::current_exe()?, &exe)?;
            std::fs::write(dir.join("unrelated-mod.txt"), b"preserve")?;
            paths.push(exe.display().to_string());
        }
        let identity = recommendations::GameIdentity::new(
            "steam:2012510".into(),
            "Isolated preset QA".into(),
        )?;
        let game = Game {
            exe: paths[0].clone(),
            targets: paths.clone(),
            extra: [("recommendation_game".into(), json!(identity))]
                .into_iter()
                .collect(),
            ..Default::default()
        };
        c.games = vec![game.clone()];
        c.focus = Some(game.exe.clone());
        c.set_selection(scheme.clone(), 1, vec!["version.dll".into()]);
        let targets = game.deployment_targets();
        let policy = &catalog.scheme_policies[&scheme];
        let defaults = presets::defaults(&policy.parameter_profile, &policy.defaults);
        let (key, value) = changed_parameter(&policy.parameter_profile, &defaults);
        let paths: BTreeSet<_> = paths.into_iter().collect();
        // Real download/verified cache preparation, installation and completion events.
        c.perform(false, paths.clone());
        finish(&mut c)?;
        let baseline = targets
            .iter()
            .map(|t| presets::inspect_at(t, &catalog).map(|v| v.unwrap().1))
            .collect::<Result<Vec<_>>>()?;
        assert_ne!(
            baseline[0][&key], value,
            "test must change a value: {scheme}"
        );
        for target in &targets {
            let context = presets::Context::new(&scheme, policy, &target.game_exe);
            core::apply_parameters_at(
                target,
                &context,
                &BTreeMap::from([(key.clone(), value.clone())]),
            )?;
        }
        if scheme == rtx_fg_manager::encore::SCHEME {
            rtx_fg_manager::neural_runtime::install_many(
                &targets,
                "310.9.16",
                false,
                &AtomicBool::new(false),
                &mut |_| {},
            )?;
            for target in &targets {
                core::apply_parameters_at(
                    target,
                    &presets::Context::new(&scheme, policy, &target.game_exe),
                    &BTreeMap::from([("nrEnabled".into(), "1".into())]),
                )?;
            }
        }
        let recipe = recommendations::installed_recipe(
            &game,
            identity,
            &catalog,
            "RTX 4060".into(),
            "581.80".into(),
        )?;
        std::fs::write(
            root.join(format!("{scheme}-recipe.json")),
            serde_json::to_vec_pretty(&recipe)?,
        )?;
        assert_eq!(recipe.presets.as_ref().unwrap().values[&key], value);
        c.perform(true, paths.clone());
        finish(&mut c)?;
        // Apply the same public-card pipeline as the UI, without publishing a fake card.
        eprintln!("{scheme}: shared patch, parameters and runtimes");
        c.use_recommendation(recipe.clone(), None, shared::Action::InstallAndApply)?;
        finish(&mut c)?;
        for target in &targets {
            assert_eq!(
                presets::inspect_at(target, &catalog)?.unwrap().1[&key],
                value,
                "shared values not installed: {scheme}"
            );
        }
        let shared_values = c.preset_values(&game.exe);
        // A direct reinstall/update preserves installed values.
        eprintln!("{scheme}: in-place installation preserves shared values");
        c.perform(false, paths.clone());
        finish(&mut c)?;
        assert_eq!(
            c.preset_values(&game.exe)[&key],
            value,
            "existing install must be preserved: {scheme}"
        );
        eprintln!("{scheme}: complete uninstall");
        c.perform(true, paths.clone());
        finish(&mut c)?;
        for target in &targets {
            assert!(core::record(&target.directory)?.is_none());
            assert!(presets::inspect_at(target, &catalog)?.is_none());
            assert!(!target.directory.join("nvngx_dlssnr.dll").exists());
            assert_eq!(
                std::fs::read(target.directory.join("unrelated-mod.txt"))?,
                b"preserve"
            );
        }
        assert_eq!(
            c.preset_values(&game.exe)[&key],
            defaults[&key],
            "UI retained shared value: {scheme}"
        );
        // Emulate a 4.3.26 cache or an immediate click before the status refresh.
        eprintln!("{scheme}: manual reinstall with stale saved snapshot");
        c.channel.send(Event::PresetApplied(
            game.exe.clone(),
            scheme.clone(),
            shared_values,
        ));
        c.events();
        // Legacy caches can retain a field list even though no edit is pending.
        c.games[0]
            .extra
            .entry("preset_dirty_keys")
            .or_insert_with(|| json!({}))[&scheme] = json!([&key]);
        assert!(c.explicit_preset_values(&game.exe, &scheme).is_empty());
        c.perform(false, paths.clone());
        finish(&mut c)?;
        for (target, expected) in targets.iter().zip(&baseline) {
            let actual = presets::inspect_at(target, &catalog)?.unwrap().1;
            assert_eq!(
                &actual, expected,
                "manual reinstall replayed shared values: {scheme}"
            );
        }
        assert_eq!(c.preset_values(&game.exe)[&key], baseline[0][&key]);
        c.perform(true, paths);
        finish(&mut c)?;
        c.save();
        let persisted = c.state.clone();
        c.close();
        c.tick_close();
        let restart = tempfile::tempdir()?;
        let mut c = Controller::new(
            restart.path().into(),
            persisted,
            None,
            Some(restart.path().join("test.json")),
        );
        c.focus = Some(game.exe.clone());
        assert_eq!(
            c.preset_values(&game.exe)[&key],
            defaults[&key],
            "restart resurrected old values: {scheme}"
        );
        c.close();
        c.tick_close();
        report.push(json!({"scheme":scheme,"directories":2,"shared_key":key,"shared_value":value,"manual_default":baseline[0][&key],"passed":true}));
        std::fs::write(
            root.join("signed-roundtrip.json"),
            serde_json::to_vec_pretty(&report)?,
        )?;
        eprintln!("{scheme}: passed");
    }
    Ok(())
}
