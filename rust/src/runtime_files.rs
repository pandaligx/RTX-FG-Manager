//! Opt-in runtime updates. Existing game files are backed up; later edits win.
//! Added FG is a separate matched set for Encore 2 games with no native FG.
//! Matched Streamline upgrades only replace the existing entry for supported Miles packages.
use crate::{assets, core, scanner, transfer, win};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

const OWN: &str = ".rtx-fg-runtimes";
const JOURNAL_LIMIT: u64 = 128 * 1024;
pub mod opti_accel;
pub mod opti_streamline;
pub mod renodx;
pub mod yanyun;
const LIMIT: u64 = 512 * 1024 * 1024;
pub const KINDS: [&str; 6] = ["sr", "rr", "fg", "streamline", "xemfg", "encorefg"];
pub const ENCORE_FG_FILES: [&str; 7] = [
    "nvngx_dlssg.dll",
    "sl.interposer.dll",
    "sl.common.dll",
    "sl.dlss_g.dll",
    "sl.reflex.dll",
    "sl.pcl.dll",
    "RTXFG-Streamline-LICENSE.txt",
];
const STREAMLINE_PLUGINS: [&str; 10] = [
    "sl.common.dll",
    "sl.deepdvc.dll",
    "sl.directsr.dll",
    "sl.dlss.dll",
    "sl.dlss_d.dll",
    "sl.dlss_g.dll",
    "sl.nis.dll",
    "sl.nvperf.dll",
    "sl.pcl.dll",
    "sl.reflex.dll",
];
pub const NATIVE_STREAMLINE_VERSION: &str = "2.14.16";
const STREAMLINE_LICENSE: &str = "RTXFG-Streamline-LICENSE.txt";
const INTERPOSER: &str = "sl.interposer.dll";

/// Select the native SDK files only. RenoDX does not use Delta's INI or driver profile.
pub fn miles_streamline_pair(scheme: Option<&str>, version: Option<&str>) -> bool {
    crate::delta::uses_miles_ini(scheme, version)
        || (scheme == Some(crate::mfg_unlock::SCHEME)
            && version.is_some_and(crate::mfg_unlock::supported))
}
// These game-supplied companions may coexist with the matching SDK. They are
// never download targets and must not enter the install or restore journal.
const GAME_STREAMLINE_PLUGINS: [&str; 2] = ["sl.dlss_nr.dll", "sl.latewarp.dll"];

/// Update the native plugin locations, never add an interposer beside a different
/// executable. This is independent from Encore's added-FG integration.
fn native_streamline_paths(target: &core::DeploymentTarget) -> Result<Vec<PathBuf>> {
    let evidence = scanner::inspect_for_installation(&target.game_exe);
    native_streamline_paths_from(target, &evidence, |path| {
        core::pe64(path, true)?;
        Ok(win::file_version(path)?.0)
    })
}
fn native_streamline_paths_from(
    target: &core::DeploymentTarget,
    evidence: &scanner::Evidence,
    version: impl FnMut(&Path) -> Result<String>,
) -> Result<Vec<PathBuf>> {
    native_streamline_plan(target, evidence, None, version)
}

fn native_streamline_plan(
    target: &core::DeploymentTarget,
    evidence: &scanner::Evidence,
    incoming_miles_patch: Option<bool>,
    mut version: impl FnMut(&Path) -> Result<String>,
) -> Result<Vec<PathBuf>> {
    ensure!(
        !evidence.limited,
        "组件检测未完成，请刷新后重试；不会向未知位置添加运行库"
    );
    let mut folders = BTreeSet::new();
    let prior = read(target, "fg")?;
    let mut tracked = BTreeSet::new();
    if let Some(record) = &prior {
        for entry in &record.entries {
            let path = destination(target, "fg", entry)?;
            if path.file_name().is_some_and(|name| {
                name.eq_ignore_ascii_case(INTERPOSER)
                    || STREAMLINE_PLUGINS
                        .iter()
                        .any(|n| name.eq_ignore_ascii_case(n))
            }) {
                folders.insert(path.parent().context("Streamline 目录无效")?.to_path_buf());
                tracked.insert(core::key(&path));
            }
        }
    }
    for path in &evidence.frame_integration_paths {
        if path.file_name().is_some_and(|n| {
            n.eq_ignore_ascii_case("sl.interposer.dll")
                || n.eq_ignore_ascii_case("sl.common.dll")
                || n.eq_ignore_ascii_case("sl.dlss_g.dll")
                || n.eq_ignore_ascii_case("sl.dlss.dll")
                || n.eq_ignore_ascii_case("sl.dlss_d.dll")
        }) {
            folders.insert(path.parent().context("Streamline 目录无效")?.to_path_buf());
        }
    }
    let match_interposer =
        if incoming_miles_patch == Some(false) || !scanner::is_steam_miles(&target.game_exe) {
            false
        } else if let Some(planned) = incoming_miles_patch {
            planned
        } else if let Some(installed) = core::record(&target.directory)? {
            target.validate_record(&installed)?;
            !installed.cache_pending
                && miles_streamline_pair(
                    installed.scheme_id.as_deref(),
                    installed
                        .upstream_version
                        .as_deref()
                        .or(installed.payload_version.as_deref()),
                )
        } else {
            false
        };
    let mut paths = Vec::new();
    for folder in folders {
        // An installed, added-FG set has its own matched-package ownership.
        if let Some(record) = read(target, "encorefg")?
            && record.entries.iter().any(|e| {
                Path::new(&e.path)
                    .parent()
                    .is_some_and(|p| core::key(p) == core::key(&folder))
            })
        {
            continue;
        }
        for entry in fs::read_dir(&folder)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if GAME_STREAMLINE_PLUGINS.contains(&name.as_str()) {
                let path = core::no_links(&entry.path())?;
                let existing = version(&path).with_context(|| path.display().to_string())?;
                ensure!(
                    version_numbers(&existing) == version_numbers(NATIVE_STREAMLINE_VERSION),
                    "Streamline {existing} ≠ {NATIVE_STREAMLINE_VERSION} ({})",
                    path.display()
                );
                continue;
            }
            ensure!(
                !name.starts_with("sl.")
                    || !name.ends_with(".dll")
                    || name == "sl.interposer.dll"
                    || STREAMLINE_PLUGINS.contains(&name.as_str()),
                "发现不在匹配组件包中的 Streamline 插件，保留现有文件：{}",
                entry.path().display()
            );
        }
        let has_fg = folder.join("sl.dlss_g.dll").is_file();
        let has_sr = folder.join("sl.dlss.dll").is_file() || folder.join("sl.dlss_d.dll").is_file();
        let interposer = folder.join(INTERPOSER);
        let include_interposer = match_interposer
            && target
                .game_exe
                .parent()
                .is_some_and(|p| core::key(p) == core::key(&folder))
            && (has_fg && interposer.is_file() || tracked.contains(&core::key(&interposer)));
        for name in STREAMLINE_PLUGINS
            .into_iter()
            .chain(include_interposer.then_some(INTERPOSER))
        {
            let path = core::no_links(&folder.join(name))?;
            if path.is_file()
                || tracked.contains(&core::key(&path))
                || has_fg && ["sl.common.dll", "sl.pcl.dll", "sl.reflex.dll"].contains(&name)
                || has_sr && name == "sl.common.dll"
            {
                if path.is_file() {
                    let v = version(&path)?;
                    ensure!(
                        version_numbers(&v) <= version_numbers(NATIVE_STREAMLINE_VERSION),
                        "游戏已有更新的 Streamline 插件，保留现有文件：{}",
                        path.display()
                    );
                }
                ensure!(
                    !protected(target, &scanner::installation_root(&target.game_exe), &path)?,
                    "Streamline 文件属于其他补丁，保留现有文件：{}",
                    path.display()
                );
                paths.push(path);
            }
        }
        if paths.iter().any(|p| p.parent() == Some(folder.as_path())) {
            paths.push(core::no_links(&folder.join(STREAMLINE_LICENSE))?);
        }
    }
    Ok(paths)
}

fn version_numbers(version: &str) -> Vec<u32> {
    let mut parts = version
        .split('.')
        .map(|v| v.parse().unwrap_or(0))
        .collect::<Vec<_>>();
    while parts.last() == Some(&0) {
        parts.pop();
    }
    parts
}
pub fn label(kind: &str) -> &'static str {
    match kind {
        "sr" => "DLSS 超分辨率",
        "rr" => "DLSS 光线重建",
        "fg" => "DLSS 帧生成",
        "streamline" => "Streamline 原生插件",
        "xemfg" => "XeSS 多帧生成",
        renodx::KIND => "MFG Unlock 专用 Streamline",
        "encorefg" => "新增 DLSS 帧生成（无原生帧生成）",
        _ => "运行库",
    }
}
fn filename(kind: &str) -> Result<&'static str> {
    Ok(match kind {
        "sr" => "nvngx_dlss.dll",
        "rr" => "nvngx_dlssd.dll",
        "fg" => "nvngx_dlssg.dll",
        "xemfg" => "libxess_fg.dll",
        "encorefg" => "sl.interposer.dll",
        _ => anyhow::bail!("未知运行库"),
    })
}
#[derive(Clone, Deserialize, Serialize, PartialEq)]
pub(crate) struct Package {
    pub kind: String,
    pub version: String,
    pub bytes: u64,
    pub sha256: String,
    pub urls: Vec<String>,
    pub files: Vec<Asset>,
}
impl Package {
    pub(crate) fn download_file(&self) -> transfer::DownloadFile {
        let name = match self.kind.as_str() {
            yanyun::KIND => "DLSS5 NR",
            opti_accel::KIND => "OptiScaler SR/RR",
            "sr" => "DLSS SR",
            "rr" => "DLSS RR",
            "fg" => "DLSS FG",
            "xemfg" => "XeSS",
            "encorefg" | "streamline" => "Streamline",
            name => name,
        };
        transfer::DownloadFile::new(&self.sha256, self.bytes, format!("{name} {}", self.version))
    }
}
pub(crate) fn download_file(kind: &str, version: &str) -> Result<transfer::DownloadFile> {
    Ok(version_package(kind, version)?.download_file())
}
pub(crate) fn download_files(
    targets: &[core::DeploymentTarget],
    kind: &str,
    version: &str,
) -> Result<Vec<transfer::DownloadFile>> {
    let _ = targets; // A DLSS update never silently replaces Streamline.
    Ok(vec![download_file(kind, version)?])
}
#[derive(Clone, Deserialize, Serialize, PartialEq)]
pub(crate) struct Asset {
    pub name: String,
    pub bytes: u64,
    pub sha256: String,
}
fn package(kind: &str) -> Result<Package> {
    if let Some(p) = crate::runtime_catalog::selected(kind) {
        return Ok(p);
    }
    bundled_package(kind)
}
pub(crate) fn bundled_package(kind: &str) -> Result<Package> {
    serde_json::from_str::<Vec<Package>>(include_str!("../assets/runtime-files.json"))?
        .into_iter()
        .find(|p| p.kind == kind)
        .context("未提供此运行库")
}
pub fn recommended(kind: &str) -> String {
    if kind == renodx::KIND {
        return renodx::VERSION.into();
    }
    package(kind).map(|p| p.version).unwrap_or_default()
}
fn version_package(kind: &str, version: &str) -> Result<Package> {
    let current = package(kind)?;
    let bundled = bundled_package(kind)?;
    std::iter::once(current)
        .chain(std::iter::once(bundled))
        .chain(crate::runtime_catalog::history(kind))
        .find(|p| p.version == version)
        .context("此运行库版本已不可用，请重新选择")
}
pub fn versions(kind: &str) -> Vec<String> {
    if kind == renodx::KIND {
        return vec![renodx::VERSION.into()];
    }
    let mut versions: Vec<_> = package(kind)
        .into_iter()
        .chain(bundled_package(kind))
        .chain(crate::runtime_catalog::history(kind))
        .map(|p| p.version)
        .collect();
    versions.sort_by_key(|v| std::cmp::Reverse(semver::Version::parse(v).ok()));
    versions.dedup();
    versions
}

/// Complete Encore's manual-install dependencies for each real deployment target.
/// Native runtime locations are updated in place; only games without an existing
/// frame-generation integration receive the added-FG set. No feature is enabled.
/// Fetch all applicable components before the first game-file write. Cache hits
/// reuse verified bytes; interrupted downloads cannot leave a partial patch install.
fn encore_packages(
    targets: &[core::DeploymentTarget],
    selection: crate::encore_components::Components,
) -> Result<Vec<Package>> {
    let mut native_fg = false;
    let mut added_fg = false;
    for target in targets {
        let e = scanner::inspect_for_installation(&target.game_exe);
        ensure!(
            !e.limited,
            "组件检测未完成，请刷新后重试；不会向未知位置添加运行库"
        );
        native_fg |= e.frame_generation && read(target, "encorefg")?.is_none();
        added_fg |= can_add_encore_fg(target, &e);
    }
    let mut packages = Vec::new();
    for kind in ["sr", "rr"] {
        if selection.selected(kind) {
            packages.push(version_package(kind, "310.9.16")?);
        }
    }
    if native_fg && selection.fg {
        packages.push(version_package("fg", "310.9.16")?);
    }
    if selection.streamline {
        packages.push(bundled_package("streamline")?);
    }
    if added_fg && selection.added_fg {
        packages.push(version_package("encorefg", "2.14.16")?);
    }
    Ok(packages)
}
pub fn encore_download_files(
    targets: &[core::DeploymentTarget],
) -> Result<Vec<transfer::DownloadFile>> {
    encore_selected_download_files(targets, crate::encore_components::Components::default())
}
pub fn encore_selected_download_files(
    targets: &[core::DeploymentTarget],
    selection: crate::encore_components::Components,
) -> Result<Vec<transfer::DownloadFile>> {
    let mut files = encore_packages(targets, selection)?
        .iter()
        .map(Package::download_file)
        .collect::<Vec<_>>();
    if selection.nr {
        files.push(crate::neural_runtime::download_file(
            crate::neural_runtime::RECOMMENDED,
        )?);
    }
    Ok(files)
}
pub fn prepare_encore_sources(
    targets: &[core::DeploymentTarget],
    github: bool,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(transfer::Progress),
) -> Result<()> {
    prepare_encore_selected_sources(
        targets,
        crate::encore_components::Components::default(),
        github,
        cancel,
        progress,
    )
}
pub fn prepare_encore_selected_sources(
    targets: &[core::DeploymentTarget],
    selection: crate::encore_components::Components,
    github: bool,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(transfer::Progress),
) -> Result<()> {
    let packages = encore_packages(targets, selection)?;
    let mut files = packages
        .iter()
        .map(Package::download_file)
        .collect::<Vec<_>>();
    if selection.nr {
        files.push(crate::neural_runtime::download_file(
            crate::neural_runtime::RECOMMENDED,
        )?);
    }
    progress(transfer::Progress::plan(files));
    let nr_bytes = if selection.nr {
        crate::neural_runtime::archive_size(crate::neural_runtime::RECOMMENDED)?
    } else {
        0
    };
    let total = packages.iter().map(|p| p.bytes).sum::<u64>() + nr_bytes;
    let count = packages.len() + usize::from(selection.nr);
    let mut completed = 0;
    for (index, p) in packages.into_iter().enumerate() {
        let bytes = p.bytes;
        let label = format!("{} {}  {}/{}", p.kind, p.version, index + 1, count);
        prepare_package(p, github, cancel, &mut |mut p| {
            p.aggregate = Some((completed + p.completed.min(bytes), total));
            p.item = label.clone();
            progress(p);
        })?;
        completed += bytes;
    }
    if selection.nr {
        crate::neural_runtime::prepare(
            crate::neural_runtime::RECOMMENDED,
            github,
            cancel,
            &mut |mut p| {
                p.aggregate = Some((completed + p.completed.min(nr_bytes), total));
                p.item = format!(
                    "DLSSNR {}  {count}/{count}",
                    crate::neural_runtime::RECOMMENDED
                );
                progress(p);
            },
        )?;
    }
    Ok(())
}
pub fn can_add_encore_fg(target: &core::DeploymentTarget, e: &scanner::Evidence) -> bool {
    preflight_added_fg(target, Some(e)).is_ok()
}
pub fn complete_encore_runtimes(
    targets: &[core::DeploymentTarget],
    github: bool,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(transfer::Progress),
) -> Result<()> {
    complete_encore_selected(
        targets,
        crate::encore_components::Components::default(),
        github,
        cancel,
        progress,
    )
}
pub fn complete_encore_selected(
    targets: &[core::DeploymentTarget],
    selection: crate::encore_components::Components,
    github: bool,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(transfer::Progress),
) -> Result<()> {
    ensure!(!targets.is_empty(), "未选择游戏");
    let mut inventories = Vec::with_capacity(targets.len());
    for target in targets {
        ensure!(encore_200_installed(target)?, "请先安装 RTX Encore 2.0+");
        core::assert_target_stopped(target)?;
        let evidence = scanner::inspect_for_installation(&target.game_exe);
        ensure!(
            !evidence.limited,
            "组件检测未完成，请刷新后重试；不会向未知位置添加运行库"
        );
        inventories.push(evidence);
    }
    let mut planned = Vec::new();
    for kind in ["sr", "rr", "fg"] {
        if !selection.selected(kind) {
            continue;
        }
        let mut selected = Vec::new();
        for (target, evidence) in targets.iter().zip(&inventories) {
            let destinations = candidate_paths(target, kind, Some(evidence))?;
            if !destinations.is_empty() {
                let current = destinations
                    .iter()
                    .filter(|p| p.is_file())
                    .map(|p| win::file_version(p).map(|v| v.0))
                    .collect::<Result<Vec<_>>>()?;
                // A game update may have provided a newer runtime. Automatic
                // completion never downgrades it or pairs it with older plugins.
                if current
                    .iter()
                    .any(|v| version_numbers(v) > version_numbers("310.9.16"))
                {
                    continue;
                }
                selected.push(target.clone());
            }
        }
        if !selected.is_empty() {
            planned.push((kind, selected));
        }
    }
    let mut added = Vec::new();
    for (target, evidence) in targets.iter().zip(&inventories) {
        // Native integrations intentionally do not need an additional FG set.
        // A broken or externally changed managed set, however, is an error.
        if selection.added_fg
            && (evidence.frame_integration_paths.is_empty() || read(target, "encorefg")?.is_some())
        {
            preflight_added_fg(target, Some(evidence))?;
            added.push(target.clone());
        }
    }
    // All downloads succeed before the first runtime replacement.
    if selection.streamline {
        for (target, evidence) in targets.iter().zip(&inventories) {
            native_streamline_paths_from(target, evidence, |path| {
                core::pe64(path, true)?;
                Ok(win::file_version(path)?.0)
            })?;
        }
    }
    prepare_encore_selected_sources(targets, selection, github, cancel, progress)?;
    for (kind, selected) in planned {
        install_version(&selected, kind, "310.9.16", github, cancel, progress)?;
    }
    if !added.is_empty() {
        install_version(&added, "encorefg", "2.14.16", github, cancel, progress)?;
    }
    if selection.streamline {
        install_native_streamline(targets, github, cancel, progress)?;
    }
    if selection.nr {
        crate::neural_runtime::install_many(
            targets,
            crate::neural_runtime::RECOMMENDED,
            github,
            cancel,
            progress,
        )?;
    }
    Ok(())
}

