//! The 32-bit DXVK entry and the nested 64-bit host are a single managed set.
//! The manager never executes the helper or loads either architecture itself.
use super::*;
use crate::runtime_files::renodx;

pub const SCHEME: &str = "mfg-unlock-renodx-x86";
pub const PROFILE: &str = "mfg_unlock32_ini";
pub const BACKEND: &str = "mfg_unlock32";
pub use super::VERSION;
pub const PROXIES: [&str; 2] = ["d3d9.dll", "d3d11.dll"];
pub const HELPER: &str = "MFGUnlock-Helper64";
pub const CONFIG: &str = "MFGUnlock-Helper64/MFGAdaUnlock.ini";
pub const CORE: &str = "MFGUnlock-Helper64/MFGUnlock-Core.ini";
pub const NOTICES: &str = "MFGUnlock-Helper64/MFGUnlock-NOTICES.txt";
pub const HELP: &str = "仅供无反作弊的 32 位游戏。按游戏选择 DX9 或 DX11，自动配齐 DXVK 和独立运行库。Ctrl+Home 打开菜单。";
pub const LOG: &str = "MFGUnlock32.log";
pub const BLOCKED: &str = "32 位版不支持带反作弊的游戏，已停止安装。";

// Verified 2.1.1 and DXVK 3.2.1 x32 inputs. An index cannot nominate a
// different executable, even if it changes its own ZIP and file hashes.
pub(crate) const BINARIES: [(&str, &str); 6] = [
    (
        "MFGUnlock-Helper64/MFGUnlockHelper64.exe",
        "11164ead25432beac9449ab84245af3fe3e0083e136ef9b65a9361a486510a46",
    ),
    (
        "MFGUnlock-Helper64/winmm.dll",
        "ccb82a5beda605ff91fe00959bfb6b622e6dc68cb5563ceb2579da8a5cfae244",
    ),
    (
        "d3d11.dll",
        "8077dc6d57aafa3f98a41022b50a65f6ae7d1355bcb88ce717315482d82a0995",
    ),
    (
        "d3d9.dll",
        "c9a7752dfffd01ed83b5a480367b8403a1c3b3d13dbd5490554ecb5a8b8567ec",
    ),
    (
        "dxgi.dll",
        "ee4864310959ae480c2b3a21c3436c2be396e7767b2bff7317d83f3a1e4eaecb",
    ),
    (
        "vulkan-1.dll",
        "78dc94e006f447ac61061e93b3a05785d5a0dfb06a3653ede06cbb701b5c14c6",
    ),
];

pub(crate) fn matches_binary(name: &str, digest: &str) -> bool {
    BINARIES.contains(&(name, digest))
}

pub(crate) fn for_entry(name: &str, entry: &str) -> bool {
    match name {
        "d3d9.dll" => entry == "d3d9.dll",
        "d3d11.dll" | "dxgi.dll" => entry == "d3d11.dll",
        _ => true,
    }
}

pub(crate) fn deployment_names(entries: &[String], version: Option<&str>) -> Result<Vec<String>> {
    ensure!(
        entries.len() == 1 && PROXIES.contains(&entries[0].as_str()),
        "请选择 DX9 或 DX11"
    );
    ensure!(
        version.is_none_or(|v| v == VERSION),
        "MFG Unlock 版本不匹配"
    );
    let mut names: Vec<_> = BINARIES
        .iter()
        .map(|(name, _)| *name)
        .filter(|name| for_entry(name, &entries[0]))
        .chain([CONFIG, CORE, NOTICES])
        .map(str::to_owned)
        .collect();
    names.extend(renodx::helper_assets()?.into_keys());
    Ok(names)
}

pub(crate) fn verify_hashes(hashes: &BTreeMap<String, String>, entry: &str) -> Result<()> {
    for (name, expected) in BINARIES {
        if for_entry(name, entry) {
            ensure!(
                hashes.get(name).is_some_and(|h| h == expected),
                "MFG Unlock 32-bit: {name}"
            );
        }
    }
    for (name, file) in renodx::helper_assets()? {
        ensure!(
            hashes.get(&name) == Some(&file.sha256),
            "MFG Unlock 32-bit: {name}"
        );
    }
    Ok(())
}

