//! The standalone OptiScaler fork. It owns one entry beside the rendering EXE.
use crate::{
    core, diagnostics,
    presets::{Parameter, Values},
};
use anyhow::{Result, ensure};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::OnceLock,
};

pub const SCHEME: &str = "optiscaler-nr-presr-mfg";
pub const PROFILE: &str = "optiscaler_nr_ini";
pub const BACKEND: &str = "optiscaler_nr";
pub fn field_since(key: &str) -> Option<&'static str> {
    match key {
        "ampere_fg_kernel" => Some("0.10.5"),
        "nr_reapply_2" | "nr_reapply_3" | "xe_dynamic" | "xe_protect_ui" => Some("0.10.10"),
        k if k.starts_with("nr_pass") && k.contains("_borrow_") => Some("0.10.16"),
        k if k.starts_with("nr_pass2_") || k.starts_with("nr_pass3_") => Some("0.10.15"),
        _ => None,
    }
}

/// The template only spells out the second pass. Its markers tell us
/// which additional per-pass settings are supported even when omitted.
pub(crate) fn has_pass_template(text: &str, key: &str) -> Result<bool> {
    let marker = match field_since(key) {
        Some("0.10.16") => "Pass2BorrowLevel",
        Some("0.10.15") => "Pass2WorkingScale",
        _ => return Ok(false),
    };
    Ok(diagnostics::ini_value(text, "DlssNr", marker)?.is_some())
}

pub(crate) fn can_write(text: &str, field: &Parameter, value: &str) -> Result<bool> {
    if field_since(field.key).is_none() {
        return Ok(true);
    }
    if diagnostics::ini_value(text, field.section, field.ini_key)?.is_some() {
        return Ok(true);
    }
    if value == "auto" {
        return Ok(false);
    }
    has_pass_template(text, field.key)
}

pub(crate) fn scale_key(key: &str) -> bool {
    matches!(key, "nr_scale" | "nr_pass2_scale" | "nr_pass3_scale")
}

pub fn visible(key: &str, values: &Values) -> bool {
    let passes = values
        .get("nr_passes")
        .and_then(|s| s.parse::<u8>().ok())
        .unwrap_or(1);
    for (n, prefix, reapply, below) in [
        (2, "nr_pass2_", "nr_reapply_2", "nr_pass2_borrow_below"),
        (3, "nr_pass3_", "nr_reapply_3", "nr_pass3_borrow_below"),
    ] {
        if key == reapply {
            return passes >= n;
        }
        if let Some(setting) = key.strip_prefix(prefix) {
            if passes < n || values.get(reapply).is_some_and(|v| v == "true") {
                return false;
            }
            let block = values.get(below).is_some_and(|v| v == "true");
            return match setting {
                "borrow_level" => block,
                "borrow_transformer" => !block,
                _ => true,
            };
        }
    }
    true
}

/// Upstream starts independent chains when *any* active, non-reapplied pass
/// overrides its inherited resolution settings. Borrowing needs the shared chain.
pub fn independent_resolution(values: &Values) -> bool {
    values.iter().any(|(key, value)| {
        (key.starts_with("nr_pass2_") || key.starts_with("nr_pass3_"))
            && !key.contains("_borrow_")
            && value != "auto"
            && visible(key, values)
    })
}

pub fn supports_field(key: &str, version: &str) -> bool {
    field_since(key).is_none_or(|since| {
        semver::Version::parse(version)
            .ok()
            .zip(semver::Version::parse(since).ok())
            .is_some_and(|(installed, first)| installed >= first)
    })
}
pub const CONFIG: &str = "OptiScaler.ini";
pub const SOURCE: &str = "https://github.com/ShyVortex/OptiScaler-NR-PreSR-MFG";
pub const HELP: &str =
    "按 Insert 打开菜单。更改后点击「保存设置」，再重启游戏。帧生成输入和输出默认为关闭。";
