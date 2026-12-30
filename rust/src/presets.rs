//! Small, versioned parameter protocols. Display strings never become INI keys.
use anyhow::{Result, ensure};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Clone, Debug)]
pub struct Context {
    pub scheme: String,
    pub profile: String,
    pub delta: bool,
    pub delta_capable: bool,
    pub delta_six: bool,
}
impl Context {
    pub fn new(scheme: &str, policy: &crate::cloud::Policy, exe: &Path) -> Self {
        Self {
            scheme: scheme.into(),
            profile: policy.parameter_profile.clone(),
            delta_capable: policy.capabilities.contains(crate::delta::CAPABILITY),
            delta_six: crate::upstream040::is_modern(&policy.parameter_profile)
                && policy.capabilities.contains(crate::delta::SIX_X_CAPABILITY),
            delta: matches!(
                policy.parameter_profile.as_str(),
                "upstream035" | crate::upstream040::PROFILE_041 | crate::upstream040::PROFILE_043
            ) && policy.capabilities.contains(crate::delta::CAPABILITY)
                && crate::delta::is_game(exe),
        }
    }
    pub fn parameters(&self) -> Vec<Parameter> {
        let mut fields = parameters_for_scheme(&self.scheme, &self.profile);
        if self.delta {
            let count = fields
                .iter_mut()
                .find(|p| p.key == "max_generated_frames")
                .unwrap();
            count.choices = vec![
                ("0", "跟随游戏"),
                ("1", "2X"),
                ("2", "3X"),
                ("3", "4X（推荐）"),
            ];
            if self.delta_six {
                count.choices.extend([("4", "5X"), ("5", "6X")]);
            }
        }
        fields
    }
    pub fn normalize(&self, values: &mut Values) -> bool {
        let mut changed = normalize(&self.profile, values);
        if self.delta
            && !self.delta_six
            && matches!(
                values.get("max_generated_frames").map(String::as_str),
                Some("4" | "5")
            )
        {
            values.insert("max_generated_frames".into(), "3".into());
            changed = true;
        }
        changed
    }
    pub fn parameter_enabled(&self, key: &str, values: &Values) -> bool {
        parameter_enabled(&self.profile, key, values)
    }
    pub fn validate_installed(&self, version: Option<&str>, values: &Values) -> Result<()> {
        ensure!(
            !(self.delta
                && self.delta_six
                && values
                    .get("max_generated_frames")
                    .is_some_and(|v| matches!(v.as_str(), "4" | "5"))
                && !version.is_some_and(crate::delta::supports_six_x)),
            "当前版本最高支持 4X，请先选择支持 6X 的小南瓜方案版本。"
        );
        Ok(())
    }
    pub fn configure(&self, bytes: &[u8], values: &Values) -> Result<Vec<u8>> {
        let mut values = values.clone();
        self.normalize(&mut values);
        let mut out = configure(bytes, &self.profile, &values)?;
        if self.delta_capable {
            let n = if self.delta {
                let configured = read_values(&out, &self.profile)?;
                let count = configured
                    .get("max_generated_frames")
                    .map(String::as_str)
                    .unwrap_or("3");
                // Old entries cannot implement 5X/6X. XeSS retains its 4X
                // limit even when migrating an INI without explicit overrides.
                if matches!(count, "4" | "5")
                    && (!self.delta_six || configured.get("fg_engine").is_some_and(|v| v == "XeSS"))
                {
                    "3".to_owned()
                } else {
                    count.to_owned()
                }
            } else {
                "0".to_owned()
            };
            if self.delta {
                out = crate::diagnostics::edit_ini(
                    &out,
                    "FrameGeneration",
                    "MaxGeneratedFrames",
                    &n,
                )?;
            }
            out = crate::diagnostics::edit_ini(
                &out,
                "Compatibility",
                "DeltaForceGeneratedFrames",
                &n,
            )?;
            out = crate::diagnostics::edit_ini(
                &out,
                "Compatibility",
                "DeltaForcePrivateStreamline",
                if matches!(n.as_str(), "2" | "3")
                    || (self.delta && crate::upstream040::is_modern(&self.profile))
                {
                    "1"
                } else {
                    "0"
                },
            )?;
        }
        Ok(out)
    }
}

