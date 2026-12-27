//! Optional, per-install MFG Unlocker 1.8 components. Reuse the pinned RenoDX
//! downloads, but keep file ownership in this installation's own transaction.
use super::scene;
use crate::{core, diagnostics, mfg_nightly, mfg_plugin, runtime_files, transfer};
use anyhow::{Context, Result, ensure};
use runtime_files::renodx;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

pub const FOLDER: &str = "OptiScaler/plugins/MFGUnlock-Streamline";
pub(crate) const MARKER: &str = "OptiScaler/plugins/MFGUnlock-Streamline/sl.interposer.dll";
const SR: &str = "OptiScaler/plugins/MFGUnlock-Streamline/sl.dlss.dll";
const LOCATIONS: [&str; 3] = [
    FOLDER,
    "OptiScaler/MFGUnlock-Streamline",
    "MFGUnlock-Streamline",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plan {
    FrameGeneration,
    WithSuperResolution,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Offer(Plan),
    Native,
    ExistingHost,
    External,
    Installed,
    Unsupported,
}

pub fn supported(version: &str) -> bool {
    matches!(version, "1.8.0" | "1.8.1")
}

pub fn inspect(target: &core::DeploymentTarget, version: &str, plugin: bool) -> Result<Status> {
    if !plugin || !supported(version) || target.is_custom() {
        return Ok(Status::Unsupported);
    }
    let route = scene::Route::detect(target, Some(version))?;
    if target.mfg_host_entry == mfg_nightly::EXISTING_ONLY {
        return Ok(Status::ExistingHost);
    }
    if let Some(existing) = core::record(&target.directory)?
        && installed_plan(&existing).is_some()
    {
        target.validate_record(&existing)?;
        return Ok(Status::Installed);
    }
    let status = route.supplement(plugin);
    if let Status::Offer(plan) = status
        && occupied(&target.directory)?
    {
        return Ok(if verified_folder(&target.directory, plan)?.is_some() {
            Status::Installed
        } else {
            Status::External
        });
    }
    Ok(status)
}

// A manual installation can be beside the game EXE, the host or the ASI.
// Do not take ownership of any of these locations. In particular, the normal
// OptiScaler/streamline directory is unrelated to the optional bundle.
fn occupied(dir: &Path) -> Result<bool> {
    for name in LOCATIONS {
        let path = core::no_links(&dir.join(name))?;
        if path.try_exists()?
            && (name == FOLDER || !path.is_dir() || fs::read_dir(&path)?.next().is_some())
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A manually supplied SDK is usable only if every required DLL matches the
/// pinned release. Neither a directory name nor a user-supplied INI path is
/// authority to read outside these locations or to claim files on uninstall.
fn verified_folder(dir: &Path, plan: Plan) -> Result<Option<&'static str>> {
    let mut folder = None;
    for name in LOCATIONS {
        let path = core::no_links(&dir.join(name))?;
        if !path.try_exists()? {
            continue;
        }
        if !path.is_dir() || folder.is_some() {
            return Ok(None);
        }
        folder = Some(name);
    }
    let Some(name) = folder else { return Ok(None) };
    let config = core::no_links(&dir.join(super::MOD_UI_CONFIG))?;
    if config.try_exists()? {
        let (text, _) = diagnostics::decode_ini(&core::read_config(&config)?)?;
        if let Some(chosen) = diagnostics::ini_value(&text, "SceneFeed", "StreamlinePath")? {
            let normalized = chosen.trim().replace('\\', "/");
            let relative = normalized.trim_start_matches("./").trim_end_matches('/');
            if !normalized.is_empty() && !relative.eq_ignore_ascii_case(name) {
                return Ok(None);
            }
        }
    }
    let path = dir.join(name);
    for asset in renodx::assets_for(plan.route())?.into_values() {
        if !asset.name.ends_with(".dll") {
            continue;
        }
        let dll = core::no_links(&path.join(&asset.name))?;
        if !dll.is_file()
            || dll.metadata()?.len() != asset.bytes
            || core::digest(&dll)? != asset.sha256
        {
            return Ok(None);
        }
    }
    Ok(Some(name))
}

pub(crate) fn manual_location(
    target: &core::DeploymentTarget,
    record: &core::Record,
) -> Result<Option<&'static str>> {
    if !super::asi::applies(record)
        || record.config_name() != super::MOD_CONFIG
        || target.is_custom()
        || installed_plan(record).is_some()
        || !occupied(&target.directory)?
    {
        return Ok(None);
    }
    let version = record
        .upstream_version
        .as_deref()
        .or(record.payload_version.as_deref());
    let route = scene::Route::detect(target, version)?;
    if let Status::Offer(plan) = route.supplement(true) {
        return verified_folder(&target.directory, plan);
    }
    Ok(None)
}

/// Cache paths only. Batch installs must not hold copies of NVIDIA binaries for
/// all selected games at once. Verify again just before staging each game.
pub struct Prepared {
    plan: Plan,
    sources: BTreeMap<String, PathBuf>,
}

impl Prepared {
    pub fn append_to(
        mut self,
        files: &mut BTreeMap<String, Vec<u8>>,
        cancel: &AtomicBool,
    ) -> Result<()> {
        for (name, asset) in self.plan.assets()? {
            ensure!(!cancel.load(Ordering::Relaxed), "已取消");
            let path = self
                .sources
                .remove(&asset.name)
                .context("MFG Unlocker 配套文件不完整")?;
            let bytes = core::read_bounded(&path, asset.bytes)?;
            ensure!(
                bytes.len() as u64 == asset.bytes && core::hash(&bytes) == asset.sha256,
                "运行库文件校验失败：{name}"
            );
            ensure!(files.insert(name, bytes).is_none(), "运行库文件重复");
        }
        ensure!(self.sources.is_empty(), "MFG Unlocker 配套文件范围无效");
        Ok(())
    }
}

impl Plan {
    fn route(self) -> renodx::Route {
        match self {
            Self::FrameGeneration => renodx::Route::Private,
            Self::WithSuperResolution => renodx::Route::PrivateWithSr,
        }
    }

    pub(crate) fn assets(self) -> Result<BTreeMap<String, runtime_files::Asset>> {
        Ok(renodx::assets_for(self.route())?
            .into_iter()
            .map(|(name, a)| (format!("{FOLDER}/{name}"), a))
            .collect())
    }

    pub fn downloads(self) -> Result<Vec<transfer::DownloadFile>> {
        renodx::downloads(self.route())
    }

    /// Resolve the very same sources used by RenoDX, without installing its
    /// patch or creating a second runtime journal. No game file is written here.
    pub fn prepare(
        self,
        target: &core::DeploymentTarget,
        version: &str,
        plugin: bool,
        github: bool,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(transfer::Progress),
    ) -> Result<Prepared> {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        ensure!(
            inspect(target, version, plugin)? == Status::Offer(self),
            "游戏组件已变化，请重新选择安装内容"
        );
        let sources = renodx::prepare_companions(self.route(), github, cancel, progress)?;
        Ok(Prepared {
            plan: self,
            sources,
        })
    }

    fn check_free(self, target: &core::DeploymentTarget) -> Result<()> {
        ensure!(
            !occupied(&target.directory)?,
            "已有 MFGUnlock-Streamline 文件，请先核对原来的补丁"
        );
        for name in self.assets()?.keys() {
            ensure!(
                !core::no_links(&target.directory.join(name))?.try_exists()?,
                "已有 {name}，未覆盖；请先清理旧版或移除冲突 MOD"
            );
        }
        Ok(())
    }
}

pub(crate) fn plan_in<T>(files: &BTreeMap<String, T>) -> Option<Plan> {
    files.contains_key(MARKER).then(|| {
        if files.contains_key(SR) {
            Plan::WithSuperResolution
        } else {
            Plan::FrameGeneration
        }
    })
}

pub(crate) fn installed_plan(record: &core::Record) -> Option<Plan> {
    if record.backend == super::BACKEND && record.config_name() == super::MOD_CONFIG {
        plan_in(&record.hashes)
    } else {
        None
    }
}

/// Called before any staging, and again during recovery when the game's INI
/// and its directory names cannot be trusted.
pub(crate) fn validate_private(record: &core::Record, names: &mut Vec<String>) -> Result<()> {
    if let Some(plan) = installed_plan(record) {
        let version = record
            .upstream_version
            .as_deref()
            .or(record.payload_version.as_deref());
        ensure!(
            // Preserve ownership when a 4.3.64 installation is upgraded in place.
            (version.is_some_and(supported) || version == Some("1.8.2"))
                && record.proxy == mfg_plugin::ENTRY
                && record.scheme_id.as_deref() == Some(crate::rtxmfg_upgrade::SCHEME)
                && !record.hashes.contains_key(super::INTERPOSER),
            "MFG 配套组件与部署记录不符"
        );
        for (name, file) in plan.assets()? {
            ensure!(
                record.hashes.get(&name) == Some(&file.sha256),
                "MFG 配套组件与部署记录不符"
            );
            names.push(name);
        }
    }
    Ok(())
}

pub(crate) fn extend_expected(
    files: &BTreeMap<String, Vec<u8>>,
    names: &mut Vec<String>,
) -> Result<()> {
    if let Some(plan) = plan_in(files) {
        names.extend(plan.assets()?.into_keys());
    }
    Ok(())
}

/// Recheck input and ownership under the game lock. A reapply preserves an
/// already committed set, even when no optional component was selected.
pub(crate) fn reconcile(
    target: &core::DeploymentTarget,
    route: scene::Route,
    plugin: bool,
    files: &mut BTreeMap<String, Vec<u8>>,
    existing: Option<&core::Record>,
) -> Result<()> {
    let previous = existing.and_then(installed_plan);
    let Some(plan) = plan_in(files).or(previous) else {
        return Ok(());
    };
    ensure!(
        plugin
            && target.mfg_host_entry != mfg_nightly::EXISTING_ONLY
            && previous.is_none_or(|old| old == plan)
            && (previous.is_some() || route.supplement(plugin) == Status::Offer(plan)),
        "游戏组件已变化，请重新选择安装内容"
    );
    if previous.is_none() {
        plan.check_free(target)?;
    }
    for (name, file) in plan.assets()? {
        if previous.is_some() {
            ensure!(
                existing.and_then(|r| r.hashes.get(&name)) == Some(&file.sha256),
                "MFG 配套组件与部署记录不符"
            );
            let bytes = core::read_bounded(&target.directory.join(&name), file.bytes)?;
            files.insert(name.clone(), bytes);
        }
        let bytes = files.get(&name).context("MFG Unlocker 配套文件不完整")?;
        ensure!(
            bytes.len() as u64 == file.bytes && core::hash(bytes) == file.sha256,
            "运行库文件校验失败：{name}"
        );
    }
    Ok(())
}

pub(crate) fn configure(ini: &[u8], plan: Plan) -> Result<Vec<u8>> {
    let mut out = diagnostics::edit_ini(ini, "SceneFeed", "StreamlinePath", FOLDER)?;
    out = diagnostics::edit_ini(&out, "SceneFeed", "Enabled", "1")?;
    // A complete local set also supplies the DLSS model. For an SR-only game
    // allow MFG to consult the driver for that model if necessary.
    if plan == Plan::WithSuperResolution {
        out = diagnostics::edit_ini(&out, "SceneFeed", "DriverFiles", "0")?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_manual_locations_are_reserved_and_host_streamline_is_independent() -> Result<()> {
        for name in [
            FOLDER,
            "OptiScaler/MFGUnlock-Streamline",
            "MFGUnlock-Streamline",
        ] {
            let root = tempfile::tempdir()?;
            let host = root.path().join("OptiScaler/streamline");
            fs::create_dir_all(&host)?;
            fs::write(host.join("sl.interposer.dll"), b"host")?;
            assert!(!occupied(root.path())?);
            let manual = root.path().join(name);
            fs::create_dir_all(&manual)?;
            fs::write(manual.join("sl.interposer.dll"), b"manual")?;
            assert!(occupied(root.path())?);
            assert!(
                Plan::FrameGeneration
                    .check_free(&core::DeploymentTarget::for_game(
                        &root.path().join("game.exe")
                    ))
                    .is_err()
            );
            assert_eq!(fs::read(manual.join("sl.interposer.dll"))?, b"manual");
        }
        Ok(())
    }

    #[test]
    fn mfg_supplement_uses_only_the_shared_renodx_assets() -> Result<()> {
        for (plan, count, archives) in [
            (Plan::FrameGeneration, 7, 1),
            (Plan::WithSuperResolution, 10, 3),
        ] {
            let assets = plan.assets()?;
            assert_eq!(assets.len(), count);
            assert_eq!(plan_in(&assets), Some(plan));
            assert!(
                assets
                    .keys()
                    .all(|n| scene::ALL_PRIVATE.contains(&n.as_str()))
            );
            let expected = renodx::downloads(plan.route())?;
            let actual = plan.downloads()?;
            assert_eq!(actual.len(), archives);
            assert!(actual.iter().all(|f| expected.iter().any(|e| e.id == f.id)));
            let cfg = configure(
                b"[SceneFeed]\r\nEnabled=0\r\n[Game]\r\nUnrelated=OK\r\n",
                plan,
            )?;
            let s = std::str::from_utf8(&cfg)?;
            assert_eq!(
                diagnostics::ini_value(s, "SceneFeed", "StreamlinePath")?.as_deref(),
                Some(FOLDER)
            );
            assert_eq!(
                diagnostics::ini_value(s, "SceneFeed", "Enabled")?.as_deref(),
                Some("1")
            );
            assert!(s.contains("Unrelated=OK"));
            assert_eq!(configure(&cfg, plan)?, cfg);
        }
        Ok(())
    }
}