pub const ENTRIES: [&str; 8] = [
    "dxgi.dll",
    "winmm.dll",
    "version.dll",
    "dbghelp.dll",
    "d3d12.dll",
    "wininet.dll",
    "winhttp.dll",
    "OptiScaler.asi",
];
pub fn components() -> &'static [&'static str] {
    static LIST: OnceLock<Vec<&'static str>> = OnceLock::new();
    LIST.get_or_init(|| {
        include_str!("../assets/optiscaler-nr-files.txt")
            .lines()
            .collect()
    })
}

pub fn parameters() -> Vec<Parameter> {
    let toggle = || vec![("auto", "自动"), ("true", "开启"), ("false", "关闭")];
    let field = |key, section, ini_key, label, default, choices| Parameter {
        key,
        section,
        ini_key,
        label,
        default,
        choices,
    };
    let mut fields = vec![
        field(
            "nr_enabled",
            "DlssNr",
            "Enabled",
            "DLSS 神经渲染",
            "auto",
            toggle(),
        ),
        field(
            "nr_before_sr",
            "DlssNr",
            "RunBeforeSR",
            "在超分辨率前运行",
            "auto",
            toggle(),
        ),
        field(
            "nr_passes",
            "DlssNr",
            "Passes",
            "模型运行次数",
            "auto",
            vec![("auto", "自动"), ("1", "1"), ("2", "2"), ("3", "3")],
        ),
        field(
            "nr_model",
            "DlssNr",
            "Preset",
            "神经渲染模型",
            "auto",
            vec![
                ("auto", "自动"),
                ("0", "默认"),
                ("1", "原始模型"),
                ("2", "轻量模型（FP8）"),
            ],
        ),
        field(
            "nr_style",
            "DlssNr",
            "Style",
            "画面风格",
            "auto",
            vec![
                ("auto", "自动"),
                ("0", "标准"),
                ("1", "自然"),
                ("2", "电影"),
            ],
        ),
        field(
            "nr_scale",
            "DlssNr",
            "WorkingScale",
            "模型分辨率",
            "auto",
            vec![
                ("auto", "自动"),
                ("0.5", "50%"),
                ("0.75", "75%"),
                ("1.0", "100%"),
            ],
        ),
        field(
            "fg_enabled",
            "FrameGen",
            "Enabled",
            "帧生成",
            "auto",
            toggle(),
        ),
        field(
            "fg_input",
            "FrameGen",
            "FGInput",
            "帧生成输入",
            "auto",
            vec![
                ("auto", "自动"),
                ("nofg", "关闭"),
                ("dlssg", "DLSS-G"),
                ("nvngxfg", "NGX FG"),
                ("fsrfg", "FSR FG"),
                ("upscaler", "超分辨率"),
                ("fsrfg30", "FSR 3.0 FG"),
            ],
        ),
        field(
            "fg_output",
            "FrameGen",
            "FGOutput",
            "帧生成输出",
            "auto",
            vec![
                ("auto", "自动"),
                ("nofg", "关闭"),
                ("dlssg", "DLSS-G"),
                ("xefg", "XeFG"),
                ("fsrfg", "FSR FG"),
            ],
        ),
        field(
            "xe_enabled",
            "XeMFG",
            "UnlockMFG",
            "XeSS 多帧生成",
            "auto",
            toggle(),
        ),
        field(
            "xe_source",
            "XeMFG",
            "Source",
            "XeSS 帧生成输入",
            "Game",
            vec![("Game", "游戏"), ("OptiScaler", "OptiScaler")],
        ),
        field(
            "xe_protect_ui",
            "XeMFG",
            "ForceUIRecomposition",
            "保护游戏界面",
            "auto",
            toggle(),
        ),
        field(
            "xe_dynamic",
            "XeMFG",
            "DynamicMFG",
            "动态多帧生成",
            "auto",
            toggle(),
        ),
        field(
            "ampere_fg_kernel",
            "DLSSG",
            "AmpereMfgFgKernelMode",
            "帧生成内核模式",
            "auto",
            vec![
                ("auto", "自动"),
                ("Quality", "画质"),
                ("Performance", "性能"),
            ],
        ),
        field(
            "xe_frames",
            "XeMFG",
            "MaxInterpolatedFrames",
            "XeSS 倍率上限",
            "3",
            vec![
                ("1", "2X"),
                ("2", "3X"),
                ("3", "4X"),
                ("4", "5X"),
                ("5", "6X"),
            ],
        ),
    ];
    // Keep static INI keys for the two additional passes exposed in this
    // manager. All further per-pass controls remain editable in-game.
    macro_rules! pass {
        ($n:literal, $title:literal) => {
            [
                field(
                    concat!("nr_reapply_", $n),
                    "DlssNr",
                    concat!("Pass", $n, "Reapply"),
                    concat!($title, "重复上次变化"),
                    "auto",
                    toggle(),
                ),
                field(
                    concat!("nr_pass", $n, "_scale"),
                    "DlssNr",
                    concat!("Pass", $n, "WorkingScale"),
                    concat!($title, "模型分辨率"),
                    "auto",
                    vec![
                        ("auto", "跟随首轮"),
                        ("0.25", "25%"),
                        ("0.5", "50%"),
                        ("0.75", "75%"),
                        ("1.0", "100%"),
                        ("1.25", "125%"),
                        ("1.5", "150%"),
                        ("2.0", "200%"),
                    ],
                ),
                field(
                    concat!("nr_pass", $n, "_downscaler"),
                    "DlssNr",
                    concat!("Pass", $n, "ScalingDownscaler"),
                    concat!($title, "缩小滤镜"),
                    "auto",
                    vec![
                        ("auto", "跟随首轮"),
                        ("0", "FSR 1"),
                        ("1", "Bicubic"),
                        ("2", "Catmull-Rom"),
                        ("3", "Lanczos 2"),
                        ("4", "Lanczos 3"),
                        ("5", "Kaiser 2"),
                        ("6", "Kaiser 3"),
                        ("7", "MAGIC"),
                    ],
                ),
                field(
                    concat!("nr_pass", $n, "_transfer"),
                    "DlssNr",
                    concat!("Pass", $n, "Transfer"),
                    concat!($title, "放大方式"),
                    "auto",
                    vec![
                        ("auto", "跟随首轮"),
                        ("0", "经典"),
                        ("1", "匹配残差"),
                        ("2", "匹配残差 + 独立超分"),
                        ("3", "光照与色彩"),
                        ("4", "光照与色彩 + 独立超分"),
                        ("5", "保留边缘"),
                    ],
                ),
                field(
                    concat!("nr_pass", $n, "_upscaler"),
                    "DlssNr",
                    concat!("Pass", $n, "PrivateUpscaler"),
                    concat!($title, "独立超分辨率"),
                    "auto",
                    vec![
                        ("auto", "跟随首轮"),
                        ("0", "DLSS SR"),
                        ("1", "FSR 2.2"),
                        ("2", "FidelityFX"),
                        ("3", "XeSS"),
                    ],
                ),
                field(
                    concat!("nr_pass", $n, "_spatial"),
                    "DlssNr",
                    concat!("Pass", $n, "SpatialCompression"),
                    concat!($title, "边缘压缩"),
                    "auto",
                    toggle(),
                ),
                field(
                    concat!("nr_pass", $n, "_borrow_transformer"),
                    "DlssNr",
                    concat!("Pass", $n, "BorrowTransformer"),
                    concat!($title, "复用首轮 Transformer"),
                    "auto",
                    toggle(),
                ),
                field(
                    concat!("nr_pass", $n, "_borrow_below"),
                    "DlssNr",
                    concat!("Pass", $n, "BorrowBelow"),
                    concat!($title, "复用首轮小尺寸计算"),
                    "auto",
                    toggle(),
                ),
                field(
                    concat!("nr_pass", $n, "_borrow_level"),
                    "DlssNr",
                    concat!("Pass", $n, "BorrowLevel"),
                    concat!($title, "复用范围"),
                    "auto",
                    vec![
                        ("auto", "自动"),
                        ("2", "1/2"),
                        ("4", "1/4"),
                        ("8", "1/8"),
                        ("16", "1/16"),
                        ("32", "1/32"),
                    ],
                ),
            ]
        };
    }
    fields.extend(pass!("2", "第二轮"));
    fields.extend(pass!("3", "第三轮"));
    fields
}

