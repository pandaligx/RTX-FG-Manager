//! RTXMFG Universal / MFG Unlocker use their own JSON protocol,
//! not dlssg_sm86.ini. Keep the profile ID stable for existing game settings.
use crate::presets::{Parameter, Values};
use anyhow::{Result, ensure};
use serde_json::{Value, json};

pub const PROFILE: &str = "rtxmfg_universal_133";
pub const BACKEND: &str = "rtx40mfg";
pub const CONFIG: &str = "RTXMFG-Universal.json";
pub const NOTICES: &str = "MFG-Unlocker-NOTICES.txt";
pub const UI_CONFIG: &str = "RTX40MFG-UI.ini";
pub mod asi;
pub(crate) mod scene;
pub mod sharing;
pub mod supplement;
pub const MOD_FOLDER: &str = "MFG-Unlocker";
pub const MOD_CONFIG: &str = "MFG-Unlocker/RTXMFG-Universal.json";
pub const MOD_UI_CONFIG: &str = "MFG-Unlocker/RTX40MFG-UI.ini";
pub fn config_for(version: Option<&str>) -> &'static str {
    if scene_feed(version) {
        MOD_CONFIG
    } else {
        CONFIG
    }
}
pub const INTERPOSER: &str = "RTXMFG-Streamline/sl.interposer.dll";
pub const PLUGIN_INTERPOSER: &str = "OptiScaler/streamline/sl.interposer.dll";
pub const INTERPOSER_HASH: &str =
    "8c87c9499461da561edd529aa9bf7831d67d7b94ebb1c1a5ed54ef4934e1ea4c";
/// Pin the INI shipped with each host. The 20261227 nightly changed its
/// template while the common binary dependencies stayed identical.
pub(crate) fn host_ini_hash(version: Option<&str>) -> &'static str {
    match version {
        Some("1.8.2") => "102157983fde7f48a478a6f16699af6f879533df889ea819d0c465efd63f4cfe",
        _ => "231ad857af45de96fadd407c33acda6e7f1e23d87de5a9bf8c327ba7ea40e007",
    }
}
pub fn scene_feed(version: Option<&str>) -> bool {
    version
        .and_then(|v| semver::Version::parse(v).ok())
        .is_some_and(|v| (v.major, v.minor) == (1, 8))
}
pub fn vulkan_feed(version: Option<&str>) -> bool {
    version
        .and_then(|v| semver::Version::parse(v).ok())
        .is_some_and(|v| (v.major, v.minor) == (1, 8) && v.patch >= 1)
}
pub fn single_entry(version: Option<&str>) -> bool {
    version == Some("1.7.3") || scene_feed(version)
}
/// Fixed upstream sidecars only; never derive deletion targets from JSON values.
pub const SIDECARS: [&str; 4] = [
    "RTXMFG-Universal.status.json",
    "RTX40MFG-UI.ini",
    "RTX40MFG-UI-layout.ini",
    "RTXMFG-Dlss5Presets.txt",
];
pub(crate) fn folder_sidecars() -> impl Iterator<Item = &'static str> {
    SIDECARS.into_iter().chain([
        "RTXMFG.RtxHair.ini",
        "RTXMFG.WitcherDOTS.ini",
        "RTXMFG-UI.ini",
    ])
}
pub const PROXIES: [&str; 19] = [
    "version.dll",
    "dinput8.dll",
    "winmm.dll",
    "d3d9.dll",
    "d3d10.dll",
    "d3d11.dll",
    "d3d12.dll",
    "dxgi.dll",
    "dsound.dll",
    "wininet.dll",
    "winhttp.dll",
    "binkw64.dll",
    "bink2w64.dll",
    "xinput1_1.dll",
    "xinput1_2.dll",
    "xinput1_3.dll",
    "xinput1_4.dll",
    "xinput9_1_0.dll",
    "xinputuap.dll",
];
pub const ENTRIES: [&str; 20] = {
    let mut entries = [crate::mfg_plugin::ENTRY; 20];
    let mut i = 0;
    while i < PROXIES.len() {
        entries[i] = PROXIES[i];
        i += 1;
    }
    entries
};
/// Use the upstream range, including percentages entered directly in game.
/// The menu strings are allocated once and shared by all preset views.
fn percentages(minimum: usize) -> Vec<(&'static str, &'static str)> {
    static LABELS: std::sync::LazyLock<Vec<(String, String)>> = std::sync::LazyLock::new(|| {
        (30..=100)
            .map(|n| (n.to_string(), format!("{n}%")))
            .collect()
    });
    LABELS[minimum - 30..]
        .iter()
        .map(|(n, label)| (n.as_str(), label.as_str()))
        .collect()
}

pub fn is_182_key(key: &str) -> bool {
    matches!(
        key,
        "rtx_dlss_quality"
            | "rtx_dlss_percent"
            | "rtx_dlss_low"
            | "rtx_dlss_high"
            | "rtx_feed_quality"
            | "rtx_asi_live"
            | "rtx_asi_overlap"
            | "rtx_asi_overlap_max"
    )
}

