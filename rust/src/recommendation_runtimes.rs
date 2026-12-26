//! Public runtime inventory: versions and provenance, never local paths or URLs.
use crate::runtime_files::yanyun;
use crate::runtime_files::{opti_accel, opti_streamline, renodx};
use crate::{cloud, core, neural_runtime, runtime_files, win};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    sync::atomic::AtomicBool,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Component {
    pub kind: String,
    pub versions: Vec<String>,
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package_version: Option<String>,
}
impl Component {
    fn matches_native(&self, current: &runtime_files::Status) -> bool {
        current.available
            && current.present
            && current.warning.is_none()
            && current
                .versions
                .iter()
                .map(|v| normalized(v))
                .collect::<BTreeSet<_>>()
                == self.versions.iter().map(|v| normalized(v)).collect()
    }

    fn managed_package(&self) -> &str {
        match self.kind.as_str() {
            "encorefg" | "streamline" => &self.kind,
            _ => "xemfg",
        }
    }

    fn matches_nr(&self, status: &neural_runtime::Status) -> bool {
        status.present
            && status.warning.is_none()
            && status.version.as_ref().is_some_and(|v| {
                self.versions
                    .iter()
                    .any(|want| normalized(v) == normalized(want))
            })
    }

    fn needs_install(&self, target: &core::DeploymentTarget) -> bool {
        if self.kind == renodx::KIND {
            return renodx::Route::inspect(target).uses_private()
                && !renodx::installed(target).unwrap_or(false);
        }
        if self.kind == opti_accel::KIND {
            return !opti_accel::installed(target).unwrap_or(false);
        }
        if self.kind == opti_streamline::KIND {
            return !opti_streamline::installed(target).unwrap_or(false);
        }
        if self.kind == yanyun::KIND {
            return !yanyun::shared_installation(target).unwrap_or(false);
        }
        if self.source == "patch" || self.preserves_game_files() {
            return false;
        }
        if self.kind == "nr" {
            return !self.matches_nr(&neural_runtime::inspect(target));
        }
        if self.source == "managed" {
            if self.kind == "streamline" && !runtime_files::inspect(target, "streamline").applicable
            {
                return false;
            }
            return !matches!(runtime_files::installed_package_version(target, self.managed_package()), Ok(Some(version)) if Some(version.as_str()) == self.package_version.as_deref());
        }
        !self.matches_native(&runtime_files::inspect(target, &self.kind))
    }
    fn preflight_target(
        &self,
        target: &core::DeploymentTarget,
        recipe: &crate::recommendations::Recipe,
    ) -> Result<Option<runtime_files::Status>> {
        let added = recipe.scheme == crate::encore::SCHEME
            && crate::encore::supports_200(Some(&recipe.patch_version));
        if self.kind == renodx::KIND {
            let route = renodx::Route::inspect(target);
            ensure!(
                route != renodx::Route::Unknown,
                "组件检测未完成，请刷新后重试；不会向未知位置添加运行库"
            );
            if route.uses_private() {
                renodx::preflight(target, route)?;
            }
            return Ok(None);
        }
        if self.kind == "xess_fg"
            && self.source == "managed"
            && recipe.scheme == crate::mfg_unlock::SCHEME
        {
            renodx::intel_preflight(target)?;
        }
        if self.kind == opti_streamline::KIND {
            opti_streamline::installed(target)?;
            return Ok(None);
        }
        if self.kind == opti_accel::KIND {
            opti_accel::preflight(target, &recipe.patch_version)?;
            return Ok(None);
        }
        if self.kind == "nr"
            && matches!(
                recipe.scheme.as_str(),
                crate::mfg_unlock::SCHEME | crate::optiscaler_nr::SCHEME
            )
        {
            neural_runtime::OptiScalerCompanion::needs_file(target)?;
        }
        if self.kind == yanyun::KIND {
            yanyun::Component::check_target(
                target,
                &recipe.scheme,
                &recipe.patch_version,
                &recipe.entries,
            )?;
            return Ok(None);
        }
        if self.kind == "streamline" {
            let status = runtime_files::inspect(target, "streamline");
            if !status.applicable {
                return Ok(None);
            }
            ensure!(
                status.available,
                "{}",
                status
                    .warning
                    .as_deref()
                    .unwrap_or("原生 Streamline 插件不可更新")
            );

            return Ok(Some(status));
        }
        if self.kind == "encorefg" {
            ensure!(added, "新增帧生成组件需要 Encore 2.0+");
            runtime_files::preflight_added_fg(target, None)?;
        } else if self.source == "game" {
            if self.kind == "nr" {
                ensure!(
                    added
                        || recipe.scheme == crate::optiscaler_nr::SCHEME
                        || recipe.scheme == crate::mfg_unlock::SCHEME
                        || crate::scanner::inspect(&target.game_exe).neural_input(),
                    "未发现游戏的 DLSS 超分或光线重建组件；不会添加 NR 运行库"
                );
            } else {
                if added && matches!(self.kind.as_str(), "sr" | "rr") {
                    let evidence = crate::scanner::inspect_for_installation(&target.game_exe);
                    if !evidence.limited
                        && (self.kind == "rr"
                            || (!evidence.neural_input() && !evidence.super_resolution_plugin))
                    {
                        // Encore completion can supply a missing RR or eligible SR.
                        return Ok(None);
                    }
                }
                let status = runtime_files::inspect(target, &self.kind);
                ensure!(
                    status.available && status.present,
                    "游戏缺少分享所用的运行库文件；可仅安装方案，不会向未知位置写入"
                );
                return Ok(Some(status));
            }
        }
        Ok(None)
    }

