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
pub const AUTO_FG_VERSION: &str = "0.10.19";
pub const AUTO_FG_KEYS: [&str; 5] = [
    "opti_mfg_unlock",
    "opti_mfg_device",
    "ampere_mfg_mode",
    "ampere_mfg_frames",
    "opti_dlssg_ratio",
];

pub fn field_since(key: &str) -> Option<&'static str> {
    match key {
        k if AUTO_FG_KEYS.contains(&k) => Some(AUTO_FG_VERSION),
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
    if AUTO_FG_KEYS.contains(&field.key) {
        // A menu save can omit default keys. Never seed an unrelated legacy template.
        return Ok(
            diagnostics::ini_value(text, "DLSSG", "AmpereMfgMode")?.is_some()
                || diagnostics::ini_value(text, "DLSSG", "MfgUnlock")?.is_some(),
        );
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
    if key == "opti_dlssg_ratio" {
        return internal_fg(values, true);
    }
    if matches!(
        key,
        "opti_mfg_device" | "ampere_mfg_mode" | "ampere_mfg_frames"
    ) {
        return values.get("opti_mfg_unlock").is_some_and(|v| v == "true")
            && (key == "opti_mfg_device"
                || !values.get("opti_mfg_device").is_some_and(|v| v == "ada"));
    }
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

/// The DLL selects the actual adapter at startup. An unknown or mixed adapter list
/// must not hide useful settings just because a saved mode mentions Ampere.
pub fn internal_fg(values: &Values, turing_or_ampere: bool) -> bool {
    values
        .get("ampere_mfg_mode")
        .is_some_and(|v| v == "Internal")
        && wants_ampere(values, turing_or_ampere)
}

fn wants_ampere(values: &Values, turing_or_ampere: bool) -> bool {
    values.get("opti_mfg_unlock").is_some_and(|v| v == "true")
        && match values.get("opti_mfg_device").map(String::as_str) {
            Some("turing-ampere") => true,
            Some("auto") | None => turing_or_ampere,
            _ => false,
        }
}

/// UI hints only. The game checks the actual adapter at startup. Avoid
/// dropping a player's saved choice on another PC or a hybrid GPU system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnlockGpu {
    Unknown,
    TuringAmpere,
    Ada,
    Native,
}

impl UnlockGpu {
    pub fn from_model(model: &str) -> Self {
        if crate::runtime_files::opti_accel::supports_model(model) {
            return Self::TuringAmpere;
        }
        let model = model.to_ascii_uppercase();
        let Some((name, suffix)) = model.split_once("RTX") else {
            return Self::Unknown;
        };
        if name.ends_with(|c: char| c.is_ascii_alphanumeric()) {
            return Self::Unknown;
        }
        match suffix
            .trim_start()
            .split(|c: char| !c.is_ascii_digit())
            .next()
        {
            Some("4050" | "4060" | "4070" | "4080" | "4090") => Self::Ada,
            Some("5050" | "5060" | "5070" | "5080" | "5090") => Self::Native,
            _ => Self::Unknown,
        }
    }

    pub fn internal(self, values: &Values) -> bool {
        !matches!(self, Self::Ada | Self::Native) && internal_fg(values, self == Self::TuringAmpere)
    }

    pub fn show(self, key: &str, values: &Values) -> bool {
        visible(key, values)
            && !(matches!(self, Self::Ada | Self::Native)
                && matches!(
                    key,
                    "ampere_mfg_mode" | "ampere_mfg_frames" | "opti_dlssg_ratio"
                ))
            && !(matches!(key, "fg_enabled" | "fg_input" | "fg_output") && self.internal(values))
    }

    pub fn hint(self, key: &str, values: &Values) -> Option<&'static str> {
        if key == "opti_mfg_unlock" && self == Self::Native {
            return Some("RTX 50 系原生支持多帧生成，无需开启解锁。");
        }
        if key == "opti_mfg_device"
            && matches!(
                (self, values.get(key).map(String::as_str)),
                (Self::Ada, Some("turing-ampere")) | (Self::TuringAmpere, Some("ada"))
            )
        {
            return Some("所选系列与当前显卡不符，请改为自动并重启游戏。");
        }
        unlock_help(key, values)
    }
}

