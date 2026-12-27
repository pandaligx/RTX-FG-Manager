//! Local file transactions only. No game process, real user directory or GPU required.
use anyhow::Result;
use rtx_fg_manager::{cleanup, cloud, core, diagnostics, presets, upstream040 as sm86};
use std::{collections::BTreeMap, fs, path::PathBuf};

const ORIGINAL: &[u8] = b"[/Script/Engine.RendererSettings]\nr.Streamline.DLSSG.Load=1\nr.XeFG.Load=0\nr.FidelityFX.FI.Load=0\n";
const NATIVE_XESS: &[u8] = b"[/Script/Engine.RendererSettings]\nr.XeFG.Load=1\nr.Streamline.DLSSG.Load=0\nr.FidelityFX.FI.Load=0\n";
const NATIVE_FSR: &[u8] = b"[/Script/Engine.RendererSettings]\r\nr.XeFG.Load=0\r\nr.Streamline.DLSSG.Load=0\r\nr.FidelityFX.FI.Load=1\r\n";
// 1.0.0.17 writes these same three switches in another order on exit when writable.
const GAME_REWRITE: &[u8] = b"[/Script/Engine.RendererSettings]\nr.XeFG.Load=0\nr.FidelityFX.FI.Load=0\nr.Streamline.DLSSG.Load=1\n";
const EXE: &str = "SilverPalaceClient-Win64-Shipping.exe";
const INI: &[u8] = include_bytes!("fixtures/catalog043/dlssg_sm86.ini");

fn pe(dll: bool) -> Vec<u8> {
    let mut bytes = vec![0; 512];
    bytes[..2].copy_from_slice(b"MZ");
    bytes[60..64].copy_from_slice(&128u32.to_le_bytes());
    bytes[128..132].copy_from_slice(b"PE\0\0");
    bytes[132..134].copy_from_slice(&0x8664u16.to_le_bytes());
    bytes[148..150].copy_from_slice(&240u16.to_le_bytes());
    bytes[150..152].copy_from_slice(&(if dll { 0x2000u16 } else { 2 }).to_le_bytes());
    bytes[152..154].copy_from_slice(&0x20bu16.to_le_bytes());
    bytes
}

struct Fixture {
    _temp: tempfile::TempDir,
    target: core::DeploymentTarget,
    context: presets::Context,
    engine: PathBuf,
}

impl Fixture {
    fn new(project: &str, name: &str) -> Result<Self> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("Test Game").join(project);
        let bin = root.join("Binaries/Win64");
        fs::create_dir_all(&bin)?;
        let exe = bin.join(name);
        fs::write(&exe, pe(false))?;
        let target = core::DeploymentTarget::for_game(&exe);
        let policy = presets::policy_for_version(
            &cloud::bundled().scheme_policies[sm86::SCHEME],
            Some(sm86::BUGFIX2),
        );
        let context = presets::Context::new(sm86::SCHEME, &policy, &exe);
        Ok(Self {
            _temp: temp,
            target,
            context,
            engine: root.join("Saved/Config/WindowsClient/Engine.ini"),
        })
    }
    fn silver() -> Result<Self> {
        Self::new("SilverPalace", EXE)
    }
    fn seed(&self, bytes: &[u8]) -> Result<()> {
        fs::create_dir_all(self.engine.parent().unwrap())?;
        fs::write(&self.engine, bytes)?;
        Ok(())
    }
    fn install(&self, version: &str, engine: &str) -> Result<()> {
        let edits = presets::Values::from([("fg_engine".into(), engine.into())]);
        let mut entry = pe(true);
        if version == "0.4.3" {
            entry[500] = 1;
        }
        let mut files = BTreeMap::from([
            ("version.dll".into(), entry),
            (core::INI.into(), self.context.configure(INI, &edits)?),
        ]);
        for name in sm86::COMPONENTS_043 {
            files.insert(
                name.into(),
                if name.ends_with(".dll") {
                    pe(true)
                } else {
                    b"test".to_vec()
                },
            );
        }
        core::deploy_prepared_context_at_with_overrides(
            &self.target,
            sm86::BACKEND,
            &["version.dll".into()],
            None,
            files,
            Some("0.4.3"),
            Some(&self.context),
            Some(&edits),
            Some(version),
        )?;
        Ok(())
    }
    fn apply(&self, engine: &str) -> Result<()> {
        let values = presets::Values::from([("fg_engine".into(), engine.into())]);
        core::apply_parameters_at(&self.target, &self.context, &values)
    }
    fn check_xess(&self) -> Result<()> {
        let (text, _) = diagnostics::decode_ini(&fs::read(&self.engine)?)?;
        for (key, value) in [
            ("r.XeFG.Load", "0"),
            ("r.Streamline.DLSSG.Load", "1"),
            ("r.FidelityFX.FI.Load", "0"),
        ] {
            assert_eq!(
                diagnostics::ini_value(&text, "/Script/Engine.RendererSettings", key)?.as_deref(),
                Some(value),
                "{key} in {text}"
            );
        }
        for key in [
            "r.NGX.DLSS.DilateMotionVectors",
            "r.Streamline.DilateMotionVectors",
        ] {
            assert_eq!(
                diagnostics::ini_value(&text, "SystemSettings", key)?.as_deref(),
                Some("0")
            );
        }
        assert!(fs::metadata(&self.engine)?.permissions().readonly());
        Ok(())
    }
    fn game_rewrite(&self, bytes: &[u8]) -> Result<()> {
        // Give the fixture the same writable permissions as its patch INI.
        fs::set_permissions(
            &self.engine,
            fs::metadata(self.target.directory.join(core::INI))?.permissions(),
        )?;
        fs::write(&self.engine, bytes)?;
        Ok(())
    }
    fn uninstall(&self) -> Result<()> {
        let outcome = cleanup::clean_outcome_at(&self.target)?;
        assert!(outcome.complete, "{}", outcome.message);
        assert!(!self.target.directory.join(core::OWN).exists());
        Ok(())
    }
}

