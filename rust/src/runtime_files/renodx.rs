//! Optional upstream companions for the standalone RenoDX host. Never route
//! private files through a game's native DLL inventory or another mod's folder.
use super::*;
use crate::mfg_unlock::{BACKEND, PRIVATE};

pub const KIND: &str = "renodx-sl";
pub const VERSION: &str = NATIVE_STREAMLINE_VERSION;
pub const INTEL_VERSION: &str = "3.0.2";
const INTEL_FILES: [&str; 2] = ["libxess_fg.dll", "libxell.dll"];
const SR_FILES: [&str; 3] = ["sl.dlss.dll", "nvngx_dlss.dll", "NVIDIA-LICENSE.txt"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Route {
    Native,
    GameStreamline,
    Private,
    PrivateWithSr,
    Unknown,
}
impl Route {
    pub fn inspect(target: &core::DeploymentTarget) -> Self {
        Self::inspect_with_protection(target).0
    }
    pub fn inspect_with_protection(target: &core::DeploymentTarget) -> (Self, bool) {
        let e = scanner::inspect_for_installation(&target.game_exe);
        if e.limited || target.is_custom() {
            return (Self::Unknown, e.anti_cheat);
        }
        let route = if e.frame_generation {
            Self::Native
        } else if e.frame_integration_paths.iter().any(|p| {
            p.file_name().is_some_and(|n| {
                n.eq_ignore_ascii_case("sl.interposer.dll")
                    || n.eq_ignore_ascii_case("sl.common.dll")
                    || n.eq_ignore_ascii_case("sl.dlss.dll")
            })
        }) {
            Self::GameStreamline
        } else if e.has_dlss_input() {
            Self::Private
        } else {
            Self::PrivateWithSr
        };
        (route, e.anti_cheat)
    }
    pub fn uses_private(self) -> bool {
        matches!(self, Self::Private | Self::PrivateWithSr)
    }
}

fn packages(route: Route) -> Result<Vec<Package>> {
    ensure!(
        route.uses_private(),
        "此游戏无需 MFG Unlock 专用 Streamline"
    );
    let mut result = vec![bundled_package("encorefg")?];
    if route == Route::PrivateWithSr {
        result.push(bundled_package("streamline")?);
        result.push(bundled_package("sr")?);
    }
    ensure!(result[0].version == VERSION, "Streamline 版本不匹配");
    Ok(result)
}

pub(crate) fn assets_for(route: Route) -> Result<BTreeMap<String, Asset>> {
    let mut assets = BTreeMap::new();
    for p in packages(route)? {
        for file in p.files {
            if p.kind == "encorefg" || SR_FILES.contains(&file.name.as_str()) {
                assets.insert(file.name.clone(), file);
            }
        }
    }
    ensure!(
        assets.len()
            == ENCORE_FG_FILES.len()
                + if route == Route::PrivateWithSr {
                    SR_FILES.len()
                } else {
                    0
                },
        "MFG Unlock 运行库不完整"
    );
    Ok(assets)
}

pub(super) fn valid_destination(
    target: &core::DeploymentTarget,
    path: &Path,
    entry: &Entry,
) -> Result<bool> {
    if target.is_custom()
        || entry.original.is_some()
        || path
            .parent()
            .is_none_or(|p| core::key(p) != core::key(&target.directory.join(PRIVATE)))
    {
        return Ok(false);
    }
    // Private-set installs never replace foreign files. Bind both name and
    // installed bytes to our reviewed SDK, even during interrupted removal.
    Ok(assets_for(Route::PrivateWithSr)?.values().any(|asset| {
        path.file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case(&asset.name))
            && entry.installed == asset.sha256
    }))
}

