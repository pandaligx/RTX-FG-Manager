//! OptiScaler host controls stay out of RTXMFG-Universal.json. Only the
//! rendering controls listed in shared_fields can cross between installations.
use crate::{
    core, diagnostics, mfg_plugin,
    presets::{Parameter, Values},
};
use anyhow::{Result, ensure};

pub(crate) const CONFIG: &str = "OptiScaler.ini";

pub(crate) fn applies(record: &core::Record) -> bool {
    record.backend == super::BACKEND
        && record.selected() == [mfg_plugin::ENTRY]
        && matches!(
            record
                .upstream_version
                .as_deref()
                .or(record.payload_version.as_deref()),
            Some(v) if super::sharing::supported(v)
        )
}

pub fn local(key: &str) -> bool {
    key.starts_with("rtx_asi_")
}

pub const LANGUAGE: &str = "rtx_asi_language";
pub const INPUT: &str = "rtx_asi_input";
pub const ENABLED: &str = "rtx_asi_enabled";

pub(crate) fn edits_menu(key: &str) -> bool {
    matches!(
        key,
        "rtx_asi_scene_enabled"
            | "rtx_asi_scene_mode"
            | "rtx_asi_scene_dlss"
            | "rtx_asi_scene_jitter"
    )
}

pub(crate) fn edits_host(key: &str) -> bool {
    local(key) && !edits_menu(key) && !matches!(key, LANGUAGE | INPUT)
}

pub fn menu_fields() -> Vec<Parameter> {
    let field = |key, ini_key, label, default, choices| Parameter {
        key,
        section: "SceneFeed",
        ini_key,
        label,
        default,
        choices,
    };
    vec![
        field(
            "rtx_asi_scene_enabled",
            "Enabled",
            "启用场景输入",
            "1",
            vec![("1", "开启"), ("0", "关闭")],
        ),
        field(
            "rtx_asi_scene_dlss",
            "Dlss",
            "场景输入超分辨率",
            "1",
            vec![("1", "开启"), ("0", "关闭")],
        ),
        field(
            "rtx_asi_scene_mode",
            "OptiDlssMode",
            "场景输入画质",
            "auto",
            vec![
                ("auto", "自动"),
                ("dlaa", "DLAA"),
                ("quality", "质量"),
                ("balanced", "平衡"),
                ("performance", "性能"),
                ("ultra_performance", "极致性能"),
            ],
        ),
        field(
            "rtx_asi_scene_jitter",
            "Jitter",
            "场景输入抖动采样",
            "1",
            vec![("1", "开启"), ("0", "关闭")],
        ),
    ]
}