/// Keep the bounds ordered in the editor. The game raises the upper bound
/// when reading an inverted range from disk (NormalizeRange).
pub fn order_dlss_bounds(values: &mut Values, editing_high: bool) {
    let number = |key: &str| values.get(key).and_then(|s| s.parse::<u32>().ok());
    let high = number("rtx_dlss_high").unwrap_or(66);
    if let Some(low) = number("rtx_dlss_low")
        && low > high
    {
        if editing_high {
            values.insert("rtx_dlss_low".into(), high.to_string());
        } else {
            values.insert("rtx_dlss_high".into(), low.to_string());
        }
    }
}

pub fn parameters() -> Vec<Parameter> {
    let mut fields = vec![
        Parameter {
            key: "rtx_mode",
            section: "",
            ini_key: "",
            label: "请求倍率",
            default: "follow",
            choices: vec![
                ("follow", "跟随游戏"),
                ("1", "关闭"),
                ("2", "2X"),
                ("3", "3X"),
                ("4", "4X"),
                ("5", "5X"),
                ("6", "6X"),
                ("dynamic", "动态多帧（仅 DX12）"),
            ],
        },
        Parameter {
            key: "rtx_dlss_quality",
            section: "",
            ini_key: "dlssQuality",
            label: "原生 DLSS 画质",
            default: "0",
            choices: vec![
                ("0", "跟随游戏"),
                ("1", "DLAA"),
                ("2", "质量"),
                ("3", "平衡"),
                ("4", "性能"),
                ("5", "极致性能"),
                ("6", "自定义"),
                ("7", "动态"),
            ],
        },
        Parameter {
            key: "rtx_feed_quality",
            section: "SceneFeed",
            ini_key: "DlssMode",
            label: "无原生 DLSS 时的画质",
            default: "performance",
            choices: vec![
                ("dlaa", "DLAA"),
                ("quality", "质量"),
                ("balanced", "平衡"),
                ("performance", "性能"),
                ("ultra_performance", "极致性能"),
                ("dynamic", "动态"),
            ],
        },
        Parameter {
            key: "rtx_dlss_percent",
            section: "",
            ini_key: "dlssQualityPercent",
            label: "DLSS 渲染比例",
            default: "67",
            choices: percentages(30),
        },
        Parameter {
            key: "rtx_dlss_low",
            section: "",
            ini_key: "dlssDynamicLow",
            label: "最低渲染比例",
            default: "30",
            choices: percentages(30),
        },
        Parameter {
            key: "rtx_dlss_high",
            section: "",
            ini_key: "dlssDynamicHigh",
            label: "最高渲染比例",
            default: "66",
            choices: percentages(50),
        },
        Parameter {
            key: "rtx_target",
            section: "",
            ini_key: "dynamicTargetFrameRate",
            label: "动态目标帧率",
            default: "0",
            choices: vec![
                ("0", "跟随显示器刷新率"),
                ("60", "60 FPS"),
                ("90", "90 FPS"),
                ("120", "120 FPS"),
                ("144", "144 FPS"),
                ("165", "165 FPS"),
                ("180", "180 FPS"),
                ("240", "240 FPS"),
                ("360", "360 FPS"),
            ],
        },
        Parameter {
            key: "rtx_dynamic_max",
            section: "",
            ini_key: "dynamicMaxMultiplier",
            label: "动态倍率上限",
            default: "0",
            choices: vec![
                ("0", "跟随驱动"),
                ("2", "2X"),
                ("3", "3X"),
                ("4", "4X"),
                ("5", "5X"),
                ("6", "6X"),
            ],
        },
        Parameter {
            key: "rtx_preset",
            section: "",
            ini_key: "dlssgPreset",
            label: "DLSS 帧生成预设",
            default: "0",
            choices: vec![
                ("0", "跟随游戏 / 驱动"),
                ("1", "A"),
                ("2", "B"),
                ("3", "C · 性能模式"),
            ],
        },
        Parameter {
            key: "rtx_vsync",
            section: "",
            ini_key: "vsyncMode",
            label: "垂直同步",
            default: "0",
            choices: vec![("0", "跟随游戏"), ("1", "关闭")],
        },
        Parameter {
            key: "rtx_sr_preset",
            section: "",
            ini_key: "dlssSrPreset",
            label: "DLSS 超分辨率预设",
            default: "0",
            choices: vec![
                ("0", "跟随游戏 / 驱动"),
                ("10", "J"),
                ("11", "K"),
                ("12", "L"),
                ("13", "M"),
            ],
        },
        Parameter {
            key: "rtx_rr_preset",
            section: "",
            ini_key: "dlssRrPreset",
            label: "DLSS 光线重建预设",
            default: "0",
            choices: vec![
                ("0", "跟随游戏 / 驱动"),
                ("4", "D"),
                ("5", "E"),
                ("6", "F（驱动 580+）"),
            ],
        },
        Parameter {
            key: "rtx_flip_metering",
            section: "Compatibility",
            ini_key: "Rtx30FlipMetering",
            label: "RTX 30 帧调度",
            default: "1",
            choices: vec![("1", "驱动调度（默认）"), ("0", "旧版 CPU 调度")],
        },
        Parameter {
            key: "rtx_gpu_override",
            section: "Compatibility",
            ini_key: "GpuNameOverride",
            label: "解锁游戏帧生成选项（实验）",
            default: "0",
            choices: vec![("0", "关闭"), ("1", "开启（仅当前游戏）")],
        },
        Parameter {
            key: "rtx_reflex_limit",
            section: "",
            ini_key: "reflexFrameLimitFps",
            label: "Reflex 帧率限制",
            default: "0",
            choices: vec![
                ("0", "关闭"),
                ("60", "60 FPS"),
                ("90", "90 FPS"),
                ("120", "120 FPS"),
                ("144", "144 FPS"),
                ("165", "165 FPS"),
                ("180", "180 FPS"),
                ("240", "240 FPS"),
                ("360", "360 FPS"),
            ],
        },
    ];
    fields.extend(parameters_170());
    fields.extend(parameters_171());
    fields.push(Parameter {
        key: "rtx_xemfg_block_hudless",
        section: "",
        ini_key: "xemfgBlockHudless",
        label: "XeSS 同步插补界面",
        default: "0",
        choices: vec![("0", "关闭"), ("1", "开启")],
    });
    fields.push(Parameter {
        key: "rtx_xemfg_route",
        section: "",
        ini_key: "xemfgStreamline",
        label: "XeSS 帧生成方式",
        default: "auto",
        choices: vec![("auto", "自动"), ("2", "兼容模式")],
    });
    fields
}