pub type Values = BTreeMap<String, String>;
/// The catalog describes the available download; an installed game may still
/// use the previous INI contract. Never apply the new defaults to that game.
pub fn policy_for_version(
    policy: &crate::cloud::Policy,
    version: Option<&str>,
) -> crate::cloud::Policy {
    let mut policy = policy.clone();
    if version.is_some_and(|v| !crate::delta::supports_six_x(v)) {
        policy.capabilities.remove(crate::delta::SIX_X_CAPABILITY);
    }
    if policy.parameter_profile == crate::encore::PROFILE && version.is_some() {
        let defaults = crate::encore::defaults_for_version(version);
        for key in [
            "flipMeteringBypass",
            "presentOpticalFlow",
            "nrExposureMode",
            "nrPlacement",
            "nrPrecision",
        ] {
            policy.defaults.insert(key.into(), defaults[key].clone());
        }
    }
    if crate::upstream040::is_profile(&policy.parameter_profile) && version.is_some() {
        let profile = crate::upstream040::profile_for_version(version);
        if policy.parameter_profile != profile {
            policy.parameter_profile = profile.into();
            // Pipo's C / 2 defaults are shared by sm86-10 and sm86-11.
            // A profile downgrade for an installed .2 must not turn them
            // into the stock preset when reading or sharing that install.
            let pipo = version.is_some_and(|v| v.ends_with("-pipo"));
            policy
                .defaults
                .retain(|k, _| pipo && matches!(k.as_str(), "optimized" | "preset"));
        }
    }
    policy
}
pub const MFG_VULKAN: &str = "mfg_vulkan_sm86_7";
/// Normalize dependent settings without discarding an inactive target FPS.
/// The INI cap counts generated frames; ForceMultiplier includes the real frame.
pub fn normalize(profile: &str, values: &mut Values) -> bool {
    if crate::upstream040::is_modern(profile) {
        if values.get("fg_engine").is_some_and(|v| v == "XeSS")
            && values
                .get("max_generated_frames")
                .is_some_and(|v| matches!(v.as_str(), "4" | "5"))
        {
            values.insert("max_generated_frames".into(), "3".into());
            return true;
        }
        return false;
    }
    if profile != MFG_VULKAN {
        return false;
    }
    let cap = values
        .get("max_interpolated_frames")
        .map(String::as_str)
        .unwrap_or("5")
        .parse::<u8>();
    let force = values
        .get("force_multiplier")
        .and_then(|v| v.parse::<u8>().ok());
    if let (Ok(cap @ 1..=5), Some(force @ 2..=6)) = (cap, force)
        && force > cap + 1
    {
        values.insert("force_multiplier".into(), (cap + 1).to_string());
        return true;
    }
    false
}
pub fn parameter_enabled(profile: &str, key: &str, values: &Values) -> bool {
    if profile == crate::mfg_unlock::x86::PROFILE && matches!(key, "ada_add_fg" | "ada_sr_mode") {
        return false;
    }
    if crate::mfg_unlock::is_profile(profile) {
        return crate::mfg_unlock::enabled(key, values);
    }
    if profile == crate::optiscaler_nr::PROFILE && key.contains("_borrow_") {
        return !crate::optiscaler_nr::independent_resolution(values);
    }
    if crate::upstream040::is_modern(profile) {
        let xess = values.get("fg_engine").is_some_and(|v| v == "XeSS");
        return match key {
            "optimized" | "preset" | "dlssg_mode" => !xess,
            "xess_flow" | "xess_hudless" | "xefg_mode" => xess,
            _ => true,
        };
    }
    if profile == crate::encore::PROFILE {
        return crate::encore::field_enabled(key, values, None);
    }
    if profile == crate::transfusion::PROFILE {
        return !matches!(key, "tf_target" | "tf_dynamic56")
            || values.get("tf_mode").map(String::as_str) == Some("dynamic");
    }
    if profile == crate::rtxmfg::PROFILE {
        let dynamic = values.get("rtx_mode").map(String::as_str) == Some("dynamic");
        let dynamic_sr = values.get("rtx_dlss_quality").is_some_and(|v| v == "7")
            || values
                .get("rtx_feed_quality")
                .is_some_and(|v| v == "dynamic");
        return match key {
            "rtx_nr_scale" => {
                values.get("rtx_nr").is_some_and(|v| v == "1")
                    && !values.get("rtx_nr_scale_auto").is_some_and(|v| v == "1")
            }
            "rtx_xemfg_target" | "rtx_xemfg_rounding" | "rtx_xemfg_allow1x" | "rtx_xemfg_cap" => {
                values.get("rtx_xemfg").is_some_and(|v| v == "1")
                    && values.get("rtx_xemfg_dynamic").is_some_and(|v| v == "1")
            }
            k if k.starts_with("rtx_nr_") => values.get("rtx_nr").is_some_and(|v| v == "1"),
            k if k.starts_with("rtx_xemfg_") => values.get("rtx_xemfg").is_some_and(|v| v == "1"),
            "rtx_target" => dynamic || dynamic_sr,
            "rtx_dynamic_max" => dynamic,
            "rtx_dlss_percent" => values.get("rtx_dlss_quality").is_some_and(|v| v == "6"),
            "rtx_dlss_low" | "rtx_dlss_high" => dynamic_sr,
            "rtx_reflex_limit" => !dynamic,
            _ => true,
        };
    }
    profile != MFG_VULKAN
        || key != "dynamic_target_fps"
        || values.get("dynamic_mfg").map(String::as_str) == Some("1")
}
pub struct Parameter {
    pub key: &'static str,
    pub section: &'static str,
    pub ini_key: &'static str,
    pub label: &'static str,
    pub default: &'static str,
    pub choices: Vec<(&'static str, &'static str)>,
}
pub fn parameters_for_scheme(scheme: &str, profile: &str) -> Vec<Parameter> {
    let mut fields = parameters(profile);
    if scheme == crate::upstream040::PIPO_SCHEME {
        for field in &mut fields {
            match field.key {
                "optimized" => {
                    field.default = "2";
                    if let Some(choice) = field.choices.iter_mut().find(|(value, _)| *value == "1")
                    {
                        choice.1 = "1 · 逐位一致";
                    }
                }
                "preset" => field.default = "C",
                _ => {}
            }
        }
    }
    fields
}
pub fn parameters(profile: &str) -> Vec<Parameter> {
    if profile == crate::optiscaler_nr::PROFILE {
        return crate::optiscaler_nr::parameters();
    }
    if profile == crate::mfg_unlock::PROFILE {
        return crate::mfg_unlock::parameters();
    }
    if profile == crate::mfg_unlock::x86::PROFILE {
        return crate::mfg_unlock::x86::parameters();
    }
    if profile == crate::anr::PROFILE {
        return crate::anr::parameters();
    }
    if profile == crate::upstream040::PROFILE_043 {
        return crate::upstream040::parameters_043();
    }
    if profile == crate::upstream040::PROFILE_041 {
        return crate::upstream040::parameters_041();
    }
    if profile == crate::upstream040::PROFILE {
        return crate::upstream040::parameters();
    }
    if profile == crate::encore::PROFILE {
        return crate::encore::fields()
            .iter()
            .map(|field| Parameter {
                key: field.key.as_str(),
                section: field.path.first().map(String::as_str).unwrap_or(""),
                ini_key: field.path.last().map(String::as_str).unwrap_or(""),
                label: field.label.as_str(),
                default: field.default.as_str(),
                choices: field
                    .choices
                    .iter()
                    .map(|c| (c.value.as_str(), c.label.as_str()))
                    .collect(),
            })
            .collect();
    }
    if profile == crate::transfusion::PROFILE {
        return crate::transfusion::parameters();
    }
    if profile == crate::rtxmfg::PROFILE {
        return crate::rtxmfg::parameters();
    }
    if profile == MFG_VULKAN {
        return mfg_parameters();
    }
    let mut p = vec![Parameter {
        key: "enabled",
        section: "General",
        ini_key: "Enabled",
        label: "补丁开关",
        default: "1",
        choices: vec![("1", "开启"), ("0", "关闭")],
    }];
    if profile == "native026" {
        p.clear();
    }
    if profile.starts_with("upstream") {
        p.push(Parameter {
            key: "optimized",
            section: "FrameGeneration",
            ini_key: "Optimized",
            label: "内核模式",
            default: "1",
            choices: if profile == "upstream035" {
                vec![
                    ("0", "0 · 原厂数值"),
                    ("1", "1 · 逐位一致（推荐）"),
                    ("2", "2 · 更快（有损）"),
                    ("3", "3 · 最快（有损）"),
                ]
            } else {
                vec![("0", "原厂数值"), ("1", "优化（推荐）")]
            },
        });
    }
    let mut counts = vec![
        ("0", "运行库默认"),
        ("1", "2X"),
        ("2", "3X"),
        ("3", "4X（推荐）"),
    ];
    if profile == "native026" {
        counts.remove(0);
    }
    if profile.starts_with("upstream") {
        counts.extend([("4", "5X"), ("5", "6X")]);
    }
    p.push(Parameter {
        key: "max_generated_frames",
        section: "FrameGeneration",
        ini_key: "MaxGeneratedFrames",
        label: "倍率上限",
        default: "3",
        choices: counts,
    });
    if profile.starts_with("upstream") {
        p.push(Parameter {
            key: "preset",
            section: "Compatibility",
            ini_key: "Preset",
            label: "UI 重组预设",
            default: "Auto",
            choices: vec![
                ("Auto", "Auto · 自动"),
                ("A", "A · 关闭 UI 重组"),
                ("B", "B · 开启 UI 重组"),
            ],
        });
    }
    if profile == "native026" {
        p.push(Parameter {
            key: "hardware_bilinear",
            section: "Compatibility",
            ini_key: "HardwareBilinear",
            label: "采样方式（仅 SM86）",
            default: "0",
            choices: vec![("0", "精确（推荐）"), ("1", "近似采样")],
        });
    }
    p.push(Parameter {
        key: "logging_level",
        section: "Logging",
        ini_key: "Level",
        label: "日志级别",
        default: "1",
        choices: vec![
            ("0", "0 · 关闭"),
            ("1", "1 · 仅错误（推荐）"),
            ("2", "2 · 诊断"),
            ("3", "3 · 详细"),
        ],
    });
    p
}
pub fn validate(profile: &str, values: &Values) -> Result<()> {
    if profile == crate::encore::PROFILE {
        return crate::encore::validate_values(values);
    }
    ensure!(
        matches!(
            profile,
            "upstream035"
                | crate::optiscaler_nr::PROFILE
                | crate::anr::PROFILE
                | crate::mfg_unlock::PROFILE
                | crate::mfg_unlock::x86::PROFILE
                | crate::upstream040::PROFILE
                | crate::upstream040::PROFILE_041
                | crate::upstream040::PROFILE_043
                | "upstream031"
                | "native026"
                | "initial"
                | MFG_VULKAN
                | crate::rtxmfg::PROFILE
                | crate::transfusion::PROFILE
        ),
        "Unsupported parameter protocol"
    );
    let p = parameters(profile);
    for (key, value) in values {
        ensure!(
            p.iter()
                .any(|p| p.key == key && p.choices.iter().any(|(v, _)| v == value))
                || (profile == crate::rtxmfg::PROFILE && crate::rtxmfg::valid_value(key, value))
                || (profile == crate::transfusion::PROFILE
                    && crate::transfusion::valid_value(key, value)),
            "Invalid preset parameter: {key}"
        );
    }
    if profile == crate::rtxmfg::PROFILE
        && let (Some(low), Some(high)) = (values.get("rtx_dlss_low"), values.get("rtx_dlss_high"))
    {
        ensure!(
            low.parse::<u32>()? <= high.parse::<u32>()?,
            "最低渲染比例不能高于最高渲染比例"
        );
    }
    if crate::upstream040::is_modern(profile) {
        crate::upstream040::validate_041(values)?;
    }
    if profile == MFG_VULKAN {
        let cap = values
            .get("max_interpolated_frames")
            .map(String::as_str)
            .unwrap_or("5")
            .parse::<u8>()?;
        let force = values
            .get("force_multiplier")
            .map(String::as_str)
            .unwrap_or("0")
            .parse::<u8>()?;
        ensure!(
            force == 0 || force <= cap + 1,
            "Requested multiplier exceeds the frame limit"
        );
    }
    Ok(())
}
pub fn defaults(profile: &str, overrides: &Values) -> Values {
    if profile == crate::encore::PROFILE {
        let mut values = crate::encore::defaults();
        for (key, value) in overrides {
            let item = Values::from([(key.clone(), value.clone())]);
            if crate::encore::validate_values(&item).is_ok() {
                values.insert(key.clone(), value.clone());
            }
        }
        return values;
    }
    let mut values = parameters(profile)
        .iter()
        .map(|p| {
            (
                p.key.into(),
                overrides
                    .get(p.key)
                    .filter(|v| {
                        p.choices.iter().any(|(choice, _)| *choice == v.as_str())
                            || (profile == crate::rtxmfg::PROFILE
                                && crate::rtxmfg::valid_value(p.key, v))
                            || (profile == crate::transfusion::PROFILE
                                && crate::transfusion::valid_value(p.key, v))
                    })
                    .cloned()
                    .unwrap_or_else(|| p.default.into()),
            )
        })
        .collect();
    normalize(profile, &mut values);
    values
}
pub fn configure(bytes: &[u8], profile: &str, values: &Values) -> Result<Vec<u8>> {
    if profile == crate::mfg_unlock::x86::PROFILE {
        return crate::mfg_unlock::x86::configure(bytes, values, false);
    }
    if profile == crate::mfg_unlock::PROFILE {
        return crate::mfg_unlock::configure(bytes, values, false);
    }
    if profile == crate::anr::PROFILE {
        return crate::anr::configure(bytes, values);
    }
    if crate::upstream040::is_modern(profile) {
        return crate::upstream040::configure_modern(bytes, profile, values);
    }
    if profile == crate::upstream040::PROFILE {
        return crate::upstream040::configure(bytes, values);
    }
    if profile == crate::encore::PROFILE {
        return crate::encore::configure(bytes, values);
    }
    if profile == crate::transfusion::PROFILE {
        return crate::transfusion::configure(bytes, values);
    }
    if profile == crate::rtxmfg::PROFILE {
        return crate::rtxmfg::configure(bytes, values);
    }
    let mut values = values.clone();
    normalize(profile, &mut values);
    validate(profile, &values)?;
    let mut out = bytes.to_vec();
    let opti_template = (profile == crate::optiscaler_nr::PROFILE)
        .then(|| crate::diagnostics::decode_ini(bytes))
        .transpose()?;
    for p in parameters(profile) {
        if let Some(value) = values.get(p.key) {
            if let Some((text, _)) = &opti_template
                && !crate::optiscaler_nr::can_write(text, &p, value)?
            {
                continue;
            }
            out = crate::diagnostics::edit_ini(&out, p.section, p.ini_key, value)?;
        }
    }
    if let Some((text, _)) = &opti_template {
        return crate::optiscaler_nr::apply_unlock_transition(text, out, &values);
    }
    Ok(out)
}
pub fn merge(current: &[u8], desired: &[u8], backend: &str) -> Result<Vec<u8>> {
    let profile = if backend == "upstream_sm86" {
        "upstream035"
    } else if backend.starts_with("native") {
        "native026"
    } else {
        "initial"
    };
    let (text, _) = crate::diagnostics::decode_ini(desired)?;
    let mut out = current.to_vec();
    for p in parameters(profile) {
        if let Some(value) = crate::diagnostics::ini_value(&text, p.section, p.ini_key)? {
            out = crate::diagnostics::edit_ini(&out, p.section, p.ini_key, &value)?;
        }
    }
    if backend == "upstream_sm86" {
        out = restore_upstream_paths(&out, desired)?;
    }
    Ok(out)
}