#[test]
fn native_xess_and_fsr_route_through_streamline_then_restore_exactly() -> Result<()> {
    for original in [NATIVE_XESS, NATIVE_FSR, b"[User]\nGamma=2.2\n" as &[u8]] {
        let f = Fixture::silver()?;
        f.seed(original)?;
        f.install(sm86::BUGFIX2, "XeSS")?;
        f.check_xess()?;
        let first = fs::read(&f.engine)?;
        f.apply("XeSS")?;
        assert_eq!(fs::read(&f.engine)?, first);
        f.apply("DLSS")?;
        assert_eq!(fs::read(&f.engine)?, original);
        assert!(!fs::metadata(&f.engine)?.permissions().readonly());
        f.apply("XeSS")?;
        f.check_xess()?;
        f.uninstall()?;
        assert_eq!(fs::read(&f.engine)?, original);
        assert!(!fs::metadata(&f.engine)?.permissions().readonly());
    }
    Ok(())
}

#[test]
fn older_motion_only_receipt_can_be_repaired_or_uninstalled() -> Result<()> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    for repair in [false, true] {
        let f = Fixture::silver()?;
        f.seed(NATIVE_XESS)?;
        f.install(sm86::BUGFIX2, "XeSS")?;
        let marker = f
            .target
            .directory
            .join(core::OWN)
            .join("silver-palace-engine.json");
        let mut old: serde_json::Value = serde_json::from_slice(&fs::read(&marker)?)?;
        let legacy = [NATIVE_XESS,b"[SystemSettings]\nr.NGX.DLSS.DilateMotionVectors=0\nr.Streamline.DilateMotionVectors=0\n"].concat();
        old["schema"] = 2.into();
        old["original"] = STANDARD.encode(NATIVE_XESS).into();
        old["applied_hash"] = core::hash(&legacy).into();
        fs::write(&marker, serde_json::to_vec(&old)?)?;
        f.game_rewrite(&legacy)?;
        let mut permissions = fs::metadata(&f.engine)?.permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&f.engine, permissions)?;
        if repair {
            f.apply("XeSS")?;
            f.check_xess()?;
            f.apply("XeSS")?;
            f.check_xess()?;
        }
        f.uninstall()?;
        assert_eq!(fs::read(&f.engine)?, NATIVE_XESS);
        assert!(!fs::metadata(&f.engine)?.permissions().readonly());
    }
    Ok(())
}

