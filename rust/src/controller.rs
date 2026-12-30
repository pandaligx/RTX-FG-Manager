use anyhow::{Context, Result};
use rtx_fg_manager::{
    cleanup, cloud, core, game_names, gpu_alias, hags, i18n, preferences, runtime_files,
    scanner::{self, Game},
    updater, upstream040, win,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
#[cfg(test)]
mod preset_regressions;
#[derive(Clone, Debug, Default)]
pub struct ScanProgress {
    pub directories: u64,
    pub skipped: u64,
    pub path: String,
}

/// A second request for the same path may be issued after a write or a
/// catalog refresh, before the original worker finishes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PresetReadId {
    epoch: u64,
    request: u64,
}

pub enum Event {
    InstallOptionsPrepared(Result<PatchInstallPlan>),
    GameNamesCached(game_names::Catalog),
    GameIdentities(u64, Vec<(String, String, Value)>),
    GameNames(Result<game_names::Catalog>, bool),
    Catalog(cloud::Catalog),
    RuntimeCatalogCached(u64, rtx_fg_manager::runtime_catalog::Catalog),
    RuntimeCatalog(u64, Result<rtx_fg_manager::runtime_catalog::Catalog>),
    Deployments(u64, String, Box<rtx_fg_manager::deployment::Snapshot>),
    Uninstalled(u64, String),
    CleanupPreview(u64, String, Vec<rtx_fg_manager::cleanup_pending::Plan>),
    Scan(scanner::Report),
    ScanProgress(ScanProgress),
    Progress(String),
    PayloadProgress(cloud::CloudProgress),
    PatchResult(bool),
    Games(Vec<Game>),
    CustomFolder(String, String),
    Statuses(u64, Vec<(String, String)>),
    RefreshDone,
    Status(String, String),
    Evidence(String, scanner::Evidence),
    PresetRead {
        exe: String,
        values: Option<(String, rtx_fg_manager::presets::Values)>,
        profile: Option<String>,
        running: bool,
        ticket: PresetReadId,
        consistent: bool,
    },
    PresetApplied(String, String, rtx_fg_manager::presets::Values),
    PresetReadFailed(String, String, bool, PresetReadId),
    Devices(Vec<gpu_alias::Device>),
    Gpu(Vec<(String, i32)>),
    Hags(Result<hags::State>),
    Icons(Vec<(String, Option<image::RgbaImage>)>),
    Log(String),
    Warning(String),
    TaskWarning(bool, String),
    TaskCancelled(bool),
    Notice(String),
    Done,
    Blocked(BlockedOperation),
    RetryReady(RetryRequest),
    Checked(Result<Option<updater::Manifest>>, bool, Arc<AtomicBool>),
    Download(PathBuf),
    DownloadProgress(updater::DownloadProgress),
    UpdateDone,
    Installed,
    RenamePrepared(Result<()>),
    ResetPrepared(Result<()>),
    ResetStartup(Result<()>, Option<PathBuf>),
    Saved(Result<()>),
    SmokeWritten,
}
pub struct Channel {
    tx: mpsc::Sender<Event>,
    task_scope: Option<bool>,
}
struct Completion(Channel);
struct RefreshCompletion(Channel);
impl Drop for RefreshCompletion {
    fn drop(&mut self) {
        self.0.send(Event::RefreshDone);
    }
}
impl Drop for Completion {
    fn drop(&mut self) {
        self.0.send(Event::Done);
    }
}
impl Clone for Channel {
    fn clone(&self) -> Self {
        Self {
            tx: self.tx.clone(),
            task_scope: self.task_scope,
        }
    }
}
impl Channel {
    fn report_error(&self, error: anyhow::Error) {
        if rtx_fg_manager::transfer::is_cancelled(&error) {
            self.send(Event::TaskCancelled(self.task_scope.unwrap_or(false)));
        } else {
            self.send(Event::Warning(format!("{error:#}")));
        }
    }
    pub fn send(&self, e: Event) {
        let e = match (self.task_scope, e) {
            (Some(update), Event::Warning(message)) => Event::TaskWarning(update, message),
            (_, event) => event,
        };
        let _ = self.tx.send(e);
    }
    pub fn job(&self, f: impl FnOnce(&Channel) -> Result<()> + Send + 'static) {
        let c = self.clone();
        std::thread::spawn(move || {
            if let Err(e) = f(&c) {
                c.send(Event::Warning(format!("{e:#}")));
            }
        });
    }
    pub fn operation(&self, f: impl FnOnce(&Channel) -> Result<()> + Send + 'static) {
        let mut c = self.clone();
        c.task_scope = Some(false);
        std::thread::spawn(move || {
            let _completion = Completion(c.clone());
            let result = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&c))) {
                Ok(result) => result,
                Err(_) => Err(anyhow::anyhow!("后台操作异常终止，请检查操作日志后重试")),
            };
            // The failure must reach the owning task before Completion emits Done.
            if let Err(error) = result {
                c.report_error(error);
            }
        });
    }
}
#[derive(Clone)]
pub enum RetryAction {
    Recommendation(
        Box<rtx_fg_manager::recommendations::Recipe>,
        Option<uuid::Uuid>,
        rtx_fg_manager::recommendation_presets::Action,
    ),
    Patch(bool, BTreeSet<String>),
    InstallNr(&'static str),
    RemoveNr,
    Runtime(&'static str, bool, String),
    Apply,
    DeleteCleanup(Vec<rtx_fg_manager::cleanup_pending::Plan>),
    CleanupResiduals(Vec<core::DeploymentTarget>),
}
#[derive(Clone)]
pub struct RetryRequest {
    action: RetryAction,
    epoch: u64,
    fingerprint: String,
}
#[derive(Clone)]
pub struct BlockedOperation {
    request: RetryRequest,
    pub processes: Vec<win::BlockingProcess>,
}
impl BlockedOperation {
    pub fn can_terminate(&self) -> bool {
        !self.processes.is_empty()
            && self
                .processes
                .iter()
                .all(win::BlockingProcess::can_terminate)
    }
}
fn defer_if_running(
    c: &Channel,
    targets: &[core::DeploymentTarget],
    request: RetryRequest,
) -> Result<bool> {
    let mut processes = BTreeMap::new();
    for target in targets {
        let detected = if matches!(
            &request.action,
            RetryAction::Patch(true, _)
                | RetryAction::CleanupResiduals(_)
                | RetryAction::DeleteCleanup(_)
                | RetryAction::RemoveNr
                | RetryAction::Runtime(_, true, _)
        ) {
            cleanup::blocking_processes(target)?
        } else {
            core::blocking_processes(target)?
        };
        for process in detected {
            processes.insert(process.pid, process);
        }
    }
    if processes.is_empty() {
        return Ok(false);
    }
    c.send(Event::Blocked(BlockedOperation {
        request,
        processes: processes.into_values().collect(),
    }));
    Ok(true)
}
#[derive(Clone, Default)]
pub struct NativeSelections {
    pub runtimes: BTreeMap<String, BTreeSet<runtime_files::NativeComponent>>,
    pub yanyun: BTreeSet<String>,
    pub opti_nr: BTreeSet<String>,
    pub opti_accel: BTreeSet<String>,
    pub renodx_fg: BTreeMap<String, runtime_files::renodx::Route>,
    pub renodx_intel: BTreeSet<String>,
}
impl NativeSelections {
    pub fn for_dialog(options: &[DlssgInstallOption]) -> Self {
        use runtime_files::{NativeComponent as N, renodx::Route};
        let mut selections = Self::default();
        for option in options {
            let pair = [N::FrameGeneration, N::Streamline];
            if option.miles_profile
                && option.renodx == Some(Route::Native)
                && !option.anti_cheat
                && pair
                    .iter()
                    .all(|kind| !option.unavailable.contains_key(kind))
            {
                selections.runtimes.insert(option.exe.clone(), pair.into());
            }
        }
        selections
    }

    fn clear(&mut self) {
        *self = Self::default();
    }
}
fn dlssg_native_options(scheme: &str) -> bool {
    matches!(
        scheme,
        upstream040::SCHEME | cloud::DELTA_041_SCHEME | rtx_fg_manager::mfg_unlock::SCHEME
    )
}
#[derive(Clone)]
pub struct DlssgInstallOption {
    pub mfg_warning: bool,
    pub exe: String,
    pub game: String,
    pub patch_label: String,
    pub miles_profile: bool,
    pub renodx: Option<runtime_files::renodx::Route>,
    pub anti_cheat: bool,
    /// Present for the supported game/package; the bool indicates a free DXGI entry.
    pub yanyun: Option<bool>,
    pub unavailable: BTreeMap<runtime_files::NativeComponent, String>,
}
pub struct PatchInstallPlan {
    pub fingerprint: String,
    pub paths: BTreeSet<String>,
    pub choices: Vec<rtx_fg_manager::encore_install::Choice>,
    pub opti_options: Vec<(String, String, bool)>,
    pub dlssg_options: Vec<DlssgInstallOption>,
}
struct PatchRequest {
    clean: bool,
    targets: BTreeSet<String>,
}
#[derive(Default)]
struct PatchSummary {
    total: usize,
    succeeded: usize,
    failed: usize,
}
type DisplayCache = Arc<
    Mutex<
        BTreeMap<
            String,
            (
                Vec<(u64, u64)>,
                Instant,
                rtx_fg_manager::deployment::Snapshot,
            ),
        >,
    >,
>;

// The active data directory can differ from LOCALAPPDATA after --data-dir or
// UAC elevation. Write guards must protect the actual controller directory.
fn ensure_directory_outside_data(
    directory: &std::path::Path,
    data: &std::path::Path,
) -> Result<()> {
    let directory = core::no_links(directory)?;
    let data = core::no_links(data)?;
    anyhow::ensure!(
        !core::within(&directory, &data),
        "不能部署到管理器缓存或设置目录"
    );
    Ok(())
}

// Display-only metadata cache. All writes and ownership checks use core's full validation.
fn parameter_target(game: &Game) -> core::DeploymentTarget {
    // A library card may be a launcher in a different directory. Settings are
    // represented by the first real deployment, just as installation is.
    let paths = game.deployment_executables();
    game.deployment_target(std::path::Path::new(paths.first().unwrap_or(&game.exe)))
}

struct ParameterSnapshot {
    values: Option<(String, rtx_fg_manager::presets::Values)>,
    consistent: bool,
}
fn inspect_game_parameters(
    game: &Game,
    catalog: &cloud::Catalog,
    mut inspect: impl FnMut(
        &core::DeploymentTarget,
        &cloud::Catalog,
    ) -> Result<Option<(String, rtx_fg_manager::presets::Values)>>,
) -> Result<ParameterSnapshot> {
    let targets = game.deployment_targets();
    let first = parameter_target(game);
    let values = inspect(&first, catalog)?;
    let normalize = |target: &core::DeploymentTarget,
                     value: Option<(String, rtx_fg_manager::presets::Values)>| {
        value.and_then(|(scheme, values)| {
            let policy = catalog.scheme_policies.get(&scheme)?;
            let record = core::record(&target.directory).ok().flatten();
            let policy = record
                .as_ref()
                .map(|r| {
                    rtx_fg_manager::presets::policy_for_version(
                        policy,
                        r.upstream_version
                            .as_deref()
                            .or(r.payload_version.as_deref()),
                    )
                })
                .unwrap_or_else(|| policy.clone());
            let mut normalized =
                rtx_fg_manager::presets::defaults(&policy.parameter_profile, &policy.defaults);
            normalized.extend(values);
            rtx_fg_manager::presets::Context::new(&scheme, &policy, &target.game_exe)
                .normalize(&mut normalized);
            Some((scheme, policy.parameter_profile, normalized))
        })
    };
    let baseline = normalize(&first, values.clone());
    // A primary-folder success is not proof that a multi-folder apply completed.
    // Unreadable, missing or differently configured siblings keep the draft retryable.
    let consistent = baseline.is_some()
        && targets.iter().all(|target| {
            core::key(&target.directory) == core::key(&first.directory)
                || inspect(target, catalog).is_ok_and(|v| normalize(target, v) == baseline)
        });
    Ok(ParameterSnapshot { values, consistent })
}

fn uses_explicit_edits(profile: &str) -> bool {
    matches!(
        profile,
        rtx_fg_manager::encore::PROFILE
            | rtx_fg_manager::optiscaler_nr::PROFILE
            | rtx_fg_manager::anr::PROFILE
            | rtx_fg_manager::mfg_unlock::PROFILE
            | rtx_fg_manager::mfg_unlock::x86::PROFILE
            | rtx_fg_manager::rtxmfg::PROFILE
            | rtx_fg_manager::upstream040::PROFILE
            | rtx_fg_manager::upstream040::PROFILE_041
            | rtx_fg_manager::upstream040::PROFILE_043
    )
}

fn read_json_preset_values(
    target: &core::DeploymentTarget,
    profile: &str,
) -> Result<rtx_fg_manager::presets::Values> {
    let config = match profile {
        rtx_fg_manager::optiscaler_nr::PROFILE => rtx_fg_manager::optiscaler_nr::CONFIG,
        rtx_fg_manager::anr::PROFILE => rtx_fg_manager::anr::CONFIG,
        rtx_fg_manager::mfg_unlock::x86::PROFILE => {
            return rtx_fg_manager::mfg_unlock::x86::read_at(target);
        }
        rtx_fg_manager::mfg_unlock::PROFILE => return rtx_fg_manager::mfg_unlock::read_at(target),
        rtx_fg_manager::encore::PROFILE => rtx_fg_manager::encore::CONFIG,
        rtx_fg_manager::rtxmfg::PROFILE => core::record(&target.directory)?
            .as_ref()
            .map_or(rtx_fg_manager::rtxmfg::CONFIG, core::Record::config_name),
        rtx_fg_manager::upstream040::PROFILE
        | rtx_fg_manager::upstream040::PROFILE_041
        | rtx_fg_manager::upstream040::PROFILE_043 => core::INI,
        _ => anyhow::bail!("不支持的配置协议"),
    };
    let path = core::no_links(&target.directory.join(config))?;
    anyhow::ensure!(path.metadata()?.len() <= 1024 * 1024, "配置文件过大");
    let bytes = std::fs::read(path)?;
    if profile == rtx_fg_manager::optiscaler_nr::PROFILE {
        rtx_fg_manager::presets::read_values(&bytes, profile)
    } else if profile == rtx_fg_manager::anr::PROFILE {
        rtx_fg_manager::anr::read(&bytes)
    } else if profile == rtx_fg_manager::encore::PROFILE {
        let record = core::record(&target.directory)?;
        let version = record.as_ref().and_then(|r| {
            r.upstream_version
                .as_deref()
                .or(r.payload_version.as_deref())
        });
        rtx_fg_manager::encore::read_for_version(&bytes, version)
    } else if rtx_fg_manager::upstream040::is_profile(profile) {
        let record = core::record(&target.directory)?;
        let actual =
            rtx_fg_manager::upstream040::profile_for_version(record.as_ref().and_then(|r| {
                r.upstream_version
                    .as_deref()
                    .or(r.payload_version.as_deref())
            }));
        rtx_fg_manager::presets::read_values(&bytes, actual)
    } else {
        let mut values = rtx_fg_manager::rtxmfg::read(&bytes)?;
        values.extend(rtx_fg_manager::rtxmfg_settings::read_ui_at(target)?);
        Ok(values)
    }
}

fn display_stamp(target: &core::DeploymentTarget) -> Result<Vec<(u64, u64)>> {
    use rtx_fg_manager::platform::MetadataExt;
    let exe = core::no_links(&target.game_exe)?;
    let dir = &target.directory;
    let mut paths = vec![exe.clone(), dir.join(core::OWN).join(core::MARKER)];
    paths.extend(core::PROXIES.iter().map(|n| dir.join(n)));
    paths.extend(
        [
            "nvngx_dlssnr.dll",
            ".rtx-fg-nr/ownership.json",
            ".rtx-fg-runtimes/sr/ownership.json",
            ".rtx-fg-runtimes/rr/ownership.json",
            ".rtx-fg-runtimes/fg/ownership.json",
            ".rtx-fg-runtimes/optiscaler-sl/ownership.json",
            ".rtx-fg-runtimes/optiscaler-srrr/ownership.json",
            ".rtx-fg-runtimes/xemfg/ownership.json",
            core::INI,
            rtx_fg_manager::rtxmfg::CONFIG,
            rtx_fg_manager::rtxmfg::MOD_CONFIG,
            rtx_fg_manager::rtxmfg::MOD_UI_CONFIG,
            rtx_fg_manager::rtxmfg::UI_CONFIG,
            rtx_fg_manager::transfusion::CONFIG,
            rtx_fg_manager::anr::CONFIG,
            rtx_fg_manager::mfg_unlock::CONFIG,
            rtx_fg_manager::mfg_unlock::CORE,
            rtx_fg_manager::mfg_unlock::x86::CONFIG,
            rtx_fg_manager::mfg_unlock::x86::CORE,
            "OptiScaler.ini",
            rtx_fg_manager::encore::CONFIG,
            rtx_fg_manager::encore::NOTICES,
            ".rtx-fg-v3/encore-upgrade.json",
            ".rtx-fg-v3/rtxmfg-upgrade.json",
            "rtxfg_vk_bridge.dll",
            ".rtx-fg-script.json",
            ".rtx-fg-manager.json",
            ".rtx-fg-v3-legacy.json",
        ]
        .iter()
        .map(|n| dir.join(n)),
    );
    paths
        .into_iter()
        .map(|p| {
            core::no_links(&p)?;
            match std::fs::metadata(&p) {
                Ok(m) => Ok((m.file_size(), m.last_write_time())),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((0, 0)),
                Err(e) => Err(e.into()),
            }
        })
        .collect()
}
#[derive(Default)]
pub struct RuntimeCatalogLoad {
    loading: bool,
    usable: bool,
    online: bool,
    pending: bool,
    error: Option<String>,
}
impl RuntimeCatalogLoad {
    pub fn loading(&self) -> bool {
        self.loading
    }
    pub fn failed(&self) -> bool {
        self.error.is_some()
    }
    pub fn message(&self) -> &'static str {
        if self.loading {
            if self.usable {
                "正在刷新版本清单，现有版本仍可使用…"
            } else {
                "正在加载版本清单…"
            }
        } else if self.failed() {
            if self.usable {
                "版本清单加载失败，继续使用缓存版本。点击“刷新”重试。"
            } else {
                "版本清单加载失败，当前使用内置版本。点击“刷新”重试。"
            }
        } else if self.pending {
            "清单已获取，当前操作完成后更新。"
        } else if self.online {
            "版本清单已更新"
        } else if self.usable {
            "正在使用缓存版本，可点击“刷新”获取最新清单。"
        } else {
            "历史版本尚未加载，点击“刷新”获取。"
        }
    }
    pub fn single_version_hint(&self, kind: &str) -> &'static str {
        if kind == "xemfg" {
            "此组件当前仅提供一个版本"
        } else if self.loading {
            "正在获取其他版本…"
        } else if self.failed() || !self.online {
            "历史版本暂不可用，可点击顶部“刷新”重试"
        } else {
            "此组件当前仅提供一个版本"
        }
    }
}

