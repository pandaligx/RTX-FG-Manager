//! Companion files for the MFG ASI in a game without an existing OptiScaler host.
use crate::{cloud, core, diagnostics};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::Path,
    sync::OnceLock,
};

pub const JOURNAL: &str = "mfg-nightly-install.json";
const CONFIG: &str = "OptiScaler.ini";
pub const DEFAULT_HOST: &str = "dxgi.dll";
pub const EXISTING_ONLY: &str = "existing";
pub const HOST_ENTRIES: [&str; 8] = crate::optiscaler_nr::ENTRIES;
pub fn host_entry(name: &str) -> Option<&'static str> {
    HOST_ENTRIES.into_iter().find(|entry| name == *entry)
}
fn legacy_host() -> String {
    DEFAULT_HOST.into()
}

pub fn package() -> &'static cloud::Package {
    static PACKAGE: OnceLock<cloud::Package> = OnceLock::new();
    PACKAGE.get_or_init(|| {
        serde_json::from_str(include_str!("../assets/mfg-optiscaler-nightly.json"))
            .expect("reviewed nightly manifest")
    })
}

/// 1.8.2 already carries the bilingual DLL in its own signed-input package.
/// The three legacy hosts report the same Windows file version but use different
/// plugin ABIs and fixes. Never substitute the closest version.
pub(crate) fn menu_package(version: Option<&str>) -> Option<&'static cloud::Package> {
    static V173: OnceLock<cloud::Package> = OnceLock::new();
    static V180: OnceLock<cloud::Package> = OnceLock::new();
    static V181: OnceLock<cloud::Package> = OnceLock::new();
    let (slot, manifest) = match version? {
        "1.7.3" => (&V173, include_str!("../assets/mfg-optiscaler-menu.json")),
        "1.8.0" => (
            &V180,
            include_str!("../assets/mfg-optiscaler-menu-180.json"),
        ),
        "1.8.1" => (
            &V181,
            include_str!("../assets/mfg-optiscaler-menu-181.json"),
        ),
        _ => return None,
    };
    Some(
        slot.get_or_init(|| {
            serde_json::from_str(manifest).expect("reviewed bilingual host manifest")
        }),
    )
}

pub(crate) fn matches(scheme: &str, version: Option<&str>, entry: &str) -> bool {
    scheme == package().scheme_id
        && entry == crate::mfg_plugin::ENTRY
        && crate::rtxmfg::single_entry(version)
}

/// Resolve SR independently from the frame generator. A game can ship only
/// the Streamline plugin, or only the NGX model. Never infer one from the other.
#[derive(Clone, Copy, Default)]
pub struct HostPlan {
    pub(crate) managed: bool,
    pub(crate) model: bool,
    pub(crate) plugin: bool,
}
impl From<bool> for HostPlan {
    // Target-free package previews and offline tests prepare the full set.
    // Each game is checked again just before staging.
    fn from(managed: bool) -> Self {
        Self {
            managed,
            model: managed,
            plugin: managed,
        }
    }
}
impl HostPlan {
    pub fn for_targets(
        scheme: &str,
        version: &str,
        entries: &[String],
        targets: &[core::DeploymentTarget],
    ) -> Result<Self> {
        let mut plan = Self {
            managed: targets.iter().any(|t| t.mfg_host_entry != EXISTING_ONLY),
            ..Self::default()
        };
        if scheme == crate::rtxmfg_upgrade::SCHEME
            && entries == [crate::mfg_plugin::ENTRY]
            && crate::rtxmfg::scene_feed(Some(version))
        {
            for target in targets.iter().filter(|t| t.mfg_host_entry != EXISTING_ONLY) {
                let route = crate::rtxmfg::scene::Route::detect(target, Some(version))?;
                plan.model |= route.needs_model();
                plan.plugin |= route.needs_plugin();
            }
        }
        Ok(plan)
    }
}