#[test]
fn only_owned_keys_are_undone_after_user_edits_and_reapply() -> Result<()> {
    for original in [NATIVE_XESS, b"[User]\nQuality=2\n" as &[u8]] {
        let f = Fixture::silver()?;
        f.seed(original)?;
        f.install(sm86::BUGFIX2, "XeSS")?;
        let extra = b"[Custom]\nGamma=1.5\n";
        f.game_rewrite(&[fs::read(&f.engine)?.as_slice(), extra].concat())?;
        f.apply("XeSS")?;
        f.check_xess()?;
        f.uninstall()?;
        assert_eq!(fs::read(&f.engine)?, [original, extra].concat());
    }
    Ok(())
}

#[test]
fn duplicate_renderer_selection_is_rejected_before_deploying() -> Result<()> {
    let f = Fixture::silver()?;
    let ini = [NATIVE_XESS, b"R.XeFG.Load=0\n"].concat();
    f.seed(&ini)?;
    assert!(f.install(sm86::BUGFIX2, "XeSS").is_err());
    assert_eq!(fs::read(&f.engine)?, ini);
    assert!(!f.target.directory.join("version.dll").exists());
    assert!(!f.target.directory.join(core::OWN).exists());
    Ok(())
}

#[test]
fn game_rewrite_after_exit_can_be_reapplied_switched_or_uninstalled() -> Result<()> {
    let f = Fixture::silver()?;
    f.seed(ORIGINAL)?;
    f.install(sm86::BUGFIX2, "XeSS")?;
    let marker = f
        .target
        .directory
        .join(core::OWN)
        .join("silver-palace-engine.json");
    let mut previous: serde_json::Value = serde_json::from_slice(&fs::read(&marker)?)?;
    previous["schema"] = 1.into();
    previous.as_object_mut().unwrap().remove("original_hash");
    // The first remote preview wrote a v1 receipt in struct field order.
    let backup = fs::read_to_string(&marker)?;
    let (prefix, _) = backup.split_once(",\"original_hash\":").unwrap();
    let legacy = prefix
        .replace("\"schema\":2", "\"schema\":1")
        .replace("\"schema\":3", "\"schema\":1")
        + "}";
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&legacy)?,
        previous
    );
    fs::write(&marker, legacy)?;
    f.game_rewrite(GAME_REWRITE)?;
    f.apply("XeSS")?;
    f.check_xess()?;
    f.game_rewrite(GAME_REWRITE)?;
    f.apply("DLSS")?;
    assert_eq!(fs::read(&f.engine)?, ORIGINAL);
    f.apply("XeSS")?;
    f.game_rewrite(GAME_REWRITE)?;
    f.uninstall()?;
    assert_eq!(fs::read(&f.engine)?, ORIGINAL);
    assert!(!fs::metadata(f.engine)?.permissions().readonly());
    Ok(())
}

#[test]
fn every_game_switch_order_restores_exactly_without_touching_the_pipeline_cache() -> Result<()> {
    // The live client rewrote just these three lines between normal exits.
    let lines: Vec<_> = std::str::from_utf8(ORIGINAL)?
        .split_inclusive('\n')
        .collect();
    for [a, b, c] in [
        [1, 2, 3],
        [1, 3, 2],
        [2, 1, 3],
        [2, 3, 1],
        [3, 1, 2],
        [3, 2, 1],
    ] {
        let f = Fixture::silver()?;
        let before = [lines[0], lines[a], lines[b], lines[c]].concat();
        f.seed(before.as_bytes())?;
        let cache = f
            .engine
            .ancestors()
            .nth(3)
            .unwrap()
            .join("SilverPalace_PCD3D_SM6.upipelinecache");
        let sample = [0x5au8; 366];
        fs::write(&cache, sample)?;
        let modified = fs::metadata(&cache)?.modified()?;
        f.install(sm86::BUGFIX2, "XeSS")?;
        f.game_rewrite(GAME_REWRITE)?;
        f.apply("DLSS")?;
        assert_eq!(fs::read(&f.engine)?, before.as_bytes(), "switch {a}{b}{c}");
        assert!(!fs::metadata(&f.engine)?.permissions().readonly());
        f.apply("XeSS")?;
        f.check_xess()?;
        f.game_rewrite(ORIGINAL)?;
        f.uninstall()?;
        assert_eq!(
            fs::read(&f.engine)?,
            before.as_bytes(),
            "uninstall {a}{b}{c}"
        );
        assert!(!fs::metadata(&f.engine)?.permissions().readonly());
        assert_eq!(fs::read(&cache)?, sample);
        assert_eq!(fs::metadata(&cache)?.modified()?, modified);
    }
    Ok(())
}