/// Known exact external sets can be used, but do not claim them at removal.
fn matches_set(t: &core::DeploymentTarget, route: Route) -> Result<bool> {
    for asset in assets_for(route)?.values() {
        if asset.name.ends_with(".dll")
            && !matches(&t.directory.join(PRIVATE).join(&asset.name), &asset.sha256)?
        {
            return Ok(false);
        }
    }
    Ok(true)
}
pub fn installed(t: &core::DeploymentTarget) -> Result<bool> {
    let Some(record) = read(t, KIND)? else {
        // The panel or user can already have supplied the identical SDK.
        // Report it only for this host and never create an ownership record.
        if !t.directory.join(PRIVATE).is_dir() || !is_host(t)? {
            return Ok(false);
        }
        let route = Route::inspect(t);
        return Ok(route.uses_private() && matches_set(t, route)?);
    };
    let route = if record
        .entries
        .iter()
        .any(|e| Path::new(&e.path).ends_with("sl.dlss.dll"))
    {
        Route::PrivateWithSr
    } else {
        Route::Private
    };
    ensure!(
        record.complete && matches_set(t, route)?,
        "MFG Unlock 专用 Streamline 已变化，请先恢复"
    );
    Ok(true)
}
pub fn preflight(t: &core::DeploymentTarget, route: Route) -> Result<()> {
    ensure!(
        route.uses_private() && route == Route::inspect(t),
        "游戏组件已变化，请重新选择安装内容"
    );
    if matches_set(t, route)? {
        return Ok(());
    }
    let dir = core::no_links(&t.directory.join(PRIVATE))?;
    let prior = read(t, KIND)?;
    ensure!(
        !dir.try_exists()? || dir.is_dir(),
        "MFG Unlock 运行库目录有冲突"
    );
    for name in assets_for(route)?.keys() {
        let path = core::no_links(&dir.join(name))?;
        if path.try_exists()? {
            let owned = prior.as_ref().and_then(|r| {
                r.entries
                    .iter()
                    .find(|e| core::key(Path::new(&e.path)) == core::key(&path))
            });
            ensure!(
                owned.is_some_and(|e| matches(&path, &e.installed).unwrap_or(false)),
                "已有 {name}，未覆盖；请先清理旧版或移除冲突 MOD"
            );
        }
    }
    Ok(())
}
pub fn downloads(route: Route) -> Result<Vec<transfer::DownloadFile>> {
    Ok(packages(route)?
        .iter()
        .map(Package::download_file)
        .collect())
}

/// Resolve signed runtime ZIPs once, leaving each scheme in charge of its own
/// deployment folder and uninstall records.
pub(crate) fn prepare_companions(
    route: Route,
    github: bool,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(transfer::Progress),
) -> Result<BTreeMap<String, PathBuf>> {
    let _cache = crate::cache::wait_for_operation(cancel, || {})?;
    let mut files = BTreeMap::new();
    for package in packages(route)? {
        let fg = package.kind == "encorefg";
        for (name, path) in prepare_package(package, github, cancel, progress)? {
            if fg || SR_FILES.contains(&name.as_str()) {
                ensure!(files.insert(name, path).is_none(), "运行库文件重复");
            }
        }
    }
    Ok(files)
}

// The x86 Vulkan bridge runs its own x64 host. Resolve the exact same
// immutable SDK payloads as the standalone, but never use the game's x64
// runtime journal or write an x64 DLL beside a 32-bit executable.
fn helper_packages() -> Result<Vec<Package>> {
    let mut packages = packages(Route::PrivateWithSr)?;
    let intel = bundled_package("xemfg")?;
    ensure!(intel.version == INTEL_VERSION, "XeMFG 版本不匹配");
    packages.push(intel);
    Ok(packages)
}

pub(crate) fn helper_downloads() -> Result<Vec<transfer::DownloadFile>> {
    Ok(helper_packages()?
        .iter()
        .map(Package::download_file)
        .collect())
}

fn helper_file(kind: &str, name: &str) -> Option<String> {
    use crate::mfg_unlock::x86::HELPER;
    if kind == "xemfg" {
        let name = match name {
            "LICENSE.txt" => INTEL_LICENSE,
            _ if INTEL_FILES.contains(&name) => name,
            _ => return None,
        };
        return Some(format!("{HELPER}/{name}"));
    }
    (kind == "encorefg" || SR_FILES.contains(&name)).then(|| format!("{HELPER}/{PRIVATE}/{name}"))
}