pub fn unlock_help(key: &str, values: &Values) -> Option<&'static str> {
    match key {
        "opti_mfg_unlock" if values.get("opti_mfg_unlock").is_some_and(|v| v == "true") => {
            Some("重启游戏后生效。请勿同时开启 XeMFG 或其他帧生成补丁。")
        }
        "ampere_mfg_mode" if internal_fg(values, true) => {
            Some("内部模式会自动配置帧生成，保留原来的输入和输出设置。不支持 Vulkan。")
        }
        "ampere_mfg_mode" => Some("游戏控制倍率。游戏自带的旧插件可能限制倍率。"),
        "opti_dlssg_ratio" => {
            let count = |key: &str| values.get(key).and_then(|s| s.parse::<u8>().ok());
            if let (Some(ceiling), Some(ratio)) = (count("ampere_mfg_frames"), count(key))
                && ceiling > 0
                && ratio > ceiling
            {
                Some("所选倍率高于上限，请调高倍率上限或降低倍率。")
            } else {
                Some("建议先试 2X。实际倍率取决于游戏和运行库。")
            }
        }
        _ => None,
    }
}

/// Match the game's reader. The old flags apply only if MfgUnlock has no
/// explicit value. Saving a preset from disk should also work before the first
/// in-game Save Settings has migrated a legacy file.
pub(crate) fn read_unlock(text: &str, values: &mut Values) -> Result<()> {
    if let Some(device) = diagnostics::ini_value(text, "DLSSG", "MfgUnlocker")? {
        let name = device.to_ascii_lowercase();
        let choice = match name.as_str() {
            "turingampere" | "turing" | "ampere" | "rtx20-30" => Some("turing-ampere"),
            "rtx40" => Some("ada"),
            _ => None,
        };
        if let Some(choice) = choice {
            values.insert("opti_mfg_device".into(), choice.into());
        }
    }
    if values.get("opti_mfg_unlock").is_some_and(|v| v != "auto") {
        return Ok(());
    }
    let enabled = |key| -> Result<bool> {
        Ok(diagnostics::ini_value(text, "DLSSG", key)?
            .is_some_and(|v| v.eq_ignore_ascii_case("true")))
    };
    let choice = match (enabled("AdaMfgUnlock")?, enabled("AmpereMfgUnlock")?) {
        (false, false) => return Ok(()),
        (true, false) => "ada",
        (false, true) => "turing-ampere",
        (true, true) => "auto",
    };
    values.insert("opti_mfg_unlock".into(), "true".into());
    // Config::readString treats a literal "auto" as absent. Only an explicit
    // card family takes precedence over the old per-family switches.
    if !matches!(
        values.get("opti_mfg_device").map(String::as_str),
        Some("ada" | "turing-ampere")
    ) {
        values.insert("opti_mfg_device".into(), choice.into());
    }
    Ok(())
}