fn parameters_170() -> Vec<Parameter> {
    let switch = || vec![("0", "关闭"), ("1", "开启")];
    let field = |key, ini_key, label, default, choices| Parameter {
        key,
        section: "",
        ini_key,
        label,
        default,
        choices,
    };
    vec![
        field("rtx_nr", "dlss5", "DLSS 神经渲染", "0", switch()),
        field(
            "rtx_nr_stage",
            "dlss5HookStage",
            "NR 处理位置",
            "0",
            vec![
                ("0", "自动"),
                ("1", "超分前（DX12）"),
                ("2", "超分后"),
                ("3", "Present（DX12）"),
            ],
        ),
        field(
            "rtx_nr_preset",
            "dlss5Preset",
            "NR 网络预设",
            "0",
            vec![("0", "运行库默认"), ("1", "质量"), ("2", "快速")],
        ),
        field(
            "rtx_nr_scale_auto",
            "dlss5ResolutionScaleAuto",
            "NR 自动分辨率",
            "0",
            switch(),
        ),
        field(
            "rtx_nr_scale",
            "dlss5ResolutionScale",
            "NR 分辨率比例",
            "100",
            vec![("75", "75%"), ("85", "85%"), ("100", "100%")],
        ),
        field(
            "rtx_nr_intensity",
            "dlss5OverallIntensity",
            "NR 强度",
            "1",
            vec![
                ("0", "0%"),
                ("0.25", "25%"),
                ("0.5", "50%"),
                ("0.75", "75%"),
                ("1", "100%"),
            ],
        ),
        field(
            "rtx_nr_passes",
            "dlss5PassCount",
            "NR 处理遍数",
            "1",
            vec![
                ("1", "1"),
                ("2", "2"),
                ("3", "3"),
                ("4", "4"),
                ("5", "5"),
                ("6", "6"),
                ("7", "7"),
                ("8", "8"),
                ("9", "9"),
                ("10", "10"),
            ],
        ),
        field("rtx_nr_half", "dlss5Boost", "NR 隔帧处理", "0", switch()),
        field(
            "rtx_xemfg",
            "xemfgStandalone",
            "独立 XeSS 多帧生成（实验）",
            "0",
            switch(),
        ),
        field(
            "rtx_xemfg_frames",
            "xemfgFrames",
            "XeSS 最大倍率",
            "2",
            vec![
                ("2", "2X"),
                ("3", "3X"),
                ("4", "4X"),
                ("5", "5X"),
                ("6", "6X"),
            ],
        ),
        field(
            "rtx_xemfg_dynamic",
            "xemfgDynamic",
            "XeSS 动态倍率",
            "0",
            switch(),
        ),
        field(
            "rtx_xemfg_target",
            "xemfgTargetFps",
            "XeSS 动态目标帧率",
            "0",
            vec![
                ("0", "自动"),
                ("60", "60 FPS"),
                ("120", "120 FPS"),
                ("144", "144 FPS"),
                ("165", "165 FPS"),
                ("240", "240 FPS"),
            ],
        ),
        field(
            "rtx_xemfg_rounding",
            "xemfgRounding",
            "XeSS 倍率取整",
            "1",
            vec![("0", "不超过目标"), ("1", "最接近目标"), ("2", "达到目标")],
        ),
        field(
            "rtx_xemfg_allow1x",
            "xemfgAllow1x",
            "XeSS 允许回到 1X",
            "1",
            switch(),
        ),
        field(
            "rtx_xemfg_cap",
            "xemfgTargetAsCap",
            "XeSS 使用目标限帧",
            "0",
            switch(),
        ),
        field(
            "rtx_opti_ui",
            "optiScalerUi",
            "OptiScaler 菜单协作",
            "auto",
            vec![
                ("auto", "自动"),
                ("optiscaler", "仅 OptiScaler"),
                ("rtxmfg", "仅 MFG Unlocker"),
                ("shared", "保留独立 MFG 菜单"),
            ],
        ),
    ]
}