pub fn fields() -> Vec<Parameter> {
    let field = |key, section, ini_key, label, choices| Parameter {
        key,
        section,
        ini_key,
        label,
        default: "auto",
        choices,
    };
    let switch = || vec![("auto", "自动"), ("true", "开启"), ("false", "关闭")];
    let fps = || {
        vec![
            ("auto", "自动"),
            ("60", "60"),
            ("75", "75"),
            ("90", "90"),
            ("120", "120"),
            ("144", "144"),
            ("165", "165"),
            ("180", "180"),
            ("200", "200"),
            ("240", "240"),
            ("360", "360"),
            ("480", "480"),
        ]
    };
    let ratios = || {
        vec![
            ("auto", "自动"),
            ("1", "2X"),
            ("2", "3X"),
            ("3", "4X"),
            ("4", "5X"),
            ("5", "6X"),
        ]
    };
    let mut limits = fps();
    limits.insert(1, ("0", "关闭"));
    let mut overrides = ratios();
    overrides.insert(1, ("0", "关闭"));
    vec![
        field(
            ENABLED,
            "FrameGen",
            "Enabled",
            "OptiScaler 帧生成",
            switch(),
        ),
        field(
            "rtx_asi_live",
            "FrameGen",
            "LiveSwitching",
            "游戏内切换帧生成",
            switch(),
        ),
        field(
            "rtx_asi_overlap",
            "FrameGen",
            "Overlap",
            "并行生成下一帧",
            vec![
                ("auto", "自动"),
                ("off", "关闭"),
                ("afterfirstframe", "生成第一帧后（3X 起）"),
                ("aftercapture", "采集后立即开始（2X 起）"),
            ],
        ),
        field(
            "rtx_asi_overlap_max",
            "FrameGen",
            "OverlapMaxFrames",
            "并行帧数上限",
            vec![
                ("auto", "自动"),
                ("0", "不限制"),
                ("1", "1"),
                ("2", "2"),
                ("3", "3"),
                ("4", "4"),
                ("5", "5"),
                ("6", "6"),
                ("7", "7"),
                ("8", "8"),
            ],
        ),
        field(
            "rtx_asi_output",
            "FrameGen",
            "FGOutput",
            "帧生成输出",
            vec![
                ("auto", "自动"),
                ("DLSSG", "DLSSG"),
                ("XeFG", "XeFG"),
                ("FSRFG", "FSR FG"),
                ("NoFG", "关闭"),
            ],
        ),
        field(
            "rtx_asi_provider",
            "FrameGen",
            "FGNvngxReplacement",
            "DLSSG 帧生成引擎",
            vec![
                ("auto", "自动"),
                ("None", "NVIDIA DLSSG"),
                ("MFGUnlocker", "XeMFG · MFG Unlocker"),
                ("FFX", "FSR 3/4 FG"),
            ],
        ),
        field(
            "rtx_asi_dlssg",
            "DLSSG",
            "InterpolationCount",
            "DLSSG 输出倍率",
            ratios(),
        ),
        field(
            "rtx_asi_xefg",
            "XeFG",
            "InterpolationCount",
            "XeFG 输出倍率",
            ratios(),
        ),
        field(
            "rtx_asi_xe_dynamic",
            "XeFG",
            "DynamicMFG",
            "XeFG 动态倍率",
            switch(),
        ),
        field(
            "rtx_asi_xe_target",
            "XeFG",
            "FramerateTargetDMFG",
            "XeFG 目标帧率",
            fps(),
        ),
        field(
            "rtx_asi_xe_round",
            "XeFG",
            "RoundingDMFG",
            "XeFG 倍率取整",
            vec![
                ("auto", "自动"),
                ("0", "不超过目标"),
                ("1", "接近目标"),
                ("2", "不低于目标"),
            ],
        ),
        field(
            "rtx_asi_xe_1x",
            "XeFG",
            "DynamicAllow1X",
            "XeFG 允许 1X",
            switch(),
        ),
        field(
            "rtx_asi_xe_cap",
            "XeFG",
            "TargetAsCapDMFG",
            "XeFG 目标作为帧率上限",
            switch(),
        ),
        field(
            "rtx_asi_dlss_override_dynamic",
            "DLSSG",
            "OverrideForceDMFG",
            "覆盖 DLSSG 动态倍率",
            switch(),
        ),
        field(
            "rtx_asi_dlss_dynamic",
            "DLSSG",
            "ForceDMFG",
            "DLSSG 动态倍率",
            switch(),
        ),
        field(
            "rtx_asi_dlss_target",
            "DLSSG",
            "FramerateTargetDMFG",
            "DLSSG 目标帧率",
            fps(),
        ),
        field(
            "rtx_asi_reflex",
            "DLSSG",
            "UseGamesReflexMarkers",
            "使用游戏的 Reflex 标记",
            switch(),
        ),
        field(
            "rtx_asi_dlss_override",
            "DLSSG",
            "OverrideInterpolationCount",
            "DLSSG 游戏倍率覆盖",
            overrides.clone(),
        ),
        field(
            "rtx_asi_xe_override",
            "XeFG",
            "OverrideInterpolationCount",
            "XeFG 游戏倍率覆盖",
            overrides,
        ),
        field(
            "rtx_asi_fps_limit",
            "Framerate",
            "FramerateLimit",
            "OptiScaler 帧率上限",
            limits,
        ),
        field(
            "rtx_asi_plugins",
            "Plugins",
            "LoadAsiPlugins",
            "加载 ASI 插件",
            switch(),
        ),
    ]
}

pub fn shared_fields() -> impl Iterator<Item = Parameter> {
    fields().into_iter().chain(menu_fields()).filter(|p| {
        matches!(
            p.key,
            ENABLED
                | "rtx_asi_live"
                | "rtx_asi_overlap"
                | "rtx_asi_overlap_max"
                | "rtx_asi_output"
                | "rtx_asi_provider"
                | "rtx_asi_dlssg"
                | "rtx_asi_xefg"
                | "rtx_asi_xe_dynamic"
                | "rtx_asi_xe_target"
                | "rtx_asi_xe_round"
                | "rtx_asi_xe_1x"
                | "rtx_asi_xe_cap"
                | "rtx_asi_dlss_override_dynamic"
                | "rtx_asi_dlss_dynamic"
                | "rtx_asi_dlss_target"
                | "rtx_asi_reflex"
                | "rtx_asi_dlss_override"
                | "rtx_asi_xe_override"
                | "rtx_asi_fps_limit"
        ) || edits_menu(p.key)
    })
}