/// Optional game-native components for a standard Dlssg installation.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum NativeComponent {
    SuperResolution,
    RayReconstruction,
    FrameGeneration,
    Streamline,
}
impl NativeComponent {
    pub const ALL: [Self; 4] = [
        Self::SuperResolution,
        Self::RayReconstruction,
        Self::FrameGeneration,
        Self::Streamline,
    ];
    pub fn kind(self) -> &'static str {
        match self {
            Self::SuperResolution => "sr",
            Self::RayReconstruction => "rr",
            Self::FrameGeneration => "fg",
            Self::Streamline => "streamline",
        }
    }
    pub fn version(self) -> &'static str {
        if self == Self::Streamline {
            NATIVE_STREAMLINE_VERSION
        } else {
            "310.9.16"
        }
    }
    pub fn download(self) -> Result<transfer::DownloadFile> {
        download_file(self.kind(), self.version())
    }
    fn destinations(
        self,
        target: &core::DeploymentTarget,
        e: &scanner::Evidence,
        incoming_miles_patch: Option<bool>,
    ) -> Result<Vec<PathBuf>> {
        ensure!(
            !e.limited,
            "组件检测未完成，请刷新后重试；不会向未知位置添加运行库"
        );
        let paths = if self == Self::Streamline {
            native_streamline_plan(target, e, incoming_miles_patch, |p| {
                core::pe64(p, true)?;
                Ok(win::file_version(p)?.0)
            })?
        } else {
            let mut paths = candidate_paths(target, self.kind(), Some(e))?;
            // Ignore optional destinations proposed by a previous Encore installation.
            paths.retain(|p| p.is_file());
            for path in &paths {
                core::pe64(path, true)?;
                let current = win::file_version(path)?.0;
                ensure!(
                    version_numbers(&current) <= version_numbers(self.version()),
                    "游戏运行库版本较新，已保留原版：{}",
                    path.display()
                );
            }
            paths
        };
        ensure!(!paths.is_empty(), "未检测到游戏自带的对应组件");
        Ok(paths)
    }
    pub fn unavailable(
        target: &core::DeploymentTarget,
        miles_patch: bool,
    ) -> BTreeMap<Self, String> {
        let evidence = scanner::inspect_for_installation(&target.game_exe);
        Self::ALL
            .into_iter()
            .filter_map(|component| {
                component
                    .destinations(target, &evidence, Some(miles_patch))
                    .err()
                    .map(|e| (component, format!("{e:#}")))
            })
            .collect()
    }
    fn journal(self) -> &'static str {
        if self == Self::Streamline {
            "fg"
        } else {
            self.kind()
        }
    }
    /// Download and preflight every selected component before writing the patch.
    pub fn prepare(
        self,
        targets: &[core::DeploymentTarget],
        miles_patch: bool,
        github: bool,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(transfer::Progress),
    ) -> Result<()> {
        let _cache = crate::cache::wait_for_operation(cancel, || {})?;
        let sources = prepare_package(
            version_package(self.kind(), self.version())?,
            github,
            cancel,
            progress,
        )?;
        for target in targets {
            ensure!(!cancel.load(Ordering::Relaxed), "下载已取消");
            let paths = self.destinations(
                target,
                &scanner::inspect_for_installation(&target.game_exe),
                Some(miles_patch),
            )?;
            plan_entries(target, self.journal(), &paths, &sources)?;
        }
        Ok(())
    }
    pub fn install(
        self,
        targets: &[core::DeploymentTarget],
        github: bool,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(transfer::Progress),
    ) -> Result<()> {
        update_native(
            targets,
            self,
            version_package(self.kind(), self.version())?,
            github,
            cancel,
            progress,
            true,
        )
    }
}

/// Explicit Streamline update, backed up in the existing FG journal.
pub fn install_native_streamline(
    targets: &[core::DeploymentTarget],
    github: bool,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(transfer::Progress),
) -> Result<()> {
    update_native(
        targets,
        NativeComponent::Streamline,
        bundled_package("streamline")?,
        github,
        cancel,
        progress,
        false,
    )
}

fn update_native(
    targets: &[core::DeploymentTarget],
    component: NativeComponent,
    selected: Package,
    github: bool,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(transfer::Progress),
    require_match: bool,
) -> Result<()> {
    let _cache = crate::cache::wait_for_operation(cancel, || {})?;
    let mut ordered = targets
        .iter()
        .map(|t| t.validate(true))
        .collect::<Result<Vec<_>>>()?;
    ordered.sort_by_key(|t| core::key(&t.directory));
    ordered.dedup_by_key(|t| core::key(&t.directory));
    let mut locks = Vec::new();
    let mut plans = Vec::new();
    let mut seen = BTreeSet::new();
    for t in &ordered {
        core::assert_target_stopped(t)?;
        locks.push(win::game_lock(&t.directory)?);
        let mut paths = if component == NativeComponent::Streamline {
            native_streamline_paths(t)?
        } else {
            component.destinations(t, &scanner::inspect_for_installation(&t.game_exe), None)?
        };
        paths.retain(|p| seen.insert(core::key(p)));
        if !paths.is_empty() {
            plans.push((t, paths));
        }
    }
    if plans.is_empty() {
        ensure!(!require_match, "未检测到可更新的游戏原生 Streamline 插件");
        return Ok(());
    }
    let sources = prepare_package(selected, github, cancel, progress)?;
    for (t, paths) in &plans {
        plan_entries(t, component.journal(), paths, &sources)?;
    }
    for (t, paths) in plans {
        ensure!(!cancel.load(Ordering::Relaxed), "下载已取消");
        install_locked(t, component.journal(), &paths, &sources)?;
    }
    Ok(())
}
/// Only when sharing a managed component: verify that its recorded package is
/// still the installed package. No DLLs are executed or uploaded.
pub fn installed_package_version(
    target: &core::DeploymentTarget,
    kind: &str,
) -> Result<Option<String>> {
    if kind == "streamline" {
        let paths = match native_streamline_paths(target) {
            Ok(paths) => paths,
            Err(_) => return Ok(None),
        };
        let dlls: Vec<_> = paths
            .iter()
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dll")))
            .collect();
        if dlls.is_empty() {
            return Ok(None);
        }
        for version in versions(kind) {
            let sdk = version_package(kind, &version)?;
            if dlls.iter().all(|p| {
                sdk.files.iter().any(|a| {
                    p.file_name()
                        .is_some_and(|n| n.eq_ignore_ascii_case(&a.name))
                        && matches(p, &a.sha256).unwrap_or(false)
                })
            }) {
                return Ok(Some(version));
            }
        }
        return Ok(None);
    }
    let Some(record) = read(target, kind)? else {
        if kind == "xemfg" && renodx::has_intel(target)? {
            return Ok(Some(renodx::INTEL_VERSION.to_owned()));
        }
        return Ok(None);
    };
    if !record.complete {
        return Ok(None);
    }
    for version in versions(kind) {
        let package = version_package(kind, &version)?;
        let dlls = package
            .files
            .iter()
            .filter(|a| a.name.ends_with(".dll"))
            .collect::<Vec<_>>();
        let mut same = true;
        for asset in dlls {
            let entry = record.entries.iter().find(|e| {
                std::path::Path::new(&e.path)
                    .file_name()
                    .is_some_and(|n| n.eq_ignore_ascii_case(&asset.name))
            });
            if let Some(entry) = entry {
                same &= entry.installed == asset.sha256
                    && matches(&destination(target, kind, entry)?, &asset.sha256)?;
            } else {
                same = false;
            }
        }
        if same {
            return Ok(Some(version));
        }
    }
    Ok(None)
}
fn prepare_package(
    p: Package,
    github: bool,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(transfer::Progress),
) -> Result<BTreeMap<String, PathBuf>> {
    let file = p.download_file();
    progress(transfer::Progress::plan(vec![file.clone()]));
    let root = core::no_links(
        &assets::cache_root()?
            .join("optional-runtimes")
            .join(&p.sha256),
    )?;
    fs::create_dir_all(&root)?;
    let _lock = win::game_lock(&root)?;
    let mut sources: Vec<_> = p
        .urls
        .iter()
        .map(|url| transfer::Source {
            name: if url.contains("github.com/") {
                "github"
            } else {
                "gitcode"
            }
            .into(),
            url: url.clone(),
        })
        .collect();
    sources.sort_by_key(|s| s.name != if github { "github" } else { "gitcode" });
    let zip_path = root.join("runtime.zip");
    let item = format!("{} {}", p.kind, p.version);
    transfer::download(
        &transfer::Request {
            sources,
            bytes: Some(p.bytes),
            sha256: Some(p.sha256),
            limit: LIMIT,
            metadata: false,
            policy: transfer::UrlPolicy::Official,
        },
        &zip_path,
        cancel,
        |mut p| {
            p.item = item.clone();
            p.file = Some(file.clone());
            progress(p)
        },
    )?;
    let mut zip = zip::ZipArchive::new(fs::File::open(zip_path)?)?;
    ensure!(zip.len() == p.files.len(), "运行库压缩包内容异常");
    let mut out = BTreeMap::new();
    for asset in p.files {
        ensure!(
            !asset.name.contains(['/', '\\']) && asset.bytes <= LIMIT,
            "运行库文件名无效"
        );
        let dest = core::no_links(&root.join(&asset.name))?;
        if !matches(&dest, &asset.sha256)? {
            ensure!(!dest.exists(), "运行库缓存已变化，请先清理缓存");
            let mut entry = zip.by_name(&asset.name)?;
            ensure!(
                entry.size() == asset.bytes
                    && !entry.is_dir()
                    && entry.unix_mode().is_none_or(|m| m & 0o170000 != 0o120000),
                "运行库文件异常"
            );
            let mut stage = tempfile::NamedTempFile::new_in(&root)?;
            std::io::copy(&mut (&mut entry).take(asset.bytes + 1), &mut stage)?;
            stage.as_file().sync_all()?;
            ensure!(
                stage.as_file().metadata()?.len() == asset.bytes
                    && core::digest(stage.path())? == asset.sha256,
                "运行库摘要不匹配"
            );
            if asset.name.ends_with(".dll") {
                core::pe64(stage.path(), true)?;
            }
            ensure!(!cancel.load(Ordering::Relaxed), "下载已取消");
            stage.persist_noclobber(&dest)?;
        }
        out.insert(asset.name, dest);
    }
    Ok(out)
}

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub kind: String,
    pub paths: Vec<PathBuf>,
    pub versions: BTreeSet<String>,
    /// All DLLs required by this component are physically present.
    pub present: bool,
    pub managed: bool,
    pub available: bool,
    /// Whether the installed scheme exposes this optional component, even when
    /// a native integration prevents installation.
    pub applicable: bool,
    pub warning: Option<String>,
    /// Read on the status worker, never from the UI render path.
    pub streamline: Vec<StreamlineStatus>,
}

#[derive(Clone, Debug)]
pub struct StreamlineStatus {
    pub directory: PathBuf,
    pub plugins: BTreeMap<String, String>,
    pub interposer: String,
    pub interposer_managed: bool,
}

fn streamline_status(
    target: &core::DeploymentTarget,
    evidence: &scanner::Evidence,
    tracked: &[PathBuf],
    mut version: impl FnMut(&Path) -> String,
) -> Result<Vec<StreamlineStatus>> {
    let added = read(target, "encorefg")?;
    let native = read(target, "fg")?;
    let mut folders = BTreeSet::new();
    for path in evidence.frame_integration_paths.iter().chain(tracked) {
        if path.file_name().is_some_and(|n| {
            let n = n.to_string_lossy().to_ascii_lowercase();
            n.starts_with("sl.") && n.ends_with(".dll")
        }) && let Some(folder) = path.parent()
        {
            // This set already has its own "added FG" status below.
            if !added.as_ref().is_some_and(|r| {
                r.entries.iter().any(|e| {
                    Path::new(&e.path)
                        .parent()
                        .is_some_and(|p| core::key(p) == core::key(folder))
                })
            }) {
                folders.insert(core::no_links(folder)?);
            }
        }
    }
    let mut groups = Vec::new();
    for directory in folders {
        let mut names = BTreeSet::new();
        if directory.is_dir() {
            for entry in fs::read_dir(&directory)? {
                let entry = entry?;
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if name.starts_with("sl.") && name.ends_with(".dll") && name != "sl.interposer.dll"
                {
                    names.insert(name);
                }
            }
        }
        for path in tracked {
            if path
                .parent()
                .is_some_and(|p| core::key(p) == core::key(&directory))
                && let Some(name) = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_ascii_lowercase())
                && STREAMLINE_PLUGINS.contains(&name.as_str())
            {
                names.insert(name);
            }
        }
        if names.contains("sl.dlss_g.dll") {
            names.extend(["sl.common.dll", "sl.pcl.dll", "sl.reflex.dll"].map(str::to_owned));
        }
        if names.contains("sl.dlss.dll") || names.contains("sl.dlss_d.dll") {
            names.insert("sl.common.dll".into());
        }
        let mut file_version = |name: &str| -> Result<String> {
            let path = core::no_links(&directory.join(name))?;
            Ok(if path.is_file() {
                version(&path)
            } else {
                "缺失".into()
            })
        };
        let plugins = names
            .into_iter()
            .map(|n| Ok((n.clone(), file_version(&n)?)))
            .collect::<Result<BTreeMap<_, _>>>()?;
        let interposer = file_version("sl.interposer.dll")?;
        let interposer_managed = native.as_ref().is_some_and(|r| {
            r.entries
                .iter()
                .any(|e| core::key(Path::new(&e.path)) == core::key(&directory.join(INTERPOSER)))
        });
        groups.push(StreamlineStatus {
            directory,
            plugins,
            interposer,
            interposer_managed,
        });
    }
    Ok(groups)
}

/// Presentation policy only; Status::available still gates installation.
/// Keep the 4.3.21 runtime entries visible, explaining unmet prerequisites.
/// Only the new Encore FG set follows installed ownership for visibility.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Hidden,
    Install,
    RestoreOnly,
}
pub fn access(kind: &str, statuses: &[&Status]) -> Access {
    if kind != "encorefg" || !statuses.is_empty() && statuses.iter().all(|s| s.applicable) {
        Access::Install
    } else if statuses.iter().any(|s| s.managed || s.applicable) {
        Access::RestoreOnly
    } else {
        Access::Hidden
    }
}