fn parameters_171() -> Vec<Parameter> {
    let field = |key, ini_key, label, default, choices| Parameter {
        key,
        section: "",
        ini_key,
        label,
        default,
        choices,
    };
    let strength = || {
        vec![
            ("0", "0%"),
            ("0.5", "50%"),
            ("1", "100%"),
            ("1.5", "150%"),
            ("2", "200%"),
        ]
    };
    vec![
        field(
            "rtx_nr_model",
            "dlss5Model",
            "NR 外观模型",
            "0",
            vec![("0", "A"), ("1", "B"), ("2", "C")],
        ),
        field(
            "rtx_nr_structure",
            "dlss5StructureIntensity",
            "NR 结构强度",
            "1",
            strength(),
        ),
        field(
            "rtx_nr_tone",
            "dlss5ToneIntensity",
            "NR 色调强度",
            "1",
            strength(),
        ),
        field(
            "rtx_nr_character_mask",
            "dlss5CharacterMask",
            "NR 人物保护",
            "1",
            vec![("0", "关闭"), ("1", "开启")],
        ),
        field(
            "rtx_nr_character",
            "dlss5CharacterIntensity",
            "NR 人物强度",
            "-1",
            vec![
                ("-1", "跟随结构强度"),
                ("0", "0%"),
                ("0.5", "50%"),
                ("1", "100%"),
                ("1.5", "150%"),
                ("2", "200%"),
            ],
        ),
        Parameter {
            key: "rtx_diagnostic_logging",
            section: "Diagnostics",
            ini_key: "Logging",
            label: "诊断日志",
            default: "0",
            choices: vec![("0", "关闭"), ("1", "开启")],
        },
    ]
}

pub fn is_171_key(key: &str) -> bool {
    parameters_171().iter().any(|p| p.key == key)
}

pub fn is_170_key(key: &str) -> bool {
    parameters_170().iter().any(|p| p.key == key)
}
fn json_value(key: &str, value: &str) -> Result<Value> {
    Ok(match key {
        "rtx_nr"
        | "rtx_nr_scale_auto"
        | "rtx_nr_half"
        | "rtx_nr_character_mask"
        | "rtx_xemfg_block_hudless" => {
            json!(value == "1")
        }
        "rtx_nr_scale" | "rtx_nr_intensity" | "rtx_nr_structure" | "rtx_nr_tone"
        | "rtx_nr_character" => json!(value.parse::<f64>()?),
        "rtx_opti_ui" => json!(value),
        _ => json!(value.parse::<u32>()?),
    })
}
pub fn configure(bytes: &[u8], values: &Values) -> Result<Vec<u8>> {
    let mut data: Value =
        serde_json::from_slice(bytes.strip_prefix(&[239, 187, 191]).unwrap_or(bytes))?;
    ensure!(data.is_object(), "RTXMFG JSON 必须是对象");
    crate::presets::validate(PROFILE, values)?;
    // `auto` is a manager-only selection. MFG 1.7 rejects the whole JSON if
    // that literal reaches its parser; absence selects its host-aware default.
    // Also repair configurations emitted by older managers on explicit Apply,
    // including an otherwise empty edit. Never rewrite healthy unedited bytes.
    let legacy_auto = data.get("optiScalerUi").and_then(Value::as_str) == Some("auto");
    if values
        .keys()
        .all(|key| is_sidecar_key(key) || asi::local(key))
        && !legacy_auto
    {
        return Ok(bytes.to_vec());
    }
    if legacy_auto {
        data.as_object_mut()
            .expect("checked object")
            .remove("optiScalerUi");
    }
    if let Some(mode) = values.get("rtx_mode") {
        data["followGame"] = json!(mode == "follow");
        data["mode"] = json!(if mode == "follow" {
            "follow"
        } else if mode == "dynamic" {
            "dynamic"
        } else {
            "fixed"
        });
        data["multiplier"] = json!(mode.parse::<u32>().unwrap_or(2));
    }
    for p in parameters()
        .into_iter()
        .skip(1)
        .filter(|p| p.section.is_empty())
    {
        if let Some(value) = values.get(p.key) {
            if matches!(p.key, "rtx_opti_ui" | "rtx_xemfg_route") && value == "auto" {
                data.as_object_mut()
                    .expect("checked object")
                    .remove(p.ini_key);
            } else {
                data[p.ini_key] = json_value(p.key, value)?;
            }
        }
    }
    // Freeze explicitly edited NR settings at the current generation so the
    // upstream migration cannot replace them. Preserve unedited advanced values
    // and any newer generation from a future patch.
    if values.keys().any(|k| k.starts_with("rtx_nr"))
        && data
            .get("dlss5DefaultsVersion")
            .and_then(Value::as_u64)
            .is_none_or(|v| v < 3)
    {
        data["dlss5DefaultsVersion"] = json!(3);
    }
    Ok(serde_json::to_vec_pretty(&data)?)
}
pub fn read(bytes: &[u8]) -> Result<Values> {
    let data: Value =
        serde_json::from_slice(bytes.strip_prefix(&[239, 187, 191]).unwrap_or(bytes))?;
    ensure!(data.is_object(), "RTXMFG JSON 必须是对象");
    let mode = if data["followGame"] == true {
        "follow".to_owned()
    } else if data["mode"] == "dynamic" {
        "dynamic".into()
    } else {
        data["multiplier"].as_u64().unwrap_or(2).to_string()
    };
    let mut values = Values::from([("rtx_mode".into(), mode)]);
    for p in parameters()
        .into_iter()
        .skip(1)
        .filter(|p| p.section.is_empty())
    {
        if let Some(value) = data.get(p.ini_key) {
            let n = match value {
                Value::Bool(b) => if *b { "1" } else { "0" }.to_owned(),
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => continue,
            };
            if valid_value(p.key, &n) {
                values.insert(p.key.into(), n);
            }
        }
    }
    order_dlss_bounds(&mut values, false);
    crate::presets::validate(PROFILE, &values)?;
    Ok(values)
}