#[test]
fn a_changed_renderer_choice_is_not_treated_as_reordered_lines() -> Result<()> {
    let f = Fixture::silver()?;
    f.seed(ORIGINAL)?;
    f.install(sm86::BUGFIX2, "XeSS")?;
    let changed = std::str::from_utf8(GAME_REWRITE)?.replace("r.XeFG.Load=0", "r.XeFG.Load=1");
    f.game_rewrite(changed.as_bytes())?;
    f.apply("XeSS")?;
    f.check_xess()?;
    f.uninstall()?;
    assert_eq!(fs::read(&f.engine)?, changed.as_bytes());
    assert!(!fs::metadata(&f.engine)?.permissions().readonly());
    Ok(())
}

#[test]
fn unrelated_edits_survive_reapply_and_cleanup() -> Result<()> {
    let f = Fixture::silver()?;
    f.seed(ORIGINAL)?;
    f.install(sm86::BUGFIX2, "XeSS")?;
    let extra = b"[User]\n; personal settings\nQuality=3\n";
    f.game_rewrite(&[fs::read(&f.engine)?.as_slice(), extra].concat())?;
    f.apply("XeSS")?;
    f.check_xess()?;
    f.uninstall()?;
    assert_eq!(fs::read(&f.engine)?, [ORIGINAL, extra].concat());
    Ok(())
}

#[test]
fn disabling_frame_generation_unwinds_the_adjustment() -> Result<()> {
    let f = Fixture::silver()?;
    f.seed(ORIGINAL)?;
    f.install(sm86::BUGFIX2, "XeSS")?;
    for (value, enabled) in [("0", false), ("1", true)] {
        let values = presets::Values::from([
            ("enabled".into(), value.into()),
            ("fg_engine".into(), "XeSS".into()),
        ]);
        core::apply_parameters_at(&f.target, &f.context, &values)?;
        if enabled {
            f.check_xess()?;
        } else {
            assert_eq!(fs::read(&f.engine)?, ORIGINAL);
            assert!(!fs::metadata(&f.engine)?.permissions().readonly());
        }
    }
    f.uninstall()
}

#[test]
fn existing_043_upgrades_to_bugfix2_with_same_xess_preset() -> Result<()> {
    let f = Fixture::silver()?;
    f.seed(ORIGINAL)?;
    f.install("0.4.3", "XeSS")?;
    assert_eq!(fs::read(&f.engine)?, ORIGINAL);
    f.install(sm86::BUGFIX2, "XeSS")?;
    f.check_xess()?;
    f.uninstall()?;
    assert_eq!(fs::read(&f.engine)?, ORIGINAL);
    Ok(())
}

#[cfg(windows)]
#[test]
fn blocked_patch_commit_puts_back_the_game_file_and_its_attributes() -> Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    let f = Fixture::silver()?;
    f.seed(ORIGINAL)?;
    f.install(sm86::BUGFIX2, "DLSS")?;
    let hold = || {
        fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(f.target.directory.join(core::INI))
    };
    let handle = hold()?;
    assert!(f.apply("XeSS").is_err());
    assert_eq!(fs::read(&f.engine)?, ORIGINAL);
    assert!(!fs::metadata(&f.engine)?.permissions().readonly());
    drop(handle);
    f.apply("XeSS")?;
    let handle = hold()?;
    assert!(f.apply("DLSS").is_err());
    f.check_xess()?;
    drop(handle);
    f.uninstall()?;
    assert_eq!(fs::read(&f.engine)?, ORIGINAL);
    Ok(())
}