pub fn visible(key: &str, values: &Values) -> bool {
    let output = values.get("rtx_asi_output").map(String::as_str);
    match key {
        "rtx_asi_overlap" => output == Some("DLSSG"),
        "rtx_asi_overlap_max" => {
            output == Some("DLSSG")
                && matches!(
                    values.get("rtx_asi_overlap").map(String::as_str),
                    Some("afterfirstframe" | "aftercapture")
                )
        }
        "rtx_asi_scene_mode" | "rtx_asi_scene_jitter" => {
            values.get(INPUT).is_some_and(|v| v == "MFGUnlocker")
                && values.get("rtx_asi_scene_dlss").is_some_and(|v| v == "1")
        }
        "rtx_asi_scene_enabled" | "rtx_asi_scene_dlss" => {
            values.get(INPUT).is_some_and(|v| v == "MFGUnlocker")
        }
        "rtx_asi_provider"
        | "rtx_asi_dlssg"
        | "rtx_asi_reflex"
        | "rtx_asi_dlss_override_dynamic" => output == Some("DLSSG"),
        "rtx_asi_dlss_dynamic" | "rtx_asi_dlss_target" => {
            output == Some("DLSSG")
                && values
                    .get("rtx_asi_dlss_override_dynamic")
                    .is_some_and(|v| v == "true")
                && (key != "rtx_asi_dlss_target"
                    || values
                        .get("rtx_asi_dlss_dynamic")
                        .is_some_and(|v| v == "true"))
        }
        "rtx_asi_xe_target" | "rtx_asi_xe_round" | "rtx_asi_xe_1x" | "rtx_asi_xe_cap" => {
            output == Some("XeFG")
                && values
                    .get("rtx_asi_xe_dynamic")
                    .is_some_and(|v| v == "true")
        }
        "rtx_asi_xefg" | "rtx_asi_xe_dynamic" => output == Some("XeFG"),
        "rtx_asi_xe_override" => values.get(INPUT).is_some_and(|v| v == "XeFG"),
        "rtx_asi_dlss_override" => {
            output == Some("DLSSG")
                || values
                    .get(INPUT)
                    .is_some_and(|v| matches!(v.as_str(), "DLSSG" | "NvngxFG"))
        }
        _ => true,
    }
}

pub fn fps_range(key: &str) -> Option<(f64, f64)> {
    match key {
        "rtx_asi_xe_target" => Some((10.0, 1000.0)),
        "rtx_asi_dlss_target" | "rtx_asi_fps_limit" => Some((0.0, 1000.0)),
        _ => None,
    }
}

// OptiScaler writes slider values with six decimal places. Keep arbitrary
// targets (including fractional refresh rates) without rounding to a UI step.
fn fps_value<'a>(key: &str, raw: &'a str) -> Option<&'a str> {
    let (lo, hi) = fps_range(key)?;
    let (whole, decimal) = raw
        .split_once('.')
        .map_or((raw, None), |(w, d)| (w, Some(d)));
    if whole.is_empty()
        || whole.len() > 4
        || (whole.len() > 1 && whole.starts_with('0'))
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || decimal
            .is_some_and(|d| d.is_empty() || d.len() > 6 || !d.bytes().all(|b| b.is_ascii_digit()))
        || !(lo..=hi).contains(&raw.parse::<f64>().ok()?)
    {
        return None;
    }
    Some(if decimal.is_some() {
        raw.trim_end_matches('0').trim_end_matches('.')
    } else {
        raw
    })
}

pub(crate) fn accepted(p: &Parameter, value: &str) -> bool {
    p.choices.iter().any(|(v, _)| *v == value) || fps_value(p.key, value).is_some()
}

