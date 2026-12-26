//! MFG Unlock (RenoDX, standalone). It does not use dashdogy's JSON, ASI or ReShade.ini.
use crate::{
    core::{self, DeploymentTarget},
    diagnostics::{decode_ini, edit_ini, ini_value},
    presets::{self, Parameter, Values},
};
use anyhow::{Context, Result, ensure};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

pub mod x86;
pub const SCHEME: &str = "mfg-unlock-renodx";
pub const VERSION: &str = "2.1.1";
pub const PROFILE: &str = "mfg_unlock_ini";
pub const BACKEND: &str = "mfg_unlock";
pub const SOURCE: &str = "https://github.com/mavismmg/MFGAdaUnlock-RenoDx";
pub const CONFIG: &str = "MFGAdaUnlock.ini";
pub const CORE: &str = "MFGUnlock-Core.ini";
pub const NOTICES: &str = "MFGUnlock-NOTICES.txt";
// The release lists the first four, the 2.0.0 panel also accepts d3d12.
// d3d11 is an experimental host, verified with a separate D3D11 device.
pub const PROXIES: [&str; 6] = [
    "dxgi.dll",
    "version.dll",
    "winmm.dll",
    "dinput8.dll",
    "d3d12.dll",
    "d3d11.dll",
];
pub fn direct3d_entry(name: &str) -> bool {
    matches!(name, "d3d11.dll" | "d3d12.dll")
}
pub const PROTECTED_WARNING: &str =
    "检测到反作弊。使用补丁可能导致游戏退出或账号被封禁，请谨慎选择。";
pub const DIRECT3D_WARNING: &str =
    "请选择与游戏一致的 DirectX 版本。此选项不会切换游戏的渲染模式。";
pub const HELP: &str = "Ctrl+Home 打开菜单，Shift+F10 显示帧率。DX12 首选 dxgi.dll，Vulkan 选 version.dll 或 winmm.dll。";
pub const PRIVATE: &str = "MFGUnlock-Streamline";
pub const RENAMED: &str = "补丁入口已被重命名";
const SECTION: &str = "RenoDX.MFGUnlock";
const SESSION: &str = "MFGAdaUnlock.session";
const STARTING: &str = "MFGAdaUnlock.starting";
const SAFE_MODE: &str = "MFGAdaUnlock.safe-mode";
pub(crate) const MARKERS: [&str; 3] = [SESSION, STARTING, SAFE_MODE];
pub const LOGS: &[&str] = &[
    "MFGUnlock-Core.log",
    "MFGUnlock-Core.log.prev",
    "MFGAdaUnlock-XeMFG.log",
    "MFGAdaUnlock-XeMFG-compatibility.json",
    "MFGAdaUnlock-hang.txt",
    "MFGAdaUnlock-crash.txt",
];