// Known outputs only. An existing host/log is a conflict on first install.
const OUTPUTS: &[&str] = &[
    "OptiScaler.log",
    "nvsmooth30.log",
    "OptiScaler/dlssg_sm86/dlssg_sm86/logs/dlssg_sm86.log",
    "dlssg_sm86/logs/dlssg_sm86.log",
];
pub fn preflight(t: &core::DeploymentTarget, managed: bool) -> Result<()> {
    install_residue(t, managed).map(drop)
}

/// Inspect without changing the game. Only the locked deployment may remove
/// a verified ANR leftover, after all entry and component checks pass.
pub(crate) fn install_residue(t: &core::DeploymentTarget, managed: bool) -> Result<Option<String>> {
    ensure!(
        t.game_exe.parent() == Some(t.directory.as_path()),
        "请安装到游戏主程序所在目录"
    );
    if !managed {
        for &name in [
            "dlssg_sm86/logs",
            CONFIG,
            "OptiScaler.dll",
            "OptiScaler.asi",
        ]
        .iter()
        .chain(OUTPUTS)
        {
            ensure!(
                !core::no_links(&t.directory.join(name))?.try_exists()?,
                "游戏已有 {name}，请先还原已有安装"
            );
        }
        for item in fs::read_dir(&t.directory)? {
            let item = item?;
            ensure!(
                !rotated_log(&item.file_name().to_string_lossy()),
                "游戏已有 OptiScaler 历史日志，请先移走"
            );
        }
        for name in ENTRIES {
            let path = core::no_links(&t.directory.join(name))?;
            ensure!(
                !path.is_file()
                    || !crate::win::file_version(&path)
                        .is_ok_and(|(_, n)| n.to_ascii_lowercase().contains("optiscaler")),
                "游戏已有 OptiScaler 入口：{name}"
            );
        }
        return crate::anr::previous_host(&t.directory);
    }
    Ok(None)
}
pub fn owned_sm86_ini(name: &str, path: &Path) -> Result<bool> {
    if name != "OptiScaler/dlssg_sm86/dlssg_sm86.ini"
        || !path.is_file()
        || path.metadata()?.len() > 1024 * 1024
    {
        return Ok(false);
    }
    let bytes = fs::read(path)?;
    let Ok(text) = std::str::from_utf8(&bytes) else {
        return Ok(false);
    };
    let sections = crate::cleanup::parse_ini(text);
    Ok([
        ("FrameGeneration", "Engine"),
        ("FrameGeneration", "MaxGeneratedFrames"),
        ("Logging", "Directory"),
    ]
    .iter()
    .all(|(section, key)| sections.get(*section).is_some_and(|s| s.contains_key(*key))))
}
pub(crate) fn generated_opti_log(path: &Path) -> Result<bool> {
    let mut header = Vec::new();
    fs::File::open(path)?.take(16384).read_to_end(&mut header)?;
    Ok(header.is_empty()
        || String::from_utf8_lossy(&header).lines().any(|l| {
            l.contains("OptiScaler v0.9.97")
                || l.contains("OptiScaler v0.9.98")
                || l.contains("OptiScaler v0.10.0")
                || l.contains("OptiScaler v0.10.10")
                || l.contains("OptiScaler v0.10.11")
                || l.contains("OptiScaler v0.10.16")
                || l.contains("OptiScaler v0.10.17")
                || l.contains("OptiScaler v10.0.0")
                || l.contains("OptiScaler working as")
        }))
}
pub(crate) fn rotated_log(name: &str) -> bool {
    name.strip_prefix("OptiScaler_")
        .and_then(|s| s.strip_suffix(".log"))
        .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
}
pub fn cleanup(
    dir: &Path,
    targets: &mut BTreeMap<PathBuf, String>,
    dirs: &mut BTreeSet<PathBuf>,
) -> Result<()> {
    for &name in OUTPUTS {
        let p = core::no_links(&dir.join(name))?;
        if p.is_file() && (name != "OptiScaler.log" || generated_opti_log(&p)?) {
            targets.insert(p.clone(), core::digest(&p)?);
        }
    }
    for item in fs::read_dir(dir)? {
        let item = item?;
        let name = item.file_name();
        let name = name.to_string_lossy();
        if rotated_log(&name) {
            let p = core::no_links(&item.path())?;
            if p.is_file() && p.metadata()?.len() > 0 && generated_opti_log(&p)? {
                targets.insert(p.clone(), core::digest(&p)?);
            }
        }
    }
    for folder in ["dlssg_sm86/logs", "OptiScaler/dlssg_sm86/dlssg_sm86/logs"] {
        let root = core::no_links(&dir.join(folder))?;
        if root.is_dir() {
            for item in fs::read_dir(root)? {
                let item = item?;
                if crate::cleanup::is_log(&item.file_name().to_string_lossy()) {
                    let path = core::no_links(&item.path())?;
                    if path.is_file() {
                        targets.insert(path.clone(), core::digest(&path)?);
                    }
                }
            }
        }
    }
    for &name in components().iter().chain(OUTPUTS) {
        let mut p = dir.join(name);
        while p.pop() && p != dir && p.starts_with(dir) {
            dirs.insert(p.clone());
        }
    }
    // A previous ANR install may have left empty host directories. The
    // cleanup pass only removes empty directories, never their contents.
    crate::anr::cleanup_directories(dir, dirs);
    Ok(())
}