pub(crate) fn helper_assets() -> Result<BTreeMap<String, Asset>> {
    let mut assets = BTreeMap::new();
    for pkg in helper_packages()? {
        for f in pkg.files {
            if let Some(dst) = helper_file(&pkg.kind, &f.name) {
                ensure!(assets.insert(dst, f).is_none(), "运行库文件重复");
            }
        }
    }
    ensure!(
        assets.len() == ENCORE_FG_FILES.len() + SR_FILES.len() + INTEL_FILES.len() + 1,
        "MFG Unlock 运行库不完整"
    );
    Ok(assets)
}

/// Called under the cloud preparation cache lock, before publishing any file.
pub(crate) fn prepare_helper(
    github: bool,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(transfer::Progress),
) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut data = BTreeMap::new();
    let mut expected = helper_assets()?;
    for package in helper_packages()? {
        let kind = package.kind.clone();
        for (name, path) in prepare_package(package, github, cancel, progress)? {
            if let Some(dst) = helper_file(&kind, &name) {
                let asset = expected.remove(&dst).context("运行库文件重复")?;
                let bytes = core::read_bounded(&path, asset.bytes)?;
                ensure!(
                    bytes.len() as u64 == asset.bytes && core::hash(&bytes) == asset.sha256,
                    "运行库文件校验失败：{name}"
                );
                data.insert(dst, bytes);
            }
        }
    }
    ensure!(expected.is_empty(), "MFG Unlock 运行库不完整");
    Ok(data)
}

pub struct PrivateSet {
    route: Route,
    files: BTreeMap<String, PathBuf>,
}
impl PrivateSet {
    pub fn prepare(
        t: &core::DeploymentTarget,
        route: Route,
        github: bool,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(transfer::Progress),
    ) -> Result<Self> {
        preflight(t, route)?;
        let files = if matches_set(t, route)? {
            BTreeMap::new()
        } else {
            prepare_companions(route, github, cancel, progress)?
        };
        Ok(Self { route, files })
    }
    pub fn install(&self, t: &core::DeploymentTarget) -> Result<()> {
        let t = t.validate(true)?;
        let _lock = win::game_lock(&t.directory)?;
        let record = core::record(&t.directory)?.context("请先安装 MFG Unlock")?;
        t.validate_record(&record)?;
        ensure!(
            record.backend == BACKEND && !record.cache_pending,
            "请先安装 MFG Unlock"
        );
        preflight(&t, self.route)?;
        if matches_set(&t, self.route)? {
            return Ok(());
        }
        let mut destinations = Vec::new();
        for asset in assets_for(self.route)?.values() {
            let source = self
                .files
                .get(&asset.name)
                .context("MFG Unlock 运行库不完整")?;
            ensure!(matches(source, &asset.sha256)?, "运行库摘要不匹配");
            destinations.push(t.directory.join(PRIVATE).join(&asset.name));
        }
        install_locked(&t, KIND, &destinations, &self.files)
    }
}

pub(crate) fn is_host(t: &core::DeploymentTarget) -> Result<bool> {
    let Some(r) = core::record(&t.directory)? else {
        return Ok(false);
    };
    if r.backend != BACKEND || r.cache_pending || t.is_custom() {
        return Ok(false);
    }
    t.validate_record(&r)?;
    Ok(true)
}