pub fn supported(version: &str) -> bool {
    matches!(version, "2.0.0" | VERSION)
}
pub fn supports_field(key: &str, version: &str) -> bool {
    match key {
        "ada_scene_fg" | "ada_scene_force" | "ada_jitter" => version == VERSION,
        _ => supported(version),
    }
}
pub fn is_backend(backend: &str) -> bool {
    matches!(backend, BACKEND | x86::BACKEND)
}
pub fn is_profile(profile: &str) -> bool {
    matches!(profile, PROFILE | x86::PROFILE)
}
pub fn parameters() -> Vec<Parameter> {
    let field = |key, section, ini_key, label, default, choices| Parameter {
        key,
        section,
        ini_key,
        label,
        default,
        choices,
    };
    let toggle = || vec![("0", "关闭"), ("1", "开启")];
    let multipliers = || {
        vec![
            ("2", "2X"),
            ("3", "3X"),
            ("4", "4X"),
            ("5", "5X"),
            ("6", "6X"),
        ]
    };
    let mut force = multipliers();
    force.insert(0, ("0", "跟随游戏"));
    let mut cap = multipliers();
    cap.insert(0, ("0", "自动"));
    let rates = |default| {
        vec![
            ("0", default),
            ("60", "60"),
            ("90", "90"),
            ("100", "100"),
            ("120", "120"),
            ("138", "138"),
            ("144", "144"),
            ("165", "165"),
            ("180", "180"),
            ("200", "200"),
            ("240", "240"),
            ("300", "300"),
            ("360", "360"),
        ]
    };
    vec![
        field(
            "ada_method",
            "Backend",
            "Selected",
            "帧生成引擎",
            "DLSSG",
            vec![
                ("DLSSG", "NVIDIA DLSS-G"),
                ("Xmx", "XeMFG DLSS-G"),
                ("XeMFG", "XeMFG (CUDA)"),
            ],
        ),
        field(
            "ada_force",
            SECTION,
            "ForceMultiplier",
            "固定倍率",
            "0",
            force,
        ),
        field(
            "ada_xe_factor",
            "XeFG",
            "Multiplier",
            "XeMFG 倍率",
            "4",
            multipliers(),
        ),
        field(
            "ada_dynamic",
            SECTION,
            "DynamicMFG",
            "动态帧生成",
            "0",
            toggle(),
        ),
        field(
            "ada_max",
            SECTION,
            "DynamicMaxMultiplier",
            "倍率上限",
            "0",
            cap,
        ),
        field(
            "ada_target",
            SECTION,
            "DynamicTargetFPS",
            "目标帧率",
            "0",
            rates("自动"),
        ),
        field(
            "ada_cap",
            SECTION,
            "ReflexSourceFpsCap",
            "输出帧率上限",
            "0",
            rates("关闭"),
        ),
        field(
            "ada_add_fg",
            "DLSSG",
            "AddFrameGeneration",
            "补充帧生成（实验性）",
            "0",
            toggle(),
        ),
        field(
            "ada_sr",
            "SceneFeed",
            "Dlss",
            "为没有 DLSS 的游戏添加超分辨率",
            "1",
            toggle(),
        ),
        field(
            "ada_sr_mode",
            "SceneFeed",
            "DlssMode",
            "超分辨率模式",
            "performance",
            vec![
                ("dlaa", "DLAA"),
                ("quality", "质量"),
                ("balanced", "平衡"),
                ("performance", "性能"),
                ("ultra_performance", "超高性能"),
            ],
        ),
        field(
            "ada_scene_fg",
            "SceneFeed",
            "FrameGeneration",
            "生成中间帧",
            "1",
            toggle(),
        ),
        field(
            "ada_scene_force",
            "SceneFeed",
            "Force",
            "未启用原生 DLSS 时估算深度和运动（需重启）",
            "0",
            toggle(),
        ),
        field(
            "ada_jitter",
            "SceneFeed",
            "Jitter",
            "亚像素抖动（文字闪烁时关闭）",
            "1",
            toggle(),
        ),
        field("ada_nr", "DLSS5", "Enabled", "DLSS 神经渲染", "0", toggle()),
        field(
            "ada_nr_scale",
            "DLSS5",
            "Scale",
            "神经渲染分辨率",
            "100",
            vec![("100", "100%"), ("75", "75%"), ("50", "50%"), ("25", "25%")],
        ),
        field(
            "ada_runtime",
            SECTION,
            "RuntimeSelectionMode",
            "运行库来源",
            "0",
            vec![("0", "跟随游戏"), ("1", "优先本地"), ("2", "NVIDIA OTA")],
        ),
        field(
            "ada_dlss",
            SECTION,
            "DlssSuperResolutionPreset",
            "超分辨率预设",
            "0",
            vec![
                ("0", "跟随游戏"),
                ("10", "J"),
                ("11", "K"),
                ("12", "L"),
                ("13", "M"),
            ],
        ),
        field(
            "ada_rr",
            SECTION,
            "DlssRayReconstructionPreset",
            "光线重建预设",
            "0",
            vec![("0", "跟随游戏"), ("4", "D"), ("5", "E"), ("6", "F")],
        ),
        field(
            "ada_fg",
            SECTION,
            "DlssFrameGenerationPreset",
            "帧生成预设",
            "0",
            vec![("0", "跟随游戏"), ("1", "A"), ("2", "B"), ("3", "C")],
        ),
        field(
            "ada_hdr",
            SECTION,
            "HDRCompatibilityMode",
            "HDR 兼容模式",
            "0",
            vec![
                ("0", "原生"),
                ("1", "界面合成"),
                ("2", "自动保护与界面合成"),
            ],
        ),
        field(
            "ada_overlay",
            "Overlay",
            "PerfOverlay",
            "性能监测 (Shift+F10)",
            "0",
            toggle(),
        ),
        field(
            "ada_language",
            "Panel",
            "Language",
            "菜单语言",
            "auto",
            vec![
                ("auto", "自动"),
                ("zh-CN", "简体中文"),
                ("en", "English"),
                ("ja", "日本語"),
                ("ko", "한국어"),
                ("ru", "Русский"),
                ("fr", "Français"),
                ("es", "Español"),
                ("pt-BR", "Português"),
                ("uk", "Українська"),
            ],
        ),
    ]
}