/// Only a change of the unlocker can retire its saved External flag. Let
/// OptiScaler set its volatile FG pipeline at launch, never write that pipeline
/// into the user's saved FG input, output or NGX replacement.
pub(crate) fn apply_unlock_transition(
    text: &str,
    mut out: Vec<u8>,
    edits: &Values,
) -> Result<Vec<u8>> {
    if !["opti_mfg_unlock", "opti_mfg_device", "ampere_mfg_mode"]
        .iter()
        .any(|k| edits.contains_key(*k))
        || (diagnostics::ini_value(text, "DLSSG", "MfgUnlock")?.is_none()
            && diagnostics::ini_value(text, "DLSSG", "AmpereMfgMode")?.is_none())
    {
        return Ok(out);
    }
    let mut previous = Values::new();
    for (key, ini) in [
        ("opti_mfg_unlock", "MfgUnlock"),
        ("opti_mfg_device", "MfgUnlocker"),
        ("ampere_mfg_mode", "AmpereMfgMode"),
    ] {
        if let Some(value) = diagnostics::ini_value(text, "DLSSG", ini)? {
            previous.insert(
                key.into(),
                if key == "ampere_mfg_mode" && value.eq_ignore_ascii_case("Internal") {
                    "Internal".into()
                } else {
                    value.to_ascii_lowercase()
                },
            );
        }
    }
    read_unlock(text, &mut previous)?;
    let was_ampere = wants_ampere(&previous, true);
    for key in ["opti_mfg_unlock", "opti_mfg_device", "ampere_mfg_mode"] {
        if let Some(value) = edits.get(key) {
            previous.insert(key.into(), value.clone());
        }
    }
    if ((was_ampere && !wants_ampere(&previous, true)) || internal_fg(&previous, true))
        && diagnostics::ini_value(text, "FrameGen", "External")?
            .is_some_and(|v| v.eq_ignore_ascii_case("true"))
    {
        out = diagnostics::edit_ini(&out, "FrameGen", "External", "false")?;
    }
    if edits.contains_key("opti_mfg_unlock") {
        for key in ["AdaMfgUnlock", "AmpereMfgUnlock"] {
            if diagnostics::ini_value(text, "DLSSG", key)?
                .is_some_and(|v| !v.eq_ignore_ascii_case("auto"))
            {
                out = diagnostics::edit_ini(&out, "DLSSG", key, "auto")?;
            }
        }
    }
    Ok(out)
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
            "opti_mfg_unlock",
            "DLSSG",
            "MfgUnlock",
            "DLSS 多帧生成解锁",
            "auto",
            toggle(),
        ),
        field(
            "opti_mfg_device",
            "DLSSG",
            "MfgUnlocker",
            "解锁器适用显卡",
            "auto",
            vec![
                ("auto", "自动"),
                ("turing-ampere", "RTX 20 / 30"),
                ("ada", "RTX 40"),
            ],
        ),
        field(
            "ampere_mfg_mode",
            "DLSSG",
            "AmpereMfgMode",
            "RTX 20 / 30 帧生成模式",
            "External",
            vec![
                ("External", "外部（游戏控制）"),
                ("Internal", "内部（自动配置）"),
            ],
        ),
        field(
            "ampere_mfg_frames",
            "DLSSG",
            "AmpereMfgMaxFrames",
            "RTX 20 / 30 倍率上限",
            "3",
            vec![
                ("auto", "自动"),
                ("0", "跟随运行库"),
                ("1", "2X"),
                ("2", "3X"),
                ("3", "4X"),
                ("4", "5X"),
                ("5", "6X"),
            ],
        ),
        field(
            "opti_dlssg_ratio",
            "DLSSG",
            "InterpolationCount",
            "内部模式输出倍率",
            "auto",
            vec![
                ("auto", "自动"),
                ("1", "2X"),
                ("2", "3X"),
                ("3", "4X"),
                ("4", "5X"),
                ("5", "6X"),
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
            l.contains("OptiScaler working as")
                || l.split_once("OptiScaler v").is_some_and(|(_, suffix)| {
                    let version = suffix
                        .split(|c: char| !c.is_ascii_digit() && c != '.')
                        .next();
                    matches!(
                        version,
                        Some(
                            "0.9.97"
                                | "0.9.98"
                                | "0.10.0"
                                | "0.10.10"
                                | "0.10.11"
                                | "0.10.16"
                                | "0.10.17"
                                | "0.10.18"
                                | "0.10.19"
                                | "10.0.0"
                        )
                    )
                })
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

    const FG_CONFIG: &[u8] = b"[FrameGen]\r\nEnabled=false\r\nExternal=true\r\nFGInput=fsrfg30\r\nFGOutput=xefg\r\nFGNvngxReplacement=fsrfg\r\n[DLSSG]\r\nMfgUnlock=true\r\nMfgUnlocker=auto\r\nAmpereMfgMode=External\r\nAmpereMfgMaxFrames=3\r\nInterpolationCount=auto\r\n[XeFG]\r\nInterpolationCount=2\r\n[Other]\r\nExternal=true\r\n";

    #[test]
    fn opti19_internal_only_clears_external_and_preserves_previous_pipeline() -> Result<()> {
        let edits = Values::from([
            ("ampere_mfg_mode".into(), "Internal".into()),
            ("opti_dlssg_ratio".into(), "3".into()),
            ("ampere_mfg_frames".into(), "5".into()),
        ]);
        let first = presets::configure(FG_CONFIG, PROFILE, &edits)?;
        assert_eq!(presets::configure(&first, PROFILE, &edits)?, first);
        let text = std::str::from_utf8(&first)?;
        assert!(text.contains("Enabled=false\r\nExternal=false\r\nFGInput=fsrfg30\r\nFGOutput=xefg\r\nFGNvngxReplacement=fsrfg"));
        assert!(text.contains("AmpereMfgMode=Internal\r\nAmpereMfgMaxFrames=5\r\nInterpolationCount=3\r\n[XeFG]\r\nInterpolationCount=2"));
        assert!(text.ends_with("[Other]\r\nExternal=true\r\n"));
        let values = presets::read_values(&first, PROFILE)?;
        assert!(internal_fg(&values, true));
        assert!(!internal_fg(&values, false));
        assert_eq!(values["fg_input"], "fsrfg30");
        assert_eq!(values["fg_output"], "xefg");
        let restore = Values::from([("ampere_mfg_mode".into(), "External".into())]);
        let back = presets::configure(&first, PROFILE, &restore)?;
        let actual = presets::read_values(&back, PROFILE)?;
        assert!(!internal_fg(&actual, true));
        assert_eq!(actual["fg_input"], "fsrfg30");
        assert_eq!(actual["fg_output"], "xefg");
        // An enabled external route takes effect at startup only on its matching GPU.
        assert_eq!(presets::configure(FG_CONFIG, PROFILE, &restore)?, FG_CONFIG);
        Ok(())
    }

    #[test]
    fn opti19_native_and_ada_keep_game_pipeline_visible_for_a_shared_ampere_preset() {
        let mut shared = Values::from([
            ("opti_mfg_unlock".into(), "true".into()),
            ("opti_mfg_device".into(), "turing-ampere".into()),
            ("ampere_mfg_mode".into(), "Internal".into()),
        ]);
        let local = UnlockGpu::from_model("NVIDIA GeForce RTX 4060 Ti");
        let ampere = UnlockGpu::from_model("RTX 3060 Laptop GPU");
        let native = UnlockGpu::from_model("NVIDIA GeForce RTX 5090");
        assert_eq!(local, UnlockGpu::Ada);
        assert_eq!(native, UnlockGpu::Native);
        assert_eq!(ampere, UnlockGpu::TuringAmpere);
        assert_eq!(UnlockGpu::from_model("RTX A4000"), UnlockGpu::Unknown);
        assert_eq!(UnlockGpu::from_model("RTX 40600"), UnlockGpu::Unknown);
        assert!(local.hint("opti_mfg_device", &shared).is_some());
        assert!(
            native
                .hint("opti_mfg_unlock", &shared)
                .unwrap()
                .contains("50")
        );
        assert!(ampere.show("opti_dlssg_ratio", &shared));
        assert!(!ampere.show("fg_input", &shared));
        for gpu in [local, native] {
            assert!(gpu.show("fg_input", &shared));
            assert!(!gpu.show("ampere_mfg_mode", &shared));
            assert!(!gpu.show("opti_dlssg_ratio", &shared));
        }
        shared.insert("opti_mfg_device".into(), "auto".into());
        assert!(local.hint("opti_mfg_device", &shared).is_none());
        assert!(UnlockGpu::Unknown.show("fg_output", &shared));
        assert!(local.show("fg_output", &shared));
        assert!(!ampere.show("fg_output", &shared));
    }

    #[test]
    fn opti19_legacy_family_survives_literal_auto_but_not_explicit_choice() -> Result<()> {
        for (device, ada, ampere, expected) in [
            ("auto", true, false, "ada"),
            ("Auto", false, true, "turing-ampere"),
            ("auto", true, true, "auto"),
            ("RTX40", false, true, "ada"),
            ("TuringAmpere", true, false, "turing-ampere"),
        ] {
            let cfg = format!(
                "[DLSSG]\nMfgUnlock=auto\nMfgUnlocker={device}\nAdaMfgUnlock={ada}\nAmpereMfgUnlock={ampere}\n"
            );
            let actual = presets::read_values(cfg.as_bytes(), PROFILE)?;
            assert_eq!(actual["opti_mfg_unlock"], "true");
            assert_eq!(actual["opti_mfg_device"], expected);
            let disabled = cfg.replace("MfgUnlock=auto", "MfgUnlock=false");
            assert_eq!(
                presets::read_values(disabled.as_bytes(), PROFILE)?["opti_mfg_unlock"],
                "false"
            );
        }
        Ok(())
    }

    #[test]
    fn opti19_retire_legacy_unlock_without_clobbering_unrelated_settings() -> Result<()> {
        let original = b"[DLSSG]\nMfgUnlock=auto\nAdaMfgUnlock=auto\nAmpereMfgUnlock=true\nAmpereMfgMode=internal\n[FrameGen]\nExternal=true\nFGOutput=dlssg\n";
        let old = presets::read_values(original, PROFILE)?;
        assert_eq!(old["opti_mfg_device"], "turing-ampere");
        assert!(internal_fg(&old, false));
        let reset = Values::from([("opti_mfg_unlock".into(), "auto".into())]);
        let clean = presets::configure(original, PROFILE, &reset)?;
        assert_eq!(
            presets::read_values(&clean, PROFILE)?["opti_mfg_unlock"],
            "auto"
        );
        assert!(std::str::from_utf8(&clean)?.contains("External=false\nFGOutput=dlssg"));
        for (flag, device) in [
            ("auto", "auto"),
            ("false", "turing-ampere"),
            ("true", "rtx40"),
        ] {
            let cfg = format!(
                "[DLSSG]\nMfgUnlock={flag}\nMfgUnlocker={device}\nAmpereMfgMode=Internal\n[FrameGen]\nExternal=true\n"
            );
            let saved = presets::read_values(cfg.as_bytes(), PROFILE)?;
            assert!(!internal_fg(&saved, true));
            let mode = Values::from([("ampere_mfg_mode".into(), "Internal".into())]);
            assert_eq!(
                presets::configure(cfg.as_bytes(), PROFILE, &mode)?,
                cfg.as_bytes()
            );
        }
        let dupe = [FG_CONFIG, b"[FrameGen]\nExternal=true\n"].concat();
        assert!(presets::configure(&dupe, PROFILE, &reset).is_err());
        Ok(())
    }

    #[test]
    fn opti19_mode_and_multiplier_are_versioned_and_separate() -> Result<()> {
        let defaults = presets::defaults(PROFILE, &Values::new());
        for key in AUTO_FG_KEYS {
            assert!(!supports_field(key, "0.10.17"));
            assert!(!supports_field(key, "0.10.18"));
            assert!(supports_field(key, "0.10.19"));
        }
        assert_eq!(defaults["ampere_mfg_mode"], "External");
        assert_eq!(defaults["ampere_mfg_frames"], "3");
        assert_eq!(defaults["opti_dlssg_ratio"], "auto");
        assert!(!visible("ampere_mfg_mode", &defaults));
        let mut active = presets::read_values(FG_CONFIG, PROFILE)?;
        assert!(visible("ampere_mfg_mode", &active));
        assert!(!visible("opti_dlssg_ratio", &active));
        active.insert("ampere_mfg_mode".into(), "Internal".into());
        active.insert("opti_dlssg_ratio".into(), "5".into());
        assert!(visible("opti_dlssg_ratio", &active));
        assert!(
            unlock_help("opti_dlssg_ratio", &active)
                .unwrap()
                .contains("高于上限")
        );
        active.insert("opti_mfg_device".into(), "ada".into());
        assert!(!visible("ampere_mfg_frames", &active));
        assert!(!visible("opti_dlssg_ratio", &active));
        let empty = b"[FrameGen]\nExternal=true\n";
        for key in AUTO_FG_KEYS {
            let edits = Values::from([(key.into(), active[key].clone())]);
            assert_eq!(presets::configure(empty, PROFILE, &edits)?, empty);
            let bad = Values::from([(key.into(), "6".into())]);
            assert!(presets::configure(FG_CONFIG, PROFILE, &bad).is_err());
        }
        Ok(())
    }

    #[test]
    fn opti19_log_ownership_respects_version_boundaries() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let log = dir.path().join("OptiScaler.log");
        for (version, ours) in [
            ("0.10.19", true),
            ("0.10.18-pre1", true),
            ("0.10.190", false),
            ("0.10.19.1", false),
        ] {
            fs::write(&log, format!("[12:34] OptiScaler v{version} started"))?;
            assert_eq!(generated_opti_log(&log)?, ours);
        }
        Ok(())
    }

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