#[test]
fn switching_reapplying_and_uninstall_restore_original() -> Result<()> {
    let f = Fixture::silver()?;
    f.seed(ORIGINAL)?;
    f.install(sm86::BUGFIX2, "DLSS")?;
    assert_eq!(fs::read(&f.engine)?, ORIGINAL);
    assert!(!fs::metadata(&f.engine)?.permissions().readonly());
    f.apply("XeSS")?;
    f.check_xess()?;
    let edited = fs::read(&f.engine)?;
    assert!(edited.starts_with(ORIGINAL));
    f.apply("XeSS")?;
    f.install(sm86::BUGFIX2, "XeSS")?;
    assert_eq!(fs::read(&f.engine)?, edited);
    f.apply("DLSS")?;
    assert_eq!(fs::read(&f.engine)?, ORIGINAL);
    assert!(!fs::metadata(&f.engine)?.permissions().readonly());
    f.install(sm86::BUGFIX2, "XeSS")?;
    f.check_xess()?;
    f.uninstall()?;
    assert_eq!(fs::read(&f.engine)?, ORIGINAL);
    assert!(!fs::metadata(&f.engine)?.permissions().readonly());
    Ok(())
}

#[test]
fn utf16_original_with_comments_and_readonly_survives_install() -> Result<()> {
    let f = Fixture::silver()?;
    let bytes: Vec<_> = "\u{feff}[SystemSettings]\r\n; 用户自定义\r\nR.Streamline.DilateMotionVectors = 1 ; keep\r\n[Other]\r\na=10"
        .encode_utf16().flat_map(u16::to_le_bytes).collect();
    f.seed(&bytes)?;
    let mut perms = fs::metadata(&f.engine)?.permissions();
    perms.set_readonly(true);
    fs::set_permissions(&f.engine, perms)?;
    f.install(sm86::BUGFIX2, "XeSS")?;
    f.check_xess()?;
    let (text, _) = diagnostics::decode_ini(&fs::read(&f.engine)?)?;
    assert!(text.contains("; keep\r\n") && text.ends_with("[Other]\r\na=10"));
    f.uninstall()?;
    assert_eq!(fs::read(&f.engine)?, bytes);
    assert!(fs::metadata(f.engine)?.permissions().readonly());
    Ok(())
}

#[test]
fn absent_engine_and_neighboring_files_are_respected() -> Result<()> {
    let f = Fixture::silver()?;
    f.install(sm86::BUGFIX2, "XeSS")?;
    f.check_xess()?;
    f.apply("DLSS")?;
    assert!(!f.engine.ancestors().nth(3).unwrap().exists());
    f.apply("XeSS")?;
    let other = f.engine.with_file_name("GameUserSettings.ini");
    fs::write(&other, b"keep")?;
    f.uninstall()?;
    assert!(!f.engine.exists());
    assert_eq!(fs::read(other)?, b"keep");
    Ok(())
}

#[test]
fn only_this_client_project_and_exact_fix_are_eligible() -> Result<()> {
    for (project, exe, version) in [
        ("Other", EXE, sm86::BUGFIX2),
        (
            "SilverPalace",
            "OtherClient-Win64-Shipping.exe",
            sm86::BUGFIX2,
        ),
        ("SilverPalace", EXE, "0.4.3"),
    ] {
        let f = Fixture::new(project, exe)?;
        f.seed(ORIGINAL)?;
        f.install(version, "XeSS")?;
        f.apply("XeSS")?;
        assert_eq!(fs::read(&f.engine)?, ORIGINAL);
        f.uninstall()?;
        assert_eq!(fs::read(&f.engine)?, ORIGINAL);
    }
    Ok(())
}

#[test]
fn ambiguous_game_ini_never_commits_the_patch_switch() -> Result<()> {
    let f = Fixture::silver()?;
    let duplicate = b"[SystemSettings]\nr.Streamline.DilateMotionVectors=1\nr.Streamline.DilateMotionVectors=2\n";
    f.seed(duplicate)?;
    assert!(f.install(sm86::BUGFIX2, "XeSS").is_err());
    assert!(!f.target.directory.join(core::OWN).exists());
    assert!(!f.target.directory.join("version.dll").exists());
    f.install(sm86::BUGFIX2, "DLSS")?;
    let patch = f.target.directory.join(core::INI);
    let before = fs::read(&patch)?;
    assert!(f.apply("XeSS").is_err());
    assert_eq!(fs::read(&patch)?, before);
    f.uninstall()?;
    assert_eq!(fs::read(&f.engine)?, duplicate);
    Ok(())
}