pub fn enabled(key: &str, values: &Values) -> bool {
    let method = values.get("ada_method").map_or("DLSSG", String::as_str);
    let cuda = method == "XeMFG";
    let on = |key: &str| values.get(key).is_some_and(|v| v == "1");
    let dynamic = method == "DLSSG" && on("ada_dynamic");
    match key {
        "ada_force" => !cuda && !dynamic,
        "ada_xe_factor" => cuda,
        "ada_dynamic" | "ada_fg" => method == "DLSSG",
        "ada_target" | "ada_max" => dynamic,
        "ada_cap" => !cuda && !dynamic,
        "ada_sr" | "ada_scene_fg" => on("ada_add_fg") && !cuda,
        "ada_scene_force" => on("ada_add_fg"),
        "ada_jitter" | "ada_sr_mode" => enabled("ada_sr", values) && on("ada_sr"),
        "ada_nr_scale" => on("ada_nr"),
        _ => true,
    }
}

fn read_ini(bytes: &[u8], core_ini: bool) -> Result<Values> {
    let (text, _) = decode_ini(bytes)?;
    let mut out = Values::new();
    for param in parameters()
        .into_iter()
        .filter(|p| (p.section == SECTION) == core_ini)
    {
        let Some(mut value) = ini_value(&text, param.section, param.ini_key)? else {
            continue;
        };
        if param.key == "ada_method"
            && value.eq_ignore_ascii_case("DLSSG")
            && ini_value(&text, "DLSSG", "XmxGenerator")?.as_deref() == Some("1")
        {
            value = "Xmx".into();
        }
        // ReShade may serialize controls as floats, e.g. ForceMultiplier=4.000000.
        if let Some((whole, fraction)) = value.split_once('.')
            && !fraction.is_empty()
            && fraction.bytes().all(|b| b == b'0')
        {
            value = whole.to_owned();
        }
        if let Some(&(id, _)) = param
            .choices
            .iter()
            .find(|(id, _)| value.eq_ignore_ascii_case(id))
        {
            out.insert(param.key.into(), id.into());
        }
    }
    Ok(out)
}

pub fn read(bytes: &[u8]) -> Result<Values> {
    let mut v = presets::defaults(PROFILE, &Values::new());
    v.extend(read_ini(bytes, false)?);
    Ok(v)
}

pub fn read_at(target: &DeploymentTarget) -> Result<Values> {
    let mut v = values_at(&target.directory)?;
    if let Some(record) = core::record(&target.directory)?
        && let Some(version) = record.upstream_version.or(record.payload_version)
    {
        v.retain(|key, _| supports_field(key, &version));
    }
    Ok(v)
}
fn values_at(dir: &Path) -> Result<Values> {
    let mut v = read(&core::read_config(&dir.join(CONFIG))?)?;
    v.extend(read_ini(&core::read_config(&dir.join(CORE))?, true)?);
    Ok(v)
}

// A full editor snapshot can include the defaults of a newer client.
// Never materialize those keys in the legacy mod's INI. A changed, unsupported
// setting must instead be explained to the player.
pub(crate) fn configure_for_version(
    bytes: &[u8],
    values: &Values,
    core_ini: bool,
    version: Option<&str>,
) -> Result<Vec<u8>> {
    if version != Some("2.0.0") {
        return configure(bytes, values, core_ini);
    }
    let mut compatible = values.clone();
    for p in parameters()
        .into_iter()
        .filter(|p| !supports_field(p.key, "2.0.0"))
    {
        if let Some(v) = compatible.remove(p.key) {
            ensure!(v == p.default, "此版本不支持分享参数：{}", p.key);
        }
    }
    configure(bytes, &compatible, core_ini)
}