/// Probe only the two exact files supported by the standalone. A foreign
/// XeSS DLL beside the game must not become an install instruction on a card.
pub(crate) fn has_intel(t: &core::DeploymentTarget) -> Result<bool> {
    if !is_host(t)? {
        return Ok(false);
    }
    let package = bundled_package("xemfg")?;
    for file in INTEL_FILES {
        let asset = package
            .files
            .iter()
            .find(|a| a.name == file)
            .context("运行库包缺少文件")?;
        if !matches(&t.directory.join(file), &asset.sha256)? {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(super) fn valid_intel_entry(path: &Path, entry: &Entry) -> Result<bool> {
    Ok(bundled_package("xemfg")?.files.into_iter().any(|f| {
        let name = if f.name == "LICENSE.txt" {
            INTEL_LICENSE
        } else {
            &f.name
        };
        path.file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case(name))
            && entry.installed == f.sha256
    }))
}

pub(super) const INTEL_LICENSE: &str = "MFGUnlock-XeSS-LICENSE.txt";
pub(super) fn intel_paths(t: &core::DeploymentTarget) -> Vec<PathBuf> {
    INTEL_FILES
        .into_iter()
        .chain([INTEL_LICENSE])
        .map(|n| t.directory.join(n))
        .collect()
}
pub(super) fn intel_destination(t: &core::DeploymentTarget, p: &Path) -> bool {
    !t.is_custom()
        && p.parent()
            .is_some_and(|d| core::key(d) == core::key(&t.directory))
        && p.file_name().is_some_and(|n| {
            INTEL_FILES
                .iter()
                .chain([&INTEL_LICENSE])
                .any(|v| n.eq_ignore_ascii_case(v))
        })
}
pub fn intel_download() -> Result<transfer::DownloadFile> {
    Ok(bundled_package("xemfg")?.download_file())
}
pub fn intel_preflight(t: &core::DeploymentTarget) -> Result<()> {
    ensure!(!t.is_custom(), "MFG Unlock 需要安装在游戏主程序旁");
    let p = bundled_package("xemfg")?;
    ensure!(p.version == INTEL_VERSION, "XeSS 运行库版本不符");
    let prior = read(t, "xemfg")?;
    for file in p.files {
        let name = if file.name == "LICENSE.txt" {
            INTEL_LICENSE
        } else {
            &file.name
        };
        let path = core::no_links(&t.directory.join(name))?;
        if path.try_exists()? && !matches(&path, &file.sha256)? {
            // Only a known older XeLL from the upstream manifest may be upgraded
            // automatically. Never claim an arbitrary game DLL or text file.
            let known = name == "libxell.dll"
                && matches(
                    &path,
                    "61aeeab7fdcfb6d1742f86c14c68c663d759607d01a6132645c857291eaebb86",
                )?;
            let owned = prior.as_ref().and_then(|r| {
                r.entries
                    .iter()
                    .find(|e| core::key(Path::new(&e.path)) == core::key(&path))
            });
            ensure!(
                known || owned.is_some_and(|e| accepted(&path, e).unwrap_or(false)),
                "已有 {name}，未覆盖；请先清理旧版或移除冲突 MOD"
            );
        }
    }
    Ok(())
}

pub fn prepare_intel(
    github: bool,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(transfer::Progress),
) -> Result<()> {
    let _cache = crate::cache::wait_for_operation(cancel, || {})?;
    prepare_package(bundled_package("xemfg")?, github, cancel, progress)?;
    Ok(())
}

/// Keep this row local to the standalone. A game with its own Streamline
/// needs only the existing native updater, not a second copy of the SDK.
pub(crate) fn status(t: &core::DeploymentTarget) -> Option<Status> {
    let route = Route::inspect(t);
    let mut info = Status {
        kind: KIND.into(),
        applicable: route.uses_private(),
        ..Status::default()
    };
    let result = (|| -> Result<()> {
        info.managed = read(t, KIND)?.is_some();
        if !info.applicable && !info.managed {
            return Ok(());
        }
        info.present = installed(t)?;
        if info.present {
            info.versions.insert(VERSION.to_string());
        }
        info.paths = vec![core::no_links(&t.directory.join(PRIVATE))?];
        if info.applicable && !info.present {
            preflight(t, route)?;
            info.available = true;
        }
        Ok(())
    })();
    if let Err(e) = result {
        info.warning = Some(format!("{e:#}"));
    }
    (info.applicable || info.managed || info.warning.is_some()).then_some(info)
}

pub(super) fn install_for_games(
    targets: &[core::DeploymentTarget],
    github: bool,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(transfer::Progress),
) -> Result<()> {
    ensure!(!targets.is_empty(), "未选择游戏");
    let mut plans = Vec::new();
    for t in targets {
        ensure!(is_host(t)?, "请先安装 MFG Unlock");
        let route = Route::inspect(t);
        ensure!(
            route != Route::Unknown,
            "组件检测未完成，请刷新后重试；不会向未知位置添加运行库"
        );
        if route.uses_private() {
            plans.push((t, PrivateSet::prepare(t, route, github, cancel, progress)?));
        }
    }
    ensure!(!plans.is_empty(), "此游戏无需 MFG Unlock 专用 Streamline");
    for (target, prepared) in plans {
        ensure!(!cancel.load(Ordering::Relaxed), "下载已取消");
        prepared.install(target)?;
    }
    Ok(())
}