#[test]
fn reapplying_an_existing_xess_install_without_a_receipt_repairs_it() -> Result<()> {
    let f = Fixture::silver()?;
    f.seed(ORIGINAL)?;
    f.install(sm86::BUGFIX2, "DLSS")?;
    let ini = f.target.directory.join(core::INI);
    let old = diagnostics::edit_ini(&fs::read(&ini)?, "FrameGeneration", "Engine", "XeSS")?;
    fs::write(&ini, &old)?;
    f.apply("XeSS")?;
    f.check_xess()?;
    assert_eq!(fs::read(ini)?, old);
    f.uninstall()?;
    assert_eq!(fs::read(f.engine)?, ORIGINAL);
    Ok(())
}

#[test]
fn hard_links_are_not_modified() -> Result<()> {
    let f = Fixture::silver()?;
    f.seed(ORIGINAL)?;
    let second = f.engine.with_file_name("other.ini");
    fs::hard_link(&f.engine, &second)?;
    f.install(sm86::BUGFIX2, "DLSS")?;
    assert!(f.apply("XeSS").is_err());
    assert!(!fs::metadata(&second)?.permissions().readonly());
    assert_eq!(fs::read(second)?, ORIGINAL);
    f.uninstall()
}

#[test]
#[ignore = "requires the signed bugfix2 archive in an isolated cache and a fixture Engine.ini"]
fn signed_package_shared_preset_and_restore() -> Result<()> {
    signed_share_round_trip(NATIVE_FSR)
}

#[test]
#[ignore = "requires the signed bugfix2 archive in an isolated cache and a fixture Engine.ini"]
fn signed_share_with_commented_renderer_header_restores_the_recipients_file() -> Result<()> {
    signed_share_round_trip(b"[/Script/Engine.RendererSettings] ; local preset\r\nr.XeFG.Load=1\r\nr.Streamline.DLSSG.Load=0\r\nr.FidelityFX.FI.Load=0\r\n")
}

fn signed_share_round_trip(recipient_ini: &[u8]) -> Result<()> {
    use rtx_fg_manager::{
        assets, recommendation_presets as shared, recommendations, scanner, transfer,
    };
    use std::sync::atomic::AtomicBool;
    let publisher = Fixture::silver()?;
    let recipient = Fixture::silver()?;
    let catalog = cloud::bundled();
    let package = catalog.selected(sm86::SCHEME);
    let archive = assets::cache_root()?
        .join("cloud")
        .join(format!("{}.zip", package.sha256));
    assert_eq!(core::digest(&archive)?, package.sha256);
    assert_eq!(package.upstream_version.as_deref(), Some(sm86::BUGFIX2));
    let original = fs::read(std::env::var("RTXFG_SILVER_INI")?)?;
    assert_eq!(original, ORIGINAL);
    publisher.seed(&original)?;
    let second = [
        recipient_ini,
        b"[SystemSettings]\r\n; local-only\r\nQuality=3\r\nr.Streamline.DilateMotionVectors=1\r\n",
    ]
    .concat();
    let second = second.as_slice();
    recipient.seed(second)?;
    let cancel = AtomicBool::new(false);
    let on_progress =
        |p: cloud::CloudProgress| assert_ne!(p.transfer.phase, transfer::Phase::Downloading);
    let entries = vec!["version.dll".into()];
    let p =
        cloud::prepare_with_progress(&catalog, sm86::SCHEME, 1, &entries, &cancel, on_progress)?;
    core::deploy_with_outcome(
        &publisher.target,
        &p.backend,
        &entries,
        None,
        p.files,
        Some(&p.version),
        Some(&publisher.context),
        None,
        p.upstream_version.as_deref(),
    )?;
    assert_eq!(fs::read(&publisher.engine)?, original);
    publisher.apply("XeSS")?;
    publisher.check_xess()?;
    let game = |f: &Fixture| -> Result<scanner::Game> {
        Ok(serde_json::from_value(serde_json::json!({
            "exe":f.target.game_exe, "targets":[f.target.game_exe],"title":"SilverPalace"
        }))?)
    };
    let recipe = recommendations::installed_recipe(
        &game(&publisher)?,
        recommendations::GameIdentity::custom("SilverPalace")?,
        &catalog,
        "RTX 3060".into(),
        "621.14".into(),
    )?;
    let json = serde_json::to_string(&recipe)?;
    assert!(!json.contains("Engine.ini") && !json.contains("r.XeFG") && !json.contains("Binaries"));
    let card: recommendations::Recipe = serde_json::from_str(&json)?;
    assert_eq!(card.presets.as_ref().unwrap().values["fg_engine"], "XeSS");
    let other = game(&recipient)?;
    let apply = |action| shared::execute(&other, &catalog, &card, action, 1, &cancel, on_progress);
    recipient.seed(b"[SystemSettings]\n[SystemSettings]\n")?;
    assert!(apply(shared::Action::InstallAndApply).is_err());
    assert!(!recipient.target.directory.join("version.dll").exists());
    assert!(!recipient.target.directory.join(core::OWN).exists());
    recipient.seed(second)?;
    apply(shared::Action::InstallOnly)?;
    assert_eq!(fs::read(&recipient.engine)?, second);
    apply(shared::Action::ParametersOnly)?;
    recipient.check_xess()?;
    recipient.apply("DLSS")?;
    assert_eq!(fs::read(&recipient.engine)?, second);
    recipient.uninstall()?;
    apply(shared::Action::InstallAndApply)?;
    recipient.check_xess()?;
    assert!(fs::read_to_string(&recipient.engine)?.contains("local-only"));
    publisher.uninstall()?;
    recipient.uninstall()?;
    assert_eq!(fs::read(publisher.engine)?, original);
    assert_eq!(fs::read(recipient.engine)?, second);
    Ok(())
}