pub fn valid_value(key: &str, value: &str) -> bool {
    if asi::local(key) {
        return asi::valid(key, value);
    }
    (matches!(key, "rtx_target" | "rtx_reflex_limit" | "rtx_xemfg_target")
        && !value.is_empty()
        && value.bytes().all(|b| b.is_ascii_digit())
        && value.parse::<u32>().is_ok_and(|n| n <= 1000))
        || (matches!(
            key,
            "rtx_nr_scale"
                | "rtx_nr_intensity"
                | "rtx_nr_structure"
                | "rtx_nr_tone"
                | "rtx_nr_character"
        ) && value.parse::<f64>().is_ok_and(|n| {
            n.is_finite()
                && n >= if key == "rtx_nr_character" { -1. } else { 0. }
                && n <= match key {
                    "rtx_nr_scale" => 200.,
                    "rtx_nr_intensity" => 1.,
                    _ => 2.,
                }
        }))
        || parameters()
            .iter()
            .any(|p| p.key == key && p.choices.iter().any(|(v, _)| *v == value))
}

pub fn is_sidecar_key(key: &str) -> bool {
    matches!(
        key,
        "rtx_flip_metering" | "rtx_gpu_override" | "rtx_diagnostic_logging" | "rtx_feed_quality"
    )
}

pub fn help_for_version(key: &str, version: Option<&semver::Version>) -> Option<&'static str> {
    if key == "rtx_asi_output" && version.is_some_and(|v| v >= &semver::Version::new(1, 8, 0)) {
        return Some("Vulkan 游戏使用 XeMFG 时，输出选择 DLSSG，引擎选择 XeMFG。");
    }
    if version.is_some_and(|v| v >= &semver::Version::new(1, 8, 1)) {
        match key {
            "rtx_xemfg" => {
                return Some(
                    "独立模式需安装 XeSS 运行库。插件模式下，DX11 和 DX12 选择 XeFG，Vulkan 选择 DLSSG 输出并将替换项设为 MFGUnlocker。",
                );
            }
            "rtx_xemfg_dynamic" => {
                return Some("Vulkan 沿用游戏的超分。请关闭游戏自带的 FSR 或 XeSS 帧生成。");
            }
            _ => {}
        }
    }
    help(key)
}
pub fn help(key: &str) -> Option<&'static str> {
    match key {
        "rtx_dlss_quality" => {
            Some("自定义可指定渲染比例。动态会按目标帧率调节分辨率，部分游戏需重启。")
        }
        "rtx_feed_quality" => Some("仅在补丁接管渲染分辨率时有效。Vulkan 使用游戏自己的超分辨率。"),
        "rtx_dlss_high" => Some("高于 66% 时，预设 L 和 M 可能明显增加显存占用。"),
        "rtx_asi_live" => Some("在游戏菜单中切换帧生成输入和输出。部分模式仍需重启游戏。"),
        "rtx_asi_overlap" => Some("实验功能。优先使用自动，画面异常或帧率下降时请关闭。"),
        "rtx_nr" => Some(
            "需要 MFG 1.7+ 和 NR 运行库；右侧可单独下载安装。游戏需启用 DLSS SR、DLAA 或 RR；Backspace 打开菜单。",
        ),
        "rtx_nr_stage" => Some(
            "Vulkan 使用自动或超分后；1.7.1 支持 DX11 神经渲染和隔帧处理。DX11 菜单需要 Windows 10 1703 或更新系统。",
        ),
        "rtx_xemfg" => Some(
            "需要右侧安装 XeSS 3.0.2 运行库，重启游戏生效。独立模式不需要 OptiScaler；插件模式请在 OptiScaler 中选择 XeFG。",
        ),
        "rtx_dynamic_max" => Some("仅动态模式生效。跟随驱动时沿用 NVIDIA 应用中的上限。"),
        "rtx_xemfg_block_hudless" => {
            Some("仅限 DX12 独立模式。菜单或鼠标卡顿时可试用，文字可能变形。")
        }
        "rtx_xemfg_route" => Some(
            "RTX 20–50 系列在支持 DLSS 帧生成的 DX12 游戏中可使用游戏自带的帧生成开关。此时使用固定倍率，动态倍率和限帧无效。遇到兼容问题可改用兼容模式。",
        ),
        "rtx_xemfg_dynamic" => Some(
            "独立 XeMFG 支持 DX12/Vulkan；Vulkan 仅使用 DLSS 超分输入。游戏原生 FSR/XeSS 帧生成应关闭。",
        ),
        "rtx_nr_model" => Some(
            "A/B/C 控制外观；质量/快速是独立的网络预设。命名预设和导出代码可在游戏内菜单操作。",
        ),
        "rtx_opti_ui" => Some(
            "配套 OptiScaler 10 默认使用其 MFG Unlocker 页签；保留独立菜单会显示原 MFG 菜单。独立 DLL 模式按 Backspace。",
        ),
        "rtx_sr_preset" | "rtx_rr_preset" => {
            Some("需要 MFG 1.6+ 及游戏支持的 DLSS 功能；预设不会安装 SR/RR 运行库。")
        }
        "rtx_flip_metering" => Some("默认使用驱动调度；遇到兼容问题可恢复旧版。重启游戏生效。"),
        "rtx_gpu_override" => Some(
            "仅向当前游戏报告 RTX 4090 身份，尝试显示帧生成选项；不修改系统显卡名称。默认关闭，重启游戏生效。",
        ),
        _ => None,
    }
}