pub fn configure(bytes: &[u8], values: &Values, core_ini: bool) -> Result<Vec<u8>> {
    presets::validate(PROFILE, values)?;
    let mut out = bytes.to_vec();
    for param in parameters()
        .into_iter()
        .filter(|p| (p.section == SECTION) == core_ini)
    {
        let Some(value) = values.get(param.key) else {
            continue;
        };
        let mut raw = value.as_str();
        if param.key == "ada_method" {
            out = edit_ini(
                &out,
                "DLSSG",
                "XmxGenerator",
                if raw == "Xmx" { "1" } else { "0" },
            )?;
            if raw == "Xmx" {
                raw = "DLSSG";
            }
        }
        out = edit_ini(&out, param.section, param.ini_key, raw)?;
    }
    ensure!(out.len() as u64 <= core::CONFIG_LIMIT, "配置文件过大");
    Ok(out)
}

// The standalone otherwise learns this on the first launch, after Miles
// has already enumerated Streamline features. Only seed a new template.
pub(crate) fn miles_core(config: &[u8], core_ini: &[u8]) -> Result<Vec<u8>> {
    let (backend, _) = decode_ini(config)?;
    let (settings, _) = decode_ini(core_ini)?;
    if ini_value(&settings, "MFGUNLOCK", "EarlyLoad")?.is_some()
        || ini_value(&backend, "DLSSG", "AutoEarlyLoad")?.is_some_and(|v| v != "1")
        || ini_value(&backend, "Backend", "Selected")?.as_deref() != Some("DLSSG")
    {
        return Ok(core_ini.to_vec());
    }
    edit_ini(core_ini, "MFGUNLOCK", "EarlyLoad", "1")
}

pub(crate) fn validate_template(name: &str, bytes: &[u8], version: &str, x32: bool) -> Result<()> {
    let name = if x32 {
        name.strip_prefix("MFGUnlock-Helper64/")
            .context("Missing helper directory")?
    } else {
        name
    };
    if name == NOTICES {
        ensure!(
            !std::str::from_utf8(bytes)?.trim().is_empty(),
            "Empty MFG Unlock notices"
        );
        return Ok(());
    }
    ensure!(matches!(name, CONFIG | CORE), "Unexpected MFG Unlock file");
    let core_ini = name == CORE;
    let values = read_ini(bytes, core_ini)?;
    let fields = if x32 { x86::parameters() } else { parameters() };
    for p in fields
        .into_iter()
        .filter(|p| (p.section == SECTION) == core_ini && supports_field(p.key, version))
    {
        ensure!(
            values.get(p.key).is_some_and(|v| v == p.default),
            "MFG Unlock template: {}",
            p.ini_key
        );
    }
    Ok(())
}

pub fn preflight(target: &DeploymentTarget, fresh: bool, entries: &[String]) -> Result<()> {
    ensure!(!target.is_custom(), "MFG Unlock 需要安装在游戏主程序旁");
    ensure!(
        entries.len() == 1 && PROXIES.contains(&entries[0].as_str()),
        "MFG Unlock 每次只能选择一个独立入口"
    );
    // Anti-cheat is reported in the UI. An incomplete inventory is a
    // separate condition: we cannot assume missing files are safe to add.
    if direct3d_entry(&entries[0]) {
        ensure!(
            !crate::scanner::inspect_for_installation(&target.game_exe).limited,
            "游戏目录检测未完成，请刷新后重试。"
        );
    }
    for &name in &[
        "ReShade64.dll",
        "ReShade64.asi",
        "renodx-mfgunlock.addon64",
        "MFGUnlocker.asi",
        "MFGUnlocker.dll",
        "OptiScaler.asi",
        "rtx-encore.asi",
    ] {
        ensure!(
            !core::no_links(&target.directory.join(name))?.try_exists()?,
            "已有 {name}，请先移除冲突的插件"
        );
    }
    if fresh {
        for name in LOGS.iter().copied().chain(MARKERS).chain(["ReShade.ini"]) {
            ensure!(
                !core::no_links(&target.directory.join(name))?.try_exists()?,
                "已有 {name}，未覆盖；请先清理旧版或移除冲突 MOD"
            );
        }
    }
    Ok(())
}