    /// An old inventory can list several native versions without identifying
    /// their locations. It is reference information, not a safe replacement map.
    pub fn preserves_game_files(&self) -> bool {
        self.source == "game"
            && ["sr", "rr", "fg"].contains(&self.kind.as_str())
            && (self.versions.len() > 1
                || self.versions.first().is_some_and(|v| {
                    v != "unknown" && !runtime_files::versions(&self.kind).contains(&normalized(v))
                }))
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub schema: u32,
    pub components: Vec<Component>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeStep {
    Keep,
    Install,
    Replace,
    Mixed,
    Verify,
    Unavailable,
}
impl RuntimeStep {
    pub fn label(self) -> &'static str {
        match self {
            Self::Keep => "保留本机",
            Self::Install => "需安装",
            Self::Replace => "将替换",
            Self::Mixed => "各目录操作不同",
            Self::Verify => "安装时核对",
            Self::Unavailable => "当前无法安装",
        }
    }
}

#[derive(Clone, Debug)]
pub struct RuntimeChange {
    pub step: RuntimeStep,
    pub installed: BTreeSet<String>,
}

pub fn preview_action(
    source: &str,
    patch: bool,
    runtimes: bool,
    compatible: bool,
    local: Option<RuntimeStep>,
) -> &'static str {
    if runtimes && !compatible {
        return "当前无法安装";
    }
    if source == "patch" && patch {
        return "随补丁安装";
    }
    if !runtimes {
        return "未选择";
    }
    if source == "patch" {
        return "核对已安装补丁";
    }
    local.map_or("正在检查本机…", RuntimeStep::label)
}

/// One line per runtime kind; each version still belongs to its original source.
// Display only. The private copies belong to the ASI installation, never to
// the general runtime installer or user-specified component lists.
pub const MFG_ASI_SL: &str = "mfg-asi-sl";
pub fn grouped(components: &[Component]) -> Vec<(&str, Vec<&Component>)> {
    [
        "sr",
        "rr",
        "fg",
        "nr",
        yanyun::KIND,
        "xess",
        "xess_fg",
        "xell",
        "encorefg",
        "streamline",
        opti_streamline::KIND,
        MFG_ASI_SL,
        renodx::KIND,
        opti_accel::KIND,
    ]
    .into_iter()
    .filter_map(|kind| {
        let group: Vec<_> = components.iter().filter(|c| c.kind == kind).collect();
        (!group.is_empty()).then_some((kind, group))
    })
    .collect()
}

/// Older recipes can request NR in the original top-level field only.
pub fn displayed_components(recipe: &crate::recommendations::Recipe) -> Vec<Component> {
    let mut components = recipe
        .runtimes
        .as_ref()
        .map(|s| s.components.clone())
        .unwrap_or_default();
    if recipe.mfg_asi.as_ref().is_some_and(|a| a.supplement) {
        components.push(Component {
            kind: MFG_ASI_SL.into(),
            versions: vec![renodx::VERSION.into()],
            source: "managed".into(),
            package_version: Some(renodx::VERSION.into()),
        });
    }
    if recipe.neural_runtime == "310.9.16" && !components.iter().any(|c| c.kind == "nr") {
        components.push(Component {
            kind: "nr".into(),
            versions: vec![recipe.neural_runtime.clone()],
            source: "game".into(),
            package_version: None,
        });
    }
    components
}

/// The worker inspects only the selected game's destinations. The installer
/// still repeats its preflight at the time the user actually chooses to apply.
pub fn preview(
    recipe: &crate::recommendations::Recipe,
    targets: &[core::DeploymentTarget],
) -> BTreeMap<(String, String), RuntimeStep> {
    preview_changes(recipe, targets)
        .into_iter()
        .map(|(key, change)| (key, change.step))
        .collect()
}