pub fn is_180_key(key: &str) -> bool {
    matches!(key, "rtx_dynamic_max" | "rtx_xemfg_block_hudless")
}
pub fn validate_version(version: Option<&str>, values: &Values) -> Result<()> {
    ensure!(
        !values.keys().any(|key| is_182_key(key)) || version == Some("1.8.2"),
        "此选项需要 MFG Unlocker 1.8.2"
    );
    ensure!(
        !values.keys().any(|k| asi::local(k)) || version.is_some_and(sharing::supported),
        "请先安装对应版本的 MFG Unlocker 插件"
    );
    ensure!(
        !(values.keys().any(|k| is_180_key(k) || asi::edits_menu(k))
            || values
                .get("rtx_asi_provider")
                .is_some_and(|v| v == "MFGUnlocker"))
            || version
                .and_then(|v| semver::Version::parse(v).ok())
                .is_some_and(|v| v >= semver::Version::new(1, 8, 0)),
        "此选项需要 MFG Unlocker 1.8.0 或更新版本"
    );
    ensure!(
        !values.contains_key("rtx_xemfg_route")
            || version
                .and_then(|v| semver::Version::parse(v).ok())
                .is_some_and(|v| v >= semver::Version::new(1, 7, 2)),
        "此选项需要 MFG Unlocker 1.7.2 或更新版本"
    );
    ensure!(
        version
            .and_then(|v| semver::Version::parse(v).ok())
            .is_some_and(|v| v >= semver::Version::new(1, 7, 1))
            || !values.keys().any(|k| is_171_key(k)),
        "这些参数需要 MFG Unlocker 1.7.1 或更新版本，请先升级补丁"
    );
    ensure!(
        version
            .and_then(|v| semver::Version::parse(v).ok())
            .is_some_and(|v| v >= semver::Version::new(1, 7, 0))
            || !values.keys().any(|k| is_170_key(k)),
        "这些参数需要 MFG Unlocker 1.7.0 或更新版本，请先升级补丁"
    );
    let supported = version
        .and_then(|v| semver::Version::parse(v).ok())
        .is_some_and(|v| (v.major, v.minor, v.patch) >= (1, 6, 0));
    ensure!(
        supported
            || !values
                .keys()
                .any(|k| is_sidecar_key(k)
                    || matches!(k.as_str(), "rtx_sr_preset" | "rtx_rr_preset")),
        "这些参数需要 MFG Unlocker 1.6.0 或更新版本，请先升级补丁"
    );
    Ok(())
}

pub fn configure_ui(bytes: &[u8], values: &Values) -> Result<Vec<u8>> {
    crate::presets::validate(PROFILE, values)?;
    let mut out = bytes.to_vec();
    for p in parameters().into_iter().filter(|p| is_sidecar_key(p.key)) {
        if let Some(v) = values.get(p.key) {
            out = crate::diagnostics::edit_ini(&out, p.section, p.ini_key, v)?;
        }
    }
    Ok(out)
}

pub fn read_ui(bytes: &[u8]) -> Result<Values> {
    let (text, _) = crate::diagnostics::decode_ini(bytes)?;
    let mut values = Values::new();
    for p in parameters().into_iter().filter(|p| is_sidecar_key(p.key)) {
        if let Some(v) = crate::diagnostics::ini_value(&text, p.section, p.ini_key)? {
            if p.key == "rtx_feed_quality" {
                let mut value = v.trim().to_ascii_lowercase();
                if value == "ultraperformance" {
                    value = "ultra_performance".into();
                }
                if p.choices.iter().any(|(mode, _)| *mode == value) {
                    values.insert(p.key.into(), value);
                }
                continue;
            }
            let normalized = match v.to_ascii_lowercase().as_str() {
                "1" | "true" | "on" => Some("1"),
                "0" | "false" | "off" => Some("0"),
                _ => None,
            };
            if let Some(v) = normalized {
                values.insert(p.key.into(), v.into());
            }
        }
    }
    Ok(values)
}