fn require_mfg_standalone(target: &core::DeploymentTarget) -> Result<bool> {
    let r = core::record(&target.directory)?.context("请先安装 MFG Unlocker 1.7+")?;
    target.validate_record(&r)?;
    if r.backend == crate::mfg_unlock::BACKEND && !r.cache_pending && !target.is_custom() {
        return Ok(true);
    }
    ensure!(
        r.backend == crate::rtxmfg::BACKEND
            && !r.cache_pending
            && r.upstream_version
                .as_deref()
                .or(r.payload_version.as_deref())
                .and_then(|v| semver::Version::parse(v).ok())
                .is_some_and(|v| v >= semver::Version::new(1, 7, 0)),
        "请先安装 MFG Unlocker 1.7+"
    );
    ensure!(
        !r.selected().iter().any(|p| p == crate::mfg_plugin::ENTRY),
        "OptiScaler 插件模式使用 OptiScaler 的 XeSS 运行库；此入口用于独立 XeMFG"
    );
    Ok(false)
}
fn paths(target: &core::DeploymentTarget, kind: &str) -> Result<Vec<PathBuf>> {
    paths_from(target, kind, None)
}
// Patch dependencies and game runtimes are different ownership domains. Check
// names even for manual installations, then consult journals for custom paths.
fn protected(target: &core::DeploymentTarget, root: &Path, path: &Path) -> Result<bool> {
    let path = core::no_links(path)?;
    ensure!(core::within(&path, root), "运行库路径超出游戏目录");
    if path
        .components()
        .skip(root.components().count())
        .any(|c| scanner::patch_runtime_directory(&c.as_os_str().to_string_lossy()))
    {
        return Ok(true);
    }
    let mut owners = path
        .ancestors()
        .skip(1)
        .take_while(|p| core::within(p, root))
        .map(Path::to_path_buf)
        .collect::<Vec<_>>();
    owners.push(target.directory.clone());
    owners.sort();
    owners.dedup();
    for directory in owners {
        if let Some(r) = core::record(&directory)?
            && r.hashes
                .keys()
                .any(|n| core::key(&directory.join(n)) == core::key(&path))
        {
            return Ok(true);
        }
    }
    Ok(false)
}
fn paths_from(
    target: &core::DeploymentTarget,
    kind: &str,
    evidence: Option<&scanner::Evidence>,
) -> Result<Vec<PathBuf>> {
    let paths = candidate_paths(target, kind, evidence)?;
    ensure!(
        !paths.is_empty(),
        "没有可更新的游戏运行库；补丁专用文件不在此处更新"
    );
    Ok(paths)
}
// Absence is distinct from unreadable files or invalid ownership records.
fn candidate_paths(
    target: &core::DeploymentTarget,
    kind: &str,
    evidence: Option<&scanner::Evidence>,
) -> Result<Vec<PathBuf>> {
    if kind == "streamline" {
        return match evidence {
            Some(e) => native_streamline_paths_from(target, e, |p| {
                core::pe64(p, true)?;
                Ok(win::file_version(p)?.0)
            }),
            None => native_streamline_paths(target),
        };
    }
    if kind == "encorefg" {
        return added_fg_paths(target, evidence);
    }
    if kind == "xemfg" {
        if require_mfg_standalone(target)? {
            return Ok(renodx::intel_paths(target));
        }
        return Ok(["libxess_fg.dll", "libxell.dll", "LICENSE.txt"]
            .iter()
            .map(|n| target.directory.join("RTXMFG-XeSS").join(n))
            .collect());
    }
    let name = filename(kind)?;
    let root = core::no_links(&scanner::installation_root(&target.game_exe))?;
    let mut found = evidence
        .map(|e| e.component_paths.clone())
        .unwrap_or_else(|| scanner::inspect_for_installation(&target.game_exe).component_paths);
    // A removed managed DLL still has a known destination and can be repaired.
    // Invalid journals are reported instead of being mistaken for absence.
    if let Some(record) = read(target, kind)? {
        for entry in &record.entries {
            found.push(destination(target, kind, entry)?);
        }
    }
    let local = target.directory.join(name);
    if local.is_file() {
        found.push(local);
    }
    found.retain(|p| {
        core::within(p, &root) && p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(name))
    });
    let mut eligible = Vec::new();
    for p in found {
        if !protected(target, &root, &p)? {
            eligible.push(p);
        }
    }
    let mut found = eligible;
    if kind == "fg"
        && let Some(r) = read(target, "encorefg")?
    {
        // The FG DLL belongs to a qualified six-file set. Never update only one
        // part through the ordinary native-DLSS updater.
        found.retain(|p| {
            !r.entries
                .iter()
                .any(|e| core::key(Path::new(&e.path)) == core::key(p))
        });
    }
    found.sort_by_key(|p| core::key(p));
    found.dedup_by_key(|p| core::key(p));
    if found.is_empty() && matches!(kind, "sr" | "rr") && encore_200_installed(target)? {
        let inspected;
        let e = if let Some(e) = evidence {
            e
        } else {
            inspected = scanner::inspect_for_installation(&target.game_exe);
            &inspected
        };
        ensure!(
            !e.limited,
            "组件检测未完成，请刷新后重试；不会向未知位置添加运行库"
        );
        if kind == "rr" || (!e.neural_input() && !e.super_resolution_plugin) {
            found.push(core::no_links(&target.directory.join(name))?);
        }
    }
    Ok(found)
}
pub(crate) fn encore_200_installed(target: &core::DeploymentTarget) -> Result<bool> {
    let Some(r) = core::record(&target.directory)? else {
        return Ok(false);
    };
    target.validate_record(&r)?;
    Ok(r.backend == crate::encore::BACKEND
        && !r.cache_pending
        && crate::encore::supports_200(
            r.upstream_version
                .as_deref()
                .or(r.payload_version.as_deref()),
        )
        && !crate::encore_upgrade::has_pending(&target.directory)?)
}
fn added_fg_paths(
    target: &core::DeploymentTarget,
    evidence: Option<&scanner::Evidence>,
) -> Result<Vec<PathBuf>> {
    ensure!(
        encore_200_installed(target)?,
        "此组件需要先安装 Encore 2.0+，仅用于无原生帧生成的游戏"
    );
    preflight_added_fg(target, evidence)
}
pub(crate) fn preflight_added_fg(
    target: &core::DeploymentTarget,
    evidence: Option<&scanner::Evidence>,
) -> Result<Vec<PathBuf>> {
    let inspected;
    let e = if let Some(e) = evidence {
        e
    } else {
        inspected = scanner::inspect_for_installation(&target.game_exe);
        &inspected
    };
    ensure!(
        !e.limited,
        "组件检测未完成，请刷新后重试；不会向未知位置添加运行库"
    );
    let prior = read(target, "encorefg")?;
    for p in &e.frame_integration_paths {
        // Streamline SR/Reflex files alone do not establish native FG. The
        // destination preflight below still refuses every unowned collision,
        // including an existing interposer/common plugin beside the game EXE.
        if p.file_name().is_some_and(|name| {
            let name = name.to_string_lossy().to_ascii_lowercase();
            name.starts_with("sl.") && name != "sl.dlss_g.dll"
        }) {
            continue;
        }
        let own = prior.as_ref().and_then(|r| {
            r.entries
                .iter()
                .find(|e| e.original.is_none() && core::key(Path::new(&e.path)) == core::key(p))
        });
        ensure!(
            own.is_some_and(|entry| matches(p, &entry.installed).unwrap_or(false)),
            "游戏已有原生帧生成；使用上方 DLSS 帧生成更新，无需添加第二套帧生成。"
        );
    }
    let directory = target.game_exe.parent().context("游戏目录无效")?;
    let mut paths = Vec::new();
    for name in ENCORE_FG_FILES {
        let p = core::no_links(&directory.join(name))?;
        if p.exists() {
            let own = prior.as_ref().and_then(|r| {
                r.entries
                    .iter()
                    .find(|e| core::key(Path::new(&e.path)) == core::key(&p))
            });
            ensure!(
                own.is_some_and(|entry| matches(&p, &entry.installed).unwrap_or(false)),
                "新增帧生成目标已存在外部文件，已保留：{}",
                p.display()
            );
        }
        paths.push(p);
    }
    Ok(paths)
}
/// Validate only the newly added paths; native features retain their previous
/// behavior. Called before the configured bytes replace the player's file.
pub(crate) fn validate_encore_features(
    target: &core::DeploymentTarget,
    bytes: &[u8],
) -> Result<()> {
    let values = crate::encore::read(bytes)?;
    let on = |key: &str| values.get(key).is_some_and(|v| v == "1");
    if on("nrWithoutGameDlss") {
        ensure!(
            crate::neural_runtime::inspect(target).present,
            "请先在 DLSS/XeSS 运行库中安装 DLSSNR，再启用无原生 DLSS 游戏的 NR"
        );
    }
    if on("dlssWithoutGameDlss")
        && values
            .get("dlssWithoutGameDlssEngine")
            .is_some_and(|v| v == "dlss")
    {
        ensure!(
            scanner::inspect(&target.game_exe).neural_input()
                || target.directory.join("nvngx_dlss.dll").is_file(),
            "请先在 DLSS/XeSS 运行库中安装 DLSS 超分辨率，再启用新增超分"
        );
    }
    if on("frameGenerationWithoutGameFg") {
        ensure!(
            !on("smoothMotionEnabled"),
            "新增帧生成不能与 Smooth Motion 同时开启，请关闭其中一项"
        );
        if values
            .get("frameGenerationEngine")
            .is_none_or(|v| v != "xefg")
        {
            preflight_added_fg(target, None)?;
            let p = bundled_package("encorefg")?;
            let dir = target.game_exe.parent().context("游戏目录无效")?;
            for f in p.files.iter().filter(|f| f.name.ends_with(".dll")) {
                ensure!(
                    matches(&dir.join(&f.name), &f.sha256)?,
                    "请先安装新增 DLSS 帧生成的完整组件（Streamline 2.14.16 + DLSS-G 310.9.16）"
                );
            }
        } else {
            // XeFG uses Encore's private Intel set, not an extra Streamline
            // interposer. SR-only Streamline is not native frame generation.
            let mut e = scanner::inspect_for_installation(&target.game_exe);
            ensure!(
                !e.limited,
                "组件检测未完成，请刷新后重试；不会向未知位置添加运行库"
            );
            if let Some(own) = read(target, "encorefg")? {
                e.frame_integration_paths.retain(|p| {
                    !own.entries.iter().any(|entry| {
                        entry.original.is_none()
                            && core::key(Path::new(&entry.path)) == core::key(p)
                            && matches(p, &entry.installed).unwrap_or(false)
                    })
                });
                e.frame_generation = false;
            }
            ensure!(
                !e.native_frame_generation(),
                "游戏已有原生帧生成，请使用原生引擎，不要开启新增帧生成"
            );
        }
    }
    Ok(())
}
fn root(target: &core::DeploymentTarget, kind: &str) -> Result<PathBuf> {
    if !matches!(
        kind,
        yanyun::KIND | opti_streamline::KIND | opti_accel::KIND | renodx::KIND
    ) {
        filename(kind)?;
    }
    core::no_links(&target.directory.join(OWN).join(kind))
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    schema: u8,
    #[serde(default)]
    complete: bool,
    game: String,
    directory: String,
    kind: String,
    entries: Vec<Entry>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    path: String,
    installed: String,
    previous: Option<String>,
    original: Option<String>,
}
impl Entry {
    fn matches_private_asset(&self, asset: &Asset) -> bool {
        self.original.is_none()
            && self.previous.as_ref().is_none_or(|h| h == &self.installed)
            && self.installed == asset.sha256
            && Path::new(&self.path)
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case(&asset.name))
    }
}
// An interrupted private installation still records its entire plan before
// writing. During removal the host may already be gone. Check against the
// shipped manifests, never just the hashes supplied by ownership.json.
fn validate_opti_plan(
    target: &core::DeploymentTarget,
    kind: &str,
    entries: &[Entry],
) -> Result<()> {
    match kind {
        opti_accel::KIND => opti_accel::validate_receipt(target, entries),
        opti_streamline::KIND => opti_streamline::validate_receipt(entries),
        _ => Ok(()),
    }
}
// Windows addresses may come from launcher manifests with '/' separators or
// different casing. Normalize identity without canonicalize(), which would
// follow links and require a still-existing game EXE during recovery.
fn same_record_path(recorded: &str, current: &Path) -> Result<bool> {
    let recorded = Path::new(recorded);
    Ok(recorded.is_absolute()
        && core::key(&core::no_links(recorded)?) == core::key(&core::no_links(current)?))
}
fn record_path(path: &Path) -> Result<String> {
    let path = core::no_links(path)?.to_string_lossy().into_owned();
    Ok(if cfg!(windows) {
        path.replace('/', "\\")
    } else {
        path
    })
}
fn destination(target: &core::DeploymentTarget, kind: &str, entry: &Entry) -> Result<PathBuf> {
    let p = core::no_links(Path::new(&entry.path))?;
    if kind == renodx::KIND {
        ensure!(
            renodx::valid_destination(target, &p, entry)?,
            "MFG Unlock Streamline 路径无效"
        );
        return Ok(p);
    }
    if kind == "xemfg" && renodx::intel_destination(target, &p) {
        ensure!(renodx::valid_intel_entry(&p, entry)?, "XeSS 运行库版本不符");
        return Ok(p);
    }
    if kind == opti_accel::KIND {
        ensure!(
            opti_accel::valid_destination(target, &p),
            "SR/RR 扩展路径无效"
        );
        return Ok(p);
    }
    if kind == opti_streamline::KIND {
        ensure!(
            opti_streamline::valid_destination(target, &p),
            "OptiScaler Streamline 路径无效"
        );
        return Ok(p);
    }
    if kind == yanyun::KIND {
        ensure!(
            yanyun::valid_destination(target, &p),
            "燕云组件恢复路径无效"
        );
        return Ok(p);
    }
    let valid_name = p.file_name().is_some_and(|n| {
        if kind == "encorefg" {
            ENCORE_FG_FILES.iter().any(|s| n.eq_ignore_ascii_case(s))
        } else if kind == "xemfg" {
            ["libxess_fg.dll", "libxell.dll", "LICENSE.txt"]
                .iter()
                .any(|s| n.eq_ignore_ascii_case(s))
        } else if kind == "fg" {
            n.eq_ignore_ascii_case("nvngx_dlssg.dll")
                || (n.eq_ignore_ascii_case(INTERPOSER)
                    && entry.original.is_some()
                    && target.game_exe.file_name().is_some_and(|e| {
                        e.eq_ignore_ascii_case("MilesMorales.exe")
                            || scanner::is_nixxes_reporter(&target.game_exe)
                    })
                    && p.parent()
                        .zip(target.game_exe.parent())
                        .is_some_and(|(a, b)| core::key(a) == core::key(b)))
                || STREAMLINE_PLUGINS
                    .iter()
                    .any(|name| n.eq_ignore_ascii_case(name))
                || n.eq_ignore_ascii_case(STREAMLINE_LICENSE)
        } else {
            n.eq_ignore_ascii_case(filename(kind).unwrap_or(""))
        }
    });
    ensure!(
        valid_name
            && if kind == "encorefg" {
                p.parent()
                    .zip(target.game_exe.parent())
                    .is_some_and(|(a, b)| core::key(a) == core::key(b))
            } else if kind == "xemfg" {
                p.parent().is_some_and(|parent| {
                    core::key(parent) == core::key(&target.directory.join("RTXMFG-XeSS"))
                })
            } else {
                core::within(
                    &p,
                    &core::no_links(&scanner::installation_root(&target.game_exe))?,
                )
            },
        "运行库恢复路径超出当前游戏范围"
    );
    Ok(p)
}
fn read(target: &core::DeploymentTarget, kind: &str) -> Result<Option<Record>> {
    let p = core::no_links(&root(target, kind)?.join("ownership.json"))?;
    if !p.exists() {
        return Ok(None);
    }
    ensure!(p.metadata()?.len() <= JOURNAL_LIMIT, "运行库记录过大");
    let r: Record = serde_json::from_slice(&fs::read(p)?)?;
    ensure!(
        r.schema == 1
            && same_record_path(&r.game, &target.game_exe)?
            && same_record_path(&r.directory, &target.directory)?
            && r.kind == kind
            && !r.entries.is_empty()
            && r.entries.len() <= 128,
        "运行库记录不属于当前游戏"
    );
    let mut seen = BTreeSet::new();
    for e in &r.entries {
        let p = destination(target, kind, e)?;
        ensure!(seen.insert(core::key(&p)), "运行库记录存在重复文件");
        for hash in [Some(&e.installed), e.previous.as_ref(), e.original.as_ref()]
            .into_iter()
            .flatten()
        {
            ensure!(
                hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
                "运行库记录摘要无效"
            );
        }
    }
    validate_opti_plan(target, kind, &r.entries)?;
    Ok(Some(r))
}
fn matches(path: &Path, hash: &str) -> Result<bool> {
    let p = core::no_links(path)?;
    Ok(p.is_file() && p.metadata()?.len() <= LIMIT && core::digest(&p)? == hash)
}
fn accepted(path: &Path, entry: &Entry) -> Result<bool> {
    if !path.exists() {
        return Ok(true);
    }
    for hash in [
        Some(&entry.installed),
        entry.previous.as_ref(),
        entry.original.as_ref(),
    ]
    .into_iter()
    .flatten()
    {
        if matches(path, hash)? {
            return Ok(true);
        }
    }
    Ok(false)
}
pub fn inspect(target: &core::DeploymentTarget, kind: &str) -> Status {
    inspect_with(target, kind, None)
}
pub fn inspect_all(target: &core::DeploymentTarget) -> Vec<Status> {
    let evidence = scanner::inspect(&target.game_exe);
    KINDS
        .iter()
        .map(|kind| inspect_with(target, kind, Some(&evidence)))
        .collect()
}
fn inspect_with(
    target: &core::DeploymentTarget,
    kind: &str,
    evidence: Option<&scanner::Evidence>,
) -> Status {
    let mut s = Status {
        kind: kind.into(),
        applicable: match kind {
            "encorefg" => encore_200_installed(target).unwrap_or(false),
            "xemfg" => require_mfg_standalone(target).is_ok(),
            _ => true,
        },
        ..Default::default()
    };
    let result = (|| -> Result<()> {
        let journal = if kind == "streamline" { "fg" } else { kind };
        if let Some(r) = read(target, journal)? {
            s.paths = r
                .entries
                .iter()
                .filter(|e| entry_in_component(kind, e))
                .map(|e| PathBuf::from(&e.path))
                .collect();
            s.managed = !s.paths.is_empty();
            if s.managed && !r.complete {
                s.warning = Some("运行库安装未完成，可恢复原件后重试。".into());
            }
        }
        let paths = if kind == "streamline" {
            candidate_paths(target, kind, evidence)
        } else {
            paths_from(target, kind, evidence)
        };
        match paths {
            Ok(p) => {
                s.available = !p.is_empty();
                if kind == "streamline" && p.is_empty() {
                    s.applicable = false;
                }
                s.paths.extend(p);
                s.paths.sort_by_key(|p| core::key(p));
                s.paths.dedup_by_key(|p| core::key(p));
            }
            Err(e) => {
                s.warning = Some(format!("{e:#}"));
            }
        }
        s.present = dll_set_present(kind, &s.paths);
        if kind == "encorefg" && s.available && s.warning.is_none() {
            s.warning = Some("实验性组件：仅添加运行库，不自动启用。请在参数设置中选择引擎，并关闭 Smooth Motion。".into());
        }
        for p in &s.paths {
            if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dll"))
                && p.is_file()
                && (kind != "fg"
                    || p.file_name()
                        .is_some_and(|n| n.eq_ignore_ascii_case("nvngx_dlssg.dll")))
            {
                s.versions.insert(
                    win::file_version(p)
                        .map(|v| v.0)
                        .unwrap_or_else(|_| "版本未知".into()),
                );
            }
        }
        if kind == "streamline" {
            let owned_evidence;
            let evidence = match evidence {
                Some(e) => e,
                None => {
                    owned_evidence = scanner::inspect(&target.game_exe);
                    &owned_evidence
                }
            };
            let details = streamline_status(target, evidence, &s.paths, |p| {
                win::file_version(p)
                    .map(|v| v.0)
                    .unwrap_or_else(|_| "版本未知".into())
            });
            match details {
                Ok(groups) => s.streamline = groups,
                Err(error) => {
                    // Optional detail inspection must not change install policy.
                    // The existing install-time preflight still checks all paths.
                    s.warning
                        .get_or_insert_with(|| format!("Streamline: {error:#}"));
                }
            }
        }
        Ok(())
    })();
    if let Err(e) = result {
        s.warning = Some(format!("{e:#}"));
        s.available = false;
    }
    s
}
fn dll_set_present(kind: &str, paths: &[PathBuf]) -> bool {
    if kind == "encorefg" {
        ENCORE_FG_FILES
            .iter()
            .filter(|n| n.ends_with(".dll"))
            .all(|name| {
                paths.iter().any(|p| {
                    p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(name)) && p.is_file()
                })
            })
    } else if kind == "xemfg" {
        ["libxess_fg.dll", "libxell.dll"].iter().all(|name| {
            paths
                .iter()
                .any(|p| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(name)) && p.is_file())
        })
    } else {
        let dlls: Vec<_> = paths
            .iter()
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dll")))
            .collect();
        !dlls.is_empty() && dlls.iter().all(|p| p.is_file())
    }
}
fn replace(source: &Path, destination: &Path) -> Result<()> {
    copy_runtime(source, destination, CopyMode::Install)
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum CopyMode {
    Install,
    Backup,
    Restore,
}
// Keep the original write time on the verified backup itself. The journal
// stays readable by older clients, including when ownership moves between
// two game executables. Never infer a timestamp from untrusted journal text.
fn copy_runtime(source: &Path, destination: &Path, mode: CopyMode) -> Result<()> {
    let destination = core::no_links(destination)?;
    fs::create_dir_all(destination.parent().context("运行库目录无效")?)?;
    core::no_links(&destination)?;
    let mut temp = tempfile::NamedTempFile::new_in(destination.parent().unwrap())?;
    let mut input = fs::File::open(core::no_links(source)?)?;
    std::io::copy(&mut input, &mut temp)?;
    if mode != CopyMode::Install {
        temp.as_file().set_modified(input.metadata()?.modified()?)?;
    }
    temp.as_file().sync_all()?;
    ensure!(
        core::digest(temp.path())? == core::digest(source)?,
        "运行库暂存校验失败"
    );
    if mode == CopyMode::Backup {
        temp.persist_noclobber(destination)?;
    } else {
        temp.persist(destination)?;
    }
    Ok(())
}
fn source_for<'a>(
    kind: &str,
    path: &Path,
    sources: &'a BTreeMap<String, PathBuf>,
) -> Result<&'a PathBuf> {
    let name = path.file_name().context("运行库名称无效")?;
    if kind == "xemfg" && name.eq_ignore_ascii_case(renodx::INTEL_LICENSE) {
        return sources.get("LICENSE.txt").context("运行库包缺少文件");
    }
    sources
        .iter()
        .find(|(n, _)| name.eq_ignore_ascii_case(n.as_str()))
        .map(|(_, p)| p)
        .context("运行库包缺少文件")
}