#[test]
fn renderer_section_comments_survive_reapplication() -> Result<()> {
    let f = Fixture::silver()?;
    let input = b"[/Script/Engine.RendererSettings] ; Quality preset\r\nr.XeFG.Load=1\r\nr.Streamline.DLSSG.Load=0\r\nr.FidelityFX.FI.Load=0\r\n";
    f.seed(input)?;
    f.install(sm86::BUGFIX2, "XeSS")?;
    f.check_xess()?;
    let after = String::from_utf8(fs::read(&f.engine)?)?;
    assert!(after.contains("; Quality preset"));
    assert_eq!(
        after.matches("[/Script/Engine.RendererSettings]").count(),
        1
    );
    f.apply("XeSS")?;
    f.uninstall()?;
    assert_eq!(fs::read(&f.engine)?, input);
    Ok(())
}

// Run through the same install/apply/cleanup entry points as the release tests.
#[test]
fn renderer_comments_keep_encoding_and_restore_all_native_modes() -> Result<()> {
    for suffix in ["", " ; 画面预设", " # 用户设置", ";Quality [custom]"] {
        for (switches, native) in [
            ("0,1,0", "DLSS"),
            ("1,0,0", "XeSS"),
            ("0,0,1", "FSR"),
            ("", "unset"),
        ] {
            for encoding in ["utf8", "utf8-bom", "utf16-le"] {
                let f = Fixture::silver()?;
                let mut source =
                    format!("[Other]\r\na=2\r\n  [/script/engine.renderersettings]{suffix}\r\n");
                for (key, value) in [
                    "r.XeFG.Load",
                    "r.Streamline.DLSSG.Load",
                    "r.FidelityFX.FI.Load",
                ]
                .iter()
                .zip(switches.split(',').filter(|s| !s.is_empty()))
                {
                    source.push_str(&format!("{key}={value}\r\n"));
                }
                let input = match encoding {
                    "utf16-le" => format!("\u{feff}{source}")
                        .encode_utf16()
                        .flat_map(u16::to_le_bytes)
                        .collect::<Vec<_>>(),
                    "utf8-bom" => format!("\u{feff}{source}").into_bytes(),
                    _ => source.as_bytes().to_vec(),
                };
                f.seed(&input)?;
                let key = format!("header={suffix:?}/{native}/{encoding}");
                f.install(sm86::BUGFIX2, "XeSS")
                    .unwrap_or_else(|err| panic!("{key}: {err:#}"));
                let live = fs::read(&f.engine)?;
                let (text, _) = diagnostics::decode_ini(&live)?;
                assert_eq!(
                    text.to_ascii_lowercase()
                        .matches("[/script/engine.renderersettings]")
                        .count(),
                    1,
                    "{key}"
                );
                assert!(text.contains(suffix) && text.contains("a=2"), "{key}");
                f.check_xess()?;
                f.apply("XeSS")?;
                assert_eq!(fs::read(&f.engine)?, live, "reapply {key}");
                f.apply("DLSS")?;
                assert_eq!(fs::read(&f.engine)?, input, "switch {key}");
                f.apply("XeSS")?;
                f.check_xess()?;
                f.uninstall()?;
                assert_eq!(fs::read(&f.engine)?, input, "uninstall {key}");
                assert!(!fs::metadata(&f.engine)?.permissions().readonly(), "{key}");
            }
        }
    }
    Ok(())
}