pub(crate) fn take(
    files: &mut BTreeMap<String, Vec<u8>>,
    version: Option<&str>,
) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut out = BTreeMap::new();
    for file in &package().files {
        if let Some(bytes) = files.remove(&file.name) {
            ensure!(
                if crate::rtxmfg::scene_feed(version) && file.name == CONFIG {
                    core::hash(&bytes) == crate::rtxmfg::host_ini_hash(version)
                } else {
                    bytes.len() as u64 == file.bytes && core::hash(&bytes) == file.sha256
                },
                "OptiScaler nightly 文件校验失败：{}",
                file.name
            );
            out.insert(file.name.clone(), bytes);
        }
    }
    ensure!(
        out.is_empty() || out.len() == package().files.len(),
        "OptiScaler nightly 配套文件不完整"
    );
    Ok(out)
}

pub(crate) fn preflight(target: &core::DeploymentTarget) -> Result<()> {
    let dir = &target.directory;
    ensure!(
        target.game_exe.parent() == Some(dir.as_path()),
        "请在游戏主程序目录安装 OptiScaler"
    );
    ensure!(
        host_entry(target.mfg_host_entry).is_some(),
        "不支持的 OptiScaler 加载入口"
    );
    if core::no_links(&dir.join(CONFIG))?.try_exists()? {
        crate::mfg_plugin::validate_config(target)?;
    }
    for name in package()
        .files
        .iter()
        .map(|f| f.name.as_str())
        .filter(|name| *name != CONFIG)
        .chain([target.mfg_host_entry])
    {
        ensure!(
            !core::no_links(&dir.join(name))?.try_exists()?,
            "游戏已有 {name}；请选择空闲的加载入口或检查现有安装"
        );
    }
    ensure!(
        crate::mfg_plugin::find_host(target)?.is_none(),
        "游戏已有 OptiScaler 主文件，请刷新后重试"
    );
    Ok(())
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    schema: u8,
    exe: String,
    files: BTreeMap<String, String>,
    #[serde(default = "legacy_host")]
    host_entry: String,
    #[serde(default)]
    config_created: bool,
    #[serde(default)]
    prior_dirs: BTreeSet<String>,
    #[serde(default)]
    prior_log: bool,
    #[serde(default)]
    prior_rotated_logs: Option<BTreeSet<String>>,
}
const DIRS: [&str; 3] = [
    "OptiScaler/D3D12_OptiScaler",
    "OptiScaler/plugins",
    "OptiScaler",
];

fn rotated_log_names(dir: &Path) -> Result<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    for entry in fs::read_dir(dir)? {
        let name = entry?.file_name();
        if let Some(name) = name
            .to_str()
            .filter(|n| crate::optiscaler_nr::rotated_log(n))
        {
            names.insert(name.to_owned());
        }
    }
    Ok(names)
}