// A first run on Windows can leave an otherwise stock ReShade.ini at shutdown.
// Setup has already proved the file absent. Only retire the exact observed
// factory template, allowing the user-specific temporary cache path to vary.
fn generated_reshade(bytes: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    let mut paths = text
        .lines()
        .filter_map(|l| l.strip_prefix("IntermediateCachePath="));
    if !paths.next().is_some_and(|p| p.ends_with(r"\ReShade")) || paths.next().is_some() {
        return false;
    }
    let normalized = text
        .lines()
        .filter(|l| !l.starts_with("IntermediateCachePath="))
        .collect::<Vec<_>>()
        .join("\n");
    core::hash(normalized.as_bytes())
        == "a822fd0153e0b6d1480dab9c5a64cefdbf4a663effba6d81c343c43fc0adfdef"
}

// Unity may leave a v2 session marker even after a normal quit. Match the
// formats written by support_files.hpp and start_guard.hpp, never a wildcard.
fn generated_marker(name: &str, bytes: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    let decimal =
        |part: &str| part.bytes().all(|b| b.is_ascii_digit()) && part.parse::<u32>().is_ok();
    match name {
        SAFE_MODE => decimal(text),
        STARTING => decimal(text) && text != "0",
        SESSION => {
            let mut parts = text.split(' ');
            parts.next().is_some_and(|p| decimal(p) && p != "0")
                && parts.next().is_some_and(decimal)
                && matches!(parts.next(), Some("0" | "1"))
                && parts.next().is_some_and(|p| {
                    p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u64>().is_ok()
                })
                && parts.next().is_none()
        }
        _ => false,
    }
}

// The observed decimal suffixes vary in length. Leave short revision numbers,
// calendar backups, overflow, other entries and additional extensions alone.
fn numbered_candidates(dir: &Path, proxy: &str) -> Result<Vec<PathBuf>> {
    let mut candidates = Vec::new();
    for item in fs::read_dir(dir)? {
        let item = item?;
        let name = item.file_name();
        let Some((entry, suffix)) = name.to_str().and_then(|s| s.rsplit_once('.')) else {
            continue;
        };
        if !entry.eq_ignore_ascii_case(proxy)
            || !(7..=10).contains(&suffix.len())
            || !suffix.bytes().all(|b| b.is_ascii_digit())
            || suffix.parse::<u32>().is_err()
            || (suffix.len() == 8
                && (suffix.starts_with("19") || suffix.starts_with("20"))
                && chrono::NaiveDate::parse_from_str(suffix, "%Y%m%d").is_ok())
        {
            continue;
        }
        candidates.push(item.path());
    }
    Ok(candidates)
}

/// A moved DLL is only eligible for cleanup, never reactivation. Require a
/// single candidate, the recorded hashes and a match to this installation.
fn verified_entry(
    dir: &Path,
    record: &core::Record,
    candidates: &[PathBuf],
) -> Result<Option<PathBuf>> {
    let [path] = candidates else {
        return Ok(None);
    };
    let Some(expected) = record.hashes.get(&record.proxy) else {
        return Ok(None);
    };
    let notice = core::no_links(&dir.join(NOTICES))?;
    let notice_meta = match fs::symlink_metadata(&notice) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    if !notice_meta.is_file()
        || notice_meta.len() > core::CONFIG_LIMIT
        || record.hashes.get(NOTICES) != Some(&core::digest(&notice)?)
    {
        return Ok(None);
    }
    let meta = fs::symlink_metadata(path)?;
    if core::is_link(&meta) || !meta.is_file() || meta.len() > 128 * 1024 * 1024 {
        return Ok(None);
    }
    // Windows can retain an earlier creation time when the same name is
    // installed again. Both files are freshly written by this transaction,
    // notice first, DLL last. Renaming leaves their write times intact.
    let (Ok(installed), Ok(written)) = (notice_meta.modified(), meta.modified()) else {
        return Ok(None);
    };
    if !written
        .duration_since(installed)
        .is_ok_and(|d| d.as_secs() < 60)
        || meta.created().is_ok_and(|created| {
            created
                .duration_since(installed)
                .is_ok_and(|d| d.as_secs() >= 60)
        })
    {
        return Ok(None);
    }
    let path = core::no_links(path)?;
    Ok((core::digest(&path)? == *expected).then_some(path))
}