#[cfg(test)]
mod pass_tests {
    use super::*;
    use crate::presets;

    #[test]
    fn per_pass_settings_follow_the_dll_and_priorities() {
        assert!(supports_field("nr_reapply_2", "0.10.11"));
        assert!(!supports_field("nr_pass2_scale", "0.10.11"));
        assert!(supports_field("nr_pass2_scale", "0.10.15"));
        assert!(!supports_field("nr_pass3_borrow_level", "0.10.15"));
        assert!(supports_field("nr_pass3_borrow_level", "0.10.16"));
        assert!(!supports_field("nr_pass3_borrow_level", "unknown"));
        let mut values = presets::defaults(PROFILE, &Values::new());
        assert!(!visible("nr_reapply_2", &values));
        values.insert("nr_passes".into(), "2".into());
        assert!(visible("nr_reapply_2", &values));
        assert!(visible("nr_pass2_borrow_transformer", &values));
        assert!(!visible("nr_pass2_borrow_level", &values));
        assert!(!visible("nr_pass3_scale", &values));
        values.insert("nr_pass2_borrow_below".into(), "true".into());
        assert!(visible("nr_pass2_borrow_level", &values));
        assert!(!visible("nr_pass2_borrow_transformer", &values));
        values.insert("nr_pass3_scale".into(), "0.5".into());
        assert!(!independent_resolution(&values));
        values.insert("nr_passes".into(), "3".into());
        assert!(!presets::parameter_enabled(
            PROFILE,
            "nr_pass2_borrow_level",
            &values
        ));
        values.insert("nr_reapply_3".into(), "true".into());
        assert!(!visible("nr_pass3_scale", &values));
        assert!(presets::parameter_enabled(
            PROFILE,
            "nr_pass2_borrow_level",
            &values
        ));
        values.insert("nr_reapply_2".into(), "true".into());
        assert!(!visible("nr_pass2_borrow_below", &values));
        assert!(!visible("nr_pass2_borrow_level", &values));
    }