#[test]
fn pre_fix_schema_3_duplicate_header_receipt_supports_uninstall_and_reapply() -> Result<()> {
    // Simulate the exact schema 3 bytes that the pre-fix emitter wrote,
    // not an old receipt created by the proposed new emitter.
    let original = b"[/Script/Engine.RendererSettings] ; Quality preset\nr.XeFG.Load=0\nr.Streamline.DLSSG.Load=1\nr.FidelityFX.FI.Load=0\n";
    let legacy = [
        b"[/Script/Engine.RendererSettings]\n" as &[u8],
        original,
        b"[SystemSettings]\nr.NGX.DLSS.DilateMotionVectors=0\nr.Streamline.DilateMotionVectors=0\n",
    ]
    .concat();
    for mode in ["uninstall", "reapply", "reject_invalid_hash"] {
        let f = Fixture::silver()?;
        f.seed(original)?;
        f.install(sm86::BUGFIX2, "XeSS")?;
        let marker = f
            .target
            .directory
            .join(core::OWN)
            .join("silver-palace-engine.json");
        let mut receipt: serde_json::Value = serde_json::from_slice(&fs::read(&marker)?)?;
        assert_ne!(fs::read(&f.engine)?, legacy);
        receipt["schema"] = 3.into();
        receipt["applied_hash"] = core::hash(&legacy).into();
        f.game_rewrite(&legacy)?;
        let mut permissions = fs::metadata(&f.engine)?.permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&f.engine, permissions)?;
        fs::write(&marker, serde_json::to_vec(&receipt)?)?;
        if mode == "reapply" {
            f.apply("XeSS")?;
            f.check_xess()?;
        } else if mode == "reject_invalid_hash" {
            let mut invalid = receipt.clone();
            invalid["applied_hash"] = core::hash(b"unrelated").into();
            fs::write(&marker, serde_json::to_vec(&invalid)?)?;
            assert!(f.apply("XeSS").is_err());
            assert_eq!(fs::read(&f.engine)?, legacy);
            fs::write(&marker, serde_json::to_vec(&receipt)?)?;
        }
        f.uninstall()?;
        assert_eq!(fs::read(&f.engine)?, original);
    }
    Ok(())
}

#[test]
fn permuted_game_save_restores_prior_xefg_order() -> Result<()> {
    // Switch from an original XeFG choice to the manager's DLSS-G route.
    // The game removes SystemSettings and changes the order of the switches on exit.
    let before = b"[/Script/Engine.RendererSettings]\r\nr.XeFG.Load=1\r\nr.Streamline.DLSSG.Load=0\r\nr.FidelityFX.FI.Load=0\r\n";
    let lines = [
        "r.Streamline.DLSSG.Load=1\n",
        "r.FidelityFX.FI.Load=0\n",
        "r.XeFG.Load=0\n",
    ];
    for [a, b, c] in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        let f = Fixture::silver()?;
        f.seed(before)?;
        f.install(sm86::BUGFIX2, "XeSS")?;
        f.check_xess()?;
        let live = [
            "[/Script/Engine.RendererSettings]\n",
            lines[a],
            lines[b],
            lines[c],
        ]
        .concat();
        f.game_rewrite(live.as_bytes())?;
        f.uninstall()?;
        assert_eq!(
            std::str::from_utf8(&fs::read(&f.engine)?)?,
            std::str::from_utf8(before)?,
            "wrong line order or EOL after uninstall {a}{b}{c}"
        );
    }
    Ok(())
}