// Repair only the manager's former overrides, never arbitrary user paths.
// Empty CacheDirectory deliberately leaves the shared upstream user cache outside
// per-game uninstall ownership; DeltaForceRuntimeId has separate ownership rules.
fn restore_upstream_paths(current: &[u8], desired: &[u8]) -> Result<Vec<u8>> {
    let (text, _) = crate::diagnostics::decode_ini(current)?;
    let (defaults, _) = crate::diagnostics::decode_ini(desired)?;
    let mut out = current.to_vec();
    for (section, key, former) in [
        ("Runtime", "CacheDirectory", ".rtx-fg-v3/cache"),
        ("Logging", "Directory", ".rtx-fg-v3/logs"),
    ] {
        let value = crate::diagnostics::ini_value(&text, section, key)?;
        if value.is_some_and(|v| v.replace('\\', "/").eq_ignore_ascii_case(former))
            && let Some(default) = crate::diagnostics::ini_value(&defaults, section, key)?
        {
            out = crate::diagnostics::edit_ini(&out, section, key, &default)?;
        }
    }
    Ok(out)
}

pub fn merge_context(
    current: &[u8],
    desired: &[u8],
    backend: &str,
    context: Option<&Context>,
) -> Result<Vec<u8>> {
    if backend == crate::optiscaler_nr::BACKEND {
        // An omitted third pass inherits the first on a fresh install.
        // It is not a request to reset settings saved from the game menu.
        return configure(
            current,
            crate::optiscaler_nr::PROFILE,
            &read_ini_values(desired, crate::optiscaler_nr::PROFILE, false)?,
        );
    }
    if backend == crate::mfg_unlock::BACKEND {
        return crate::mfg_unlock::configure(current, &crate::mfg_unlock::read(desired)?, false);
    }
    if backend == crate::anr::BACKEND {
        return crate::anr::configure(current, &crate::anr::read(desired)?);
    }
    if backend == crate::encore::BACKEND {
        return crate::encore::configure(current, &crate::encore::read(desired)?);
    }
    if backend == crate::transfusion::BACKEND {
        return crate::transfusion::configure(current, &crate::transfusion::read(desired)?);
    }
    if backend == crate::rtxmfg::BACKEND {
        return crate::rtxmfg::configure(current, &crate::rtxmfg::read(desired)?);
    }
    // A shared proxy backend does not imply a shared INI protocol.
    let mut out = if let Some(context) = context {
        let (text, _) = crate::diagnostics::decode_ini(desired)?;
        let mut out = current.to_vec();
        for p in parameters(&context.profile) {
            if let Some(value) = crate::diagnostics::ini_value(&text, p.section, p.ini_key)? {
                out = crate::diagnostics::edit_ini(&out, p.section, p.ini_key, &value)?;
            }
        }
        out
    } else {
        merge(current, desired, backend)?
    };
    if context.is_some_and(|c| matches!(c.profile.as_str(), "upstream031" | "upstream035")) {
        out = restore_upstream_paths(&out, desired)?;
    }
    if context.is_some_and(|c| c.profile == "upstream035") {
        let (text, _) = crate::diagnostics::decode_ini(desired)?;
        for key in [
            "DeltaForceGeneratedFrames",
            "DeltaForcePrivateStreamline",
            "DeltaForceRuntimeId",
        ] {
            if let Some(value) = crate::diagnostics::ini_value(&text, "Compatibility", key)? {
                out = crate::diagnostics::edit_ini(&out, "Compatibility", key, &value)?;
            }
        }
    }
    Ok(out)
}