pub(crate) fn numbered_entry(dir: &Path, record: &core::Record) -> Result<Option<PathBuf>> {
    if record.backend != BACKEND || core::no_links(&dir.join(&record.proxy))?.try_exists()? {
        return Ok(None);
    }
    verified_entry(dir, record, &numbered_candidates(dir, &record.proxy)?)
}

/// Only retire verified side effects of this game's recorded installation.
// Concurrent helper processes (e.g. crs-video.exe) use a numbered log.
// Keep unrecognized files even when their names match.
pub(crate) fn secondary_logs(dir: &Path) -> Result<Vec<(PathBuf, String)>> {
    let mut logs = Vec::new();
    for index in 1..=9 {
        let path = dir.join(format!("MFGUnlock-Core.log{index}"));
        if let Ok(meta) = fs::symlink_metadata(&path)
            && meta.is_file()
            && !core::is_link(&meta)
            && let Ok(bytes) = core::read_config(&core::no_links(&path)?)
        {
            let text = String::from_utf8_lossy(&bytes[..bytes.len().min(16384)]);
            if text.lines().next().is_some_and(|line| {
                let line = line.to_ascii_lowercase();
                line.contains("initializing crosire's reshade version ")
                    && PROXIES
                        .iter()
                        .any(|name| line.contains(&format!("\\{name}' into ")))
            }) && text.contains("MFG Unlock core:")
            {
                logs.push((path, core::hash(&bytes)));
            }
        }
    }
    Ok(logs)
}

pub(crate) fn generated_files(
    dir: &Path,
    record: &core::Record,
    targets: &mut BTreeMap<PathBuf, String>,
    kept: &mut BTreeSet<PathBuf>,
) -> Result<()> {
    let sha = record.hashes.get(&record.proxy).context("入口记录不完整")?;
    generated_settings(dir, targets)?;
    // The panel can rename this standalone. Check only its supported names
    // and transaction suffixes, and only the exact recorded DLL.
    collect_renamed(dir, record, targets, kept, sha)
}
fn generated_settings(dir: &Path, targets: &mut BTreeMap<PathBuf, String>) -> Result<()> {
    targets.extend(secondary_logs(dir)?);
    for name in MARKERS {
        let path = core::no_links(&dir.join(name))?;
        if path.is_file()
            && path.metadata()?.len() <= 64
            && let Ok(bytes) = core::read_config(&path)
            && generated_marker(name, &bytes)
        {
            targets.insert(path, core::hash(&bytes));
        }
    }
    let reshade = core::no_links(&dir.join("ReShade.ini"))?;
    if reshade.is_file()
        && !dir.join("ReShade64.dll").exists()
        && !dir.join("ReShade64.asi").exists()
        && let Ok(bytes) = core::read_config(&reshade)
        && generated_reshade(&bytes)
    {
        targets.insert(reshade, core::hash(&bytes));
    }
    Ok(())
}
fn collect_renamed(
    dir: &Path,
    record: &core::Record,
    targets: &mut BTreeMap<PathBuf, String>,
    kept: &mut BTreeSet<PathBuf>,
    sha: &String,
) -> Result<()> {
    let original = core::no_links(&dir.join(&record.proxy))?;
    let moved = !original.try_exists()?;
    let mut check_panel_rename = moved;
    if moved {
        let candidates = numbered_candidates(dir, &record.proxy)?;
        check_panel_rename = candidates.is_empty();
        if let Some(path) = verified_entry(dir, record, &candidates)? {
            targets.insert(path, sha.clone());
        } else {
            kept.extend(candidates);
        }
    }
    for entry in PROXIES {
        for suffix in ["", ".mfgunlock-old", ".mfgunlock-removed", ".mfgunlock-tmp"] {
            // Another copy can be byte-identical. Only consider a panel rename
            // if both the original name and numbered candidates are absent.
            if suffix.is_empty() && !check_panel_rename {
                continue;
            }
            let path = core::no_links(&dir.join(format!("{entry}{suffix}")))?;
            if path.is_file() && core::digest(&path)? == *sha {
                targets.insert(path, sha.clone());
            }
        }
    }
    Ok(())
}