pub fn valid(key: &str, value: &str) -> bool {
    if key == LANGUAGE {
        return matches!(value, "region" | "zh-CN" | "en");
    }
    if key == INPUT {
        return matches!(
            value,
            "auto"
                | "NoFG"
                | "Upscaler"
                | "DLSSG"
                | "NvngxFG"
                | "FSRFG"
                | "FSRFG30"
                | "XeFG"
                | "MFGUnlocker"
                | "custom"
        );
    }
    local(key)
        && fields()
            .into_iter()
            .chain(menu_fields())
            .any(|p| p.key == key && (value == "custom" || accepted(&p, value)))
}

pub(crate) fn read_menu(bytes: &[u8], scene: bool) -> Result<Values> {
    let (text, _) = diagnostics::decode_ini(bytes)?;
    let mut values = Values::new();
    let language = diagnostics::ini_value(&text, "Overlay", "Language")?.unwrap_or_default();
    let language = match language.trim().to_ascii_lowercase().as_str() {
        "zh-cn" => "zh-CN",
        "" | "auto" => "region",
        _ => "en",
    };
    values.insert(LANGUAGE.into(), language.into());
    if scene {
        for p in menu_fields() {
            let raw = diagnostics::ini_value(&text, p.section, p.ini_key)?.unwrap_or_default();
            let value = match raw.trim().to_ascii_lowercase().as_str() {
                "" => p.default,
                "on" | "true" if p.default == "1" => "1",
                "off" | "false" if p.default == "1" => "0",
                "ultraperformance" if p.default == "auto" => "ultra_performance",
                v => p
                    .choices
                    .iter()
                    .find(|(choice, _)| *choice == v)
                    .map_or("custom", |(v, _)| *v),
            };
            values.insert(p.key.into(), value.into());
        }
    }
    Ok(values)
}

pub(crate) fn configure_menu(bytes: &[u8], values: &Values) -> Result<Vec<u8>> {
    patch(bytes, values, &read_menu(bytes, true)?, menu_fields())
}

pub(crate) fn read(bytes: &[u8]) -> Result<Values> {
    let (text, _) = diagnostics::decode_ini(bytes)?;
    let mut out = Values::new();
    let route = diagnostics::ini_value(&text, "FrameGen", "FGInput")?.unwrap_or_default();
    let input = match route.trim().to_ascii_lowercase().as_str() {
        "" | "auto" => "auto",
        "plugin"
            if diagnostics::ini_value(&text, "FrameGen", "CustomFGInput")?
                .is_some_and(|s| s.eq_ignore_ascii_case("MFGUnlocker")) =>
        {
            "MFGUnlocker"
        }
        v => [
            "NoFG", "Upscaler", "DLSSG", "NvngxFG", "FSRFG", "FSRFG30", "XeFG",
        ]
        .into_iter()
        .find(|input| input.eq_ignore_ascii_case(v))
        .unwrap_or("custom"),
    };
    out.insert(INPUT.into(), input.into());
    for p in fields() {
        let raw = diagnostics::ini_value(&text, p.section, p.ini_key)?.unwrap_or_default();
        let boolean = p.choices.iter().any(|(v, _)| *v == "true");
        let raw = match raw.trim() {
            "" => "auto",
            "1" if boolean => "true",
            "0" if boolean => "false",
            s => s,
        };
        if let Some(number) = fps_value(p.key, raw) {
            out.insert(p.key.into(), number.into());
            continue;
        }
        // Preserve unknown providers and future settings without exposing local
        // plugin names or paths as preset strings.
        let normalized = p
            .choices
            .iter()
            .find(|(v, _)| v.eq_ignore_ascii_case(raw))
            .map_or("custom", |(v, _)| *v);
        out.insert(p.key.into(), normalized.into());
    }
    Ok(out)
}

pub(crate) fn configure(bytes: &[u8], values: &Values) -> Result<Vec<u8>> {
    patch(bytes, values, &read(bytes)?, fields())
}