    #[test]
    fn implicit_pass3_defaults_are_not_edits() -> Result<()> {
        let old = b"[DlssNr]\nPasses=3\nPass2Reapply=auto\n";
        let previous = b"[DlssNr]\nPass2WorkingScale=auto\n";
        let template = b"[DlssNr]\nPass2WorkingScale=auto\nPass2BorrowLevel=auto\n";
        let saved = b"[DlssNr]\nPass2WorkingScale=auto\nPass2BorrowLevel=auto\nPass3WorkingScale=1.250000\nPass3BorrowLevel=8\n";
        let older = presets::read_values(old, PROFILE)?;
        assert!(!older.contains_key("nr_pass3_scale"));
        let prior = presets::read_values(previous, PROFILE)?;
        assert_eq!(prior["nr_pass3_scale"], "auto");
        assert!(!prior.contains_key("nr_pass3_borrow_level"));
        let fresh = presets::read_values(template, PROFILE)?;
        let mut third = fresh.iter().filter(|(key, _)| key.starts_with("nr_pass3_"));
        assert_eq!(third.clone().count(), 8);
        assert!(third.all(|(_, v)| v == "auto"));
        let current = presets::read_values(saved, PROFILE)?;
        assert_eq!(current["nr_pass3_scale"], "1.25");
        assert_eq!(current["nr_pass3_borrow_level"], "8");
        assert_eq!(
            presets::merge_context(saved, template, BACKEND, None)?,
            saved
        );
        let custom = b"[DlssNr]\nPass2WorkingScale=auto\nPass3WorkingScale=0.629\n";
        assert!(!presets::read_values(custom, PROFILE)?.contains_key("nr_pass3_scale"));
        Ok(())
    }