pub(crate) fn install_locked(
    target: &core::DeploymentTarget,
    mut files: BTreeMap<String, Vec<u8>>,
    host: &[u8],
    scene: Option<crate::rtxmfg::scene::Route>,
) -> Result<()> {
    preflight(target)?;
    let dir = &target.directory;
    if dir.join(CONFIG).try_exists()? {
        files.remove(CONFIG);
    } else if let Some(route) = scene {
        let bytes = files.get(CONFIG).context("缺少 OptiScaler.ini")?;
        files.insert(CONFIG.into(), route.configure(bytes)?);
    } else {
        let config = diagnostics::edit_ini(
            files.get(CONFIG).context("缺少 OptiScaler.ini")?,
            "FrameGen",
            "FGOutput",
            "DLSSG",
        )?;
        let evidence = crate::scanner::inspect_for_installation(&target.game_exe);
        let config = if evidence.frame_integration_paths.iter().any(|path| {
            path.file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case("sl.dlss_g.dll"))
        }) {
            diagnostics::edit_ini(&config, "FrameGen", "FGInput", "DLSSG")?
        } else {
            config
        };
        files.insert(CONFIG.into(), config);
    }
    let entry = target.mfg_host_entry;
    files.insert(entry.into(), host.to_vec());
    let journal = dir.join(core::OWN).join(JOURNAL);
    let mut record = Receipt {
        schema: 2,
        host_entry: entry.into(),
        config_created: false,
        prior_dirs: DIRS
            .into_iter()
            .filter(|name| dir.join(name).is_dir())
            .map(String::from)
            .collect(),
        prior_log: core::no_links(&dir.join("OptiScaler.log"))?.try_exists()?,
        exe: target.game_exe.to_string_lossy().into_owned(),
        prior_rotated_logs: Some(rotated_log_names(dir)?),
        files: files
            .iter()
            .map(|(k, v)| (k.clone(), core::hash(v)))
            .collect(),
    };
    core::write_new(&journal, &serde_json::to_vec(&record)?)?;
    for name in files
        .keys()
        .filter(|n| n.as_str() != entry)
        .map(String::as_str)
        .chain([entry])
    {
        let dst = core::no_links(&dir.join(name))?;
        let parent = dst.parent().context("无效 OptiScaler 目录")?;
        fs::create_dir_all(parent)?;
        core::no_links(parent)?;
        let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
        tmp.write_all(&files[name])?;
        tmp.as_file().sync_all()?;
        tmp.persist_noclobber(&dst)
            .with_context(|| format!("写入 {} 失败", dst.display()))?;
        if name == CONFIG {
            record.config_created = true;
            core::atomic_json(&journal, &record).context("记录 OptiScaler.ini 的归属失败")?;
        }
    }
    Ok(())
}

fn receipt(target: &core::DeploymentTarget) -> Result<Option<(std::path::PathBuf, Receipt)>> {
    let dir = &target.directory;
    let journal = core::no_links(&dir.join(core::OWN).join(JOURNAL))?;
    if !journal.try_exists()? {
        return Ok(None);
    }
    let r: Receipt = serde_json::from_value(core::read_json(&journal, 16384)?)?;
    ensure!(
        matches!(r.schema, 1 | 2)
            && target.matches_exe(&r.exe)
            && host_entry(&r.host_entry).is_some()
            && (r.schema != 1 || (r.host_entry == DEFAULT_HOST && r.files.contains_key(CONFIG)))
            && r.files.len() == package().files.len() + usize::from(r.files.contains_key(CONFIG))
            && r.files.contains_key(&r.host_entry)
            && r.files.iter().all(|(n, h)| core::valid_hash(h)
                && (n == &r.host_entry
                    || package()
                        .files
                        .iter()
                        .any(|f| f.name == *n && (n == CONFIG || f.sha256 == *h)))),
        "OptiScaler nightly 安装记录无效"
    );
    Ok(Some((journal, r)))
}

pub(crate) fn owns_host(target: &core::DeploymentTarget, name: &str, hash: &str) -> Result<bool> {
    Ok(receipt(target)?
        .is_some_and(|(_, r)| r.host_entry == name && r.files.get(name).is_some_and(|h| h == hash)))
}

pub(crate) fn owns_config(target: &core::DeploymentTarget) -> Result<bool> {
    Ok(receipt(target)?
        .is_some_and(|(_, r)| r.files.contains_key(CONFIG) && (r.schema == 1 || r.config_created)))
}