fn patch(
    bytes: &[u8],
    values: &Values,
    current: &Values,
    parameters: Vec<Parameter>,
) -> Result<Vec<u8>> {
    let mut out = bytes.to_vec();
    for p in parameters {
        let Some(value) = values.get(p.key) else {
            continue;
        };
        if value == "custom" || current.get(p.key) == Some(value) {
            continue;
        }
        ensure!(accepted(&p, value), "Invalid preset parameter: {}", p.key);
        let value = fps_value(p.key, value).unwrap_or(value);
        out = diagnostics::edit_ini(&out, p.section, p.ini_key, value)?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn precision_and_switches_preserve_the_menu() -> Result<()> {
        let data = b"[FrameGen]\r\nFGInput=plUGin\r\nCustomFGInput=mFGunLOCKer\r\n[Framerate]\r\nFramerateLimit=1000.000000\r\n";
        assert_eq!(read(data)?[INPUT], "MFGUnlocker");
        for engine in [
            "NoFG", "Upscaler", "DLSSG", "NvngxFG", "FSRFG", "FSRFG30", "XeFG",
        ] {
            let encoded = format!("[FrameGen]\r\nFGInput={}\r\n", engine.to_ascii_lowercase());
            assert_eq!(read(encoded.as_bytes())?[INPUT], engine);
        }
        let key = "rtx_asi_fps_limit";
        for (raw, canonical) in [
            ("0.000000", "0"),
            ("60.000000", "60"),
            ("143.500000", "143.5"),
            ("240.001000", "240.001"),
            ("1000.000000", "1000"),
        ] {
            assert_eq!(fps_value(key, raw), Some(canonical));
            let v = Values::from([(key.into(), raw.into())]);
            let encoded = configure(b"[Player]\nGamma=0.75\n", &v)?;
            let ini = std::str::from_utf8(&encoded)?;
            assert_eq!(
                diagnostics::ini_value(ini, "Framerate", "FramerateLimit")?.as_deref(),
                Some(canonical)
            );
            assert_eq!(read(&encoded)?[key], canonical);
            assert!(ini.contains("[Player]\nGamma=0.75\n"));
        }
        let keep = Values::from([("rtx_asi_provider".into(), "custom".into())]);
        assert_eq!(configure(data, &keep)?, data);
        Ok(())
    }

    #[test]
    fn route_drives_visibility_and_portability() {
        for output in ["DLSSG", "XeFG", "auto", "FSRFG", "NoFG"] {
            for overlap in ["aftercapture", "afterfirstframe", "off", "auto"] {
                for active in ["true", "false", "auto"] {
                    for dynamic in ["true", "false", "auto"] {
                        let mut values = Values::new();
                        for (key, v) in [
                            ("rtx_asi_output", output),
                            ("rtx_asi_overlap", overlap),
                            ("rtx_asi_xe_dynamic", dynamic),
                            ("rtx_asi_dlss_override_dynamic", active),
                            ("rtx_asi_dlss_dynamic", dynamic),
                        ] {
                            values.insert(key.into(), v.into());
                        }
                        assert_eq!(visible("rtx_asi_overlap", &values), output == "DLSSG");
                        assert_eq!(
                            visible("rtx_asi_overlap_max", &values),
                            output == "DLSSG" && overlap.starts_with("after")
                        );
                        assert_eq!(
                            visible("rtx_asi_xe_target", &values),
                            output == "XeFG" && dynamic == "true"
                        );
                        assert_eq!(
                            visible("rtx_asi_dlss_dynamic", &values),
                            output == "DLSSG" && active == "true"
                        );
                        assert_eq!(
                            visible("rtx_asi_dlss_target", &values),
                            output == "DLSSG" && active == "true" && dynamic == "true"
                        );
                    }
                }
            }
        }
        for input in ["MFGUnlocker", "DLSSG", "Upscaler"] {
            for enabled in ["0", "1"] {
                let v = Values::from([
                    (INPUT.into(), input.into()),
                    ("rtx_asi_scene_dlss".into(), enabled.into()),
                ]);
                assert_eq!(
                    visible("rtx_asi_scene_mode", &v),
                    input == "MFGUnlocker" && enabled == "1"
                );
            }
        }
    }

    #[test]
    fn all_selectable_asi_values_round_trip() -> Result<()> {
        for field in fields() {
            for (choice, _) in field.choices {
                let v = Values::from([(field.key.into(), choice.into())]);
                let bytes = configure(b"; player\n", &v)?;
                let actual = read(&bytes)?;
                assert_eq!(actual[field.key], choice, "{}", field.key);
                assert_eq!(configure(&bytes, &v)?, bytes);
            }
        }
        for field in menu_fields() {
            for (choice, _) in field.choices {
                let v = Values::from([(field.key.into(), choice.into())]);
                let bytes = configure_menu(b"; player\n", &v)?;
                assert_eq!(read_menu(&bytes, true)?[field.key], choice, "{}", field.key);
                assert_eq!(configure_menu(&bytes, &v)?, bytes);
            }
        }
        Ok(())
    }

    #[test]
    fn builtin_outputs_and_game_saved_vrr_limit_are_portable() -> Result<()> {
        let saved = b"[FrameGen]\nFGOutput=FSRFG\nFGNvngxReplacement=FFX\n[Framerate]\nFramerateLimit=119.880000\n";
        let values = read(saved)?;
        assert_eq!(values["rtx_asi_output"], "FSRFG");
        assert_eq!(values["rtx_asi_provider"], "FFX");
        assert_eq!(values["rtx_asi_fps_limit"], "119.88");
        assert_eq!(configure(saved, &values)?, saved);
        assert_eq!(read(&configure(b"", &values)?)?, values);
        assert!(!visible("rtx_asi_provider", &values));
        assert!(valid("rtx_asi_fps_limit", "0"));
        assert!(valid("rtx_asi_fps_limit", "237.125"));
        assert!(!valid("rtx_asi_fps_limit", "-2"));
        Ok(())
    }

    #[test]
    fn menu_fractional_target_survives_a_round_trip() -> Result<()> {
        let original=b"[FrameGen]\nFGOutput=XeFG\n[XeFG]\nDynamicMFG=true\nFramerateTargetDMFG=143.500000\nRoundingDMFG=1\n";
        let values = read(original)?;
        assert_eq!(values["rtx_asi_xe_target"], "143.5");
        assert_eq!(values["rtx_asi_xe_round"], "1");
        assert_eq!(configure(original, &values)?, original);
        assert!(visible("rtx_asi_xe_target", &values));
        let new = configure(b"", &values)?;
        assert_eq!(read(&new)?, values);
        for value in ["10", "10.1", "239.999999", "1000", "auto"] {
            assert!(valid("rtx_asi_xe_target", value));
        }
        for value in [
            "0",
            "9.99",
            "1000.01",
            "10000",
            "Infinity",
            "NaN",
            "1e2",
            "14.0.0",
            "0011",
            "10.1111111",
        ] {
            assert!(!valid("rtx_asi_xe_target", value));
        }
        Ok(())
    }

    #[test]
    fn menu_save_is_read_case_insensitively_and_only_explicit_keys_change() -> Result<()> {
        let before=b"\xef\xbb\xbf[FrameGen]\r\nEnabled = TRUE\r\nFGOutput = xefg\r\nFGInput=Plugin\r\nCustomFGInput=MFGUnlocker\r\nFGNvngxReplacement=FuturePlugin\r\n[XeFG]\r\nInterpolationCount = 3 ; choice\r\nDynamicMFG=1\r\n[Menu]\r\nScale=1.50\r\n[Plugins]\r\nLoadAsiPlugins=True\r\n";
        let values = read(before)?;
        assert_eq!(values[INPUT], "MFGUnlocker");
        assert_eq!(values["rtx_asi_output"], "XeFG");
        assert_eq!(values["rtx_asi_enabled"], "true");
        assert_eq!(values["rtx_asi_xefg"], "3");
        assert_eq!(values["rtx_asi_xe_dynamic"], "true");
        assert_eq!(values["rtx_asi_provider"], "custom");
        assert!(visible("rtx_asi_xefg", &values));
        assert!(!visible("rtx_asi_dlssg", &values));
        assert_eq!(configure(before, &values)?, before);
        let edit = Values::from([("rtx_asi_xefg".into(), "5".into())]);
        let after = configure(before, &edit)?;
        assert_eq!(
            after,
            diagnostics::edit_ini(before, "XeFG", "InterpolationCount", "5")?
        );
        assert_eq!(read(&after)?["rtx_asi_xefg"], "5");
        assert!(
            configure(
                before,
                &Values::from([("rtx_asi_output".into(), "bogus".into())])
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn asi_settings_stay_out_of_json_and_share_only_rendering_fields() -> Result<()> {
        let untouched = b"{ \"mode\": \"fixed\", \"multiplier\": 4 }";
        for p in fields() {
            assert_eq!(
                crate::recommendation_presets::shareable(super::super::PROFILE, p.key),
                p.key != "rtx_asi_plugins"
            );
            for (choice, _) in p.choices {
                let changes = Values::from([(p.key.into(), choice.into())]);
                assert_eq!(super::super::configure(untouched, &changes)?, untouched);
                let written = configure(b"[FrameGen]\nFGInput=DLSSG\n", &changes)?;
                assert_eq!(read(&written)?[p.key], choice);
            }
        }
        Ok(())
    }
}
