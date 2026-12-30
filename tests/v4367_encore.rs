//! End-to-end metadata, numeric boundaries, native engine detection and install decisions.
use anyhow::Result;
use rtx_fg_manager::{
    encore,
    encore_install::{Choice, Frames, Reconstruction},
    presets::Values,
    scanner,
};
use std::fs;

#[test]
fn encore280_actual_section_names_types_and_boundaries() -> Result<()> {
    let new = Some("2.8.0");
    let template=br#"{
        "configVersion":4,
        "smoothMotion":{"smoothMotionEnabled":false,"smoothMotionLowLatency":false},
        "dlssSuperResolution":{"fgFlowScale":100},
        "compatibility":{"dlssgQuickWarmup":true},
        "neuralRendering":{"core":{"nrEnabled":false,"nrPlacement":"present"},"optimizations":{"nrPrecision":"fast"}},
        "vendor":{"fgFlowScale":4}
    }"#;
    let v = encore::read_for_version(template, new)?;
    for (k, value, restart) in [
        ("smoothMotionLowLatency", "0", true),
        ("dlssgQuickWarmup", "1", true),
        ("fgFlowScale", "100", false),
    ] {
        assert_eq!(v[k], value);
        let f = encore::field(k).unwrap();
        assert_eq!(encore::defaults_for_version(new)[k], value);
        assert!(encore::field_available(f, new));
        assert_eq!(encore::requires_restart(f, new), restart);
        for ver in [None, Some("2.5.0"), Some("2.7.0"), Some("2.8.0-beta.1")] {
            assert!(!encore::field_available(f, ver));
            assert!(
                encore::configure_for_version(
                    template,
                    &Values::from([(k.into(), value.into())]),
                    ver
                )
                .is_err()
            );
        }
    }
    assert_eq!(v["nrEnabled"], "0");
    assert!(!encore::field_enabled("fgFlowScale", &v, None));
    assert!(!encore::field_enabled("smoothMotionLowLatency", &v, None));
    assert!(encore::field_enabled("dlssgQuickWarmup", &v, None));
    for n in ["33", "50", "100"] {
        let changes = Values::from([
            ("fgFlowScale".into(), n.into()),
            ("dlssgQuickWarmup".into(), "0".into()),
            ("smoothMotionLowLatency".into(), "1".into()),
        ]);
        let bytes = encore::configure_for_version(template, &changes, new)?;
        let reloaded = encore::read_for_version(&bytes, new)?;
        let doc: serde_json::Value = serde_json::from_slice(&bytes)?;
        assert_eq!(doc["dlssSuperResolution"]["fgFlowScale"], n.parse::<u64>()?);
        assert_eq!(doc["compatibility"]["dlssgQuickWarmup"], false);
        assert_eq!(doc["smoothMotion"]["smoothMotionLowLatency"], true);
        assert_eq!(doc["vendor"]["fgFlowScale"], 4);
        assert!(doc["frameGeneration"].get("fgFlowScale").is_none());
        for (k, v) in &changes {
            assert_eq!(&reloaded[k], v);
        }
        assert_eq!(encore::configure_for_version(&bytes, &changes, new)?, bytes);
    }
    for n in ["32", "101", "-1", "50.0", "5e1", " 33", ""] {
        assert!(
            encore::configure_for_version(
                template,
                &Values::from([("fgFlowScale".into(), n.into())]),
                new
            )
            .is_err(),
            "{n}"
        );
    }
    for invalid in [
        r#"{"dlssSuperResolution":{"fgFlowScale":"50"}}"#,
        r#"{"dlssSuperResolution":{"fgFlowScale":33.5}}"#,
        r#"{"smoothMotion":{"smoothMotionLowLatency":0}}"#,
        r#"{"compatibility":{"dlssgQuickWarmup":1}}"#,
        r#"{"compatibility":{"dlssgQuickWarmup":null}}"#,
    ] {
        assert!(
            encore::read_for_version(invalid.as_bytes(), new).is_err(),
            "{invalid}"
        );
        assert!(
            encore::configure_for_version(invalid.as_bytes(), &Values::new(), new).is_err(),
            "{invalid}"
        );
    }
    let mut enabled = v;
    enabled.insert("frameGenerationWithoutGameFg".into(), "1".into());
    assert!(encore::field_enabled("fgFlowScale", &enabled, None));
    enabled.insert("smoothMotionEnabled".into(), "1".into());
    assert!(encore::field_enabled(
        "smoothMotionLowLatency",
        &enabled,
        None
    ));
    Ok(())
}