fn private_directory(kind: &str) -> Option<&'static str> {
    match kind {
        opti_streamline::KIND => Some(opti_streamline::DIRECTORY),
        renodx::KIND => Some(crate::mfg_unlock::PRIVATE),
        _ => None,
    }
}

fn plan_entries(
    target: &core::DeploymentTarget,
    kind: &str,
    destinations: &[PathBuf],
    sources: &BTreeMap<String, PathBuf>,
) -> Result<Vec<Entry>> {
    core::assert_target_stopped(target)?;
    let folder = root(target, kind)?;
    let prior = read(target, kind)?;
    if kind == "xemfg"
        && destinations
            .iter()
            .any(|p| renodx::intel_destination(target, p))
    {
        renodx::intel_preflight(target)?;
        let pinned = bundled_package("xemfg")?;
        for asset in pinned.files {
            ensure!(
                matches(
                    sources.get(&asset.name).context("运行库包缺少文件")?,
                    &asset.sha256
                )?,
                "XeSS 运行库版本不符"
            );
        }
    }
    ensure!(
        prior.is_some() || !folder.exists(),
        "发现未完成的运行库备份，请保留并检查"
    );
    let mut entries = Vec::new();
    for p in destinations {
        let p = core::no_links(p)?;
        if !matches!(
            kind,
            "xemfg" | opti_streamline::KIND | renodx::KIND | opti_accel::KIND
        ) {
            ensure!(
                !protected(
                    target,
                    &core::no_links(&scanner::installation_root(&target.game_exe))?,
                    &p
                )?,
                "此文件属于补丁专用运行库，请更新完整适配方案"
            );
        }
        let source = source_for(kind, &p, sources)?;
        let existing = prior.as_ref().and_then(|r| {
            r.entries
                .iter()
                .find(|e| core::key(Path::new(&e.path)) == core::key(&p))
        });
        if matches!(
            kind,
            "encorefg" | opti_streamline::KIND | renodx::KIND | opti_accel::KIND
        ) && p.exists()
        {
            // Recheck after downloading too: another mod/game update may have
            // created this file since the initial no-native-FG preflight.
            ensure!(
                existing.is_some_and(
                    |e| e.original.is_none() && matches(&p, &e.installed).unwrap_or(false)
                ),
                "新增帧生成目标已有外部文件，已保留：{}",
                p.display()
            );
        }
        if let Some(e) = existing {
            ensure!(
                accepted(&p, e)?,
                "运行库被其他程序修改，已保留：{}",
                p.display()
            );
            if let Some(h) = &e.original {
                ensure!(
                    matches(&folder.join(format!("{h}.bak")), h)?,
                    "运行库原始备份损坏"
                );
            }
        }
        ensure!(
            !p.exists() || (p.is_file() && p.metadata()?.len() <= LIMIT),
            "运行库文件类型或大小异常"
        );
        let before = if p.exists() {
            Some(core::digest(&p)?)
        } else {
            None
        };
        entries.push(Entry {
            path: record_path(&p)?,
            installed: core::digest(source)?,
            previous: before.clone(),
            original: existing.map(|e| e.original.clone()).unwrap_or(before),
        });
    }
    // Keep prior paths if a game update changed which folder the scanner finds.
    if let Some(prior) = prior {
        for mut e in prior.entries {
            if !entries
                .iter()
                .any(|n| core::key(Path::new(&n.path)) == core::key(Path::new(&e.path)))
            {
                e.path = record_path(Path::new(&e.path))?;
                entries.push(e);
            }
        }
    }
    ensure!(entries.len() <= 128, "运行库文件数量超出限制");
    for e in &entries {
        destination(target, kind, e)?;
    }
    validate_opti_plan(target, kind, &entries)?;
    Ok(entries)
}
fn install_locked(
    target: &core::DeploymentTarget,
    kind: &str,
    destinations: &[PathBuf],
    sources: &BTreeMap<String, PathBuf>,
) -> Result<()> {
    install_locked_with(target, kind, destinations, sources, replace)
}

fn write_receipt(folder: &Path, record: &Record) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(record)?;
    ensure!(bytes.len() as u64 <= JOURNAL_LIMIT, "运行库记录过大");
    let mut temp = tempfile::NamedTempFile::new_in(core::no_links(folder)?)?;
    temp.write_all(&bytes)?;
    temp.as_file().sync_all()?;
    temp.persist(core::no_links(&folder.join("ownership.json"))?)?;
    Ok(())
}

// Publish the first set of backups and its journal together. A failed backup
// must not leave a live folder without a receipt, which would block a retry.
fn stage_intent(folder: &Path, record: &Record, first: bool) -> Result<()> {
    let stage = if first {
        let parent = folder.parent().context("运行库目录无效")?;
        fs::create_dir_all(core::no_links(parent)?)?;
        Some(
            tempfile::Builder::new()
                .prefix(".prepare-")
                .tempdir_in(core::no_links(parent)?)?,
        )
    } else {
        None
    };
    let pending = stage.as_ref().map_or(folder, |dir| dir.path());
    for e in &record.entries {
        if let Some(h) = &e.original {
            let backup = core::no_links(&pending.join(format!("{h}.bak")))?;
            if !backup.try_exists()? {
                copy_runtime(Path::new(&e.path), &backup, CopyMode::Backup)?;
            }
            ensure!(matches(&backup, h)?, "运行库备份校验失败");
        }
    }
    write_receipt(pending, record)?;
    if let Some(stage) = stage {
        ensure!(
            !core::no_links(folder)?.try_exists()?,
            "发现未完成的运行库备份，请保留并检查"
        );
        fs::rename(stage.path(), folder)?;
        let _ = stage.keep();
    }
    Ok(())
}

fn install_locked_with(
    target: &core::DeploymentTarget,
    kind: &str,
    destinations: &[PathBuf],
    sources: &BTreeMap<String, PathBuf>,
    mut write_file: impl FnMut(&Path, &Path) -> Result<()>,
) -> Result<()> {
    let entries = plan_entries(target, kind, destinations, sources)?;
    let prior = read(target, kind)?;
    let previous_complete = prior.as_ref().is_some_and(|r| r.complete);
    let folder = root(target, kind)?;
    let mut record = Record {
        schema: 1,
        complete: false,
        game: record_path(&target.game_exe)?,
        directory: record_path(&target.directory)?,
        kind: kind.into(),
        entries,
    };
    // Persist intent before replacement. An interrupted batch can always restore
    // originals; never delete its journal after only some files were written.
    stage_intent(&folder, &record, prior.is_none())?;
    let result = (|| -> Result<()> {
        if kind == yanyun::KIND && prior.is_none() {
            yanyun::snapshot_log(target, &folder)?;
        }
        if kind == opti_accel::KIND && prior.is_none() {
            opti_accel::mark_created_dirs(target, &folder)?;
        }
        if let Some(subdir) = private_directory(kind)
            && prior.is_none()
            && !core::no_links(&target.directory.join(subdir))?.try_exists()?
        {
            core::write_new(&folder.join("created-streamline-directory"), b"")?;
        }
        for p in destinations {
            core::assert_target_stopped(target)?;
            let e = record
                .entries
                .iter()
                .find(|e| core::key(Path::new(&e.path)) == core::key(p))
                .unwrap();
            ensure!(
                match &e.previous {
                    Some(h) => matches(p, h)?,
                    None => !p.exists(),
                },
                "运行库在操作期间发生变化：{}",
                p.display()
            );
            if matches!(kind, opti_streamline::KIND | opti_accel::KIND)
                && e.previous.as_ref() == Some(&e.installed)
            {
                // Resume an interrupted install without overwriting its verified files.
                continue;
            }
            write_file(source_for(kind, p, sources)?, p)?;
        }
        Ok(())
    })();
    if let Err(error) = result {
        // The batch already holds sibling directory locks (non-reentrant on
        // Linux). Roll back this install's own intent, without transferring
        // ownership to peers or trying to acquire their locks again.
        remove_locked_impl(target, kind, false, Some(previous_complete), |entry| {
            destinations
                .iter()
                .any(|p| core::key(p) == core::key(Path::new(&entry.path)))
        })
        .context(format!("安装失败：{error:#}；恢复未完成，请保留备份"))?;
        return Err(error.context("运行库安装失败，已恢复原件"));
    }
    record.complete = true;
    write_receipt(&folder, &record)
}
pub fn install_many(
    targets: &[core::DeploymentTarget],
    kind: &str,
    github: bool,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(transfer::Progress),
) -> Result<()> {
    install_version(targets, kind, &recommended(kind), github, cancel, progress)
}
pub fn install_version(
    targets: &[core::DeploymentTarget],
    kind: &str,
    version: &str,
    github: bool,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(transfer::Progress),
) -> Result<()> {
    // Resolve once before starting the operation; a background catalog refresh
    // cannot change the bytes selected by the user midway through a download.
    if kind == renodx::KIND {
        ensure!(
            version == renodx::VERSION,
            "MFG Unlock Streamline 版本不匹配"
        );
        return renodx::install_for_games(targets, github, cancel, progress);
    }
    let selected = if kind == "xemfg" && targets.iter().any(|t| renodx::is_host(t).unwrap_or(false))
    {
        ensure!(version == renodx::INTEL_VERSION, "XeSS 运行库版本不符");
        bundled_package("xemfg")?
    } else {
        version_package(kind, version)?
    };
    progress(transfer::Progress::plan(vec![selected.download_file()]));
    if kind == "streamline" {
        return update_native(
            targets,
            NativeComponent::Streamline,
            selected,
            github,
            cancel,
            progress,
            true,
        );
    }
    install_many_with(targets, kind, cancel, || {
        prepare_package(selected, github, cancel, progress)
    })
}
fn install_many_with(
    targets: &[core::DeploymentTarget],
    kind: &str,
    cancel: &AtomicBool,
    prepare_source: impl FnOnce() -> Result<BTreeMap<String, PathBuf>>,
) -> Result<()> {
    filename(kind)?;
    ensure!(!targets.is_empty(), "未选择游戏");
    let _cache = crate::cache::wait_for_operation(cancel, || {})?;
    let mut ordered = targets
        .iter()
        .map(|t| t.validate(true))
        .collect::<Result<Vec<_>>>()?;
    ordered.sort_by_key(|t| core::key(&t.directory));
    ordered.dedup_by_key(|t| core::key(&t.directory));
    let mut locks = Vec::new();
    let mut plans = Vec::new();
    let mut seen = BTreeSet::new();
    for t in &ordered {
        core::assert_target_stopped(t)?;
        locks.push(win::game_lock(&t.directory)?);
        let mut ps = paths(t, kind)?;
        ps.retain(|p| seen.insert(core::key(p)));
        if !ps.is_empty() {
            plans.push((t, ps));
        }
    }
    let sources = prepare_source()?;
    // Detect an existing conflict in any directory before changing the first.
    for (t, ps) in &plans {
        plan_entries(t, kind, ps, &sources)?;
    }
    for (t, ps) in plans {
        ensure!(!cancel.load(Ordering::Relaxed), "下载已取消");
        install_locked(t, kind, &ps, &sources).with_context(|| {
            format!(
                "运行库安装未完成；请刷新状态，可使用恢复按钮：{}",
                t.directory.display()
            )
        })?;
    }
    Ok(())
}
pub fn remove_locked(target: &core::DeploymentTarget, kind: &str) -> Result<()> {
    remove_locked_impl(target, kind, true, None, |_| true)
}