pub struct Controller {
    pub game_names: Arc<game_names::Catalog>,
    pub names_busy: bool,
    pub names_status: String,
    names_generation: u64,
    names_cancel: Arc<AtomicBool>,
    pub catalog: cloud::Catalog,
    pending_catalog: Option<cloud::Catalog>,
    pending_runtime_catalog: Option<(rtx_fg_manager::runtime_catalog::Catalog, bool)>,
    pub runtime_catalog_load: RuntimeCatalogLoad,
    runtime_catalog_generation: u64,
    runtime_catalog_cancel: Arc<AtomicBool>,
    pub data: PathBuf,
    pub reset_available: bool,
    pub reset_backup: Option<PathBuf>,
    pub state: Value,
    pub store: Option<preferences::Store>,
    pub read_only: bool,
    pub tr: i18n::Translator,
    pub channel: Channel,
    pub rx: mpsc::Receiver<Event>,
    pub games: Vec<Game>,
    /// Changes whenever library contents or ordering can invalidate search indices.
    pub library_revision: u64,
    pub selected: BTreeSet<String>,
    pub focus: Option<String>,
    pub statuses: BTreeMap<String, String>,
    pub deployments: BTreeMap<String, rtx_fg_manager::deployment::Snapshot>,
    pub evidence: BTreeMap<String, Option<scanner::Evidence>>,
    pub disk_presets: BTreeMap<(String, String), rtx_fg_manager::presets::Values>,
    disk_profiles: BTreeMap<(String, String), (u64, String)>,
    preset_baselines: BTreeMap<(String, String), rtx_fg_manager::presets::Values>,
    pub running_games: BTreeSet<String>,
    preset_reads: BTreeMap<String, PresetReadId>,
    next_preset_read: u64,
    pub logs: VecDeque<String>,
    pub page: u8,
    pub busy: bool,
    pub tasks: rtx_fg_manager::task_progress::Tasks,
    pub critical: bool,
    pub status_epoch: u64,
    pub refresh_busy: bool,
    pub refresh_pending: bool,
    pending_preset_save: bool,
    pub icons: BTreeMap<String, Option<Arc<gpui::RenderImage>>>,
    pub cancel: Arc<AtomicBool>,
    pub progress: String,
    pub scan_progress: Option<ScanProgress>,
    pub payload_progress: Option<cloud::CloudProgress>,
    pub neural_versions: BTreeMap<String, &'static str>,
    display_cache: DisplayCache,
    patch_summary: Option<PatchSummary>,
    save_revision: u64,
    pub save_error: Option<String>,
    pub update_busy: bool,
    pub checking: bool,
    pub update_installing: bool,
    pub update_status: String,
    pub update_cancel: Arc<AtomicBool>,
    pub update: Option<updater::Manifest>,
    pub update_offer: bool,
    /// Only background checks/downloads are cancelled when the switch is turned off.
    pub background_update: bool,
    pub download: Option<PathBuf>,
    pub download_progress: updater::DownloadProgress,
    pub last_check: Instant,
    pub devices: Vec<gpu_alias::Device>,
    pub device_index: usize,
    pub alias_index: usize,
    pub gpu: String,
    pub hags: Option<hags::State>,
    pub hags_busy: bool,
    pub hags_writing: bool,
    pub hags_error: Option<String>,
    hags_checked: Instant,
    hags_cancel: Arc<AtomicBool>,
    pub warning: Option<String>,
    pub blocked: Option<BlockedOperation>,
    pub notice: Option<String>,
    pub information: Option<String>,
    pub confirm: Option<String>,
    pending_cleanup: Option<(u64, String, Vec<rtx_fg_manager::cleanup_pending::Plan>)>,
    pending_patch: Option<PatchRequest>,
    pub patch_install_plan: Option<PatchInstallPlan>,
    selected_native_components: NativeSelections,
    encore_install_values: BTreeMap<String, rtx_fg_manager::presets::Values>,
    encore_components: BTreeMap<String, rtx_fg_manager::encore_components::Components>,
    resume_install: Option<BTreeSet<String>>,
    pub search: String,
    pub smoke: Option<PathBuf>,
    pub closing: bool,
    pub saved: bool,
}
impl Controller {
    pub fn new(
        data: PathBuf,
        mut state: Value,
        error: Option<String>,
        smoke: Option<PathBuf>,
    ) -> Self {
        if state.get("download_source").is_none() {
            let explicit = state["cloud_source"]
                .as_str()
                .or_else(|| state["update_source"].as_str());
            state["download_source"] = json!(match explicit {
                Some("github") => "github".to_owned(),
                Some("gitee" | "gitcode" | "domestic") => "domestic".to_owned(),
                _ => win::region(),
            });
        }
        let tr = i18n::Translator::new(state["language"].as_str().unwrap_or("system"));
        let (tx, rx) = mpsc::channel();
        let channel = Channel {
            tx,
            task_scope: None,
        };
        let mut games: Vec<Game> = state["games"]
            .as_array()
            .map(|v| {
                v.iter()
                    .filter_map(|g| serde_json::from_value(g.clone()).ok())
                    .collect()
            })
            .unwrap_or_default();
        for game in &mut games {
            game.repair_renderer();
        }
        let read_only = error.is_some();
        let mut app = Self {
            game_names: Arc::new(game_names::bundled()),
            names_busy: false,
            names_status: String::new(),
            names_generation: 0,
            names_cancel: Arc::new(AtomicBool::new(false)),
            catalog: cloud::offline_catalog(),
            pending_catalog: None,
            pending_runtime_catalog: None,
            runtime_catalog_load: RuntimeCatalogLoad::default(),
            runtime_catalog_generation: 0,
            runtime_catalog_cancel: Arc::new(AtomicBool::new(false)),
            data: data.clone(),
            reset_available: rtx_fg_manager::reset::available(&data),
            reset_backup: rtx_fg_manager::reset::backup(&data),
            state,
            store: (!read_only).then(|| preferences::Store::new(data)),
            read_only,
            tr,
            channel,
            rx,
            games,
            library_revision: 0,
            selected: BTreeSet::new(),
            focus: None,
            statuses: BTreeMap::new(),
            deployments: BTreeMap::new(),
            evidence: BTreeMap::new(),
            disk_presets: BTreeMap::new(),
            disk_profiles: BTreeMap::new(),
            preset_baselines: BTreeMap::new(),
            running_games: BTreeSet::new(),
            preset_reads: BTreeMap::new(),
            next_preset_read: 0,
            logs: VecDeque::new(),
            page: 0,
            busy: false,
            tasks: Default::default(),
            critical: false,
            status_epoch: 0,
            refresh_busy: false,
            refresh_pending: false,
            pending_preset_save: false,
            icons: BTreeMap::new(),
            cancel: Arc::new(AtomicBool::new(false)),
            progress: String::new(),
            scan_progress: None,
            payload_progress: None,
            neural_versions: BTreeMap::new(),
            display_cache: Arc::new(Mutex::new(BTreeMap::new())),
            patch_summary: None,
            save_revision: 0,
            save_error: None,
            update_busy: false,
            checking: false,
            update_installing: false,
            update_status: String::new(),
            update_cancel: Arc::new(AtomicBool::new(false)),
            update: None,
            update_offer: false,
            background_update: false,
            download: None,
            download_progress: Default::default(),
            last_check: Instant::now(),
            devices: Vec::new(),
            device_index: 0,
            alias_index: 0,
            gpu: String::new(),
            hags: None,
            hags_busy: false,
            hags_writing: false,
            hags_error: None,
            hags_checked: Instant::now(),
            hags_cancel: Arc::new(AtomicBool::new(false)),
            warning: error,
            blocked: None,
            notice: None,
            information: None,
            confirm: None,
            pending_cleanup: None,
            pending_patch: None,
            patch_install_plan: None,
            selected_native_components: NativeSelections::default(),
            encore_install_values: BTreeMap::new(),
            encore_components: BTreeMap::new(),
            resume_install: None,
            search: String::new(),
            smoke,
            closing: false,
            saved: false,
        };
        if app.smoke.is_some()
            && let Some(path) = app.state["smoke_catalog"].as_str()
        {
            match core::read_json(std::path::Path::new(path), 1024 * 1024)
                .and_then(|v| Ok(serde_json::from_value::<cloud::Catalog>(v)?))
                .and_then(|c| {
                    c.validate()?;
                    Ok(c)
                }) {
                Ok(c) => app.catalog = c,
                Err(e) => app.warning = Some(e.to_string()),
            }
        }
        app.migrate_presets();
        // Older builds persisted uncommitted drafts indefinitely. They were
        // never applied to the game; discard them on migration, then read disk.
        app.discard_presets(None);
        app.log("游戏库已载入。扫描仅查找游戏，安装前请退出游戏。");
        if let Some(message) = app
            .state
            .as_object_mut()
            .and_then(|s| s.remove("recovery_notice"))
            .and_then(|v| v.as_str().map(str::to_owned))
        {
            app.log(&message);
            app.notice = Some(message);
        }
        if app.smoke.is_some() && app.boolean("smoke_focus", false) {
            app.focus = app.games.first().map(|g| g.exe.clone());
        }
        app.refresh();
        #[cfg(not(test))]
        {
            app.identify_game_names();
            if app.smoke.is_none() && !app.read_only {
                app.names_busy = true;
                let data = app.data.clone();
                let github = app.choice("download_source", "domestic") == "github";
                let cancel = app.names_cancel.clone();
                app.channel.job(move |c| {
                    let cached = game_names::cached(&data);
                    c.send(Event::GameNamesCached(cached.clone()));
                    let checked = game_names::refresh_due(&data);
                    let result = if checked {
                        game_names::refresh(&data, &cached, github, &cancel)
                    } else {
                        Ok(cached)
                    };
                    c.send(Event::GameNames(result, checked));
                    Ok(())
                });
            }
        }
        #[cfg(not(test))]
        app.refresh_hags();
        if app.smoke.is_none() {
            let prefer_github = app.choice("download_source", "domestic") == "github";
            app.refresh_runtime_catalog();
            let cancel = app.cancel.clone();
            app.channel.job(move |c| {
                c.send(Event::Catalog(cloud::cached()));
                match cloud::refresh_with_options(prefer_github, &cancel, |p| {
                    if !p.detail.is_empty() {
                        c.send(Event::Log(p.detail));
                    }
                }) {
                    Ok(catalog) => c.send(Event::Catalog(catalog)),
                    Err(e) => c.send(Event::Log(e.to_string())),
                }
                Ok(())
            });
        }
        // Unit tests inject hardware events. A real GPU probe can otherwise
        // race the in-memory preferences under test. UI smoke builds still probe.
        #[cfg(not(test))]
        app.channel.job(|c| {
            if let Ok(g) = win::gpu_names() {
                c.send(Event::Gpu(g));
            }
            match gpu_alias::enumerate() {
                Ok(v) => c.send(Event::Devices(v)),
                Err(e) => c.send(Event::Log(e.to_string())),
            }
            Ok(())
        });
        if app.smoke.is_none() && !app.read_only && app.automatic_updates() {
            app.check_update(true)
        }
        if app.smoke.is_some() && app.boolean("smoke_scan", false) {
            app.scan(win::drives());
        }
        // Explicit --ui-smoke only: exercise current-version downloads without
        // changing production version checks or normal saved preferences.
        if app.smoke.is_some() && app.boolean("smoke_update", false) {
            app.page = 2;
            if let Ok(m) = serde_json::from_value::<updater::Manifest>(
                app.state["smoke_update_manifest"].clone(),
            ) && m.validate(&m.version).is_ok()
                && updater::safe_url(&m.url).is_ok()
            {
                app.update = Some(m);
                app.update_offer = app.boolean("smoke_update_offer", false);
                // Presentation fixture only. install_update rejects every smoke session.
                if app.boolean("smoke_update_ready", false) {
                    app.download = Some(app.data.join("ui-smoke-never-install"));
                    app.update_status = "更新已就绪".into();
                }
                if app.update_offer {
                    app.page = 0;
                }
            }
            if let Ok(p) = serde_json::from_value::<updater::DownloadProgress>(
                app.state["smoke_update_progress"].clone(),
            ) {
                app.update_status = p.label().into();
                app.download_progress = p;
            }
        }
        // Explicit UI smoke fixtures only; no network or game mutations. Use the
        // normal channel, task owner and cancellation path for overlay checks.
        if app.smoke.is_some()
            && let Ok(events) = serde_json::from_value::<Vec<(updater::DownloadProgress, u64)>>(
                app.state["smoke_downloads"].clone(),
            )
            && !events.is_empty()
            && events.len() <= 64
        {
            app.begin_work("下载组件");
            let cancel = app.cancel.clone();
            app.channel.operation(move |c| {
                for (transfer, delay) in events {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    c.send(Event::PayloadProgress(cloud::CloudProgress {
                        transfer,
                        proxy: String::new(),
                        package_index: 0,
                        package_count: 0,
                    }));
                    let start = std::time::Instant::now();
                    while start.elapsed() < std::time::Duration::from_millis(delay.min(30000))
                        && !cancel.load(Ordering::Relaxed)
                    {
                        std::thread::sleep(std::time::Duration::from_millis(25));
                    }
                }
                Ok(())
            });
        }
        app
    }
    pub fn text(&self, s: &str) -> String {
        self.tr.t(s)
    }
    pub fn cloud_label(&self, p: &cloud::Package) -> String {
        let name = match p.scheme_id.as_str() {
            "upstream-0.3.5-310-9" => {
                return format!("Dlssg_for_sm86 · {}", p.release_label());
            }
            cloud::DELTA_SCHEME | cloud::DELTA_041_SCHEME => {
                return format!("{} · {}", self.text("小南瓜方案"), p.release_label());
            }
            upstream040::PIPO_SCHEME => {
                let version = p.upstream_version.as_deref().unwrap_or(&p.version);
                return format!(
                    "Dlssg_for_sm86-MFG-version · {} · DX12",
                    version.trim_end_matches("-pipo")
                );
            }
            upstream040::PIPO_VULKAN_SCHEME => Some("Dlssg_for_sm86-MFG-version · sm86-7 · Vulkan"),
            "rtx40mfg-1.3.3-hf2" => {
                return format!(
                    "MFG-Unlocker · {}",
                    p.upstream_version.as_deref().unwrap_or(&p.version)
                );
            }
            "dlssg-transfusion-1.4.5.3" => {
                return format!(
                    "RTX-Encore · {}",
                    p.upstream_version.as_deref().unwrap_or(&p.version)
                );
            }
            _ => None,
        };
        name.map(|n| self.text(n)).unwrap_or_else(|| {
            p.labels
                .get(&self.tr.language)
                .cloned()
                .unwrap_or_else(|| self.text(&p.label))
        })
    }
    pub fn project_name(&self, id: &str) -> String {
        let name = match self.catalog.project(id) {
            upstream040::SCHEME => "Dlssg_for_sm86",
            cloud::DELTA_041_SCHEME | cloud::DELTA_SCHEME => "小南瓜方案",
            upstream040::PIPO_SCHEME => "Dlssg_for_sm86-MFG-version",
            rtx_fg_manager::rtxmfg_upgrade::SCHEME => "MFG Unlocker",
            rtx_fg_manager::encore::SCHEME => "RTX Encore",
            rtx_fg_manager::anr::SCHEME => "ANR FG",
            rtx_fg_manager::mfg_unlock::SCHEME => "MFG Unlock (RenoDX)",
            rtx_fg_manager::mfg_unlock::x86::SCHEME => "MFG Unlock (RenoDX) · 32-bit DXVK",
            rtx_fg_manager::optiscaler_nr::SCHEME => "OptiScaler-NR-PreSR-MFG",
            _ => return self.cloud_label(self.catalog.selected(id)),
        };
        self.text(name)
    }
    fn release_choice(&self, exe: Option<&str>, id: &str) -> Option<&str> {
        let game = exe.and_then(|e| self.games.iter().find(|g| g.exe == e));
        game.and_then(|g| g.extra.get("release_choices"))
            .or_else(|| exe.is_none().then(|| &self.state["release_choices"]))
            .and_then(|v| v.get(id))
            .and_then(Value::as_str)
    }
    /// Older receipts in one project may have different scheme IDs.
    pub fn project_package(&self, id: &str) -> &cloud::Package {
        let project = self.catalog.project(id);
        if self.catalog.project(&self.cloud_scheme()) == project {
            return self.current_package();
        }
        let exe = self.focus.as_deref();
        let saved = self.release_choice(exe, project);
        if let Some((installed, _, _)) = exe
            .and_then(|e| self.deployments.get(e))
            .and_then(|d| d.common.as_ref())
            && self.catalog.project(installed) == project
            && self.catalog.is_installable(installed)
        {
            let package = self.package_for(exe, installed);
            if saved.is_none_or(|v| v == package.release()) {
                return package;
            }
        }
        saved
            .and_then(|v| {
                self.catalog
                    .releases(project)
                    .into_iter()
                    .find(|p| p.release() == v)
            })
            .unwrap_or_else(|| self.package_for(exe, project))
    }
    pub fn package_for(&self, exe: Option<&str>, id: &str) -> &cloud::Package {
        let saved = self.release_choice(exe, id);
        let installed = exe
            .and_then(|e| self.deployments.get(e))
            .and_then(|d| d.parameter_versions.get(id))
            .filter(|set| set.len() == 1)
            .and_then(|set| set.first())
            .map(String::as_str);
        saved
            .into_iter()
            .chain(installed)
            .find_map(|version| self.catalog.release_package(id, version))
            .unwrap_or_else(|| self.catalog.selected(id))
    }
    pub fn current_package(&self) -> &cloud::Package {
        self.package_for(self.focus.as_deref(), &self.cloud_scheme())
    }
    pub fn selected_catalog(&self, id: &str) -> std::borrow::Cow<'_, cloud::Catalog> {
        self.catalog
            .for_release(id, self.package_for(self.focus.as_deref(), id).release())
    }
    pub fn choose_release(&mut self, id: String, version: String) {
        if self.busy
            || self.read_only
            || self.closing
            || !self.catalog.is_installable(&id)
            || self.catalog.project(&self.cloud_scheme()) != self.catalog.project(&id)
            || self.catalog.release_package(&id, &version).is_none()
        {
            return;
        }
        let series = self.cloud_series();
        let mut entries = self.proxies();
        let selected = self.catalog.for_release(&id, &version);
        let allowed = selected.proxies(&id);
        entries.retain(|e| allowed.contains(e));
        if entries.is_empty() || entries.len() > selected.selection_limit(&id) {
            entries = vec![
                allowed
                    .iter()
                    .find(|s| *s == "version.dll")
                    .unwrap_or(&allowed[0])
                    .clone(),
            ];
        }
        self.set_release_selection(id, version, series, entries);
    }
    fn set_release_selection(
        &mut self,
        id: String,
        version: String,
        series: usize,
        entries: Vec<String>,
    ) {
        let choices = if let Some(exe) = &self.focus {
            let Some(game) = self.games.iter_mut().find(|g| &g.exe == exe) else {
                return;
            };
            game.extra
                .entry("release_choices")
                .or_insert_with(|| json!({}))
        } else {
            &mut self.state["release_choices"]
        };
        if !choices.is_object() {
            *choices = json!({});
        }
        choices[&id] = json!(version);
        choices[self.catalog.project(&id)] = json!(version);
        self.set_selection(id, series, entries);
    }
    pub fn cloud_scheme(&self) -> String {
        self.scheme_for(self.focus.as_deref())
    }
    pub fn x86_target(&self, exe: Option<&str>) -> bool {
        exe.and_then(|e| self.deployments.get(e))
            .is_some_and(|s| s.x86)
            && self
                .catalog
                .is_installable(rtx_fg_manager::mfg_unlock::x86::SCHEME)
    }
    pub fn scheme_for(&self, exe: Option<&str>) -> String {
        if self.x86_target(exe) {
            return rtx_fg_manager::mfg_unlock::x86::SCHEME.to_owned();
        }
        let requested = exe
            .and_then(|exe| self.games.iter().find(|g| g.exe == exe))
            .and_then(|g| g.extra.get("deployment_choice"))
            .and_then(|v| v.get("scheme"))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| {
                exe.and_then(|e| self.deployments.get(e))
                    .and_then(|d| d.common.as_ref())
                    .map(|d| d.0.clone())
            })
            .unwrap_or_else(|| self.choice("cloud_scheme", &self.catalog.default_scheme));
        let id = self
            .catalog
            .selected(Self::saved_scheme_id(&requested))
            .scheme_id
            .clone();
        let series = self.series_for(exe);
        if id == rtx_fg_manager::mfg_unlock::x86::SCHEME {
            return self.catalog.default_scheme.clone();
        }
        if self.catalog.supports_series(&id, series) {
            id
        } else {
            self.compatible_scheme(exe, series)
        }
    }
    pub fn cloud_series(&self) -> usize {
        self.series_for(self.focus.as_deref())
    }
    pub fn series_for(&self, exe: Option<&str>) -> usize {
        if let Some(series) = exe
            .and_then(|e| self.games.iter().find(|g| g.exe == e))
            .and_then(|g| g.extra.get("deployment_choice"))
            .and_then(|v| v.get("series"))
            .and_then(Value::as_u64)
            .filter(|n| *n <= 2)
        {
            return series as usize;
        }
        if let Some(series) = exe
            .and_then(|e| self.deployments.get(e))
            .and_then(|d| d.common.as_ref())
            .and_then(|d| d.2)
            .filter(|n| *n <= 2)
        {
            return series;
        }
        if let Some(series) = self.state["cloud_series"].as_u64()
            && series <= 2
        {
            return series as usize;
        }
        if self.choice("backend", "native30").ends_with("20") {
            0
        } else {
            1
        }
    }
    // Only translate a remembered selection. Deployment records and shared presets
    // keep the original ID so a Vulkan configuration cannot be applied to DX12.
    fn saved_scheme_id(id: &str) -> &str {
        match id {
            upstream040::PIPO_VULKAN_SCHEME => upstream040::PIPO_SCHEME,
            id if id.starts_with("initial-") => "initial",
            id if id.contains("experimental") => "native-0.2.6-stable",
            id => id,
        }
    }
    fn compatible_scheme(&self, exe: Option<&str>, series: usize) -> String {
        let remembered = exe
            .and_then(|e| self.games.iter().find(|g| g.exe == e))
            .and_then(|g| g.extra.get("series_schemes"))
            .or_else(|| self.state.get("series_schemes"))
            .and_then(|v| v.get(series.to_string()))
            .and_then(Value::as_str);
        remembered
            .map(Self::saved_scheme_id)
            .filter(|id| {
                *id != rtx_fg_manager::mfg_unlock::x86::SCHEME
                    && self.catalog.supports_series(id, series)
            })
            .map(str::to_owned)
            .or_else(|| {
                self.catalog
                    .supports_series(&self.catalog.default_scheme, series)
                    .then(|| self.catalog.default_scheme.clone())
            })
            .or_else(|| {
                self.catalog
                    .schemes()
                    .iter()
                    .find(|s| self.catalog.supports_series(&s.scheme_id, series))
                    .map(|p| p.scheme_id.clone())
            })
            .unwrap_or_else(|| self.catalog.default_scheme.clone())
    }
    #[cfg(test)]
    pub fn select_series(&mut self, series: usize) {
        if self.busy || series > 2 {
            return;
        }
        let old = self.cloud_scheme();
        let scheme = if self.catalog.supports_series(&old, series) {
            old.clone()
        } else {
            self.compatible_scheme(self.focus.as_deref(), series)
        };
        let proxies = self.catalog.proxies(&scheme);
        let first = if proxies.iter().any(|p| p == "version.dll") {
            "version.dll".into()
        } else {
            proxies.first().cloned().unwrap_or_default()
        };
        let selected = if scheme == old {
            self.proxies()
        } else {
            vec![first]
        };
        self.set_selection(scheme.clone(), series, selected);
        if old != scheme {
            self.log("已切换到此显卡系列的兼容方案；尚未修改游戏文件。");
        }
    }
    pub fn choice(&self, key: &str, default: &str) -> String {
        self.state[key].as_str().unwrap_or(default).into()
    }
    pub fn boolean(&self, key: &str, default: bool) -> bool {
        self.state[key].as_bool().unwrap_or(default)
    }
    pub fn parameter_profile(&self) -> String {
        self.parameter_policy(self.focus.as_deref().unwrap_or(""), &self.cloud_scheme())
            .parameter_profile
    }
    /// Editing an installed game must follow the DLL on disk even if the user
    /// has already selected a different download in the release picker.
    pub(crate) fn encore_preset_version(&self, exe: &str) -> Option<&str> {
        use rtx_fg_manager::encore::SCHEME;
        if let Some(s) = self.deployments.get(exe).filter(|s| s.installed > 0) {
            return s
                .neural
                .iter()
                .filter_map(|n| n.encore_version.as_deref())
                .chain(
                    s.parameter_versions
                        .get(SCHEME)
                        .into_iter()
                        .flatten()
                        .map(String::as_str),
                )
                .filter_map(|v| semver::Version::parse(v).ok().map(|n| (n, v)))
                .min_by(|a, b| a.0.cmp(&b.0))
                .map(|(_, v)| v);
        }
        Some(self.package_for(Some(exe), SCHEME).release())
    }

    pub(crate) fn opti_field_available(&self, exe: &str, key: &str) -> bool {
        use rtx_fg_manager::optiscaler_nr::{SCHEME, field_since, supports_field};
        if field_since(key).is_none() {
            return true;
        }
        let versions = self
            .deployments
            .get(exe)
            .and_then(|d| d.parameter_versions.get(SCHEME))
            .filter(|versions| !versions.is_empty());
        versions.map_or_else(
            || supports_field(key, self.package_for(Some(exe), SCHEME).release()),
            |versions| versions.iter().all(|v| supports_field(key, v)),
        )
    }

    fn parameter_policy(&self, exe: &str, scheme: &str) -> cloud::Policy {
        let mut policy = if scheme == rtx_fg_manager::encore::SCHEME {
            rtx_fg_manager::presets::policy_for_version(
                &self.catalog.scheme_policies[scheme],
                self.encore_preset_version(exe),
            )
        } else {
            self.catalog
                .release_policy(scheme, self.package_for(Some(exe), scheme).release())
                .expect("a selectable scheme has a parameter policy")
        };
        if let Some(installed) = self.deployments.get(exe)
            && installed.schemes.contains(scheme)
            && installed
                .parameter_versions
                .get(scheme)
                .is_none_or(|versions| {
                    versions.is_empty()
                        || versions
                            .iter()
                            .any(|v| !rtx_fg_manager::delta::supports_six_x(v))
                })
        {
            policy
                .capabilities
                .remove(rtx_fg_manager::delta::SIX_X_CAPABILITY);
        }
        if let Some((epoch, profile)) = self.disk_profiles.get(&(exe.into(), scheme.into()))
            && *epoch == self.status_epoch
        {
            if policy.parameter_profile != *profile {
                policy.parameter_profile = profile.clone();
                policy.defaults.clear();
            }
            return policy;
        }
        if let Some(profiles) = self
            .deployments
            .get(exe)
            .and_then(|d| d.parameter_profiles.get(scheme))
            && profiles.len() == 1
            && let Some(profile) = profiles.first()
            && policy.parameter_profile != *profile
        {
            policy.parameter_profile = profile.clone();
            policy.defaults.clear();
        }
        policy
    }
    pub fn mfg_language(&self, game: &Game) -> &'static str {
        if let Some(override_value) = game.mfg_menu_language() {
            return override_value;
        }
        // The Insert menu can change the same preference while the manager is
        // closed. Only an unsaved choice in the install picker takes precedence.
        let language = self
            .disk_presets
            .get(&(
                game.exe.clone(),
                rtx_fg_manager::rtxmfg_upgrade::SCHEME.into(),
            ))
            .and_then(|v| v.get(rtx_fg_manager::rtxmfg::asi::LANGUAGE));
        match language.map(String::as_str) {
            Some("zh-CN") => "zh-CN",
            Some("en") => "en",
            _ => "region",
        }
    }

    pub fn preset_values(&self, exe: &str) -> rtx_fg_manager::presets::Values {
        self.preset_values_for(exe, &self.scheme_for(Some(exe)))
    }
    fn preset_defaults(
        &self,
        profile: &str,
        defaults: &rtx_fg_manager::presets::Values,
    ) -> rtx_fg_manager::presets::Values {
        let mut values = rtx_fg_manager::presets::defaults(profile, defaults);
        if profile == rtx_fg_manager::encore::PROFILE {
            rtx_fg_manager::encore::localize_defaults(&mut values, &self.tr.language);
        }
        values
    }
    fn preset_values_for(&self, exe: &str, scheme: &str) -> rtx_fg_manager::presets::Values {
        let policy = &self.parameter_policy(exe, scheme);
        let profile = &policy.parameter_profile;
        let mut values = self.preset_defaults(profile, &policy.defaults);
        if scheme == rtx_fg_manager::encore::SCHEME
            && self
                .deployments
                .get(exe)
                .is_some_and(|s| s.installed == 0 && s.status == "未部署")
        {
            // An undeployed snapshot from another release cannot supply the
            // current release's defaults. Keep only explicit session edits.
            values.extend(self.explicit_preset_values(exe, scheme));
            return values;
        }
        if let Some(game) = self.games.iter().find(|g| g.exe == exe) {
            if let Some(saved) = game.extra.get("preset_options").and_then(|v| {
                v.get(profile).or_else(|| {
                    (profile == rtx_fg_manager::upstream040::PROFILE)
                        .then(|| v.get("upstream035"))
                        .flatten()
                })
            }) {
                if let Ok(saved) =
                    serde_json::from_value::<rtx_fg_manager::presets::Values>(saved.clone())
                {
                    for (key, value) in saved {
                        let item = BTreeMap::from([(key.clone(), value.clone())]);
                        if rtx_fg_manager::presets::validate(profile, &item).is_ok() {
                            values.insert(key, value);
                        }
                    }
                }
            } else if profile.starts_with("upstream")
                && let Some(old) = game
                    .extra
                    .get("upstream_options")
                    .and_then(|v| serde_json::from_value::<core::UpstreamOptions>(v.clone()).ok())
                    .filter(|o| o.validate().is_ok())
            {
                values.extend(BTreeMap::from([
                    ("optimized".into(), u8::from(old.optimized).to_string()),
                    (
                        "max_generated_frames".into(),
                        old.max_generated_frames.to_string(),
                    ),
                    ("preset".into(), old.preset),
                    ("logging_level".into(), old.logging_level.to_string()),
                ]));
            }
        }
        if profile == "native026" && self.series_for(Some(exe)) == 0 {
            values.insert("hardware_bilinear".into(), "0".into());
        }
        let scheme = scheme.to_owned();
        let game = self.games.iter().find(|g| g.exe == exe);
        let saved = game
            .and_then(|g| g.extra.get("preset_options_v2"))
            .and_then(|v| v.get(&scheme))
            .and_then(|v| {
                serde_json::from_value::<rtx_fg_manager::presets::Values>(v.clone()).ok()
            });
        let dirty = game
            .and_then(|g| g.extra.get("preset_dirty"))
            .and_then(|v| v.get(&scheme))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if let Some(saved) = &saved {
            for (key, value) in saved {
                if rtx_fg_manager::presets::validate(
                    profile,
                    &BTreeMap::from([(key.clone(), value.clone())]),
                )
                .is_ok()
                {
                    values.insert(key.clone(), value.clone());
                }
            }
        }
        if profile == rtx_fg_manager::rtxmfg::PROFILE {
            // Host fields are local to an installed ASI. A previous install's
            // cached snapshot must never make them appear in standalone mode.
            values.retain(|k, _| !rtx_fg_manager::rtxmfg::asi::local(k));
        }
        if (!dirty || uses_explicit_edits(profile))
            && let Some(disk) = self.disk_presets.get(&(exe.into(), scheme.clone()))
        {
            values.extend(disk.clone());
            if uses_explicit_edits(profile) {
                values.extend(self.explicit_preset_values(exe, &scheme));
            }
        }
        rtx_fg_manager::presets::Context::new(&scheme, policy, std::path::Path::new(exe))
            .normalize(&mut values);
        if profile == "native026" && self.series_for(Some(exe)) == 0 {
            values.insert("hardware_bilinear".into(), "0".into());
        }
        values
    }
    /// Saved snapshots are not edits. In particular, game-menu changes must win
    /// over an old manager snapshot for every field the user has not edited.
    fn explicit_preset_values(&self, exe: &str, scheme: &str) -> rtx_fg_manager::presets::Values {
        let Some(game) = self.games.iter().find(|g| g.exe == exe) else {
            return Default::default();
        };
        let saved = game
            .extra
            .get("preset_options_v2")
            .and_then(|v| v.get(scheme));
        let keys = game
            .extra
            .get("preset_dirty_keys")
            .and_then(|v| v.get(scheme));
        let legacy_dirty = game
            .extra
            .get("preset_dirty")
            .and_then(|v| v.get(scheme))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if !legacy_dirty {
            return Default::default();
        }
        let names: Vec<&str> = if let Some(keys) = keys.and_then(Value::as_array) {
            keys.iter().filter_map(Value::as_str).collect()
        } else if legacy_dirty
            && self.catalog.scheme_policies[scheme].parameter_profile
                == rtx_fg_manager::rtxmfg::PROFILE
        {
            vec![
                "rtx_mode",
                "rtx_target",
                "rtx_preset",
                "rtx_vsync",
                "rtx_reflex_limit",
            ]
        } else if legacy_dirty
            && (rtx_fg_manager::upstream040::is_profile(
                &self.parameter_policy(exe, scheme).parameter_profile,
            ) || !uses_explicit_edits(&self.parameter_policy(exe, scheme).parameter_profile))
        {
            saved
                .and_then(Value::as_object)
                .map(|v| v.keys().map(String::as_str).collect())
                .unwrap_or_default()
        } else if legacy_dirty {
            vec!["tf_mode", "tf_target", "tf_dynamic56", "tf_overlay"]
        } else {
            Vec::new()
        };
        names
            .into_iter()
            .filter_map(|key| {
                if scheme == rtx_fg_manager::optiscaler_nr::SCHEME
                    && !self.opti_field_available(exe, key)
                {
                    return None;
                }
                if rtx_fg_manager::rtxmfg::is_182_key(key)
                    && self.package_for(Some(exe), scheme).release() != "1.8.2"
                {
                    return None;
                }
                if scheme == rtx_fg_manager::mfg_unlock::SCHEME
                    && !rtx_fg_manager::mfg_unlock::supports_field(
                        key,
                        self.package_for(Some(exe), scheme).release(),
                    )
                {
                    return None;
                }
                let value = saved?.get(key)?.as_str()?;
                let item = BTreeMap::from([(key.to_owned(), value.to_owned())]);
                rtx_fg_manager::presets::validate(
                    &self.parameter_policy(exe, scheme).parameter_profile,
                    &item,
                )
                .ok()
                .map(|()| (key.to_owned(), value.to_owned()))
            })
            .collect()
    }
    // Defaults are computed by preset_values_for. A newly scanned game does
    // not need an on-disk copy of every scheme's defaults. Legacy profile
    // maps can feed multiple schemes, so keep the full migration for them.
    fn has_stored_preset(game: &Game, scheme: &str) -> bool {
        game.extra.contains_key("preset_options")
            || game.extra.contains_key("upstream_options")
            || ["preset_options_v2", "preset_dirty", "preset_dirty_keys"]
                .iter()
                .any(|field| game.extra.get(*field).and_then(|v| v.get(scheme)).is_some())
    }
    fn migrate_presets(&mut self) {
        let mut updates = Vec::new();
        let mut clamped = Vec::new();
        for game in &self.games {
            for scheme in self.catalog.scheme_policies.keys().filter(|scheme| {
                Self::has_stored_preset(game, scheme) && self.catalog.is_installable(scheme)
            }) {
                let policy = self.parameter_policy(&game.exe, scheme);
                let policy = &policy;
                let context = rtx_fg_manager::presets::Context::new(
                    scheme,
                    policy,
                    std::path::Path::new(&game.exe),
                );
                let saved = game
                    .extra
                    .get("preset_options_v2")
                    .and_then(|v| v.get(scheme));
                let old = saved.or_else(|| {
                    game.extra
                        .get("preset_options")
                        .and_then(|v| v.get(&policy.parameter_profile))
                });
                let old_count = old
                    .and_then(|v| v.get("max_generated_frames"))
                    .and_then(Value::as_str)
                    .and_then(|v| v.parse::<u32>().ok())
                    .or_else(|| {
                        game.extra
                            .get("upstream_options")
                            .and_then(|v| v.get("max_generated_frames"))
                            .and_then(Value::as_u64)
                            .and_then(|v| u32::try_from(v).ok())
                    });
                let clamp = context.delta
                    && !context.delta_six
                    && old_count.is_some_and(|v| (4..=5).contains(&v));
                if saved.is_none() || clamp {
                    updates.push((
                        game.exe.clone(),
                        scheme.clone(),
                        self.preset_values_for(&game.exe, scheme),
                    ));
                }
                if clamp && game.extra.get("delta_clamp_notified") != Some(&json!(true)) {
                    clamped.push(game.exe.clone());
                }
            }
        }
        if updates.is_empty() && clamped.is_empty() {
            return;
        }
        for (exe, scheme, values) in updates {
            let game = self.games.iter_mut().find(|g| g.exe == exe).unwrap();
            let entry = game
                .extra
                .entry("preset_options_v2")
                .or_insert_with(|| json!({}));
            if !entry.is_object() {
                *entry = json!({});
            }
            entry[scheme] = json!(values);
        }
        for exe in clamped {
            self.games
                .iter_mut()
                .find(|g| g.exe == exe)
                .unwrap()
                .extra
                .insert("delta_clamp_notified".into(), json!(true));
            self.log("所选旧版最高支持 4X，已将倍率调整为 4X。");
            self.notice = Some("所选旧版最高支持 4X，已将倍率调整为 4X。".into());
        }
        self.save();
    }
    /// A cached installation snapshot is not a choice for a fresh installation.
    /// Only call after every deployment directory is confirmed uninstalled.
    fn reset_uninstalled_presets(&mut self, exe: &str) -> bool {
        self.disk_profiles.retain(|(path, _), _| path != exe);
        self.disk_presets.retain(|(path, _), _| path != exe);
        let Some(game) = self.games.iter_mut().find(|game| game.exe == exe) else {
            return false;
        };
        // Older versions saved every scheme for every game. Drop only known,
        // unedited snapshots after all target folders have reported clean.
        // Legacy maps need their v2 entries to mask old profile values.
        let mut changed = false;
        if game.extra.contains_key("preset_dirty_keys")
            && !game.extra.contains_key("preset_options")
            && !game.extra.contains_key("upstream_options")
        {
            for scheme in self.catalog.scheme_policies.keys() {
                if game
                    .extra
                    .get("preset_dirty")
                    .and_then(|m| m.get(scheme))
                    .and_then(Value::as_bool)
                    == Some(false)
                    && game
                        .extra
                        .get("preset_dirty_keys")
                        .and_then(|m| m.get(scheme))
                        .and_then(Value::as_array)
                        .is_some_and(Vec::is_empty)
                    && !self
                        .preset_baselines
                        .contains_key(&(exe.to_owned(), scheme.clone()))
                    && self.catalog.is_installable(scheme)
                {
                    for key in ["preset_options_v2", "preset_dirty", "preset_dirty_keys"] {
                        if let Some(values) = game.extra.get_mut(key).and_then(Value::as_object_mut)
                        {
                            changed |= values.remove(scheme).is_some();
                            if values.is_empty() {
                                game.extra.remove(key);
                            }
                        }
                    }
                }
            }
        }
        let schemes: Vec<_> = self
            .catalog
            .scheme_policies
            .iter()
            .filter(|(scheme, _)| Self::has_stored_preset(game, scheme))
            .map(|(id, p)| (id.clone(), p.clone()))
            .collect();
        for (scheme, policy) in schemes {
            let identity = (exe.to_owned(), scheme.clone());
            let policy = if scheme == rtx_fg_manager::encore::SCHEME
                && self.catalog.is_installable(&scheme)
            {
                rtx_fg_manager::presets::policy_for_version(
                    &policy,
                    Some(self.package_for(Some(exe), &scheme).release()),
                )
            } else {
                policy
            };
            let explicit = self.explicit_preset_values(exe, &scheme);
            let defaults = self.preset_defaults(&policy.parameter_profile, &policy.defaults);
            let mut values = defaults.clone();
            values.extend(explicit);
            rtx_fg_manager::presets::Context::new(&scheme, &policy, std::path::Path::new(exe))
                .normalize(&mut values);
            let keys: Vec<_> = values
                .iter()
                .filter(|(key, value)| defaults.get(*key) != Some(*value))
                .map(|(key, _)| key.clone())
                .collect();
            if let Some(baseline) = self.preset_baselines.get_mut(&identity) {
                *baseline = defaults;
            }
            if let Some(game) = self.games.iter_mut().find(|g| g.exe == exe) {
                for (field, value) in [
                    ("preset_options_v2", json!(values)),
                    ("preset_dirty", json!(!keys.is_empty())),
                    ("preset_dirty_keys", json!(keys)),
                ] {
                    let entry = game.extra.entry(field).or_insert_with(|| json!({}));
                    if !entry.is_object() {
                        *entry = json!({});
                    }
                    if entry.get(&scheme) != Some(&value) {
                        entry[&scheme] = value;
                        changed = true;
                    }
                }
            }
        }
        changed
    }
    /// A completed explicit uninstall also ends drafts from that installation.
    /// Ordinary status refreshes keep edits made for the next installation.
    fn forget_uninstalled_presets(&mut self, exe: &str) -> bool {
        self.preset_baselines.retain(|(path, _), _| path != exe);
        let mut removed = false;
        if let Some(game) = self.games.iter_mut().find(|g| g.exe == exe) {
            for field in [
                "preset_options_v2",
                "preset_options",
                "upstream_options",
                "preset_dirty",
                "preset_dirty_keys",
            ] {
                removed |= game.extra.remove(field).is_some();
            }
        }
        self.reset_uninstalled_presets(exe);
        removed
    }
    pub fn preset_context(&self, exe: &str) -> rtx_fg_manager::presets::Context {
        let scheme = self.scheme_for(Some(exe));
        rtx_fg_manager::presets::Context::new(
            &scheme,
            &self.parameter_policy(exe, &scheme),
            std::path::Path::new(exe),
        )
    }
    pub fn set_game_option(&mut self, exe: &str, key: &str, value: &str) {
        self.set_game_options(exe, &BTreeMap::from([(key.into(), value.into())]));
    }
    /// Apply one logical choice as a single validated draft change. Composite
    /// controls must not save or normalize an intermediate engine/enable state.
    pub fn set_game_options(&mut self, exe: &str, edits: &BTreeMap<String, String>) {
        if self.busy || self.read_only {
            return;
        }
        if self.running_games.contains(exe) || self.preset_read_pending(exe) {
            self.warning = Some(self.text("请先完全退出游戏再修改参数"));
            return;
        }
        let scheme = self.scheme_for(Some(exe));
        let policy = self.parameter_policy(exe, &scheme);
        let profile = policy.parameter_profile.clone();
        let mut values = self.preset_values(exe);
        let identity = (exe.to_owned(), scheme.clone());
        self.preset_baselines
            .entry(identity.clone())
            .or_insert_with(|| values.clone());
        if edits.contains_key("reset") {
            values = self.preset_defaults(&profile, &policy.defaults);
            if profile == rtx_fg_manager::rtxmfg::PROFILE
                && let Some(disk) = self.disk_presets.get(&identity)
            {
                // Reset MFG's defaults without undoing the host's game-specific
                // input, a player's custom generator or menu preferences.
                values.extend(
                    disk.iter()
                        .filter(|(k, _)| rtx_fg_manager::rtxmfg::asi::local(k))
                        .map(|(k, v)| (k.clone(), v.clone())),
                );
            }
        } else {
            values.extend(edits.clone());
            if profile == rtx_fg_manager::rtxmfg::PROFILE {
                rtx_fg_manager::rtxmfg::order_dlss_bounds(
                    &mut values,
                    edits.contains_key("rtx_dlss_high"),
                );
            }
        }
        self.preset_context(exe).normalize(&mut values);
        if rtx_fg_manager::presets::validate(&profile, &values).is_err() {
            return;
        }
        let mut baseline = self.preset_defaults(&profile, &policy.defaults);
        baseline.extend(
            self.disk_presets
                .get(&identity)
                .or_else(|| self.preset_baselines.get(&identity))
                .cloned()
                .unwrap_or_default(),
        );
        self.preset_context(exe).normalize(&mut baseline);
        let changed = baseline != values;
        let mut dirty_keys: BTreeSet<String> = self
            .explicit_preset_values(exe, &scheme)
            .into_keys()
            .collect();
        if uses_explicit_edits(&profile) {
            if edits.contains_key("reset") {
                dirty_keys.extend(values.keys().cloned());
            } else {
                dirty_keys.extend(edits.keys().cloned());
                if profile == rtx_fg_manager::rtxmfg::PROFILE
                    && (edits.contains_key("rtx_dlss_low") || edits.contains_key("rtx_dlss_high"))
                {
                    dirty_keys.extend(["rtx_dlss_low".into(), "rtx_dlss_high".into()]);
                }
                if rtx_fg_manager::upstream040::is_modern(&profile)
                    && edits.contains_key("fg_engine")
                {
                    dirty_keys.insert("max_generated_frames".into());
                }
            }
            dirty_keys.retain(|key| baseline.get(key) != values.get(key));
        } else {
            dirty_keys = values
                .iter()
                .filter(|(key, value)| baseline.get(*key) != Some(*value))
                .map(|(key, _)| key.clone())
                .collect();
        }
        if let Some(game) = self.games.iter_mut().find(|g| g.exe == exe) {
            let entry = game
                .extra
                .entry("preset_options_v2")
                .or_insert_with(|| json!({}));
            if !entry.is_object() {
                *entry = json!({});
            }
            entry[&scheme] = json!(values);
            let dirty = game
                .extra
                .entry("preset_dirty")
                .or_insert_with(|| json!({}));
            if !dirty.is_object() {
                *dirty = json!({});
            }
            dirty[&scheme] = json!(changed);
            if uses_explicit_edits(&profile) {
                dirty[&scheme] = json!(!dirty_keys.is_empty());
            }
            let keys = game
                .extra
                .entry("preset_dirty_keys")
                .or_insert_with(|| json!({}));
            if !keys.is_object() {
                *keys = json!({});
            }
            keys[&scheme] = json!(dirty_keys);
            self.save();
        }
    }
    pub fn save(&mut self) {
        self.pending_preset_save = false;
        if self.read_only {
            return;
        }
        self.state["schema"] = json!(3);
        // Drafts are session-only. Saving unrelated settings must not turn a
        // pending edit into a draft that nags again after restarting the app.
        let mut saved_games = self.games.clone();
        for game in &mut saved_games {
            self.restore_unapplied(game, None);
        }
        self.state["games"] = serde_json::to_value(saved_games).unwrap_or(json!([]));
        if let Some(s) = &self.store {
            match s.save_tracked(self.state.clone()) {
                Ok(revision) => self.save_revision = revision,
                Err(e) => self.save_error = Some(e.to_string()),
            }
        }
    }
    pub fn game_name(&self, game: &Game) -> String {
        game_names::display(
            game,
            &self.game_names,
            self.tr.language == "zh-CN" && self.boolean("chinese_game_names", true),
        )
    }
    pub fn set_game_name(&mut self, exe: &str, name: Option<&str>) -> Result<()> {
        anyhow::ensure!(!self.read_only && !self.closing, "游戏库当前无法保存");
        if let Some(name) = name {
            anyhow::ensure!(
                game_names::valid_title(name),
                "名称需要 1–160 个字符，不能包含控制字符"
            );
        }
        let game = self
            .games
            .iter_mut()
            .find(|g| g.exe == exe)
            .ok_or_else(|| anyhow::anyhow!("游戏已从库中移除"))?;
        match name {
            Some(name) => {
                game.extra
                    .insert("title_override".into(), json!(name.trim()));
            }
            None => {
                game.extra.remove("title_override");
            }
        }
        self.library_revision += 1;
        self.save();
        Ok(())
    }
    pub fn identify_game_names(&mut self) {
        if self.closing {
            return;
        }
        self.names_generation += 1;
        let generation = self.names_generation;
        let catalog = self.game_names.clone();
        let games = self.games.clone();
        let cancel = self.names_cancel.clone();
        self.channel.job(move |c| {
            c.send(Event::GameIdentities(
                generation,
                rtx_fg_manager::game_identity::identify(&games, &catalog, &cancel),
            ));
            Ok(())
        });
    }
    pub fn update_game_names(&mut self) {
        if self.names_busy || self.closing || self.read_only {
            return;
        }
        self.names_busy = true;
        self.names_status = "正在更新名称库…".into();
        let data = self.data.clone();
        let current = self.game_names.clone();
        let github = self.choice("download_source", "domestic") == "github";
        let cancel = self.names_cancel.clone();
        self.channel.job(move |c| {
            c.send(Event::GameNames(
                game_names::refresh(&data, &current, github, &cancel),
                true,
            ));
            Ok(())
        });
    }
    fn restore_unapplied(&self, game: &mut Game, only_scheme: Option<&str>) {
        let schemes: Vec<String> = game
            .extra
            .get("preset_dirty")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter(|(s, v)| {
                v.as_bool() == Some(true) && only_scheme.is_none_or(|only| only == s.as_str())
            })
            .map(|(s, _)| s.clone())
            .collect();
        for scheme in schemes {
            let identity = (game.exe.clone(), scheme.clone());
            if let Some(saved) = game
                .extra
                .get_mut("preset_options_v2")
                .and_then(Value::as_object_mut)
            {
                if let Some(base) = self
                    .disk_presets
                    .get(&identity)
                    .or_else(|| self.preset_baselines.get(&identity))
                {
                    saved.insert(scheme.clone(), json!(base));
                } else {
                    saved.remove(&scheme);
                }
            }
            game.extra["preset_dirty"][&scheme] = json!(false);
            if let Some(keys) = game
                .extra
                .get_mut("preset_dirty_keys")
                .and_then(Value::as_object_mut)
            {
                keys.remove(&scheme);
            }
        }
    }
    pub fn discard_presets(&mut self, target: Option<(&str, &str)>) {
        let mut games = self.games.clone();
        for game in &mut games {
            if target.is_none_or(|(exe, _)| exe == game.exe) {
                self.restore_unapplied(game, target.map(|(_, scheme)| scheme));
            }
        }
        self.games = games;
        self.preset_baselines
            .retain(|(exe, scheme), _| target.is_some_and(|(e, s)| e != exe || s != scheme));
        self.save();
    }
    pub fn first_pending_preset(&self) -> Option<(String, String)> {
        self.games.iter().find_map(|game| {
            game.extra
                .get("preset_dirty")
                .and_then(Value::as_object)?
                .iter()
                .find(|(scheme, v)| {
                    v.as_bool() == Some(true) && self.catalog.is_installable(scheme)
                })
                .map(|(scheme, _)| (game.exe.clone(), scheme.clone()))
        })
    }
    pub fn preset_dirty(&self, exe: &str) -> bool {
        self.games
            .iter()
            .find(|g| g.exe == exe)
            .and_then(|g| g.extra.get("preset_dirty"))
            .and_then(|v| v.get(self.scheme_for(Some(exe))))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }
    pub fn can_apply_parameters(&self) -> bool {
        self.focus.as_ref().is_some_and(|exe| {
            self.deployments
                .get(exe)
                .is_some_and(|d| d.can_apply(&self.cloud_scheme()))
        })
    }
    pub fn set_selection(&mut self, scheme: String, series: usize, proxies: Vec<String>) {
        if self.busy || self.read_only {
            return;
        }
        if !self.catalog.supports_series(&scheme, series) {
            return;
        }
        if let Some(game) = self
            .focus
            .as_ref()
            .and_then(|e| self.games.iter_mut().find(|g| &g.exe == e))
        {
            let mut choices = game
                .extra
                .get("proxy_choices")
                .filter(|v| v.is_object())
                .cloned()
                .unwrap_or(json!({}));
            choices[&scheme] = json!(proxies);
            game.extra.insert("proxy_choices".into(), choices);
            let history = game
                .extra
                .entry("series_schemes")
                .or_insert_with(|| json!({}));
            if !history.is_object() {
                *history = json!({});
            }
            history[series.to_string()] = json!(scheme);
            game.extra.insert(
                "deployment_choice".into(),
                json!({"scheme":scheme,"series":series}),
            );
        } else {
            if !self.state["series_schemes"].is_object() {
                self.state["series_schemes"] = json!({});
            }
            self.state["series_schemes"][series.to_string()] = json!(scheme);
            self.state["cloud_scheme"] = json!(scheme);
            self.state["cloud_series"] = json!(series);
            self.state["proxies"] = json!(proxies);
        }
        self.save();
    }
    pub fn apply_focused_parameters(&mut self) {
        if self.busy || self.closing || self.read_only {
            return;
        }
        let Some(exe) = self.focus.clone() else {
            return;
        };
        let Some(game) = self.games.iter().find(|g| g.exe == exe).cloned() else {
            return;
        };
        let paths = game.deployment_executables();
        let scheme = self.cloud_scheme();
        let policy = self.parameter_policy(&exe, &scheme);
        let values = if uses_explicit_edits(&policy.parameter_profile) {
            self.explicit_preset_values(&exe, &scheme)
        } else {
            self.preset_values(&exe)
        };
        let data = self.data.clone();
        self.begin_work("应用参数");
        self.critical = true;
        self.status_epoch += 1;
        self.progress = "正在应用参数…".into();
        let retry = self.retry_request(RetryAction::Apply);
        self.channel.operation(move |c| {
            let guards = paths
                .iter()
                .map(|p| game.deployment_target(std::path::Path::new(p)))
                .collect::<Vec<_>>();
            if defer_if_running(c, &guards, retry)? {
                return Ok(());
            }
            let mut unavailable = Vec::new();
            for path in &paths {
                let target = std::path::Path::new(path);
                let location = game.deployment_target(target);
                if let Err(error) = ensure_directory_outside_data(&location.directory, &data) {
                    unavailable.push(format!("{path}：{error}"));
                    continue;
                }
                let status = core::status_at(&location);
                if !status.starts_with("已部署") {
                    unavailable.push(format!("{path}：{status}"));
                    continue;
                }
                match Some(core::record(&location.directory)) {
                    Some(Ok(Some(record)))
                        if record.scheme_id.as_deref() == Some(scheme.as_str())
                            && core::backend_matches_profile(
                                &record.backend,
                                &policy.parameter_profile,
                            ) =>
                    {
                        if record.backend == rtx_fg_manager::rtxmfg::BACKEND
                            && let Err(error) = rtx_fg_manager::rtxmfg_settings::preflight(
                                &location,
                                record
                                    .upstream_version
                                    .as_deref()
                                    .or(record.payload_version.as_deref()),
                                &values,
                            )
                        {
                            unavailable.push(format!("{path}：{error}"));
                        }
                    }
                    Some(Ok(_)) => unavailable.push(format!("{path}：已部署方案不同")),
                    Some(Err(error)) => unavailable.push(format!("{path}：{error}")),
                    None => unavailable.push(format!("{path}：游戏目录无效")),
                }
            }
            if !unavailable.is_empty() {
                c.send(Event::Warning(format!(
                    "游戏目录的部署状态或方案不一致，参数未应用：{}",
                    unavailable.join("；")
                )));
                return Ok(());
            }
            for path in &paths {
                if let Err(e) =
                    core::assert_target_stopped(&game.deployment_target(std::path::Path::new(path)))
                {
                    c.send(Event::Warning(e.to_string()));
                    return Ok(());
                }
            }
            let mut errors = Vec::new();
            let mut applied = 0;
            let total = paths.len();
            for path in paths {
                let target = std::path::Path::new(&path);
                let context = rtx_fg_manager::presets::Context::new(&scheme, &policy, target);
                let location = game.deployment_target(target);
                let result = ensure_directory_outside_data(&location.directory, &data)
                    .and_then(|()| core::apply_parameters_at(&location, &context, &values));
                if let Err(e) = result {
                    errors.push(format!("{}：{e}", target.display()));
                } else {
                    applied += 1;
                }
                c.send(Event::Status(
                    path.clone(),
                    core::status_at(&game.deployment_target(target)),
                ));
            }
            if errors.is_empty() {
                let actual = if uses_explicit_edits(&policy.parameter_profile) {
                    read_json_preset_values(&parameter_target(&game), &policy.parameter_profile)
                } else {
                    Ok(values)
                };
                match actual {
                    Ok(actual) => {
                        c.send(Event::PresetApplied(exe.clone(), scheme, actual));
                        c.send(Event::Log("参数已应用；下次启动游戏生效。".into()));
                    }
                    Err(error) => c.send(Event::Warning(format!(
                        "参数写入后读取失败：{}：{error}",
                        parameter_target(&game).directory.display()
                    ))),
                }
            } else {
                c.send(Event::Warning(format!(
                    "参数仅应用于 {applied}/{total} 个目录；未完成项：\n{}",
                    errors.join("\n\n")
                )));
            }
            Ok(())
        });
    }
    pub fn clear_cache(&mut self) {
        if self.busy || self.update_busy || self.read_only || self.closing {
            return;
        }
        self.begin_work("清理缓存");
        self.critical = true;
        self.download = None;
        self.download_progress = Default::default();
        let data = self.data.clone();
        self.channel.operation(move |c| {
            let _lock = rtx_fg_manager::cache::operation_lock()?;
            let r =
                rtx_fg_manager::cache::clean_scoped(&rtx_fg_manager::assets::cache_root()?, &data)?;
            let delta = rtx_fg_manager::delta::clear_available()?;
            c.send(Event::Notice(format!(
                "缓存清理完成：{0} 个文件，{1} MiB；跳过 {2} 项。",
                r.files + delta.files,
                (r.bytes + delta.bytes) / 1024 / 1024,
                r.skipped + delta.pending.len() as u64
            )));
            if !delta.pending.is_empty() {
                c.send(Event::Warning(format!(
                    "部分组件缓存待清理：{}",
                    delta.pending.join("；")
                )));
            }
            Ok(())
        });
    }
    pub fn reset_manager(&mut self) {
        if self.busy || self.update_busy || self.critical || self.hags_busy || self.closing {
            return;
        }
        self.begin_work("恢复初始状态");
        self.critical = true;
        let data = self.data.clone();
        let games = self.games.clone();
        self.channel.job(move |c| {
            c.send(Event::ResetPrepared(rtx_fg_manager::reset::prepare(
                &data,
                &games,
                |s| c.send(Event::Progress(s)),
            )));
            Ok(())
        });
    }
    pub fn log(&mut self, s: &str) {
        self.logs.push_back(format!(
            "{}  {}",
            chrono::Local::now().format("%H:%M:%S"),
            self.text(s)
        ));
        while self.logs.len() > 1000 {
            self.logs.pop_front();
        }
    }
    pub fn refresh(&mut self) {
        if self.closing {
            return;
        }
        if self.refresh_busy {
            self.refresh_pending = true;
            return;
        }
        self.refresh_busy = true;
        if let Some(exe) = self.focus.clone() {
            self.inspect(exe);
        }
        let epoch = self.status_epoch;
        let mut games = self.games.clone();
        games.sort_by_key(|g| self.focus.as_ref() != Some(&g.exe));
        let missing = games
            .iter()
            .filter(|g| !self.icons.contains_key(&g.exe))
            .map(|g| g.exe.clone())
            .collect::<Vec<_>>();
        for exe in &missing {
            self.icons.insert(exe.clone(), None);
        }
        if !missing.is_empty() {
            self.channel.job(move |c| {
                let mut steam_index = rtx_fg_manager::game_identity::SteamArtworkIndex::default();
                for chunk in missing.chunks(16) {
                    c.send(Event::Icons(
                        chunk
                            .iter()
                            .map(|exe| {
                                (
                                    exe.clone(),
                                    crate::game_icons::extract(
                                        std::path::Path::new(exe),
                                        &mut steam_index,
                                    )
                                    .ok(),
                                )
                            })
                            .collect(),
                    ));
                }
                Ok(())
            });
        }
        let cache = self.display_cache.clone();
        let catalog = self.catalog.clone();
        self.channel.job(move |c| {
            let _completion = RefreshCompletion(c.clone());
            for g in games {
                let stamp = std::iter::once(&g.exe)
                    .chain(g.targets.iter())
                    .chain(g.cleanup_only.iter())
                    .map(|e| display_stamp(&g.deployment_target(std::path::Path::new(e))))
                    .collect::<Result<Vec<_>>>()
                    .ok()
                    .map(|v| v.into_iter().flatten().collect::<Vec<_>>());
                let cached = cache.lock().ok().and_then(|m| {
                    m.get(&g.exe)
                        .filter(|(old, at, _)| {
                            Some(old) == stamp.as_ref() && at.elapsed() < Duration::from_secs(30)
                        })
                        .map(|(_, _, s)| s.clone())
                });
                let cache_hit = cached.is_some();
                let snapshot =
                    cached.unwrap_or_else(|| rtx_fg_manager::deployment::inspect(&g, &catalog));
                if !cache_hit
                    && let Some(stamp) = stamp
                    && let Ok(mut m) = cache.lock()
                {
                    m.insert(g.exe.clone(), (stamp, Instant::now(), snapshot.clone()));
                    if m.len() > 10000 {
                        m.clear();
                    }
                }
                let status = snapshot.status.clone();
                c.send(Event::Deployments(epoch, g.exe.clone(), Box::new(snapshot)));
                c.send(Event::Statuses(epoch, vec![(g.exe, status)]));
            }
            Ok(())
        })
    }
    /// Move one card relative to another without changing selection or game identity.
    pub fn reorder_game(&mut self, source: &str, target: &str, after: bool) {
        if self.busy || self.read_only || self.closing || source == target {
            return;
        }
        let Some(from) = self.games.iter().position(|g| g.exe == source) else {
            return;
        };
        let Some(to) = self.games.iter().position(|g| g.exe == target) else {
            return;
        };
        let insertion = to + usize::from(after);
        let insertion = insertion - usize::from(from < insertion);
        if from == insertion {
            return;
        }
        let game = self.games.remove(from);
        self.games.insert(insertion, game);
        self.library_revision += 1;
        self.save();
    }
    pub fn merge(&mut self, rows: Vec<Game>) {
        let before = self.games.len();
        for g in rows {
            if self.games.len() >= 10000 {
                break;
            }
            let path = std::path::Path::new(&g.exe);
            let same_directory = g.targets.is_empty()
                && path.is_absolute()
                && path.parent().is_some_and(|dir| {
                    let dir = core::key(dir);
                    self.games.iter().any(|existing| {
                        existing
                            .targets
                            .iter()
                            .chain(std::iter::once(&existing.exe))
                            .filter_map(|target| std::path::Path::new(target).parent())
                            .any(|target_dir| core::key(target_dir) == dir)
                    })
                });
            if self.games.iter().any(|existing| {
                existing.exe.eq_ignore_ascii_case(&g.exe)
                    || existing
                        .targets
                        .iter()
                        .any(|target| target.eq_ignore_ascii_case(&g.exe))
            }) || same_directory
            {
                continue;
            }
            self.games.push(g);
        }
        if self.games.len() != before {
            self.library_revision += 1;
            self.identify_game_names();
        }
        self.save();
        self.refresh();
    }
    /// Refresh scanned installations without discarding a previously deployed path.
    pub fn merge_scan(&mut self, rows: Vec<Game>) {
        // A same-count rescan can replace entries and their title/root.
        self.library_revision += 1;
        // In-flight reads and status checks refer to the old library identities.
        self.status_epoch += 1;
        let obsolete = self
            .games
            .iter()
            .filter(|old| {
                !old.reasons.is_empty()
                    && (scanner::is_steam_client_binary(std::path::Path::new(&old.exe))
                        || scanner::is_gpu_diagnostic_tool(std::path::Path::new(&old.exe)))
                    && core::status_at(&old.deployment_target(std::path::Path::new(&old.exe)))
                        == "未部署"
            })
            .map(|old| old.exe.clone())
            .collect::<BTreeSet<_>>();
        self.games.retain(|old| !obsolete.contains(&old.exe));
        self.selected.retain(|exe| !obsolete.contains(exe));
        if self
            .focus
            .as_ref()
            .is_some_and(|exe| obsolete.contains(exe))
        {
            self.focus = None;
        }
        for exe in &obsolete {
            self.statuses.remove(exe);
            self.icons.remove(exe);
            self.evidence.remove(exe);
            self.preset_reads.remove(exe);
            self.running_games.remove(exe);
            self.disk_presets.retain(|(old, _), _| old != exe);
        }
        for mut fresh in rows {
            if self.games.iter().any(|g| {
                !g.deployment_dir.is_empty()
                    && core::key(&scanner::installation_root(std::path::Path::new(&g.exe)))
                        == core::key(&scanner::installation_root(std::path::Path::new(
                            &fresh.exe,
                        )))
            }) {
                continue;
            }
            let root = core::key(std::path::Path::new(&fresh.root));
            let matched = self
                .games
                .iter()
                .filter(|old| {
                    core::key(&scanner::installation_root(std::path::Path::new(&old.exe))) == root
                })
                .cloned()
                .collect::<Vec<_>>();
            if matched.is_empty() && self.games.len() >= 10000 {
                break;
            }
            let target_dirs = fresh
                .targets
                .iter()
                .filter_map(|p| std::path::Path::new(p).parent())
                .map(core::key)
                .collect::<BTreeSet<_>>();
            if let Some(chosen) = matched
                .iter()
                .find(|old| {
                    self.focus.as_ref() == Some(&old.exe)
                        && fresh
                            .targets
                            .iter()
                            .any(|p| p.eq_ignore_ascii_case(&old.exe))
                })
                .or_else(|| {
                    matched.iter().find(|old| {
                        self.selected.contains(&old.exe)
                            && fresh
                                .targets
                                .iter()
                                .any(|p| p.eq_ignore_ascii_case(&old.exe))
                    })
                })
            {
                fresh.exe = chosen.exe.clone();
            }
            for old in &matched {
                fresh.preserve_reporter_owner(old);
                for path in old
                    .cleanup_only
                    .iter()
                    .chain(old.targets.iter())
                    .chain(std::iter::once(&old.exe))
                {
                    let p = std::path::Path::new(path);
                    let Some(dir) = p.parent() else { continue };
                    // A former card may have covered multiple independent games
                    // inside one Steam install. Never transfer its other project's
                    // deployment to this card's uninstall list.
                    if core::key(&scanner::installation_root(p)) != root {
                        continue;
                    }
                    if target_dirs.contains(&core::key(dir)) {
                        continue;
                    }
                    // An old launcher deployment remains reachable for uninstall, but
                    // is not silently reinstalled into that unverified location.
                    if (dir.join(core::OWN).exists()
                        || dir.join(core::INI).exists()
                        || dir.join(".rtx-fg-runtimes").is_dir())
                        && !fresh
                            .cleanup_only
                            .iter()
                            .any(|old| old.eq_ignore_ascii_case(path))
                    {
                        fresh.cleanup_only.push(path.clone());
                    }
                }
            }
            // Keep the focused game's parameters first, then any settings that
            // existed only on a second entry in this installation.
            let mut preference_order = matched.iter().collect::<Vec<_>>();
            preference_order.sort_by_key(|old| {
                if self.focus.as_ref() == Some(&old.exe) {
                    0
                } else if old.exe.eq_ignore_ascii_case(&fresh.exe) {
                    1
                } else if !old.extra.is_empty() {
                    2
                } else {
                    3
                }
            });
            for old in &preference_order {
                for (key, value) in &old.extra {
                    if let (Some(Value::Object(existing)), Value::Object(saved)) =
                        (fresh.extra.get_mut(key), value)
                    {
                        for (scheme, options) in saved {
                            existing
                                .entry(scheme.clone())
                                .or_insert_with(|| options.clone());
                        }
                    } else {
                        fresh
                            .extra
                            .entry(key.clone())
                            .or_insert_with(|| value.clone());
                    }
                }
            }
            for old in &preference_order {
                let presets = self
                    .disk_presets
                    .iter()
                    .filter(|((exe, _), _)| exe == &old.exe)
                    .map(|((_, scheme), values)| (scheme.clone(), values.clone()))
                    .collect::<Vec<_>>();
                for (scheme, values) in presets {
                    self.disk_presets
                        .entry((fresh.exe.clone(), scheme))
                        .or_insert(values);
                }
            }
            let old_paths = matched
                .iter()
                .map(|g| core::key(std::path::Path::new(&g.exe)))
                .collect::<BTreeSet<_>>();
            // A scan refresh replaces a card in its original user-ordered slot.
            let insertion = self
                .games
                .iter()
                .position(|g| old_paths.contains(&core::key(std::path::Path::new(&g.exe))))
                .unwrap_or(self.games.len());
            self.games
                .retain(|g| !old_paths.contains(&core::key(std::path::Path::new(&g.exe))));
            for old in &matched {
                if self.focus.as_ref() == Some(&old.exe) {
                    self.focus = Some(fresh.exe.clone());
                }
                if self.selected.remove(&old.exe) {
                    self.selected.insert(fresh.exe.clone());
                }
                self.statuses.remove(&old.exe);
                self.icons.remove(&old.exe);
                self.evidence.remove(&old.exe);
                self.preset_reads.remove(&old.exe);
                self.running_games.remove(&old.exe);
                if old.exe != fresh.exe {
                    self.disk_presets.retain(|(exe, _), _| exe != &old.exe);
                }
            }
            self.games.insert(insertion.min(self.games.len()), fresh);
        }
        self.identify_game_names();
        self.save();
        self.refresh();
    }
    /// Only fresh preferences opt in; upgrades and recovered libraries do not.
    pub fn initial_scan_ready(&self) -> bool {
        self.boolean("initial_scan_pending", false)
            && self.games.is_empty()
            && !self.read_only
            && !self.closing
            && !self.busy
            && !self.checking
            && !self.update_offer
            && !self.update_busy
            && !self.update_installing
            && self.confirm.is_none()
    }

    pub fn dismiss_initial_scan(&mut self) {
        self.state["initial_scan_pending"] = json!(false);
        self.save();
    }

    pub fn scan(&mut self, roots: Vec<PathBuf>) {
        if self.busy {
            return;
        }
        self.state["roots"] = json!(roots);
        self.state["initial_scan_pending"] = json!(false);
        self.save();
        self.begin_work("扫描游戏");
        self.scan_progress = Some(ScanProgress::default());
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        self.log(&format!(
            "开始扫描：{}",
            roots
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join("；")
        ));
        self.channel.operation(move |c| {
            let result = scanner::scan(&roots, &cancel, |directories, skipped, p| {
                c.send(Event::ScanProgress(ScanProgress {
                    directories,
                    skipped,
                    path: p.display().to_string(),
                }))
            });
            match result {
                Ok(r) => c.send(Event::Scan(r)),
                Err(e) => c.send(Event::Warning(e.to_string())),
            }
            Ok(())
        });
    }
    pub fn pick(&mut self, folder: bool) {
        if self.busy {
            return;
        }
        self.begin_work("添加游戏");
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        let title = self.text("添加游戏");
        self.channel.operation(move |c| {
            (|| {
                if folder {
                    if let Some(p) = rfd::FileDialog::new().pick_folder() {
                        c.send(Event::ScanProgress(ScanProgress {
                            path: p.display().to_string(),
                            ..Default::default()
                        }));
                        let r = scanner::scan(&[p], &cancel, |directories, skipped, p| {
                            c.send(Event::ScanProgress(ScanProgress {
                                directories,
                                skipped,
                                path: p.display().to_string(),
                            }))
                        })?;
                        c.send(Event::Scan(r));
                    }
                } else if let Some(files) = rtx_fg_manager::game_picker::pick(&title, true)? {
                    let mut rows = Vec::new();
                    for p in files {
                        let p = core::library_location(&p).map_err(|e| {
                            if e.chain().any(|cause| {
                                cause.downcast_ref::<std::io::Error>().is_some_and(|io| {
                                    io.kind() == std::io::ErrorKind::PermissionDenied
                                })
                            }) {
                                anyhow::anyhow!("{}", rtx_fg_manager::xbox::access_hint(&p))
                            } else {
                                e
                            }
                        })?;
                        let xbox = rtx_fg_manager::xbox::identified(&p);
                        rows.push(Game {
                            exe: p.display().to_string(),
                            root: xbox
                                .as_ref()
                                .map(|g| g.root.clone())
                                .unwrap_or_else(|| scanner::game_root(&p))
                                .display()
                                .to_string(),
                            title: xbox.map(|g| g.title).unwrap_or_default(),
                            ..Default::default()
                        });
                    }
                    c.send(Event::Games(rows));
                }
                Ok(())
            })()
        });
    }
    pub fn pick_custom_folder(&mut self) {
        if self.busy || self.read_only {
            return;
        }
        let existing = self
            .focus
            .as_ref()
            .and_then(|e| self.games.iter().find(|g| &g.exe == e))
            .cloned();
        let games = self.games.clone();
        let data = self.data.clone();
        let mut title = self.text("选择自定义部署目录（例如 OptiScaler 插件目录）");
        if let Some(game) = &existing {
            title.push_str(&format!(
                " · {}",
                std::path::Path::new(&game.exe)
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
            ));
        }
        let exe_title = self.text("选择关联的游戏本体 EXE");
        self.begin_work("选择部署目录");
        self.channel.operation(move |c| {
            let Some(folder) = rfd::FileDialog::new().set_title(title).pick_folder() else {
                return Ok(());
            };
            ensure_directory_outside_data(&folder, &data)?;
            let game = if let Some(g) = existing {
                g
            } else {
                let Some(exe) = rtx_fg_manager::game_picker::pick(&exe_title, false)?
                    .and_then(|files| files.into_iter().next())
                else {
                    return Ok(());
                };
                let exe = core::library_location(&exe)?;
                games
                    .iter()
                    .find(|g| core::key(std::path::Path::new(&g.exe)) == core::key(&exe))
                    .cloned()
                    .unwrap_or_else(|| Game {
                        exe: exe.display().to_string(),
                        root: scanner::game_root(&exe).display().to_string(),
                        ..Default::default()
                    })
            };
            let target = core::DeploymentTarget::custom(std::path::Path::new(&game.exe), &folder)
                .validate(false)?;
            core::assert_target_stopped(&target)?;
            if let Some(record) = core::record(&target.directory)? {
                target.validate_record(&record)?;
            }
            anyhow::ensure!(
                !games.iter().any(|g| g.exe != game.exe
                    && g.deployment_executables()
                        .iter()
                        .chain(g.cleanup_only.iter())
                        .any(|e| core::key(
                            &g.deployment_target(std::path::Path::new(e)).directory
                        ) == core::key(&target.directory))),
                "此目录已关联其他游戏"
            );
            if core::key(&game.deployment_directory()) == core::key(&target.directory)
                && games.iter().any(|g| g.exe == game.exe)
            {
                return Ok(());
            } else {
                for e in game
                    .deployment_executables()
                    .iter()
                    .chain(game.cleanup_only.iter())
                {
                    anyhow::ensure!(
                        core::status_at(&game.deployment_target(std::path::Path::new(e)))
                            == "未部署",
                        "请先卸载原目录补丁，再更改部署目录。"
                    );
                }
            }
            c.send(Event::CustomFolder(
                game.exe,
                if target.is_custom() {
                    target.directory.display().to_string()
                } else {
                    String::new()
                },
            ));
            Ok(())
        });
    }
    fn begin_work(&mut self, label: &str) {
        self.busy = true;
        self.scan_progress = None;
        self.progress = label.into();
        self.payload_progress = None;
        let title = self
            .focus
            .as_ref()
            .and_then(|exe| self.games.iter().find(|g| &g.exe == exe))
            .map(|g| format!("{}  —  {}", self.game_name(g), self.text(label)))
            .unwrap_or_else(|| self.text(label));
        self.tasks.start(false, title);
    }
    /// A name lookup or library redraw must not invalidate an open install dialog.
    /// Include the inputs affecting the pending writes, including sibling process guards.
    fn patch_options_fingerprint(&self, paths: &BTreeSet<String>) -> String {
        let mut games = BTreeMap::new();
        for game in &self.games {
            let targets: Vec<_> = game
                .deployment_targets()
                .into_iter()
                .filter(|target| paths.contains(&target.game_exe.display().to_string()))
                .map(|target| (target.game_exe, target.directory, target.guard_exes))
                .collect();
            if !targets.is_empty() {
                let scheme = self.scheme_for(Some(&game.exe));
                games.insert(
                    &game.exe,
                    json!([
                        targets,
                        scheme,
                        self.package_for(Some(&game.exe), &scheme).release(),
                        self.series_for(Some(&game.exe)),
                        self.proxies_for(Some(&game.exe)),
                        self.explicit_preset_values(&game.exe, &scheme),
                        game.mfg_host_entry(),
                        game.mfg_menu_language(),
                        game.extra.get("encore_components")
                    ]),
                );
            }
        }
        let inputs = json!([self.focus, self.catalog.revision, paths, games]);
        core::hash(inputs.to_string().as_bytes())
    }
    fn has_patch_options(&self, exe: &str, scheme: &str) -> bool {
        let version = self.package_for(Some(exe), scheme).release();
        match scheme {
            rtx_fg_manager::rtxmfg_upgrade::SCHEME => {
                // The ASI has no optional download. Keep the warning for protected games.
                rtx_fg_manager::rtxmfg::scene_feed(Some(version))
                    && self.proxies_for(Some(exe)) == [rtx_fg_manager::mfg_plugin::ENTRY]
                    && (self.games.iter().any(|g| g.exe == exe && g.anti)
                        || self
                            .evidence
                            .get(exe)
                            .and_then(Option::as_ref)
                            .is_some_and(|e| e.anti_cheat))
            }
            rtx_fg_manager::optiscaler_nr::SCHEME => true,
            rtx_fg_manager::encore::SCHEME => rtx_fg_manager::encore::supports_200(Some(version)),
            id if dlssg_native_options(id) => {
                semver::Version::parse(version).is_ok_and(|v| v >= semver::Version::new(0, 4, 2))
            }
            _ => false,
        }
    }
    fn prepare_patch_options(&mut self, paths: BTreeSet<String>) {
        self.selected_native_components.clear();
        let jobs = self
            .games
            .iter()
            .filter(|g| {
                g.deployment_executables()
                    .iter()
                    .any(|exe| paths.contains(exe))
            })
            .filter_map(|g| {
                let scheme = self.scheme_for(Some(&g.exe));
                self.has_patch_options(&g.exe, &scheme).then(|| {
                    let package = self.package_for(Some(&g.exe), &scheme);
                    let miles_patch = runtime_files::miles_streamline_pair(
                        Some(&scheme),
                        package
                            .upstream_version
                            .as_deref()
                            .or(Some(&package.version)),
                    );
                    (
                        self.game_name(g),
                        scheme,
                        self.cloud_label(package),
                        miles_patch,
                        package
                            .upstream_version
                            .as_deref()
                            .unwrap_or(&package.version)
                            .to_owned(),
                        self.proxies_for(Some(&g.exe)),
                        g.clone(),
                    )
                })
            })
            .collect::<Vec<_>>();
        let fingerprint = self.patch_options_fingerprint(&paths);
        let accel_supported = cfg!(windows)
            && (self.devices.iter().any(|device| {
                runtime_files::opti_accel::supports_model(
                    device.original_name.as_deref().unwrap_or(&device.name),
                )
            }) || self.devices.is_empty()
                && runtime_files::opti_accel::supports_model(&self.gpu));
        self.begin_work("检查安装内容");
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        self.channel.operation(move |c| {
            let result = (|| -> Result<PatchInstallPlan> {
                let mut choices = Vec::new();
                let mut dlssg_options = Vec::new();
                let mut opti_options = Vec::new();
                for (name, scheme, patch_label, miles_patch, version, proxies, game) in jobs {
                    for target in game.deployment_targets() {
                        let exe = target.game_exe.display().to_string();
                        if !paths.contains(&exe) {
                            continue;
                        }
                        anyhow::ensure!(!cancel.load(Ordering::Relaxed), "已取消");
                        if scheme == rtx_fg_manager::optiscaler_nr::SCHEME {
                            opti_options.push((
                                exe,
                                name.clone(),
                                accel_supported
                                    && runtime_files::opti_accel::supported_version(&version),
                            ));
                            continue;
                        }
                        if scheme == rtx_fg_manager::rtxmfg_upgrade::SCHEME {
                            dlssg_options.push(DlssgInstallOption {
                                exe,
                                game: name.clone(),
                                patch_label: if target.mfg_host_entry
                                    == rtx_fg_manager::mfg_nightly::EXISTING_ONLY
                                {
                                    format!("MFG Unlocker {version} · ASI")
                                } else {
                                    format!("MFG {version} · ASI · {}", target.mfg_host_entry)
                                },
                                mfg_warning: true,
                                renodx: None,
                                miles_profile: false,
                                yanyun: None,
                                anti_cheat: true,
                                unavailable: BTreeMap::new(),
                            });
                            continue;
                        }
                        if dlssg_native_options(&scheme) {
                            let unavailable =
                                runtime_files::NativeComponent::unavailable(&target, miles_patch);
                            let renodx =
                                (scheme == rtx_fg_manager::mfg_unlock::SCHEME).then(|| {
                                    runtime_files::renodx::Route::inspect_with_protection(&target)
                                });
                            dlssg_options.push(DlssgInstallOption {
                                mfg_warning: false,
                                renodx: renodx.map(|(route, _)| route),
                                anti_cheat: game.anti
                                    || renodx.is_some_and(|(_, protected)| protected),
                                yanyun: runtime_files::yanyun::eligible(&target, &scheme, &version)
                                    .then(|| runtime_files::yanyun::version_entry(&proxies)),
                                miles_profile: miles_patch
                                    && scanner::is_steam_miles(&target.game_exe),
                                exe,
                                game: name.clone(),
                                patch_label: patch_label.clone(),
                                unavailable,
                            });
                            continue;
                        }
                        let e = scanner::inspect_for_installation(&target.game_exe);
                        anyhow::ensure!(
                            !e.limited,
                            "组件检测未完成，请刷新后重试；不会向未知位置添加运行库"
                        );
                        let available =
                            rtx_fg_manager::runtime_files::can_add_encore_fg(&target, &e);
                        let previous = core::record(&target.directory)?;
                        let installed = previous.as_ref().is_some_and(|r| {
                            r.backend == rtx_fg_manager::encore::BACKEND
                                && !r.cache_pending
                                && rtx_fg_manager::encore::supports_200(
                                    r.upstream_version
                                        .as_deref()
                                        .or(r.payload_version.as_deref()),
                                )
                        });
                        let mut choice = rtx_fg_manager::encore_install::Choice::new(
                            exe.clone(),
                            name.clone(),
                            &e,
                            available,
                        );
                        choice.installed = installed;
                        choice.version = Some(version.clone());
                        if rtx_fg_manager::runtime_files::inspect(&target, "encorefg").managed {
                            choice.native_streamline = false;
                            choice.native_fg = false;
                        }
                        if previous.is_some() {
                            choice.needs_frames = false;
                            choice.needs_reconstruction = false;
                        }
                        if let Some(saved) = game
                            .extra
                            .get("encore_components")
                            .and_then(|v| v.get(&exe))
                            .cloned()
                            .and_then(|v| serde_json::from_value(v).ok())
                        {
                            choice.components = saved;
                        }
                        if !installed {
                            choice.components.patch = true;
                        }
                        if !available {
                            choice.components.added_fg = false;
                        }
                        if !choice.native_streamline {
                            choice.components.streamline = false;
                        }
                        if !choice.native_fg {
                            choice.components.fg = false;
                        }
                        choices.push(choice);
                    }
                }
                Ok(PatchInstallPlan {
                    fingerprint,
                    paths,
                    choices,
                    opti_options,
                    dlssg_options,
                })
            })();
            c.send(Event::InstallOptionsPrepared(result));
            Ok(())
        });
    }
    pub fn confirm_patch_options(
        &mut self,
        choices: Vec<rtx_fg_manager::encore_install::Choice>,
        selected_native: NativeSelections,
    ) -> Result<()> {
        let plan = self
            .patch_install_plan
            .take()
            .context("安装计划已失效，请重试")?;
        anyhow::ensure!(
            plan.fingerprint == self.patch_options_fingerprint(&plan.paths),
            "游戏或配置已变化，请重新发起操作。"
        );
        anyhow::ensure!(choices.len() == plan.choices.len(), "安装选择不完整");
        anyhow::ensure!(
            selected_native.opti_nr.iter().all(|exe| plan
                .opti_options
                .iter()
                .any(|(path, _, _)| path == exe)
                || plan
                    .dlssg_options
                    .iter()
                    .any(|option| &option.exe == exe && option.renodx.is_some()))
                && selected_native.opti_accel.iter().all(|exe| plan
                    .opti_options
                    .iter()
                    .any(|(path, _, supported)| path == exe && *supported)),
            "安装计划已变化"
        );
        anyhow::ensure!(
            selected_native
                .runtimes
                .iter()
                .all(|(exe, checked)| !checked.is_empty()
                    && plan.dlssg_options.iter().any(|option| &option.exe == exe
                        && !option.mfg_warning
                        && checked
                            .iter()
                            .all(|kind| !option.unavailable.contains_key(kind)))),
            "安装计划已变化"
        );
        anyhow::ensure!(
            selected_native.yanyun.iter().all(|exe| plan
                .dlssg_options
                .iter()
                .any(|option| &option.exe == exe && option.yanyun == Some(true))),
            "安装计划已变化"
        );
        anyhow::ensure!(
            selected_native
                .renodx_fg
                .iter()
                .all(|(exe, route)| (route.uses_private()
                    || *route == runtime_files::renodx::Route::GameStreamline)
                    && plan
                        .dlssg_options
                        .iter()
                        .any(|o| &o.exe == exe && o.renodx == Some(*route)))
                && selected_native.renodx_intel.iter().all(|exe| plan
                    .dlssg_options
                    .iter()
                    .any(|o| &o.exe == exe && o.renodx.is_some())),
            "安装计划已变化"
        );
        let mut values = BTreeMap::new();
        let mut components = BTreeMap::new();
        for (selected, original) in choices.into_iter().zip(plan.choices) {
            anyhow::ensure!(
                selected.exe == original.exe
                    && selected.needs_frames == original.needs_frames
                    && selected.needs_reconstruction == original.needs_reconstruction
                    && selected.version == original.version
                    && selected.dlss_fg_available == original.dlss_fg_available
                    && selected.installed == original.installed
                    && selected.native_streamline == original.native_streamline
                    && selected.native_fg == original.native_fg
                    && (!selected.components.added_fg || selected.dlss_fg_available)
                    && (!selected.components.streamline || selected.native_streamline),
                "安装计划已变化"
            );
            components.insert(selected.exe.clone(), selected.components);
            values.insert(
                selected.exe.clone(),
                selected
                    .values()
                    .context("请选择帧生成与超分辨率引擎，也可选择不启用")?,
            );
        }
        for game in &mut self.games {
            for exe in game.deployment_executables() {
                if let Some(selected) = components.get(&exe) {
                    let saved = game
                        .extra
                        .entry("encore_components")
                        .or_insert_with(|| json!({}));
                    if !saved.is_object() {
                        *saved = json!({});
                    }
                    saved[&exe] = serde_json::to_value(selected)?;
                }
            }
        }
        if !components.is_empty() {
            self.save();
        }
        self.selected_native_components = selected_native;
        self.encore_components = components;
        self.encore_install_values = values;
        self.perform(false, plan.paths);
        Ok(())
    }
    pub fn request_patch(&mut self, clean: bool) {
        self.request_patch_for(clean, false);
    }
    /// Only the library's explicit batch action consumes checked rows.
    pub fn request_checked_patch(&mut self, clean: bool) {
        self.request_patch_for(clean, true);
    }
    fn request_patch_for(&mut self, clean: bool, checked: bool) {
        if self.closing
            || self.busy
            || self.pending_patch.is_some()
            || self.patch_install_plan.is_some()
            || (self.read_only && !clean)
        {
            return;
        }
        let games = if checked {
            self.games
                .iter()
                .filter(|g| self.selected.contains(&g.exe))
                .collect()
        } else {
            self.target_games()
        };
        let targets = self.patch_targets_for(games, clean);
        if targets.is_empty() {
            return;
        }
        if checked {
            self.pending_patch = Some(PatchRequest { clean, targets });
            self.confirm = Some(if clean { "clean_batch" } else { "deploy_batch" }.into());
        } else {
            self.dispatch_patch(clean, targets);
        }
    }
    fn dispatch_patch(&mut self, clean: bool, targets: BTreeSet<String>) {
        if !clean
            && self.games.iter().any(|game| {
                self.x86_target(Some(&game.exe))
                    && game
                        .deployment_executables()
                        .iter()
                        .any(|path| targets.contains(path))
                    && self.proxies_for(Some(&game.exe)).is_empty()
            })
        {
            self.warning = Some(self.text("未识别游戏的 DirectX 版本，请选择 DX9 或 DX11。"));
            return;
        }
        self.selected_native_components.clear();
        self.encore_install_values.clear();
        self.encore_components.clear();
        if !clean
            && self.games.iter().any(|g| {
                self.has_patch_options(&g.exe, &self.scheme_for(Some(&g.exe)))
                    && g.deployment_executables()
                        .iter()
                        .any(|p| targets.contains(p))
            })
        {
            self.prepare_patch_options(targets);
            return;
        }
        self.perform(clean, targets);
    }
    pub fn pending_patch_list(&self) -> String {
        self.pending_patch
            .as_ref()
            .map(|p| {
                p.targets
                    .iter()
                    .enumerate()
                    .map(|(i, path)| format!("{}. {}", i + 1, path))
                    .collect::<Vec<_>>()
                    .join("\n\n")
            })
            .unwrap_or_default()
    }
    // Cleanup depends on this game's directories and sibling process guards.
    // A background refresh can populate default presets or resolve a title
    // while the preview is open. Neither changes the files being confirmed.
    // delete_confirmed independently revalidates the record and file identities.
    fn cleanup_fingerprint(&self) -> String {
        let game = self
            .games
            .iter()
            .find(|game| self.focus.as_ref() == Some(&game.exe));
        let inputs = json!([
            self.focus,
            self.catalog.revision,
            game.map(|g| (&g.exe, &g.targets, &g.cleanup_only, &g.deployment_dir)),
        ]);
        core::hash(inputs.to_string().as_bytes())
    }
    fn retry_fingerprint(&self, action: &RetryAction) -> String {
        if matches!(action, RetryAction::DeleteCleanup(_)) {
            return self.cleanup_fingerprint();
        }
        // A catalog refresh may replace a companion archive without changing
        // the main package version. Never retry an unconfirmed combination.
        let release = if let RetryAction::Recommendation(recipe, _, _) = action {
            let view = self
                .catalog
                .for_release(&recipe.scheme, &recipe.patch_version);
            Some(
                view.packages
                    .iter()
                    .filter(|p| p.scheme_id == recipe.scheme)
                    .map(|p| json!([p.id, p.proxy, p.release(), p.sha256, p.bytes]))
                    .collect::<Vec<_>>(),
            )
        } else {
            None
        };
        core::hash(serde_json::to_string(&json!({"games": self.games, "focus": self.focus,
            "recipe_archives": release,
            "scheme": self.cloud_scheme(), "release":self.current_package().release(), "catalog":self.catalog.revision,"series": self.cloud_series(), "proxies": self.proxies()})).unwrap_or_default().as_bytes())
    }
    fn retry_request(&self, action: RetryAction) -> RetryRequest {
        RetryRequest {
            fingerprint: self.retry_fingerprint(&action),
            action,
            epoch: self.status_epoch,
        }
    }
    fn retry_operation(&mut self, request: RetryRequest) {
        if self.busy || self.closing {
            return;
        }
        if request.epoch != self.status_epoch
            || request.fingerprint != self.retry_fingerprint(&request.action)
        {
            self.warning = Some("游戏或配置已变化，请重新发起操作。".into());
            return;
        }
        self.blocked = None;
        match request.action {
            RetryAction::Recommendation(recipe, card_id, action) => {
                if let Err(e) = self.use_recommendation(*recipe, card_id, action) {
                    self.warning = Some(e.to_string());
                }
            }
            RetryAction::Patch(clean, paths) => self.perform(clean, paths),
            RetryAction::InstallNr(version) => self.install_neural_runtime(version),
            RetryAction::RemoveNr => self.remove_neural_runtime(),
            RetryAction::Runtime(kind, remove, version) => {
                self.runtime_operation(kind, remove, version)
            }
            RetryAction::Apply => self.apply_focused_parameters(),
            RetryAction::DeleteCleanup(plans) => self.delete_cleanup_plans(plans),
            RetryAction::CleanupResiduals(targets) => self.cleanup_residual_targets(targets),
        }
    }
    pub fn recheck_blocked(&mut self) {
        if let Some(blocked) = self.blocked.take() {
            self.retry_operation(blocked.request);
        }
    }
    pub fn end_blocked_and_retry(&mut self) {
        if self.busy || self.closing {
            return;
        }
        let Some(blocked) = self.blocked.clone() else {
            return;
        };
        if !blocked.can_terminate() {
            self.warning = Some("无法核实进程身份，请在任务管理器中处理".into());
            return;
        }
        if blocked.request.epoch != self.status_epoch
            || blocked.request.fingerprint != self.retry_fingerprint(&blocked.request.action)
        {
            self.blocked = None;
            self.warning = Some("游戏或配置已变化，请重新发起操作。".into());
            return;
        }
        self.begin_work("重试操作");
        self.critical = true;
        self.channel.job(move |c| {
            let result = (|| -> Result<()> {
                for process in &blocked.processes {
                    win::terminate_confirmed(process)?;
                }
                Ok(())
            })();
            c.send(Event::Done);
            match result {
                Ok(()) => c.send(Event::RetryReady(blocked.request)),
                Err(error) => c.send(Event::Warning(format!(
                    "结束进程未完成；请重新检测或在任务管理器中处理：{error:#}"
                ))),
            }
            Ok(())
        });
    }
    pub fn runtime_operation(&mut self, kind: &'static str, remove: bool, version: String) {
        if self.busy || self.closing || self.read_only {
            return;
        }
        let Some(game) = self
            .focus
            .as_ref()
            .and_then(|e| self.games.iter().find(|g| &g.exe == e))
            .cloned()
        else {
            return;
        };
        if kind == "encore-complete" && !remove {
            if self.scheme_for(Some(&game.exe)) != rtx_fg_manager::encore::SCHEME {
                self.warning = Some(self.text("请先在右侧选择 RTX Encore 方案，再选择安装组件。"));
                return;
            }
            self.encore_components.clear();
            self.encore_install_values.clear();
            self.prepare_patch_options(game.deployment_executables().into_iter().collect());
            return;
        }
        let targets = game.deployment_targets();
        self.status_epoch += 1;
        let data = self.data.clone();
        self.begin_work("运行库");
        self.critical = true;
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        let retry = self.retry_request(RetryAction::Runtime(kind, remove, version.clone()));
        let github = self.choice("download_source", "domestic") == "github";
        self.channel.operation(move |c| {
            if defer_if_running(c, &targets, retry)? { return Ok(()); }
            for t in &targets { ensure_directory_outside_data(&t.directory, &data)?; }
            let standalone_xemfg = kind=="xemfg" && !remove && targets.iter().any(|t|core::record(&t.directory).is_ok_and(|r|r.is_some_and(|r|r.backend==rtx_fg_manager::mfg_unlock::BACKEND)));
            let version=if standalone_xemfg {runtime_files::renodx::INTEL_VERSION}else{version.as_str()};
            if kind == "encore-complete" {
                rtx_fg_manager::runtime_files::complete_encore_runtimes(&targets, github, &cancel, &mut |transfer| c.send(Event::PayloadProgress(cloud::CloudProgress { transfer, proxy: "Encore".into(), package_index:1, package_count:1 })))?;
            }
            else if remove { rtx_fg_manager::runtime_files::remove_many(&targets, kind)?; }
            else { rtx_fg_manager::runtime_files::install_version(&targets, kind, version, github, &cancel, &mut |transfer| c.send(Event::PayloadProgress(cloud::CloudProgress { transfer, proxy: kind.into(), package_index:1, package_count:1 })))?; }
            c.send(Event::Notice(if remove { "运行库已恢复原件；管理器添加的文件已移除。" } else if kind == "encore-complete" { "Encore 配套运行库已补齐，设置未改变。请重新启动游戏。" } else if kind == "encorefg" { "新增帧生成组件已安装，功能默认关闭。请在 Encore 参数中启用新增帧生成并选择引擎，关闭 Smooth Motion 后重启游戏。" } else if kind==runtime_files::renodx::KIND { "已安装专用 Streamline。在预设参数中开启补充帧生成后重启游戏。" } else if standalone_xemfg { "XeMFG 运行库已安装。在预设参数中选择引擎后重启游戏，按 Ctrl+Home 打开菜单。" } else if kind == "xemfg" { "XeSS 运行库已安装。请在参数设置中启用独立 XeSS 多帧生成，再启动游戏；也可按 Backspace 设置。" } else { "DLSS 运行库已更新并保留原件备份。若游戏出现兼容问题，可在运行库窗口恢复。" }.into()));
            Ok(())
        });
    }
    /// Keep the exact version and entries together, also when opening the
    /// required GPU settings before a restart or applying parameters only.
    pub fn select_recommendation(
        &mut self,
        exe: &str,
        recipe: &rtx_fg_manager::recommendations::Recipe,
        action: rtx_fg_manager::recommendation_presets::Action,
    ) -> Result<Game> {
        anyhow::ensure!(
            !self.busy && !self.closing && !self.read_only,
            "当前正在处理游戏，请稍后再试"
        );
        let game = self
            .games
            .iter()
            .find(|g| g.exe == exe)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("请选择游戏"))?;
        anyhow::ensure!(
            rtx_fg_manager::recommendations::GameLink::accepts(
                &game,
                &self.game_names,
                &recipe.game.id
            ),
            "推荐不属于当前游戏"
        );
        recipe.validate(&self.catalog)?;
        anyhow::ensure!(
            !action.installs()
                || self
                    .catalog
                    .release_package(&recipe.scheme, &recipe.patch_version)
                    .is_some(),
            "此版本暂不可用，请选择其他版本。"
        );
        anyhow::ensure!(
            self.first_pending_preset().is_none(),
            "请先应用或放弃本机未应用的参数"
        );
        let series = self.series_for(Some(exe));
        anyhow::ensure!(
            self.catalog.supports_series(&recipe.scheme, series),
            "当前方案不支持所选显卡系列"
        );
        self.focus = Some(game.exe.clone());
        self.selected.clear();
        self.selected.insert(game.exe.clone());
        if let Some(g) = self.games.iter_mut().find(|g| g.exe == game.exe) {
            if action.installs()
                && let Some(install) = &recipe.mfg_asi
            {
                g.extra
                    .insert("mfg_host_entry".into(), json!(install.entry()?));
            }
            if let Some(name) = recipe.required_gpu_name() {
                g.extra.insert(
                    "recommendation_gpu".into(),
                    json!({"scheme":recipe.scheme,"name":name}),
                );
            } else {
                g.extra.remove("recommendation_gpu");
            }
        }
        if action.installs() {
            self.set_release_selection(
                recipe.scheme.clone(),
                recipe.patch_version.clone(),
                series,
                recipe.entries.clone(),
            );
        }
        Ok(game)
    }
    pub fn use_recommendation(
        &mut self,
        recipe: rtx_fg_manager::recommendations::Recipe,
        card_id: Option<uuid::Uuid>,
        action: rtx_fg_manager::recommendation_presets::Action,
    ) -> Result<()> {
        if action.parameters() {
            anyhow::ensure!(
                recipe.presets.is_some(),
                "此分享未附带参数，请选择仅安装方案"
            );
        }
        let exe = self.focus.clone().context("请选择游戏")?;
        let game = self.select_recommendation(&exe, &recipe, action)?;
        self.status_epoch += 1;
        self.begin_work("安装玩家方案");
        self.critical = true;
        self.progress = action.label().into();
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        let data = self.data.clone();
        let mut catalog = self.catalog.clone();
        catalog.prefer_github = self.choice("download_source", "domestic") == "github";
        let series = self.cloud_series();
        let language = self.tr.language.clone();
        // UI smoke fixtures use local sample IDs. They are never download
        // receipts, including when a previously blocked install is retried.
        let card_id = card_id.filter(|_| self.smoke.is_none());
        let retry = self.retry_request(RetryAction::Recommendation(
            Box::new(recipe.clone()),
            card_id,
            action,
        ));
        self.channel.operation(move |c| {
            let targets = game.deployment_targets();
            if defer_if_running(c, &targets, retry)? {
                return Ok(());
            }
            for t in &targets {
                ensure_directory_outside_data(&t.directory, &data)?;
            }
            let patch_written = rtx_fg_manager::recommendation_presets::execute_with_options(
                &game,
                &catalog,
                &recipe,
                action,
                rtx_fg_manager::recommendation_presets::InstallOptions {
                    series,
                    language: &language,
                },
                &cancel,
                |p| c.send(Event::PayloadProgress(p)),
            )?;
            if action.parameters()
                && let Some(snapshot) =
                    inspect_game_parameters(&game, &catalog, rtx_fg_manager::presets::inspect_at)?
                        .values
            {
                c.send(Event::PresetApplied(
                    game.exe.clone(),
                    snapshot.0,
                    snapshot.1,
                ));
            }
            if patch_written
                && let Some(card_id) = card_id
                && let Err(error) = rtx_fg_manager::recommendations::queue_install(&data, card_id)
            {
                c.send(Event::Notice(format!("下载量暂未记录: {error}")));
            }
            c.send(Event::Notice(
                match action {
                    rtx_fg_manager::recommendation_presets::Action::InstallAndApply => {
                        "方案与运行库已安装，玩家参数已应用；下次启动游戏生效。"
                    }
                    rtx_fg_manager::recommendation_presets::Action::InstallOnly => {
                        "方案已安装；玩家参数未应用。"
                    }
                    rtx_fg_manager::recommendation_presets::Action::ParametersOnly => {
                        "玩家参数已应用；下次启动游戏生效。"
                    }
                    rtx_fg_manager::recommendation_presets::Action::Selected { .. } => {
                        "所选内容已完成；下次启动游戏生效。"
                    }
                }
                .into(),
            ));
            Ok(())
        });
        Ok(())
    }
    pub fn install_neural_runtime(&mut self, version: &'static str) {
        if self.busy || self.closing || self.read_only {
            return;
        }
        let Some(game) = self
            .focus
            .as_ref()
            .and_then(|e| self.games.iter().find(|g| &g.exe == e))
            .cloned()
        else {
            return;
        };
        let targets = game.deployment_targets();
        self.status_epoch += 1;
        let data = self.data.clone();
        self.begin_work("安装 DLSSNR");
        self.critical = true;
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        let retry = self.retry_request(RetryAction::InstallNr(version));
        let prefer_github = self.choice("download_source", "domestic") == "github";
        self.channel.operation(move |c| {
            if defer_if_running(c, &targets, retry)? {
                return Ok(());
            }
            for target in &targets {
                ensure_directory_outside_data(&target.directory, &data)?;
            }
            rtx_fg_manager::neural_runtime::install_many(
                &targets,
                version,
                prefer_github,
                &cancel,
                &mut |transfer| {
                    c.send(Event::PayloadProgress(cloud::CloudProgress {
                        transfer,
                        proxy: "nvngx_dlssnr.dll".into(),
                        package_index: 1,
                        package_count: 1,
                    }));
                },
            )?;
            c.send(Event::Notice(
                "NR 运行库已安装。请在游戏中开启 DLSS/DLAA；Encore 按 Insert，MFG 按 Backspace 开启神经渲染。".into(),
            ));
            Ok(())
        });
    }
    pub fn remove_neural_runtime(&mut self) {
        if self.busy || self.closing || self.read_only {
            return;
        }
        let Some(game) = self
            .focus
            .as_ref()
            .and_then(|e| self.games.iter().find(|g| &g.exe == e))
        else {
            return;
        };
        let targets = game.deployment_targets();
        let data = self.data.clone();
        self.status_epoch += 1;
        self.begin_work("卸载 DLSSNR");
        self.critical = true;
        let retry = self.retry_request(RetryAction::RemoveNr);
        self.channel.operation(move |c| {
            if defer_if_running(c, &targets, retry)? {
                return Ok(());
            }
            for target in &targets {
                ensure_directory_outside_data(&target.directory, &data)?;
            }
            rtx_fg_manager::neural_runtime::remove_many(&targets)?;
            c.send(Event::Notice(
                "NR 安装已撤销；若原先已有运行库，已恢复原件。其他补丁保持不变。".into(),
            ));
            Ok(())
        });
    }
    pub fn preview_cleanup_deletion(&mut self) {
        if self.busy || self.closing || self.read_only {
            return;
        }
        let Some(game) = self
            .focus
            .as_ref()
            .and_then(|e| self.games.iter().find(|g| &g.exe == e))
            .cloned()
        else {
            return;
        };
        let epoch = self.status_epoch;
        let fingerprint = self.cleanup_fingerprint();
        self.pending_cleanup = None;
        self.begin_work("检查清理内容");
        self.channel.operation(move |c| {
            let mut plans = Vec::new();
            let mut directories = BTreeSet::new();
            for exe in game
                .deployment_executables()
                .into_iter()
                .chain(game.cleanup_only.clone())
            {
                let target = game.deployment_target(std::path::Path::new(&exe));
                if !directories.insert(core::key(&target.directory)) {
                    continue;
                }
                if core::record(&target.directory)?.is_some_and(|r| r.cache_pending) {
                    let plan = rtx_fg_manager::cleanup_pending::prepare(&target)?;
                    if plan.paths().next().is_some() {
                        plans.push(plan);
                    }
                }
            }
            anyhow::ensure!(
                !plans.is_empty(),
                "没有可直接删除的当前游戏文件。请点击重新清理；共享缓存和其他游戏的目录会保留。"
            );
            c.send(Event::CleanupPreview(epoch, fingerprint, plans));
            Ok(())
        });
    }
    pub fn cleanup_deletion_list(&self) -> String {
        self.pending_cleanup
            .as_ref()
            .map(|(_, _, plans)| {
                plans
                    .iter()
                    .flat_map(|p| p.paths())
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default()
    }
    pub fn confirm_cleanup_deletion(&mut self) {
        let Some((epoch, fingerprint, plans)) = self.pending_cleanup.take() else {
            return;
        };
        if epoch != self.status_epoch || fingerprint != self.cleanup_fingerprint() {
            self.warning = Some("游戏或配置已变化，请重新发起操作。".into());
            return;
        }
        self.delete_cleanup_plans(plans);
    }
    fn delete_cleanup_plans(&mut self, plans: Vec<rtx_fg_manager::cleanup_pending::Plan>) {
        if self.busy || self.closing || self.read_only {
            return;
        }
        self.status_epoch += 1;
        let retry = self.retry_request(RetryAction::DeleteCleanup(plans.clone()));
        self.begin_work("清理文件");
        self.critical = true;
        self.channel.operation(move |c| {
            let targets = plans.iter().map(|p| p.target().clone()).collect::<Vec<_>>();
            if defer_if_running(c, &targets, retry)? {
                return Ok(());
            }
            let mut pending = Vec::new();
            for plan in &plans {
                rtx_fg_manager::cleanup_pending::delete_confirmed(plan)?;
                let outcome = cleanup::retry_pending_at(plan.target())?;
                c.send(Event::Log(outcome.message.clone()));
                if !outcome.complete {
                    pending.push(outcome.message);
                }
            }
            if pending.is_empty() {
                c.send(Event::Notice("已删除所列文件并完成清理。".into()));
            } else {
                c.send(Event::Warning(pending.join("\n\n")));
            }
            Ok(())
        });
    }
    pub fn retry_focused_cleanup(&mut self) {
        if self.busy || self.closing {
            return;
        }
        let targets = self
            .focus
            .as_ref()
            .and_then(|e| self.deployments.get(e))
            .map(|s| {
                s.issues()
                    .iter()
                    .filter(|i| i.kind().can_retry_cleanup())
                    .map(|i| i.target().clone())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        self.cleanup_residual_targets(targets);
    }
    fn cleanup_residual_targets(&mut self, targets: Vec<core::DeploymentTarget>) {
        if self.busy || self.closing {
            return;
        }
        if targets.is_empty() {
            self.refresh();
            return;
        }
        self.status_epoch += 1;
        self.begin_work("清理残留");
        self.critical = true;
        let retry = self.retry_request(RetryAction::CleanupResiduals(targets.clone()));
        let data = self.data.clone();
        self.channel.operation(move |c| {
            if defer_if_running(c, &targets, retry)? {
                return Ok(());
            }
            let mut pending = Vec::new();
            for target in &targets {
                ensure_directory_outside_data(&target.directory, &data)?;
                match cleanup::retry_pending_at(target) {
                    Ok(outcome) if outcome.complete => c.send(Event::Log(outcome.message)),
                    Ok(outcome) => pending.push(format!(
                        "{}\n{}",
                        target.directory.display(),
                        outcome.message
                    )),
                    Err(error) => {
                        pending.push(format!("{}\n{error:#}", target.directory.display()))
                    }
                }
            }
            if pending.is_empty() {
                c.send(Event::Notice(
                    "当前游戏的残留清理已完成，状态已刷新。".into(),
                ));
            } else {
                c.send(Event::Warning(format!(
                    "仍有文件未清理；已保留恢复记录，可查看详情后重试。\n\n{}",
                    pending.join("\n\n")
                )));
            }
            Ok(())
        });
    }
    pub fn request_focused_recovery(&mut self) {
        if self.busy || self.closing {
            return;
        }
        let targets = self
            .focus
            .as_ref()
            .and_then(|e| self.deployments.get(e))
            .map(|s| {
                s.issues()
                    .iter()
                    .filter(|i| i.kind().can_recover())
                    .map(|i| i.target().game_exe.display().to_string())
                    .collect::<BTreeSet<_>>()
            })
            .unwrap_or_default();
        if targets.is_empty() {
            self.refresh();
            return;
        }
        self.pending_patch = Some(PatchRequest {
            clean: true,
            targets,
        });
        self.confirm = Some("recover_patch".into());
    }
    pub fn confirm_patch(&mut self) {
        if let Some(p) = self.pending_patch.take() {
            self.dispatch_patch(p.clean, p.targets);
        }
    }
    pub fn cancel_patch(&mut self) {
        self.patch_install_plan = None;
        self.selected_native_components.clear();
        self.encore_install_values.clear();
        self.encore_components.clear();
        self.resume_install = None;
        self.pending_patch = None;
        self.pending_cleanup = None;
        if matches!(
            self.confirm.as_deref(),
            Some("deploy_batch" | "clean_batch" | "recover_patch" | "patch_options")
        ) {
            self.confirm = None;
        }
    }
    fn perform(&mut self, clean: bool, paths: BTreeSet<String>) {
        if self.closing || self.busy || paths.is_empty() || (self.read_only && !clean) {
            return;
        }
        self.status_epoch += 1;
        self.critical = true;
        self.begin_work("安装 / 卸载补丁");
        let epoch = self.status_epoch;
        self.patch_summary = Some(PatchSummary {
            total: paths.len(),
            ..Default::default()
        });
        let mut jobs = Vec::new();
        for game in &self.games {
            let targets: Vec<String> = paths
                .iter()
                .filter(|p| {
                    **p == game.exe
                        || game.targets.contains(p)
                        || (clean && game.cleanup_only.contains(p))
                })
                .cloned()
                .collect();
            if !targets.is_empty() {
                let scheme = self.scheme_for(Some(&game.exe));
                jobs.push((
                    game.exe.clone(),
                    targets,
                    game.clone(),
                    scheme.clone(),
                    self.package_for(Some(&game.exe), &scheme)
                        .release()
                        .to_owned(),
                    self.series_for(Some(&game.exe)),
                    self.proxies_for(Some(&game.exe)),
                    self.preset_values_for(&game.exe, &scheme),
                    self.explicit_preset_values(&game.exe, &scheme),
                ));
            }
        }
        for exe in &paths {
            self.statuses.insert(
                exe.clone(),
                if clean {
                    "正在卸载…"
                } else {
                    "正在安装…"
                }
                .into(),
            );
        }
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        let mut catalog = self.catalog.clone();
        let data = self.data.clone();
        catalog.prefer_github = self.choice("download_source", "domestic") == "github";
        let retry = self.retry_request(RetryAction::Patch(clean, paths.clone()));
        let first_install_values = self.encore_install_values.clone();
        let components = self.encore_components.clone();
        let selected_native = self.selected_native_components.clone();
        let language = self.tr.language.clone();
        self.channel.operation(move |c| {
            let guards = jobs
                .iter()
                .flat_map(|(_, targets, game, _, _, _, _, _, _)| {
                    targets
                        .iter()
                        .map(|p| game.deployment_target(std::path::Path::new(p)))
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>();
            if defer_if_running(c, &guards, retry)? {
                return Ok(());
            }
            // Inspect once on the worker. Share the per-game decision between
            // the progress queue and actual preparation, never across games.
            let host_plans: Vec<_> = jobs.iter().map(|(_, paths, game, scheme, version, _, proxies, _, _)| {
                if clean || scheme != rtx_fg_manager::rtxmfg_upgrade::SCHEME {
                    return Ok(rtx_fg_manager::mfg_nightly::HostPlan::default());
                }
                let targets = paths.iter().map(|p| game.deployment_target(std::path::Path::new(p))).collect::<Vec<_>>();
                for target in &targets {
                    ensure_directory_outside_data(&target.directory, &data)?;
                }
                rtx_fg_manager::mfg_nightly::HostPlan::for_targets(scheme, version, proxies, &targets)
            }).collect();
            if !clean {
                let mut queue = Vec::new();
                for ((_, targets, game, scheme, version, series, proxies, _, _), host) in jobs.iter().zip(&host_plans) {
                    let Ok(host) = host else { continue; };
                    let catalog = catalog.for_release(scheme, version);
                    // Keep invalid destinations out of both downloads and their UI plan.
                    if targets.iter().any(|exe| ensure_directory_outside_data(&game.deployment_target(std::path::Path::new(exe)).directory,&data).is_err()) { continue; }
                    if let Ok(files) = cloud::download_files_for_host(&catalog, scheme, *series, proxies, *host) {
                        queue.extend(files);
                    }
                    if matches!(scheme.as_str(),rtx_fg_manager::optiscaler_nr::SCHEME | rtx_fg_manager::mfg_unlock::SCHEME) {
                        let mut needs_nr = false;
                        for exe in targets {
                            if !selected_native.opti_nr.contains(exe) { continue; }
                            needs_nr |= rtx_fg_manager::neural_runtime::OptiScalerCompanion::needs_file(&game.deployment_target(std::path::Path::new(exe))).unwrap_or(true);
                        }
                        if needs_nr { queue.push(rtx_fg_manager::neural_runtime::OptiScalerCompanion::download()?); }
                        if targets.iter().any(|exe| selected_native.opti_accel.contains(exe)) {
                            queue.push(runtime_files::opti_accel::download_file(version)?);
                        }
                    }
                    if dlssg_native_options(scheme) {
                        for exe in targets {
                            if let Some(route) = selected_native.renodx_fg.get(exe).filter(|r|r.uses_private()) {
                                queue.extend(runtime_files::renodx::downloads(*route)?);
                            }
                        }
                        if targets.iter().any(|exe|selected_native.renodx_intel.contains(exe)) {
                            queue.push(runtime_files::renodx::intel_download()?);
                        }
                        if targets.iter().any(|exe| selected_native.yanyun.contains(exe)) {
                            queue.push(runtime_files::yanyun::download_file()?);
                        }
                        let kinds: BTreeSet<_> = targets.iter().filter_map(|exe| selected_native.runtimes.get(exe)).flatten().collect();
                        queue.extend(kinds.into_iter().filter_map(|kind| kind.download().ok()));
                    }
                    if scheme == rtx_fg_manager::encore::SCHEME && catalog.packages.iter().any(|p| &p.scheme_id == scheme && rtx_fg_manager::encore::supports_200(p.upstream_version.as_deref().or(Some(&p.version))))
                    {
                        for target in game.deployment_targets() {
                            let choice = components.get(&target.game_exe.display().to_string()).copied().unwrap_or_default();
                            if let Ok(files) = rtx_fg_manager::runtime_files::encore_selected_download_files(std::slice::from_ref(&target), choice) { queue.extend(files); }
                        }
                    }
                }
                if !queue.is_empty() { c.send(Event::PayloadProgress(cloud::CloudProgress { transfer:rtx_fg_manager::transfer::Progress::plan(queue),proxy:String::new(),package_index:0,package_count:0 })); }
            }
            let mut errors = Vec::new();
            for ((primary, targets, game, scheme, version, series, proxies, options, overrides), host) in jobs.into_iter().zip(host_plans) {
                let catalog = catalog.for_release(&scheme, &version);
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let mut native_groups = BTreeMap::<runtime_files::NativeComponent, Vec<core::DeploymentTarget>>::new();
                if !clean && dlssg_native_options(&scheme) {
                    for exe in &targets {
                        if let Some(checked) = selected_native.runtimes.get(exe) {
                            let target = game.deployment_target(std::path::Path::new(exe));
                            for kind in checked {
                                native_groups.entry(*kind).or_default().push(target.clone());
                            }
                        }
                    }
                }
                let mut runtime_progress = |transfer| c.send(Event::PayloadProgress(cloud::CloudProgress {
                    transfer, proxy: String::new(), package_index: 1, package_count: 1,
                }));
                let mut yanyun = None;
                let mut opti_nr = None;
                let mut opti_accel = None;
                let mut renodx_sets = BTreeMap::new();
                let prepared = if clean {
                    Ok(None)
                } else {
                    (|| {
                        for exe in &targets {
                            ensure_directory_outside_data(
                                &game.deployment_target(std::path::Path::new(exe)).directory,
                                &data,
                            )?;
                            core::preflight_for_scheme(
                                &game.deployment_target(std::path::Path::new(exe)),
                                &proxies, &scheme,
                            )?;
                            if scheme == rtx_fg_manager::mfg_unlock::SCHEME {
                            let target = game.deployment_target(std::path::Path::new(exe));
                            let previous = core::record(&target.directory)?;
                            rtx_fg_manager::mfg_unlock::preflight(&target, previous.is_none(), &proxies)?;
                            if let Some(route) = selected_native.renodx_fg.get(exe) {
                                anyhow::ensure!(*route == runtime_files::renodx::Route::inspect(&target),"游戏组件已变化，请重新选择安装内容");
                                if route.uses_private() {
                                    let set=runtime_files::renodx::PrivateSet::prepare(&target,*route,catalog.prefer_github,&cancel,&mut runtime_progress)?;
                                    renodx_sets.insert(exe.clone(),set);
                                }
                            }
                            if selected_native.renodx_intel.contains(exe) {
                                runtime_files::renodx::intel_preflight(&target)?;
                                runtime_files::renodx::prepare_intel(catalog.prefer_github,&cancel,&mut runtime_progress)?;
                            }
                        }
                            if selected_native.yanyun.contains(exe) {
                                let target = game.deployment_target(std::path::Path::new(exe));
                                let package = catalog.selected(&scheme);
                                runtime_files::yanyun::Component::check_target(&target, &scheme,
                                    package.upstream_version.as_deref().unwrap_or(&package.version), &proxies)?;
                                if yanyun.is_none() {
                                    yanyun = Some(runtime_files::yanyun::Component::prepare(catalog.prefer_github, &cancel, &mut runtime_progress)?);
                                }
                                yanyun.as_ref().context("燕云组件缺失")?.preflight(&target)?;
                            }
                        }
                    if matches!(scheme.as_str(),rtx_fg_manager::optiscaler_nr::SCHEME | rtx_fg_manager::mfg_unlock::SCHEME) {
                            let destinations: Vec<_> = targets.iter().map(|exe| game.deployment_target(std::path::Path::new(exe))).collect();
                            for target in &destinations {
                                if scheme != rtx_fg_manager::optiscaler_nr::SCHEME {continue;}
                                let existing = core::record(&target.directory)?;
                                rtx_fg_manager::optiscaler_nr::preflight(target, existing.as_ref().is_some_and(|r|r.backend==rtx_fg_manager::optiscaler_nr::BACKEND))?;
                                if selected_native.opti_accel.contains(&target.game_exe.display().to_string()) {
                                    runtime_files::opti_accel::preflight(target, &catalog.selected(&scheme).version)?;
                                    if opti_accel.is_none() {
                                        opti_accel = Some(runtime_files::opti_accel::Component::prepare(&version,catalog.prefer_github, &cancel, &mut runtime_progress)?);
                                    }
                                }
                            }
                            let nr_targets = destinations.into_iter().filter(|t| selected_native.opti_nr.contains(&t.game_exe.display().to_string())).collect::<Vec<_>>();
                            if !nr_targets.is_empty() {
                                opti_nr = Some(rtx_fg_manager::neural_runtime::OptiScalerCompanion::prepare(
                                    &nr_targets, catalog.prefer_github, &cancel, &mut runtime_progress,
                                )?);
                            }
                        }
                        for (kind, group) in &native_groups {
                            let package = catalog.selected(&scheme);
                            let miles_patch = runtime_files::miles_streamline_pair(Some(&scheme), package.upstream_version.as_deref().or(Some(&package.version)));
                            kind.prepare(group, miles_patch, catalog.prefer_github, &cancel, &mut runtime_progress)?;
                        }
                        if scheme==rtx_fg_manager::encore::SCHEME && catalog.packages.iter().any(|p|p.scheme_id==scheme && rtx_fg_manager::encore::supports_200(p.upstream_version.as_deref().or(Some(&p.version)))) {
                            for target in game.deployment_targets() {
                                let choice = components.get(&target.game_exe.display().to_string()).copied().unwrap_or_default();
                                rtx_fg_manager::runtime_files::prepare_encore_selected_sources(std::slice::from_ref(&target),choice,catalog.prefer_github,&cancel,&mut|transfer|c.send(Event::PayloadProgress(cloud::CloudProgress{transfer,proxy:"Encore runtimes".into(),package_index:1,package_count:1})))?;
                            }
                        }
                        cloud::prepare_for_host(
                            &catalog,
                            &scheme,
                            series,
                            &proxies,
                            host?,
                            &cancel,
                            |p| c.send(Event::PayloadProgress(p)),
                        )
                        .map(Some)
                    })()
                };
                let prepared = match prepared {
                    Ok(p) => p,
                    Err(e) => {
                        if rtx_fg_manager::transfer::is_cancelled(&e) {
                            c.send(Event::TaskCancelled(false));
                            break;
                        }
                        errors.push(format!("{primary}：{e}"));
                        for exe in targets {
                            c.send(Event::PatchResult(false));
                            c.send(Event::Status(
                                exe.clone(),
                                core::status_at(
                                    &game.deployment_target(std::path::Path::new(&exe)),
                                ),
                            ));
                        }
                        continue;
                    }
                };
                let fresh_targets=targets.iter().filter_map(|exe| {
                    first_install_values.get(exe).filter(|_|core::record(&game.deployment_target(std::path::Path::new(exe)).directory).is_ok_and(|r|r.is_none())).map(|v|(exe.clone(),v.clone()))
                }).collect::<Vec<_>>();
                let mut all_ok = true;
                let mut awaiting_components = BTreeSet::new();
                let read_target = targets
                    .first()
                    .map(|exe| game.deployment_target(std::path::Path::new(exe)));
                for exe in targets {
                    if cancel.load(Ordering::Relaxed) {
                        all_ok = false;
                        break;
                    }
                    let p = PathBuf::from(&exe);
                    let result = if let Some(ref payload) = prepared {
                        (|| {
                            ensure_directory_outside_data(
                                &game.deployment_target(&p).directory,
                                &data,
                            )?;
                            c.send(Event::Progress("正在备份并安装补丁…".into()));
                            let mut files = payload.files.clone();
                            let context = rtx_fg_manager::presets::Context::new(
                                &payload.scheme_id,
                                &payload.policy,
                                &p,
                            );
                            let name = core::config_name(&payload.backend);
                        let fresh=core::record(&game.deployment_target(&p).directory)?.is_none();
                        let mut overrides=std::borrow::Cow::Borrowed(&overrides);
                        if rtx_fg_manager::mfg_unlock::is_backend(&payload.backend) {
                            if selected_native.renodx_fg.contains_key(&exe) {
                                overrides.to_mut().insert("ada_add_fg".into(),"1".into());
                            }
                            if language == "zh-CN" && fresh {
                                overrides.to_mut().entry("ada_language".into()).or_insert("zh-CN".into());
                            }
                        }
                            // Applied snapshots belong to the removed installation.
                            // Check disk here too: refresh may still be in flight after
                            // uninstall, or an older manager may have left stale state.
                            let fresh_options;
                        let options = if fresh
                            {
                                let mut values = rtx_fg_manager::presets::defaults(
                                    &payload.policy.parameter_profile,
                                    &payload.policy.defaults,
                                );
                                if payload.backend == rtx_fg_manager::encore::BACKEND {
                                    rtx_fg_manager::encore::localize_defaults(&mut values, &language);
                                }
                                values.extend(overrides.as_ref().clone());
                                context.normalize(&mut values);
                                fresh_options = values;
                                &fresh_options
                            } else {
                                &options
                            };
                            let configured = if payload.backend == rtx_fg_manager::encore::BACKEND {
                                let version = payload
                                    .upstream_version
                                    .as_deref()
                                    .or(Some(&payload.version));
                                let mut available: rtx_fg_manager::presets::Values = options
                                    .iter()
                                    .filter(|(key, _)| {
                                        rtx_fg_manager::encore::field(key).is_some_and(|f| {
                                            rtx_fg_manager::encore::field_available(f, version)
                                        })
                                    })
                                    .map(|(k, v)| (k.clone(), v.clone()))
                                    .collect();
                                if fresh_targets.iter().any(|(path,_)|path==&exe) {
                                    for key in ["dlssWithoutGameDlss","frameGenerationWithoutGameFg","smoothMotionEnabled"] {available.insert(key.into(),"0".into());}
                                    available.insert("frameGenerationEngine".into(),"game".into());
                                }
                                rtx_fg_manager::encore::configure_for_version(
                                    &files[name],
                                    &available,
                                    version,
                                )?
                            } else if matches!(payload.backend.as_str(), rtx_fg_manager::upstream040::BACKEND | rtx_fg_manager::anr::BACKEND | rtx_fg_manager::mfg_unlock::BACKEND | rtx_fg_manager::mfg_unlock::x86::BACKEND | rtx_fg_manager::optiscaler_nr::BACKEND) {
                                if core::record(&game.deployment_target(&p).directory)?.is_some() {
                                    // Existing installations preserve their disk values.
                                    files[name].clone()
                                } else {
                                    // Do not replay a 0.4.0 snapshot into a fresh 0.4.1 INI,
                                    // even if the background status refresh has not arrived.
                                    context.configure(&files[name], &overrides)?
                                }
                            } else {
                                context.configure(&files[name], options)?
                            };
                            files.insert(name.into(), configured);
                            let deployed = if payload.backend == rtx_fg_manager::encore::BACKEND && rtx_fg_manager::encore::supports_200(payload.upstream_version.as_deref().or(Some(&payload.version))) {
                                rtx_fg_manager::encore_components::deploy(&game.deployment_target(&p), payload, &proxies, files, &context, &overrides, components.get(&exe).copied().unwrap_or_default())
                            } else { core::deploy_prepared_context_at_with_overrides(
                                &game.deployment_target(&p),
                                &payload.backend,
                                &proxies,
                                None,
                                files,
                                Some(&payload.version),
                                Some(&context),
                                Some(&overrides),
                                payload.upstream_version.as_deref(),
                            ) };
                            let message = deployed?;
                            if let Some(set) = renodx_sets.get(&exe) {
                            set.install(&game.deployment_target(&p)).context("MFG Unlock 专用 Streamline 安装未完成")?;
                        }
                        if selected_native.renodx_intel.contains(&exe) {
                            runtime_files::install_version(&[game.deployment_target(&p)], "xemfg",runtime_files::renodx::INTEL_VERSION, catalog.prefer_github,&cancel,&mut runtime_progress)
                                .context("XeMFG 运行库安装未完成")?;
                        }
                            if selected_native.opti_accel.contains(&exe) {
                                opti_accel.as_ref().context("SR/RR 扩展文件不完整")?
                                    .install(&game.deployment_target(&p))
                                    .context("补丁已安装，SR/RR 扩展未完成，请重试")?;
                            }
                            if selected_native.opti_nr.contains(&exe) && let Some(nr) = &opti_nr {
                                nr.install(&game.deployment_target(&p), &cancel).context("补丁已安装，NR 运行库尚未装好，可重试安装")?;
                            }
                            if selected_native.yanyun.contains(&exe) {
                                yanyun.as_ref().context("燕云组件缺失")?.install(&game.deployment_target(&p))
                                    .context("帧生成补丁已安装，燕云神经渲染组件安装未完成")?;
                            }
                            Ok::<_, anyhow::Error>(cleanup::CleanOutcome { message, complete: true, notice: None })
                        })()
                    } else {
                        c.send(Event::Progress("正在恢复原件并清理补丁…".into()));
                        cleanup::clean_outcome_at(&game.deployment_target(&p))
                    };
                    match result {
                        Ok(outcome) => {
                            if let Some(notice) = outcome.notice {
                                c.send(Event::Notice(notice.into()));
                            }
                            let ok = outcome.complete;
                            let s = outcome.message;
                            all_ok &= ok;
                            if ok && !clean && dlssg_native_options(&scheme) && selected_native.runtimes.contains_key(&exe) {
                                awaiting_components.insert(exe.clone());
                            } else {
                                c.send(Event::PatchResult(ok));
                            }
                            if ok {
                                c.send(Event::Log(format!(
                                    "{}：{s}",
                                    p.file_name().unwrap_or_default().to_string_lossy()
                                )));
                            } else {
                                errors.push(format!("{exe}：{s}"));
                            }
                        }
                        Err(e) => {
                            all_ok = false;
                            if rtx_fg_manager::transfer::is_cancelled(&e) {
                                c.send(Event::TaskCancelled(false));
                                break;
                            }
                            c.send(Event::PatchResult(false));
                            errors.push(format!("{exe}：{e}"));
                        }
                    }
                    c.send(Event::Status(
                        exe,
                        core::status_at(&game.deployment_target(&p)),
                    ));
                }
                if !awaiting_components.is_empty() {
                    let mut failed = BTreeSet::new();
                    for (kind, mut group) in native_groups {
                        group.retain(|t| awaiting_components.contains(&t.game_exe.display().to_string()));
                        if group.is_empty() { continue; }
                        if let Err(error) = kind.install(&group, catalog.prefer_github, &cancel, &mut runtime_progress) {
                            all_ok = false;
                            if rtx_fg_manager::transfer::is_cancelled(&error) {
                                c.send(Event::TaskCancelled(false));
                                failed.extend(awaiting_components.iter().cloned());
                                break;
                            }
                            failed.extend(group.iter().map(|t| t.game_exe.display().to_string()));
                            errors.push(format!("{primary} — {}: {error:#}", runtime_files::label(kind.kind())));
                        }
                    }
                    for exe in awaiting_components {
                        c.send(Event::PatchResult(!failed.contains(&exe)));
                    }
                }
                if all_ok && clean {
                    let snapshot = rtx_fg_manager::deployment::inspect(&game, &catalog);
                    if snapshot.status == "未部署" && snapshot.installed == 0 {
                        c.send(Event::Uninstalled(epoch, primary.clone()));
                    }
                }
                if all_ok && !clean {
                    if prepared.as_ref().is_some_and(|payload| payload.backend == rtx_fg_manager::encore::BACKEND
                        && rtx_fg_manager::encore::supports_200(payload.upstream_version.as_deref().or(Some(&payload.version)))) {
                        let previous_errors=errors.len();
                        let mut batches: Vec<(rtx_fg_manager::encore_components::Components, Vec<core::DeploymentTarget>)> = Vec::new();
                        for target in game.deployment_targets() {
                            let choice = components.get(&target.game_exe.display().to_string()).copied().unwrap_or_default();
                            if let Some((_, group)) = batches.iter_mut().find(|(selection, _)| *selection == choice) {
                                group.push(target);
                            } else { batches.push((choice, vec![target])); }
                        }
                        // One batch deduplicates shared Engine DLL paths before
                        // taking the original backup, rather than once per EXE.
                        for (choice, group) in batches {
                        if let Err(error) = rtx_fg_manager::runtime_files::complete_encore_selected(
                            &group, choice, catalog.prefer_github, &cancel,
                            &mut |transfer| c.send(Event::PayloadProgress(cloud::CloudProgress {
                                transfer, proxy: "Encore".into(), package_index: 1, package_count: 1,
                            })),
                        ) {
                            if rtx_fg_manager::transfer::is_cancelled(&error) {
                                c.send(Event::TaskCancelled(false));
                                all_ok = false;
                                break;
                            }
                            errors.push(format!("补丁已安装，配套运行库未完成；请在运行库窗口点击补齐后重试：{error:#}"));
                        }
                        }
                        if all_ok && errors.len()==previous_errors {
                            c.send(Event::Progress("正在应用所选引擎…".into()));
                            for (exe,values) in &fresh_targets {
                                let target=game.deployment_target(std::path::Path::new(exe));
                                let policy=&catalog.scheme_policies[&scheme];
                                let context=rtx_fg_manager::presets::Context::new(&scheme,policy,&target.game_exe);
                                if let Err(e)=core::apply_parameters_at(&target,&context,values) {errors.push(format!("{exe}：{e:#}"));}
                            }
                        }
                        for target in game.deployment_targets() {
                            c.send(Event::Status(target.game_exe.display().to_string(), core::status_at(&target)));
                        }
                    }
                    // Cache what was actually written, including a fresh install's
                    // defaults, rather than the previous installation's input snapshot.
                    let actual = read_target
                        .as_ref()
                        .context("没有实际部署目录")
                        .and_then(|target| {
                            rtx_fg_manager::presets::inspect_at(target, &catalog)?
                                .filter(|(installed, _)| installed == &scheme)
                                .map(|(_, values)| values)
                                .context("无法读取已安装方案的参数")
                        });
                    match actual {
                        Ok(actual) => c.send(Event::PresetApplied(primary, scheme, actual)),
                        Err(error) => {
                            errors.push(format!("参数写入后读取失败：{primary}：{error}"))
                        }
                    }
                }
            }
            if !errors.is_empty() {
                c.send(Event::Warning(errors.join("\n\n")));
            }
            Ok(())
        });
    }
    fn target_games(&self) -> Vec<&Game> {
        self.games
            .iter()
            .filter(|g| self.focus.as_ref() == Some(&g.exe))
            .collect()
    }
    /// Installation operates once per verified rendering directory, never on a launcher.
    pub fn patch_targets(&self, clean: bool) -> BTreeSet<String> {
        self.patch_targets_for(self.target_games(), clean)
    }
    fn patch_targets_for(&self, games: Vec<&Game>, clean: bool) -> BTreeSet<String> {
        let mut directories = BTreeMap::new();
        for game in games {
            let targets = game.deployment_executables();
            for target in targets
                .iter()
                .chain(game.cleanup_only.iter().filter(|_| clean))
            {
                let path = std::path::Path::new(target);
                let custom_target = game.deployment_target(path);
                let dir = &custom_target.directory;
                // Persisted game paths are absolute. Keep legacy relative test
                // entries distinct instead of collapsing every bare name into
                // the same empty parent directory.
                let key = if path.is_absolute() {
                    core::key(dir)
                } else {
                    core::key(path)
                };
                directories
                    .entry(key)
                    .or_insert_with(|| target.as_str().to_owned());
            }
        }
        directories.into_values().collect()
    }
    pub fn targets(&self) -> BTreeSet<String> {
        self.patch_targets(false)
    }
    pub fn can_forget_focused_without_confirmation(&self) -> bool {
        !self.busy
            && !self.closing
            && self.focus.as_ref().is_some_and(|exe| {
                self.games.iter().any(|g| &g.exe == exe)
                    && self.statuses.get(exe).is_some_and(|s| s == "未部署")
            })
    }
    pub fn forget(&mut self, paths: &BTreeSet<String>) {
        if self.busy || self.closing {
            return;
        }
        self.status_epoch += 1;
        // Library metadata only: deployment records remain next to the game.
        let before = self.games.len();
        self.games.retain(|g| !paths.contains(&g.exe));
        if self.games.len() != before {
            self.library_revision += 1;
        }
        self.selected.retain(|p| !paths.contains(p));
        self.statuses.retain(|p, _| !paths.contains(p));
        self.deployments.retain(|p, _| !paths.contains(p));
        self.icons.retain(|p, _| !paths.contains(p));
        self.evidence.retain(|p, _| !paths.contains(p));
        if self.focus.as_ref().is_some_and(|p| paths.contains(p)) {
            self.focus = None;
        }
        self.save();
    }
    pub fn preset_read_pending(&self, exe: &str) -> bool {
        self.preset_reads
            .get(exe)
            .is_some_and(|id| id.epoch == self.status_epoch)
    }

    fn begin_preset_read(&mut self, exe: &str) -> Option<PresetReadId> {
        if self.closing || self.busy || self.preset_read_pending(exe) {
            return None;
        }
        self.next_preset_read = self.next_preset_read.wrapping_add(1);
        let id = PresetReadId {
            epoch: self.status_epoch,
            request: self.next_preset_read,
        };
        self.preset_reads.insert(exe.to_owned(), id);
        Some(id)
    }

    fn finish_preset_read(&mut self, exe: &str, id: PresetReadId) -> bool {
        if self.preset_reads.get(exe) != Some(&id) {
            return false;
        }
        self.preset_reads.remove(exe);
        !self.closing && id.epoch == self.status_epoch && self.games.iter().any(|g| g.exe == exe)
    }

    pub fn inspect(&mut self, exe: String) {
        // A read started during a mutation has the mutation's epoch but can see
        // the old INI. Do not let that late result replace PresetApplied. Reads
        // already in flight are rejected by the epoch advanced at write start;
        // Done refreshes the focused game after all writes have completed.
        if let Some(ticket) = self.begin_preset_read(&exe) {
            let target = exe.clone();
            let location = self
                .games
                .iter()
                .find(|g| g.exe == exe)
                .map(parameter_target)
                .unwrap_or_else(|| core::DeploymentTarget::for_game(std::path::Path::new(&exe)));
            let catalog = self.catalog.clone();
            let game = self.games.iter().find(|g| g.exe == exe).cloned();
            self.channel.job(move |c| {
                let running = core::assert_target_stopped(&location).is_err();
                let values = match game {
                    Some(game) => inspect_game_parameters(
                        &game,
                        &catalog,
                        rtx_fg_manager::presets::inspect_at,
                    ),
                    None => {
                        rtx_fg_manager::presets::inspect_at(&location, &catalog).map(|values| {
                            ParameterSnapshot {
                                values,
                                consistent: true,
                            }
                        })
                    }
                };
                match values {
                    Ok(snapshot) => c.send(Event::PresetRead {
                        profile: core::record(&location.directory)
                            .ok()
                            .flatten()
                            .and_then(|r| {
                                let policy =
                                    catalog.scheme_policies.get(r.scheme_id.as_deref()?)?;
                                Some(
                                    rtx_fg_manager::presets::policy_for_version(
                                        policy,
                                        r.upstream_version
                                            .as_deref()
                                            .or(r.payload_version.as_deref()),
                                    )
                                    .parameter_profile,
                                )
                            }),
                        exe: target,
                        values: snapshot.values,
                        running,
                        ticket,
                        consistent: snapshot.consistent,
                    }),
                    Err(error) => c.send(Event::PresetReadFailed(
                        target,
                        format!(
                            "无法读取当前参数，保留上次成功读取的值：{}：{error}",
                            location.directory.display()
                        ),
                        running,
                        ticket,
                    )),
                }
                Ok(())
            });
        }
        if self.closing || self.evidence.contains_key(&exe) {
            return;
        }
        self.evidence.insert(exe.clone(), None);
        let target = self
            .games
            .iter()
            .find(|g| g.exe == exe)
            .map(parameter_target)
            .unwrap_or_else(|| core::DeploymentTarget::for_game(std::path::Path::new(&exe)));
        self.channel.job(move |c| {
            let evidence = scanner::inspect(&target.game_exe);
            c.send(Event::Evidence(exe, evidence));
            Ok(())
        });
    }
    pub fn proxies(&self) -> Vec<String> {
        self.proxies_for(self.focus.as_deref())
    }
    pub fn proxies_for(&self, exe: Option<&str>) -> Vec<String> {
        let scheme = self.scheme_for(exe);
        let catalog = self
            .catalog
            .for_release(&scheme, self.package_for(exe, &scheme).release());
        let allowed = catalog.proxies(&scheme);
        let limit = catalog.selection_limit(&scheme);
        let pipo_single = scheme == upstream040::PIPO_SCHEME && limit == 1;
        let saved = exe
            .and_then(|e| self.games.iter().find(|g| g.exe == e))
            .and_then(|g| g.extra.get("proxy_choices"))
            .and_then(|v| v.get(&scheme))
            .cloned()
            .or_else(|| {
                exe.and_then(|e| self.deployments.get(e))
                    .and_then(|d| d.common.as_ref())
                    .filter(|d| d.0 == scheme)
                    .map(|d| json!(d.1))
            })
            .unwrap_or_else(|| {
                if matches!(
                    scheme.as_str(),
                    rtx_fg_manager::optiscaler_nr::SCHEME | rtx_fg_manager::mfg_unlock::SCHEME
                ) {
                    json!(["dxgi.dll"])
                } else if scheme == rtx_fg_manager::mfg_unlock::x86::SCHEME {
                    let entry = exe
                        .and_then(|e| self.deployments.get(e))
                        .and_then(|d| d.dxvk_entry);
                    json!(entry.into_iter().collect::<Vec<_>>())
                } else if pipo_single {
                    json!(["version.dll"])
                } else {
                    self.state["proxies"].clone()
                }
            });
        let selected: Vec<String> = saved
            .as_array()
            .map(|v| {
                v.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .filter(|v: &Vec<String>| core::normalize_proxies(v).is_ok())
            .unwrap_or_else(|| vec!["version.dll".into()])
            .into_iter()
            .filter(|p| allowed.contains(p))
            .collect();
        if pipo_single && selected.len() > 1 {
            return upstream040::pipo_single_entry(&selected).to_vec();
        }
        if selected.is_empty() && scheme != rtx_fg_manager::mfg_unlock::x86::SCHEME {
            vec![if allowed.iter().any(|p| p == "version.dll") {
                "version.dll".into()
            } else {
                allowed[0].clone()
            }]
        } else {
            selected.into_iter().take(limit).collect()
        }
    }
    pub fn automatic_updates(&self) -> bool {
        // Preserve explicit opt-outs written by clients with two separate switches.
        self.boolean("auto_update", true) && self.boolean("auto_download", true)
    }
    pub fn set_automatic_updates(&mut self, enabled: bool) {
        if self.read_only || self.closing {
            return;
        }
        self.state["auto_update"] = json!(enabled);
        self.state["auto_download"] = json!(enabled);
        self.save();
        if !enabled && self.background_update {
            self.cancel_update();
        } else if enabled && self.smoke.is_none() {
            self.check_update(true);
        }
    }
    pub fn cancel_update(&mut self) {
        if self.update_installing {
            return;
        }
        self.update_cancel.store(true, Ordering::Relaxed);
        self.update_offer = false;
        self.download_progress.bytes_per_second = 0;
        self.update_status = "已取消".into();
        if self.checking {
            self.checking = false;
            self.update_busy = false;
            self.background_update = false;
        }
    }
    pub fn check_update(&mut self, automatic: bool) {
        if self.update_busy || self.closing || self.read_only {
            return;
        }
        self.update_busy = true;
        self.checking = true;
        self.background_update = automatic;
        self.update_cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.update_cancel.clone();
        self.update_status = "正在检查更新…".into();
        self.log("正在检查更新…");
        self.last_check = Instant::now();
        let source = if self.choice("download_source", "domestic") == "github" {
            "github"
        } else {
            "gitcode"
        }
        .to_owned();
        self.channel.job(move |c| {
            // Serializes cancelled in-flight HTTP work without blocking the UI or exit.
            static CHECK: std::sync::Mutex<()> = std::sync::Mutex::new(());
            let _guard = loop {
                if cancel.load(Ordering::Relaxed) {
                    return Ok(());
                }
                match CHECK.try_lock() {
                    Ok(guard) => break guard,
                    Err(std::sync::TryLockError::Poisoned(e)) => break e.into_inner(),
                    Err(std::sync::TryLockError::WouldBlock) => {
                        std::thread::sleep(std::time::Duration::from_millis(50))
                    }
                }
            };
            let result = updater::check_with_cancel(&source, &cancel);
            c.send(Event::Checked(result, automatic, cancel));
            Ok(())
        });
    }
    pub fn download_update(&mut self) {
        if self.closing || self.read_only || self.update_busy || self.update.is_none() {
            return;
        }
        if self.download.is_some() {
            // Re-open the verified release notes after the user chose Later.
            self.update_offer = true;
            return;
        }
        self.start_download(false);
    }
    fn start_download(&mut self, background: bool) {
        if self.update_busy || self.closing {
            return;
        }
        let Some(m) = self.update.clone() else { return };
        let preference = self.choice("download_source", "domestic");
        self.tasks.start(true, self.text("更新管理器"));
        self.update_offer = false;
        self.background_update = background;
        self.update_status = "正在连接下载服务器…".into();
        self.download_progress = updater::DownloadProgress {
            total: m.bytes,
            source: if preference == "github" {
                "github"
            } else {
                "gitcode"
            }
            .into(),
            ..Default::default()
        };
        self.update_busy = true;
        self.update_cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.update_cancel.clone();
        let data = self.data.clone();
        self.channel.job(move |c| {
            let result = updater::download_with_preference(&m, &data, &preference, &cancel, |p| {
                c.send(Event::DownloadProgress(p))
            });
            match result {
                Ok(p) => c.send(Event::Download(p)),
                Err(_) if cancel.load(Ordering::Relaxed) => {
                    c.send(Event::Log("更新下载已取消".into()))
                }
                Err(e) => c.send(Event::TaskWarning(true, e.to_string())),
            }
            c.send(Event::UpdateDone);
            Ok(())
        });
    }
    pub fn install_update(&mut self) {
        if self.busy
            || self.critical
            || self.hags_writing
            || self.update_busy
            || self.closing
            || self.read_only
            || self.smoke.is_some()
        {
            return;
        }
        if self.first_pending_preset().is_some() {
            self.warning = Some(self.text("请先应用或放弃待修改参数，再重启更新。"));
            return;
        }
        let (Some(path), Some(m)) = (self.download.clone(), self.update.clone()) else {
            return;
        };
        self.update_offer = false;
        self.background_update = false;
        self.update_busy = true;
        self.update_installing = true;
        self.tasks.start(true, self.text("更新管理器"));
        if let Some(t) = &mut self.tasks.update {
            t.stage("正在安装更新，完成后将自动重启…");
        }
        self.update_status = "正在安装更新，完成后将自动重启…".into();
        let data = self.data.clone();
        self.channel.job(move |c| {
            match updater::install(&path, &m, &data) {
                Ok(()) => c.send(Event::Installed),
                Err(e) => {
                    c.send(Event::TaskWarning(true, e.to_string()));
                    c.send(Event::UpdateDone);
                }
            }
            Ok(())
        });
    }
    pub fn rename_manager(&mut self) {
        if self.busy || self.critical || self.update_busy || self.closing || self.read_only {
            return;
        }
        if self.first_pending_preset().is_some() {
            self.warning = Some(self.text("请先应用或放弃待修改参数，再统一文件名。"));
            return;
        }
        self.begin_work("统一文件名");
        self.critical = true;
        self.update_busy = true;
        self.update_installing = true;
        self.progress = "正在准备改名，完成后自动重启…".into();
        let data = self.data.clone();
        self.channel.job(move |c| {
            c.send(Event::RenamePrepared(
                rtx_fg_manager::executable_name::prepare(&data),
            ));
            Ok(())
        });
    }
    fn begin_runtime_catalog_refresh(&mut self) -> Option<u64> {
        if self.closing || self.busy || self.runtime_catalog_load.loading {
            return None;
        }
        self.runtime_catalog_generation += 1;
        self.runtime_catalog_load.loading = true;
        self.runtime_catalog_load.error = None;
        self.runtime_catalog_cancel = Arc::new(AtomicBool::new(false));
        Some(self.runtime_catalog_generation)
    }
    pub fn refresh_runtime_catalog(&mut self) {
        let Some(generation) = self.begin_runtime_catalog_refresh() else {
            return;
        };
        let github = self.choice("download_source", "domestic") == "github";
        let cancel = self.runtime_catalog_cancel.clone();
        self.channel.job(move |c| {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if let Some(catalog) = rtx_fg_manager::runtime_catalog::cached() {
                    c.send(Event::RuntimeCatalogCached(generation, catalog));
                }
                rtx_fg_manager::runtime_catalog::refresh(github, &cancel)
            }))
            .unwrap_or_else(|_| Err(anyhow::anyhow!("版本清单任务异常，请重试")));
            c.send(Event::RuntimeCatalog(generation, result));
            Ok(())
        });
    }
    fn apply_pending_catalog(&mut self) {
        if self.closing {
            self.pending_catalog = None;
            self.pending_runtime_catalog = None;
            return;
        }
        if self.busy {
            return;
        }
        if let Some((catalog, online)) = self.pending_runtime_catalog.take() {
            match rtx_fg_manager::runtime_catalog::activate(catalog) {
                Ok(()) => {
                    self.runtime_catalog_load.usable = true;
                    if online {
                        self.runtime_catalog_load.online = true;
                        self.runtime_catalog_load.error = None;
                    }
                }
                Err(e) => {
                    self.log(&format!("运行库清单未应用：{e}"));
                    self.runtime_catalog_load.error = Some(format!("{e:#}"));
                }
            }
            self.runtime_catalog_load.pending = false;
        }
        if let Some(mut catalog) = self.pending_catalog.take() {
            catalog.retain_bundled_versions();
            for (scheme, reason) in &catalog.skipped_schemes {
                self.log(&format!("{scheme}：{reason}"));
            }
            self.catalog = catalog;
            // The old worker parsed its snapshot using the prior catalog.
            self.preset_reads.clear();
            self.migrate_presets();
            if let Some(exe) = self.focus.clone() {
                self.inspect(exe);
            }
        }
    }

    pub fn events(&mut self) -> bool {
        let mut changed = false;
        let mut save_presets = false;
        while let Some(result) = self.store.as_ref().and_then(preferences::Store::try_result) {
            if result.revision < self.save_revision {
                continue;
            }
            changed = true;
            match result.result {
                Ok(()) => self.save_error = None,
                Err(e) => {
                    self.log(&format!("设置未保存：{e}"));
                    self.save_error = Some(e);
                }
            }
            if let Some(message) = result.backup_warning {
                self.log(&message);
            }
        }
        for _ in 0..128 {
            let Ok(e) = self.rx.try_recv() else { break };
            changed = true;
            match e {
                Event::GameNamesCached(catalog) => {
                    if !self.closing && catalog.newer_than(&self.game_names) {
                        self.game_names = Arc::new(catalog);
                        self.library_revision += 1;
                        self.identify_game_names();
                    }
                }
                Event::GameIdentities(generation, rows) => {
                    if self.closing || generation != self.names_generation {
                        continue;
                    }
                    let mut changed = false;
                    for (exe, root, identity) in rows {
                        if let Some(g) = self
                            .games
                            .iter_mut()
                            .find(|g| g.exe == exe && g.root == root)
                            && g.extra.get("name_identity") != Some(&identity)
                        {
                            // Never copy a worker's old manual name or presets.
                            g.extra.insert("name_identity".into(), identity);
                            changed = true;
                        }
                    }
                    if changed {
                        self.library_revision += 1;
                        self.save();
                    }
                }
                Event::GameNames(result, checked) => {
                    self.names_busy = false;
                    if self.closing {
                        continue;
                    }
                    match result {
                        Ok(catalog) => {
                            let updated = catalog.newer_than(&self.game_names);
                            if updated {
                                self.game_names = Arc::new(catalog);
                                self.library_revision += 1;
                                self.identify_game_names();
                            }
                            self.names_status = if updated {
                                "名称库已更新"
                            } else if checked {
                                "名称库已是最新版本"
                            } else {
                                "每天自动检查，可手动更新。"
                            }
                            .into();
                        }
                        Err(e) => {
                            self.names_status = "名称库更新暂不可用，继续使用离线名称库。".into();
                            self.log(&format!("Game names retained: {e}"));
                        }
                    }
                }
                Event::Scan(r) => {
                    self.notice = Some(format!(
                        "{}：{} {}",
                        self.text(if r.cancelled {
                            "扫描已停止"
                        } else {
                            "扫描完成"
                        }),
                        r.rows.len(),
                        self.text("个游戏")
                    ));
                    self.log(&format!(
                        "扫描结束：{} 个目录，{} 个候选。",
                        r.directories, r.candidates
                    ));
                    if r.skipped > 0 {
                        self.log(&format!(
                            "跳过 {0} 项；可在日志查看原因并手动添加游戏。",
                            r.skipped
                        ));
                        for detail in &r.skipped_details {
                            self.log(&format!("{}：{}", self.text(&detail.reason), detail.path));
                        }
                    }
                    self.log(&format!(
                        "{:.2} s{}",
                        r.seconds,
                        if r.cancelled { " · 已取消" } else { "" }
                    ));
                    if r.cancelled {
                        self.merge(r.rows)
                    } else {
                        self.merge_scan(r.rows)
                    }
                }
                Event::InstallOptionsPrepared(_)
                    if self.closing || self.cancel.load(Ordering::Relaxed) => {}
                Event::InstallOptionsPrepared(result) => match result {
                    Ok(plan) if plan.fingerprint == self.patch_options_fingerprint(&plan.paths) => {
                        if plan.choices.is_empty()
                            && plan.dlssg_options.is_empty()
                            && plan.opti_options.is_empty()
                        {
                            self.resume_install = Some(plan.paths);
                        } else {
                            self.patch_install_plan = Some(plan);
                            self.confirm = Some("patch_options".into());
                        }
                    }
                    Ok(_) => self.warning = Some("游戏或配置已变化，请重新发起操作。".into()),
                    Err(e) => {
                        let message = format!("{e:#}");
                        if let Some(task) = &mut self.tasks.work {
                            task.fail(message.clone());
                        }
                        self.warning = Some(message);
                    }
                },
                Event::ScanProgress(p) => {
                    if self.busy && !self.closing {
                        self.scan_progress = Some(p);
                    }
                }
                Event::Progress(p) => {
                    if let Some(task) = &mut self.tasks.work {
                        task.stage(p.clone());
                    }
                    self.progress = p;
                }
                Event::PayloadProgress(p) => {
                    if let Some(task) = &mut self.tasks.work {
                        task.download(
                            format!("{}  {}/{}", p.proxy, p.package_index, p.package_count),
                            p.transfer.clone(),
                        );
                    }
                    if !p.transfer.detail.is_empty()
                        && self
                            .payload_progress
                            .as_ref()
                            .is_none_or(|old| old.transfer.detail != p.transfer.detail)
                    {
                        self.log(&p.transfer.detail);
                    }
                    self.payload_progress = Some(p);
                }
                Event::PatchResult(success) => {
                    if let Some(s) = &mut self.patch_summary {
                        if success {
                            s.succeeded += 1;
                        } else {
                            s.failed += 1;
                        }
                    }
                }
                Event::CustomFolder(exe, folder) => {
                    if let Some(game) = self
                        .games
                        .iter_mut()
                        .find(|g| g.exe.eq_ignore_ascii_case(&exe))
                    {
                        game.deployment_dir = folder;
                    } else {
                        self.games.push(Game {
                            exe: exe.clone(),
                            deployment_dir: folder,
                            root: scanner::game_root(std::path::Path::new(&exe))
                                .display()
                                .to_string(),
                            ..Default::default()
                        });
                    }
                    self.library_revision += 1;
                    self.status_epoch += 1;
                    self.focus = Some(exe.clone());
                    self.deployments.remove(&exe);
                    self.preset_reads.remove(&exe);
                    self.disk_presets.retain(|(e, _), _| e != &exe);
                    if let Ok(mut cache) = self.display_cache.lock() {
                        cache.remove(&exe);
                    }
                    self.save();
                    self.log("已设置自定义部署目录；请确认加载方式后安装补丁。");
                    self.refresh();
                }
                Event::Games(g) => self.merge(g),
                Event::Statuses(epoch, s) => {
                    if epoch == self.status_epoch {
                        self.statuses.extend(
                            s.into_iter()
                                .filter(|(p, _)| self.games.iter().any(|g| &g.exe == p)),
                        );
                    }
                }
                Event::RefreshDone => {
                    self.refresh_busy = false;
                    if self.refresh_pending {
                        self.refresh_pending = false;
                        self.refresh();
                    }
                }
                Event::Status(exe, status) => {
                    if let Ok(mut m) = self.display_cache.lock() {
                        m.remove(&exe);
                    }
                    self.statuses.insert(exe, status);
                }
                Event::Evidence(exe, evidence) => {
                    if self.games.iter().any(|g| g.exe == exe) {
                        self.evidence.insert(exe, Some(evidence));
                    }
                }
                Event::PresetRead {
                    exe,
                    values,
                    profile,
                    running,
                    ticket,
                    consistent,
                } => {
                    if !self.finish_preset_read(&exe, ticket) {
                        continue;
                    }
                    if running {
                        self.running_games.insert(exe.clone());
                    } else {
                        self.running_games.remove(&exe);
                    }
                    self.disk_presets.retain(|(game, _), _| game != &exe);
                    self.disk_profiles.retain(|(game, _), _| game != &exe);
                    if let Some((scheme, mut values)) = values {
                        // Older releases persisted every install selection. Once
                        // an ASI is installed the game's saved language wins
                        // unless a new selection is waiting to be applied.
                        if scheme == rtx_fg_manager::rtxmfg_upgrade::SCHEME
                            && values.contains_key(rtx_fg_manager::rtxmfg::asi::LANGUAGE)
                            && let Some(game) = self.games.iter_mut().find(|g| g.exe == exe)
                            && game.extra.get("mfg_language_pending") != Some(&Value::Bool(true))
                            && game.extra.remove("mfg_menu_language").is_some()
                        {
                            self.save();
                        }
                        if let Some(profile) = profile {
                            self.disk_profiles
                                .insert((exe.clone(), scheme.clone()), (ticket.epoch, profile));
                        }
                        if self.catalog.scheme_policies.contains_key(&scheme) {
                            let policy = self.parameter_policy(&exe, &scheme);
                            let policy = &policy;
                            let context = rtx_fg_manager::presets::Context::new(
                                &scheme,
                                policy,
                                std::path::Path::new(&exe),
                            );
                            if context.normalize(&mut values) && context.delta && !context.delta_six
                            {
                                let game = self.games.iter_mut().find(|g| g.exe == exe).unwrap();
                                if game.extra.get("delta_clamp_notified") != Some(&json!(true)) {
                                    game.extra
                                        .insert("delta_clamp_notified".into(), json!(true));
                                    self.log("所选旧版最高支持 4X，已将倍率调整为 4X。");
                                    self.save();
                                }
                            }
                        }
                        self.disk_presets
                            .insert((exe.clone(), scheme.clone()), values.clone());
                        if self.catalog.scheme_policies.contains_key(&scheme) {
                            let policy = self.parameter_policy(&exe, &scheme);
                            let policy = &policy;
                            let mut baseline = rtx_fg_manager::presets::defaults(
                                &policy.parameter_profile,
                                &policy.defaults,
                            );
                            baseline.extend(values);
                            rtx_fg_manager::presets::Context::new(
                                &scheme,
                                policy,
                                std::path::Path::new(&exe),
                            )
                            .normalize(&mut baseline);
                            // A game menu or an earlier successful apply may
                            // already match the draft. No difference, no prompt.
                            if consistent && self.preset_values_for(&exe, &scheme) == baseline {
                                self.discard_presets(Some((&exe, &scheme)));
                            }
                        }
                    }
                }
                Event::PresetReadFailed(exe, error, running, ticket) => {
                    if self.finish_preset_read(&exe, ticket) {
                        if running {
                            self.running_games.insert(exe);
                        } else {
                            self.running_games.remove(&exe);
                        }
                        self.log(&error);
                        self.warning = Some(error);
                    }
                }
                Event::PresetApplied(exe, scheme, values) => {
                    self.preset_baselines.remove(&(exe.clone(), scheme.clone()));
                    self.disk_presets
                        .insert((exe.clone(), scheme.clone()), values.clone());
                    if let Some(game) = self.games.iter_mut().find(|g| g.exe == exe) {
                        if scheme == rtx_fg_manager::rtxmfg_upgrade::SCHEME
                            && let Some(actual) = values.get(rtx_fg_manager::rtxmfg::asi::LANGUAGE)
                            && game
                                .mfg_menu_language()
                                .is_some_and(|wanted| wanted == "region" || wanted == actual)
                        {
                            game.extra.remove("mfg_menu_language");
                            game.extra.remove("mfg_language_pending");
                        }
                        let saved = game
                            .extra
                            .entry("preset_options_v2")
                            .or_insert_with(|| json!({}));
                        if !saved.is_object() {
                            *saved = json!({});
                        }
                        saved[&scheme] = json!(values);
                        let dirty = game
                            .extra
                            .entry("preset_dirty")
                            .or_insert_with(|| json!({}));
                        if !dirty.is_object() {
                            *dirty = json!({});
                        }
                        dirty[&scheme] = json!(false);
                        if let Some(keys) = game
                            .extra
                            .get_mut("preset_dirty_keys")
                            .and_then(Value::as_object_mut)
                        {
                            keys.remove(&scheme);
                        }
                        self.save();
                    }
                }
                Event::Icons(rows) => {
                    for (exe, image) in rows {
                        if let Some(mut image) = image {
                            // GPUI uploads image bytes as BGRA.
                            for pixel in image.pixels_mut() {
                                pixel.0.swap(0, 2);
                            }
                            self.icons.insert(
                                exe,
                                Some(Arc::new(gpui::RenderImage::new(vec![image::Frame::new(
                                    image,
                                )]))),
                            );
                        }
                    }
                }
                Event::Gpu(g) => {
                    self.gpu = g
                        .iter()
                        .map(|(n, sm)| format!("{n} | SM{sm}"))
                        .collect::<Vec<_>>()
                        .join(" / ");
                    if self.state.get("backend_schema").is_none()
                        && let Some((_, sm)) = g.first()
                    {
                        self.state["backend"] =
                            json!(if *sm == 75 { "native20" } else { "native30" });
                        self.state["backend_schema"] = json!(1);
                        if self.state.get("cloud_series").is_none() {
                            self.state["cloud_series"] = json!(if *sm == 75 {
                                0
                            } else if *sm == 89 {
                                2
                            } else {
                                1
                            });
                        }
                        self.save();
                    }
                }
                Event::Hags(result) => {
                    self.hags_busy = false;
                    self.hags_writing = false;
                    self.hags_checked = Instant::now();
                    match result {
                        Ok(state) => {
                            self.hags = Some(state);
                            self.hags_error = None;
                        }
                        Err(error) => {
                            self.hags_error = Some(format!("{error:#}"));
                        }
                    }
                }
                Event::Devices(d) => {
                    self.device_index = self
                        .devices
                        .get(self.device_index)
                        .and_then(|selected| {
                            d.iter().position(|next| {
                                next.instance.eq_ignore_ascii_case(&selected.instance)
                            })
                        })
                        .unwrap_or_default();
                    self.devices = d;
                }
                Event::Log(s) => self.log(&s),
                Event::Notice(s) => {
                    self.log(&s);
                    self.notice = Some(s);
                }
                Event::Warning(s) => {
                    self.log(&s);
                    self.warning = Some(s)
                }
                Event::TaskWarning(update, s) => {
                    let task = if update {
                        &mut self.tasks.update
                    } else {
                        &mut self.tasks.work
                    };
                    if let Some(t) = task {
                        t.fail(s.clone());
                    }
                    self.log(&s);
                    self.warning = Some(s)
                }
                Event::TaskCancelled(update) => {
                    let token = if update {
                        &self.update_cancel
                    } else {
                        &self.cancel
                    };
                    token.store(true, Ordering::Relaxed);
                }
                Event::Catalog(catalog) => {
                    // Keep the newest successful refresh while the active operation
                    // continues with its own catalog/payload snapshot.
                    self.pending_catalog = Some(catalog);
                    self.apply_pending_catalog();
                }
                Event::RuntimeCatalogCached(generation, catalog) => {
                    if self.closing || generation != self.runtime_catalog_generation {
                        continue;
                    }
                    self.pending_runtime_catalog = Some((catalog, false));
                    self.apply_pending_catalog();
                }
                Event::RuntimeCatalog(generation, result) => {
                    if self.closing || generation != self.runtime_catalog_generation {
                        continue;
                    }
                    self.runtime_catalog_load.loading = false;
                    match result {
                        Ok(catalog) => {
                            self.runtime_catalog_load.pending = true;
                            self.pending_runtime_catalog = Some((catalog, true));
                            self.apply_pending_catalog();
                        }
                        Err(e) => {
                            self.log(&format!("运行库清单更新失败，继续使用已验证版本：{e:#}"));
                            self.runtime_catalog_load.error = Some(format!("{e:#}"));
                        }
                    }
                }
                Event::Deployments(epoch, exe, snapshot) => {
                    if epoch == self.status_epoch && self.games.iter().any(|g| g.exe == exe) {
                        let uninstalled = snapshot.status == "未部署" && snapshot.installed == 0;
                        self.deployments.insert(exe.clone(), *snapshot);
                        if uninstalled && self.reset_uninstalled_presets(&exe) {
                            self.pending_preset_save = true;
                        }
                    }
                }
                Event::Uninstalled(epoch, exe) => {
                    if epoch == self.status_epoch && self.games.iter().any(|g| g.exe == exe) {
                        save_presets |= self.forget_uninstalled_presets(&exe);
                    }
                }
                Event::CleanupPreview(epoch, fingerprint, plans) => {
                    if epoch == self.status_epoch && fingerprint == self.cleanup_fingerprint() {
                        self.pending_cleanup = Some((epoch, fingerprint, plans));
                        self.confirm = Some("delete_cleanup".into());
                    } else {
                        self.warning = Some("游戏或配置已变化，请重新发起操作。".into());
                    }
                }
                Event::Blocked(blocked) => {
                    if blocked.request.epoch == self.status_epoch {
                        self.blocked = Some(blocked);
                        self.patch_summary = None;
                        self.confirm = Some("end_processes".into());
                    }
                }
                Event::RetryReady(request) => self.retry_operation(request),
                Event::Done => {
                    self.scan_progress = None;
                    if let Some(task) = &mut self.tasks.work {
                        let was_active = task.active;
                        if self.blocked.is_some() {
                            task.fail("文件被占用，请处理列出的进程后重试。".into());
                        }
                        task.finish(self.cancel.load(Ordering::Relaxed));
                        if was_active
                            && self.notice.is_none()
                            && self.warning.is_none()
                            && task.error.is_none()
                            && self.resume_install.is_none()
                            && self.patch_install_plan.is_none()
                            && self.blocked.is_none()
                        {
                            if self.cancel.load(Ordering::Relaxed) {
                                self.information = Some("操作已取消".into());
                            } else {
                                self.notice =
                                    Some(format!("{}：{}", task.title, self.tr.t(&task.stage)));
                            }
                        }
                    }
                    self.busy = false;
                    self.critical = false;
                    self.progress.clear();
                    self.payload_progress = None;
                    if let Some(s) = self.patch_summary.take() {
                        self.log(&format!(
                            "操作完成：成功 {0}，失败 {1}，未处理 {2}。",
                            s.succeeded,
                            s.failed,
                            s.total.saturating_sub(s.succeeded + s.failed)
                        ));
                    }
                    self.apply_pending_catalog();
                    self.refresh();
                    if let Some(paths) = self.resume_install.take()
                        && !self.closing
                        && !self.cancel.load(Ordering::Relaxed)
                    {
                        self.perform(false, paths);
                    }
                }
                Event::Checked(result, automatic, token) => {
                    if !Arc::ptr_eq(&token, &self.update_cancel)
                        || token.load(Ordering::Relaxed)
                        || self.closing
                    {
                        continue;
                    }
                    self.checking = false;
                    self.update_busy = false;
                    self.background_update = false;
                    match result {
                        Ok(m) => {
                            self.update_status = if m.is_some() {
                                "发现新版本"
                            } else {
                                "当前已是最新版本"
                            }
                            .into();
                            self.log(&self.update_status.clone());
                            if !automatic && m.is_none() {
                                self.notice = Some(self.update_status.clone());
                            }
                            let same = self
                                .update
                                .as_ref()
                                .zip(m.as_ref())
                                .is_some_and(|(a, b)| a.same_file(b));
                            self.update = m;
                            self.update_offer = self.update.is_some() && (!same || !automatic);
                            if !same {
                                self.download = None;
                                self.download_progress = Default::default();
                            }
                            if self.update.is_some()
                                && self.download.is_none()
                                && self.automatic_updates()
                            {
                                self.start_download(automatic);
                            } else if self.download.is_some() {
                                self.update_status = "更新已就绪".into();
                            }
                        }
                        Err(e) => {
                            self.update_status = e.to_string();
                            self.log(&self.update_status.clone());
                            if !automatic {
                                self.warning = Some(self.update_status.clone());
                            }
                        }
                    }
                }
                Event::Download(p) => {
                    if self.closing || self.update_cancel.load(Ordering::Relaxed) {
                        continue;
                    }
                    self.download = Some(p);
                    let verified = if cfg!(target_os = "linux") {
                        "更新下载完成，已校验文件"
                    } else {
                        "更新下载完成，已验证签名"
                    };
                    self.update_status = verified.into();
                    self.log(verified);
                    // The transfer has verified the candidate. A download never
                    // authorizes a restart, even if started from a manual check.
                    self.update_offer = self.update.is_some();
                }
                Event::DownloadProgress(p) => {
                    if let Some(t) = &mut self.tasks.update {
                        let file =
                            self.update
                                .as_ref()
                                .map(|m| m.file.clone())
                                .unwrap_or_else(|| {
                                    if cfg!(target_os = "linux") {
                                        "RTXManager.AppImage"
                                    } else {
                                        "RTXManager.exe"
                                    }
                                    .into()
                                });
                        t.download(file, p.clone());
                    }
                    if !self.update_cancel.load(Ordering::Relaxed) {
                        self.update_status = p.label().into();
                        self.download_progress = p;
                    }
                }
                Event::UpdateDone => {
                    if let Some(t) = &mut self.tasks.update {
                        t.finish(self.update_cancel.load(Ordering::Relaxed));
                        if t.error.is_none()
                            && !self.update_installing
                            && self.update_cancel.load(Ordering::Relaxed)
                        {
                            self.information = Some("更新下载已取消".into());
                        }
                    }
                    let failed_install = self.update_installing;
                    self.background_update = false;
                    self.update_busy = false;
                    self.update_installing = false;
                    if (failed_install || self.download.is_none())
                        && !self.update_cancel.load(Ordering::Relaxed)
                    {
                        self.update_status = "下载或安装未完成，请查看操作日志".into();
                    }
                }
                Event::Installed => {
                    if let Some(t) = &mut self.tasks.update {
                        t.finish(false);
                    }
                    self.update_busy = false;
                    self.update_installing = false;
                    self.closing = true;
                    self.pending_catalog = None;
                }
                Event::ResetStartup(result, backup) => {
                    self.reset_backup = backup;
                    if let Err(error) = result {
                        self.warning = Some(format!("{error:#}"));
                    }
                }
                Event::RenamePrepared(result) | Event::ResetPrepared(result) => {
                    if let Some(t) = &mut self.tasks.work {
                        if let Err(error) = &result {
                            t.fail(error.to_string());
                        }
                        t.finish(false);
                    }
                    self.busy = false;
                    self.critical = false;
                    self.update_busy = false;
                    self.update_installing = false;
                    self.progress.clear();
                    match result {
                        Ok(()) => self.close(),
                        Err(error) => {
                            self.warning = Some(format!("{error:#}"));
                            self.refresh();
                        }
                    }
                }
                Event::SmokeWritten => self.close(),
                Event::Saved(result) => match result {
                    Ok(()) => self.saved = true,
                    Err(e) => {
                        self.closing = false;
                        self.warning = Some(e.to_string());
                        self.read_only = true;
                    }
                },
            }
        }
        // A refresh can span many frames. Coalesce automatic cleanup across
        // the entire scan, but never delay an explicit uninstall.
        if save_presets || (self.pending_preset_save && (!self.refresh_busy || self.closing)) {
            self.save();
        }
        changed
    }

    pub fn can_set_hags(&self) -> bool {
        !self.hags_busy
            && !self.read_only
            && !self.closing
            && self.hags_error.is_none()
            && self.hags.as_ref().and_then(hags::State::selected).is_some()
    }
    pub fn refresh_hags(&mut self) {
        if self.hags_busy || self.closing {
            return;
        }
        self.hags_busy = true;
        let cancel = self.hags_cancel.clone();
        self.channel.job(move |c| {
            c.send(Event::Hags(hags::detect(&cancel)));
            Ok(())
        });
    }
    pub fn poll_hags(&mut self) {
        if self.smoke.is_none() && self.hags_checked.elapsed() >= Duration::from_secs(30) {
            self.refresh_hags();
        }
    }
    pub fn set_hags(&mut self, enabled: bool) {
        if !self.can_set_hags()
            || self.hags.as_ref().and_then(hags::State::selected) == Some(enabled)
        {
            return;
        }
        self.hags_busy = true;
        self.hags_writing = true;
        let cancel = self.hags_cancel.clone();
        self.channel.job(move |c| {
            c.send(Event::Hags(hags::configure(enabled, &cancel)));
            Ok(())
        });
    }
    pub fn language(&mut self, code: &str) {
        self.state["language"] = json!(code);
        self.tr = i18n::Translator::new(code);
        self.library_revision += 1;
        self.save();
    }
    pub fn close(&mut self) {
        if self.pending_preset_save {
            self.save();
        }
        self.closing = true;
        self.pending_catalog = None;
        self.update_offer = false;
        self.cancel.store(true, Ordering::Relaxed);
        self.update_cancel.store(true, Ordering::Relaxed);
        self.hags_cancel.store(true, Ordering::Relaxed);
        self.names_cancel.store(true, Ordering::Relaxed);
        self.runtime_catalog_cancel.store(true, Ordering::Relaxed);
        self.runtime_catalog_generation += 1;
        self.runtime_catalog_load.loading = false;
        self.runtime_catalog_load.pending = false;
        self.pending_runtime_catalog = None;
    }
    pub fn close_status(&self) -> &'static str {
        if self.critical {
            "正在结束文件操作，请稍候…"
        } else if self.hags_writing {
            "正在保存 GPU 调度设置…"
        } else if self.update_installing {
            "正在完成管理器更新…"
        } else {
            "正在保存设置…"
        }
    }
    pub fn tick_close(&mut self) {
        if self.closing
            && !self.saved
            && !self.critical
            && !self.hags_writing
            // A cancelled update download touches its private cache only and
            // its HTTP requests stop with this process. Never wait for a network callback
            // (or signature service) to allow the application to close.
            && !self.update_installing
        {
            if let Some(store) = self.store.take() {
                self.channel.job(move |c| {
                    let result =
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| store.finish()))
                            .unwrap_or_else(|_| Err(anyhow::anyhow!("设置保存线程异常")));
                    c.send(Event::Saved(result));
                    Ok(())
                });
            } else if self.read_only {
                self.saved = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn upstream_scheme_label_tracks_the_catalog_version() {
        let (_dir, c) = controller();
        let mut package = c
            .catalog
            .selected(rtx_fg_manager::upstream040::SCHEME)
            .clone();
        package.version = "0.4.2".into();
        package.upstream_version = Some("0.4.2-rc.1".into());
        assert_eq!(c.cloud_label(&package), "Dlssg_for_sm86 · 0.4.2-rc.1");
        package.upstream_version = None;
        assert_eq!(c.cloud_label(&package), "Dlssg_for_sm86 · 0.4.2");
    }
    fn runtime_catalog_fixture() -> rtx_fg_manager::runtime_catalog::Catalog {
        serde_json::from_str(include_str!("../../cloud/runtime-catalog.json")).unwrap()
    }
    #[test]
    fn runtime_catalog_failure_is_visible_and_refresh_can_retry_without_duplicates() {
        let (_dir, mut c) = controller();
        let first = c.begin_runtime_catalog_refresh().unwrap();
        assert!(c.runtime_catalog_load.loading());
        assert_eq!(c.begin_runtime_catalog_refresh(), None);
        assert_eq!(c.runtime_catalog_load.message(), "正在加载版本清单…");
        c.channel.send(Event::RuntimeCatalog(
            first,
            Err(anyhow::anyhow!("offline")),
        ));
        c.events();
        assert!(!c.runtime_catalog_load.loading());
        assert!(c.runtime_catalog_load.failed());
        assert!(c.runtime_catalog_load.message().contains("内置版本"));
        assert!(
            c.runtime_catalog_load
                .single_version_hint("sr")
                .contains("重试")
        );
        assert_eq!(
            c.runtime_catalog_load.single_version_hint("xemfg"),
            "此组件当前仅提供一个版本"
        );
        let retry = c.begin_runtime_catalog_refresh().unwrap();
        assert!(retry > first);
        assert!(!c.runtime_catalog_load.failed());
        c.channel.send(Event::RuntimeCatalog(
            first,
            Err(anyhow::anyhow!("stale failure")),
        ));
        c.events();
        assert!(c.runtime_catalog_load.loading());
        assert!(!c.runtime_catalog_load.failed());
        c.channel
            .send(Event::RuntimeCatalog(retry, Ok(runtime_catalog_fixture())));
        c.events();
        assert!(!c.runtime_catalog_load.loading());
        assert!(!c.runtime_catalog_load.failed());
        assert_eq!(c.runtime_catalog_load.message(), "版本清单已更新");
        assert!(rtx_fg_manager::runtime_files::versions("sr").contains(&"310.9.1".into()));
    }
    #[test]
    fn runtime_catalog_refresh_keeps_cached_versions_and_defers_during_installation() {
        let (_dir, mut c) = controller();
        let generation = c.begin_runtime_catalog_refresh().unwrap();
        c.channel.send(Event::RuntimeCatalogCached(
            generation,
            runtime_catalog_fixture(),
        ));
        c.events();
        assert!(c.runtime_catalog_load.usable);
        assert!(c.runtime_catalog_load.loading());
        assert!(
            c.runtime_catalog_load
                .message()
                .contains("现有版本仍可使用")
        );
        let versions = rtx_fg_manager::runtime_files::versions("sr");
        c.channel.send(Event::RuntimeCatalog(
            generation,
            Err(anyhow::anyhow!("offline")),
        ));
        c.events();
        assert!(c.runtime_catalog_load.message().contains("缓存版本"));
        assert_eq!(versions, rtx_fg_manager::runtime_files::versions("sr"));
        let retry = c.begin_runtime_catalog_refresh().unwrap();
        c.busy = true;
        c.channel
            .send(Event::RuntimeCatalog(retry, Ok(runtime_catalog_fixture())));
        c.events();
        assert!(c.pending_runtime_catalog.is_some());
        assert!(c.runtime_catalog_load.message().contains("当前操作完成后"));
        assert!(c.begin_runtime_catalog_refresh().is_none());
        c.channel.send(Event::Done);
        c.events();
        assert!(c.pending_runtime_catalog.is_none());
        assert_eq!(c.runtime_catalog_load.message(), "版本清单已更新");
    }
    #[test]
    fn runtime_catalog_closing_cancels_metadata_only_and_ignores_late_results() {
        let (_dir, mut c) = controller();
        let generation = c.begin_runtime_catalog_refresh().unwrap();
        c.cancel.store(true, Ordering::Relaxed);
        assert!(!c.runtime_catalog_cancel.load(Ordering::Relaxed));
        c.close();
        assert!(c.runtime_catalog_cancel.load(Ordering::Relaxed));
        assert!(!c.runtime_catalog_load.loading());
        c.channel.send(Event::RuntimeCatalogCached(
            generation,
            runtime_catalog_fixture(),
        ));
        c.channel.send(Event::RuntimeCatalog(
            generation,
            Ok(runtime_catalog_fixture()),
        ));
        c.events();
        assert!(c.pending_runtime_catalog.is_none());
        assert!(!c.runtime_catalog_load.online);
        assert!(c.begin_runtime_catalog_refresh().is_none());
        // If saving preferences prevents closing, a new request must not revive
        // the cancelled request or leave the refresh button stuck.
        let cancelled = c.runtime_catalog_cancel.clone();
        c.closing = false;
        assert!(c.begin_runtime_catalog_refresh().is_some());
        assert!(cancelled.load(Ordering::Relaxed));
        assert!(!c.runtime_catalog_cancel.load(Ordering::Relaxed));
    }
    #[test]
    fn initial_gpu_probe_seeds_preferences_only_once() {
        let (_dir, mut c) = controller();
        c.channel.send(Event::Gpu(vec![("RTX 3060".into(), 86)]));
        c.events();
        assert_eq!(c.state["backend"], "native30");
        assert_eq!(c.state["cloud_series"], 1);
        let initialized = c.state.clone();
        c.channel.send(Event::Gpu(vec![("RTX 2060".into(), 75)]));
        c.events();
        assert_eq!(c.state, initialized);
    }

    #[test]
    fn hags_results_are_independent_of_game_preferences_and_failures_are_visible() {
        let (_dir, mut c) = controller();
        let state = c.state.clone();
        let running = hags::Adapter {
            supported: Some(true),
            enabled: Some(false),
            ..Default::default()
        };
        c.channel.send(Event::Hags(Ok(hags::classify(
            vec![running.clone()],
            Some(2),
            26100,
        ))));
        c.events();
        assert!(c.can_set_hags());
        assert_eq!(c.hags.as_ref().unwrap().selected(), Some(true));
        assert!(c.hags.as_ref().unwrap().needs_restart());
        c.hags_busy = true;
        c.hags_writing = true;
        c.set_hags(false); // Duplicate requests while busy must not spawn a real writer.
        c.channel
            .send(Event::Hags(Err(anyhow::anyhow!("access denied"))));
        c.events();
        assert!(!c.hags_busy && !c.hags_writing);
        assert!(!c.can_set_hags());
        assert!(c.hags_error.is_some());
        assert_eq!(c.hags.as_ref().unwrap().selected(), Some(true));
        c.channel.send(Event::Hags(Ok(hags::classify(
            vec![running],
            Some(1),
            26100,
        ))));
        c.events();
        assert!(!c.hags.as_ref().unwrap().needs_restart());
        assert!(c.hags_error.is_none());
        assert_eq!(c.state, state);
        c.read_only = true;
        assert!(!c.can_set_hags());
        c.close();
        assert!(c.hags_cancel.load(Ordering::Relaxed));
        assert!(!c.can_set_hags());
    }
    #[test]
    fn nr_changes_invalidate_display_cache_without_hashing_runtime() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let exe = dir.path().join("game.exe");
        std::fs::write(&exe, b"fixture")?;
        let target = core::DeploymentTarget::for_game(&exe);
        let before = display_stamp(&target)?;
        std::fs::write(dir.path().join("nvngx_dlssnr.dll"), b"runtime fixture")?;
        let installed = display_stamp(&target)?;
        assert_ne!(before, installed);
        std::fs::create_dir(dir.path().join(".rtx-fg-nr"))?;
        std::fs::write(dir.path().join(".rtx-fg-nr/ownership.json"), b"{}")?;
        assert_ne!(installed, display_stamp(&target)?);
        std::fs::remove_file(dir.path().join("nvngx_dlssnr.dll"))?;
        assert_ne!(installed, display_stamp(&target)?);
        Ok(())
    }

    #[test]
    fn grouped_encore_settings_read_rendering_directory_and_failed_read_preserves_last_values() {
        use rtx_fg_manager::encore;
        let (dir, mut c) = controller();
        let render_dir = dir.path().join("Rendering/Binaries");
        std::fs::create_dir_all(&render_dir).unwrap();
        let game = Game {
            exe: dir.path().join("Launcher.exe").display().to_string(),
            targets: vec![render_dir.join("Game.exe").display().to_string()],
            ..Default::default()
        };
        std::fs::write(render_dir.join(encore::CONFIG), encore::DEFAULT_CONFIG).unwrap();
        assert_eq!(parameter_target(&game).directory, render_dir);
        assert_eq!(
            read_json_preset_values(&parameter_target(&game), encore::PROFILE).unwrap(),
            encore::read(encore::DEFAULT_CONFIG).unwrap()
        );
        let exe = game.exe.clone();
        c.games = vec![game];
        let values = encore::defaults();
        c.disk_presets
            .insert((exe.clone(), encore::SCHEME.into()), values.clone());
        let ticket = c.begin_preset_read(&exe).unwrap();
        c.channel.send(Event::PresetReadFailed(
            exe.clone(),
            "broken config".into(),
            false,
            ticket,
        ));
        c.events();
        assert_eq!(c.warning.as_deref(), Some("broken config"));
        assert_eq!(
            c.disk_presets[&(exe.clone(), encore::SCHEME.into())],
            values
        );
        assert!(!c.preset_read_pending(&exe));
        c.warning = None;
        c.channel.send(Event::PresetReadFailed(
            exe,
            "stale failure".into(),
            false,
            ticket,
        ));
        c.events();
        assert!(c.warning.is_none());
        c.close();
        c.tick_close();
    }
    #[test]
    fn partial_multi_folder_parameter_apply_keeps_pending_edits_for_retry() {
        use rtx_fg_manager::encore;
        let (_dir, mut c) = controller();
        let exe = "Multi.exe";
        let scheme = encore::SCHEME;
        c.state["cloud_scheme"] = json!(scheme);
        c.games = vec![Game {
            exe: exe.into(),
            targets: vec!["A/Game.exe".into(), "B/Game.exe".into()],
            ..Default::default()
        }];
        let disk = encore::defaults();
        c.disk_presets
            .insert((exe.into(), scheme.into()), disk.clone());
        c.set_game_option(exe, "tf_mode", "4");
        assert!(c.preset_dirty(exe));
        let mut first_directory = disk;
        first_directory.insert("tf_mode".into(), "4".into());
        // The first directory succeeded, but the second could not be written.
        let ticket = c.begin_preset_read(exe).unwrap();
        c.channel.send(Event::PresetRead {
            profile: None,
            exe: exe.into(),
            values: Some((scheme.into(), first_directory)),
            running: false,
            ticket,
            consistent: false,
        });
        c.events();
        assert!(
            c.preset_dirty(exe),
            "a primary-directory read must not erase a partial failure"
        );
        assert_eq!(
            c.explicit_preset_values(exe, scheme)
                .get("tf_mode")
                .map(String::as_str),
            Some("4")
        );
        c.channel.send(Event::PresetApplied(
            exe.into(),
            scheme.into(),
            c.preset_values(exe),
        ));
        c.events();
        assert!(!c.preset_dirty(exe));
        c.close();
        c.tick_close();
    }
    #[test]
    fn parameter_snapshot_requires_every_folder_to_match_before_discarding_edits() {
        use rtx_fg_manager::{encore, presets::Values};
        let catalog = cloud::bundled();
        let game = Game {
            exe: "Launcher.exe".into(),
            targets: vec!["A/Game.exe".into(), "B/Game.exe".into()],
            ..Default::default()
        };
        let full = Some((
            encore::SCHEME.into(),
            rtx_fg_manager::presets::defaults(
                encore::PROFILE,
                &catalog.scheme_policies[encore::SCHEME].defaults,
            ),
        ));
        for other in [
            Ok(None),
            Err(anyhow::anyhow!("second directory is locked")),
            Ok(Some((
                encore::SCHEME.into(),
                Values::from([("tf_mode".into(), "4".into())]),
            ))),
        ] {
            let mut reads = vec![Ok(full.clone()), other].into_iter();
            let snapshot =
                inspect_game_parameters(&game, &catalog, |_, _| reads.next().unwrap()).unwrap();
            assert_eq!(snapshot.values, full);
            assert!(!snapshot.consistent);
        }
        // Omitted default fields and explicit defaults are semantically equal.
        let mut reads = vec![
            Ok(full.clone()),
            Ok(Some((encore::SCHEME.into(), Values::new()))),
        ]
        .into_iter();
        let snapshot =
            inspect_game_parameters(&game, &catalog, |_, _| reads.next().unwrap()).unwrap();
        assert!(snapshot.consistent);
        assert!(reads.next().is_none());
    }
    #[test]
    fn encore_dirty_fields_merge_over_latest_menu_values_and_clear_after_apply() {
        use rtx_fg_manager::encore;
        let (_dir, mut c) = controller();
        let scheme = encore::SCHEME;
        c.catalog
            .scheme_policies
            .get_mut(scheme)
            .unwrap()
            .parameter_profile = encore::PROFILE.into();
        c.state["cloud_scheme"] = json!(scheme);
        c.games = vec![
            Game {
                exe: "Encore-A.exe".into(),
                ..Default::default()
            },
            Game {
                exe: "Encore-B.exe".into(),
                ..Default::default()
            },
        ];
        let mut disk = encore::defaults();
        disk.insert("tf_mode".into(), "3".into());
        disk.insert("reflexFrameLimit".into(), "117".into());
        c.disk_presets
            .insert(("Encore-A.exe".into(), scheme.into()), disk.clone());
        c.set_game_option("Encore-A.exe", "tf_mode", "4");
        assert_eq!(
            c.explicit_preset_values("Encore-A.exe", scheme),
            BTreeMap::from([("tf_mode".into(), "4".into())])
        );
        disk.insert("reflexFrameLimit".into(), "141".into());
        disk.insert("tf_mode".into(), "2".into());
        let ticket = c.begin_preset_read("Encore-A.exe").unwrap();
        c.channel.send(Event::PresetRead {
            profile: None,
            exe: "Encore-A.exe".into(),
            values: Some((scheme.into(), disk)),
            running: false,
            ticket,
            consistent: true,
        });
        c.events();
        assert_eq!(c.preset_values("Encore-A.exe")["reflexFrameLimit"], "141");
        assert_eq!(c.preset_values("Encore-A.exe")["tf_mode"], "4");
        assert_eq!(c.preset_values("Encore-B.exe")["tf_mode"], "game");
        c.set_game_option("Encore-A.exe", "reflexFrameLimit", "NaN");
        assert_eq!(c.preset_values("Encore-A.exe")["reflexFrameLimit"], "141");
        let applied = c.preset_values("Encore-A.exe");
        c.channel.send(Event::PresetApplied(
            "Encore-A.exe".into(),
            scheme.into(),
            applied,
        ));
        c.events();
        assert!(!c.preset_dirty("Encore-A.exe"));
        assert!(c.explicit_preset_values("Encore-A.exe", scheme).is_empty());
        c.close();
        c.tick_close();
    }

    #[test]
    fn rtxmfg_edits_merge_with_latest_disk_values_and_legacy_keys_stay_bounded() {
        use rtx_fg_manager::rtxmfg;
        let (_dir, mut c) = controller();
        let scheme = "rtx40mfg-1.3.3-hf2";
        let exe = "RTXMFG-A.exe";
        c.games = vec![Game {
            exe: exe.into(),
            extra: [
                (
                    "deployment_choice".into(),
                    json!({"scheme":scheme,"series":2}),
                ),
                (
                    "preset_options_v2".into(),
                    json!({scheme:{"rtx_mode":"6","rtx_target":"90"}}),
                ),
            ]
            .into_iter()
            .collect(),
            ..Default::default()
        }];
        let mut disk = rtx_fg_manager::presets::defaults(rtxmfg::PROFILE, &BTreeMap::new());
        disk.insert("rtx_mode".into(), "2".into());
        disk.insert("rtx_target".into(), "117".into());
        c.disk_presets
            .insert((exe.into(), scheme.into()), disk.clone());
        assert!(c.explicit_preset_values(exe, scheme).is_empty());
        assert_eq!(c.preset_values(exe)["rtx_mode"], "2");
        c.set_game_option(exe, "rtx_vsync", "1");
        assert_eq!(
            c.explicit_preset_values(exe, scheme),
            BTreeMap::from([("rtx_vsync".into(), "1".into())])
        );
        disk.insert("rtx_mode".into(), "4".into());
        disk.insert("rtx_target".into(), "141".into());
        c.disk_presets.insert((exe.into(), scheme.into()), disk);
        let values = c.preset_values(exe);
        assert_eq!(values["rtx_mode"], "4");
        assert_eq!(values["rtx_target"], "141");
        assert_eq!(values["rtx_vsync"], "1");
        c.channel
            .send(Event::PresetApplied(exe.into(), scheme.into(), values));
        c.events();
        assert!(!c.preset_dirty(exe));
        assert!(c.explicit_preset_values(exe, scheme).is_empty());
        let game = &mut c.games[0];
        game.extra.remove("preset_dirty_keys");
        game.extra
            .insert("preset_dirty".into(), json!({scheme:true}));
        game.extra.insert(
            "preset_options_v2".into(),
            json!({scheme:{"rtx_mode":"3","rtx_target":"144","unrelated":"1"}}),
        );
        assert_eq!(
            c.explicit_preset_values(exe, scheme),
            BTreeMap::from([
                ("rtx_mode".into(), "3".into()),
                ("rtx_target".into(), "144".into())
            ])
        );
        c.close();
        c.tick_close();
    }

    #[test]
    fn encore_legacy_dirty_flag_only_migrates_four_exposed_transfusion_preferences() {
        use rtx_fg_manager::encore;
        let (_dir, mut c) = controller();
        let scheme = encore::SCHEME;
        c.catalog
            .scheme_policies
            .get_mut(scheme)
            .unwrap()
            .parameter_profile = encore::PROFILE.into();
        c.state["cloud_scheme"] = json!(scheme);
        c.games = vec![Game {
            exe: "Encore-Old.exe".into(),
            extra: [
                (
                    "preset_options_v2".into(),
                    json!({scheme:{"tf_mode":"6","tf_target":"200","nrEnabled":"1"}}),
                ),
                ("preset_dirty".into(), json!({scheme:true})),
            ]
            .into_iter()
            .collect(),
            ..Default::default()
        }];
        c.disk_presets
            .insert(("Encore-Old.exe".into(), scheme.into()), encore::defaults());
        assert_eq!(
            c.explicit_preset_values("Encore-Old.exe", scheme),
            BTreeMap::from([
                ("tf_mode".into(), "6".into()),
                ("tf_target".into(), "200".into()),
            ])
        );
        assert_eq!(c.preset_values("Encore-Old.exe")["nrEnabled"], "0");
        c.running_games.insert("Encore-Old.exe".into());
        c.set_game_option("Encore-Old.exe", "tf_mode", "2");
        assert_eq!(c.preset_values("Encore-Old.exe")["tf_mode"], "6");
        c.close();
        c.tick_close();
    }
    #[test]
    fn active_data_directory_guard_normalizes_paths_without_blocking_siblings() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("自选管理器数据");
        std::fs::create_dir_all(data.join("child")).unwrap();
        assert!(ensure_directory_outside_data(&data, &data).is_err());
        assert!(ensure_directory_outside_data(&data.join("child"), &data).is_err());
        assert!(ensure_directory_outside_data(&data.join("child/.."), &data).is_err());
        assert!(
            ensure_directory_outside_data(
                &PathBuf::from(data.to_string_lossy().to_uppercase()).join("child"),
                &data,
            )
            .is_err()
        );
        assert!(
            ensure_directory_outside_data(&dir.path().join("自选管理器数据-游戏"), &data).is_ok()
        );
    }
    #[test]
    fn active_data_directory_blocks_install_and_presets_but_allows_cleanup() {
        let (_dir, mut c) = controller();
        let game_dir = tempfile::tempdir().unwrap();
        let exe = game_dir.path().join("RTXFG-ActiveData-Guard.exe");
        // Never executed. The write guard must reject before PE validation or downloads.
        std::fs::write(&exe, b"not executable").unwrap();
        let plugin = c.data.join("plugins");
        std::fs::create_dir(&plugin).unwrap();
        std::fs::write(plugin.join("OptiScaler.ini"), b"preserve unrelated config").unwrap();
        let exe = exe.display().to_string();
        c.games = vec![Game {
            exe: exe.clone(),
            deployment_dir: plugin.display().to_string(),
            ..Default::default()
        }];
        c.focus = Some(exe.clone());
        for operation in [0, 1, 2] {
            c.busy = false;
            c.critical = false;
            if operation == 1 {
                c.apply_focused_parameters();
            } else {
                c.perform(operation == 2, BTreeSet::from([exe.clone()]));
            }
            let deadline = Instant::now() + Duration::from_secs(5);
            let mut blocked = false;
            let mut cleaned = false;
            loop {
                let event =
                    c.rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                        .expect("operation completed");
                match event {
                    Event::Warning(message) | Event::TaskWarning(_, message) => {
                        blocked |= message.contains("不能部署到管理器缓存或设置目录");
                    }
                    Event::Log(message) => cleaned |= message.contains("未发现可确认归属的补丁"),
                    Event::PayloadProgress(_) => panic!("guard must run before cloud downloads"),
                    Event::Done => break,
                    _ => {}
                }
            }
            assert_eq!(blocked, operation != 2);
            assert_eq!(cleaned, operation == 2);
            assert_eq!(
                std::fs::read(plugin.join("OptiScaler.ini")).unwrap(),
                b"preserve unrelated config"
            );
            assert!(!plugin.join("version.dll").exists());
        }
        c.busy = false;
        c.critical = false;
        c.close();
        c.tick_close();
    }
    #[test]
    fn series_switch_preserves_free_scheme_choice_without_affecting_other_games() {
        let (_dir, mut c) = controller();
        c.games = vec![
            Game {
                exe: "A.exe".into(),
                ..Default::default()
            },
            Game {
                exe: "B.exe".into(),
                ..Default::default()
            },
        ];
        c.focus = Some("A.exe".into());
        c.set_selection("upstream-0.3.5-310-9".into(), 0, vec!["version.dll".into()]);
        c.select_series(2);
        assert_eq!(c.cloud_series(), 2);
        assert!(c.catalog.supports_series(&c.cloud_scheme(), 2));
        c.set_selection(
            "dlssg-transfusion-1.4.5.3".into(),
            2,
            vec!["dxgi.dll".into()],
        );
        c.select_series(0);
        assert_eq!(c.cloud_scheme(), "dlssg-transfusion-1.4.5.3");
        assert_eq!(c.proxies(), ["dxgi.dll"]);
        c.set_selection("rtx40mfg-1.3.3-hf2".into(), 0, vec!["version.dll".into()]);
        assert_eq!(c.cloud_scheme(), "rtx40mfg-1.3.3-hf2");
        assert_eq!(c.proxies(), ["version.dll"]);
        c.focus = Some("B.exe".into());
        assert_ne!(c.cloud_scheme(), "rtx40mfg-1.3.3-hf2");
    }
    #[test]
    fn custom_folder_event_keeps_grouped_paths_for_restoration_and_rescan() {
        let (_dir, mut c) = controller();
        let paths: Vec<String> = vec![
            "C:/RTXFG-test/Win64/Game.exe".into(),
            "C:/RTXFG-test/Win64r/Game.exe".into(),
        ];
        c.games = vec![Game {
            exe: paths[0].clone(),
            targets: paths.clone(),
            ..Default::default()
        }];
        c.channel.send(Event::CustomFolder(
            paths[0].clone(),
            "C:/RTXFG-test/plugins".into(),
        ));
        c.events();
        assert_eq!(c.games[0].targets, paths);
        assert_eq!(c.games[0].deployment_executables(), [paths[0].clone()]);
        c.channel
            .send(Event::CustomFolder(paths[0].clone(), String::new()));
        c.events();
        assert_eq!(c.games[0].deployment_executables(), paths);
    }
    #[test]
    fn game_selection_follows_records_and_explicit_choices_do_not_leak() {
        let (_dir, mut c) = controller();
        let second_scheme = "dlssg-0.4.2-stock-compat";
        c.games = vec![
            Game {
                exe: "A.exe".into(),
                ..Default::default()
            },
            Game {
                exe: "B.exe".into(),
                ..Default::default()
            },
        ];
        for (exe, scheme, proxy) in [
            ("A.exe", "upstream-0.3.5-310-9", "d3d12.dll"),
            ("B.exe", second_scheme, "version.dll"),
        ] {
            c.deployments.insert(exe.into(), {
                let mut snapshot = rtx_fg_manager::deployment::Snapshot::default();
                snapshot.total = 1;
                snapshot.installed = 1;
                snapshot.common = Some((scheme.into(), vec![proxy.into()], None));
                snapshot
            });
        }
        c.focus = Some("A.exe".into());
        assert_eq!(c.cloud_scheme(), "upstream-0.3.5-310-9");
        assert_eq!(c.proxies(), vec!["d3d12.dll"]);
        c.set_game_option("A.exe", "logging_level", "3");
        c.set_selection(c.cloud_scheme(), 0, vec!["winmm.dll".into()]);
        c.focus = Some("B.exe".into());
        assert_eq!(c.cloud_scheme(), second_scheme);
        assert_eq!(c.proxies(), vec!["version.dll"]);
        assert_eq!(c.preset_values("B.exe")["logging_level"], "1");
        let ticket = c.begin_preset_read("A.exe").unwrap();
        c.channel.send(Event::PresetRead {
            profile: None,
            exe: "A.exe".into(),
            values: Some((
                "upstream-0.3.5-310-9".into(),
                BTreeMap::from([("logging_level".into(), "0".into())]),
            )),
            running: false,
            ticket,
            consistent: true,
        });
        c.events();
        assert_eq!(c.cloud_scheme(), second_scheme);
        c.focus = Some("A.exe".into());
        assert_eq!(c.proxies(), vec!["winmm.dll"]);
        assert_eq!(c.cloud_series(), 0);
        assert_eq!(c.preset_values("A.exe")["logging_level"], "3");
        assert_eq!(
            c.games[0].extra["deployment_choice"]["scheme"],
            "upstream-0.3.5-310-9"
        );
        assert_eq!(c.scheme_for(Some("B.exe")), second_scheme);
        c.close();
        c.tick_close();
    }
    #[test]
    fn preset_roundtrip_without_install_is_clean_and_discard_never_persists_a_draft() {
        let (_dir, mut c) = controller();
        let exe = "Draft.exe";
        let scheme = rtx_fg_manager::encore::SCHEME;
        c.state["cloud_scheme"] = json!(scheme);
        c.games = vec![Game {
            exe: exe.into(),
            ..Default::default()
        }];
        c.focus = Some(exe.into());
        let original = c.preset_values(exe);
        let old = original["nrEnabled"].clone();
        let changed = if old == "1" { "0" } else { "1" };
        c.set_game_option(exe, "nrEnabled", changed);
        assert!(c.preset_dirty(exe));
        assert_eq!(c.state["games"][0]["preset_dirty"][scheme], false);
        assert_eq!(
            c.state["games"][0]["preset_options_v2"][scheme]["nrEnabled"],
            old
        );
        c.set_game_option(exe, "nrEnabled", &old);
        assert!(!c.preset_dirty(exe));
        c.set_game_option(exe, "nrEnabled", changed);
        c.discard_presets(Some((exe, scheme)));
        assert_eq!(c.preset_values(exe), original);
        assert!(!c.preset_dirty(exe));
        assert!(c.first_pending_preset().is_none());
        c.close();
        c.tick_close();
    }

    #[test]
    fn composite_encore_choice_is_atomic_and_draft_only() {
        let (_dir, mut c) = controller();
        let exe = "Added.exe";
        let scheme = rtx_fg_manager::encore::SCHEME;
        c.state["cloud_scheme"] = json!(scheme);
        c.games = vec![Game {
            exe: exe.into(),
            ..Default::default()
        }];
        c.focus = Some(exe.into());
        let original = c.preset_values(exe);
        c.set_game_options(
            exe,
            &BTreeMap::from([
                ("dlssWithoutGameDlss".into(), "1".into()),
                ("dlssWithoutGameDlssEngine".into(), "invalid".into()),
            ]),
        );
        assert_eq!(c.preset_values(exe), original);
        assert!(!c.preset_dirty(exe));
        c.set_game_options(
            exe,
            &BTreeMap::from([
                ("dlssWithoutGameDlss".into(), "1".into()),
                ("dlssWithoutGameDlssEngine".into(), "xess".into()),
            ]),
        );
        assert_eq!(c.preset_values(exe)["dlssWithoutGameDlss"], "1");
        assert_eq!(c.preset_values(exe)["dlssWithoutGameDlssEngine"], "xess");
        assert!(c.preset_dirty(exe));
        assert_eq!(
            c.state["games"][0]["preset_options_v2"][scheme]["dlssWithoutGameDlss"],
            original["dlssWithoutGameDlss"]
        );
        c.discard_presets(Some((exe, scheme)));
        assert_eq!(c.preset_values(exe), original);
        assert!(!c.preset_dirty(exe));
        c.close();
        c.tick_close();
    }

    #[test]
    fn preset_roundtrip_partial_disk_and_stale_other_scheme_drafts() {
        let (_dir, mut c) = controller();
        let exe = "Draft.exe";
        let scheme = rtx_fg_manager::encore::SCHEME;
        c.state["cloud_scheme"] = json!(scheme);
        c.games = vec![Game {
            exe: exe.into(),
            ..Default::default()
        }];
        c.disk_presets.insert(
            (exe.into(), scheme.into()),
            BTreeMap::from([("tf_mode".into(), "3".into())]),
        );
        let old = c.preset_values(exe)["nrEnabled"].clone();
        c.set_game_option(exe, "nrEnabled", if old == "1" { "0" } else { "1" });
        c.set_game_option(exe, "nrEnabled", &old);
        assert!(!c.preset_dirty(exe));
        c.games[0].extra.insert(
            "preset_dirty".into(),
            json!({scheme:true,"obsolete-scheme":true}),
        );
        c.games[0].extra.insert(
            "preset_options_v2".into(),
            json!({scheme:{"tf_mode":"5"},"obsolete-scheme":{}}),
        );
        c.discard_presets(None);
        assert_eq!(c.preset_values(exe)["tf_mode"], "3");
        assert!(c.first_pending_preset().is_none());
        assert_eq!(
            c.state["games"][0]["preset_dirty"]["obsolete-scheme"],
            false
        );
        c.close();
        c.tick_close();
    }

    fn controller() -> (tempfile::TempDir, Controller) {
        let dir = tempfile::tempdir().unwrap();
        let c = Controller::new(
            dir.path().into(),
            json!({"language":"zh-CN", "games":[], "auto_update":false}),
            None,
            Some(dir.path().join("test.json")),
        );
        (dir, c)
    }

    #[test]
    fn selecting_a_share_uses_its_exact_version_and_allows_its_original_entries() {
        let (_dir, mut c) = controller();
        let scheme = rtx_fg_manager::rtxmfg_upgrade::SCHEME;
        let identity = json!({"id":"steam:292030","name":"The Witcher 3"});
        let exe = "A.exe";
        let mut game = Game {
            exe: exe.into(),
            ..Default::default()
        };
        game.extra
            .insert("recommendation_game".into(), identity.clone());
        c.games.push(game);
        c.focus = Some(exe.into());
        c.set_selection(scheme.into(), 1, vec!["version.dll".into()]);
        let mut share: rtx_fg_manager::recommendations::Recipe = serde_json::from_value(json!({
            "schema":1,"game":identity,"title":"Working setup","notes":"DX12","scheme":scheme,
            "patchVersion":"1.7.2","entries":["version.dll","dxgi.dll"],"renderer":"dx12",
            "gpuModel":"RTX 3060","driver":"621.24","gpuAlias":"unchanged","neuralRuntime":"none"
        }))
        .unwrap();
        let install = rtx_fg_manager::recommendation_presets::Action::InstallOnly;
        c.select_recommendation(exe, &share, install).unwrap();
        assert_eq!(c.current_package().release(), "1.7.2");
        assert_eq!(c.proxies(), share.entries);
        share.patch_version = "1.8.1".into();
        share.entries = vec!["version.dll".into()];
        c.select_recommendation(exe, &share, install).unwrap();
        assert_eq!(c.current_package().release(), "1.8.1");
        assert_eq!(c.proxies(), share.entries);
        let pending = c.retry_request(RetryAction::Recommendation(
            Box::new(share.clone()),
            None,
            install,
        ));
        // An older share is pinned to its own archive, even when the current
        // version has been updated. Mutate the pinned release before retry.
        let release = c
            .catalog
            .history
            .get_mut(scheme)
            .unwrap()
            .iter_mut()
            .find(|group| group[0].release() == share.patch_version)
            .unwrap();
        for package in std::sync::Arc::make_mut(release) {
            package.bytes += 1;
        }
        c.retry_operation(pending);
        assert!(!c.busy);
        assert!(c.warning.as_deref().is_some_and(|w| w.contains("已变化")));
        share.patch_version = "8.8.8".into();
        assert!(c.select_recommendation(exe, &share, install).is_err());
        assert_eq!(c.current_package().release(), "1.8.1");
    }

    #[test]
    fn version_picker_preserves_legacy_family_and_is_isolated_per_game() {
        let (_dir, mut c) = controller();
        let pumpkin = cloud::DELTA_041_SCHEME;
        let old = cloud::DELTA_SCHEME;
        let pipo = upstream040::PIPO_SCHEME;
        for exe in ["A.exe", "B.exe"] {
            c.games.push(Game {
                exe: exe.into(),
                ..Default::default()
            });
        }
        c.focus = Some("A.exe".into());
        c.set_selection(pumpkin.into(), 1, vec!["version.dll".into()]);
        c.choose_release(old.into(), "0.3.5".into());
        assert_eq!(c.current_package().scheme_id, old);
        c.set_selection(pipo.into(), 1, vec!["dxgi.dll".into()]);
        assert_eq!(c.project_package(pumpkin).release(), "0.3.5");
        c.choose_release(pipo.into(), "0.4.2-pipo".into());
        assert_eq!(c.selected_catalog(pipo).selection_limit(pipo), 6);
        c.choose_release(pipo.into(), "1.8.0".into());
        assert_eq!(c.current_package().release(), "0.4.2-pipo");
        c.focus = Some("B.exe".into());
        assert_eq!(c.project_package(pumpkin).release(), "0.4.3+rtxfg.1");
        assert_eq!(c.project_package(pipo).release(), "0.4.5-pipo");
        c.focus = Some("A.exe".into());
        let selected = c.project_package(pumpkin).scheme_id.clone();
        c.set_selection(selected, 1, vec!["version.dll".into()]);
        assert_eq!(c.current_package().release(), "0.3.5");
        assert_eq!(c.project_package(pipo).release(), "0.4.2-pipo");
    }

    #[test]
    fn pipo_045_defaults_to_version_and_respects_an_explicit_entry() {
        let (_dir, mut c) = controller();
        let scheme = upstream040::PIPO_SCHEME;
        let exe = "PipoGame.exe";
        c.state["cloud_scheme"] = json!(scheme);
        c.state["proxies"] = json!(["dxgi.dll", "winmm.dll"]);
        c.games.push(Game {
            exe: exe.into(),
            ..Default::default()
        });
        c.focus = Some(exe.into());
        assert_eq!(c.proxies(), ["version.dll"]);
        for (previous, current) in [
            (json!(["dxgi.dll"]), "dxgi.dll"),
            (json!(["dxgi.dll", "version.dll"]), "version.dll"),
            (json!(["winmm.dll", "d3d12.dll"]), "winmm.dll"),
        ] {
            c.games[0]
                .extra
                .insert("proxy_choices".into(), json!({(scheme):previous}));
            assert_eq!(c.proxies(), [current]);
        }
    }

    #[test]
    fn remembered_vulkan_selection_uses_pipo_dx12_without_importing_its_draft() {
        let (_dir, mut c) = controller();
        let old = upstream040::PIPO_VULKAN_SCHEME;
        let current = upstream040::PIPO_SCHEME;
        let exe = "A.exe";
        c.state["cloud_scheme"] = json!(old);
        assert_eq!(c.cloud_scheme(), current);
        let mut game = Game {
            exe: exe.into(),
            ..Default::default()
        };
        game.extra
            .insert("deployment_choice".into(), json!({"scheme":old}));
        game.extra.insert("series_schemes".into(), json!({"1":old}));
        game.extra
            .insert("preset_dirty".into(), json!({(old):true}));
        game.extra.insert(
            "preset_options_v2".into(),
            json!({(old):{"force_multiplier":"5"}}),
        );
        c.games.push(game);
        c.focus = Some(exe.into());
        assert_eq!(c.cloud_scheme(), current);
        assert_eq!(c.compatible_scheme(Some(exe), 1), current);
        assert!(c.first_pending_preset().is_none());
        let values = c.preset_values(exe);
        assert_eq!(values["preset"], "C");
        assert_eq!(values["optimized"], "2");
        let saved = c.games[0].extra.clone();
        c.set_selection(old.into(), 1, vec!["version.dll".into()]);
        assert_eq!(c.games[0].extra, saved);
    }
    #[test]
    fn first_scan_waits_for_update_then_prompts_once() {
        let (dir, mut c) = controller();
        c.state["welcome_pending"] = json!(true);
        assert!(
            !c.initial_scan_ready(),
            "upgrades must not become first runs"
        );
        c.state["initial_scan_pending"] = json!(true);
        c.checking = true;
        assert!(
            !c.initial_scan_ready(),
            "wait for the startup update result"
        );
        c.checking = false;
        c.update_offer = true;
        assert!(!c.initial_scan_ready(), "offer the update before scanning");
        c.update_offer = false;
        assert!(c.initial_scan_ready());
        c.update_busy = true;
        assert!(!c.initial_scan_ready());
        c.update_busy = false;
        c.update_installing = true;
        assert!(!c.initial_scan_ready());
        c.update_installing = false;
        c.busy = true;
        assert!(!c.initial_scan_ready());
        c.busy = false;
        c.read_only = true;
        assert!(!c.initial_scan_ready());
        c.read_only = false;
        c.games.push(Game {
            exe: "test.exe".into(),
            ..Default::default()
        });
        assert!(!c.initial_scan_ready());
        c.games.clear();
        c.dismiss_initial_scan();
        assert!(!c.initial_scan_ready());
        assert!(!c.update_offer);
        c.store.take().unwrap().finish().unwrap();
        assert_eq!(
            preferences::load(dir.path()).unwrap()["initial_scan_pending"],
            false
        );
    }

    #[test]
    fn first_scan_is_not_lost_when_startup_check_is_current_or_offline() {
        for result in [Ok(None), Err(anyhow::anyhow!("offline"))] {
            let (_dir, mut c) = controller();
            c.state["initial_scan_pending"] = json!(true);
            c.checking = true;
            c.update_busy = true;
            assert!(!c.initial_scan_ready());
            c.channel
                .send(Event::Checked(result, true, c.update_cancel.clone()));
            c.events();
            assert!(c.initial_scan_ready());
            assert_eq!(c.state["initial_scan_pending"], true);
        }
    }

    #[test]
    fn scan_details_clear_on_cancel_and_do_not_leak_into_other_operations() {
        let (_dir, mut c) = controller();
        c.begin_work("扫描游戏");
        c.channel.send(Event::ScanProgress(ScanProgress {
            directories: 12,
            skipped: 2,
            path: "C:\\Games".into(),
        }));
        c.events();
        assert_eq!(c.scan_progress.as_ref().unwrap().directories, 12);
        assert_eq!(c.scan_progress.as_ref().unwrap().path, "C:\\Games");
        c.cancel.store(true, Ordering::Relaxed);
        c.channel.send(Event::Done);
        c.events();
        assert!(!c.busy);
        assert!(c.scan_progress.is_none());
        c.channel.send(Event::ScanProgress(ScanProgress::default()));
        c.events();
        assert!(
            c.scan_progress.is_none(),
            "late scan feedback is ignored while idle"
        );
        c.begin_work("运行库");
        assert!(c.scan_progress.is_none());
    }
    #[test]
    fn game_names_feedback_distinguishes_cached_checked_and_retry() {
        let (_dir, mut c) = controller();
        c.names_busy = true;
        c.channel
            .send(Event::GameNames(Err(anyhow::anyhow!("offline")), true));
        c.events();
        assert!(!c.names_busy);
        assert_eq!(c.names_status, "名称库更新暂不可用，继续使用离线名称库。");
        c.channel
            .send(Event::GameNames(Ok(game_names::bundled()), true));
        c.events();
        assert_eq!(c.names_status, "名称库已是最新版本");
        c.channel
            .send(Event::GameNames(Ok(game_names::bundled()), false));
        c.events();
        assert_eq!(c.names_status, "每天自动检查，可手动更新。");
    }
    #[test]
    fn game_names_preserve_manual_overrides_across_scan_cache_and_restart() {
        let (dir, mut c) = controller();
        let root = dir.path().join("Game");
        std::fs::create_dir_all(&root).unwrap();
        let exe = root.join("game.exe").display().to_string();
        let game = Game {
            exe: exe.clone(),
            root: root.display().to_string(),
            title: "The Witcher 3".into(),
            ..Default::default()
        };
        c.games = vec![game.clone()];
        c.set_game_name(&exe, Some("我的猎魔人")).unwrap();
        c.channel
            .send(Event::GameNamesCached(game_names::bundled()));
        c.events();
        c.merge_scan(vec![game]);
        assert_eq!(c.game_name(&c.games[0]), "我的猎魔人");
        let generation = c.names_generation;
        c.channel.send(Event::GameIdentities(
            generation,
            vec![(
                exe.clone(),
                root.display().to_string(),
                json!({"keys":["steam:292030"],"title":"The Witcher 3"}),
            )],
        ));
        c.events();
        assert_eq!(c.game_name(&c.games[0]), "我的猎魔人");
        let state = c.state.clone();
        let mut reopened = Controller::new(
            dir.path().join("reopened"),
            state,
            None,
            Some(dir.path().join("smoke.json")),
        );
        assert_eq!(reopened.game_name(&reopened.games[0]), "我的猎魔人");
        reopened.set_game_name(&exe, None).unwrap();
        assert_eq!(reopened.game_name(&reopened.games[0]), "巫师3：狂猎");
        reopened.language("en");
        assert_eq!(reopened.game_name(&reopened.games[0]), "The Witcher 3");
        c.close();
        c.tick_close();
        reopened.close();
        reopened.tick_close();
    }
    #[test]
    fn stale_name_reads_and_removed_games_cannot_be_renamed() {
        let (_dir, mut c) = controller();
        c.games = vec![Game {
            exe: "A.exe".into(),
            root: "A".into(),
            ..Default::default()
        }];
        c.names_generation = 2;
        c.channel.send(Event::GameIdentities(
            1,
            vec![("A.exe".into(), "A".into(), json!({"keys":["steam:292030"]}))],
        ));
        c.channel.send(Event::GameIdentities(
            2,
            vec![(
                "A.exe".into(),
                "different root".into(),
                json!({"keys":["steam:292030"]}),
            )],
        ));
        c.events();
        assert!(game_names::keys(&c.games[0]).is_empty());
        assert!(c.set_game_name("removed.exe", Some("Name")).is_err());
        assert!(c.set_game_name("A.exe", Some("bad\nname")).is_err());
        c.close();
        c.tick_close();
    }
    #[test]
    fn reorder_preserves_selection_and_saved_game_data() {
        let (_dir, mut c) = controller();
        c.games = ["A", "B", "C"]
            .map(|name| Game {
                exe: format!("{name}.exe"),
                title: name.into(),
                extra: serde_json::from_value(json!({"custom": name})).unwrap(),
                ..Default::default()
            })
            .to_vec();
        c.focus = Some("B.exe".into());
        c.selected.insert("A.exe".into());
        c.reorder_game("A.exe", "C.exe", true);
        assert_eq!(
            c.games.iter().map(|g| g.title.as_str()).collect::<Vec<_>>(),
            ["B", "C", "A"]
        );
        c.reorder_game("A.exe", "B.exe", false);
        assert_eq!(
            c.games.iter().map(|g| g.title.as_str()).collect::<Vec<_>>(),
            ["A", "B", "C"]
        );
        assert_eq!(c.focus.as_deref(), Some("B.exe"));
        assert_eq!(c.selected, BTreeSet::from(["A.exe".into()]));
        assert_eq!(c.games[0].extra["custom"], "A");
        assert_eq!(c.state["games"], serde_json::to_value(&c.games).unwrap());
        let revision = c.library_revision;
        c.reorder_game("A.exe", "B.exe", false);
        c.reorder_game("missing.exe", "B.exe", true);
        c.busy = true;
        c.reorder_game("A.exe", "C.exe", true);
        c.busy = false;
        assert_eq!(c.library_revision, revision);
        c.close();
        c.tick_close();
    }
    #[test]
    fn rescan_preserves_manual_order_and_appends_new_games() {
        let (dir, mut c) = controller();
        let rows = ["A", "B", "C"].map(|name| {
            let root = dir.path().join("Steam/steamapps/common").join(name);
            std::fs::create_dir_all(&root).unwrap();
            let exe = root.join(format!("{name}.exe")).display().to_string();
            Game {
                exe: exe.clone(),
                title: name.into(),
                root: root.display().to_string(),
                targets: vec![exe],
                ..Default::default()
            }
        });
        c.games = vec![rows[1].clone(), rows[0].clone()];
        c.merge_scan(rows.to_vec());
        assert_eq!(
            c.games.iter().map(|g| g.title.as_str()).collect::<Vec<_>>(),
            ["B", "A", "C"]
        );
        assert_eq!(c.state["games"], serde_json::to_value(&c.games).unwrap());
        c.close();
        c.tick_close();
    }
    #[test]
    fn process_retry_rejects_changed_game_or_options() {
        let (_dir, mut c) = controller();
        let request = c.retry_request(RetryAction::RemoveNr);
        c.focus = Some("different-game.exe".into());
        c.retry_operation(request);
        assert!(!c.busy);
        assert!(c.warning.as_deref().unwrap().contains("已变化"));
    }
    #[test]
    fn busy_catalog_refresh_keeps_latest_success_until_operation_finishes() {
        for critical in [false, true] {
            let (_dir, mut c) = controller();
            c.busy = true;
            c.critical = critical;
            let operation_catalog = c.catalog.clone();
            let mut cached = c.catalog.clone();
            cached.revision = "cached-refresh".into();
            let mut latest = cached.clone();
            latest.revision = "latest-refresh".into();
            c.channel.send(Event::Catalog(cached));
            c.channel.send(Event::Catalog(latest));
            c.channel.send(Event::Log("later refresh failed".into()));
            c.events();
            assert_eq!(c.catalog.revision, operation_catalog.revision);
            assert_eq!(
                c.pending_catalog.as_ref().unwrap().revision,
                "latest-refresh"
            );
            c.channel.send(Event::Done);
            c.events();
            assert_eq!(c.catalog.revision, "latest-refresh");
            assert_ne!(operation_catalog.revision, c.catalog.revision);
            assert!(c.pending_catalog.is_none());
            assert!(!c.busy && !c.critical);
            c.close();
            c.tick_close();
        }
    }
    #[test]
    fn idle_catalog_applies_immediately_but_closing_discards_pending_and_late_refreshes() {
        let (_dir, mut c) = controller();
        let mut catalog = c.catalog.clone();
        catalog.revision = "idle-refresh".into();
        c.channel.send(Event::Catalog(catalog.clone()));
        c.events();
        assert_eq!(c.catalog.revision, "idle-refresh");
        c.busy = true;
        catalog.revision = "pending-refresh".into();
        c.channel.send(Event::Catalog(catalog.clone()));
        c.events();
        assert!(c.pending_catalog.is_some());
        c.close();
        assert!(c.pending_catalog.is_none());
        catalog.revision = "late-refresh".into();
        catalog
            .skipped_schemes
            .insert("ignored-on-close".into(), "must not be applied".into());
        c.channel.send(Event::Catalog(catalog));
        c.channel.send(Event::Done);
        c.events();
        assert_eq!(c.catalog.revision, "idle-refresh");
        assert!(c.pending_catalog.is_none());
        assert!(!c.logs.iter().any(|s| s.contains("ignored-on-close")));
        c.tick_close();
    }
    #[test]
    fn cleanup_confirmation_tracks_paths_and_guards_but_ignores_refresh_metadata() {
        let (_data, mut c) = controller();
        let exe = r"C:\Games\Demo\demo.exe".to_string();
        c.games = vec![Game {
            exe: exe.clone(),
            ..Default::default()
        }];
        c.focus = Some(exe.clone());
        let before = c.cleanup_fingerprint();
        c.reset_uninstalled_presets(&exe);
        c.games[0].title = "Localized title".into();
        assert_eq!(before, c.cleanup_fingerprint());
        c.games[0].targets.push(r"C:\Games\Demo\sibling.exe".into());
        assert_ne!(before, c.cleanup_fingerprint());
        c.games[0].targets.clear();
        c.games[0]
            .cleanup_only
            .push(r"C:\Games\Old\demo.exe".into());
        assert_ne!(before, c.cleanup_fingerprint());
        c.games[0].cleanup_only.clear();
        c.games[0].deployment_dir = r"C:\Games\Other".into();
        assert_ne!(before, c.cleanup_fingerprint());
        c.games[0].deployment_dir.clear();
        c.games.clear();
        assert_ne!(before, c.cleanup_fingerprint());
    }
    #[test]
    fn cleanup_with_unverified_stage_is_failed_and_warned_until_recovery_finishes() {
        let (_data, mut c) = controller();
        let game = tempfile::tempdir().unwrap();
        let exe = game.path().join("RTXFG-Controller-Stage-Recovery.exe");
        let mut pe = vec![0; 512];
        pe[..2].copy_from_slice(b"MZ");
        pe[60..64].copy_from_slice(&128u32.to_le_bytes());
        pe[128..132].copy_from_slice(b"PE\0\0");
        pe[132..134].copy_from_slice(&0x8664u16.to_le_bytes());
        pe[148..150].copy_from_slice(&240u16.to_le_bytes());
        pe[150..152].copy_from_slice(&2u16.to_le_bytes());
        pe[152..154].copy_from_slice(&0x20bu16.to_le_bytes());
        std::fs::write(&exe, &pe).unwrap();
        pe[150..152].copy_from_slice(&0x2000u16.to_le_bytes());
        core::deploy_prepared(
            &exe,
            rtx_fg_manager::transfusion::BACKEND,
            &["version.dll".into()],
            None,
            BTreeMap::from([
                ("version.dll".into(), pe.clone()),
                (
                    rtx_fg_manager::transfusion::CONFIG.into(),
                    br#"{"configVersion":3,"frameGeneration":{"mode":"game","multiplier":4}}"#
                        .to_vec(),
                ),
            ]),
            Some("1.4.5"),
        )
        .unwrap();
        let stage = game.path().join(core::OWN).join("version.dll.stage");
        std::fs::write(&stage, &pe[..100]).unwrap();
        let unknown = game.path().join("other-plugin.dll");
        std::fs::write(&unknown, b"preserve unrelated plugin").unwrap();
        let exe = exe.display().to_string();
        c.games = vec![Game {
            exe: exe.clone(),
            ..Default::default()
        }];
        for pending in [true, false] {
            c.warning = None;
            c.perform(true, BTreeSet::from([exe.clone()]));
            let deadline = Instant::now() + Duration::from_secs(5);
            while c.busy {
                c.events();
                assert!(Instant::now() < deadline, "cleanup operation completed");
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(!game.path().join("version.dll").exists());
            assert_eq!(
                std::fs::read(&unknown).unwrap(),
                b"preserve unrelated plugin"
            );
            if pending {
                assert!(c.warning.as_deref().unwrap().contains("临时文件待核验"));
                assert!(
                    c.logs
                        .iter()
                        .any(|s| s.contains("成功 0，失败 1，未处理 0"))
                );
                assert_eq!(std::fs::read(&stage).unwrap(), pe[..100]);
                let record = core::record(game.path()).unwrap().unwrap();
                assert!(record.cache_pending && !record.cleanup_pending_reasons.is_empty());
                c.focus = Some(exe.clone());
                // Preview and cancel are read-only. A changed selection must
                // invalidate confirmation, even while the old dialog exists.
                for action in ["cancel", "changed-focus", "confirm"] {
                    c.preview_cleanup_deletion();
                    let deadline = Instant::now() + Duration::from_secs(5);
                    while c.busy {
                        c.events();
                        assert!(Instant::now() < deadline);
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    assert_eq!(
                        c.confirm.take().as_deref(),
                        Some("delete_cleanup"),
                        "action={action}, warning={:?}, logs={:?}",
                        c.warning,
                        c.logs
                    );
                    assert!(c.cleanup_deletion_list().contains("version.dll.stage"));
                    if action == "cancel" {
                        c.cancel_patch();
                        assert!(stage.exists());
                    } else if action == "changed-focus" {
                        c.focus = None;
                        c.confirm_cleanup_deletion();
                        assert!(c.warning.as_deref().unwrap().contains("已变化"));
                        assert!(stage.exists());
                        c.focus = Some(exe.clone());
                    } else {
                        c.warning = None;
                        c.confirm_cleanup_deletion();
                        let deadline = Instant::now() + Duration::from_secs(5);
                        while c.busy {
                            c.events();
                            assert!(Instant::now() < deadline);
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        assert!(c.warning.is_none(), "{:?}", c.warning);
                        assert!(!stage.exists());
                        assert!(core::record(game.path()).unwrap().is_none());
                    }
                }
            } else {
                assert!(c.warning.is_none(), "{:?}", c.warning);
                assert!(
                    c.logs
                        .iter()
                        .any(|s| s.contains("成功 1，失败 0，未处理 0"))
                );
                assert!(core::record(game.path()).unwrap().is_none());
            }
        }
        c.close();
        c.tick_close();
    }
    #[test]
    fn close_does_not_wait_for_http_or_scan_but_waits_for_mutation() {
        let (_dir, mut c) = controller();
        c.update_busy = true;
        c.checking = true;
        c.busy = true;
        c.critical = true;
        c.close();
        c.tick_close();
        assert!(c.store.is_some());
        c.critical = false;
        c.tick_close();
        assert!(c.store.is_none());
        assert!(c.cancel.load(Ordering::Relaxed));
        assert!(c.update_cancel.load(Ordering::Relaxed));
    }
    #[test]
    fn close_does_not_require_cancelled_update_download_callback() {
        let (_dir, mut c) = controller();
        c.update_busy = true;
        c.checking = false;
        c.update_installing = false;
        c.close();
        c.tick_close();
        assert!(c.store.is_none());
        let deadline = Instant::now() + Duration::from_secs(3);
        while !c.saved && Instant::now() < deadline {
            c.events();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(c.saved, "a stalled download must not trap safe exit");
    }
    #[test]
    fn close_still_waits_for_installer_and_hags_write() {
        let (_dir, mut c) = controller();
        c.update_installing = true;
        c.close();
        c.tick_close();
        assert!(c.store.is_some());
        c.update_installing = false;
        c.hags_writing = true;
        c.tick_close();
        assert!(c.store.is_some());
        c.hags_writing = false;
        c.tick_close();
        assert!(c.store.is_none());
    }
    #[test]
    fn rename_failure_releases_operation_guards_and_success_saves_before_exit() {
        let (_dir, mut c) = controller();
        c.busy = true;
        c.critical = true;
        c.update_busy = true;
        c.update_installing = true;
        c.channel
            .send(Event::RenamePrepared(Err(anyhow::anyhow!("name conflict"))));
        c.events();
        assert!(!c.busy && !c.critical && !c.update_busy && !c.update_installing);
        assert!(!c.closing);
        assert_eq!(c.warning.as_deref(), Some("name conflict"));
        c.channel.send(Event::RenamePrepared(Ok(())));
        c.events();
        assert!(c.closing);
        assert!(c.runtime_catalog_cancel.load(Ordering::Relaxed));
        c.tick_close();
        assert!(c.store.is_none());
    }
    #[test]
    fn cancelled_update_cannot_publish_stale_result_or_restart_download() {
        let (_dir, mut c) = controller();
        c.state["auto_download"] = json!(true);
        c.update_busy = true;
        c.checking = true;
        let old = c.update_cancel.clone();
        c.cancel_update();
        c.channel.send(Event::Checked(Ok(None), false, old));
        c.events();
        assert_eq!(c.update_status, "已取消");
        assert!(!c.update_busy);
        assert!(c.notice.is_none());
        c.channel.send(Event::UpdateDone);
        c.events();
        assert!(!c.update_busy);
        c.close();
        c.tick_close();
    }
    #[test]
    fn manual_check_has_result_feedback() {
        let (_dir, mut c) = controller();
        c.channel
            .send(Event::Checked(Ok(None), false, c.update_cancel.clone()));
        c.events();
        assert_eq!(c.notice.as_deref(), Some("当前已是最新版本"));
        c.channel.send(Event::Checked(
            Err(anyhow::anyhow!("offline")),
            false,
            c.update_cancel.clone(),
        ));
        c.events();
        assert!(c.warning.as_ref().unwrap().contains("offline"));
        c.close();
        c.tick_close();
    }
    fn update_manifest() -> updater::Manifest {
        updater::Manifest {
            schema: 1,
            version: "4.0.10".into(),
            file: "RTXManager-v4.0.10-x64.exe".into(),
            sha256: "a".repeat(64),
            bytes: 2_000_000,
            source: "gitee".into(),
            url: String::new(),
            notes: Default::default(),
        }
    }
    #[test]
    fn postponed_update_survives_refresh_but_never_crosses_release_hashes() {
        let (_dir, mut c) = controller();
        c.set_automatic_updates(true);
        let m = update_manifest();
        c.update = Some(m.clone());
        c.download = Some(PathBuf::from("postponed.exe"));
        let mut other_mirror = m.clone();
        other_mirror.source = "gitcode".into();
        other_mirror
            .notes
            .insert("zh-CN".into(), "updated notes".into());
        c.channel.send(Event::Checked(
            Ok(Some(other_mirror)),
            true,
            c.update_cancel.clone(),
        ));
        c.events();
        assert!(c.download.is_some() && !c.update_busy && !c.update_offer);
        c.download_update();
        assert!(c.update_offer && !c.update_installing);
        c.set_automatic_updates(false);
        let mut replacement = m;
        replacement.sha256 = "b".repeat(64);
        c.channel.send(Event::Checked(
            Ok(Some(replacement)),
            false,
            c.update_cancel.clone(),
        ));
        c.events();
        assert!(c.download.is_none() && c.update_offer && !c.update_installing);
        c.channel
            .send(Event::Checked(Ok(None), false, c.update_cancel.clone()));
        c.events();
        assert!(c.update.is_none() && !c.update_offer);
        c.close();
        c.tick_close();
    }
    #[cfg(windows)]
    #[test]
    #[ignore = "Uses a signed update in a disposable profile. Never launches or installs it."]
    fn background_download_verifies_signed_payload_before_restart_prompt() -> anyhow::Result<()> {
        let (dir, mut c) = controller();
        let mut m: updater::Manifest =
            serde_json::from_slice(&std::fs::read(std::env::var("RTXFG_TEST_UPDATE_JSON")?)?)?;
        m.validate(&m.version)?;
        let signed = PathBuf::from(std::env::var("RTXFG_TEST_UPDATE_EXE")?);
        updater::verify(&signed, &m)?;
        let path = dir
            .path()
            .join("updates")
            .join(&m.sha256[..32])
            .join(&m.file);
        if let Ok(source) = std::env::var("RTXFG_TEST_UPDATE_SOURCE") {
            let published = if source == "domestic" {
                updater::release("gitcode").or_else(|_| updater::release("github"))?
            } else {
                updater::release(&source)?
            };
            println!(
                "Remote manifest {}, download preference {source}",
                published.source
            );
            assert!(published.same_file(&m));
            m = published;
            c.state["download_source"] = json!(if source == "github" {
                "github"
            } else {
                "domestic"
            });
        } else {
            std::fs::create_dir_all(path.parent().unwrap())?;
            std::fs::copy(signed, &path)?;
            m.source = "github".into();
            m.url = format!(
                "https://github.com/{}/releases/download/v{}/{}",
                updater::REPO,
                m.version,
                m.file
            );
        }
        assert!(!m.notes.is_empty());
        c.set_automatic_updates(true);
        c.channel.send(Event::Checked(
            Ok(Some(m.clone())),
            true,
            c.update_cancel.clone(),
        ));
        c.events();
        let started = Instant::now();
        while c.update_busy && started.elapsed() < std::time::Duration::from_secs(180) {
            assert!(!c.update_installing && !c.closing);
            std::thread::sleep(std::time::Duration::from_millis(15));
            c.events();
        }
        assert_eq!(
            c.download.as_ref(),
            Some(&path),
            "{} {:?}",
            c.update_status,
            c.warning
        );
        assert!(c.update_offer && !c.update_busy && !c.update_installing && !c.closing);
        updater::verify(&path, &m)?;
        println!(
            "{} bytes, source {}, completed after {} ms",
            m.bytes,
            c.download_progress.source,
            started.elapsed().as_millis()
        );
        c.update_offer = false;
        c.download_update();
        assert!(c.update_offer && !c.update_busy && !c.closing);
        c.close();
        c.tick_close();
        Ok(())
    }
    #[test]
    fn startup_offers_update_once_and_manual_check_can_reopen_it() {
        let (_dir, mut c) = controller();
        for (automatic, expected_offer) in [(true, true), (true, false), (false, true)] {
            c.channel.send(Event::Checked(
                Ok(Some(update_manifest())),
                automatic,
                c.update_cancel.clone(),
            ));
            c.events();
            assert_eq!(c.update_offer, expected_offer);
            assert!(c.notice.is_none());
            c.update_offer = false;
        }
        c.close();
        c.tick_close();
    }
    #[test]
    fn manual_download_waits_for_restart_and_respects_cancel_and_close() {
        let (_dir, mut c) = controller();
        // Disable only the fixture suppression; no install worker is started here.
        c.smoke = None;
        c.update = Some(update_manifest());
        c.update_busy = true;
        c.download_update();
        c.channel
            .send(Event::Download(PathBuf::from("verified-cache.exe")));
        c.channel.send(Event::UpdateDone);
        c.events();
        assert!(c.update_offer && !c.update_installing);
        assert!(!c.update_busy);
        c.busy = true;
        c.install_update();
        assert!(c.update_offer && !c.update_installing);
        c.cancel_update();
        assert!(!c.update_offer);
        c.channel
            .send(Event::Download(PathBuf::from("stale-cache.exe")));
        c.events();
        assert_eq!(c.download, Some(PathBuf::from("verified-cache.exe")));
        c.close();
        c.tick_close();
    }
    #[test]
    fn prefetch_does_not_restart_without_acceptance() {
        let (_dir, mut c) = controller();
        c.smoke = None;
        c.update = Some(update_manifest());
        c.channel
            .send(Event::Download(PathBuf::from("verified-cache.exe")));
        c.events();
        assert!(c.update_offer && !c.update_installing);
        c.update_offer = false;
        c.download_update();
        assert!(c.update_offer && !c.update_installing);
        c.close();
        assert!(!c.update_offer);
        c.tick_close();
    }
    #[test]
    fn background_update_defaults_on_preserves_opt_out_and_only_cancels_background() {
        let (_dir, mut c) = controller();
        c.state.as_object_mut().unwrap().remove("auto_update");
        assert!(c.automatic_updates());
        c.state["auto_download"] = json!(false);
        assert!(!c.automatic_updates());
        c.set_automatic_updates(true);
        assert!(c.automatic_updates());
        c.update_busy = true;
        c.background_update = true;
        c.set_automatic_updates(false);
        assert!(c.update_cancel.load(Ordering::Relaxed));
        c.channel.send(Event::Download("cancelled.exe".into()));
        c.channel.send(Event::UpdateDone);
        c.events();
        assert!(c.download.is_none() && !c.update_offer && !c.background_update);
        c.update_cancel = Arc::new(AtomicBool::new(false));
        c.update_busy = true;
        c.set_automatic_updates(false);
        assert!(!c.update_cancel.load(Ordering::Relaxed));
        c.close();
        c.tick_close();
    }
    #[test]
    fn failed_operation_always_completes() {
        let (tx, rx) = mpsc::channel();
        let c = Channel {
            tx,
            task_scope: None,
        };
        c.operation(|_| anyhow::bail!("fixture error"));
        let events = [
            rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap(),
            rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap(),
        ];
        assert!(
            matches!(&events[0], Event::TaskWarning(false, message) if message == "fixture error")
        );
        assert!(matches!(&events[1], Event::Done));
    }

    #[test]
    fn cancelled_operation_reports_info_once_and_keeps_genuine_failures() {
        let (_dir, mut c) = controller();
        c.begin_work("Download fixture");
        c.channel.send(Event::TaskCancelled(false));
        c.channel.send(Event::Done);
        c.events();
        assert_eq!(c.information.take().as_deref(), Some("操作已取消"));
        assert!(c.warning.is_none());
        assert!(c.tasks.work.as_ref().unwrap().error.is_none());
        assert!(!c.busy);
        c.channel.send(Event::Done);
        c.events();
        assert!(c.information.is_none());
        c.begin_work("Failing fixture");
        c.channel
            .send(Event::TaskWarning(false, "Checksum mismatch".into()));
        c.channel.send(Event::TaskCancelled(false));
        c.channel.send(Event::Done);
        c.events();
        assert_eq!(c.warning.as_deref(), Some("Checksum mismatch"));
        assert!(c.information.is_none());
        assert_eq!(c.tasks.work.as_ref().unwrap().stage, "操作未完成");
        c.close();
        c.tick_close();
    }

    #[test]
    fn encore_default_language_tracks_resolved_manager_locale_but_keeps_game_choice() {
        let (_dir, mut c) = controller();
        let scheme = rtx_fg_manager::encore::SCHEME;
        let exe = "LocaleFixture.exe";
        c.games = vec![Game {
            exe: exe.into(),
            ..Default::default()
        }];
        for (setting, expected) in [("zh-CN", "zh-CN"), ("en", "en"), ("ja", "en")] {
            c.tr = i18n::Translator::new(setting);
            assert_eq!(c.preset_values_for(exe, scheme)["menuLanguage"], expected);
        }
        c.tr = i18n::Translator::new("system");
        let expected = if c.tr.language == "zh-CN" {
            "zh-CN"
        } else {
            "en"
        };
        assert_eq!(c.preset_values_for(exe, scheme)["menuLanguage"], expected);
        c.tr = i18n::Translator::new("zh-CN");
        c.disk_presets.insert(
            (exe.into(), scheme.into()),
            BTreeMap::from([("menuLanguage".into(), "fr".into())]),
        );
        assert_eq!(c.preset_values_for(exe, scheme)["menuLanguage"], "fr");
        c.close();
        c.tick_close();
    }
    #[test]
    fn panicked_operation_reports_failure_before_completion() {
        let (tx, rx) = mpsc::channel();
        Channel {
            tx,
            task_scope: None,
        }
        .operation(|_| panic!("fixture panic"));
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            Event::TaskWarning(false, _)
        ));
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            Event::Done
        ));
    }
    #[test]
    fn concurrent_tasks_receive_only_their_own_failures() {
        let (_dir, mut c) = controller();
        c.begin_work("fixture work");
        c.tasks.start(true, "fixture update".into());
        c.update_busy = true;
        c.channel
            .send(Event::Warning("background catalog unavailable".into()));
        c.events();
        assert!(c.tasks.work.as_ref().unwrap().error.is_none());
        assert!(c.tasks.update.as_ref().unwrap().error.is_none());
        c.channel
            .send(Event::TaskWarning(true, "update failed".into()));
        c.channel.send(Event::UpdateDone);
        c.events();
        assert!(c.tasks.work.as_ref().unwrap().active);
        assert!(c.tasks.work.as_ref().unwrap().error.is_none());
        assert_eq!(c.tasks.update.as_ref().unwrap().stage, "操作未完成");
        c.channel
            .send(Event::TaskWarning(false, "work failed".into()));
        c.channel.send(Event::Done);
        c.events();
        assert_eq!(c.tasks.work.as_ref().unwrap().stage, "操作未完成");
        c.close();
        c.tick_close();
    }
    #[test]
    fn completion_feedback_is_not_replayed_by_unrelated_operations() {
        let (_dir, mut c) = controller();
        c.begin_work("fixture work");
        c.channel.send(Event::Done);
        c.events();
        assert!(c.notice.take().is_some());
        c.channel.send(Event::Done);
        c.events();
        assert!(c.notice.is_none());
        c.close();
        c.tick_close();
    }
    #[test]
    fn only_known_undeployed_single_game_skips_remove_confirmation() {
        let (_dir, mut c) = controller();
        c.games = vec![Game {
            exe: "A.exe".into(),
            ..Default::default()
        }];
        c.focus = Some("A.exe".into());
        assert!(!c.can_forget_focused_without_confirmation());
        for status in [
            "正在检测",
            "已部署 NATIVE30 / version.dll",
            "需检查",
            "未部署",
        ] {
            c.statuses.insert("A.exe".into(), status.into());
            assert_eq!(
                c.can_forget_focused_without_confirmation(),
                status == "未部署"
            );
        }
        c.busy = true;
        assert!(!c.can_forget_focused_without_confirmation());
        c.busy = false;
        c.games.clear();
        assert!(!c.can_forget_focused_without_confirmation());
        c.close();
        c.tick_close();
    }
    #[test]
    fn focused_game_and_checked_batch_are_independent() {
        let (_dir, mut c) = controller();
        c.games = ["a", "b", "c"]
            .into_iter()
            .map(|exe| Game {
                exe: exe.into(),
                ..Default::default()
            })
            .collect();
        assert!(c.targets().is_empty());
        c.focus = Some("a".into());
        assert!(c.selected.is_empty());
        assert_eq!(c.targets(), BTreeSet::from(["a".into()]));
        c.selected = BTreeSet::from(["b".into(), "c".into(), "stale".into()]);
        assert_eq!(c.targets(), BTreeSet::from(["a".into()]));
        c.focus = Some("b".into());
        assert_eq!(c.targets(), BTreeSet::from(["b".into()]));
        assert_eq!(
            c.selected,
            BTreeSet::from(["b".into(), "c".into(), "stale".into()])
        );
        c.close();
        c.tick_close();
    }
    #[test]
    fn inspector_patch_ignores_checked_rows_and_keeps_each_games_profile() {
        let (dir, mut c) = controller();
        let a = dir.path().join("A/A.exe").display().to_string();
        let b = dir.path().join("B/B.exe").display().to_string();
        c.games = [&a, &b]
            .into_iter()
            .map(|exe| Game {
                exe: exe.clone(),
                ..Default::default()
            })
            .collect();
        c.focus = Some(a.clone());
        c.set_selection(
            rtx_fg_manager::encore::SCHEME.into(),
            1,
            vec!["version.dll".into()],
        );
        c.selected.insert(a.clone());
        c.focus = Some(b.clone());
        c.set_selection("rtx40mfg-1.3.3-hf2".into(), 1, vec!["winmm.dll".into()]);
        assert_eq!(c.scheme_for(Some(&a)), rtx_fg_manager::encore::SCHEME);
        assert_eq!(c.scheme_for(Some(&b)), "rtx40mfg-1.3.3-hf2");
        assert_eq!(c.proxies_for(Some(&b)), vec!["winmm.dll"]);
        assert_eq!(c.patch_targets(false), BTreeSet::from([b.clone()]));
        assert_eq!(c.patch_targets(true), BTreeSet::from([b.clone()]));
        c.request_patch(false);
        assert!(c.busy && c.critical);
        assert_eq!(c.patch_summary.as_ref().unwrap().total, 1);
        assert_eq!(c.statuses.get(&b).map(String::as_str), Some("正在安装…"));
        assert!(!c.statuses.contains_key(&a));
        assert!(
            c.patch_install_plan.is_none(),
            "A's Encore selection must not start an Encore plan for B"
        );
        c.close();
        let deadline = Instant::now() + Duration::from_secs(5);
        while c.critical && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
            c.events();
        }
        assert!(!c.critical);
        c.tick_close();
        assert!(!dir.path().join("A").exists() && !dir.path().join("B").exists());
    }
    #[test]
    fn rescan_folds_legacy_entries_and_keeps_parameters_and_old_cleanup_path() {
        let (dir, mut c) = controller();
        let root = dir.path().join("steamapps").join("common").join("Signal");
        let renderer = root
            .join("SignalGame")
            .join("Binaries")
            .join("Win64")
            .join("Signal-Win64-Shipping.exe");
        let old_launcher = root.join("Signal.exe");
        let old_tool = root.join("tools").join("SignalHelper.exe");
        std::fs::create_dir_all(renderer.parent().unwrap()).unwrap();
        std::fs::create_dir_all(old_tool.parent().unwrap()).unwrap();
        std::fs::create_dir_all(root.join(core::OWN)).unwrap();
        let renderer = renderer.to_string_lossy().into_owned();
        let old_launcher = old_launcher.to_string_lossy().into_owned();
        let old_tool = old_tool.to_string_lossy().into_owned();
        c.games = vec![
            Game {
                exe: old_launcher.clone(),
                root: root.to_string_lossy().into_owned(),
                extra: [(
                    "preset_options_v2".into(),
                    json!({"upstream-0.3.5-310-9":{"logging_level":"3"}}),
                )]
                .into_iter()
                .collect(),
                ..Default::default()
            },
            Game {
                exe: old_tool.clone(),
                root: root.to_string_lossy().into_owned(),
                ..Default::default()
            },
        ];
        c.focus = Some(old_launcher.clone());
        c.selected.insert(old_launcher.clone());
        c.disk_presets.insert(
            (old_launcher.clone(), "upstream-0.3.5-310-9".into()),
            BTreeMap::from([("logging_level".into(), "3".into())]),
        );
        c.merge_scan(vec![Game {
            exe: renderer.clone(),
            root: root.to_string_lossy().into_owned(),
            title: "Signal".into(),
            targets: vec![renderer.clone()],
            reasons: vec!["Steam 已安装游戏".into()],
            ..Default::default()
        }]);
        assert_eq!(c.games.len(), 1);
        assert_eq!(c.focus.as_deref(), Some(renderer.as_str()));
        assert_eq!(c.selected, BTreeSet::from([renderer.clone()]));
        assert_eq!(c.target_games().len(), 1);
        assert_eq!(c.patch_targets(false), BTreeSet::from([renderer.clone()]));
        assert_eq!(
            c.patch_targets(true),
            BTreeSet::from([renderer.clone(), old_launcher.clone()])
        );
        assert!(!c.games[0].cleanup_only.contains(&old_tool));
        assert_eq!(
            c.games[0].extra["preset_options_v2"]["upstream-0.3.5-310-9"]["logging_level"],
            "3"
        );
        assert!(
            c.disk_presets
                .contains_key(&(renderer, "upstream-0.3.5-310-9".into()))
        );
        c.close();
        c.tick_close();
    }
    #[test]
    fn one_game_card_expands_to_verified_rendering_directories() {
        let (_dir, mut c) = controller();
        c.games = vec![Game {
            exe: "C:/Games/Game/Binaries/Win64/Game-Win64-Shipping.exe".into(),
            targets: vec![
                "C:/Games/Game/Binaries/Win64/Game-Win64-Shipping.exe".into(),
                "C:/Games/Game/Binaries/Win64DX12/Game-Win64-Shipping.exe".into(),
            ],
            cleanup_only: vec!["C:/Games/Game/OldLauncher.exe".into()],
            ..Default::default()
        }];
        c.focus = Some(c.games[0].exe.clone());
        assert_eq!(c.target_games().len(), 1);
        assert_eq!(c.patch_targets(false).len(), 2);
        assert_eq!(c.patch_targets(true).len(), 3);
        c.close();
        c.tick_close();
    }
    #[test]
    fn manual_add_in_an_existing_deployment_directory_does_not_duplicate_the_card() {
        let (dir, mut c) = controller();
        let first_dir = dir.path().join("Game/Binaries/Win64");
        let second_dir = dir.path().join("Game/Binaries/Win64DX12");
        let first = first_dir
            .join("Game-Win64-Shipping.exe")
            .display()
            .to_string();
        let alternate = first_dir.join("Game-DX12.exe").display().to_string();
        let second = second_dir.join("Game-DX12.exe").display().to_string();
        c.games = vec![Game {
            exe: first.clone(),
            targets: vec![first.clone(), second.clone()],
            ..Default::default()
        }];
        c.merge(vec![Game {
            exe: alternate,
            ..Default::default()
        }]);
        assert_eq!(c.games.len(), 1);
        c.focus = Some(first);
        assert_eq!(
            c.patch_targets(false),
            BTreeSet::from([c.games[0].exe.clone(), second])
        );
        c.close();
        c.tick_close();
    }
    #[test]
    fn batch_targets_process_a_shared_directory_only_once() {
        let (dir, mut c) = controller();
        let common = dir.path().join("Game/Binaries/Win64");
        let first = common.join("Game.exe").display().to_string();
        let second = common.join("Game-DX12.exe").display().to_string();
        c.games = vec![
            Game {
                exe: first.clone(),
                ..Default::default()
            },
            Game {
                exe: second.clone(),
                ..Default::default()
            },
        ];
        c.selected = BTreeSet::from([first.clone(), second]);
        for clean in [false, true] {
            c.request_checked_patch(clean);
            assert_eq!(
                c.pending_patch.as_ref().unwrap().targets,
                BTreeSet::from([first.clone()])
            );
            c.cancel_patch();
        }
        c.close();
        c.tick_close();
    }
    #[test]
    fn partial_group_status_cannot_enable_parameter_application() {
        let (dir, mut c) = controller();
        let first = dir.path().join("Game/Win64/Game.exe").display().to_string();
        let second = dir
            .path()
            .join("Game/Win64DX12/Game.exe")
            .display()
            .to_string();
        c.games = vec![Game {
            exe: first.clone(),
            targets: vec![first.clone(), second],
            ..Default::default()
        }];
        c.focus = Some(first.clone());
        c.disk_presets.insert(
            (first.clone(), c.cloud_scheme()),
            BTreeMap::from([("logging_level".into(), "1".into())]),
        );
        c.statuses
            .insert(first.clone(), "已部署 1/2 个目录，请检查未完成项".into());
        assert!(!c.can_apply_parameters());
        let scheme = c.cloud_scheme();
        c.deployments.insert(first.clone(), {
            let mut snapshot = rtx_fg_manager::deployment::Snapshot::default();
            snapshot.total = 2;
            snapshot.installed = 1;
            snapshot.common = Some((scheme.clone(), vec!["version.dll".into()], None));
            snapshot
        });
        assert!(!c.can_apply_parameters());
        c.statuses.insert(first.clone(), "已部署 2/2 个目录".into());
        c.deployments.get_mut(&first).unwrap().installed = 2;
        assert!(c.can_apply_parameters());
        c.deployments.get_mut(&first).unwrap().common = None;
        assert!(!c.can_apply_parameters());
        c.close();
        c.tick_close();
    }
    #[test]
    fn rescan_does_not_migrate_another_unreal_project_into_cleanup_only() {
        let (dir, mut c) = controller();
        let root = dir.path().join("Steam/steamapps/common/Collection");
        let first = root.join("First/Binaries/Win64/First-Win64-Shipping.exe");
        let second = root.join("Second/Binaries/Win64/Second-Win64-Shipping.exe");
        std::fs::create_dir_all(root.join("Engine")).unwrap();
        std::fs::create_dir_all(first.parent().unwrap()).unwrap();
        std::fs::create_dir_all(second.parent().unwrap()).unwrap();
        std::fs::write(second.parent().unwrap().join(core::INI), b"[Runtime]\n").unwrap();
        assert_ne!(
            scanner::installation_root(&first),
            scanner::installation_root(&second)
        );
        let first = first.display().to_string();
        let second = second.display().to_string();
        c.games = vec![Game {
            exe: first.clone(),
            root: root.display().to_string(),
            targets: vec![first.clone(), second.clone()],
            ..Default::default()
        }];
        c.merge_scan(vec![
            Game {
                exe: first.clone(),
                root: root.join("First").display().to_string(),
                targets: vec![first.clone()],
                ..Default::default()
            },
            Game {
                exe: second.clone(),
                root: root.join("Second").display().to_string(),
                targets: vec![second],
                ..Default::default()
            },
        ]);
        assert_eq!(c.games.len(), 2);
        assert!(c.games[0].cleanup_only.is_empty());
        c.close();
        c.tick_close();
    }
    #[test]
    fn rescan_removes_old_steam_client_false_positives_but_keeps_manual_entries() {
        let (dir, mut c) = controller();
        let steam = dir.path().join("Steam");
        std::fs::create_dir_all(steam.join("steamapps")).unwrap();
        let steam_exe = steam.join("steam.exe").to_string_lossy().into_owned();
        let manually_added = steam.join("tools.exe").to_string_lossy().into_owned();
        c.games = vec![
            Game {
                exe: steam_exe.clone(),
                reasons: vec!["旧扫描误报".into()],
                ..Default::default()
            },
            Game {
                exe: manually_added.clone(),
                ..Default::default()
            },
        ];
        c.focus = Some(steam_exe.clone());
        c.selected.insert(steam_exe.clone());
        c.merge_scan(vec![]);
        assert_eq!(c.games.len(), 1);
        assert_eq!(c.games[0].exe, manually_added);
        assert!(c.focus.is_none() && c.selected.is_empty());
        c.close();
        c.tick_close();
    }
    #[test]
    fn forget_batch_preserves_patch_files_and_rejects_stale_status() {
        let (dir, mut c) = controller();
        let mut paths = BTreeSet::new();
        for name in ["a.exe", "b.exe"] {
            let p = dir.path().join(name);
            std::fs::write(&p, b"game sentinel").unwrap();
            paths.insert(p.display().to_string());
        }
        let patch = dir.path().join("version.dll");
        std::fs::write(&patch, b"patch sentinel").unwrap();
        c.games = paths
            .iter()
            .map(|exe| Game {
                exe: exe.clone(),
                ..Default::default()
            })
            .collect();
        c.selected = paths.clone();
        c.focus = paths.first().cloned();
        let old_epoch = c.status_epoch;
        c.forget(&paths);
        c.channel.send(Event::Statuses(
            old_epoch,
            paths
                .iter()
                .map(|p| (p.clone(), "已部署 NATIVE_SM86 / version.dll".into()))
                .collect(),
        ));
        c.events();
        assert!(
            c.games.is_empty()
                && c.selected.is_empty()
                && c.focus.is_none()
                && c.statuses.is_empty()
        );
        for p in paths {
            assert_eq!(std::fs::read(p).unwrap(), b"game sentinel");
        }
        assert_eq!(std::fs::read(patch).unwrap(), b"patch sentinel");
        assert_eq!(c.state["games"], json!([]));
        c.close();
        c.tick_close();
    }
    #[test]
    fn batch_confirmation_is_numbered_frozen_and_cancellable() {
        let (_dir, mut c) = controller();
        c.games = ["A.exe", "B.exe", "C.exe"]
            .into_iter()
            .map(|exe| Game {
                exe: exe.into(),
                ..Default::default()
            })
            .collect();
        c.selected = BTreeSet::from(["A.exe".into(), "B.exe".into()]);
        for clean in [false, true] {
            c.request_checked_patch(clean);
            assert!(!c.busy && !c.critical);
            assert_eq!(
                c.confirm.as_deref(),
                Some(if clean { "clean_batch" } else { "deploy_batch" })
            );
            c.selected = BTreeSet::from(["C.exe".into()]);
            assert_eq!(c.pending_patch_list(), "1. A.exe\n\n2. B.exe");
            c.cancel_patch();
            assert!(c.pending_patch.is_none() && c.confirm.is_none());
            c.selected = BTreeSet::from(["A.exe".into(), "B.exe".into()]);
        }
        c.close();
        c.tick_close();
    }
    #[test]
    fn upstream_options_are_independent_per_game_and_validated() {
        let (_dir, mut c) = controller();
        c.games = ["A.exe", "B.exe"]
            .into_iter()
            .map(|exe| Game {
                exe: exe.into(),
                ..Default::default()
            })
            .collect();
        c.set_game_option("A.exe", "max_generated_frames", "5");
        c.set_game_option("A.exe", "preset", "B");
        c.set_game_option("A.exe", "logging_level", "2");
        c.set_game_option("A.exe", "optimized", "0");
        let a = c.preset_values("A.exe");
        assert_eq!(a["max_generated_frames"], "5");
        assert_eq!(a["preset"], "B");
        assert_eq!(a["logging_level"], "2");
        assert_eq!(a["optimized"], "0");
        assert_eq!(
            c.preset_values("B.exe"),
            rtx_fg_manager::presets::defaults(
                &c.parameter_profile(),
                &c.catalog.scheme_policies[&c.cloud_scheme()].defaults
            )
        );
        c.set_game_option("A.exe", "max_generated_frames", "99");
        assert_eq!(c.preset_values("A.exe"), a);
        c.close();
        c.tick_close();
    }
    #[test]
    #[ignore = "requires an isolated staged 0.4.1 bundle cache; never runs a game"]
    fn cached_041_fresh_install_and_uninstall_do_not_replay_040_snapshot() -> Result<()> {
        let cache = std::env::var("LOCALAPPDATA")?;
        anyhow::ensure!(
            cache.contains("isolated-appdata"),
            "Use an isolated bundle cache"
        );
        let (data, mut c) = controller();
        let game_dir = tempfile::tempdir()?;
        let path = game_dir.path().join("FixtureGame.exe");
        std::fs::copy(std::env::current_exe()?, &path)?;
        let exe = path.to_string_lossy().into_owned();
        let scheme = rtx_fg_manager::upstream040::SCHEME;
        let old = rtx_fg_manager::presets::defaults("upstream040", &BTreeMap::new());
        c.games = vec![Game {
            exe: exe.clone(),
            extra: [("preset_options_v2".into(), json!({scheme:old}))]
                .into_iter()
                .collect(),
            ..Default::default()
        }];
        c.focus = Some(exe.clone());
        c.set_selection(scheme.into(), 1, vec!["version.dll".into()]);
        let finish = |c: &mut Controller| -> Result<()> {
            let deadline = Instant::now() + Duration::from_secs(90);
            while c.busy || c.refresh_busy || !c.preset_reads.is_empty() {
                c.events();
                anyhow::ensure!(Instant::now() < deadline, "operation timed out");
                std::thread::sleep(Duration::from_millis(10));
            }
            anyhow::ensure!(c.warning.is_none(), "{:?}", c.warning);
            Ok(())
        };
        // No refresh is delivered before this click: exercise the worker guard.
        assert_eq!(c.preset_values(&exe)["optimized"], "2");
        c.perform(false, BTreeSet::from([exe.clone()]));
        finish(&mut c)?;
        let config = game_dir.path().join(core::INI);
        assert_eq!(
            rtx_fg_manager::upstream040::read_041(&std::fs::read(&config)?)?["optimized"],
            "1"
        );
        // Preserve a real user's existing installation choice.
        let context = c.preset_context(&exe);
        core::apply_parameters_at(
            &core::DeploymentTarget::for_game(&path),
            &context,
            &BTreeMap::from([("optimized".into(), "2".into())]),
        )?;
        c.perform(false, BTreeSet::from([exe.clone()]));
        finish(&mut c)?;
        assert_eq!(
            rtx_fg_manager::upstream040::read_041(&std::fs::read(&config)?)?["optimized"],
            "2"
        );
        c.perform(true, BTreeSet::from([exe.clone()]));
        finish(&mut c)?;
        assert!(!config.exists());
        assert_eq!(c.preset_values(&exe)["optimized"], "1");
        c.perform(false, BTreeSet::from([exe.clone()]));
        finish(&mut c)?;
        assert_eq!(
            rtx_fg_manager::upstream040::read_041(&std::fs::read(&config)?)?["optimized"],
            "1"
        );
        c.perform(true, BTreeSet::from([exe.clone()]));
        finish(&mut c)?;
        assert!(!config.exists());
        assert!(data.path().exists());
        c.close();
        c.tick_close();
        Ok(())
    }
    #[test]
    fn uninstalled_all_schemes_forget_applied_snapshots_and_keep_other_games() {
        let (_dir, mut c) = controller();
        let exe = "Uninstalled.exe";
        let other = "StillInstalled.exe";
        c.games = vec![
            Game {
                exe: exe.into(),
                ..Default::default()
            },
            Game {
                exe: other.into(),
                ..Default::default()
            },
        ];
        let policies = c.catalog.scheme_policies.clone();
        for (scheme, policy) in &policies {
            let mut values =
                rtx_fg_manager::presets::defaults(&policy.parameter_profile, &policy.defaults);
            let changed = rtx_fg_manager::presets::parameters(&policy.parameter_profile)
                .into_iter()
                .find_map(|p| {
                    p.choices
                        .iter()
                        .find(|(v, _)| values.get(p.key).is_some_and(|old| old != v))
                        .map(|(v, _)| (p.key.to_owned(), (*v).to_owned()))
                })
                .expect("each supported protocol has an editable parameter");
            values.insert(changed.0, changed.1);
            for game in [exe, other] {
                c.channel.send(Event::PresetApplied(
                    game.into(),
                    scheme.clone(),
                    values.clone(),
                ));
            }
        }
        c.events();
        let untouched = c.games[1].extra.clone();
        c.channel.send(Event::Deployments(
            c.status_epoch,
            exe.into(),
            Box::new({
                let mut snapshot = rtx_fg_manager::deployment::Snapshot::default();
                snapshot.status = "未部署".into();
                snapshot.total = 1;
                snapshot
            }),
        ));
        c.events();
        for (scheme, policy) in &policies {
            let mut expected =
                rtx_fg_manager::presets::defaults(&policy.parameter_profile, &policy.defaults);
            if policy.parameter_profile == rtx_fg_manager::encore::PROFILE {
                // The catalog's top-level defaults deliberately remain readable
                // by older managers. A new install uses the selected release.
                expected = rtx_fg_manager::encore::defaults_for_version(Some(
                    c.catalog.selected(scheme).release(),
                ));
                expected.insert("menuLanguage".into(), "zh-CN".into());
            }
            rtx_fg_manager::presets::Context::new(scheme, policy, std::path::Path::new(exe))
                .normalize(&mut expected);
            assert_eq!(
                c.preset_values_for(exe, scheme),
                expected,
                "stale applied snapshot for {scheme}"
            );
        }
        assert_eq!(
            c.games[1].extra, untouched,
            "another game's preferences changed"
        );
        c.close();
        c.tick_close();
    }
    #[test]
    fn uninstalled_dlssg_uses_current_defaults_without_deleting_preferences() {
        let (_dir, mut c) = controller();
        let scheme = rtx_fg_manager::upstream040::SCHEME;
        let fallback = "dlssg-0.4.2-stock-compat";
        let suspended = "retired-legacy-profile";
        assert!(!c.catalog.scheme_policies.contains_key(suspended));
        let exe = "A.exe";
        let old = rtx_fg_manager::presets::defaults("upstream040", &BTreeMap::new());
        c.games = vec![Game {
            exe: exe.into(),
            title: "My game".into(),
            extra: [
                (
                    "preset_options_v2".into(),
                    json!({scheme:old, fallback:{"optimized":"2"}, suspended:{"optimized":"2"}}),
                ),
                ("preset_options".into(), json!({"upstream040":old})),
                ("preset_dirty".into(), json!({scheme:false})),
            ]
            .into_iter()
            .collect(),
            ..Default::default()
        }];
        c.focus = Some(exe.into());
        c.disk_presets
            .insert((exe.into(), scheme.into()), old.clone());
        c.disk_profiles.insert(
            (exe.into(), scheme.into()),
            (c.status_epoch, "upstream040".into()),
        );
        c.channel.send(Event::Deployments(
            c.status_epoch,
            exe.into(),
            Box::new({
                let mut s = rtx_fg_manager::deployment::Snapshot::default();
                s.status = "未部署".into();
                s.total = 1;
                s
            }),
        ));
        c.events();
        assert_eq!(
            c.parameter_profile(),
            rtx_fg_manager::upstream040::PROFILE_043
        );
        assert_eq!(c.preset_values(exe)["optimized"], "1");
        assert_eq!(c.preset_values(exe)["preset"], "A");
        assert_eq!(c.preset_values(exe)["xess_hudless"], "Auto");
        assert_eq!(c.preset_values(exe)["rr_mode"], "Off");
        assert_eq!(c.games[0].title, "My game");
        assert_eq!(
            c.games[0].extra["preset_options_v2"][fallback]["optimized"],
            "1"
        );
        assert_eq!(
            c.games[0].extra["preset_options_v2"][suspended]["optimized"],
            "2"
        );
        c.save();
        let persisted = c.state.clone();
        c.close();
        c.tick_close();
        let restart_dir = tempfile::tempdir().unwrap();
        let mut restarted = Controller::new(
            restart_dir.path().into(),
            persisted,
            None,
            Some(restart_dir.path().join("smoke.json")),
        );
        restarted.focus = Some(exe.into());
        assert_eq!(restarted.preset_values(exe)["optimized"], "1");
        assert_eq!(
            restarted.games[0].extra["preset_options_v2"][suspended]["optimized"],
            "2"
        );
        restarted.close();
        restarted.tick_close();
    }

    #[test]
    fn delta_six_x_choices_follow_installed_entry_revision_in_every_directory() {
        let (_dir, mut c) = controller();
        let scheme = cloud::DELTA_041_SCHEME;
        let exe = "C:/Games/DeltaForce/Binaries/Win64/DeltaForceClient-Win64-Shipping.exe";
        let mut policy = c.catalog.scheme_policies[rtx_fg_manager::upstream040::SCHEME].clone();
        policy.parameter_profile = rtx_fg_manager::upstream040::PROFILE_041.into();
        policy
            .capabilities
            .insert(rtx_fg_manager::delta::CAPABILITY.into());
        policy
            .capabilities
            .insert(rtx_fg_manager::delta::SIX_X_CAPABILITY.into());
        c.catalog.scheme_policies.insert(scheme.into(), policy);
        assert!(
            c.parameter_policy(exe, scheme)
                .capabilities
                .contains(rtx_fg_manager::delta::SIX_X_CAPABILITY)
        );
        for versions in [
            vec!["0.4.1"],
            vec![rtx_fg_manager::delta::SIX_X_VERSION],
            vec!["0.4.1", rtx_fg_manager::delta::SIX_X_VERSION],
        ] {
            let mut installed = rtx_fg_manager::deployment::Snapshot::default();
            installed.schemes.insert(scheme.into());
            installed.parameter_versions.insert(
                scheme.into(),
                versions.iter().map(|v| v.to_string()).collect(),
            );
            c.deployments.insert(exe.into(), installed);
            let actual = c
                .parameter_policy(exe, scheme)
                .capabilities
                .contains(rtx_fg_manager::delta::SIX_X_CAPABILITY);
            assert_eq!(actual, versions == [rtx_fg_manager::delta::SIX_X_VERSION]);
        }
        c.close();
        c.tick_close();
    }
    #[test]
    fn uninstalled_041_preserves_current_explicit_choices_and_discard_baseline() {
        let (_dir, mut c) = controller();
        let scheme = rtx_fg_manager::upstream040::SCHEME;
        let exe = "A.exe";
        c.games = vec![Game {
            exe: exe.into(),
            ..Default::default()
        }];
        c.focus = Some(exe.into());
        c.set_game_option(exe, "optimized", "2");
        for _ in 0..2 {
            c.channel.send(Event::Deployments(
                c.status_epoch,
                exe.into(),
                Box::new({
                    let mut s = rtx_fg_manager::deployment::Snapshot::default();
                    s.status = "未部署".into();
                    s.total = 1;
                    s
                }),
            ));
            c.events();
            assert_eq!(c.preset_values(exe)["optimized"], "2");
            assert!(c.preset_dirty(exe));
        }
        c.discard_presets(Some((exe, scheme)));
        assert_eq!(c.preset_values(exe)["optimized"], "1");
        assert!(!c.preset_dirty(exe));
        c.close();
        c.tick_close();
    }
    #[test]
    fn installed_041_lossy_choice_is_not_reset_by_catalog_or_partial_cleanup() {
        let (_dir, mut c) = controller();
        let scheme = rtx_fg_manager::upstream040::SCHEME;
        let exe = "A.exe";
        c.games = vec![Game {
            exe: exe.into(),
            extra: [(
                "preset_options_v2".into(),
                json!({scheme:{"optimized":"2"}}),
            )]
            .into_iter()
            .collect(),
            ..Default::default()
        }];
        c.focus = Some(exe.into());
        for status in ["已部署", "部分已部署", "需检查", "补丁已移除，缓存待清理"]
        {
            c.channel.send(Event::Deployments(
                c.status_epoch,
                exe.into(),
                Box::new({
                    let mut s = rtx_fg_manager::deployment::Snapshot::default();
                    s.status = status.into();
                    s.total = 2;
                    s.installed = 1;
                    s.parameter_profiles =
                        BTreeMap::from([(scheme.into(), BTreeSet::from(["upstream041".into()]))]);
                    s
                }),
            ));
            c.events();
            assert_eq!(c.preset_values(exe)["optimized"], "2", "{status}");
        }
        c.close();
        c.tick_close();
    }
    #[test]
    fn installed_040_profile_survives_new_041_catalog_and_draft_discard() {
        let (_dir, mut c) = controller();
        let scheme = rtx_fg_manager::upstream040::SCHEME.to_owned();
        let exe = "A.exe".to_owned();
        c.catalog
            .scheme_policies
            .get_mut(&scheme)
            .unwrap()
            .parameter_profile = "upstream041".into();
        c.games = vec![Game {
            exe: exe.clone(),
            ..Default::default()
        }];
        c.focus = Some(exe.clone());
        let values = rtx_fg_manager::presets::defaults("upstream040", &BTreeMap::new());
        let ticket = c.begin_preset_read(&exe).unwrap();
        c.channel.send(Event::PresetRead {
            exe: exe.clone(),
            profile: Some("upstream040".into()),
            values: Some((scheme.clone(), values.clone())),
            running: false,
            ticket,
            consistent: true,
        });
        c.events();
        assert_eq!(c.parameter_profile(), "upstream040");
        assert_eq!(c.preset_values(&exe)["xess_hudless"], "1");
        c.set_game_option(&exe, "sr_mode", "On");
        assert_eq!(c.preset_values(&exe)["sr_mode"], "On");
        c.discard_presets(Some((&exe, &scheme)));
        assert_eq!(c.preset_values(&exe), values);
        c.close();
        c.tick_close();
    }
    #[test]
    fn legacy_035_settings_migrate_to_040_without_overwriting_scheme_values() {
        let (_dir, mut c) = controller();
        let scheme = c.catalog.default_scheme.clone();
        // A real historical download supplies the 0.4.0 INI contract.
        c.catalog = c.catalog.for_release(&scheme, "0.4.0").into_owned();
        assert_eq!(c.catalog.selected(&scheme).version, "0.4.0");
        c.games = vec![Game {
            exe: "A.exe".into(),
            extra: [(
                "preset_options".into(),
                json!({"upstream035":{
                    "max_generated_frames":"5", "optimized":"3", "preset":"B",
                    "logging_level":"2", "unknown_old_field":"keep only in old storage"
                }}),
            )]
            .into_iter()
            .collect(),
            ..Default::default()
        }];
        c.migrate_presets();
        let values = c.preset_values("A.exe");
        assert_eq!(values["max_generated_frames"], "5");
        assert_eq!(values["optimized"], "3");
        assert_eq!(values["preset"], "B");
        assert_eq!(values["logging_level"], "2");
        assert_eq!(values["sr_mode"], "Off");
        assert!(!values.contains_key("unknown_old_field"));
        c.set_game_option("A.exe", "max_generated_frames", "2");
        c.migrate_presets();
        assert_eq!(c.preset_values("A.exe")["max_generated_frames"], "2");
        assert_eq!(
            c.games[0].extra["preset_options"]["upstream035"]["max_generated_frames"],
            "5"
        );
        assert_eq!(
            c.games[0].extra["preset_options_v2"][&scheme]["max_generated_frames"],
            "2"
        );
        c.close();
        c.tick_close();
    }
    #[test]
    fn presets_do_not_leak_between_schemes_and_retired_selections_migrate() {
        let (_dir, mut c) = controller();
        c.games = vec![Game {
            exe: "A.exe".into(),
            ..Default::default()
        }];
        c.set_game_option("A.exe", "optimized", "3");
        c.set_game_option("A.exe", "max_generated_frames", "5");
        c.state["cloud_scheme"] = json!("native-0.2.6-experimental");
        assert_eq!(c.cloud_scheme(), c.catalog.default_scheme);
        c.state["cloud_scheme"] = json!("rtx40mfg-1.3.3-hf2");
        assert!(!c.preset_values("A.exe").contains_key("optimized"));
        c.state["cloud_scheme"] = json!("initial-rtx20");
        assert_eq!(c.cloud_scheme(), c.catalog.default_scheme);
        assert_eq!(c.preset_values("A.exe")["max_generated_frames"], "5");
        assert_eq!(c.state["cloud_scheme"], "initial-rtx20");
        c.state["proxies"] = json!(["winhttp.dll", "version.dll"]);
        assert_eq!(c.proxies(), vec!["version.dll"]);
        c.state["cloud_scheme"] = json!("upstream-0.3.1-310-9");
        assert_eq!(c.cloud_scheme(), c.catalog.default_scheme);
        assert_eq!(c.preset_values("A.exe")["optimized"], "3");
        assert_eq!(c.preset_values("A.exe")["max_generated_frames"], "5");
        c.set_game_option("A.exe", "reset", "");
        assert_eq!(c.preset_values("A.exe")["optimized"], "1");
        c.close();
        c.tick_close();
    }
    #[test]
    fn same_protocol_schemes_migrate_once_and_keep_dirty_values() {
        let (_dir, mut c) = controller();
        let original = c.catalog.default_scheme.clone();
        let extended = "rtxfg-0.3.5-dx12-vulkan";
        // Exercise the historical shared-0.3.5 settings migration explicitly;
        // the current default now has a different protocol (0.4.0).
        let original_policy = c.catalog.scheme_policies.get_mut(&original).unwrap();
        original_policy.parameter_profile = "upstream035".into();
        original_policy.defaults =
            rtx_fg_manager::presets::defaults("upstream035", &BTreeMap::new());
        let mut policy = c.catalog.scheme_policies[&original].clone();
        policy
            .capabilities
            .insert(rtx_fg_manager::delta::CAPABILITY.into());
        c.catalog.scheme_policies.insert(extended.into(), policy);
        let mut p = c.catalog.packages[0].clone();
        p.id = "delta-test-version".into();
        p.scheme_id = extended.into();
        c.catalog.packages.push(p);
        let exe = "C:/Games/DeltaForce/Binaries/Win64/DeltaForceClient-Win64-Shipping.exe";
        c.games = vec![Game {
            exe: exe.into(),
            extra: [(
                "preset_options".into(),
                json!({"upstream035":{"max_generated_frames":"5","optimized":"2"}}),
            )]
            .into_iter()
            .collect(),
            ..Default::default()
        }];
        c.migrate_presets();
        assert!(c.notice.is_some());
        c.notice = None;
        c.migrate_presets();
        assert!(c.notice.is_none());
        assert_eq!(c.preset_values(exe)["max_generated_frames"], "5");
        c.state["cloud_scheme"] = json!(extended);
        assert_eq!(c.preset_values(exe)["max_generated_frames"], "3");
        c.set_game_option(exe, "max_generated_frames", "2");
        let ticket = c.begin_preset_read(exe).unwrap();
        c.channel.send(Event::PresetRead {
            profile: None,
            exe: exe.into(),
            values: Some((
                extended.into(),
                BTreeMap::from([("max_generated_frames".into(), "1".into())]),
            )),
            running: false,
            ticket,
            consistent: true,
        });
        c.events();
        assert_eq!(c.preset_values(exe)["max_generated_frames"], "2");
        c.state["cloud_scheme"] = json!(original);
        assert_eq!(c.preset_values(exe)["max_generated_frames"], "5");
        c.state["cloud_scheme"] = json!(extended);
        c.channel.send(Event::PresetApplied(
            exe.into(),
            extended.into(),
            c.preset_values(exe),
        ));
        c.events();
        let ticket = c.begin_preset_read(exe).unwrap();
        c.channel.send(Event::PresetRead {
            profile: None,
            exe: exe.into(),
            values: Some((
                extended.into(),
                BTreeMap::from([("max_generated_frames".into(), "1".into())]),
            )),
            running: false,
            ticket,
            consistent: true,
        });
        c.events();
        assert_eq!(c.preset_values(exe)["max_generated_frames"], "1");
        c.running_games.insert(exe.into());
        c.set_game_option(exe, "max_generated_frames", "3");
        assert_eq!(c.preset_values(exe)["max_generated_frames"], "1");
        c.close();
        c.tick_close();
    }

    #[test]
    fn parameter_reads_cannot_cross_a_mutation_and_replace_its_applied_values() {
        let (directory, mut c) = controller();
        let exe = directory
            .path()
            .join("game.exe")
            .to_string_lossy()
            .into_owned();
        let scheme = c.cloud_scheme();
        c.games = vec![Game {
            exe: exe.clone(),
            ..Default::default()
        }];
        let mut applied = c.preset_values(&exe);
        applied.insert("max_generated_frames".into(), "2".into());
        let ticket = c.begin_preset_read(&exe).unwrap();
        c.status_epoch += 1; // apply_focused_parameters/perform invalidate it.
        c.busy = true;
        c.channel.send(Event::PresetApplied(
            exe.clone(),
            scheme.clone(),
            applied.clone(),
        ));
        c.channel.send(Event::PresetRead {
            profile: None,
            exe: exe.clone(),
            values: Some((
                scheme.clone(),
                BTreeMap::from([("max_generated_frames".into(), "1".into())]),
            )),
            running: false,
            ticket,
            consistent: true,
        });
        c.events();
        assert_eq!(c.disk_presets[&(exe.clone(), scheme)], applied);
        assert!(!c.preset_read_pending(&exe));
        c.inspect(exe.clone()); // Clicking a game while the write is still busy.
        assert!(!c.preset_read_pending(&exe));
        c.busy = false;
        c.inspect(exe.clone());
        assert!(c.preset_read_pending(&exe));
        c.close();
        c.tick_close();
    }

    #[test]
    fn cancelled_encore_probe_never_opens_choices_or_starts_installation() {
        let (_dir, mut c) = controller();
        c.begin_work("检查安装内容");
        let epoch = c.status_epoch;
        let paths = BTreeSet::from(["cancelled.exe".into()]);
        let plan = PatchInstallPlan {
            fingerprint: c.patch_options_fingerprint(&paths),
            paths,
            choices: vec![],
            opti_options: vec![],
            dlssg_options: vec![],
        };
        c.cancel.store(true, Ordering::Relaxed);
        c.channel.send(Event::InstallOptionsPrepared(Ok(plan)));
        c.channel.send(Event::Done);
        c.events();
        assert_eq!(c.status_epoch, epoch);
        assert!(!c.busy && c.patch_install_plan.is_none() && c.resume_install.is_none());
        assert_eq!(c.tasks.work.as_ref().unwrap().stage, "已取消");
        c.close();
        c.tick_close();
    }

    #[test]
    fn changed_catalog_invalidates_a_first_install_plan_before_any_write() {
        let (_dir, mut c) = controller();
        let paths = BTreeSet::from(["unchanged.exe".into()]);
        c.patch_install_plan = Some(PatchInstallPlan {
            fingerprint: c.patch_options_fingerprint(&paths),
            paths,
            choices: vec![],
            opti_options: vec![],
            dlssg_options: vec![],
        });
        c.catalog.revision.push_str("-new");
        assert!(
            c.confirm_patch_options(vec![], NativeSelections::default())
                .is_err()
        );
        assert!(!c.busy && c.encore_install_values.is_empty());
        c.close();
        c.tick_close();
    }
}