pub fn preview_changes(
    recipe: &crate::recommendations::Recipe,
    targets: &[core::DeploymentTarget],
) -> BTreeMap<(String, String), RuntimeChange> {
    let mut result = BTreeMap::new();
    let targets = targets
        .iter()
        .map(|t| t.validate(true))
        .collect::<Result<Vec<_>>>();
    for c in displayed_components(recipe) {
        if c.source == "patch" {
            continue;
        }
        let key = (c.kind.clone(), c.source.clone());
        let mut installed = BTreeSet::new();
        let Ok(targets) = &targets else {
            result.insert(
                key,
                RuntimeChange {
                    step: RuntimeStep::Unavailable,
                    installed,
                },
            );
            continue;
        };
        let mut combined = None;
        for target in targets {
            let recorded = recipe
                .runtimes
                .as_ref()
                .is_some_and(|s| s.components.contains(&c));
            let checked = if recorded {
                c.preflight_target(target, recipe)
            } else {
                Ok(None)
            };
            let Ok(checked) = checked else {
                combined = Some(RuntimeStep::Unavailable);
                break;
            };
            if c.kind == "streamline" && checked.is_none() {
                continue;
            }
            let step = if c.kind == MFG_ASI_SL {
                use crate::rtxmfg::supplement::{self, Status};
                let mut local = target.clone();
                let Some(host) = recipe.mfg_asi.as_ref().and_then(|a| a.entry().ok()) else {
                    combined = Some(RuntimeStep::Unavailable);
                    break;
                };
                local.mfg_host_entry = host;
                match supplement::inspect(&local, &recipe.patch_version, true) {
                    Ok(Status::Native | Status::Installed) => RuntimeStep::Keep,
                    Ok(Status::Offer(_)) => RuntimeStep::Install,
                    _ => {
                        combined = Some(RuntimeStep::Unavailable);
                        break;
                    }
                }
            } else if c.kind == renodx::KIND {
                if !renodx::Route::inspect(target).uses_private() {
                    continue;
                }
                if renodx::installed(target).unwrap_or(false) {
                    installed.insert(renodx::VERSION.into());
                    RuntimeStep::Keep
                } else {
                    RuntimeStep::Install
                }
            } else if c.kind == opti_streamline::KIND {
                if opti_streamline::installed(target).unwrap_or(false) {
                    installed.insert(opti_streamline::VERSION.into());
                    RuntimeStep::Keep
                } else {
                    RuntimeStep::Install
                }
            } else if c.kind == opti_accel::KIND {
                match opti_accel::installed(target)
                    .and_then(|found| found.then(|| opti_host_version(target)).transpose())
                {
                    Ok(Some(version)) => {
                        installed.insert(version);
                        RuntimeStep::Keep
                    }
                    Ok(None) => RuntimeStep::Install,
                    Err(_) => RuntimeStep::Verify,
                }
            } else if c.kind == yanyun::KIND {
                match yanyun::shared_installation(target) {
                    Ok(true) => {
                        installed.insert(yanyun::KIT_VERSION.to_owned());
                        RuntimeStep::Keep
                    }
                    Ok(false) => RuntimeStep::Install,
                    Err(_) => RuntimeStep::Verify,
                }
            } else if c.kind == "nr" {
                let status = neural_runtime::inspect(target);
                installed.extend(status.version.iter().cloned());
                if status.warning.is_some() {
                    RuntimeStep::Verify
                } else if c.matches_nr(&status) {
                    RuntimeStep::Keep
                } else if status.present {
                    RuntimeStep::Replace
                } else {
                    RuntimeStep::Install
                }
            } else if c.source == "managed" {
                let kind = c.managed_package();
                match runtime_files::installed_package_version(target, kind) {
                    Ok(Some(version)) => {
                        let matches = c.package_version.as_deref() == Some(version.as_str());
                        installed.insert(version);
                        if matches {
                            RuntimeStep::Keep
                        } else {
                            RuntimeStep::Replace
                        }
                    }
                    Ok(None) if kind == "streamline" => {
                        if let Some(status) = checked {
                            installed.extend(status.versions);
                        }
                        RuntimeStep::Replace
                    }
                    Ok(None) => RuntimeStep::Install,
                    Err(_) => RuntimeStep::Verify,
                }
            } else {
                let status = checked.unwrap_or_else(|| runtime_files::inspect(target, &c.kind));
                installed.extend(status.versions.iter().cloned());
                if c.preserves_game_files() && !status.present {
                    RuntimeStep::Verify
                } else if c.preserves_game_files() || c.matches_native(&status) {
                    RuntimeStep::Keep
                } else if status.warning.is_some() && status.present {
                    RuntimeStep::Verify
                } else if status.present {
                    RuntimeStep::Replace
                } else {
                    RuntimeStep::Install
                }
            };
            combined = Some(match combined {
                Some(previous) if previous != step => RuntimeStep::Mixed,
                _ => step,
            });
        }
        result.insert(
            key,
            RuntimeChange {
                step: combined.unwrap_or(RuntimeStep::Unavailable),
                installed,
            },
        );
    }
    result
}
pub fn label(kind: &str) -> &'static str {
    match kind {
        "sr" => "DLSS SR",
        "rr" => "DLSS RR",
        "fg" => "DLSS FG",
        "nr" => "DLSSNR",
        yanyun::KIND => "燕云十六声 DLSS5 神经渲染套件",
        "xess" => "XeSS SR",
        "xess_fg" => "XeSS FG",
        "xell" => "XeLL",
        "encorefg" => "新增 DLSS 帧生成组件",
        "streamline" => "Streamline 原生插件",
        opti_streamline::KIND => "OptiScaler 专用 Streamline",
        MFG_ASI_SL => "MFGUnlock-Streamline",
        renodx::KIND => "MFG Unlock 专用 Streamline",
        opti_accel::KIND => "OptiScaler SR/RR 加速（RTX 20 / 30）",
        _ => "运行库",
    }
}
fn kind(name: &str) -> Option<&'static str> {
    match name.to_ascii_lowercase().as_str() {
        "nvngx_dlss.dll" => Some("sr"),
        "nvngx_dlssd.dll" => Some("rr"),
        "nvngx_dlssg.dll" => Some("fg"),
        "nvngx_dlssnr.dll" => Some("nr"),
        "libxess.dll" => Some("xess"),
        "libxess_fg.dll" => Some("xess_fg"),
        "libxell.dll" => Some("xell"),
        _ => None,
    }
}
fn file_version(path: &std::path::Path) -> String {
    win::file_version(path)
        .ok()
        .map(|v| v.0)
        .filter(|v| valid_version(v))
        .unwrap_or("unknown".into())
}
fn valid_version(version: &str) -> bool {
    version == "unknown"
        || version.len() <= 40
            && (3..=4).contains(&version.split('.').count())
            && version
                .split('.')
                .all(|n| !n.is_empty() && n.len() <= 10 && n.bytes().all(|b| b.is_ascii_digit()))
}
fn normalized(version: &str) -> String {
    version
        .strip_suffix(".0")
        .filter(|_| version.split('.').count() == 4)
        .unwrap_or(version)
        .to_owned()
}
impl Snapshot {
    pub(crate) fn has_yanyun(&self) -> bool {
        self.components.iter().any(|c| c.kind == yanyun::KIND)
    }
    pub(crate) fn download_files(
        &self,
        targets: &[core::DeploymentTarget],
        installs_optiscaler_bundle: bool,
    ) -> Result<Vec<crate::transfer::DownloadFile>> {
        let mut files = Vec::new();
        for c in &self.components {
            // Patch preparation already queues this same runtime ZIP.
            if installs_optiscaler_bundle && c.kind == opti_streamline::KIND {
                continue;
            }
            let needed: Vec<_> = targets
                .iter()
                .filter(|t| c.needs_install(t))
                .cloned()
                .collect();
            if needed.is_empty() {
                continue;
            }
            if c.kind == renodx::KIND {
                for t in &needed {
                    files.extend(renodx::downloads(renodx::Route::inspect(t))?);
                }
            } else if c.kind == opti_streamline::KIND {
                files.push(opti_streamline::download_file()?);
            } else if c.kind == opti_accel::KIND {
                files.push(opti_accel::download_file(
                    c.package_version
                        .as_deref()
                        .context("OptiScaler 扩展版本不匹配")?,
                )?);
            } else if c.kind == yanyun::KIND {
                files.push(yanyun::download_file()?);
            } else if c.source == "managed" {
                files.extend(runtime_files::download_files(
                    &needed,
                    c.managed_package(),
                    c.package_version.as_deref().context("运行库版本未知")?,
                )?);
            } else if c.kind == "nr" {
                files.push(neural_runtime::download_file("310.9.16")?);
            } else {
                files.extend(runtime_files::download_files(
                    &needed,
                    &c.kind,
                    &normalized(c.versions.first().context("运行库版本未知")?),
                )?);
            }
        }
        Ok(files)
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.schema == 1 && self.components.len() <= 21,
            "运行库分享信息无效"
        );
        let mut seen = BTreeSet::new();
        for c in &self.components {
            ensure!(
                [
                    "sr",
                    "rr",
                    "fg",
                    "nr",
                    yanyun::KIND,
                    "xess",
                    "xess_fg",
                    "xell",
                    "encorefg",
                    "streamline",
                    opti_streamline::KIND,
                    renodx::KIND,
                    opti_accel::KIND
                ]
                .contains(&c.kind.as_str())
                    && ["game", "patch", "managed"].contains(&c.source.as_str())
                    && seen.insert((&c.kind, &c.source))
                    && !c.versions.is_empty()
                    && c.versions.len() <= 8
                    && c.versions.iter().all(|v| valid_version(v))
                    && c.versions.iter().collect::<BTreeSet<_>>().len() == c.versions.len()
                    && c.package_version
                        .as_ref()
                        .is_none_or(|v| c.source == "managed"
                            && [
                                "xess_fg",
                                "xell",
                                "encorefg",
                                "streamline",
                                yanyun::KIND,
                                opti_streamline::KIND,
                                renodx::KIND,
                                opti_accel::KIND
                            ]
                            .contains(&c.kind.as_str())
                            && valid_version(v)
                            && v != "unknown"),
                "运行库分享信息无效"
            );
            ensure!(
                c.source != "managed"
                    || [
                        "xess_fg",
                        "xell",
                        "encorefg",
                        "streamline",
                        yanyun::KIND,
                        opti_streamline::KIND,
                        renodx::KIND,
                        opti_accel::KIND
                    ]
                    .contains(&c.kind.as_str()),
                "运行库来源无效"
            );
            if c.kind == yanyun::KIND {
                ensure!(
                    c.source == "managed"
                        && c.package_version.as_deref() == Some(yanyun::KIT_VERSION)
                        && c.versions == [yanyun::RUNTIME_VERSION]
                        && !self.components.iter().any(|other| other.kind == "nr"),
                    "燕云套件版本不匹配，或与单独的 DLSSNR 重复"
                );
            }
            if c.kind == renodx::KIND {
                ensure!(
                    c.source == "managed"
                        && c.package_version.as_deref() == Some(renodx::VERSION)
                        && c.versions == [renodx::VERSION],
                    "MFG Unlock Streamline 版本不匹配"
                );
            }
            if c.kind == opti_streamline::KIND {
                ensure!(
                    c.source == "managed"
                        && c.package_version.as_deref() == Some(opti_streamline::VERSION)
                        && c.versions == [opti_streamline::VERSION],
                    "OptiScaler Streamline 版本不匹配"
                );
            }
            if c.kind == opti_accel::KIND {
                ensure!(
                    c.source == "managed"
                        && c.package_version
                            .as_ref()
                            .is_some_and(|v| opti_accel::supported_version(v)
                                && c.versions.as_slice() == std::slice::from_ref(v)),
                    "OptiScaler 扩展版本不匹配"
                );
            }
            ensure!(
                c.kind != "streamline"
                    || c.source == "managed"
                        && c.package_version
                            .as_ref()
                            .is_some_and(|v| runtime_files::versions("streamline").contains(v)
                                && c.versions.as_slice() == std::slice::from_ref(v)),
                "原生 Streamline 必须指定受支持的 SDK 版本"
            );
            ensure!(
                c.kind != "encorefg"
                    || c.source == "managed"
                        && c.package_version.as_deref() == Some("2.14.16")
                        && c.versions
                            .iter()
                            .map(|v| normalized(v))
                            .collect::<BTreeSet<_>>()
                            == BTreeSet::from(["2.14.16".into(), "310.9.16".into()]),
                "新增帧生成必须使用完整匹配的组件包"
            );
        }
        Ok(())
    }
    pub fn installable(&self) -> Result<()> {
        self.validate()?;
        for c in &self.components {
            if c.source == "patch" {
                continue;
            }
            if c.preserves_game_files() {
                ensure!(c.kind != "nr", "分享包含多个 NR 版本，请手动核对");
                continue;
            }
            if c.source == "managed" {
                if matches!(
                    c.kind.as_str(),
                    "streamline"
                        | yanyun::KIND
                        | opti_streamline::KIND
                        | opti_accel::KIND
                        | renodx::KIND
                ) {
                    continue;
                }
                if c.kind == "encorefg" {
                    ensure!(
                        runtime_files::versions("encorefg")
                            .contains(c.package_version.as_ref().context("新增帧生成版本缺失")?),
                        "新增帧生成组件版本不可用"
                    );
                    continue;
                }
                ensure!(
                    c.package_version
                        .as_ref()
                        .is_some_and(|v| runtime_files::versions("xemfg").contains(v)),
                    "分享包含未收录的 XeSS 版本，可仅安装方案并手动核对运行库"
                );
                continue;
            }
            ensure!(
                c.versions.len() == 1,
                "分享包含多个运行库版本，可仅安装方案并手动核对运行库"
            );
            let version = normalized(&c.versions[0]);
            let known = if c.kind == "nr" {
                version == "310.9.16"
            } else {
                ["sr", "rr", "fg"].contains(&c.kind.as_str())
                    && runtime_files::versions(&c.kind).contains(&version)
            };
            ensure!(
                known,
                "分享中的运行库版本未收录，可仅安装方案并手动核对运行库"
            );
        }
        let managed = self
            .components
            .iter()
            .filter(|c| c.source == "managed" && matches!(c.kind.as_str(), "xess_fg" | "xell"))
            .collect::<Vec<_>>();
        ensure!(
            managed.is_empty()
                || managed.len() == 2
                    && managed.iter().any(|c| c.kind == "xess_fg")
                    && managed.iter().any(|c| c.kind == "xell")
                    && managed[0].package_version == managed[1].package_version,
            "分享的 XeSS 组件不完整或版本不一致"
        );
        Ok(())
    }
    pub fn verify_prepared(&self, files: &BTreeMap<String, Vec<u8>>) -> Result<()> {
        for component in self.components.iter().filter(|c| c.source == "patch") {
            let versions = files
                .iter()
                .filter(|(name, _)| {
                    kind(name.rsplit('/').next().unwrap_or(name)) == Some(component.kind.as_str())
                })
                .map(|(_, bytes)| {
                    let mut file = tempfile::Builder::new()
                        .prefix("rtxfg-version-")
                        .suffix(".dll")
                        .tempfile()?;
                    file.write_all(bytes)?;
                    file.as_file().sync_all()?;
                    // Windows version APIs cannot read a NamedTempFile while
                    // its delete-on-close handle is open. Keep the path guard,
                    // but close the writer before inspecting the PE resource.
                    let path = file.into_temp_path();
                    let version = win::file_version(&path)
                        .with_context(|| format!("无法读取配套运行库版本：{}", component.kind))?
                        .0;
                    Ok(normalized(&version))
                })
                .collect::<Result<BTreeSet<_>>>()?;
            ensure!(
                !component.versions.iter().any(|v| v == "unknown")
                    && versions == component.versions.iter().map(|v| normalized(v)).collect(),
                "当前补丁配套运行库与分享不同，尚未安装；可选择仅安装方案（{}：分享 {}，当前 {}）",
                label(&component.kind),
                component.versions.join(" / "),
                versions.iter().cloned().collect::<Vec<_>>().join(" / ")
            );
        }
        Ok(())
    }
    pub fn preflight(
        &self,
        targets: &[core::DeploymentTarget],
        recipe: &crate::recommendations::Recipe,
    ) -> Result<()> {
        self.compatible_with(&recipe.scheme, &recipe.entries)?;
        for c in &self.components {
            let mut matched = false;
            for target in targets {
                matched |= c.preflight_target(target, recipe)?.is_some();
            }
            ensure!(
                c.kind != "streamline" || matched,
                "此游戏没有可更新的原生 Streamline 插件，可取消运行库后安装方案"
            );
        }
        Ok(())
    }
    /// Check the shared components before downloads or filesystem inspection.
    pub fn compatible_with(&self, scheme: &str, entries: &[String]) -> Result<()> {
        self.installable()?;
        ensure!(
            !self.components.iter().any(|c| c.kind == renodx::KIND)
                || scheme == crate::mfg_unlock::SCHEME,
            "此方案不支持 MFG Unlock 专用 Streamline"
        );
        if scheme == crate::mfg_unlock::SCHEME {
            ensure!(
                self.components.iter().all(|c| c.source != "patch"
                    && (c.source != "managed"
                        || !matches!(c.kind.as_str(), "xess_fg" | "xell")
                        || c.package_version.as_deref() == Some(renodx::INTEL_VERSION))),
                "MFG Unlock 运行库不匹配"
            );
        }
        ensure!(
            !self.has_opti_accel() || scheme == crate::optiscaler_nr::SCHEME,
            "此方案不支持 SR/RR 扩展"
        );
        ensure!(
            !self
                .components
                .iter()
                .any(|c| c.kind == opti_streamline::KIND)
                || scheme == crate::optiscaler_nr::SCHEME,
            "此方案不支持 OptiScaler 专用 Streamline"
        );
        if self
            .components
            .iter()
            .any(|c| c.kind == "nr" && c.source == "game")
        {
            ensure_nr_scheme(scheme)?;
        }
        ensure!(
            !self
                .components
                .iter()
                .any(|c| c.source == "managed" && matches!(c.kind.as_str(), "xess_fg" | "xell"))
                || matches!(scheme, "rtx40mfg-1.3.3-hf2" | crate::mfg_unlock::SCHEME)
                    && !entries.iter().any(|e| e.ends_with(".asi")),
            "此方案不能使用独立 XeSS 运行库"
        );
        ensure!(
            !self.components.iter().any(|c| c.kind == "encorefg")
                || scheme == crate::encore::SCHEME,
            "此方案不支持新增 DLSS 帧生成组件"
        );
        Ok(())
    }
    pub(crate) fn has_opti_accel(&self) -> bool {
        self.components.iter().any(|c| c.kind == opti_accel::KIND)
    }
    pub fn verify_installed(&self, targets: &[core::DeploymentTarget]) -> Result<()> {
        let mut native_matched = false;
        for target in targets {
            let actual = capture(target)?;
            for expected in &self.components {
                if expected.kind == renodx::KIND
                    && matches!(
                        renodx::Route::inspect(target),
                        renodx::Route::Native | renodx::Route::GameStreamline
                    )
                {
                    continue;
                }
                if expected.kind == "streamline" {
                    if !runtime_files::inspect(target, "streamline").applicable {
                        continue;
                    }
                    native_matched = true;
                }
                if expected.preserves_game_files() {
                    // Explicitly retained native files are not claimed to be
                    // an exact reproduction of the author's installation.
                    let status = runtime_files::inspect(target, &expected.kind);
                    ensure!(
                        status.available && status.present,
                        "游戏原有运行库缺失，请刷新后检查"
                    );
                    continue;
                }
                ensure!(
                    actual.components.iter().any(|c| c.kind == expected.kind
                        && c.source == expected.source
                        && (expected.kind != yanyun::KIND
                            || c.package_version == expected.package_version)
                        && c.versions
                            .iter()
                            .map(|v| normalized(v))
                            .collect::<BTreeSet<_>>()
                            == expected.versions.iter().map(|v| normalized(v)).collect()),
                    "运行库版本未完整匹配分享，参数尚未应用；请刷新后检查"
                );
            }
        }
        ensure!(
            native_matched || !self.components.iter().any(|c| c.kind == "streamline"),
            "未匹配到分享中的原生 Streamline 插件"
        );
        Ok(())
    }
    pub(crate) fn prepare_yanyun(
        &self,
        targets: &[core::DeploymentTarget],
        installing_patch: bool,
        github: bool,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(cloud::CloudProgress),
    ) -> Result<Option<yanyun::Component>> {
        let needed = self.components.iter().any(|c| {
            c.kind == yanyun::KIND
                && (installing_patch || targets.iter().any(|t| c.needs_install(t)))
        });
        if !needed {
            return Ok(None);
        }
        let kit = yanyun::Component::prepare(github, cancel, &mut |transfer| {
            progress(cloud::CloudProgress {
                transfer,
                proxy: label(yanyun::KIND).into(),
                package_index: 1,
                package_count: 1,
            })
        })?;
        for target in targets {
            kit.preflight(target)?;
        }
        Ok(Some(kit))
    }

    pub fn install(
        &self,
        targets: &[core::DeploymentTarget],
        github: bool,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(cloud::CloudProgress),
        yanyun: Option<&yanyun::Component>,
    ) -> Result<()> {
        let mut intel = false;
        // A newly installed RR file alone would look like native DLSS input and mask the empty SR destination.
        let mut ordered: Vec<_> = self.components.iter().collect();
        ordered.sort_by_key(|c| c.kind != "sr");
        for c in ordered {
            let needed: Vec<_> = targets
                .iter()
                .filter(|t| c.needs_install(t))
                .cloned()
                .collect();
            if needed.is_empty() {
                continue;
            }
            let mut report = |transfer| {
                progress(cloud::CloudProgress {
                    transfer,
                    proxy: label(&c.kind).into(),
                    package_index: 1,
                    package_count: 1,
                })
            };
            if c.kind == renodx::KIND {
                for t in &needed {
                    let set = renodx::PrivateSet::prepare(
                        t,
                        renodx::Route::inspect(t),
                        github,
                        cancel,
                        &mut report,
                    )?;
                    ensure!(
                        !cancel.load(std::sync::atomic::Ordering::Relaxed),
                        "操作已取消"
                    );
                    set.install(t)?;
                }
            } else if c.kind == opti_streamline::KIND {
                let sl = opti_streamline::Component::prepare(github, cancel, &mut report)?;
                for target in &needed {
                    ensure!(
                        !cancel.load(std::sync::atomic::Ordering::Relaxed),
                        "操作已取消"
                    );
                    sl.install(target)?;
                }
            } else if c.kind == opti_accel::KIND {
                let ext = opti_accel::Component::prepare(
                    c.package_version
                        .as_deref()
                        .context("OptiScaler 扩展版本不匹配")?,
                    github,
                    cancel,
                    &mut report,
                )?;
                for target in &needed {
                    ensure!(
                        !cancel.load(std::sync::atomic::Ordering::Relaxed),
                        "操作已取消"
                    );
                    ext.install(target)?;
                }
            } else if c.kind == yanyun::KIND {
                let kit = yanyun.context("燕云套件尚未准备完成")?;
                for target in &needed {
                    ensure!(
                        !cancel.load(std::sync::atomic::Ordering::Relaxed),
                        "操作已取消"
                    );
                    kit.install(target)?;
                }
            } else if c.source == "managed" {
                if matches!(c.kind.as_str(), "encorefg" | "streamline") {
                    runtime_files::install_version(
                        &needed,
                        &c.kind,
                        c.package_version.as_deref().context("新增帧生成版本未知")?,
                        github,
                        cancel,
                        &mut report,
                    )?;
                } else if !intel {
                    runtime_files::install_version(
                        &needed,
                        "xemfg",
                        c.package_version.as_deref().context("XeSS 版本未知")?,
                        github,
                        cancel,
                        &mut report,
                    )?;
                    intel = true;
                }
            } else if c.kind == "nr" {
                if let Some(first) = needed.first()
                    && core::record(&first.directory)?.is_some_and(|r| {
                        matches!(
                            r.backend.as_str(),
                            crate::mfg_unlock::BACKEND | crate::optiscaler_nr::BACKEND
                        )
                    })
                {
                    let nr = neural_runtime::OptiScalerCompanion::prepare(
                        &needed,
                        github,
                        cancel,
                        &mut report,
                    )?;
                    for target in &needed {
                        nr.install(target, cancel)?;
                    }
                } else {
                    neural_runtime::install_many(&needed, "310.9.16", github, cancel, &mut report)?;
                }
            } else {
                runtime_files::install_version(
                    &needed,
                    &c.kind,
                    &normalized(&c.versions[0]),
                    github,
                    cancel,
                    &mut report,
                )?;
            }
        }
        Ok(())
    }
}