#[test]
fn encore280_new_spatial_choices_are_versioned_and_need_no_neural_runtime() {
    let mut plan = Choice::new("Game.exe".into(), "Game".into(), &Default::default(), false);
    plan.frames = Some(Frames::None);
    plan.components.patch = true;
    plan.components.sr = false;
    plan.components.intel = false;
    plan.screen = true;
    for (ver, count) in [
        ("2.2.0", 4),
        ("2.3.0", 5),
        ("2.5.0", 6),
        ("2.7.0", 6),
        ("2.8.0", 8),
    ] {
        plan.version = Some(ver.into());
        let mut options = 0;
        for engine in Reconstruction::ALL {
            assert!(!engine.label().is_empty());
            plan.reconstruction = Some(engine);
            if engine.available(Some(ver)) {
                options += 1;
            }
            if !encore::spatial_upscaler(engine.engine()) {
                continue;
            }
            let applied = plan.values();
            let expected = match engine {
                Reconstruction::Sgsr | Reconstruction::MwsrQuality => ver == "2.8.0",
                Reconstruction::Mwsr => ver >= "2.5.0",
                Reconstruction::Fsr1 => ver >= "2.3.0",
                _ => true,
            };
            assert_eq!(applied.is_some(), expected, "{engine:?} {ver}");
            if let Some(v) = applied {
                assert_eq!(v["dlssWithoutGameDlssEngine"], engine.engine());
                assert_eq!(v["dlssWithoutGameDlssOutput"], "screen");
                for key in ["spatialAa", "spatialSharpness", "spatialAaPlacement"] {
                    assert!(encore::field_enabled(key, &v, None), "{key} {engine:?}");
                }
                assert!(encore::configure_for_version(b"{}", &v, Some(ver)).is_ok());
            }
        }
        assert_eq!(options, count);
    }
}

#[test]
fn encore280_tensor_choices_do_not_conflate_fsr_xess_and_xefg() -> Result<()> {
    let new = Some("2.8.0");
    let values = encore::defaults_for_version(new);
    assert!(!encore::field_enabled_for_game(
        "xessTensorCores",
        &values,
        Some("2.7.0"),
        true
    ));
    assert!(!encore::field_enabled_for_game(
        "xessTensorCores",
        &values,
        new,
        false
    ));
    assert!(encore::field_enabled_for_game(
        "xessTensorCores",
        &values,
        new,
        true
    ));
    assert!(!encore::field_enabled_for_game(
        "xefgTensorCores",
        &values,
        new,
        true
    ));
    let temp = tempfile::tempdir()?;
    let exe = temp.path().join("Game.exe");
    fs::write(&exe, b"fixture")?;
    for name in [
        "ffx_fsr3upscaler_x64.dll",
        "libxess_fg.dll",
        "libxess_dx11.dll",
        "libxess.dll",
    ] {
        fs::write(temp.path().join(name), vec![0; 4096])?;
    }
    let e = scanner::inspect(&exe);
    assert!(e.mfg_other_upscaler);
    assert!(!e.native_xess);
    Ok(())
}

#[test]
#[ignore = "needs RTXFG_XESS_FIXTURE pointing to a real Intel libxess.dll"]
fn real_xess_counts_only_in_game_not_private_runtime_directories() -> Result<()> {
    let source = std::env::var_os("RTXFG_XESS_FIXTURE").expect("missing local fixture");
    let tmp = tempfile::tempdir()?;
    let exe = tmp.path().join("Game.exe");
    fs::write(&exe, b"fixture")?;
    for name in ["OptiScaler", "rtx-encore-runtimes", "RTXMFG-XeSS"] {
        let private = tmp.path().join(name);
        fs::create_dir_all(&private)?;
        fs::copy(&source, private.join("libxess.dll"))?;
        assert!(!scanner::inspect(&exe).native_xess, "misidentified {name}");
    }
    let native = tmp.path().join("Plugins/XeSS/Binaries/Win64");
    fs::create_dir_all(&native)?;
    fs::copy(&source, native.join("libxess.dll"))?;
    assert!(scanner::inspect(&exe).native_xess);
    Ok(())
}