pub(crate) fn preflight(target: &DeploymentTarget, installed: Option<&core::Record>) -> Result<()> {
    ensure!(!target.is_custom(), "MFG Unlock 需要安装在游戏主程序旁");
    let evidence = crate::scanner::inspect_for_installation(&target.game_exe);
    ensure!(!evidence.anti_cheat, "{BLOCKED}");
    ensure!(!evidence.limited, "游戏目录检测未完成，请刷新后重试。");
    if let Some(receipt) = installed {
        ensure!(
            receipt.backend == BACKEND,
            "请先卸载当前方案，再安装所选方案"
        );
        target.validate_record(receipt)?;
    }
    for name in [
        "d3d9.dll",
        "d3d11.dll",
        "dxgi.dll",
        "vulkan-1.dll",
        HELPER,
        LOG,
    ] {
        let path = core::no_links(&target.directory.join(name))?;
        if installed.is_some_and(|r| matches!(name, HELPER | LOG) || r.hashes.contains_key(name)) {
            continue;
        }
        ensure!(
            !path.try_exists()?,
            "已有其他文件占用 DLL 入口，请先处理冲突：{name}"
        );
    }
    Ok(())
}

pub fn parameters() -> Vec<Parameter> {
    let mut fields = super::parameters();
    // DXVK supplies a full-resolution image. The helper must keep its frame
    // pipeline open even when the user chooses DLAA without generated frames.
    fields.retain(|p| {
        !matches!(
            p.key,
            "ada_scene_force" | "ada_nr" | "ada_nr_scale" | "ada_rr"
        )
    });
    for p in &mut fields {
        match p.key {
            "ada_add_fg" => {
                p.default = "1";
                p.choices = vec![("1", "开启")];
            }
            "ada_sr_mode" => {
                p.default = "dlaa";
                p.choices = vec![("dlaa", "DLAA")];
            }
            "ada_sr" => p.label = "DLAA 抗锯齿",
            _ => {}
        }
    }
    fields
}

pub(crate) fn configure(bytes: &[u8], values: &Values, is_core: bool) -> Result<Vec<u8>> {
    presets::validate(PROFILE, values)?;
    if is_core {
        return super::configure(bytes, values, true);
    }
    let mut values = values.clone();
    values.insert("ada_add_fg".into(), "1".into());
    values.insert("ada_sr_mode".into(), "dlaa".into());
    super::configure(bytes, &values, false)
}

pub fn read_at(target: &DeploymentTarget) -> Result<Values> {
    Ok(filter_values(super::values_at(
        &target.directory.join(HELPER),
    )?))
}
pub(crate) fn filter_values(mut v: Values) -> Values {
    let fields = parameters();
    v.retain(|key, value| {
        fields
            .iter()
            .any(|p| p.key == key && p.choices.iter().any(|c| c.0 == value))
    });
    let mut values = presets::defaults(PROFILE, &Values::new());
    values.extend(v);
    values
}

pub(crate) fn cleanup(
    dir: &Path,
    record: &core::Record,
    targets: &mut BTreeMap<PathBuf, String>,
    kept: &mut BTreeSet<PathBuf>,
    dirs: &mut BTreeSet<PathBuf>,
) -> Result<()> {
    let helper = core::no_links(&dir.join(HELPER))?;
    dirs.insert(helper.join(PRIVATE));
    dirs.insert(helper.clone());
    for (name, expected) in &record.hashes {
        if name == CONFIG || name == CORE {
            continue;
        }
        let path = core::no_links(&dir.join(name))?;
        if path.is_file() && core::digest(&path)? == *expected {
            targets.insert(path, expected.clone());
        } else if path.try_exists()? {
            kept.insert(path);
        }
    }
    for path in [dir.join(LOG), dir.join(CORE)]
        .into_iter()
        .chain(LOGS.iter().map(|n| helper.join(n)))
    {
        let path = core::no_links(&path)?;
        if path.is_file() {
            targets.insert(path.clone(), core::digest(&path)?);
        }
    }
    if helper.is_dir() {
        super::generated_settings(&helper, targets)?;
    }
    Ok(())
}