/// Match upstream diagnostic_paths.h; never accept a deletion path from JSON.
pub fn log_path(exe: &std::path::Path) -> std::path::PathBuf {
    let path = exe.to_string_lossy();
    let mut hash = 14695981039346656037u64;
    for mut c in path.encode_utf16() {
        if c == b'/' as u16 {
            c = b'\\' as u16;
        }
        if (65..=90).contains(&c) {
            c += 32;
        }
        hash ^= u64::from(c);
        hash = hash.wrapping_mul(1099511628211);
    }
    let stem = exe
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .encode_utf16()
        .take(40)
        .map(|c| {
            let c = u8::try_from(c).unwrap_or(b'_').to_ascii_lowercase();
            if c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_') {
                c as char
            } else {
                '_'
            }
        })
        .collect::<String>();
    std::env::temp_dir().join(format!("RTXMFG-{stem}-{hash:016X}.log"))
}

/// Per-installation runtime artifacts use the exact upstream path hash. No
/// wildcard TEMP scanning or game-controlled paths are involved.
pub fn log_paths(exe: &std::path::Path) -> Vec<std::path::PathBuf> {
    let current = log_path(exe);
    let previous = current.with_extension("previous.log");
    let mut interval = current.file_stem().unwrap_or_default().to_os_string();
    interval.push("-intervals.csv");
    let interval = current.with_file_name(interval);
    let previous2 = current.with_extension("previous2.log");
    let crash = current.with_extension("crash.dmp");
    let fault = current.with_extension("fault.dmp");
    let hang = current.with_extension("hang.dmp");
    let mut paths = vec![current, previous, previous2, crash, interval, fault, hang];
    if let Some(dir) = exe.parent() {
        for path in paths.clone() {
            let local = dir.join(path.file_name().unwrap());
            if !paths
                .iter()
                .any(|p| crate::core::key(p) == crate::core::key(&local))
            {
                paths.push(local);
            }
        }
    }
    paths
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_names_and_mode_defaults() -> Result<()> {
        for v in ["1.7.1", "1.7.2", "1.7.3"] {
            assert_eq!(config_for(Some(v)), "RTXMFG-Universal.json");
        }
        for v in ["1.8.0", "1.8.1", "1.8.2"] {
            assert_eq!(config_for(Some(v)), "MFG-Unlocker/RTXMFG-Universal.json");
        }
        assert_eq!(read(b"{}")?["rtx_mode"], "2");
        let option = Values::from([("rtx_xemfg_route".to_string(), "2".to_string())]);
        assert!(validate_version(Some("1.7.1"), &option).is_err());
        validate_version(Some("1.7.2"), &option)?;
        Ok(())
    }

    #[test]
    fn generations_and_limits_survive_an_edit() -> Result<()> {
        for (key, max) in [
            ("rtx_target", 1000),
            ("rtx_xemfg_target", 1000),
            ("rtx_reflex_limit", 1000),
            ("rtx_nr_scale", 200),
        ] {
            assert!(valid_value(key, &max.to_string()), "{key}");
            assert!(!valid_value(key, &(max + 1).to_string()), "{key}");
        }
        for v in 0..=6u32 {
            let original =
                serde_json::to_vec(&json!({"dlss5DefaultsVersion":v,"extra":{"value":"原始"}}))?;
            let updated = configure(&original, &Values::from([("rtx_nr".into(), "1".into())]))?;
            let data: Value = serde_json::from_slice(&updated)?;
            assert_eq!(data["dlss5DefaultsVersion"], v.max(3));
            assert_eq!(data["extra"]["value"], "原始");
        }
        Ok(())
    }

    #[test]
    fn native_and_game_default_values_round_trip() -> Result<()> {
        for mode in ["follow", "dynamic", "2", "3", "4", "5", "6"] {
            let mut v = Values::from([("rtx_mode".to_owned(), mode.to_owned())]);
            for percent in 30..=100 {
                v.insert("rtx_dlss_percent".to_owned(), percent.to_string());
                let actual = read(&configure(b"{}", &v)?)?;
                for (key, value) in &v {
                    assert_eq!(actual.get(key), Some(value));
                }
            }
        }
        Ok(())
    }

    #[test]
    fn no_explicit_edits_preserve_original_json_bytes() -> Result<()> {
        let before = b"\xef\xbb\xbf{\r\n  \"followGame\": true, \"custom\": {\"keep\": 7}\r\n}\r\n";
        assert_eq!(configure(before, &Values::new())?, before);
        assert!(configure(b"[]", &Values::new()).is_err());
        Ok(())
    }

    #[test]
    fn v182_quality_modes_preserve_native_and_scene_feed_settings_independently() -> Result<()> {
        let mut values = Values::from([
            ("rtx_dlss_quality".into(), "7".into()),
            ("rtx_dlss_percent".into(), "73".into()),
            ("rtx_dlss_low".into(), "42".into()),
            ("rtx_dlss_high".into(), "87".into()),
            ("rtx_feed_quality".into(), "dynamic".into()),
        ]);
        assert!(validate_version(Some("1.8.1"), &values).is_err());
        validate_version(Some("1.8.2"), &values)?;
        let written = configure(br#"{"futureKey":12}"#, &values)?;
        let raw: Value = serde_json::from_slice(&written)?;
        assert_eq!(
            raw,
            json!({"futureKey":12, "dlssQuality":7, "dlssQualityPercent":73,
            "dlssDynamicLow":42, "dlssDynamicHigh":87})
        );
        let ini = configure_ui(b"[SceneFeed]\nOptiDlssMode=quality\n", &values)?;
        assert!(std::str::from_utf8(&ini)?.contains("OptiDlssMode=quality"));
        let mut both = read(&written)?;
        both.extend(read_ui(&ini)?);
        for (key, value) in &values {
            assert_eq!(both.get(key), Some(value));
        }
        assert_eq!(
            read_ui(b"[SceneFeed]\nDlssMode=UltraPerformance\n")?["rtx_feed_quality"],
            "ultra_performance"
        );
        values.insert("rtx_dlss_percent".into(), "29".into());
        assert!(configure(b"{}", &values).is_err());
        Ok(())
    }

    #[test]
    fn v182_dynamic_range_follows_the_menu_when_missing_or_reversed() -> Result<()> {
        for input in [
            r#"{"dlssDynamicLow":89}"#,
            r#"{"dlssDynamicLow":89,"dlssDynamicHigh":50}"#,
        ] {
            let mut values = read(input.as_bytes())?;
            assert_eq!(values["rtx_dlss_high"], "89");
            values.insert("rtx_dlss_high".into(), "58".into());
            assert!(configure(b"{}", &values).is_err());
            order_dlss_bounds(&mut values, true);
            assert_eq!(values["rtx_dlss_low"], "58");
            configure(b"{}", &values)?;
            values.insert("rtx_dlss_low".into(), "77".into());
            order_dlss_bounds(&mut values, false);
            assert_eq!(values["rtx_dlss_high"], "77");
        }
        Ok(())
    }

    #[test]
    fn v180_fields_preserve_types_and_version_boundaries() -> Result<()> {
        let values = Values::from([
            ("rtx_dynamic_max".into(), "5".into()),
            ("rtx_xemfg_block_hudless".into(), "1".into()),
        ]);
        assert!(validate_version(Some("1.7.3"), &values).is_err());
        validate_version(Some("1.8.0"), &values)?;
        let bytes = configure(br#"{"futureKey":4}"#, &values)?;
        let raw: Value = serde_json::from_slice(&bytes)?;
        assert_eq!(raw["dynamicMaxMultiplier"], 5);
        assert_eq!(raw["xemfgBlockHudless"], true);
        assert_eq!(raw["futureKey"], 4);
        let readback = read(&bytes)?;
        for (name, value) in values {
            assert_eq!(readback[&name], value);
        }
        assert!(
            configure(
                b"{}",
                &Values::from([("rtx_dynamic_max".into(), "1".into())])
            )
            .is_err()
        );
        Ok(())
    }
    #[test]
    fn presentation_fields_preserve_other_settings_and_custom_frame_limit() -> Result<()> {
        let before = br#"{"followGame":false,"mode":"dynamic","multiplier":3,"dlssgPreset":1,"reflexFrameLimitFps":200,"custom":{"keep":true}}"#;
        let mut settings = read(before)?;
        assert_eq!(settings["rtx_reflex_limit"], "200");
        settings.insert("rtx_vsync".into(), "1".into());
        let after: Value = serde_json::from_slice(&configure(before, &settings)?)?;
        assert_eq!(after["mode"], "dynamic");
        assert_eq!(after["vsyncMode"], 1);
        assert_eq!(after["reflexFrameLimitFps"], 200);
        assert_eq!(after["dlssgPreset"], 1);
        assert_eq!(after["custom"]["keep"], true);
        assert!(!valid_value("rtx_vsync", "99"));
        assert!(!valid_value("rtx_reflex_limit", "1001"));
        assert!(!valid_value("rtx_reflex_limit", "../60"));
        Ok(())
    }

    #[test]
    #[cfg(windows)]
    fn diagnostic_paths_are_scoped_to_the_full_executable_path() {
        let a = log_paths(std::path::Path::new("D:/游戏 A/Game.exe"));
        let a_case = log_paths(std::path::Path::new("d:/游戏 a/game.EXE"));
        let b = log_paths(std::path::Path::new("D:/游戏 B/Game.exe"));
        assert_eq!(
            a.iter().map(|p| crate::core::key(p)).collect::<Vec<_>>(),
            a_case
                .iter()
                .map(|p| crate::core::key(p))
                .collect::<Vec<_>>()
        );
        assert_ne!(a, b);
        assert!(
            a[..7]
                .iter()
                .all(|p| p.parent() == Some(std::env::temp_dir().as_path()))
        );
        assert!(a[1].to_string_lossy().ends_with(".previous.log"));
        assert!(a[2].to_string_lossy().ends_with(".previous2.log"));
        assert!(a[3].to_string_lossy().ends_with(".crash.dmp"));
        assert!(a[4].to_string_lossy().ends_with("-intervals.csv"));
        assert!(a[5].to_string_lossy().ends_with(".fault.dmp"));
        assert!(a[6].to_string_lossy().ends_with(".hang.dmp"));
        assert_eq!(a.len(), 14);
        assert_eq!(a[7].parent(), Some(std::path::Path::new("D:/游戏 A")));
    }
}