fn mfg_parameters() -> Vec<Parameter> {
    let toggle = || vec![("0", "关闭"), ("1", "开启")];
    let mut fields = vec![
        Parameter {
            key: "max_interpolated_frames",
            section: "FrameGeneration",
            ini_key: "MaxInterpolatedFrames",
            label: "倍率上限",
            default: "5",
            choices: vec![
                ("1", "2X"),
                ("2", "3X"),
                ("3", "4X"),
                ("4", "5X"),
                ("5", "6X（默认）"),
            ],
        },
        Parameter {
            key: "force_multiplier",
            section: "FrameGeneration",
            ini_key: "ForceMultiplier",
            label: "请求倍率",
            default: "0",
            choices: vec![
                ("0", "跟随游戏"),
                ("2", "2X"),
                ("3", "3X"),
                ("4", "4X"),
                ("5", "5X"),
                ("6", "6X"),
            ],
        },
        Parameter {
            key: "dynamic_mfg",
            section: "FrameGeneration",
            ini_key: "DynamicMFG",
            label: "动态多帧（兼容 DX12）",
            default: "0",
            choices: toggle(),
        },
        Parameter {
            key: "dynamic_target_fps",
            section: "FrameGeneration",
            ini_key: "DynamicTargetFPS",
            label: "动态目标帧率",
            default: "0",
            choices: vec![
                ("0", "跟随游戏"),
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
            key: "mfg_logging",
            section: "Logging",
            ini_key: "Enabled",
            label: "补丁日志",
            default: "1",
            choices: toggle(),
        },
    ];
    for (key, ini_key, label) in [
        ("mfg_bilinear", "HardwareBilinear", "双线性采样优化"),
        ("conv13_shared", "Conv13SharedInput", "卷积输入复用 · k13"),
        ("conv0_shared", "Conv0SharedInput", "卷积输入复用 · k0"),
        ("residual_vector", "ResidualVectorLoads", "残差向量读取优化"),
    ] {
        fields.push(Parameter {
            key,
            section: "Optimizations",
            ini_key,
            label,
            default: "1",
            choices: toggle(),
        });
    }
    fields
}

pub fn read_values(bytes: &[u8], profile: &str) -> Result<Values> {
    if profile == crate::mfg_unlock::x86::PROFILE {
        return Ok(crate::mfg_unlock::x86::filter_values(
            crate::mfg_unlock::read(bytes)?,
        ));
    }
    if profile == crate::mfg_unlock::PROFILE {
        return crate::mfg_unlock::read(bytes);
    }
    if profile == crate::anr::PROFILE {
        return crate::anr::read(bytes);
    }
    if crate::upstream040::is_modern(profile) {
        return crate::upstream040::read_modern(bytes, profile);
    }
    if profile == crate::encore::PROFILE {
        return crate::encore::read(bytes);
    }
    if profile == crate::transfusion::PROFILE {
        return crate::transfusion::read(bytes);
    }
    if profile == crate::rtxmfg::PROFILE {
        return crate::rtxmfg::read(bytes);
    }
    read_ini_values(bytes, profile, true)
}

fn read_ini_values(bytes: &[u8], profile: &str, implicit_pass_defaults: bool) -> Result<Values> {
    let (text, _) = crate::diagnostics::decode_ini(bytes)?;
    let mut values = Values::new();
    for p in parameters(profile) {
        let Some(value) = crate::diagnostics::ini_value(&text, p.section, p.ini_key)? else {
            if implicit_pass_defaults
                && profile == crate::optiscaler_nr::PROFILE
                && p.key.starts_with("nr_pass3_")
                && crate::optiscaler_nr::has_pass_template(&text, p.key)?
            {
                values.insert(p.key.into(), p.default.into());
            }
            continue;
        };
        if let Some(&(choice, _)) = p.choices.iter().find(|(v, _)| {
            if profile == crate::optiscaler_nr::PROFILE {
                // OptiScaler Save Settings writes DLSSG, Upscaler and XeFG.
                v.eq_ignore_ascii_case(&value)
                    || (crate::optiscaler_nr::scale_key(p.key)
                        && v.parse::<f32>()
                            .ok()
                            .zip(value.parse::<f32>().ok())
                            .is_some_and(|(a, b)| a == b))
            } else {
                *v == value
            }
        }) {
            values.insert(p.key.into(), choice.to_owned());
        }
    }
    if profile == crate::optiscaler_nr::PROFILE {
        crate::optiscaler_nr::read_unlock(&text, &mut values)?;
    }
    normalize(profile, &mut values);
    Ok(values)
}

/// Read only recognized deployment INIs, off the UI thread.
pub fn inspect(exe: &Path, catalog: &crate::cloud::Catalog) -> Result<Option<(String, Values)>> {
    inspect_at(&crate::core::DeploymentTarget::for_game(exe), catalog)
}
pub fn inspect_at(
    target: &crate::core::DeploymentTarget,
    catalog: &crate::cloud::Catalog,
) -> Result<Option<(String, Values)>> {
    let target = target.validate(false)?;
    let exe = &target.game_exe;
    let dir = &target.directory;
    let record = crate::core::record(dir)?;
    if let Some(record) = &record {
        target.validate_record(record)?;
    }
    let mut scheme = record.as_ref().and_then(|r| r.scheme_id.clone());
    if scheme.is_none() {
        for name in crate::core::PROXIES {
            let path = crate::core::no_links(&dir.join(name))?;
            if !path.is_file() || path.metadata()?.len() > 128 * 1024 * 1024 {
                continue;
            }
            let bytes = crate::core::read_bounded(&path, 128 * 1024 * 1024)?;
            if let Some(found) =
                crate::cleanup::image_digest(&bytes).and_then(|h| crate::delta::image_scheme(&h))
            {
                scheme = Some(found.into());
                break;
            }
            let sha = crate::core::hash(&bytes);
            scheme = catalog
                .packages
                .iter()
                .find(|p| {
                    p.scheme_id != crate::mfg_unlock::x86::SCHEME
                        && p.files.iter().any(|f| {
                            f.sha256 == sha
                                && (f.name == name
                                    || (f.name == p.proxy
                                        && catalog.scheme_policies.get(&p.scheme_id).is_some_and(
                                            |s| s.parameter_profile == crate::encore::PROFILE,
                                        )
                                        && crate::encore::PROXIES.contains(&name)))
                        })
                })
                .map(|p| p.scheme_id.clone());
            if scheme.is_some() {
                break;
            }
        }
    }
    let Some(scheme) = scheme else {
        return Ok(None);
    };
    let Some(policy) = catalog.scheme_policies.get(&scheme) else {
        return Ok(None);
    };
    let policy = policy_for_version(
        policy,
        record.as_ref().and_then(|r| {
            r.upstream_version
                .as_deref()
                .or(r.payload_version.as_deref())
        }),
    );
    let ini = crate::core::no_links(
        &dir.join(
            if record
                .as_ref()
                .is_some_and(|r| r.backend == crate::transfusion::BACKEND)
            {
                crate::transfusion::CONFIG
            } else if policy.parameter_profile == crate::optiscaler_nr::PROFILE {
                crate::optiscaler_nr::CONFIG
            } else if policy.parameter_profile == crate::mfg_unlock::x86::PROFILE {
                crate::mfg_unlock::x86::CONFIG
            } else if policy.parameter_profile == crate::mfg_unlock::PROFILE {
                crate::mfg_unlock::CONFIG
            } else if policy.parameter_profile == crate::anr::PROFILE {
                crate::anr::CONFIG
            } else if policy.parameter_profile == crate::encore::PROFILE {
                crate::encore::CONFIG
            } else if policy.parameter_profile == crate::rtxmfg::PROFILE {
                record
                    .as_ref()
                    .map_or(crate::rtxmfg::CONFIG, crate::core::Record::config_name)
            } else if policy.parameter_profile == crate::transfusion::PROFILE {
                crate::transfusion::CONFIG
            } else {
                crate::core::INI
            },
        ),
    )?;
    if !ini.is_file() {
        return Ok(None);
    }
    if policy.parameter_profile == crate::mfg_unlock::x86::PROFILE {
        return Ok(Some((scheme, crate::mfg_unlock::x86::read_at(&target)?)));
    }
    if policy.parameter_profile == crate::mfg_unlock::PROFILE {
        return Ok(Some((scheme, crate::mfg_unlock::read_at(&target)?)));
    }
    let bytes = crate::core::read_config(&ini)?;
    let mut values = if policy.parameter_profile == crate::encore::PROFILE
        && record
            .as_ref()
            .is_some_and(|r| r.backend == crate::transfusion::BACKEND)
    {
        crate::encore::read(&crate::encore::migrate(&bytes, &Values::new())?)?
    } else if policy.parameter_profile == crate::encore::PROFILE {
        let version = record.as_ref().and_then(|r| {
            r.upstream_version
                .as_deref()
                .or(r.payload_version.as_deref())
        });
        crate::encore::read_for_version(&bytes, version)?
    } else {
        read_values(&bytes, &policy.parameter_profile)?
    };
    if policy.parameter_profile == crate::rtxmfg::PROFILE {
        values.extend(crate::rtxmfg_settings::read_ui_at(&target)?);
    }
    if Context::new(&scheme, &policy, exe).delta {
        let (text, _) = crate::diagnostics::decode_ini(&bytes)?;
        if let Some(n) =
            crate::diagnostics::ini_value(&text, "Compatibility", "DeltaForceGeneratedFrames")?
            && matches!(n.as_str(), "0" | "1" | "2" | "3")
        {
            let enabled = crate::diagnostics::ini_value(
                &text,
                "Compatibility",
                "DeltaForcePrivateStreamline",
            )?
            .as_deref()
                == Some("1");
            // A manual test INI may request fewer frames than its generic cap.
            let cap: u32 = values
                .get("max_generated_frames")
                .and_then(|s| s.parse().ok())
                .unwrap_or(3);
            let count: u32 = n.parse()?;
            let effective = if count > 1 && !enabled {
                1
            } else if cap > 0 {
                count.min(cap)
            } else {
                count
            };
            values.insert("max_generated_frames".into(), effective.to_string());
        }
    }
    Ok(Some((scheme, values)))
}