/// A copied inventory may include NR left over from a different patch.
pub fn ensure_nr_scheme(scheme: &str) -> Result<()> {
    ensure!(
        [
            crate::encore::SCHEME,
            crate::optiscaler_nr::SCHEME,
            crate::mfg_unlock::SCHEME,
            "rtx40mfg-1.3.3-hf2"
        ]
        .contains(&scheme),
        "此方案不支持分享中的 DLSSNR 运行库"
    );
    Ok(())
}

fn opti_host_version(target: &core::DeploymentTarget) -> Result<String> {
    let record = core::record(&target.directory)?.context("请先安装 OptiScaler")?;
    target.validate_record(&record)?;
    let version = record
        .upstream_version
        .or(record.payload_version)
        .unwrap_or_default();
    ensure!(
        record.backend == crate::optiscaler_nr::BACKEND && opti_accel::supported_version(&version),
        "OptiScaler 扩展版本不匹配"
    );
    Ok(version)
}

pub fn capture(target: &core::DeploymentTarget) -> Result<Snapshot> {
    let has_kit = yanyun::shared_installation(target)?;
    let mut groups: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
    let mut add = |kind: &str, source: &str, path: &std::path::Path| -> Result<()> {
        let p = core::no_links(path)?;
        if p.is_file() {
            groups
                .entry((source.into(), kind.into()))
                .or_default()
                .insert(file_version(&p));
        }
        Ok(())
    };
    for status in runtime_files::inspect_all(target) {
        if (has_kit && status.kind == "nr")
            || matches!(status.kind.as_str(), "xemfg" | "encorefg" | "streamline")
        {
            continue;
        }
        for path in status.paths {
            // A native FG transaction also owns its matched Streamline plugins
            // and license. Those are dependencies, not additional DLSS-G builds.
            if path.file_name().and_then(|n| n.to_str()).and_then(kind)
                == Some(status.kind.as_str())
            {
                add(&status.kind, "game", &path)?;
            }
        }
    }
    let nr = neural_runtime::inspect(target);
    if nr.present && !has_kit {
        add("nr", "game", &nr.path)?;
    }
    if let Some(record) = core::record(&target.directory)? {
        target.validate_record(&record)?;
        for name in record.hashes.keys() {
            // MFG chooses these per recipient after inspecting the game.
            // Reporting a private SR/FG DLL as an ordinary patch file would
            // require it to be inside the base ZIP, failing before deployment.
            if record.backend == crate::rtxmfg::BACKEND
                && crate::rtxmfg::scene::ALL_PRIVATE.contains(&name.as_str())
            {
                continue;
            }
            if record.backend == crate::optiscaler_nr::BACKEND
                && name.starts_with("OptiScaler/streamline/")
            {
                continue;
            }
            if let Some(k) = kind(name.rsplit('/').next().unwrap_or(name)) {
                add(k, "patch", &target.directory.join(name))?;
            }
        }
    }
    let intel = runtime_files::inspect(target, "xemfg");
    // Only tag a matching pair in the game root as RenoDX companions.
    // Other games may ship one of those files for their own renderer.
    let package = if intel.present {
        runtime_files::installed_package_version(target, "xemfg")?
    } else {
        None
    };
    if package.is_some() || !renodx::is_host(target)? {
        for path in &intel.paths {
            if let Some(k) = path.file_name().and_then(|n| n.to_str()).and_then(kind) {
                add(k, "managed", path)?;
            }
        }
    }
    let mut components: Vec<Component> = groups
        .into_iter()
        .map(|((source, kind), versions)| Component {
            package_version: if source == "managed" {
                package.clone()
            } else {
                None
            },
            kind,
            source,
            versions: versions.into_iter().collect(),
        })
        .collect();
    if has_kit {
        components.push(Component {
            kind: yanyun::KIND.into(),
            source: "managed".into(),
            versions: vec![yanyun::RUNTIME_VERSION.into()],
            package_version: Some(yanyun::KIT_VERSION.into()),
        });
    }
    if opti_accel::installed(target)? {
        let version = opti_host_version(target)?;
        components.push(Component {
            kind: opti_accel::KIND.into(),
            source: "managed".into(),
            versions: vec![version.clone()],
            package_version: Some(version),
        });
    }
    if renodx::installed(target)? {
        components.push(Component {
            kind: renodx::KIND.into(),
            source: "managed".into(),
            versions: vec![renodx::VERSION.into()],
            package_version: Some(renodx::VERSION.into()),
        });
    }
    if opti_streamline::installed(target)? {
        components.push(Component {
            kind: opti_streamline::KIND.into(),
            source: "managed".into(),
            versions: vec![opti_streamline::VERSION.into()],
            package_version: Some(opti_streamline::VERSION.into()),
        });
    }
    if let Some(version) = runtime_files::installed_package_version(target, "streamline")? {
        components.push(Component {
            kind: "streamline".into(),
            source: "managed".into(),
            versions: vec![version.clone()],
            package_version: Some(version),
        });
    }
    if let Some(package_version) = runtime_files::installed_package_version(target, "encorefg")? {
        components.push(Component {
            kind: "encorefg".into(),
            source: "managed".into(),
            versions: vec!["2.14.16".into(), "310.9.16".into()],
            package_version: Some(package_version),
        });
    }
    let snapshot = Snapshot {
        schema: 1,
        components,
    };
    snapshot.validate()?;
    Ok(snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn snapshot(version: &str) -> Snapshot {
        Snapshot {
            schema: 1,
            components: vec![Component {
                kind: "sr".into(),
                source: "game".into(),
                versions: vec![version.into()],
                package_version: None,
            }],
        }
    }
    #[test]
    fn grouped_inventory_preserves_game_and_patch_versions_and_selection() {
        let mut s = snapshot("310.5.2");
        for (kind, source, version) in [
            ("fg", "patch", "310.9.16"),
            ("sr", "patch", "310.9.16"),
            ("fg", "game", "310.5.2"),
        ] {
            s.components.push(Component {
                kind: kind.into(),
                source: source.into(),
                versions: vec![version.into()],
                package_version: None,
            });
        }
        let rows = grouped(&s.components);
        assert_eq!(
            rows.iter().map(|(k, _)| *k).collect::<Vec<_>>(),
            ["sr", "fg"]
        );
        for (_, group) in rows {
            assert_eq!(group.len(), 2);
            assert!(
                group
                    .iter()
                    .any(|c| c.source == "game" && c.versions == ["310.5.2"])
            );
            assert!(
                group
                    .iter()
                    .any(|c| c.source == "patch" && c.versions == ["310.9.16"])
            );
        }
        assert_eq!(
            preview_action("patch", true, false, true, None),
            "随补丁安装"
        );
        assert_eq!(
            preview_action("patch", false, true, true, None),
            "核对已安装补丁"
        );
        assert_eq!(
            preview_action("game", true, false, true, Some(RuntimeStep::Replace)),
            "未选择"
        );
        assert_eq!(
            preview_action("game", true, true, true, Some(RuntimeStep::Replace)),
            "将替换"
        );
        assert_eq!(
            preview_action("game", true, true, true, Some(RuntimeStep::Keep)),
            "保留本机"
        );
        assert_eq!(
            preview_action("patch", true, true, false, None),
            "当前无法安装"
        );
        assert_eq!(
            preview_action("game", true, true, true, None),
            "正在检查本机…"
        );
    }

    #[test]
    fn runtime_preview_uses_the_same_native_version_check_as_the_installer() {
        let c = snapshot("310.9.16").components.remove(0);
        let mut status = runtime_files::Status {
            available: true,
            present: true,
            versions: BTreeSet::from(["310.9.16.0".into()]),
            ..Default::default()
        };
        assert!(c.matches_native(&status));
        status.versions.insert("310.5.2".into());
        assert!(!c.matches_native(&status));
        status.versions.remove("310.5.2");
        status.present = false;
        assert!(!c.matches_native(&status));
    }
    #[test]
    fn version_inventory_is_bounded_and_never_accepts_paths() {
        for v in ["310.9.16", "310.9.16.0", "unknown"] {
            snapshot(v).validate().unwrap();
        }
        for v in ["C:/Users/me", "https://x/y", "", "NaN", "1.2", "1.2.3.4.5"] {
            assert!(snapshot(v).validate().is_err());
        }
        let mut s = snapshot("310.9.16");
        s.components.push(s.components[0].clone());
        assert!(s.validate().is_err());
    }
    #[test]
    fn unavailable_versions_are_not_replaced_with_latest() {
        snapshot("310.9.16.0").installable().unwrap();
        assert!(snapshot("999.1.0").components[0].preserves_game_files());
        assert!(snapshot("unknown").installable().is_err());
    }
    #[test]
    fn multi_version_native_inventory_does_not_download_or_replace_files() -> Result<()> {
        let mut s = snapshot("310.5.0");
        s.components[0].versions.push("310.7.0".into());
        assert!(s.components[0].preserves_game_files());
        s.installable()?;
        s.install(
            &[],
            false,
            &AtomicBool::new(false),
            &mut |_| {
                panic!("native reference inventory must never start a download");
            },
            None,
        )?;
        // Unlisted native versions are retained, never substituted with latest.
        assert!(snapshot("999.1.0").components[0].preserves_game_files());
        s.components[0].kind = "nr".into();
        assert!(s.installable().is_err());
        Ok(())
    }
    #[test]
    fn intel_is_a_complete_same_version_sdk_pair() {
        let mut s = Snapshot {
            schema: 1,
            components: vec![Component {
                kind: "xess_fg".into(),
                source: "managed".into(),
                versions: vec!["2.1.0.0".into()],
                package_version: Some("3.0.2".into()),
            }],
        };
        assert!(s.installable().is_err());
        let mut xell = s.components[0].clone();
        xell.kind = "xell".into();
        s.components.push(xell);
        s.installable().unwrap();
        s.components[1].package_version = Some("3.0.1".into());
        assert!(s.installable().is_err());
    }
    #[test]
    fn missing_patch_runtime_is_rejected_before_install() {
        let mut s = snapshot("310.9.16");
        s.components[0].source = "patch".into();
        assert!(s.verify_prepared(&BTreeMap::new()).is_err());
    }
    #[test]
    fn encore_reinstall_can_supply_removed_rr_but_other_schemes_cannot() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let exe = dir.path().join("FixtureGame.exe");
        std::fs::copy(std::env::current_exe()?, &exe)?;
        let target = core::DeploymentTarget::for_game(&exe);
        let mut shared = snapshot("310.9.16");
        shared.components[0].kind = "rr".into();
        let mut recipe: crate::recommendations::Recipe =
            serde_json::from_value(serde_json::json!({
                "schema":1,"game":{"id":"steam:2012510","name":"Fixture"},
                "title":"Fixture","notes":"","scheme":crate::encore::SCHEME,"patchVersion":"2.1.0",
                "entries":["version.dll"],"renderer":"dx12","gpuModel":"","driver":"",
                "gpuAlias":"unchanged","neuralRuntime":"none"
            }))?;
        shared.preflight(std::slice::from_ref(&target), &recipe)?;
        for scheme in [crate::upstream040::SCHEME, "rtx40mfg-1.3.3-hf2"] {
            recipe.scheme = scheme.into();
            assert!(
                shared
                    .preflight(std::slice::from_ref(&target), &recipe)
                    .is_err()
            );
        }
        assert!(
            !dir.path().join("nvngx_dlssd.dll").exists(),
            "preflight must not write files"
        );
        Ok(())
    }
    #[test]
    fn neural_runtime_compatibility_is_checked_before_game_access() -> Result<()> {
        let mut s = snapshot("310.9.16");
        s.components[0].kind = "nr".into();
        for scheme in [crate::encore::SCHEME, "rtx40mfg-1.3.3-hf2"] {
            s.compatible_with(scheme, &["dxgi.dll".into()])?;
        }
        for scheme in [
            crate::upstream040::SCHEME,
            crate::recommendation_presets::MFG_161_COMPAT,
            "rtxfg-0.3.5-dx12-vulkan",
        ] {
            let error = s.compatible_with(scheme, &["dxgi.dll".into()]).unwrap_err();
            assert!(error.to_string().contains("DLSSNR"));
        }
        // An ordinary SR inventory remains valid on the same older schemes.
        snapshot("310.9.16").compatible_with(crate::upstream040::SCHEME, &["dxgi.dll".into()])?;
        Ok(())
    }
    #[test]
    #[cfg(windows)]
    fn prepared_bytes_keep_the_same_windows_version_as_the_closed_source() -> Result<()> {
        // Use an existing Windows PE solely as a version-resource fixture;
        // nothing is loaded or installed. No signed patch fixtures are required.
        let source =
            std::path::PathBuf::from(std::env::var("SystemRoot")?).join("System32/kernel32.dll");
        // Windows can virtualize kernel32's version at its system location for
        // an unmanifested test harness. Establish the baseline from a copy.
        let fixture = tempfile::tempdir()?;
        let copied = fixture.path().join("version-fixture.dll");
        std::fs::copy(&source, &copied)?;
        let expected = file_version(&copied);
        assert_ne!(expected, "unknown");
        let mut snapshot = snapshot(&expected);
        snapshot.components[0].source = "patch".into();
        let files = BTreeMap::from([("components/nvngx_dlss.dll".into(), std::fs::read(source)?)]);
        snapshot.verify_prepared(&files)?;
        snapshot.components[0].versions[0].push_str(".0");
        snapshot.verify_prepared(&files)?;
        snapshot.components[0].versions[0] = "999.1.0".into();
        assert!(snapshot.verify_prepared(&files).is_err());
        Ok(())
    }
}