fn entry_in_component(kind: &str, entry: &Entry) -> bool {
    let fg = Path::new(&entry.path)
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("nvngx_dlssg.dll"));
    match kind {
        "fg" => fg,
        "streamline" => !fg,
        _ => true,
    }
}
fn remove_locked_impl(
    target: &core::DeploymentTarget,
    kind: &str,
    share: bool,
    previous_complete: Option<bool>,
    include: impl Fn(&Entry) -> bool,
) -> Result<()> {
    let Some(mut r) = read(target, kind)? else {
        return Ok(());
    };
    core::assert_target_stopped(target)?;
    let folder = root(target, kind)?;
    let (selected, retained): (Vec<_>, Vec<_>) = std::mem::take(&mut r.entries)
        .into_iter()
        .partition(include);
    if selected.is_empty() {
        return Ok(());
    }
    r.entries = selected;
    let rtxmfg_subfolder = kind == "xemfg"
        && r.entries.iter().any(|entry| {
            Path::new(&entry.path)
                .parent()
                .is_some_and(|p| core::key(p) == core::key(&target.directory.join("RTXMFG-XeSS")))
        });
    let shared = if share {
        SharedRemoval::prepare(target, kind, &r)?
    } else {
        SharedRemoval {
            entries: BTreeMap::new(),
            peers: vec![],
            _locks: vec![],
        }
    };
    // A legacy second owner sometimes only copied N over the identical N.
    // After the first owner restored O its record may already be gone. Retire
    // this no-op journal without touching O (or any later external update).
    let noops: BTreeSet<_> = r
        .entries
        .iter()
        .filter(|e| {
            r.complete && e.original.as_ref() == Some(&e.installed) && e.previous == e.original
        })
        .map(|e| core::key(Path::new(&e.path)))
        .collect();
    for e in &r.entries {
        let p = destination(target, kind, e)?;
        ensure!(
            shared.entries.contains_key(&core::key(&p))
                || noops.contains(&core::key(&p))
                || accepted(&p, e)?,
            "运行库已被其他程序修改，保留文件及备份：{}",
            p.display()
        );
        if let Some(h) = &e.original {
            ensure!(
                matches(&folder.join(format!("{h}.bak")), h)?,
                "运行库原件备份损坏"
            );
        }
    }
    // Transfer the earliest verified original before deleting any owner's
    // journal. Other renderers keep their runtime until the last owner leaves.
    shared.persist(kind)?;
    if kind == yanyun::KIND {
        yanyun::restore_log(target, &folder, r.complete)?;
    }
    for e in &r.entries {
        core::assert_target_stopped(target)?;
        let p = destination(target, kind, e)?;
        if shared.entries.contains_key(&core::key(&p)) || noops.contains(&core::key(&p)) {
            continue;
        }
        ensure!(accepted(&p, e)?, "运行库在恢复期间已变化");
        if let Some(h) = &e.original {
            copy_runtime(&folder.join(format!("{h}.bak")), &p, CopyMode::Restore)?;
        } else if p.exists() {
            fs::remove_file(p)?;
        }
    }
    let removed_backups: BTreeSet<_> = r
        .entries
        .iter()
        .filter_map(|e| e.original.clone())
        .collect();
    r.entries = retained;
    if let Some(complete) = previous_complete {
        r.complete = complete;
    }
    if r.entries.is_empty() {
        if kind == opti_accel::KIND {
            opti_accel::clean_dirs(target, &folder)?;
        }
        if let Some(subdir) = private_directory(kind) {
            let marker = core::no_links(&folder.join("created-streamline-directory"))?;
            if marker.try_exists()? {
                let directory = core::no_links(&target.directory.join(subdir))?;
                if directory.is_dir() && fs::read_dir(&directory)?.next().is_none() {
                    fs::remove_dir(directory)?;
                }
                fs::remove_file(marker)?;
            }
        }
        if kind == yanyun::KIND {
            yanyun::forget_log(&folder)?;
        }
        fs::remove_file(folder.join("ownership.json"))?;
    } else {
        core::atomic_json(&folder.join("ownership.json"), &r)?;
    }
    for h in removed_backups
        .iter()
        .filter(|h| !r.entries.iter().any(|e| e.original.as_ref() == Some(*h)))
    {
        fs::remove_file(core::no_links(&folder.join(format!("{h}.bak")))?)?;
    }
    let _ = fs::remove_dir(&folder);
    let _ = fs::remove_dir(target.directory.join(OWN));
    if kind == "xemfg" && rtxmfg_subfolder {
        let _ = fs::remove_dir(core::no_links(&target.directory.join("RTXMFG-XeSS"))?);
    }
    Ok(())
}