pub(crate) fn restore_locked(target: &core::DeploymentTarget) -> Result<()> {
    let Some((journal, r)) = receipt(target)? else {
        return Ok(());
    };
    let dir = &target.directory;
    for (name, hash) in &r.files {
        let path = core::no_links(&dir.join(name))?;
        if path.try_exists()?
            && path.is_file()
            && ((name == CONFIG && (r.schema == 1 || r.config_created))
                || core::digest(&path)? == *hash)
        {
            fs::remove_file(path)?;
        }
    }
    let mut logs = BTreeSet::new();
    if !r.prior_log {
        logs.insert(String::from("OptiScaler.log"));
    }
    if let Some(prior) = &r.prior_rotated_logs {
        logs.extend(rotated_log_names(dir)?.difference(prior).cloned());
    }
    for name in logs {
        let path = core::no_links(&dir.join(name))?;
        if path.is_file() && crate::optiscaler_nr::generated_opti_log(&path)? {
            fs::remove_file(path)?;
        }
    }
    for name in DIRS.into_iter().filter(|n| !r.prior_dirs.contains(*n)) {
        let path = core::no_links(&dir.join(Path::new(name)))?;
        if path.is_dir() && fs::read_dir(&path)?.next().is_none() {
            fs::remove_dir(path)?;
        }
    }
    fs::remove_file(journal)?;
    Ok(())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::{cleanup, mfg_host, mfg_plugin, presets, rtxmfg};

    #[test]
    #[ignore = "uses staged signed MFG and verified nightly archives"]
    fn signed_plugin_installs_and_restores_clean_and_existing_hosts() -> Result<()> {
        let baseline = cloud::bundled();
        let catalog = baseline.for_release(&package().scheme_id, "1.7.3");
        let pkg = catalog.selected(&package().scheme_id);
        let mfg = fs::read(std::env::var("RTXFG_TEST_MFG_ZIP")?)?;
        let stock = fs::read(std::env::var("RTXFG_TEST_STOCK_OPTI")?)?;
        let nightly = fs::read(std::env::var("RTXFG_TEST_NIGHTLY_ZIP")?)?;
        let menu = cloud::unpack(
            menu_package(Some("1.7.3")).context("missing 1.7.3 menu")?,
            &fs::read(std::env::var("RTXFG_TEST_MENU_ZIP")?)?,
        )?;
        let shared = fs::read(std::env::var("RTXFG_TEST_STREAMLINE_ZIP")?)?;
        let runtime = crate::runtime_files::bundled_package("encorefg")?;
        ensure!(
            core::hash(&shared) == runtime.sha256,
            "incorrect Streamline ZIP"
        );
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(shared))?;
        let mut streamline = BTreeMap::new();
        for asset in runtime
            .files
            .iter()
            .filter(|asset| asset.name.ends_with(".dll"))
        {
            let mut data = Vec::new();
            std::io::Read::read_to_end(&mut archive.by_name(&asset.name)?, &mut data)?;
            streamline.insert(format!("OptiScaler/streamline/{}", asset.name), data);
        }
        for (existing, orphan, entry) in [
            (false, false, DEFAULT_HOST),
            (true, false, DEFAULT_HOST),
            (true, false, EXISTING_ONLY),
            (false, true, "winhttp.dll"),
        ] {
            let sandbox = tempfile::tempdir()?;
            let dir = sandbox.path();
            let exe = dir.join("MfgHostFixture.exe");
            fs::copy(std::env::current_exe()?, &exe)?;
            let mut target = core::DeploymentTarget::for_game(&exe);
            target.mfg_host_entry = entry;
            let context = presets::Context::new(
                &pkg.scheme_id,
                &catalog.scheme_policies[&pkg.scheme_id],
                &exe,
            );
            let mut files = cloud::unpack(pkg, &mfg)?;
            if entry != EXISTING_ONLY {
                files.extend(menu.clone());
            }
            let original = files[mfg_host::PAYLOAD].clone();
            assert_ne!(core::hash(&original), core::hash(&stock));
            let ini = b"[Plugins]\r\nLoadAsiPlugins=false\r\n[FrameGen]\r\nFGOutput=XeFG\r\n";
            let old_log = dir.join("OptiScaler_1.log");
            fs::write(&old_log, b"OptiScaler working as dxgi")?;
            if existing {
                fs::write(dir.join("winmm.dll"), &stock)?;
            }
            if existing || orphan {
                fs::write(dir.join(CONFIG), ini)?;
            }
            if !existing && !orphan {
                fs::write(dir.join("sl.dlss_g.dll"), b"game-owned plugin")?;
            }
            if orphan {
                fs::write(dir.join(DEFAULT_HOST), b"game file")?;
            }
            let plugin = files.remove(&pkg.proxy).context("missing MFG")?;
            files.insert(mfg_plugin::ENTRY.into(), plugin);
            if entry != EXISTING_ONLY {
                files.extend(cloud::unpack(package(), &nightly)?);
                files.extend(streamline.clone());
            }
            let deploy = || {
                core::deploy_prepared_context_at_with_overrides(
                    &target,
                    rtxmfg::BACKEND,
                    &[mfg_plugin::ENTRY.into()],
                    None,
                    files.clone(),
                    Some("1.7.3"),
                    Some(&context),
                    None,
                    Some("1.7.3"),
                )
            };
            deploy()?;
            assert_eq!(
                dir.join("OptiScaler/streamline/sl.dlss_g.dll").is_file(),
                entry != EXISTING_ONLY
            );
            let installed = fs::read(dir.join(CONFIG))?;
            let (config, _) = diagnostics::decode_ini(&installed)?;
            assert_eq!(
                diagnostics::ini_value(&config, "Plugins", "LoadAsiPlugins")?.as_deref(),
                Some("true")
            );
            assert_eq!(
                diagnostics::ini_value(&config, "FrameGen", "FGOutput")?.as_deref(),
                Some(if existing || orphan { "XeFG" } else { "DLSSG" })
            );
            if !existing && !orphan {
                assert_eq!(
                    diagnostics::ini_value(&config, "FrameGen", "FGInput")?.as_deref(),
                    Some("DLSSG")
                );
            }
            if !existing {
                assert_eq!(fs::read(dir.join(entry))?, original);
            } else {
                let expected = if entry == EXISTING_ONLY {
                    &stock
                } else {
                    &original
                };
                assert_eq!(&fs::read(dir.join("winmm.dll"))?, expected);
            }
            if !existing && !orphan {
                fs::write(
                    dir.join(CONFIG),
                    diagnostics::edit_ini(&installed, "FrameGen", "FGOutput", "XeFG")?,
                )?;
            }
            let other = dir.join("OptiScaler/plugins/my-other-file.txt");
            fs::write(&other, b"preserve")?;
            let game_log = dir.join("OptiScaler.log");
            let rotated = dir.join("OptiScaler_2.log");
            for path in [&game_log, &rotated] {
                fs::write(path, b"[info] OptiScaler v10.0.0-pre1")?;
            }
            assert!(cleanup::clean_outcome_at(&target)?.complete);
            assert!(!dir.join("OptiScaler/streamline").exists());
            assert!(old_log.exists());
            assert_eq!(game_log.exists(), existing);
            assert_eq!(rotated.exists(), existing);
            assert_eq!(fs::read(other)?, b"preserve");
            if orphan {
                assert_eq!(fs::read(dir.join(DEFAULT_HOST))?, b"game file");
            } else {
                assert!(!dir.join(DEFAULT_HOST).exists());
            }
            assert!(!dir.join(mfg_plugin::ENTRY).exists());
            if existing {
                assert_eq!(fs::read(dir.join("winmm.dll"))?, stock);
            }
            if existing || orphan {
                assert_eq!(fs::read(dir.join(CONFIG))?, ini);
            } else {
                assert!(!dir.join(CONFIG).exists());
                assert!(!dir.join("OptiScaler/libxess_fg.dll").exists());
            }
            deploy()?;
            if !existing && !orphan {
                // A 4.3.51 receipt predates the per-file ownership field.
                let journal = dir.join(core::OWN).join(JOURNAL);
                let mut old = core::read_json(&journal, 16384)?;
                old["schema"] = 1.into();
                for field in ["host_entry", "config_created", "prior_dirs", "prior_log"] {
                    old.as_object_mut().unwrap().remove(field);
                }
                core::atomic_json(&journal, &old)?;
                fs::write(dir.join(CONFIG), b"[FrameGen]\nFGOutput=XeFG\n")?;
            }
            assert!(cleanup::clean_outcome_at(&target)?.complete);
            assert_eq!(dir.join(CONFIG).exists(), existing || orphan);
        }
        Ok(())
    }
}