    #[test]
    fn documented_pass2_defaults_allow_optional_pass3_and_preserve_custom_tuning() -> Result<()> {
        let legacy = b"[DlssNr]\r\nPasses=2\r\nPass2Reapply=false\r\n";
        let current = b"[DlssNr]\r\nPasses=3\r\nPass2BorrowLevel=auto\r\nPass2WorkingScale=0.500000\r\nPass5Style=2\r\nWorkingScale=0.62\r\n";
        let new = Values::from([
            ("nr_pass3_scale".into(), "1.25".into()),
            ("nr_pass3_transfer".into(), "5".into()),
            ("nr_pass3_borrow_below".into(), "true".into()),
            ("nr_pass3_borrow_level".into(), "8".into()),
        ]);
        assert_eq!(presets::configure(legacy, PROFILE, &new)?, legacy);
        let configured = presets::configure(current, PROFILE, &new)?;
        let values = presets::read_values(&configured, PROFILE)?;
        assert_eq!(values["nr_pass2_scale"], "0.5");
        for (key, v) in &new {
            assert_eq!(&values[key], v);
        }
        let text = std::str::from_utf8(&configured)?;
        assert!(text.contains("Pass5Style=2\r\nWorkingScale=0.62"));
        let again = presets::configure(&configured, PROFILE, &new)?;
        assert_eq!(configured, again);
        let reset = Values::from([("nr_pass3_scale".into(), "auto".into())]);
        let updated = presets::configure(&again, PROFILE, &reset)?;
        assert_eq!(
            presets::read_values(&updated, PROFILE)?["nr_pass3_scale"],
            "auto"
        );
        assert_eq!(presets::configure(current, PROFILE, &reset)?, current);
        let invalid = Values::from([("nr_pass2_borrow_level".into(), "3".into())]);
        assert!(presets::configure(current, PROFILE, &invalid).is_err());
        Ok(())
    }
}