struct SharedOriginal {
    original: Option<String>,
    backup: Option<PathBuf>,
    current: Option<String>,
}
struct SharedRemoval {
    entries: BTreeMap<String, SharedOriginal>,
    peers: Vec<(core::DeploymentTarget, Record)>,
    // Held through journal transfer and removal. Locks fail fast on contention.
    _locks: Vec<win::GameLock>,
}
impl SharedRemoval {
    fn prepare(target: &core::DeploymentTarget, kind: &str, record: &Record) -> Result<Self> {
        let mut plan = Self {
            entries: BTreeMap::new(),
            peers: vec![],
            _locks: vec![],
        };
        if !matches!(kind, "sr" | "rr" | "fg") {
            return Ok(plan);
        }
        let installation = core::key(&scanner::installation_root(&target.game_exe));
        let mut seen = BTreeSet::from([core::key(&target.directory)]);
        for exe in &target.guard_exes {
            // Only explicit library siblings with the same installation root
            // may share ownership. Never discover/adopt unrelated game files.
            let peer = core::DeploymentTarget::for_game(exe);
            if core::key(&scanner::installation_root(exe)) != installation
                || !seen.insert(core::key(&peer.directory))
                || !root(&peer, kind)?.join("ownership.json").exists()
            {
                continue;
            }
            let peer = peer.validate(false)?;
            plan._locks.push(win::game_lock(&peer.directory)?);
            core::assert_target_stopped(&peer)?;
            if let Some(r) = read(&peer, kind)? {
                plan.peers.push((peer, r));
            }
        }
        for e in &record.entries {
            let path = destination(target, kind, e)?;
            let key = core::key(&path);
            let mut owners = vec![(target, e)];
            for (peer, r) in &plan.peers {
                for other in &r.entries {
                    if core::key(&destination(peer, kind, other)?) == key {
                        owners.push((peer, other));
                    }
                }
            }
            if owners.len() == 1 {
                continue;
            }
            let mut accepted_current = false;
            for (owner, entry) in &owners {
                accepted_current |= accepted(&path, entry)?;
                if let Some(hash) = &entry.original {
                    ensure!(
                        matches(&root(owner, kind)?.join(format!("{hash}.bak")), hash)?,
                        "共享运行库原件备份损坏，已保留记录：{}",
                        path.display()
                    );
                }
            }
            ensure!(
                accepted_current,
                "运行库已被其他程序修改，保留文件及备份：{}",
                path.display()
            );
            // Legacy per-directory installs form O -> N1 -> N2 (including
            // N1 -> N1 no-ops). Resolve one connected, unambiguous original.
            let mut originals: BTreeSet<_> =
                owners.iter().map(|(_, e)| e.original.clone()).collect();
            for (_, entry) in &owners {
                for hash in std::iter::once(&entry.installed).chain(entry.previous.as_ref()) {
                    if entry.original.as_ref() != Some(hash) {
                        originals.remove(&Some(hash.clone()));
                    }
                }
            }
            ensure!(
                originals.len() == 1,
                "共享运行库备份关系不明确，已保留文件及记录：{}",
                path.display()
            );
            let original = originals.into_iter().next().unwrap();
            let mut connected = BTreeSet::from([original.clone()]);
            loop {
                let before = connected.len();
                for (_, entry) in &owners {
                    if connected.contains(&entry.original) {
                        connected.insert(Some(entry.installed.clone()));
                        if let Some(hash) = &entry.previous {
                            connected.insert(Some(hash.clone()));
                        }
                    }
                }
                if connected.len() == before {
                    break;
                }
            }
            ensure!(
                owners.iter().all(|(_, e)| connected.contains(&e.original)),
                "共享运行库备份链不完整，已保留文件及记录：{}",
                path.display()
            );
            let backup = original
                .as_ref()
                .map(|hash| {
                    let (owner, _) = owners.iter().find(|(_, e)| e.original == original).unwrap();
                    Ok::<_, anyhow::Error>(root(owner, kind)?.join(format!("{hash}.bak")))
                })
                .transpose()?;
            let current = if path.exists() {
                Some(core::digest(&path)?)
            } else {
                None
            };
            plan.entries.insert(
                key,
                SharedOriginal {
                    original,
                    backup,
                    current,
                },
            );
        }
        Ok(plan)
    }
    fn persist(&self, kind: &str) -> Result<()> {
        for (peer, record) in &self.peers {
            let mut updated = record.clone();
            let mut old_backups = BTreeSet::new();
            let mut changed = false;
            let folder = root(peer, kind)?;
            for entry in &mut updated.entries {
                let Some(shared) = self.entries.get(&core::key(Path::new(&entry.path))) else {
                    continue;
                };
                if let Some(hash) = &entry.original {
                    old_backups.insert(hash.clone());
                }
                if let (Some(hash), Some(source)) = (&shared.original, &shared.backup) {
                    let backup = core::no_links(&folder.join(format!("{hash}.bak")))?;
                    if !backup.exists() {
                        copy_runtime(source, &backup, CopyMode::Backup)?;
                    }
                    ensure!(matches(&backup, hash)?, "共享运行库备份校验失败");
                }
                entry.original = shared.original.clone();
                entry.previous = shared.current.clone();
                changed = true;
            }
            if changed {
                core::assert_target_stopped(peer)?;
                core::atomic_json(&folder.join("ownership.json"), &updated)?;
                for hash in old_backups {
                    if !updated
                        .entries
                        .iter()
                        .any(|e| e.original.as_ref() == Some(&hash))
                    {
                        let backup = core::no_links(&folder.join(format!("{hash}.bak")))?;
                        if matches(&backup, &hash)? {
                            fs::remove_file(backup)?;
                        }
                    }
                }
            }
        }
        Ok(())
    }
}
pub fn remove_many(targets: &[core::DeploymentTarget], kind: &str) -> Result<()> {
    let mut errors = Vec::new();
    for t in targets {
        let r = (|| {
            let t = t.validate(false)?;
            let _lock = win::game_lock(&t.directory)?;
            let journal = if kind == "streamline" { "fg" } else { kind };
            remove_locked_impl(&t, journal, true, None, |entry| {
                entry_in_component(kind, entry)
            })
        })();
        if let Err(e) = r {
            errors.push(format!("{}：{e:#}", t.directory.display()));
        }
    }
    ensure!(errors.is_empty(), "{}", errors.join("\n"));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_fg_selection_does_not_implicitly_download_streamline() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let t = target(&tmp.path().join("Game"))?;
        fs::write(t.directory.join("nvngx_dlssg.dll"), b"native FG")?;
        fs::write(t.directory.join("sl.common.dll"), b"original native plugin")?;
        let targets = std::slice::from_ref(&t);
        let selected = crate::encore_components::Components::default();
        assert!(
            !encore_packages(targets, selected)?
                .iter()
                .any(|p| p.kind == "streamline" || p.kind == "encorefg")
        );
        let only_patch = crate::encore_components::Components {
            patch: true,
            sr: false,
            rr: false,
            fg: false,
            nr: false,
            intel: false,
            streamline: false,
            added_fg: false,
        };
        assert!(encore_selected_download_files(targets, only_patch)?.is_empty());
        assert_eq!(download_files(targets, "fg", "310.9.16")?.len(), 1);
        assert_eq!(
            fs::read(t.directory.join("sl.common.dll"))?,
            b"original native plugin"
        );
        Ok(())
    }
    #[test]
    fn sr_only_streamline_repairs_common_and_restores_without_adding_fg() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let t = target(&tmp.path().join("Game"))?;
        let folder = t.directory.join("Plugins/SuperResolution");
        fs::create_dir_all(&folder)?;
        let plugin = folder.join("sl.dlss.dll");
        fs::write(&plugin, b"original SR plugin")?;
        let evidence = scanner::Evidence {
            frame_integration_paths: vec![plugin.clone()],
            ..Default::default()
        };
        let status = streamline_status(&t, &evidence, &[], |_| "2.14.16".into())?;
        assert_eq!(status[0].plugins["sl.common.dll"], "缺失");
        let paths = native_streamline_paths_from(&t, &evidence, |_| Ok("2.14.16".into()))?;
        assert!(paths.contains(&folder.join("sl.common.dll")));
        assert!(!paths.iter().any(|p| p.ends_with("sl.interposer.dll")
            || p.ends_with("sl.dlss_g.dll")
            || p.ends_with("nvngx_dlssg.dll")));
        let source = tmp.path().join("sources");
        fs::create_dir_all(&source)?;
        let mut files = BTreeMap::new();
        for name in ["sl.dlss.dll", "sl.common.dll", STREAMLINE_LICENSE] {
            let p = source.join(name);
            fs::write(&p, format!("new {name}"))?;
            files.insert(name.into(), p);
        }
        install_locked(&t, "fg", &paths, &files)?;
        assert!(folder.join("sl.common.dll").exists());
        remove_locked(&t, "fg")?;
        assert_eq!(fs::read(&plugin)?, b"original SR plugin");
        assert!(!folder.join("sl.common.dll").exists());
        assert!(!folder.join(STREAMLINE_LICENSE).exists());
        Ok(())
    }

    #[test]
    fn fg_only_update_retains_old_plugin_backups_until_restore() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let t = target(&tmp.path().join("Game"))?;
        let folder = &t.directory;
        for name in ["nvngx_dlssg.dll", "sl.common.dll", "sl.interposer.dll"] {
            fs::write(folder.join(name), format!("original {name}"))?;
        }
        let e = scanner::inspect(&t.game_exe);
        let mut paths = native_streamline_paths_from(&t, &e, |_| Ok("2.12.128".into()))?;
        paths.push(folder.join("nvngx_dlssg.dll"));
        let mut src = sources(&tmp.path().join("sources"), "fg")?;
        for name in STREAMLINE_PLUGINS.into_iter().chain([STREAMLINE_LICENSE]) {
            let p = tmp.path().join("sources").join(name);
            fs::write(&p, format!("new {name}"))?;
            src.insert(name.into(), p);
        }
        install_locked(&t, "fg", &paths, &src)?;
        let plugins = fs::read(folder.join("sl.common.dll"))?;
        let fg = folder.join("nvngx_dlssg.dll");
        install_locked(
            &t,
            "fg",
            &[fg],
            &sources(&tmp.path().join("fg-only"), "fg")?,
        )?;
        assert_eq!(fs::read(folder.join("sl.common.dll"))?, plugins);
        remove_locked(&t, "fg")?;
        for name in ["nvngx_dlssg.dll", "sl.common.dll", "sl.interposer.dll"] {
            assert_eq!(
                fs::read(folder.join(name))?,
                format!("original {name}").as_bytes()
            );
        }
        Ok(())
    }
    #[test]
    fn native_status_distinguishes_plugins_missing_dependencies_and_interposer() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let t = target(&tmp.path().join("Game"))?;
        let folder = t.directory.join("Engine/Plugins/Streamline/Binaries/Win64");
        fs::create_dir_all(&folder)?;
        for name in ["sl.interposer.dll", "sl.common.dll", "sl.dlss_g.dll"] {
            fs::write(folder.join(name), b"original")?;
        }
        let evidence = scanner::inspect(&t.game_exe);
        let groups = streamline_status(&t, &evidence, &[], |p| {
            if p.ends_with("sl.interposer.dll") {
                "2.7.30"
            } else {
                "2.14.16"
            }
            .into()
        })?;
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].interposer, "2.7.30");
        assert_eq!(groups[0].plugins["sl.common.dll"], "2.14.16");
        assert_eq!(groups[0].plugins["sl.reflex.dll"], "缺失");
        assert_eq!(groups[0].plugins["sl.pcl.dll"], "缺失");
        assert!(!groups[0].plugins.contains_key("sl.interposer.dll"));
        assert_eq!(fs::read(folder.join("sl.interposer.dll"))?, b"original");
        Ok(())
    }
    #[test]
    fn native_streamline_updates_plugins_in_place_and_restores_originals() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let t = target(&tmp.path().join("Game"))?;
        let folder = t
            .directory
            .join("Engine/Plugins/NVIDIA/Streamline/Binaries/Win64");
        fs::create_dir_all(&folder)?;
        let originals = [
            "nvngx_dlssg.dll",
            "sl.interposer.dll",
            "sl.common.dll",
            "sl.dlss_g.dll",
            "sl.deepdvc.dll",
            "sl.directsr.dll",
        ];
        for name in originals {
            fs::write(folder.join(name), format!("original {name}"))?;
        }
        let e = scanner::inspect(&t.game_exe);
        let mut ps = native_streamline_paths_from(&t, &e, |_| Ok("2.7.30.0".into()))?;
        assert!(ps.iter().all(|p| p.parent() == Some(folder.as_path())));
        assert!(!ps.contains(&folder.join("sl.interposer.dll")));
        assert!(
            ps.contains(&folder.join("sl.reflex.dll")),
            "missing dependencies added at the native provider"
        );
        ps.push(folder.join("nvngx_dlssg.dll"));
        let mut src = sources(&tmp.path().join("sources"), "fg")?;
        for name in STREAMLINE_PLUGINS.into_iter().chain([STREAMLINE_LICENSE]) {
            let path = tmp.path().join("sources").join(name);
            fs::write(&path, format!("new {name}"))?;
            src.insert(name.into(), path);
        }
        for boundary in 0..ps.len() {
            let mut writes = 0;
            assert!(
                install_locked_with(&t, "fg", &ps, &src, |s, d| {
                    if writes == boundary {
                        anyhow::bail!("injected failure");
                    }
                    writes += 1;
                    replace(s, d)
                })
                .is_err()
            );
            for name in originals {
                assert_eq!(
                    fs::read(folder.join(name))?,
                    format!("original {name}").as_bytes()
                );
            }
            assert!(!folder.join("sl.reflex.dll").exists());
        }
        install_locked(&t, "fg", &ps, &src)?;
        install_locked(&t, "fg", &ps, &src)?;
        assert_eq!(
            fs::read(folder.join("sl.interposer.dll"))?,
            b"original sl.interposer.dll"
        );
        assert!(!t.directory.join("sl.interposer.dll").exists());
        fs::remove_file(folder.join("sl.common.dll"))?;
        fs::remove_file(folder.join("nvngx_dlssg.dll"))?;
        let evidence = scanner::inspect(&t.game_exe);
        let mut repair = native_streamline_paths_from(&t, &evidence, |_| Ok("2.14.16".into()))?;
        repair.extend(candidate_paths(&t, "fg", Some(&evidence))?);
        assert!(repair.contains(&folder.join("sl.common.dll")));
        assert!(repair.contains(&folder.join("nvngx_dlssg.dll")));
        install_locked(&t, "fg", &repair, &src)?;
        remove_many(std::slice::from_ref(&t), "streamline")?;
        assert_eq!(
            fs::read(folder.join("sl.common.dll"))?,
            b"original sl.common.dll"
        );
        assert_eq!(
            fs::read(folder.join("nvngx_dlssg.dll"))?,
            fs::read(&src["nvngx_dlssg.dll"])?
        );
        assert!(
            read(&t, "fg")?
                .unwrap()
                .entries
                .iter()
                .all(|e| entry_in_component("fg", e))
        );
        install_locked(&t, "fg", &repair, &src)?;
        remove_many(std::slice::from_ref(&t), "fg")?;
        assert_eq!(
            fs::read(folder.join("nvngx_dlssg.dll"))?,
            b"original nvngx_dlssg.dll"
        );
        assert_eq!(
            fs::read(folder.join("sl.common.dll"))?,
            b"new sl.common.dll"
        );
        install_locked(&t, "fg", &repair, &src)?;
        remove_locked(&t, "fg")?;
        for name in originals {
            assert_eq!(
                fs::read(folder.join(name))?,
                format!("original {name}").as_bytes()
            );
        }
        assert!(!folder.join("sl.reflex.dll").exists());
        assert!(!folder.join(STREAMLINE_LICENSE).exists());
        Ok(())
    }
    #[test]
    fn miles_native_interposer_is_opt_in_and_recoverable() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let apps = tmp.path().join("steamapps");
        let base = target(&apps.join("common/Miles"))?;
        let exe = base.directory.join("MilesMorales.exe");
        fs::rename(&base.game_exe, &exe)?;
        let t = core::DeploymentTarget::for_game(&exe);
        let interposer = t.directory.join(INTERPOSER);
        let fg_plugin = t.directory.join("sl.dlss_g.dll");
        fs::write(&interposer, b"original native entry")?;
        fs::write(&fg_plugin, b"original FG plugin")?;
        let evidence = scanner::inspect(&exe);
        let paths =
            |planned| native_streamline_plan(&t, &evidence, planned, |_| Ok("2.4.0.0".into()));
        assert!(!paths(Some(true))?.contains(&interposer));
        fs::write(
            apps.join("appmanifest_1817190.acf"),
            "\"appid\" \"1817190\"\n\"installdir\" \"Miles\"",
        )?;
        assert!(!paths(None)?.contains(&interposer));
        assert!(!paths(Some(false))?.contains(&interposer));
        assert!(paths(Some(true))?.contains(&interposer));
        assert!(
            native_streamline_plan(&t, &evidence, Some(true), |p| Ok(
                if p.ends_with(INTERPOSER) {
                    "2.15.0"
                } else {
                    "2.4.0"
                }
                .into()
            ))
            .is_err()
        );

        let nested = t.directory.join("Other");
        fs::create_dir(&nested)?;
        fs::write(nested.join(INTERPOSER), b"other entry")?;
        fs::write(nested.join("sl.dlss_g.dll"), b"other plugin")?;
        let mut nested_evidence = evidence.clone();
        nested_evidence
            .frame_integration_paths
            .push(nested.join("sl.dlss_g.dll"));
        assert!(
            !native_streamline_plan(&t, &nested_evidence, Some(true), |_| Ok("2.4.0".into()))?
                .contains(&nested.join(INTERPOSER))
        );
        fs::remove_file(&fg_plugin)?;
        assert!(!paths(Some(true))?.contains(&interposer));
        fs::write(&fg_plugin, b"original FG plugin")?;

        let dll = t.directory.join("nvngx_dlssg.dll");
        fs::write(&dll, b"original FG")?;
        let update = paths(Some(true))?;
        let mut sdk = sources(&tmp.path().join("sdk"), "fg")?;
        for path in &update {
            let name = path.file_name().unwrap().to_str().unwrap();
            let source = tmp.path().join("sdk").join(name);
            fs::write(&source, format!("updated {name}"))?;
            sdk.insert(name.to_owned(), source);
        }
        for remove_plugins_first in [true, false] {
            install_locked(&t, "fg", std::slice::from_ref(&dll), &sdk)?;
            install_locked(&t, "fg", &update, &sdk)?;
            assert_eq!(fs::read(&interposer)?, b"updated sl.interposer.dll");
            assert!(
                streamline_status(&t, &evidence, &[], |_| "2.14.16".into())?
                    .iter()
                    .any(|g| g.interposer_managed)
            );
            if remove_plugins_first {
                remove_many(std::slice::from_ref(&t), "streamline")?;
                assert_eq!(fs::read(&interposer)?, b"original native entry");
                assert_ne!(fs::read(&dll)?, b"original FG");
            }
            remove_locked(&t, "fg")?;
            assert_eq!(fs::read(&interposer)?, b"original native entry");
            assert_eq!(fs::read(&dll)?, b"original FG");
            assert_eq!(fs::read(&fg_plugin)?, b"original FG plugin");
            assert_eq!(fs::read(nested.join(INTERPOSER))?, b"other entry");
        }
        Ok(())
    }
    #[test]
    fn native_streamline_preserves_game_neural_and_latewarp_plugins() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let t = target(&tmp.path().join("Game"))?;
        let folder = t.directory.join("Streamline");
        fs::create_dir(&folder)?;
        for name in [
            "sl.dlss_nr.dll",
            "sl.latewarp.dll",
            "nvngx_dlssnr.dll",
            "sl.common.dll",
        ] {
            fs::write(folder.join(name), format!("original {name}"))?;
        }
        let evidence = scanner::inspect(&t.game_exe);
        let plan = |extra: &str| {
            native_streamline_paths_from(&t, &evidence, |p| {
                Ok(if p.ends_with("sl.common.dll") {
                    "2.7.30"
                } else {
                    extra
                }
                .into())
            })
        };
        assert!(plan("2.15.0.0").is_err());
        assert!(plan("2.12.0.0").is_err());
        let paths = plan("2.14.16.0")?;
        let mut files = BTreeMap::new();
        for name in ["sl.common.dll", STREAMLINE_LICENSE] {
            let src = tmp.path().join(name);
            fs::write(&src, format!("new {name}"))?;
            files.insert(name.into(), src);
        }
        install_locked(&t, "fg", &paths, &files)?;
        assert_eq!(
            fs::read(folder.join("sl.common.dll"))?,
            b"new sl.common.dll"
        );
        remove_many(std::slice::from_ref(&t), "streamline")?;
        for name in [
            "sl.dlss_nr.dll",
            "sl.latewarp.dll",
            "nvngx_dlssnr.dll",
            "sl.common.dll",
        ] {
            assert_eq!(
                fs::read(folder.join(name))?,
                format!("original {name}").as_bytes()
            );
        }
        Ok(())
    }
    #[test]
    fn native_streamline_refuses_incomplete_scan_unknown_plugins_and_downgrades() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let t = target(&tmp.path().join("Game"))?;
        fs::write(t.directory.join("sl.common.dll"), b"native plugin")?;
        let mut e = scanner::inspect(&t.game_exe);
        assert!(native_streamline_paths_from(&t, &e, |_| Ok("3.0.0.0".into())).is_err());
        fs::write(t.directory.join("sl.custom.dll"), b"unrecognized plugin")?;
        assert!(native_streamline_paths_from(&t, &e, |_| Ok("2.7.30.0".into())).is_err());
        fs::remove_file(t.directory.join("sl.custom.dll"))?;
        e.limited = true;
        assert!(native_streamline_paths_from(&t, &e, |_| Ok("2.7.30.0".into())).is_err());
        assert_eq!(
            fs::read(t.directory.join("sl.common.dll"))?,
            b"native plugin"
        );
        Ok(())
    }
    #[test]
    #[ignore = "publication smoke test: downloads one small FG ZIP per public source without cache"]
    fn published_runtime_downloads_without_cache() -> Result<()> {
        let p = package("fg")?;
        let tmp = tempfile::tempdir()?;
        for (i, url) in p.urls.iter().enumerate() {
            let name = if url.contains("github.com/") {
                "github"
            } else {
                "gitcode"
            };
            let start = std::time::Instant::now();
            let path = tmp.path().join(format!("{i}.zip"));
            ensure!(!path.exists(), "download target must start without a cache");
            transfer::download(
                &transfer::Request {
                    sources: vec![transfer::Source {
                        name: name.into(),
                        url: url.clone(),
                    }],
                    bytes: Some(p.bytes),
                    sha256: Some(p.sha256.clone()),
                    limit: LIMIT,
                    metadata: false,
                    policy: transfer::UrlPolicy::Official,
                },
                &path,
                &AtomicBool::new(false),
                &mut |_: transfer::Progress| {},
            )?;
            let archive = zip::ZipArchive::new(fs::File::open(&path)?)?;
            ensure!(archive.len() == p.files.len(), "invalid runtime archive");
            println!(
                "{name}: {} bytes, SHA256 verified, {:.2}s",
                p.bytes,
                start.elapsed().as_secs_f64()
            );
        }
        Ok(())
    }
    #[test]
    #[ignore = "requires RTXFG_RUNTIME_ARCHIVES; checks only four new local ZIPs, no network or DLL execution"]
    fn local_runtime_packages_extract_offline_install_and_restore() -> Result<()> {
        let archives = PathBuf::from(
            std::env::var_os("RTXFG_RUNTIME_ARCHIVES").context("runtime ZIP directory required")?,
        );
        if std::env::var_os("RTXFG_RUNTIME_TEST_CHILD").is_none() {
            let tmp = tempfile::tempdir()?;
            let out=std::process::Command::new(std::env::current_exe()?)
                .args(["--exact","runtime_files::tests::local_runtime_packages_extract_offline_install_and_restore","--ignored","--nocapture"])
                .env("LOCALAPPDATA",tmp.path().join("appdata")).env("RTXFG_RUNTIME_TEST_CHILD","1").output()?;
            ensure!(
                out.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            return Ok(());
        }
        let tmp = tempfile::tempdir()?;
        let t = target(&tmp.path().join("Game"))?;
        let mut hashes = BTreeMap::new();
        for name in core::deployment_names(crate::rtxmfg::BACKEND, &["version.dll".into()])? {
            let p = t.directory.join(&name);
            fs::write(&p, b"synthetic MFG")?;
            hashes.insert(name, core::digest(&p)?);
        }
        core::atomic_json(
            &t.directory.join(core::OWN).join(core::MARKER),
            &serde_json::json!({"schema":3,"backend":crate::rtxmfg::BACKEND,"scheme_id":crate::rtxmfg_upgrade::SCHEME,"payload_version":"1.7.0","proxy":"version.dll","hashes":hashes}),
        )?;
        for kind in ["sr", "rr", "fg", "xemfg"] {
            let p = package(kind)?;
            let name = p.urls[0].rsplit('/').next().unwrap();
            let zip = archives.join(name);
            ensure!(
                zip.metadata()?.len() == p.bytes && core::digest(&zip)? == p.sha256,
                "new archive mismatch"
            );
            let cache = assets::cache_root()?
                .join("optional-runtimes")
                .join(&p.sha256);
            fs::create_dir_all(&cache)?;
            fs::copy(zip, cache.join("runtime.zip"))?;
            let dest = t.directory.join(filename(kind)?);
            if kind != "xemfg" {
                fs::write(&dest, b"original game runtime")?;
            }
            let mut phases = Vec::new();
            install_many(
                std::slice::from_ref(&t),
                kind,
                false,
                &AtomicBool::new(false),
                &mut |p| phases.push(p.phase),
            )?;
            let r = read(&t, kind)?.unwrap();
            assert!(r.complete);
            for e in &r.entries {
                assert!(matches(Path::new(&e.path), &e.installed)?);
            }
            // A valid cache must not start any transfer.
            assert!(!phases.contains(&transfer::Phase::Downloading));
            remove_many(std::slice::from_ref(&t), kind)?;
            if kind != "xemfg" {
                assert_eq!(fs::read(dest)?, b"original game runtime");
            } else {
                assert!(!t.directory.join("RTXMFG-XeSS").exists());
            }
        }
        Ok(())
    }
    fn target(root: &Path) -> Result<core::DeploymentTarget> {
        fs::create_dir_all(root)?;
        let mut pe = vec![0; 512];
        pe[..2].copy_from_slice(b"MZ");
        pe[60..64].copy_from_slice(&128u32.to_le_bytes());
        pe[128..132].copy_from_slice(b"PE\0\0");
        pe[132..134].copy_from_slice(&0x8664u16.to_le_bytes());
        pe[148..150].copy_from_slice(&240u16.to_le_bytes());
        pe[150..152].copy_from_slice(&2u16.to_le_bytes());
        pe[152..154].copy_from_slice(&0x20bu16.to_le_bytes());
        let exe = root.join("Game.exe");
        fs::write(&exe, pe)?;
        core::DeploymentTarget::for_game(&exe).validate(true)
    }
    #[test]
    #[ignore = "needs a local, verified Encore FG cache, no network"]
    fn private_streamline_resume_after_last_copy_preserves_unowned_sets() -> Result<()> {
        let kind = opti_streamline::KIND;
        let p = bundled_package("encorefg")?;
        let cache = assets::cache_root()?
            .join("optional-runtimes")
            .join(p.sha256);
        let mut contents = BTreeMap::new();
        for a in p.files.iter().filter(|a| a.name.ends_with(".dll")) {
            contents.insert(
                format!("{}/{}", opti_streamline::DIRECTORY, a.name),
                fs::read(cache.join(&a.name))?,
            );
        }
        let (_tmp, component) = opti_streamline::Component::take_verified(&mut contents)?;
        let tmp = tempfile::tempdir()?;
        let t = target(&tmp.path().join("Game"))?;
        let private = t.directory.join(opti_streamline::DIRECTORY);
        let journal = root(&t, kind)?.join("ownership.json");
        component.install_locked(&t)?;
        assert!(opti_streamline::installed(&t)?);
        let mut intent = read(&t, kind)?.unwrap();
        intent.complete = false;
        let file = PathBuf::from(&intent.entries[0].path);
        let stamp = file.metadata()?.modified()?;
        core::atomic_json(&journal, &intent)?;
        assert!(!opti_streamline::installed(&t)?);
        component.install_locked(&t)?;
        assert!(
            opti_streamline::installed(&t)?,
            "completed all writes but lost the journal"
        );
        assert_eq!(file.metadata()?.modified()?, stamp);
        core::atomic_json(&journal, &intent)?;
        fs::remove_file(&file)?;
        component.install_locked(&t)?;
        assert!(opti_streamline::installed(&t)?);
        remove_locked(&t, kind)?;
        assert!(!journal.exists() && !private.exists());

        // An identical set placed by someone else is never ours to uninstall.
        fs::create_dir_all(&private)?;
        for a in p.files.iter().filter(|a| a.name.ends_with(".dll")) {
            fs::copy(cache.join(&a.name), private.join(&a.name))?;
        }
        component.install_locked(&t)?;
        remove_locked(&t, kind)?;
        assert!(!journal.exists());
        for a in p.files.iter().filter(|a| a.name.ends_with(".dll")) {
            assert!(matches(&private.join(&a.name), &a.sha256)?);
        }
        Ok(())
    }
    #[test]
    fn private_opti_receipt_cannot_claim_unrelated_bytes_even_when_incomplete() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let t = target(tmp.path())?;
        for (kind, subdir, file) in [
            (
                opti_accel::KIND,
                "OptiScaler/dlssg_sm86/dlssg_sm86/rr",
                "rr_kernels.dll",
            ),
            (
                opti_streamline::KIND,
                "OptiScaler/streamline",
                "sl.common.dll",
            ),
        ] {
            let dir = t.directory.join(subdir);
            fs::create_dir_all(&dir)?;
            let path = dir.join(file);
            fs::write(&path, b"existing third-party file")?;
            let rec = Record {
                schema: 1,
                complete: false,
                game: record_path(&t.game_exe)?,
                directory: record_path(&t.directory)?,
                kind: kind.into(),
                entries: vec![Entry {
                    path: record_path(&path)?,
                    installed: core::digest(&path)?,
                    original: None,
                    previous: None,
                }],
            };
            let folder = root(&t, kind)?;
            fs::create_dir_all(&folder)?;
            let receipt = folder.join("ownership.json");
            core::atomic_json(&receipt, &rec)?;
            assert!(read(&t, kind).is_err(), "{kind}");
            assert!(remove_locked(&t, kind).is_err());
            assert!(receipt.is_file());
            assert_eq!(fs::read(&path)?, b"existing third-party file");
        }
        Ok(())
    }
    #[test]
    fn legacy_runtime_entries_stay_visible_and_added_fg_retains_ownership_gate() {
        let hidden = Status::default();
        let installed = Status {
            applicable: true,
            ..Default::default()
        };
        let leftover = Status {
            managed: true,
            ..Default::default()
        };
        assert_eq!(access("encorefg", &[]), Access::Hidden);
        assert_eq!(access("encorefg", &[&hidden]), Access::Hidden);
        assert_eq!(access("encorefg", &[&installed]), Access::Install);
        assert_eq!(access("encorefg", &[&leftover]), Access::RestoreOnly);
        assert_eq!(
            access("encorefg", &[&installed, &hidden]),
            Access::RestoreOnly
        );
        for kind in ["sr", "rr", "fg", "xemfg"] {
            assert_eq!(access(kind, &[]), Access::Install);
            assert_eq!(access(kind, &[&hidden]), Access::Install);
            assert_eq!(access(kind, &[&installed, &hidden]), Access::Install);
            assert_eq!(access(kind, &[&leftover]), Access::Install);
            assert!(
                !hidden.available,
                "a visible entry cannot authorize installation"
            );
        }
    }
    #[test]
    fn xemfg_visibility_uses_record_version_and_loading_mode() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let t = target(&tmp.path().join("Game"))?;
        assert!(!inspect_with(&t, "xemfg", None).applicable);
        for (version, proxy, pending, applicable) in [
            ("1.6.1", "version.dll", false, false),
            ("1.7.0", "version.dll", false, true),
            ("1.7.0", crate::mfg_plugin::ENTRY, false, false),
            ("1.7.0", "version.dll", true, false),
        ] {
            let hashes: BTreeMap<_, _> =
                core::deployment_names(crate::rtxmfg::BACKEND, &[proxy.into()])?
                    .into_iter()
                    .map(|name| (name, "0".repeat(64)))
                    .collect();
            core::atomic_json(
                &t.directory.join(core::OWN).join(core::MARKER),
                &serde_json::json!({
                    "schema":3, "backend":crate::rtxmfg::BACKEND,
                    "scheme_id":crate::rtxmfg_upgrade::SCHEME, "payload_version":version,
                    "proxy":proxy, "cache_pending":pending, "hashes":hashes
                }),
            )?;
            assert_eq!(
                inspect_with(&t, "xemfg", None).applicable,
                applicable,
                "{version} {proxy} {pending}"
            );
            assert!(!inspect_with(&t, "encorefg", None).applicable);
        }
        Ok(())
    }
    fn sources(dir: &Path, kind: &str) -> Result<BTreeMap<String, PathBuf>> {
        fs::create_dir_all(dir)?;
        let names = if kind == "encorefg" {
            ENCORE_FG_FILES.to_vec()
        } else if kind == "xemfg" {
            vec!["libxess_fg.dll", "libxell.dll", "LICENSE.txt"]
        } else {
            vec![filename(kind)?]
        };
        names
            .into_iter()
            .map(|n| {
                let p = dir.join(n);
                fs::write(&p, format!("synthetic new {n}"))?;
                Ok((n.into(), p))
            })
            .collect()
    }
    #[test]
    fn added_fg_is_a_complete_owned_set_and_never_a_native_fg_update() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let t = target(&tmp.path().join("Game"))?;
        let s = sources(&tmp.path().join("sources"), "encorefg")?;
        let ps = preflight_added_fg(&t, None)?;
        install_locked(&t, "encorefg", &ps, &s)?;
        assert!(dll_set_present("encorefg", &ps));
        assert!(
            paths(&t, "fg").is_err(),
            "never replace a member independently"
        );
        assert_eq!(preflight_added_fg(&t, None)?, ps);
        fs::remove_file(t.directory.join("sl.reflex.dll"))?;
        assert!(!dll_set_present("encorefg", &ps));
        install_locked(&t, "encorefg", &ps, &s)?;
        fs::write(t.directory.join("sl.pcl.dll"), b"foreign edit")?;
        assert!(preflight_added_fg(&t, None).is_err());
        assert!(remove_locked(&t, "encorefg").is_err());
        assert_eq!(fs::read(t.directory.join("sl.pcl.dll"))?, b"foreign edit");
        fs::copy(&s["sl.pcl.dll"], t.directory.join("sl.pcl.dll"))?;
        remove_locked(&t, "encorefg")?;
        assert!(ps.iter().all(|p| !p.exists()));
        Ok(())
    }
    #[test]
    fn streamline_sr_alone_is_not_native_fg_but_destination_collisions_are_protected() -> Result<()>
    {
        let tmp = tempfile::tempdir()?;
        let t = target(&tmp.path().join("Game"))?;
        fs::write(t.directory.join("sl.dlss.dll"), b"original SR integration")?;
        assert!(preflight_added_fg(&t, None).is_ok());
        fs::write(t.directory.join("sl.dlss_g.dll"), b"native FG integration")?;
        assert!(preflight_added_fg(&t, None).is_err());
        fs::remove_file(t.directory.join("sl.dlss_g.dll"))?;
        fs::write(
            t.directory.join("sl.common.dll"),
            b"original common runtime",
        )?;
        assert!(preflight_added_fg(&t, None).is_err());
        assert_eq!(
            fs::read(t.directory.join("sl.common.dll"))?,
            b"original common runtime"
        );
        assert_eq!(
            fs::read(t.directory.join("sl.dlss.dll"))?,
            b"original SR integration"
        );
        Ok(())
    }
    #[test]
    fn added_fg_rejects_native_integrations_and_rolls_back_each_write() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let t = target(&tmp.path().join("Game"))?;
        for n in [
            "nvngx_dlssg.dll",
            "sl.interposer.dll",
            "libxess_fg.dll",
            "amd_fidelityfx_dx12.dll",
        ] {
            let p = t.directory.join(n);
            fs::write(&p, b"game owned")?;
            assert!(preflight_added_fg(&t, None).is_err(), "{n}");
            assert_eq!(fs::read(&p)?, b"game owned");
            fs::remove_file(p)?;
        }
        let s = sources(&tmp.path().join("sources"), "encorefg")?;
        let ps = preflight_added_fg(&t, None)?;
        fs::write(&ps[0], b"file appeared during download")?;
        assert!(install_locked(&t, "encorefg", &ps, &s).is_err());
        assert_eq!(fs::read(&ps[0])?, b"file appeared during download");
        fs::remove_file(&ps[0])?;
        for boundary in 0..ps.len() {
            let mut writes = 0;
            assert!(
                install_locked_with(&t, "encorefg", &ps, &s, |src, dst| {
                    if writes == boundary {
                        anyhow::bail!("injected write failure");
                    }
                    writes += 1;
                    replace(src, dst)
                })
                .is_err()
            );
            assert!(ps.iter().all(|p| !p.exists()));
            assert!(read(&t, "encorefg")?.is_none());
        }
        Ok(())
    }
    #[test]
    fn added_fg_asi_target_installs_beside_exe_and_limits_cleanup_to_owned_files() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let game = target(&tmp.path().join("Game"))?;
        fs::create_dir_all(game.directory.join("plugins"))?;
        let t = core::DeploymentTarget::custom(&game.game_exe, &game.directory.join("plugins"))
            .validate(true)?;
        let s = sources(&tmp.path().join("sources"), "encorefg")?;
        let ps = preflight_added_fg(&t, None)?;
        assert!(
            ps.iter()
                .all(|p| p.parent() == Some(game.directory.as_path()))
        );
        install_locked(&t, "encorefg", &ps, &s)?;
        fs::write(game.directory.join("sl.dlss.dll"), b"unrelated SR")?;
        remove_locked(&t, "encorefg")?;
        assert_eq!(
            fs::read(game.directory.join("sl.dlss.dll"))?,
            b"unrelated SR"
        );
        assert!(ps.iter().all(|p| !p.exists()));
        Ok(())
    }
    #[test]
    fn patch_cleanup_restores_owned_dlss_but_preserves_external_changes() -> Result<()> {
        for foreign in [false, true] {
            let tmp = tempfile::tempdir()?;
            let t = target(&tmp.path().join("Game"))?;
            for kind in ["sr", "rr", "fg"] {
                let s = sources(&tmp.path().join("sources").join(kind), kind)?;
                let path = t.directory.join(filename(kind)?);
                fs::write(&path, format!("original {kind}"))?;
                install_locked(&t, kind, &[path], &s)?;
            }
            let foreign_path = t.directory.join(filename("sr")?);
            if foreign {
                fs::write(&foreign_path, b"external change")?;
            }
            let result = crate::cleanup::clean_outcome_at(&t);
            if foreign {
                assert!(result.is_err());
                assert_eq!(fs::read(&foreign_path)?, b"external change");
                assert!(
                    read(&t, "sr")?.is_some(),
                    "keep ownership and recovery backup"
                );
            } else {
                assert!(result?.complete);
                for kind in ["sr", "rr", "fg"] {
                    assert_eq!(
                        fs::read(t.directory.join(filename(kind)?))?,
                        format!("original {kind}").as_bytes()
                    );
                    assert!(read(&t, kind)?.is_none());
                }
            }
        }
        Ok(())
    }
    #[test]
    #[cfg(windows)]
    fn mixed_separators_keep_legacy_ownership_and_restore_originals() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let t = target(&tmp.path().join("The Witcher 3/bin/x64_dx12"))?;
        let mixed = core::DeploymentTarget::custom(
            &PathBuf::from(t.game_exe.to_string_lossy().replace("\\bin\\", "\\bin/")),
            &PathBuf::from(t.directory.to_string_lossy().replace("\\bin\\", "\\bin/")),
        );
        assert_ne!(mixed.game_exe.as_os_str(), t.game_exe.as_os_str());
        for kind in ["sr", "rr", "fg", "xemfg"] {
            let s = sources(&tmp.path().join("sources").join(kind), kind)?;
            let dir = if kind == "xemfg" {
                t.directory.join("RTXMFG-XeSS")
            } else {
                t.directory.clone()
            };
            fs::create_dir_all(&dir)?;
            let ps = s.keys().map(|n| dir.join(n)).collect::<Vec<_>>();
            for p in &ps {
                fs::write(p, b"original\0\xff")?;
            }
            install_locked(&t, kind, &ps, &s)?;
            let journal = root(&t, kind)?.join("ownership.json");
            let before = fs::read(&journal)?;
            // This is the issue #15 mismatch: validated installation paths,
            // followed by inspection using the game's mixed-separator address.
            assert!(read(&mixed, kind)?.unwrap().complete);
            assert_eq!(fs::read(&journal)?, before, "inspection must be read-only");
            if kind != "xemfg" {
                let status = inspect(&mixed, kind);
                assert!(status.managed && status.present && status.available);
                assert!(status.warning.is_none(), "{:?}", status.warning);
            }
            // Accept legacy records with mixed separators and case differences
            // in all three path fields, not just the game EXE.
            let mut legacy: Record = serde_json::from_slice(&before)?;
            legacy.game = legacy.game.replace('\\', "/").to_uppercase();
            legacy.directory = legacy.directory.replace('\\', "/").to_uppercase();
            for e in &mut legacy.entries {
                e.path = e.path.replace('\\', "/").to_uppercase();
            }
            fs::write(&journal, serde_json::to_vec(&legacy)?)?;
            assert!(read(&mixed, kind)?.unwrap().complete);
            for p in s.values() {
                fs::write(p, b"second upgrade")?;
            }
            install_locked(&mixed, kind, &ps, &s)?;
            let upgraded = read(&t, kind)?.unwrap();
            assert!(!upgraded.game.contains('/') && !upgraded.directory.contains('/'));
            assert!(upgraded.entries.iter().all(|e| !e.path.contains('/')));
            remove_locked(&mixed, kind)?;
            for p in &ps {
                assert_eq!(fs::read(p)?, b"original\0\xff");
            }
            assert!(!journal.exists());
        }
        Ok(())
    }
    #[test]
    fn normalized_ownership_still_rejects_foreign_paths_and_duplicate_files() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let t = target(&tmp.path().join("Game"))?;
        let p = t.directory.join("nvngx_dlss.dll");
        fs::write(&p, b"original")?;
        let s = sources(&tmp.path().join("source"), "sr")?;
        install_locked(&t, "sr", std::slice::from_ref(&p), &s)?;
        let journal = root(&t, "sr")?.join("ownership.json");
        let original = fs::read(&journal)?;
        let dll = fs::read(&p)?;
        let mut cases = Vec::new();
        for (field, value) in [
            ("game", t.directory.join("Other.exe").display().to_string()),
            (
                "directory",
                tmp.path().join("Game-other").display().to_string(),
            ),
            ("game", "Game.exe".into()),
        ] {
            let mut r: serde_json::Value = serde_json::from_slice(&original)?;
            r[field] = value.into();
            cases.push(r);
        }
        let mut escaped: serde_json::Value = serde_json::from_slice(&original)?;
        escaped["entries"][0]["path"] = tmp
            .path()
            .join("Game-other/nvngx_dlss.dll")
            .display()
            .to_string()
            .into();
        cases.push(escaped);
        let mut duplicate: serde_json::Value = serde_json::from_slice(&original)?;
        let mut entry = duplicate["entries"][0].clone();
        entry["path"] = p.to_string_lossy().replace('\\', "/").to_uppercase().into();
        duplicate["entries"].as_array_mut().unwrap().push(entry);
        cases.push(duplicate);
        for r in cases {
            let bytes = serde_json::to_vec(&r)?;
            fs::write(&journal, &bytes)?;
            assert!(read(&t, "sr").is_err());
            assert!(remove_locked(&t, "sr").is_err());
            assert_eq!(fs::read(&p)?, dll);
            assert_eq!(fs::read(&journal)?, bytes);
        }
        fs::write(&journal, original)?;
        remove_locked(&t, "sr")?;
        assert_eq!(fs::read(&p)?, b"original");
        Ok(())
    }
    #[test]
    fn xess_status_requires_both_dlls_not_just_a_license_or_one_file() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let paths: Vec<_> = ["libxess_fg.dll", "libxell.dll", "LICENSE.txt"]
            .iter()
            .map(|name| tmp.path().join(name))
            .collect();
        fs::write(&paths[2], b"license")?;
        assert!(!dll_set_present("xemfg", &paths));
        fs::write(&paths[1], b"synthetic XeLL")?;
        assert!(!dll_set_present("xemfg", &paths));
        fs::write(&paths[0], b"synthetic XeFG")?;
        assert!(dll_set_present("xemfg", &paths));
        fs::remove_file(&paths[1])?;
        assert!(!dll_set_present("xemfg", &paths));
        Ok(())
    }
    #[test]
    fn private_patch_files_are_excluded_even_without_a_journal() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let t = target(&temp.path().join("Game"))?;
        for folder in [
            "dlssg_sm86/sr",
            "dlssg_sm86/runtime",
            "rtx-encore-runtimes/intel",
            "RTXMFG-XeSS",
            "OptiScaler",
            "Backup",
        ] {
            let dir = t.directory.join(folder);
            fs::create_dir_all(&dir)?;
            fs::write(dir.join("nvngx_dlss.dll"), b"private dependency")?;
        }
        assert!(!scanner::inspect(&t.game_exe).super_resolution);
        assert!(paths(&t, "sr").is_err());
        let game_file = t
            .directory
            .join("Engine/Plugins/NVIDIA/DLSS/nvngx_dlss.dll");
        fs::create_dir_all(game_file.parent().unwrap())?;
        fs::write(&game_file, b"game SR")?;
        assert_eq!(paths(&t, "sr")?, vec![game_file]);
        let private = t.directory.join("dlssg_sm86/sr/nvngx_dlss.dll");
        assert!(
            plan_entries(
                &t,
                "sr",
                &[private],
                &sources(&temp.path().join("source"), "sr")?
            )
            .is_err()
        );
        Ok(())
    }
    #[test]
    fn broken_patch_ownership_fails_closed_before_writing() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let t = target(&temp.path().join("Game"))?;
        fs::write(t.directory.join("nvngx_dlss.dll"), b"preserve")?;
        fs::create_dir_all(t.directory.join(core::OWN))?;
        fs::write(
            t.directory.join(core::OWN).join(core::MARKER),
            b"invalid record",
        )?;
        assert!(paths(&t, "sr").is_err());
        assert_eq!(fs::read(t.directory.join("nvngx_dlss.dll"))?, b"preserve");
        Ok(())
    }
    #[test]
    fn upgrade_keeps_first_original_and_restores_exact_bytes() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let t = target(&tmp.path().join("Game"))?;
        let p = t.directory.join("nvngx_dlss.dll");
        fs::write(&p, b"original\0\xff")?;
        let stamp = original_timestamp(&p)?;
        let s = sources(&tmp.path().join("source"), "sr")?;
        install_locked(&t, "sr", std::slice::from_ref(&p), &s)?;
        fs::write(&s["nvngx_dlss.dll"], b"next runtime")?;
        install_locked(&t, "sr", std::slice::from_ref(&p), &s)?;
        assert!(read(&t, "sr")?.unwrap().complete);
        remove_locked(&t, "sr")?;
        assert_eq!(fs::read(&p)?, b"original\0\xff");
        assert_eq!(p.metadata()?.modified()?, stamp);
        assert!(!root(&t, "sr")?.exists());
        Ok(())
    }
    fn original_timestamp(path: &Path) -> Result<std::time::SystemTime> {
        let stamp = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_612_345_678);
        fs::File::options()
            .write(true)
            .open(path)?
            .set_modified(stamp)?;
        Ok(path.metadata()?.modified()?)
    }
    #[test]
    fn shared_runtime_legacy_uninstall_preserves_original_in_either_order() -> Result<()> {
        for reverse in [false, true] {
            for kind in ["sr", "rr", "fg"] {
                let tmp = tempfile::tempdir()?;
                let game = tmp.path().join("steamapps/common/SharedGame");
                let mut a = target(&game.join("platform/steam"))?;
                let mut b = target(&game.join("steam"))?;
                a.guard_exes.push(b.game_exe.clone());
                b.guard_exes.push(a.game_exe.clone());
                let p = game.join("Engine/Plugins/NVIDIA").join(filename(kind)?);
                fs::create_dir_all(p.parent().unwrap())?;
                fs::write(&p, b"original game runtime\0\xff")?;
                let stamp = original_timestamp(&p)?;
                let s = sources(&tmp.path().join("source"), kind)?;
                // The pre-fix client completes runtimes one EXE at a time.
                install_locked(&a, kind, std::slice::from_ref(&p), &s)?;
                install_locked(&b, kind, std::slice::from_ref(&p), &s)?;
                let updated = fs::read(&p)?;
                let (first, last) = if reverse { (&b, &a) } else { (&a, &b) };
                assert!(crate::cleanup::clean_outcome_at(first)?.complete);
                assert_eq!(
                    fs::read(&p)?,
                    updated,
                    "other directory still uses the update"
                );
                assert!(crate::cleanup::clean_outcome_at(last)?.complete);
                assert_eq!(fs::read(&p)?, b"original game runtime\0\xff");
                assert_eq!(p.metadata()?.modified()?, stamp);
                assert!(!a.directory.join(OWN).exists());
                assert!(!b.directory.join(OWN).exists());
            }
        }
        Ok(())
    }
    #[test]
    fn shared_runtime_three_owners_and_different_versions_restore_once() -> Result<()> {
        for order in [[0, 1, 2], [2, 1, 0], [1, 0, 2]] {
            let tmp = tempfile::tempdir()?;
            let game = tmp.path().join("steamapps/common/MultiRenderer");
            let mut targets = [
                target(&game.join("one"))?,
                target(&game.join("two"))?,
                target(&game.join("three"))?,
            ];
            let exes: Vec<_> = targets.iter().map(|t| t.game_exe.clone()).collect();
            for t in &mut targets {
                t.guard_exes = exes.iter().filter(|p| *p != &t.game_exe).cloned().collect();
            }
            let path = game.join("nvngx_dlss.dll");
            fs::write(&path, b"game original")?;
            let src = sources(&tmp.path().join("source"), "sr")?;
            for (i, target) in targets.iter().enumerate() {
                fs::write(&src["nvngx_dlss.dll"], format!("version {i}"))?;
                install_locked(target, "sr", std::slice::from_ref(&path), &src)?;
            }
            for (index, t) in order.into_iter().enumerate() {
                remove_locked(&targets[t], "sr")?;
                remove_locked(&targets[t], "sr")?; // completed retry is harmless
                assert_eq!(
                    fs::read(&path)?,
                    if index == 2 {
                        b"game original".as_slice()
                    } else {
                        b"version 2".as_slice()
                    }
                );
            }
            assert!(targets.iter().all(|t| !t.directory.join(OWN).exists()));
        }
        Ok(())
    }
    #[test]
    fn shared_runtime_external_changes_and_bad_backups_still_block_cleanup() -> Result<()> {
        for corrupt_backup in [false, true] {
            let tmp = tempfile::tempdir()?;
            let game = tmp.path().join("steamapps/common/SharedGame");
            let mut a = target(&game.join("bin/x64"))?;
            let mut b = target(&game.join("bin/x64_dx12"))?;
            a.guard_exes.push(b.game_exe.clone());
            b.guard_exes.push(a.game_exe.clone());
            let path = game.join("nvngx_dlssd.dll");
            fs::write(&path, b"original")?;
            let src = sources(&tmp.path().join("source"), "rr")?;
            install_locked(&a, "rr", std::slice::from_ref(&path), &src)?;
            install_locked(&b, "rr", std::slice::from_ref(&path), &src)?;
            let journals: Vec<_> = [&a, &b]
                .iter()
                .map(|t| fs::read(root(t, "rr").unwrap().join("ownership.json")).unwrap())
                .collect();
            if corrupt_backup {
                fs::write(
                    root(&a, "rr")?.join(format!("{}.bak", core::hash(b"original"))),
                    b"bad",
                )?;
            } else {
                fs::write(&path, b"user or game update")?;
            }
            let before = fs::read(&path)?;
            assert!(remove_locked(&b, "rr").is_err());
            assert_eq!(fs::read(&path)?, before);
            for (target, journal) in [&a, &b].iter().zip(journals) {
                assert_eq!(
                    fs::read(root(target, "rr")?.join("ownership.json"))?,
                    journal
                );
            }
        }
        Ok(())
    }
    #[test]
    fn shared_runtime_added_plugin_is_deleted_only_with_last_owner() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let game = tmp.path().join("steamapps/common/SharedGame");
        let mut a = target(&game.join("dx11"))?;
        let mut b = target(&game.join("dx12"))?;
        a.guard_exes.push(b.game_exe.clone());
        b.guard_exes.push(a.game_exe.clone());
        let path = game.join("sl.reflex.dll");
        let source = tmp.path().join("sl.reflex.dll");
        fs::write(&source, b"added plugin")?;
        let src = BTreeMap::from([("sl.reflex.dll".into(), source)]);
        install_locked(&a, "fg", std::slice::from_ref(&path), &src)?;
        install_locked(&b, "fg", std::slice::from_ref(&path), &src)?;
        remove_locked(&a, "fg")?;
        assert!(path.exists());
        remove_locked(&b, "fg")?;
        assert!(!path.exists());
        Ok(())
    }
    #[test]
    fn shared_runtime_batched_install_records_a_single_original() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let game = tmp.path().join("steamapps/common/SharedGame");
        let a = target(&game.join("bin/x64"))?;
        let b = target(&game.join("bin/x64_dx12"))?;
        let path = game.join("nvngx_dlss.dll");
        fs::write(&path, b"original")?;
        let src = sources(&tmp.path().join("source"), "sr")?;
        install_many_with(
            &[a.clone(), b.clone()],
            "sr",
            &AtomicBool::new(false),
            || Ok(src),
        )?;
        assert_eq!(
            [&a, &b]
                .iter()
                .filter(|t| read(t, "sr").unwrap().is_some())
                .count(),
            1
        );
        remove_many(&[a, b], "sr")?;
        assert_eq!(fs::read(&path)?, b"original");
        Ok(())
    }
    #[test]
    fn shared_runtime_retry_after_old_client_already_restored_first_directory() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let game = tmp.path().join("steamapps/common/SharedGame");
        let a = target(&game.join("platform/steam"))?;
        let mut b = target(&game.join("steam"))?;
        let path = game.join("nvngx_dlss.dll");
        fs::write(&path, b"original")?;
        let src = sources(&tmp.path().join("source"), "sr")?;
        install_locked(&a, "sr", std::slice::from_ref(&path), &src)?;
        install_locked(&b, "sr", std::slice::from_ref(&path), &src)?;
        // Simulate 4.3.35 restoring A without consulting the second owner.
        remove_locked(&a, "sr")?;
        assert_eq!(fs::read(&path)?, b"original");
        b.guard_exes.push(a.game_exe.clone());
        assert!(crate::cleanup::clean_outcome_at(&b)?.complete);
        assert_eq!(fs::read(&path)?, b"original");
        assert!(!b.directory.join(OWN).exists());
        Ok(())
    }
    #[test]
    fn shared_runtime_interrupted_transfer_can_resume_without_losing_backup() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let game = tmp.path().join("steamapps/common/SharedGame");
        let mut a = target(&game.join("one"))?;
        let mut b = target(&game.join("two"))?;
        a.guard_exes.push(b.game_exe.clone());
        b.guard_exes.push(a.game_exe.clone());
        let path = game.join("nvngx_dlss.dll");
        fs::write(&path, b"original")?;
        let src = sources(&tmp.path().join("source"), "sr")?;
        install_locked(&a, "sr", std::slice::from_ref(&path), &src)?;
        install_locked(&b, "sr", std::slice::from_ref(&path), &src)?;
        SharedRemoval::prepare(&a, "sr", &read(&a, "sr")?.unwrap())?.persist("sr")?;
        remove_locked(&a, "sr")?;
        remove_locked(&b, "sr")?;
        assert_eq!(fs::read(&path)?, b"original");
        Ok(())
    }
    #[test]
    fn unknown_version_is_rejected_before_any_game_or_network_access() {
        assert!(
            install_version(
                &[],
                "sr",
                "999.0.0",
                false,
                &AtomicBool::new(false),
                &mut |_| panic!("no download")
            )
            .is_err()
        );
        assert_eq!(versions("xemfg"), vec!["3.0.2"]);
        assert!(version_package("nr", "310.9.16").is_err());
    }
    #[test]
    fn later_edits_and_foreign_game_records_are_not_overwritten() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let t = target(&tmp.path().join("Game"))?;
        let p = t.directory.join("nvngx_dlssd.dll");
        fs::write(&p, b"original")?;
        let s = sources(&tmp.path().join("source"), "rr")?;
        install_locked(&t, "rr", std::slice::from_ref(&p), &s)?;
        fs::write(&p, b"game updater changed this")?;
        assert!(remove_locked(&t, "rr").is_err());
        assert!(install_locked(&t, "rr", std::slice::from_ref(&p), &s).is_err());
        assert_eq!(fs::read(&p)?, b"game updater changed this");
        let other = core::DeploymentTarget::custom(&t.directory.join("Other.exe"), &t.directory);
        assert!(read(&other, "rr").is_err());
        assert!(root(&t, "rr")?.join("ownership.json").is_file());
        Ok(())
    }
    #[test]
    fn failed_first_backup_allows_retry_without_claiming_external_files() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let t = target(&tmp.path().join("Game"))?;
        let dir = t.directory.join("RTXMFG-XeSS");
        fs::create_dir_all(&dir)?;
        let paths = [dir.join("libxess_fg.dll"), dir.join("libxell.dll")];
        let originals = [b"original fg".as_slice(), b"original xell"];
        for (file, bytes) in paths.iter().zip(originals) {
            fs::write(file, bytes)?;
        }
        let s = sources(&tmp.path().join("source"), "xemfg")?;
        let folder = root(&t, "xemfg")?;
        let mut record = Record {
            schema: 1,
            complete: false,
            game: record_path(&t.game_exe)?,
            directory: record_path(&t.directory)?,
            kind: "xemfg".into(),
            entries: plan_entries(&t, "xemfg", &paths, &s)?,
        };
        // Game update after preflight; the first backup has already succeeded.
        fs::remove_file(&paths[1])?;
        assert!(stage_intent(&folder, &record, true).is_err());
        assert_eq!(fs::read(&paths[0])?, originals[0]);
        assert!(!folder.try_exists()?);
        fs::write(&paths[1], originals[1])?;

        // A journal too large for recovery must never be published.
        record.game.push_str(&"a".repeat(JOURNAL_LIMIT as usize));
        assert!(stage_intent(&folder, &record, true).is_err());
        record.game = record_path(&t.game_exe)?;
        assert!(!folder.try_exists()?);
        assert!(fs::read_dir(t.directory.join(OWN))?.next().is_none());
        fs::create_dir(&folder)?;
        let unknown = folder.join("user-note.txt");
        fs::write(&unknown, b"keep")?;
        assert!(stage_intent(&folder, &record, true).is_err());
        assert!(install_locked(&t, "xemfg", &paths, &s).is_err());
        assert_eq!(fs::read(&unknown)?, b"keep");
        assert_eq!(fs::read_dir(&folder)?.count(), 1);
        fs::remove_file(unknown)?;
        fs::remove_dir(&folder)?;

        install_locked(&t, "xemfg", &paths, &s)?;
        assert!(read(&t, "xemfg")?.unwrap().complete);
        remove_locked(&t, "xemfg")?;
        for (file, bytes) in paths.iter().zip(originals) {
            assert_eq!(fs::read(file)?, bytes);
        }
        assert!(!folder.try_exists()?);
        Ok(())
    }
    #[test]
    fn paired_xess_failure_restores_original_and_removes_only_owned_additions() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let t = target(&tmp.path().join("Game"))?;
        let dir = t.directory.join("RTXMFG-XeSS");
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("libxell.dll"), b"original xell")?;
        fs::write(dir.join("user-note.txt"), b"keep")?;
        let s = sources(&tmp.path().join("source"), "xemfg")?;
        let ps = vec![
            dir.join("libxess_fg.dll"),
            dir.join("libxell.dll"),
            dir.join("LICENSE.txt"),
        ];
        let mut calls = 0;
        let result = install_locked_with(&t, "xemfg", &ps, &s, |from, to| {
            calls += 1;
            ensure!(calls < 2, "injected write failure");
            replace(from, to)
        });
        assert!(result.is_err());
        assert_eq!(calls, 2);
        assert!(!ps[0].exists());
        assert!(!ps[2].exists());
        assert_eq!(fs::read(&ps[1])?, b"original xell");
        assert_eq!(fs::read(dir.join("user-note.txt"))?, b"keep");
        assert!(read(&t, "xemfg")?.is_none());
        Ok(())
    }
    #[test]
    fn tamper_during_write_retains_recovery_journal_and_player_file() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let t = target(&tmp.path().join("Game"))?;
        let p = t.directory.join("nvngx_dlssg.dll");
        fs::write(&p, b"original")?;
        let s = sources(&tmp.path().join("source"), "fg")?;
        let r = install_locked_with(&t, "fg", std::slice::from_ref(&p), &s, |_, to| {
            fs::write(to, b"external concurrent change")?;
            anyhow::bail!("injected failure")
        });
        assert!(r.is_err());
        assert_eq!(fs::read(&p)?, b"external concurrent change");
        assert!(!read(&t, "fg")?.unwrap().complete);
        assert!(inspect(&t, "fg").warning.is_some());
        Ok(())
    }
    #[test]
    fn all_directories_are_updated_once_and_conflict_is_preflighted() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let a = target(&tmp.path().join("A"))?;
        let b = target(&tmp.path().join("B"))?;
        for t in [&a, &b] {
            fs::write(t.directory.join("nvngx_dlss.dll"), b"original")?;
        }
        let s = sources(&tmp.path().join("source"), "sr")?;
        let mut calls = 0;
        install_many_with(
            &[b.clone(), a.clone(), a.clone()],
            "sr",
            &AtomicBool::new(false),
            || {
                calls += 1;
                Ok(s.clone())
            },
        )?;
        assert_eq!(calls, 1);
        for t in [&a, &b] {
            assert!(read(t, "sr")?.unwrap().complete);
        }
        let old = fs::read(a.directory.join("nvngx_dlss.dll"))?;
        fs::write(b.directory.join("nvngx_dlss.dll"), b"external edit")?;
        fs::write(&s["nvngx_dlss.dll"], b"newer runtime")?;
        assert!(
            install_many_with(&[a.clone(), b], "sr", &AtomicBool::new(false), || Ok(s)).is_err()
        );
        assert_eq!(fs::read(a.directory.join("nvngx_dlss.dll"))?, old);
        Ok(())
    }
    #[test]
    fn escaping_path_or_missing_original_backup_blocks_restore() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let t = target(&tmp.path().join("Game"))?;
        let p = t.directory.join("nvngx_dlss.dll");
        fs::write(&p, b"original")?;
        let s = sources(&tmp.path().join("source"), "sr")?;
        install_locked(&t, "sr", std::slice::from_ref(&p), &s)?;
        let mut r = read(&t, "sr")?.unwrap();
        fs::remove_file(
            root(&t, "sr")?.join(format!("{}.bak", r.entries[0].original.as_ref().unwrap())),
        )?;
        assert!(remove_locked(&t, "sr").is_err());
        assert_eq!(fs::read(&p)?, fs::read(&s["nvngx_dlss.dll"])?);
        r.entries[0].path = tmp.path().join("nvngx_dlss.dll").display().to_string();
        core::atomic_json(
            &root(&t, "sr")?.join("ownership.json"),
            &serde_json::to_value(r)?,
        )?;
        assert!(read(&t, "sr").is_err());
        Ok(())
    }
}
