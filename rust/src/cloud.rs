//! Cloud payloads: bounded downloads, validated archives and offline cache.
//! Network requests run only in controller workers, never in cleanup or rendering.
use crate::{assets, core};
mod opti_distribution;
mod releases;
use anyhow::{Context, Result, bail, ensure};
pub(crate) use releases::STOCK_042;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Cursor, Read},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

pub const DOMESTIC: &str = "https://api.gitcode.com/api/v5/repos/gcw_qWIjmve7/RTX-FG-Manager/raw/cloud/bundles/catalog.json?ref=main";
pub const GITHUB: &str =
    "https://raw.githubusercontent.com/pandaligx/RTX-FG-Manager/main/cloud/bundles/catalog.json";
pub const DELTA_SCHEME: &str = "rtxfg-0.3.5-dx12-vulkan";
/// Stable custom 0.4.x identity: upgrades preserve saved selections and shared
/// presets while the independently retained 0.3.5 fallback remains untouched.
pub const DELTA_041_SCHEME: &str = "rtxfg-0.4.1-dx12-vulkan";

fn source_name(url: &str) -> &'static str {
    match reqwest::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .as_deref()
    {
        Some("gitcode.com" | "api.gitcode.com" | "raw.gitcode.com") => "gitcode",
        Some("gitee.com") => "gitee",
        Some("github.com" | "raw.githubusercontent.com") => "github",
        _ => "domestic",
    }
}

fn delta_sm89(id: &str, policy: &Policy) -> bool {
    id == DELTA_SCHEME
        && policy.parameter_profile == "upstream035"
        && policy.capabilities.contains(crate::delta::CAPABILITY)
}
const LIMIT: u64 = 512 * 1024 * 1024;
fn valid_upstream_version(value: &str, version: &str) -> bool {
    static FORMAT: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    value.len() <= 100
        && value.split(['-', '+']).next() == Some(version)
        && FORMAT
            .get_or_init(|| regex::Regex::new(r"^[0-9]{1,4}\.[0-9]{1,4}\.[0-9]{1,4}(?:-[A-Za-z0-9]+(?:[.-][A-Za-z0-9]+)*)?(?:\+[A-Za-z0-9]+(?:[.-][A-Za-z0-9]+)*)?$").expect("package version pattern"))
            .is_match(value)
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct File {
    /// Shared, verified dependency inside a complete scheme archive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive_path: Option<String>,
    pub name: String,
    pub bytes: u64,
    pub sha256: String,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Package {
    pub id: String,
    pub scheme_id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, String>,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_version: Option<String>,
    pub backends: Vec<String>,
    pub proxy: String,
    pub archive: String,
    pub bytes: u64,
    pub sha256: String,
    pub files: Vec<File>,
    /// A logical entry inside a complete scheme archive. Only this directory
    /// is deployed; other loader variants in the ZIP remain in the cache.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub archive_prefix: String,
    #[serde(default)]
    pub component: bool,
    #[serde(default)]
    pub urls: BTreeMap<String, String>,
}
impl Package {
    fn download_file(&self) -> crate::transfer::DownloadFile {
        crate::transfer::DownloadFile::new(&self.sha256, self.bytes, self.label.clone())
    }
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Policy {
    pub gpu_paths: Vec<String>,
    pub max_selected_proxies: usize,
    pub ini_policy: String,
    #[serde(default)]
    pub parameter_profile: String,
    #[serde(default)]
    pub defaults: crate::presets::Values,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub capabilities: BTreeSet<String>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Source {
    pub base_url: String,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Catalog {
    #[serde(skip)]
    pub prefer_github: bool,
    pub schema: u32,
    pub revision: String,
    pub default_scheme: String,
    pub sources: BTreeMap<String, Source>,
    pub packages: Vec<Package>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub history: BTreeMap<String, Vec<std::sync::Arc<Vec<Package>>>>,
    pub scheme_policies: BTreeMap<String, Policy>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub skipped_schemes: BTreeMap<String, String>,
}
pub struct Prepared {
    pub backend: String,
    pub version: String,
    pub upstream_version: Option<String>,
    pub files: BTreeMap<String, Vec<u8>>,
    pub scheme_id: String,
    pub policy: Policy,
}

#[derive(Deserialize)]
pub struct CompactCatalog {
    pub schema: u32,
    pub revision: String,
    pub default_scheme: String,
    pub sources: BTreeMap<String, Source>,
    pub index: IndexLocation,
    pub schemes: Vec<CompactScheme>,
}
#[derive(Deserialize)]
pub struct IndexLocation {
    pub url: String,
    pub fallback_url: String,
    pub sha256: String,
    pub bytes: u64,
}
#[derive(Deserialize)]
pub struct CompactScheme {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub names: BTreeMap<String, String>,
    pub profile: String,
    #[serde(default)]
    pub min_manager_version: Option<String>,
    #[serde(default)]
    pub defaults: crate::presets::Values,
    pub archives: Vec<String>,
    #[serde(default)]
    pub release: Option<CompactRelease>,
    #[serde(default)]
    pub releases: Vec<CompactRelease>,
    /// Optional choices only. Never use a previous archive to choose the default.
    #[serde(default)]
    pub history: Vec<ArchivedRelease>,
    #[serde(default)]
    pub capabilities: BTreeSet<String>,
}
#[derive(Deserialize)]
pub struct ArchivedRelease {
    pub min_manager_version: String,
    pub archive: String,
}
/// Pre-4.3.37 clients read the base archive list. A newer file layout is
/// advertised separately so those clients can still install their known version.
#[derive(Deserialize)]
pub struct CompactRelease {
    pub min_manager_version: String,
    pub archives: Vec<String>,
    pub name: String,
    #[serde(default)]
    pub names: BTreeMap<String, String>,
}
impl CompactCatalog {
    pub fn expand(self, index: &[u8]) -> Result<Catalog> {
        self.expand_for_manager_version(index, crate::VERSION)
    }

    fn expand_for_manager_version(self, index: &[u8], manager_version: &str) -> Result<Catalog> {
        let manager_version = crate::updater::version(manager_version)?;
        ensure!(
            matches!(self.schema, 2 | 3) && !self.schemes.is_empty() && self.schemes.len() <= 32,
            "Invalid compact catalog"
        );
        ensure!(
            index.len() <= 1024 * 1024
                && index.len() as u64 == self.index.bytes
                && core::valid_hash(&self.index.sha256)
                && core::hash(index) == self.index.sha256,
            "Cloud index integrity mismatch"
        );
        #[derive(Deserialize)]
        struct Index {
            schema: u32,
            packages: Vec<Package>,
        }
        let index: Index = serde_json::from_slice(index)?;
        ensure!(
            matches!(index.schema, 1 | 2) && index.packages.len() <= 256,
            "Invalid cloud index"
        );
        let mut packages = Vec::new();
        let mut policies = BTreeMap::new();
        let mut history = BTreeMap::new();
        let mut skipped_schemes = BTreeMap::new();
        let mut scheme_ids = BTreeSet::new();
        for mut s in self.schemes {
            ensure!(
                !s.id.is_empty() && s.id.len() <= 150 && scheme_ids.insert(s.id.clone()),
                "Duplicate/invalid scheme"
            );
            let newer = s
                .min_manager_version
                .as_deref()
                .map(crate::updater::version)
                .transpose()?
                .is_some_and(|minimum| minimum > manager_version);
            if newer || crate::presets::validate(&s.profile, &BTreeMap::new()).is_err() {
                skipped_schemes.insert(s.id, "此方案需要更新管理器".into());
                continue;
            }
            let mut selected = None;
            for release in s.release.take().into_iter().chain(s.releases.drain(..)) {
                let minimum = crate::updater::version(&release.min_manager_version)?;
                if minimum <= manager_version
                    && selected.as_ref().is_none_or(|(other, _)| minimum > *other)
                {
                    selected = Some((minimum, release));
                }
            }
            if let Some((_, release)) = selected {
                s.archives = release.archives;
                s.name = release.name;
                s.names = release.names;
            }
            if manager_version >= [4, 3, 60] {
                ensure!(s.history.len() <= 64, "Too many archived releases");
                let mut choices = Vec::new();
                let mut seen = BTreeSet::new();
                for release in &s.history {
                    let minimum = crate::updater::version(&release.min_manager_version)?;
                    if minimum > manager_version {
                        continue;
                    }
                    let archive = &release.archive;
                    ensure!(
                        minimum >= [4, 3, 60]
                            && seen.insert(archive)
                            && !s.archives.contains(archive),
                        "Invalid previous release: {archive}"
                    );
                    let group: Vec<_> = index
                        .packages
                        .iter()
                        .filter(|p| &p.archive == archive)
                        .collect();
                    ensure!(
                        !group.is_empty() && group.iter().all(|p| p.scheme_id == s.id),
                        "Missing or ambiguous previous release: {archive}"
                    );
                    choices.push(std::sync::Arc::new(group.into_iter().cloned().collect()));
                }
                if !choices.is_empty() {
                    history.insert(s.id.clone(), choices);
                }
            }
            crate::presets::validate(&s.profile, &s.defaults)?;
            ensure!(
                !policies.contains_key(&s.id) && !s.archives.is_empty(),
                "Duplicate/empty scheme"
            );
            let (ini_policy, max_selected_proxies) = match s.profile.as_str() {
                crate::optiscaler_nr::PROFILE => ("optiscaler_nr", 1),
                crate::anr::PROFILE => ("anr_full", 1),
                crate::mfg_unlock::PROFILE => ("mfg_unlock_ini", 1),
                crate::mfg_unlock::x86::PROFILE => (crate::mfg_unlock::x86::PROFILE, 1),
                "initial" => ("initial", 1),
                crate::upstream040::PROFILE
                | crate::upstream040::PROFILE_041
                | crate::upstream040::PROFILE_043 => ("upstream040", 1),
                crate::rtxmfg::PROFILE => ("rtxmfg_json", 1),
                crate::transfusion::PROFILE => ("transfusion_json", 1),
                crate::encore::PROFILE => ("encore_json", 1),
                "native026" => ("native", 5),
                crate::presets::MFG_VULKAN => ("upstream_proxy", 1),
                _ => ("upstream_proxy", 6),
            };
            for name in &s.archives {
                let matches = index
                    .packages
                    .iter()
                    .filter(|p| &p.archive == name)
                    .collect::<Vec<_>>();
                ensure!(
                    !matches.is_empty()
                        && (matches.len() == 1
                            || matches
                                .iter()
                                .all(|p| !p.archive_prefix.is_empty() && p.scheme_id == s.id)),
                    "Missing or ambiguous archive: {name}"
                );
                for item in matches {
                    if crate::upstream040::is_profile(&s.profile)
                        && !item.component
                        && crate::upstream040::profile_for_version(Some(&item.version))
                            == crate::upstream040::PROFILE_043
                    {
                        s.profile = crate::upstream040::PROFILE_043.into();
                    }
                    let mut p = item.clone();
                    p.scheme_id = s.id.clone();
                    p.label = s.name.clone();
                    p.labels = s.names.clone();
                    packages.push(p);
                }
            }
            policies.insert(
                s.id,
                Policy {
                    gpu_paths: if s.profile == crate::rtxmfg::PROFILE {
                        vec!["SM89".into()]
                    } else if matches!(
                        s.profile.as_str(),
                        crate::transfusion::PROFILE
                            | crate::encore::PROFILE
                            | crate::anr::PROFILE
                            | crate::mfg_unlock::PROFILE
                            | crate::mfg_unlock::x86::PROFILE
                            | crate::optiscaler_nr::PROFILE
                    ) {
                        vec!["SM75".into(), "SM86".into(), "SM89".into()]
                    } else {
                        vec!["SM75".into(), "SM86".into()]
                    },
                    max_selected_proxies,
                    ini_policy: ini_policy.into(),
                    parameter_profile: s.profile,
                    defaults: s.defaults,
                    capabilities: s.capabilities,
                },
            );
        }
        ensure!(
            !packages.is_empty(),
            "No compatible schemes; update the manager"
        );
        let default_scheme = if policies.contains_key(&self.default_scheme) {
            self.default_scheme
        } else {
            ensure!(
                skipped_schemes.contains_key(&self.default_scheme),
                "Missing default scheme"
            );
            packages[0].scheme_id.clone()
        };
        let mut c = Catalog {
            prefer_github: false,
            schema: self.schema,
            revision: self.revision,
            default_scheme,
            sources: self.sources,
            packages,
            history,
            scheme_policies: policies,
            skipped_schemes,
        };
        c.enable_legacy_delta_sm89();
        c.validate()?;
        Ok(c)
    }
}
fn safe_url(value: &str) -> Result<reqwest::Url> {
    crate::transfer::validate_url(value, crate::transfer::UrlPolicy::Cloud)
}
impl Catalog {
    /// A stale mirror/cache must not replace the newer resources shipped with
    /// this manager. Explicitly removed/unsupported schemes remain removed.
    pub fn retain_bundled_versions(&mut self) {
        retain_newer_baseline(self, &bundled());
    }
    pub fn validate(&self) -> Result<()> {
        self.validate_current()?;
        self.validate_history()
    }
    fn validate_current(&self) -> Result<()> {
        ensure!(
            matches!(self.schema, 2 | 3) && !self.packages.is_empty() && self.packages.len() <= 256,
            "Unsupported cloud catalog"
        );
        ensure!(
            self.scheme_policies.contains_key(&self.default_scheme),
            "Missing default scheme"
        );
        ensure!(
            self.packages
                .iter()
                .any(|p| p.scheme_id == self.default_scheme),
            "Default scheme has no packages"
        );
        for name in ["domestic", "github"] {
            let url = &self
                .sources
                .get(name)
                .context("Missing cloud source")?
                .base_url;
            safe_url(url)?;
            ensure!(url.ends_with('/'), "Cloud base URL must end in /");
        }
        let mut ids = BTreeSet::new();
        let mut routes = BTreeSet::new();
        for p in &self.packages {
            ensure!(
                p.archive_prefix.is_empty()
                    || (p.archive_prefix.len() <= 150
                        && p.archive_prefix
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
                        && p.archive_prefix != "."
                        && p.archive_prefix != ".."),
                "Invalid archive prefix"
            );
            let policy = self
                .scheme_policies
                .get(&p.scheme_id)
                .context("Missing scheme policy")?;
            crate::presets::validate(&policy.parameter_profile, &policy.defaults)?;
            if policy.parameter_profile == crate::presets::MFG_VULKAN {
                ensure!(
                    p.proxy == "version.dll" && policy.max_selected_proxies == 1,
                    "MFG Vulkan sm86-7 provides only version.dll"
                );
            }
            ensure!(
                policy.capabilities.len() <= 16
                    && policy
                        .capabilities
                        .iter()
                        .all(|c| !c.is_empty() && c.len() <= 64),
                "Invalid scheme capabilities"
            );
            ensure!(
                !policy.capabilities.contains(crate::delta::CAPABILITY)
                    || policy.parameter_profile == "upstream035"
                    || (p.scheme_id == DELTA_041_SCHEME
                        && crate::upstream040::is_modern(&policy.parameter_profile)),
                "Delta capability requires a supported custom protocol"
            );
            ensure!(
                !policy.capabilities.contains(crate::delta::SIX_X_CAPABILITY)
                    || (p.scheme_id == DELTA_041_SCHEME
                        && crate::upstream040::is_modern(&policy.parameter_profile)
                        && policy.capabilities.contains(crate::delta::CAPABILITY)
                        && crate::delta::supports_six_x(
                            p.upstream_version.as_deref().unwrap_or(&p.version)
                        )),
                "Delta 6X capability requires its matching custom entry revision"
            );
            ensure!(
                match policy.parameter_profile.as_str() {
                    crate::optiscaler_nr::PROFILE =>
                        p.scheme_id == crate::optiscaler_nr::SCHEME
                            && policy.ini_policy == "optiscaler_nr"
                            && policy.max_selected_proxies == 1
                            && p.proxy == "dxgi.dll"
                            && p.backends == [crate::optiscaler_nr::BACKEND],
                    crate::mfg_unlock::x86::PROFILE =>
                        p.scheme_id == crate::mfg_unlock::x86::SCHEME
                            && policy.ini_policy == crate::mfg_unlock::x86::PROFILE
                            && policy.max_selected_proxies == 1
                            && p.proxy == "d3d9.dll"
                            && p.version == crate::mfg_unlock::x86::VERSION
                            && p.release() == p.version
                            && p.backends == [crate::mfg_unlock::x86::BACKEND],
                    crate::mfg_unlock::PROFILE =>
                        crate::mfg_unlock::supported(p.release())
                            && p.scheme_id == crate::mfg_unlock::SCHEME
                            && policy.ini_policy == "mfg_unlock_ini"
                            && policy.max_selected_proxies == 1
                            && p.proxy == "dxgi.dll"
                            && p.backends == [crate::mfg_unlock::BACKEND],
                    crate::anr::PROFILE =>
                        policy.ini_policy == "anr_full"
                            && policy.max_selected_proxies == 1
                            && crate::anr::PROXIES.contains(&p.proxy.as_str())
                            && p.backends == [crate::anr::BACKEND],
                    "initial" => policy.ini_policy == "initial",
                    crate::upstream040::PROFILE
                    | crate::upstream040::PROFILE_041
                    | crate::upstream040::PROFILE_043 =>
                        policy.ini_policy == "upstream040"
                            && policy.max_selected_proxies == 1
                            && p.backends == [crate::upstream040::BACKEND],
                    crate::encore::PROFILE =>
                        policy.ini_policy == "encore_json"
                            && policy.max_selected_proxies == 1
                            && crate::encore::ENTRIES.contains(&p.proxy.as_str())
                            && (p.proxy == "version.dll"
                                || (self.schema == 3
                                    && policy.capabilities.contains("encore_dedicated_entries")))
                            && p.backends == [crate::encore::BACKEND]
                            && policy.gpu_paths == ["SM75", "SM86", "SM89"],
                    crate::transfusion::PROFILE =>
                        policy.ini_policy == "transfusion_json"
                            && policy.max_selected_proxies == 1
                            && crate::transfusion::PROXIES.contains(&p.proxy.as_str())
                            && policy.gpu_paths == ["SM75", "SM86", "SM89"],
                    crate::rtxmfg::PROFILE =>
                        policy.ini_policy == "rtxmfg_json"
                            && policy.max_selected_proxies == 1
                            && p.proxy == "version.dll"
                            && policy.gpu_paths == ["SM89"],
                    "native026" => policy.ini_policy == "native",
                    _ => policy.ini_policy == "upstream_proxy",
                },
                "Parameter/backend mismatch"
            );
            ensure!(
                !p.label.is_empty() && p.label.len() <= 200 && ids.insert(&p.id),
                "Duplicate or invalid cloud package"
            );
            crate::updater::version(&p.version)?;
            if let Some(upstream) = &p.upstream_version {
                ensure!(
                    valid_upstream_version(upstream, &p.version),
                    "Invalid upstream package version"
                );
            }
            for (source, url) in &p.urls {
                ensure!(
                    ["domestic", "github", "gitee"].contains(&source.as_str()),
                    "Unknown package source"
                );
                safe_url(url)?;
            }
            if crate::upstream040::is_profile(&policy.parameter_profile) {
                ensure!(
                    self.schema == 3
                        && p.bytes > 0
                        && p.bytes <= LIMIT
                        && core::valid_hash(&p.sha256),
                    "Invalid component size/hash"
                );
                ensure!(
                    !p.archive.is_empty()
                        && p.archive.ends_with(".zip")
                        && p.archive
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)),
                    "Invalid component archive"
                );
                let allowed = core::deployment_names_for_version(
                    crate::upstream040::BACKEND,
                    std::slice::from_ref(&p.proxy),
                    Some(&p.version),
                )?;
                ensure!(
                    !p.files.is_empty() && p.files.len() <= allowed.len(),
                    "Invalid component entries"
                );
                let mut seen = BTreeSet::new();
                for f in &p.files {
                    ensure!(
                        allowed.contains(&f.name)
                            && f.archive_path.is_none()
                            && seen.insert(&f.name)
                            && f.bytes > 0
                            && f.bytes <= LIMIT
                            && core::valid_hash(&f.sha256),
                        "Invalid component file"
                    );
                    ensure!(
                        !p.component
                            || crate::upstream040::components(Some(&p.version))
                                .contains(&f.name.as_str()),
                        "Component contains an entry proxy"
                    );
                }
                if !p.component {
                    ensure!(
                        p.files.len() == 2
                            && p.files.iter().any(|f| f.name == p.proxy)
                            && p.files.iter().any(|f| f.name == core::INI)
                            && routes.insert((&p.scheme_id, &p.backends[0], &p.proxy)),
                        "Missing/ambiguous entry proxy or INI"
                    );
                }
                continue;
            }
            ensure!(!p.component, "Components require a directory protocol");
            let encore = policy.parameter_profile == crate::encore::PROFILE;
            let opti = policy.parameter_profile == crate::optiscaler_nr::PROFILE;
            let anr = policy.parameter_profile == crate::anr::PROFILE;
            let ada = policy.parameter_profile == crate::mfg_unlock::PROFILE;
            let ada32 = policy.parameter_profile == crate::mfg_unlock::x86::PROFILE;
            let intel = encore && crate::encore::supports_120(p.upstream_version.as_deref());
            let mfg_notice = policy.parameter_profile == crate::rtxmfg::PROFILE
                && crate::mfg_plugin::supported(p.upstream_version.as_deref());
            let mfg_host = mfg_notice
                && p.files.iter().any(|f| f.name == crate::mfg_host::PAYLOAD)
                && p.upstream_version
                    .as_ref()
                    .and_then(|v| semver::Version::parse(v).ok())
                    .is_some_and(|v| v >= semver::Version::new(1, 7, 1));
            let scene_feed = mfg_host && crate::rtxmfg::scene_feed(p.upstream_version.as_deref());
            ensure!(
                core::PROXIES.contains(&p.proxy.as_str())
                    && p.files.len()
                        == if opti {
                            opti_distribution::public_components().count() + 2
                        } else if ada32 {
                            crate::mfg_unlock::x86::BINARIES.len() + 3
                        } else if ada {
                            4
                        } else if anr {
                            crate::anr::components(
                                p.upstream_version.as_deref().or(Some(&p.version)),
                            )
                            .len()
                                + 2
                        } else if intel {
                            7
                        } else if scene_feed {
                            6
                        } else if mfg_host {
                            4
                        } else if encore || mfg_notice {
                            3
                        } else {
                            2
                        },
                "Invalid cloud proxy"
            );
            ensure!(
                !p.archive.is_empty()
                    && p.archive.len() <= 150
                    && p.archive.ends_with(".zip")
                    && p.archive
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)),
                "Invalid archive name"
            );
            ensure!(
                p.bytes > 0 && p.bytes <= LIMIT && core::valid_hash(&p.sha256),
                "Invalid archive digest/size"
            );
            let mut expected_entries = BTreeSet::from([
                p.proxy.as_str(),
                if opti {
                    crate::optiscaler_nr::CONFIG
                } else if ada32 {
                    crate::mfg_unlock::x86::CONFIG
                } else if ada {
                    crate::mfg_unlock::CONFIG
                } else if anr {
                    crate::anr::CONFIG
                } else if encore {
                    crate::encore::CONFIG
                } else if policy.parameter_profile == crate::rtxmfg::PROFILE {
                    crate::rtxmfg::CONFIG
                } else if policy.parameter_profile == crate::transfusion::PROFILE {
                    crate::transfusion::CONFIG
                } else {
                    core::INI
                },
            ]);
            if ada32 {
                use crate::mfg_unlock::x86;
                expected_entries.extend([x86::CORE, x86::NOTICES]);
                for (name, sha) in x86::BINARIES {
                    ensure!(
                        p.files.iter().any(|f| f.name == name && f.sha256 == sha),
                        "MFG Unlock 32-bit: {name}"
                    );
                    expected_entries.insert(name);
                }
            }
            if ada {
                expected_entries.extend([crate::mfg_unlock::CORE, crate::mfg_unlock::NOTICES]);
            }
            if encore {
                expected_entries.insert(crate::encore::NOTICES);
            }
            if opti {
                for entry in opti_distribution::public_components() {
                    expected_entries.insert(entry);
                }
            }
            if anr {
                expected_entries.extend(
                    crate::anr::components(p.upstream_version.as_deref().or(Some(&p.version)))
                        .iter()
                        .copied(),
                );
            }
            if intel {
                expected_entries.extend(crate::encore::INTEL_FILES);
            }
            if mfg_notice {
                expected_entries.insert(crate::rtxmfg::NOTICES);
            }
            if mfg_host {
                expected_entries.insert(crate::mfg_host::PAYLOAD);
            }
            if scene_feed {
                for (file, digest) in [
                    (crate::rtxmfg::INTERPOSER, crate::rtxmfg::INTERPOSER_HASH),
                    (
                        "OptiScaler.ini",
                        crate::rtxmfg::host_ini_hash(p.upstream_version.as_deref()),
                    ),
                ] {
                    ensure!(
                        p.files.iter().any(|f| f.name == file && f.sha256 == digest),
                        "Missing or mismatched MFG companion: {file}"
                    );
                    expected_entries.insert(file);
                }
            }
            ensure!(
                p.files
                    .iter()
                    .map(|f| f.name.as_str())
                    .collect::<BTreeSet<_>>()
                    == expected_entries,
                "Invalid package entries"
            );
            for f in &p.files {
                ensure!(
                    f.archive_path.as_ref().is_none_or(|path| intel
                        && crate::encore::INTEL_FILES.contains(&f.name.as_str())
                        && *path == format!("shared/{}", f.name)),
                    "Invalid shared runtime archive path"
                );
                ensure!(
                    f.bytes > 0 && f.bytes <= LIMIT && core::valid_hash(&f.sha256),
                    "Invalid entry digest/size"
                );
            }
            ensure!(
                policy.max_selected_proxies >= 1
                    && policy.max_selected_proxies <= 7
                    && matches!(
                        policy.ini_policy.as_str(),
                        "native"
                            | "anr_full"
                            | "mfg_unlock_ini"
                            | crate::mfg_unlock::x86::PROFILE
                            | "optiscaler_nr"
                            | "initial"
                            | "upstream_proxy"
                            | "rtxmfg_json"
                            | "transfusion_json"
                            | "encore_json"
                    ),
                "Unsupported deployment protocol"
            );
            ensure!(!p.backends.is_empty(), "Missing backend");
            for b in &p.backends {
                ensure!(
                    core::BACKENDS.contains(&b.as_str()),
                    "Unsupported cloud backend"
                );
                core::folder(b)?;
                ensure!(
                    routes.insert((&p.scheme_id, b, &p.proxy)),
                    "Ambiguous package route"
                );
                let expected = if b == crate::optiscaler_nr::BACKEND {
                    "optiscaler_nr"
                } else if b == crate::mfg_unlock::x86::BACKEND {
                    crate::mfg_unlock::x86::PROFILE
                } else if b == crate::mfg_unlock::BACKEND {
                    "mfg_unlock_ini"
                } else if b == crate::anr::BACKEND {
                    "anr_full"
                } else if b == crate::rtxmfg::BACKEND {
                    "rtxmfg_json"
                } else if b == crate::transfusion::BACKEND {
                    "transfusion_json"
                } else if b == crate::encore::BACKEND {
                    "encore_json"
                } else if b == "upstream_sm86" {
                    "upstream_proxy"
                } else if b.starts_with("native") {
                    "native"
                } else {
                    "initial"
                };
                ensure!(expected == policy.ini_policy, "Backend policy mismatch");
            }
            ensure!(
                policy
                    .gpu_paths
                    .iter()
                    .all(|g| matches!(g.as_str(), "SM75" | "SM86")
                        || (g == "SM89"
                            && (delta_sm89(&p.scheme_id, policy)
                                || matches!(
                                    policy.parameter_profile.as_str(),
                                    crate::rtxmfg::PROFILE
                                        | crate::optiscaler_nr::PROFILE
                                        | crate::anr::PROFILE
                                        | crate::mfg_unlock::PROFILE
                                        | crate::mfg_unlock::x86::PROFILE
                                        | crate::transfusion::PROFILE
                                        | crate::encore::PROFILE
                                ))))
                    && !policy.gpu_paths.is_empty(),
                "Invalid GPU path"
            );
            if policy.ini_policy == "upstream_proxy" {
                ensure!(
                    policy
                        .gpu_paths
                        .iter()
                        .all(|path| matches!(path.as_str(), "SM75" | "SM86")
                            || (path == "SM89" && delta_sm89(&p.scheme_id, policy)))
                        && policy.max_selected_proxies <= 6,
                    "Unsupported upstream GPU/multi-proxy policy"
                );
            }
        }
        for (scheme, policy) in &self.scheme_policies {
            if !crate::upstream040::is_profile(&policy.parameter_profile) {
                continue;
            }
            let mut components = BTreeSet::new();
            let entries: Vec<_> = self
                .packages
                .iter()
                .filter(|p| &p.scheme_id == scheme && !p.component)
                .collect();
            ensure!(!entries.is_empty(), "Component scheme has no entry proxy");
            for package in self
                .packages
                .iter()
                .filter(|p| &p.scheme_id == scheme && p.component)
            {
                ensure!(
                    entries.iter().all(|p| p.version == package.version),
                    "Component version mismatch"
                );
                for file in &package.files {
                    ensure!(
                        components.insert(file.name.as_str()),
                        "Duplicate component destination"
                    );
                }
            }
            ensure!(
                components
                    == crate::upstream040::components(Some(&entries[0].version))
                        .iter()
                        .copied()
                        .collect(),
                "Incomplete component bundle"
            );
        }
        Ok(())
    }
    /// Historical packages remain addressable by their original IDs for recovery.
    pub fn is_installable(&self, id: &str) -> bool {
        !matches!(
            id,
            "initial" | "native-0.2.6-stable" | crate::upstream040::PIPO_VULKAN_SCHEME
        ) && self.scheme_policies.contains_key(id)
    }
    pub fn schemes(&self) -> Vec<&Package> {
        let mut seen = BTreeSet::new();
        let mut schemes: Vec<_> = self
            .packages
            .iter()
            .filter(|p| self.is_installable(&p.scheme_id) && seen.insert(&p.scheme_id))
            .collect();
        const ORDER: [&str; 11] = [
            "upstream-0.3.5-310-9",
            DELTA_041_SCHEME,
            "rtxfg-0.3.5-dx12-vulkan",
            crate::upstream040::PIPO_SCHEME,
            "rtx40mfg-1.3.3-hf2",
            "dlssg-transfusion-1.4.5.3",
            "mfg-unlocker-1.6.1-compat",
            crate::anr::SCHEME,
            crate::optiscaler_nr::SCHEME,
            crate::mfg_unlock::SCHEME,
            crate::mfg_unlock::x86::SCHEME,
        ];
        schemes.sort_by_key(|p| {
            (
                ORDER
                    .iter()
                    .position(|id| *id == p.scheme_id)
                    .unwrap_or(ORDER.len()),
                p.scheme_id.as_str(),
            )
        });
        schemes
    }
    pub fn supports_series(&self, id: &str, series: usize) -> bool {
        series <= 2 && self.is_installable(id)
    }
    /// Older cloud clients derived this legacy pair from `upstream035`.
    /// Only the identified Delta MFG implementation also has an automatic SM89 path.
    /// Keep restricted/unknown policies unchanged, and never broaden upstream originals.
    fn enable_legacy_delta_sm89(&mut self) {
        for (id, policy) in &mut self.scheme_policies {
            if delta_sm89(id, policy) && policy.gpu_paths == ["SM75", "SM86"] {
                policy.gpu_paths.push("SM89".into());
            }
        }
    }
    pub fn scheme_source_url(&self, id: &str) -> Option<&'static str> {
        let policy = self.scheme_policies.get(id)?;
        Some(match policy.parameter_profile.as_str() {
            crate::optiscaler_nr::PROFILE => crate::optiscaler_nr::SOURCE,
            crate::anr::PROFILE => crate::anr::SOURCE,
            crate::mfg_unlock::PROFILE | crate::mfg_unlock::x86::PROFILE => {
                crate::mfg_unlock::SOURCE
            }
            crate::encore::PROFILE => crate::encore::SOURCE,
            crate::transfusion::PROFILE => crate::transfusion::SOURCE,
            crate::rtxmfg::PROFILE => "https://github.com/dashdogy/MFG-Unlocker",
            _ if id == crate::upstream040::PIPO_SCHEME
                || policy.parameter_profile == crate::presets::MFG_VULKAN =>
            {
                "https://github.com/pipotoufikxyz-lgtm/dlssg_for_sm86-MFG-version"
            }
            _ if policy.capabilities.contains(crate::delta::CAPABILITY)
                || matches!(policy.parameter_profile.as_str(), "native026" | "initial") =>
            {
                "https://github.com/pandaligx/RTX-FG-Manager"
            }
            _ => "https://github.com/sdli1995/dlssg_for_sm86",
        })
    }
    pub fn selected(&self, id: &str) -> &Package {
        self.packages
            .iter()
            .find(|p| p.scheme_id == id)
            .unwrap_or_else(|| {
                self.packages
                    .iter()
                    .find(|p| p.scheme_id == self.default_scheme)
                    .unwrap()
            })
    }
    /// The entry list describes available filenames, not how many may coexist.
    pub fn selection_limit(&self, id: &str) -> usize {
        let Some(policy) = self.scheme_policies.get(id) else {
            return 0;
        };
        if (policy.parameter_profile == crate::rtxmfg::PROFILE
            && crate::rtxmfg::single_entry(self.selected(id).upstream_version.as_deref()))
            || (id == crate::upstream040::PIPO_SCHEME
                && self.selected(id).upstream_version.as_deref()
                    == Some(crate::upstream040::PIPO_045))
        {
            return 1;
        }
        if matches!(
            policy.parameter_profile.as_str(),
            crate::upstream040::PROFILE
                | crate::upstream040::PROFILE_041
                | crate::upstream040::PROFILE_043
                | crate::encore::PROFILE
                | crate::rtxmfg::PROFILE
                | crate::transfusion::PROFILE
        ) {
            self.proxies(id).len()
        } else {
            policy.max_selected_proxies
        }
    }
    pub fn proxies(&self, id: &str) -> Vec<String> {
        if self
            .scheme_policies
            .get(id)
            .is_some_and(|p| p.parameter_profile == crate::optiscaler_nr::PROFILE)
        {
            return crate::optiscaler_nr::ENTRIES
                .iter()
                .map(|s| s.to_string())
                .collect();
        }
        if self
            .scheme_policies
            .get(id)
            .is_some_and(|p| p.parameter_profile == crate::mfg_unlock::x86::PROFILE)
        {
            return crate::mfg_unlock::x86::PROXIES.map(str::to_owned).to_vec();
        }
        if self
            .scheme_policies
            .get(id)
            .is_some_and(|p| p.parameter_profile == crate::mfg_unlock::PROFILE)
        {
            return crate::mfg_unlock::PROXIES
                .iter()
                .map(|s| (*s).to_owned())
                .collect();
        }
        if self
            .scheme_policies
            .get(id)
            .is_some_and(|p| p.parameter_profile == crate::anr::PROFILE)
        {
            return crate::anr::PROXIES
                .iter()
                .filter(|name| {
                    self.packages.iter().any(|p| {
                        p.scheme_id == id
                            && package_supports_entry(p, &self.scheme_policies[id], name)
                    })
                })
                .map(|s| (*s).into())
                .collect();
        }
        if self
            .scheme_policies
            .get(id)
            .is_some_and(|p| p.parameter_profile == crate::encore::PROFILE)
        {
            let policy = &self.scheme_policies[id];
            return crate::encore::ENTRIES
                .iter()
                .filter(|name| {
                    self.packages
                        .iter()
                        .any(|p| p.scheme_id == id && package_supports_entry(p, policy, name))
                })
                .map(|s| (*s).into())
                .collect();
        }
        if self
            .scheme_policies
            .get(id)
            .is_some_and(|p| p.parameter_profile == crate::rtxmfg::PROFILE)
        {
            let policy = &self.scheme_policies[id];
            return crate::rtxmfg::ENTRIES
                .iter()
                .filter(|name| {
                    self.packages
                        .iter()
                        .any(|p| p.scheme_id == id && package_supports_entry(p, policy, name))
                })
                .map(|s| (*s).into())
                .collect();
        }
        self.packages
            .iter()
            .filter(|p| p.scheme_id == id)
            .map(|p| p.proxy.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }
}
/// Dedicated Encore builds must never become the fallback for other aliases.
/// Only MFG's universal build may be renamed to its ASI plugin entry.
fn package_supports_entry(p: &Package, policy: &Policy, name: &str) -> bool {
    if p.component {
        return false;
    }
    if policy.parameter_profile == crate::optiscaler_nr::PROFILE {
        return p.proxy == "dxgi.dll" && crate::optiscaler_nr::ENTRIES.contains(&name);
    }
    if policy.parameter_profile == crate::mfg_unlock::x86::PROFILE {
        return crate::mfg_unlock::x86::PROXIES.contains(&name);
    }
    if policy.parameter_profile == crate::mfg_unlock::PROFILE {
        return p.proxy == "dxgi.dll" && crate::mfg_unlock::PROXIES.contains(&name);
    }
    if policy.parameter_profile == crate::anr::PROFILE {
        return p.proxy == "dxgi.dll" && crate::anr::PROXIES.contains(&name);
    }
    if p.proxy == name {
        return true;
    }
    if policy.parameter_profile == crate::rtxmfg::PROFILE {
        return p.proxy == "version.dll"
            && crate::rtxmfg::ENTRIES.contains(&name)
            && (name != crate::mfg_plugin::ENTRY
                || crate::mfg_plugin::supported(p.upstream_version.as_deref()));
    }
    if policy.parameter_profile == crate::encore::PROFILE {
        if name.ends_with(".asi") {
            return false;
        }
        if policy.capabilities.contains("encore_dedicated_entries") {
            return p.proxy == "winhttp.dll"
                && !["version.dll", "winmm.dll", "dxgi.dll", "dinput8.dll"].contains(&name)
                && crate::encore::ENTRIES.contains(&name);
        }
        return p.proxy == "version.dll" && crate::encore::ENTRIES.contains(&name);
    }
    false
}
pub fn bundled() -> Catalog {
    static BUNDLED: std::sync::OnceLock<Catalog> = std::sync::OnceLock::new();
    BUNDLED
        .get_or_init(|| {
            let mut c: Catalog = serde_json::from_str(include_str!("../cloud-catalog.json"))
                .expect("built-in cloud catalog");
            c.enable_legacy_delta_sm89();
            c.validate().expect("valid built-in cloud catalog");
            c
        })
        .clone()
}
/// A stale mirror/cache must not downgrade a scheme below the build's reviewed
/// baseline. A removed scheme stays removed; newer remote releases still win.
fn retain_newer_baseline(catalog: &mut Catalog, baseline: &Catalog) {
    retain_newly_introduced(catalog, baseline);
    for (scheme, policy) in &baseline.scheme_policies {
        if !catalog.scheme_policies.contains_key(scheme) {
            continue;
        }
        let latest = |c: &Catalog| {
            c.packages
                .iter()
                .filter(|p| &p.scheme_id == scheme)
                .filter_map(|p| {
                    semver::Version::parse(p.upstream_version.as_deref().unwrap_or(&p.version)).ok()
                })
                .max()
        };
        let Some(current) = latest(catalog) else {
            // A mirror can withdraw a package while retaining its policy for old installs.
            continue;
        };
        // The original R2 archive and HF1 accidentally shared one version.
        // Correct that one known ordering without blocking future cloud-only fixes.
        let old_r2 = |c: &Catalog, digest: &str| {
            c.packages
                .iter()
                .any(|p| &p.scheme_id == scheme && p.sha256 == digest)
        };
        let known_hotfix = scheme == DELTA_041_SCHEME
            && old_r2(
                catalog,
                "f32e1450b5440ad4e6111244fe8eb665b30d1a5c2f3e30ff2ab896004550c3cf",
            )
            && old_r2(
                baseline,
                "b2af64e2d6142d0226e77a9317c038bdf89e0b531e7642f58a1e6450dc821c8d",
            );
        if latest(baseline).is_some_and(|version| version > current) || known_hotfix {
            let position = catalog
                .packages
                .iter()
                .position(|p| &p.scheme_id == scheme)
                .unwrap_or(catalog.packages.len());
            catalog.packages.retain(|p| &p.scheme_id != scheme);
            catalog.packages.splice(
                position..position,
                baseline
                    .packages
                    .iter()
                    .filter(|p| &p.scheme_id == scheme)
                    .cloned(),
            );
            catalog
                .scheme_policies
                .insert(scheme.clone(), policy.clone());
        }
    }
    catalog.retain_history(baseline);
}
/// A known predecessor cannot advertise the new schemes. Later removals and
/// explicit minimum-client exclusions are authoritative.
fn retain_newly_introduced(catalog: &mut Catalog, baseline: &Catalog) {
    let added: &[&str] = match catalog.revision.as_str() {
        // These six published indexes span the temporary withdrawal. A user
        // can upgrade directly from any of them with an offline, valid cache.
        "bundles-e4589e5388127c311383"
        | "bundles-c12e8d1dd8b3befe7984"
        | "bundles-bab17980901b8a28f199"
        | "bundles-f149f96804a5f52a6e63"
        | "bundles-66da1a091c99af835c7e"
        | "bundles-d80413eb14ebb0718d16" => &[DELTA_041_SCHEME, DELTA_SCHEME],
        "bundles-331fa0797a23b5e1e2d2" => &[crate::optiscaler_nr::SCHEME],
        "bundles-6ae5a179dcf09ec348b7" => &[crate::anr::SCHEME, crate::upstream040::PIPO_SCHEME],
        "bundles-fd7e2a6355153be0583d" => &[crate::upstream040::PIPO_SCHEME],
        // 4.3.60 and 4.3.61 shipped before MFG Unlock (RenoDX).
        "bundles-5029dd24b020cbaa19ed" | "bundles-2e145bf7371e66935fd1" => {
            &[crate::mfg_unlock::SCHEME, crate::mfg_unlock::x86::SCHEME]
        }
        "bundles-0b271a712924e363c8af" => &[crate::mfg_unlock::x86::SCHEME],
        _ => &[],
    };
    for &scheme in added {
        if !catalog.skipped_schemes.contains_key(scheme) {
            add_missing_bundled_scheme(catalog, baseline, scheme);
        }
    }
}
fn add_missing_bundled_scheme(catalog: &mut Catalog, baseline: &Catalog, scheme: &str) {
    if !catalog.scheme_policies.contains_key(scheme)
        && let Some(policy) = baseline.scheme_policies.get(scheme)
    {
        catalog
            .scheme_policies
            .insert(scheme.into(), policy.clone());
        catalog.packages.extend(
            baseline
                .packages
                .iter()
                .filter(|p| p.scheme_id == scheme)
                .cloned(),
        );
    }
}
pub fn cached() -> Catalog {
    assets::cache_root()
        .ok()
        .map(|r| cached_at(&r))
        .unwrap_or_else(offline_catalog)
}
pub fn offline_catalog() -> Catalog {
    bundled()
}

fn cached_at(root: &Path) -> Catalog {
    // Keep schema-2 clients and their offline cache independent of this upgrade.
    // Allow for pretty-printed metadata and embedded backups after the merge.
    // The size limit for a downloaded index remains 1 MiB.
    core::read_json(&root.join("cloud-catalog-bundles.json"), 4 * 1024 * 1024)
        .ok()
        .and_then(|v| serde_json::from_value::<Catalog>(v).ok())
        .map(|mut c| {
            let baseline = bundled();
            let pipo = crate::upstream040::PIPO_SCHEME;
            // The preceding client persisted its filtered view of this same index.
            // A genuinely newer index still controls its own compatibility rules.
            if (c.revision == baseline.revision || c.revision == "bundles-331fa0797a23b5e1e2d2")
                && baseline.is_installable(pipo)
                && c.skipped_schemes.remove(pipo).is_some()
            {
                add_missing_bundled_scheme(&mut c, &baseline, pipo);
            }
            c.enable_legacy_delta_sm89();
            retain_newer_baseline(&mut c, &baseline);
            if c.revision == baseline.revision {
                // Older managers can cache their filtered view of this very index.
                for id in [
                    DELTA_041_SCHEME,
                    DELTA_SCHEME,
                    crate::mfg_unlock::SCHEME,
                    crate::mfg_unlock::x86::SCHEME,
                ] {
                    if c.skipped_schemes.remove(id).is_some() {
                        add_missing_bundled_scheme(&mut c, &baseline, id);
                    }
                }
                c.retain_history(&baseline);
            }
            c
        })
        .filter(|c| c.validate().is_ok())
        .unwrap_or_else(offline_catalog)
}
pub fn refresh() -> Result<Catalog> {
    refresh_with_options(false, &AtomicBool::new(false), |_| {})
}

pub fn refresh_with_options(
    prefer_github: bool,
    cancel: &AtomicBool,
    mut progress: impl FnMut(crate::transfer::Progress),
) -> Result<Catalog> {
    let sources = if prefer_github {
        [("github", GITHUB), ("gitcode", DOMESTIC)]
    } else {
        [("gitcode", DOMESTIC), ("github", GITHUB)]
    };
    let mut errors = Vec::new();
    for (name, url) in sources {
        ensure!(!cancel.load(Ordering::Relaxed), "下载已取消");
        let mut stage = "清单下载失败";
        let result = (|| -> Result<Catalog> {
            let bytes = crate::transfer::fetch_metadata(
                vec![crate::transfer::Source {
                    name: name.into(),
                    url: url.into(),
                }],
                crate::transfer::UrlPolicy::Official,
                cancel,
                &mut progress,
            )?;
            stage = "清单格式无效";
            let compact: CompactCatalog =
                serde_json::from_slice(bytes.strip_prefix(&[239, 187, 191]).unwrap_or(&bytes))?;
            ensure!(
                compact.index.bytes > 0
                    && compact.index.bytes <= 1024 * 1024
                    && core::valid_hash(&compact.index.sha256),
                "Invalid index size/digest"
            );
            safe_url(&compact.index.url)?;
            safe_url(&compact.index.fallback_url)?;
            let urls = if prefer_github {
                [
                    (&compact.index.fallback_url, "github"),
                    (&compact.index.url, source_name(&compact.index.url)),
                ]
            } else {
                [
                    (&compact.index.url, source_name(&compact.index.url)),
                    (&compact.index.fallback_url, "github"),
                ]
            };
            let root = core::no_links(&assets::cache_root()?)?;
            fs::create_dir_all(&root)?;
            let temp = tempfile::Builder::new()
                .prefix("metadata-")
                .tempdir_in(&root)?;
            let request = crate::transfer::Request {
                sources: urls
                    .into_iter()
                    .map(|(url, name)| crate::transfer::Source {
                        name: name.into(),
                        url: url.clone(),
                    })
                    .collect(),
                bytes: Some(compact.index.bytes),
                sha256: Some(compact.index.sha256.clone()),
                limit: 1024 * 1024,
                metadata: true,
                policy: crate::transfer::UrlPolicy::Cloud,
            };
            stage = "索引下载或完整性校验失败";
            let index = crate::transfer::download(
                &request,
                &temp.path().join("index.json"),
                cancel,
                &mut progress,
            )?;
            stage = "索引或方案配置无效";
            let mut c = compact.expand(&core::read_bounded(&index, request.limit)?)?;
            c.prefer_github = prefer_github;
            c.validate()?;
            retain_newer_baseline(&mut c, &bundled());
            c.validate()?;
            ensure!(!cancel.load(Ordering::Relaxed), "下载已取消");
            stage = "云端目录缓存写入失败";
            core::atomic_json(&root.join("cloud-catalog-bundles.json"), &c)?;
            Ok(c)
        })();
        match result {
            Ok(c) => return Ok(c),
            Err(error) => {
                ensure!(!cancel.load(Ordering::Relaxed), "下载已取消");
                errors.push(format!("{name}: {stage}（{error}）"));
                progress(crate::transfer::Progress {
                    source: name.into(),
                    phase: crate::transfer::Phase::Switching,
                    detail: stage.into(),
                    ..Default::default()
                });
            }
        }
    }
    ensure!(!cancel.load(Ordering::Relaxed), "下载已取消");
    bail!("无法刷新补丁清单，已保留离线目录。{}", errors.join("；"))
}

pub fn unpack(p: &Package, bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>> {
    ensure!(
        p.bytes <= LIMIT && bytes.len() as u64 == p.bytes && core::hash(bytes) == p.sha256,
        "Cloud archive integrity mismatch"
    );
    let mut z = zip::ZipArchive::new(Cursor::new(bytes))?;
    ensure!(
        if p.archive_prefix.is_empty() {
            z.len() == p.files.len()
        } else {
            z.len() >= p.files.len() && z.len() <= 512
        },
        "Unexpected archive entries"
    );
    let mut out = BTreeMap::new();
    // Validate the central directory even for entries not selected for deployment.
    let mut names = BTreeSet::new();
    let mut expanded = 0u64;
    for i in 0..z.len() {
        let entry = z.by_index(i)?;
        let name = entry.name()?;
        ensure!(
            !entry.is_dir()
                && !name.contains('\\')
                && !name.contains(':')
                && name
                    .split('/')
                    .all(|part| !part.is_empty() && part != "." && part != "..")
                && names.insert(name.to_ascii_lowercase())
                && entry.unix_mode().is_none_or(|m| m & 0o170000 != 0o120000),
            "Invalid archive path"
        );
        expanded = expanded
            .checked_add(entry.size())
            .context("Archive size overflow")?;
        ensure!(
            entry.size() <= LIMIT && expanded <= 1024 * 1024 * 1024,
            "Archive expands beyond limit"
        );
    }
    for f in &p.files {
        let path = if let Some(path) = &f.archive_path {
            path.clone()
        } else if p.archive_prefix.is_empty() {
            f.name.clone()
        } else {
            format!("{}/{}", p.archive_prefix, f.name)
        };
        let mut entry = z.by_name(&path).context("Missing archive member")?;
        ensure!(
            entry.size() == f.bytes
                && !entry.is_dir()
                && entry.unix_mode().is_none_or(|m| m & 0o170000 != 0o120000),
            "Invalid archive entry"
        );
        let mut b = Vec::new();
        (&mut entry).take(f.bytes + 1).read_to_end(&mut b)?;
        ensure!(
            b.len() as u64 == f.bytes && core::hash(&b) == f.sha256 && !out.contains_key(&f.name),
            "Cloud entry integrity mismatch"
        );
        if p.backends == [crate::mfg_unlock::x86::BACKEND]
            && (f.name.ends_with(".dll") || f.name.ends_with(".exe"))
        {
            // The exact six signed images are pinned, including PE machine and DLL flag.
            ensure!(
                crate::mfg_unlock::x86::matches_binary(&f.name, &f.sha256),
                "MFG Unlock 32-bit: unexpected program"
            );
        } else if f.name.ends_with(".dll") || f.name.ends_with(".asi") {
            ensure!(b.len() >= 64 && &b[..2] == b"MZ", "Invalid DLL header");
            let n = u32::from_le_bytes(b[60..64].try_into()?) as usize;
            let h = b
                .get(n..n.saturating_add(24))
                .context("Invalid PE offset")?;
            ensure!(
                &h[..4] == b"PE\0\0"
                    && h[4..6] == [0x64, 0x86]
                    && u16::from_le_bytes([h[22], h[23]]) & 0x2000 != 0,
                "Not an x64 DLL"
            );
        } else if p.backends == [crate::optiscaler_nr::BACKEND]
            && crate::optiscaler_nr::components().contains(&f.name.as_str())
            && (f.name.ends_with(".cubin") || f.name.ends_with(".bin"))
        {
            ensure!(!b.is_empty(), "Empty model");
        } else if f.name.ends_with(".nrx")
            && p.backends == [crate::anr::BACKEND]
            && crate::anr::COMPONENTS.contains(&f.name.as_str())
        {
            ensure!(!b.is_empty(), "Empty ANR model");
        } else {
            std::str::from_utf8(&b).context("INI is not UTF-8")?;
            if p.backends == [crate::mfg_unlock::BACKEND]
                || p.backends == [crate::mfg_unlock::x86::BACKEND]
            {
                crate::mfg_unlock::validate_template(
                    &f.name,
                    &b,
                    p.release(),
                    p.scheme_id == crate::mfg_unlock::x86::SCHEME,
                )?;
            }
            if f.name == crate::anr::CONFIG {
                crate::anr::read(&b)?;
            }
            if f.name == crate::encore::CONFIG {
                crate::encore::validate_package_config(&b, Some(p.release()))?;
            }
            if f.name == crate::encore::NOTICES {
                ensure!(
                    !std::str::from_utf8(&b)?.trim().is_empty(),
                    "Empty Encore third-party notices"
                );
            }
        }
        out.insert(f.name.clone(), b);
    }
    Ok(out)
}
fn remove_partial(path: &Path) -> Result<()> {
    crate::transfer::remove_partial(path)
}
fn archive(
    c: &Catalog,
    p: &Package,
    cancel: &AtomicBool,
    report: &mut impl FnMut(crate::transfer::Progress),
) -> Result<BTreeMap<String, Vec<u8>>> {
    if p.scheme_id == crate::optiscaler_nr::SCHEME {
        return opti_distribution::prepare(c, p, cancel, report);
    }
    base_archive(c, p, cancel, report)
}
fn base_archive(
    c: &Catalog,
    p: &Package,
    cancel: &AtomicBool,
    report: &mut impl FnMut(crate::transfer::Progress),
) -> Result<BTreeMap<String, Vec<u8>>> {
    let file = p.download_file();
    let mut report = |mut progress: crate::transfer::Progress| {
        progress.file = Some(file.clone());
        progress.item = file.name.clone();
        report(progress);
    };
    let root = core::no_links(&assets::cache_root()?.join("cloud"))?;
    fs::create_dir_all(&root)?;
    let path = core::no_links(&root.join(format!("{}.zip", p.sha256)))?;
    ensure!(!cancel.load(Ordering::Relaxed), "下载已取消");
    if path.is_file()
        && path.metadata()?.len() == p.bytes
        && let Ok(files) = unpack(p, &core::read_bounded(&path, p.bytes.min(LIMIT))?)
    {
        report(crate::transfer::Progress {
            completed: p.bytes,
            total: p.bytes,
            source: "cache".into(),
            phase: crate::transfer::Phase::Complete,
            ..Default::default()
        });
        return Ok(files);
    }
    if path.exists() {
        fs::remove_file(core::no_links(&path)?)?;
    }
    let order = if c.prefer_github {
        ["github", "domestic", "gitee"]
    } else {
        ["domestic", "github", "gitee"]
    };
    let request = crate::transfer::Request {
        sources: order
            .into_iter()
            .filter(|name| {
                p.urls.contains_key(*name) || (*name != "gitee" && c.sources.contains_key(*name))
            })
            .map(|name| {
                let url = p
                    .urls
                    .get(name)
                    .cloned()
                    .unwrap_or_else(|| c.sources[name].base_url.clone() + &p.archive);
                crate::transfer::Source {
                    name: source_name(&url).into(),
                    url,
                }
            })
            .collect(),
        bytes: Some(p.bytes),
        sha256: Some(p.sha256.clone()),
        limit: LIMIT,
        metadata: false,
        policy: crate::transfer::UrlPolicy::Cloud,
    };
    // Keep the pre-existing owned cache naming format. The source shown in the
    // UI comes from the transfer, never from this local filename.
    let partial = core::no_links(&root.join(format!("{}.{}.download.zip", p.sha256, order[0])))?;
    crate::transfer::download(&request, &partial, cancel, &mut report)?;
    let bytes = core::read_bounded(&partial, p.bytes.min(LIMIT))?;
    let files = unpack(p, &bytes)?;
    ensure!(!cancel.load(Ordering::Relaxed), "下载已取消");
    use std::io::Write;
    let mut tmp = tempfile::NamedTempFile::new_in(&root)?;
    tmp.write_all(&bytes)?;
    tmp.as_file().sync_all()?;
    core::no_links(&path)?;
    tmp.persist(&path)?;
    remove_partial(&partial)?;
    Ok(files)
}

#[derive(Clone, Debug)]
pub struct CloudProgress {
    pub transfer: crate::updater::DownloadProgress,
    pub proxy: String,
    pub package_index: usize,
    pub package_count: usize,
}

pub fn prepare(
    c: &Catalog,
    scheme: &str,
    series: usize,
    proxies: &[String],
    cancel: &AtomicBool,
    mut report: impl FnMut(String),
) -> Result<Prepared> {
    let mut previous = None;
    prepare_with_progress(c, scheme, series, proxies, cancel, |p| {
        let key = (p.package_index, p.transfer.source.clone(), p.transfer.phase);
        if previous.as_ref() != Some(&key) {
            report(format!(
                "DLL · {} · {}/{} · {}",
                p.transfer.source, p.package_index, p.package_count, p.proxy
            ));
            previous = Some(key);
        }
    })
}

fn selected_package<'a>(
    c: &'a Catalog,
    scheme: &str,
    series: usize,
    proxy: &str,
) -> Result<&'a Package> {
    let policy = c
        .scheme_policies
        .get(scheme)
        .context("Scheme no longer available")?;
    c.packages
        .iter()
        .filter(|p| {
            p.scheme_id == scheme
                && !p.component
                && package_supports_entry(p, policy, proxy)
                && p.backends.iter().any(|b| {
                    if crate::upstream040::is_profile(&policy.parameter_profile) {
                        return b == crate::upstream040::BACKEND;
                    }
                    if policy.parameter_profile == crate::optiscaler_nr::PROFILE {
                        b == crate::optiscaler_nr::BACKEND
                    } else if policy.parameter_profile == crate::mfg_unlock::x86::PROFILE {
                        b == crate::mfg_unlock::x86::BACKEND
                    } else if policy.parameter_profile == crate::mfg_unlock::PROFILE {
                        b == crate::mfg_unlock::BACKEND
                    } else if policy.parameter_profile == crate::anr::PROFILE {
                        b == crate::anr::BACKEND
                    } else if policy.parameter_profile == crate::rtxmfg::PROFILE {
                        b == crate::rtxmfg::BACKEND
                    } else if policy.parameter_profile == crate::transfusion::PROFILE {
                        b == crate::transfusion::BACKEND
                    } else if policy.parameter_profile == crate::encore::PROFILE {
                        b == crate::encore::BACKEND
                    } else if policy.ini_policy == "upstream_proxy" {
                        b == "upstream_sm86"
                    } else {
                        b.ends_with(if series == 0 { "20" } else { "30" })
                    }
                })
        })
        .min_by_key(|p| usize::from(p.proxy != proxy))
        .context("Proxy unavailable in this scheme")
}

/// Actual archive identities, deduplicated when several entries share a ZIP.
pub fn download_files(
    c: &Catalog,
    scheme: &str,
    series: usize,
    proxies: &[String],
) -> Result<Vec<crate::transfer::DownloadFile>> {
    download_files_for_host(c, scheme, series, proxies, true)
}
pub fn download_files_for_host(
    c: &Catalog,
    scheme: &str,
    series: usize,
    proxies: &[String],
    host: impl Into<crate::mfg_nightly::HostPlan>,
) -> Result<Vec<crate::transfer::DownloadFile>> {
    let host = host.into();
    ensure!(c.is_installable(scheme), "Scheme retired or unavailable");
    let mut files = Vec::new();
    for proxy in core::normalize_proxies(proxies)? {
        let p = selected_package(c, scheme, series, &proxy)?;
        files.push(p.download_file());
        if host.managed
            && crate::mfg_nightly::matches(scheme, p.upstream_version.as_deref(), &proxy)
        {
            files.push(crate::mfg_nightly::package().download_file());
            if let Some(menu) = crate::mfg_nightly::menu_package(p.upstream_version.as_deref()) {
                files.push(menu.download_file());
            }
            files.push(crate::runtime_files::opti_streamline::download_file()?);
            if crate::rtxmfg::scene_feed(p.upstream_version.as_deref()) {
                files.extend(
                    crate::runtime_files::opti_streamline::mfg_sr_packages(host)?
                        .iter()
                        .map(|pkg| pkg.download_file()),
                );
            }
        }
    }
    if scheme == crate::mfg_unlock::x86::SCHEME {
        files.extend(crate::runtime_files::renodx::helper_downloads()?);
    }
    if scheme == crate::optiscaler_nr::SCHEME {
        files.push(crate::runtime_files::opti_streamline::download_file()?);
    }
    files.extend(
        c.packages
            .iter()
            .filter(|p| p.scheme_id == scheme && p.component)
            .map(Package::download_file),
    );
    let mut seen = BTreeSet::new();
    files.retain(|file| seen.insert(file.id.clone()));
    Ok(files)
}

pub fn prepare_with_progress(
    c: &Catalog,
    scheme: &str,
    series: usize,
    proxies: &[String],
    cancel: &AtomicBool,
    report: impl FnMut(CloudProgress),
) -> Result<Prepared> {
    prepare_for_host(c, scheme, series, proxies, true, cancel, report)
}
pub fn prepare_for_host(
    c: &Catalog,
    scheme: &str,
    series: usize,
    proxies: &[String],
    host: impl Into<crate::mfg_nightly::HostPlan>,
    cancel: &AtomicBool,
    mut report: impl FnMut(CloudProgress),
) -> Result<Prepared> {
    let host = host.into();
    c.validate()?;
    ensure!(
        c.is_installable(scheme),
        "Scheme retired or unavailable; uninstall and restore remain available"
    );
    let _cache_lock = crate::cache::wait_for_operation(cancel, || {
        report(CloudProgress {
            transfer: crate::transfer::Progress {
                phase: crate::transfer::Phase::Waiting,
                ..Default::default()
            },
            proxy: String::new(),
            package_index: 0,
            package_count: proxies.len(),
        });
    })?;
    ensure!(series <= 2, "Invalid GPU selection");
    let policy = c
        .scheme_policies
        .get(scheme)
        .context("Scheme no longer available")?;
    let selected = core::normalize_proxies(proxies)?;
    ensure!(
        selected.iter().all(|name| c.proxies(scheme).contains(name)),
        "Proxy unavailable in this scheme"
    );
    ensure!(
        selected.len() <= c.selection_limit(scheme),
        "Too many entries for this scheme"
    );
    ensure!(
        !selected.iter().any(|n| n.ends_with(".asi")) || selected.len() == 1,
        "ASI plugin mode cannot be combined with DLL entries"
    );
    report(CloudProgress {
        transfer: crate::transfer::Progress::plan(download_files_for_host(
            c, scheme, series, proxies, host,
        )?),
        proxy: String::new(),
        package_index: 0,
        package_count: 0,
    });
    let mut out = BTreeMap::new();
    let mut backend = None;
    let mut version = None;
    let mut upstream_version = None;
    let package_count = selected.len();
    for (index, proxy) in selected.into_iter().enumerate() {
        ensure!(!cancel.load(Ordering::Relaxed), "Cancelled");
        let p = selected_package(c, scheme, series, &proxy)?;
        let b = p
            .backends
            .iter()
            .find(|b| {
                if crate::upstream040::is_profile(&policy.parameter_profile) {
                    return b.as_str() == crate::upstream040::BACKEND;
                }
                if policy.parameter_profile == crate::optiscaler_nr::PROFILE {
                    b.as_str() == crate::optiscaler_nr::BACKEND
                } else if policy.parameter_profile == crate::mfg_unlock::x86::PROFILE {
                    b.as_str() == crate::mfg_unlock::x86::BACKEND
                } else if policy.parameter_profile == crate::mfg_unlock::PROFILE {
                    b.as_str() == crate::mfg_unlock::BACKEND
                } else if policy.parameter_profile == crate::anr::PROFILE {
                    b.as_str() == crate::anr::BACKEND
                } else if policy.parameter_profile == crate::rtxmfg::PROFILE {
                    b.as_str() == crate::rtxmfg::BACKEND
                } else if policy.parameter_profile == crate::transfusion::PROFILE {
                    b.as_str() == crate::transfusion::BACKEND
                } else if policy.parameter_profile == crate::encore::PROFILE {
                    b.as_str() == crate::encore::BACKEND
                } else if policy.ini_policy == "upstream_proxy" {
                    b.as_str() == "upstream_sm86"
                } else {
                    b.ends_with(if series == 0 { "20" } else { "30" })
                }
            })
            .context("Missing GPU package")?;
        ensure!(
            backend.as_ref().is_none_or(|v| v == b)
                && version.as_ref().is_none_or(|v| v == &p.version)
                && (backend.is_none() || upstream_version == p.upstream_version),
            "Inconsistent scheme packages"
        );
        backend = Some(b.clone());
        version = Some(p.version.clone());
        upstream_version = p.upstream_version.clone();
        let mut package_progress = |transfer| {
            report(CloudProgress {
                transfer,
                proxy: proxy.clone(),
                package_index: index + 1,
                package_count,
            })
        };
        for (name, bytes) in archive(c, p, cancel, &mut package_progress)? {
            if scheme == crate::mfg_unlock::x86::SCHEME
                && !crate::mfg_unlock::x86::for_entry(&name, &proxy)
            {
                continue;
            }
            let name = if matches!(
                policy.parameter_profile.as_str(),
                crate::rtxmfg::PROFILE
                    | crate::encore::PROFILE
                    | crate::anr::PROFILE
                    | crate::mfg_unlock::PROFILE
                    | crate::optiscaler_nr::PROFILE
            ) && name == p.proxy
            {
                proxy.clone()
            } else {
                name
            };
            ensure!(
                out.get(&name).is_none_or(|old| old == &bytes),
                "Conflicting INI files"
            );
            out.insert(name, bytes);
        }
        if host.managed
            && crate::mfg_nightly::matches(scheme, p.upstream_version.as_deref(), &proxy)
        {
            for (name, bytes) in opti_distribution::prepare(
                c,
                crate::mfg_nightly::package(),
                cancel,
                &mut package_progress,
            )? {
                // These eleven libraries also match the 20261219 and 20261227 nightlies.
                // Keep the newer template. The host must match the exact ASI release.
                if name == "OptiScaler.ini"
                    && crate::rtxmfg::scene_feed(p.upstream_version.as_deref())
                {
                    continue;
                }
                ensure!(out.insert(name, bytes).is_none(), "OptiScaler 配套文件重复");
            }
            if crate::rtxmfg::scene_feed(p.upstream_version.as_deref()) {
                crate::runtime_files::opti_streamline::append_mfg_sr(
                    host,
                    &mut out,
                    c.prefer_github,
                    cancel,
                    &mut package_progress,
                )?;
            }
            let Some(menu_package) =
                crate::mfg_nightly::menu_package(p.upstream_version.as_deref())
            else {
                continue;
            };
            let mut menu = base_archive(c, menu_package, cancel, &mut package_progress)?;
            let host = menu
                .remove(crate::mfg_host::PAYLOAD)
                .context("缺少双语 OptiScaler 主文件")?;
            ensure!(
                out.insert(crate::mfg_host::PAYLOAD.into(), host).is_some(),
                "缺少原配套 OptiScaler 主文件"
            );
        }
    }
    for p in c
        .packages
        .iter()
        .filter(|p| p.scheme_id == scheme && p.component)
    {
        let mut component_progress = |transfer| {
            report(CloudProgress {
                transfer,
                proxy: p.label.clone(),
                package_index: 1,
                package_count: 1,
            })
        };
        for (name, bytes) in archive(c, p, cancel, &mut component_progress)? {
            ensure!(!out.contains_key(&name), "Duplicate component destination");
            out.insert(name, bytes);
        }
    }
    let backend = backend.context("No package selected")?;
    if policy.parameter_profile != crate::presets::MFG_VULKAN {
        core::configure_package(&backend, &mut out)?;
    }
    if scheme == crate::mfg_unlock::x86::SCHEME {
        // Never register stock DXVK or SDK files as globally removable proxies.
        let helper = crate::runtime_files::renodx::prepare_helper(
            c.prefer_github,
            cancel,
            &mut |transfer| {
                report(CloudProgress {
                    transfer,
                    proxy: crate::mfg_unlock::x86::HELPER.into(),
                    package_index: 1,
                    package_count: 1,
                })
            },
        )?;
        for (name, bytes) in helper {
            ensure!(
                out.insert(name, bytes).is_none(),
                "Duplicate helper destination"
            );
        }
    } else {
        remember_images(&out, proxies == [crate::mfg_plugin::ENTRY])?;
    }
    // The public compact catalog also serves pre-2.8 managers. Its shared
    // defaults alone cannot describe a particular Encore archive.
    let policy = if backend == crate::encore::BACKEND {
        crate::presets::policy_for_version(
            policy,
            upstream_version.as_deref().or(version.as_deref()),
        )
    } else {
        policy.clone()
    };
    Ok(Prepared {
        backend,
        version: version.context("No version")?,
        upstream_version,
        files: out,
        scheme_id: scheme.into(),
        policy,
    })
}
fn remember_images(files: &BTreeMap<String, Vec<u8>>, mfg_plugin: bool) -> Result<()> {
    let root = assets::cache_root()?;
    std::fs::create_dir_all(&root)?;
    let _lock = crate::win::game_lock(&root)?;
    let path = root.join("cloud-identities.json");
    let mut hashes: BTreeSet<String> = if path.exists() {
        serde_json::from_value(core::read_json(&path, 1024 * 1024)?)?
    } else {
        BTreeSet::new()
    };
    for (n, b) in files {
        if mfg_plugin
            && (n.starts_with("OptiScaler/streamline/")
                || crate::mfg_nightly::package()
                    .files
                    .iter()
                    .any(|f| f.name == *n))
        {
            continue;
        }
        if n != crate::mfg_host::PAYLOAD && (n.ends_with(".dll") || n.ends_with(".asi")) {
            hashes.insert(crate::cleanup::image_digest(b).context("Invalid DLL image identity")?);
        }
    }
    ensure!(hashes.len() <= 10000, "Cloud identity cache full");
    core::atomic_json(&path, &hashes)
}
pub fn known_image(image: &str) -> bool {
    static ORIGINALS: std::sync::OnceLock<BTreeSet<String>> = std::sync::OnceLock::new();
    if ORIGINALS
        .get_or_init(|| {
            serde_json::from_str(include_str!("../cloud-identities.json"))
                .expect("cleanup image catalog")
        })
        .contains(image)
    {
        return true;
    }
    assets::cache_root()
        .ok()
        .and_then(|r| core::read_json(&r.join("cloud-identities.json"), 1024 * 1024).ok())
        .and_then(|v| serde_json::from_value::<BTreeSet<String>>(v).ok())
        .is_some_and(|h| h.contains(image))
}
/// The offline fixture manifest pins the 4.2.2 archive names, not current
/// release aliases. Never resolve these historical tests against live metadata.
#[cfg(feature = "fixture-tests")]
pub fn fixture_catalog_422() -> Result<Catalog> {
    let compact: CompactCatalog =
        serde_json::from_str(include_str!("../../tests/fixtures/catalog422/catalog.json"))?;
    compact.expand(include_bytes!("../../tests/fixtures/catalog422/index.json"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn pipo_dx12_exposes_all_six_actual_loader_choices() {
        let catalog = bundled();
        let scheme = crate::upstream040::PIPO_SCHEME;
        let choices = catalog.proxies(scheme);
        assert_eq!(choices.len(), 6);
        assert_eq!(catalog.selection_limit(scheme), 1);
        assert!(choices.contains(&"version.dll".into()) && choices.contains(&"dxgi.dll".into()));
    }

    #[test]
    fn download_plan_counts_a_shared_archive_once_for_multiple_proxies() -> anyhow::Result<()> {
        let c = bundled();
        let files = download_files(
            &c,
            DELTA_SCHEME,
            2,
            &["version.dll".into(), "dxgi.dll".into()],
        )?;
        assert_eq!(files.len(), 1);
        let p = selected_package(&c, DELTA_SCHEME, 2, "version.dll")?;
        assert_eq!(files[0].bytes, p.bytes);
        assert_eq!(files[0].id, p.download_file().id);
        Ok(())
    }
    #[test]
    fn archived_cloud_patch_never_competes_with_the_active_or_legacy_default() -> Result<()> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("cloud/bundles");
        let raw = fs::read(dir.join("catalog.json"))?;
        let parse = || serde_json::from_slice::<CompactCatalog>(&raw);
        let bytes = fs::read(
            dir.join("indexes")
                .join(format!("{}.json", parse()?.revision)),
        )?;
        let id = crate::rtxmfg_upgrade::SCHEME;
        let archive = |min: &str, name: &str| ArchivedRelease {
            min_manager_version: min.into(),
            archive: name.into(),
        };
        let previous = bundled()
            .release_package(id, "1.7.3")
            .unwrap()
            .archive
            .clone();
        let with = |items| {
            let mut doc = parse().unwrap();
            doc.schemes.iter_mut().find(|s| s.id == id).unwrap().history = items;
            doc
        };
        let valid = || with(vec![archive("4.3.60", &previous)]);
        let old = valid().expand_for_manager_version(&bytes, "4.3.59")?;
        assert!(old.history.is_empty());
        assert_eq!(old.selected(id).release(), "1.7.3");
        let mut live = valid().expand_for_manager_version(&bytes, "4.3.60")?;
        assert_eq!(live.selected(id).release(), "1.8.0");
        assert_eq!(live.for_release(id, "1.7.3").selected(id).archive, previous);
        let mut snap = bundled();
        snap.history.remove(id);
        live.retain_history(&snap);
        live.validate()?;
        assert!(live.release_package(id, "1.7.3").is_some());
        live.retain_history(&bundled());
        live.validate()?;
        assert_eq!(
            live.releases(id)
                .iter()
                .filter(|p| p.release() == "1.7.3")
                .count(),
            1
        );
        let cache = tempfile::tempdir()?;
        core::atomic_json(&cache.path().join("cloud-catalog-bundles.json"), &live)?;
        assert_eq!(
            cached_at(cache.path()).releases(id).len(),
            live.releases(id).len()
        );
        assert!(
            with(vec![archive("4.3.61", &previous)])
                .expand_for_manager_version(&bytes, "4.3.60")?
                .history
                .is_empty()
        );
        for bad in [
            vec![archive("4.3.60", "missing.zip")],
            vec![archive("4.3.60", &live.selected(id).archive)],
            vec![archive(
                "4.3.60",
                &live.selected(crate::optiscaler_nr::SCHEME).archive,
            )],
            vec![archive("4.3.60", &previous), archive("4.3.60", &previous)],
        ] {
            assert!(
                with(bad)
                    .expand_for_manager_version(&bytes, "4.3.60")
                    .is_err()
            );
        }
        Ok(())
    }

    #[test]
    fn old_managers_can_install_their_last_compatible_patches() -> anyhow::Result<()> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("cloud/bundles");
        let raw = fs::read(dir.join("catalog.json"))?;
        let parse = || serde_json::from_slice::<CompactCatalog>(&raw);
        let index = fs::read(
            dir.join("indexes")
                .join(format!("{}.json", parse()?.revision)),
        )?;
        let old = parse()?.expand_for_manager_version(&index, "4.3.36")?;
        let mut current = parse()?.expand(&index)?;
        // Compare the effective catalogs used online and offline by this client.
        // refresh() also applies the bundled baseline after expanding the remote index.
        current.retain_bundled_versions();
        assert!(!old.is_installable(crate::optiscaler_nr::SCHEME));
        assert!(current.is_installable(crate::optiscaler_nr::SCHEME));
        let previous = parse()?.expand_for_manager_version(&index, "4.3.48")?;
        assert_eq!(
            previous.selected(crate::upstream040::SCHEME).version,
            "0.4.2"
        );
        assert_eq!(
            previous.selected(crate::rtxmfg_upgrade::SCHEME).version,
            "1.7.2"
        );
        assert_eq!(
            previous.selected(crate::optiscaler_nr::SCHEME).version,
            "0.9.98"
        );
        assert_eq!(
            current.selected(crate::upstream040::SCHEME).version,
            "0.4.3"
        );
        assert_eq!(
            current
                .selected(crate::upstream040::SCHEME)
                .upstream_version
                .as_deref(),
            Some(crate::upstream040::BUGFIX2)
        );
        let prior = parse()?.expand_for_manager_version(&index, "4.3.49")?;
        assert_eq!(
            prior
                .selected(crate::upstream040::SCHEME)
                .upstream_version
                .as_deref(),
            Some("0.4.3")
        );
        let fallback = "dlssg-0.4.2-stock-compat";
        assert!(!previous.is_installable(fallback));
        assert_eq!(current.selected(fallback).version, "0.4.2");
        let last = parse()?.expand_for_manager_version(&index, "4.3.58")?;
        let selected = parse()?.expand_for_manager_version(&index, "4.3.59")?;
        let pipo = crate::upstream040::PIPO_SCHEME;
        let opti = crate::optiscaler_nr::SCHEME;
        assert_eq!(last.selected(opti).version, "0.10.11");
        assert_eq!(
            last.selected(pipo).upstream_version.as_deref(),
            Some("0.4.2-pipo")
        );
        assert_eq!(last.selection_limit(pipo), 6);
        assert_eq!(
            last.scheme_policies[pipo].parameter_profile,
            crate::upstream040::PROFILE_041
        );
        assert_eq!(selected.selected(opti).version, "0.10.16");
        let prior = parse()?.expand_for_manager_version(&index, "4.3.66")?;
        assert_eq!(prior.selected(opti).version, "0.10.17");
        assert_eq!(prior.selected(crate::encore::SCHEME).version, "2.7.0");
        for active in [&current, &offline_catalog()] {
            assert_eq!(active.selected(opti).version, "0.10.19");
            assert_eq!(active.selected(crate::encore::SCHEME).version, "2.8.0");
            for id in [opti, crate::encore::SCHEME] {
                assert!(
                    active
                        .releases(id)
                        .iter()
                        .any(|p| p.version == prior.selected(id).version)
                );
            }
            assert_eq!(
                active.selected(pipo).upstream_version.as_deref(),
                Some("0.4.5-pipo")
            );
            assert_eq!(active.selection_limit(pipo), 1);
            assert_eq!(
                active.scheme_policies[pipo].parameter_profile,
                crate::upstream040::PROFILE_043
            );
            assert_eq!(
                active
                    .schemes()
                    .iter()
                    .filter(|s| s.scheme_id == pipo)
                    .count(),
                1
            );
        }
        let stable = parse()?.expand_for_manager_version(&index, "4.3.55")?;
        assert_eq!(
            stable.selected(crate::optiscaler_nr::SCHEME).version,
            "0.10.10"
        );
        let released = parse()?.expand_for_manager_version(&index, "4.3.50")?;
        assert_eq!(
            released.selected(crate::optiscaler_nr::SCHEME).version,
            "0.10.0"
        );
        assert_eq!(
            released.selected("dlssg-transfusion-1.4.5.3").version,
            "2.5.2"
        );
        let before_270 = parse()?.expand_for_manager_version(&index, "4.3.52")?;
        assert_eq!(before_270.selected(crate::encore::SCHEME).version, "2.5.3");
        let next = parse()?.expand_for_manager_version(&index, "4.3.53")?;
        assert_eq!(next.selected(crate::encore::SCHEME).version, "2.7.0");
        assert_eq!(current.selected(crate::encore::SCHEME).version, "2.8.0");
        let pre_miles = parse()?.expand_for_manager_version(&index, "4.3.39")?;
        let hf1 = parse()?.expand_for_manager_version(&index, "4.3.40")?;
        assert_eq!(hf1.selected(crate::rtxmfg_upgrade::SCHEME).version, "1.7.1");
        assert_eq!(
            selected.selected(crate::rtxmfg_upgrade::SCHEME).version,
            "1.7.3"
        );
        let v4361 = parse()?.expand_for_manager_version(&index, "4.3.61")?;
        assert!(!v4361.is_installable(crate::mfg_unlock::SCHEME));
        let standalone = crate::mfg_unlock::SCHEME;
        let dxvk = crate::mfg_unlock::x86::SCHEME;
        assert!(!v4361.is_installable(dxvk));
        let v4362 = parse()?.expand_for_manager_version(&index, "4.3.62")?;
        assert_eq!(v4362.selected(standalone).release(), "2.0.0");
        assert!(!v4362.is_installable(dxvk));
        assert!(v4362.release_package(standalone, "2.1.1").is_none());
        for catalog in [&current, &bundled()] {
            assert!(catalog.is_installable(standalone));
            assert_eq!(catalog.selected(standalone).release(), "2.1.1");
            assert_eq!(
                catalog.release_package(standalone, "2.0.0").unwrap().id,
                v4362.selected(standalone).id
            );
            assert!(catalog.is_installable(dxvk));
            assert_eq!(catalog.selected(dxvk).release(), "2.1.1");
            assert_eq!(catalog.selection_limit(dxvk), 1);
            assert_eq!(catalog.proxies(dxvk), crate::mfg_unlock::x86::PROXIES);
        }
        assert_eq!(
            current.proxies(crate::mfg_unlock::SCHEME),
            crate::mfg_unlock::PROXIES
        );
        let previous_manager = parse()?.expand_for_manager_version(&index, "4.3.60")?;
        assert_eq!(
            previous_manager
                .selected(crate::rtxmfg_upgrade::SCHEME)
                .version,
            "1.8.0"
        );
        let old_menu = parse()?.expand_for_manager_version(&index, "4.3.64")?;
        assert_eq!(
            old_menu.selected(crate::rtxmfg_upgrade::SCHEME).version,
            "1.8.1"
        );
        for catalog in [&current, &offline_catalog()] {
            assert_eq!(
                catalog.selected(crate::rtxmfg_upgrade::SCHEME).version,
                "1.8.2"
            );
            for restored in [DELTA_SCHEME, DELTA_041_SCHEME] {
                assert!(catalog.is_installable(restored));
            }
        }
        for catalog in [
            &old,
            &last,
            &selected,
            &pre_miles,
            &hf1,
            &previous,
            &before_270,
        ] {
            for suspended in [DELTA_SCHEME, DELTA_041_SCHEME] {
                assert!(!catalog.is_installable(suspended));
                assert!(!catalog.schemes().iter().any(|p| p.scheme_id == suspended));
            }
        }
        assert_eq!(
            old.selected(crate::anr::SCHEME).upstream_version.as_deref(),
            Some("0.0.16-B16")
        );
        assert_eq!(old.selected(crate::encore::SCHEME).version, "2.4.1");
        assert!(
            old.skipped_schemes
                .contains_key(crate::upstream040::PIPO_SCHEME)
        );
        let cache = tempfile::tempdir()?;
        let cache_file = cache.path().join("cloud-catalog-bundles.json");
        let ada = crate::mfg_unlock::SCHEME;
        core::atomic_json(&cache_file, &v4361)?;
        assert!(cached_at(cache.path()).is_installable(ada));
        let mut missing = v4361.clone();
        missing.skipped_schemes.remove(ada);
        for rev in [
            "bundles-5029dd24b020cbaa19ed",
            "bundles-2e145bf7371e66935fd1",
        ] {
            missing.revision = rev.into();
            core::atomic_json(&cache_file, &missing)?;
            assert!(cached_at(cache.path()).is_installable(ada));
        }
        missing.revision = "future-reviewed-catalog".into();
        core::atomic_json(&cache_file, &missing)?;
        assert!(!cached_at(cache.path()).is_installable(ada));
        // A later index owns its exclusions, even when this binary has a fallback.
        let mut future = old.clone();
        future.revision = "future-reviewed-catalog".into();
        core::atomic_json(&cache_file, &future)?;
        assert!(!cached_at(cache.path()).is_installable(crate::upstream040::PIPO_SCHEME));

        // Before OptiScaler was registered, the cached index had no entry for it.
        // Use that predecessor's revision when exercising the offline migration.
        let mut predecessor = old;
        predecessor.revision = "bundles-331fa0797a23b5e1e2d2".into();
        predecessor
            .skipped_schemes
            .remove(crate::optiscaler_nr::SCHEME);
        core::atomic_json(&cache_file, &predecessor)?;
        let offline = cached_at(cache.path());
        assert!(offline.is_installable(crate::upstream040::PIPO_SCHEME));
        // Unknown omissions from a previous index stay withdrawn. A 4.3.59 cache
        // and the filtered view of the current index are both known predecessors.
        let mut pre_4360 = selected.clone();
        core::atomic_json(&cache_file, &pre_4360)?;
        for id in [DELTA_041_SCHEME, DELTA_SCHEME] {
            assert!(cached_at(cache.path()).is_installable(id));
            pre_4360.skipped_schemes.remove(id);
        }
        for revision in [
            "bundles-e4589e5388127c311383",
            "bundles-c12e8d1dd8b3befe7984",
            "bundles-bab17980901b8a28f199",
            "bundles-f149f96804a5f52a6e63",
            "bundles-66da1a091c99af835c7e",
            "bundles-d80413eb14ebb0718d16",
        ] {
            pre_4360.revision = revision.into();
            core::atomic_json(&cache_file, &pre_4360)?;
            let migrated = cached_at(cache.path());
            assert_eq!(migrated.revision, revision, "cache rejected");
            assert_eq!(migrated.releases(DELTA_041_SCHEME).len(), 4);
            assert_eq!(migrated.selected(opti).version, "0.10.19");
        }
        pre_4360.revision = "future-reviewed-catalog".into();
        core::atomic_json(&cache_file, &pre_4360)?;
        assert!(
            cached_at(cache.path())
                .releases(DELTA_041_SCHEME)
                .is_empty()
        );
        assert!(!offline.is_installable(crate::upstream040::PIPO_VULKAN_SCHEME));
        assert!(!offline.is_installable(fallback));
        assert_eq!(
            offline
                .schemes()
                .iter()
                .map(|p| &p.scheme_id)
                .collect::<Vec<_>>(),
            current
                .schemes()
                .iter()
                .filter(|p| p.scheme_id != fallback
                    && !matches!(
                        p.scheme_id.as_str(),
                        DELTA_SCHEME
                            | DELTA_041_SCHEME
                            | crate::mfg_unlock::SCHEME
                            | crate::mfg_unlock::x86::SCHEME
                    ))
                .map(|p| &p.scheme_id)
                .collect::<Vec<_>>()
        );
        for id in [
            crate::anr::SCHEME,
            crate::encore::SCHEME,
            crate::upstream040::PIPO_SCHEME,
        ] {
            assert_eq!(current.selected(id).id, bundled().selected(id).id);
        }
        Ok(())
    }
    #[test]
    fn anr_registration_only_supplements_the_reviewed_predecessor() {
        let baseline = bundled();
        let mut prior = baseline.clone();
        prior.packages.retain(|p| p.scheme_id != crate::anr::SCHEME);
        prior.scheme_policies.remove(crate::anr::SCHEME);
        prior.revision = "bundles-6ae5a179dcf09ec348b7".into();
        let mut later_removed = prior.clone();
        later_removed.revision = "future-reviewed-catalog".into();
        retain_newer_baseline(&mut later_removed, &baseline);
        assert!(
            !later_removed
                .scheme_policies
                .contains_key(crate::anr::SCHEME)
        );
        let mut skipped = prior.clone();
        skipped
            .skipped_schemes
            .insert(crate::anr::SCHEME.into(), "unsupported".into());
        retain_newer_baseline(&mut skipped, &baseline);
        assert!(!skipped.scheme_policies.contains_key(crate::anr::SCHEME));
        retain_newer_baseline(&mut prior, &baseline);
        prior.validate().unwrap();
        assert_eq!(
            prior
                .packages
                .iter()
                .filter(|p| p.scheme_id == crate::anr::SCHEME)
                .count(),
            1
        );
        prior.retain_bundled_versions();
        assert_eq!(
            prior
                .packages
                .iter()
                .filter(|p| p.scheme_id == crate::anr::SCHEME)
                .count(),
            1
        );
    }
    #[test]
    fn custom_delta_revision_survives_a_stale_mirror() {
        let baseline = bundled();
        let mut stale = baseline.clone();
        for p in &mut stale.packages {
            if p.scheme_id == DELTA_041_SCHEME {
                p.upstream_version = Some("0.4.1".into());
            }
        }
        stale
            .scheme_policies
            .get_mut(DELTA_041_SCHEME)
            .unwrap()
            .capabilities
            .remove(crate::delta::SIX_X_CAPABILITY);
        retain_newer_baseline(&mut stale, &baseline);
        assert!(
            stale.scheme_policies[DELTA_041_SCHEME]
                .capabilities
                .contains(crate::delta::SIX_X_CAPABILITY)
        );
        assert!(
            stale
                .packages
                .iter()
                .filter(|p| p.scheme_id == DELTA_041_SCHEME)
                .all(|p| p.upstream_version.as_deref() == Some(crate::delta::DELTA_043))
        );
    }

    #[test]
    fn stale_catalog_retains_reviewed_versions_and_reintroduced_schemes() {
        let baseline = bundled();
        let scheme = crate::upstream040::SCHEME;
        let mut stale = baseline.clone();
        for p in &mut stale.packages {
            if p.scheme_id == scheme {
                p.version = "0.3.0".into();
                p.upstream_version = Some("0.3.0".into());
            }
        }
        stale
            .scheme_policies
            .get_mut(scheme)
            .unwrap()
            .parameter_profile = "upstream035".into();
        retain_newer_baseline(&mut stale, &baseline);
        assert_eq!(
            serde_json::to_value(&stale.packages).unwrap(),
            serde_json::to_value(&offline_catalog().packages).unwrap()
        );
        for id in [DELTA_SCHEME, DELTA_041_SCHEME] {
            assert!(stale.is_installable(id));
        }
        assert_eq!(
            stale.scheme_policies[scheme].parameter_profile,
            baseline.scheme_policies[scheme].parameter_profile
        );
        for p in &mut stale.packages {
            if p.scheme_id == scheme {
                p.version = "0.5.0".into();
                p.upstream_version = Some("0.5.0".into());
            }
        }
        retain_newer_baseline(&mut stale, &baseline);
        assert!(
            stale
                .packages
                .iter()
                .filter(|p| p.scheme_id == scheme)
                .all(|p| p.version == "0.5.0")
        );
        stale.scheme_policies.remove(scheme);
        stale.packages.retain(|p| p.scheme_id != scheme);
        retain_newer_baseline(&mut stale, &baseline);
        assert!(!stale.scheme_policies.contains_key(scheme));
        assert!(!stale.packages.iter().any(|p| p.scheme_id == scheme));
    }
    #[test]
    fn dedicated_encore_and_mfg_plugin_routes_do_not_cross_load() {
        let c = super::bundled();
        let mut encore = c
            .packages
            .iter()
            .find(|p| p.scheme_id == crate::encore::SCHEME)
            .unwrap()
            .clone();
        let mut policy = c.scheme_policies[crate::encore::SCHEME].clone();
        encore.proxy = "version.dll".into();
        assert!(!super::package_supports_entry(
            &encore,
            &policy,
            "rtx-encore.asi"
        ));
        policy
            .capabilities
            .insert("encore_dedicated_entries".into());
        assert!(!super::package_supports_entry(
            &encore,
            &policy,
            "winmm.dll"
        ));
        assert!(!super::package_supports_entry(
            &encore,
            &policy,
            "binkw64.dll"
        ));
        encore.proxy = "winhttp.dll".into();
        assert!(super::package_supports_entry(
            &encore,
            &policy,
            "binkw64.dll"
        ));
        assert!(!super::package_supports_entry(
            &encore,
            &policy,
            "version.dll"
        ));
        assert!(!super::package_supports_entry(
            &encore,
            &policy,
            "rtx-encore.asi"
        ));
        encore.proxy = "rtx-encore.asi".into();
        assert!(super::package_supports_entry(
            &encore,
            &policy,
            "rtx-encore.asi"
        ));
        assert!(!super::package_supports_entry(
            &encore,
            &policy,
            "winhttp.dll"
        ));
        let mut mfg = c
            .packages
            .iter()
            .find(|p| p.scheme_id == crate::rtxmfg_upgrade::SCHEME)
            .unwrap()
            .clone();
        let policy = &c.scheme_policies[crate::rtxmfg_upgrade::SCHEME];
        mfg.upstream_version = Some("1.4.2".into());
        assert!(!super::package_supports_entry(
            &mfg,
            policy,
            crate::mfg_plugin::ENTRY
        ));
        mfg.upstream_version = Some("1.5.0".into());
        assert!(super::package_supports_entry(
            &mfg,
            policy,
            crate::mfg_plugin::ENTRY
        ));
        assert!(!super::package_supports_entry(
            &mfg,
            policy,
            "rtx-encore.asi"
        ));
    }
    use super::*;
    #[test]
    fn older_manager_skips_encore_before_resolving_archives_and_falls_back() {
        let current = bundled();
        let legacy = current.packages[0].clone();
        let index = serde_json::to_vec(&serde_json::json!({
            "schema": 1,
            "packages": [legacy],
        }))
        .unwrap();
        let compact = serde_json::json!({
            "schema": 2,
            "revision": "compat-v429",
            "default_scheme": crate::encore::SCHEME,
            "sources": current.sources,
            "index": {
                "url": "https://gitee.com/pandaligx/RTX-FG-Manager/raw/main/cloud/index.json",
                "fallback_url": "https://raw.githubusercontent.com/pandaligx/RTX-FG-Manager/main/cloud/index.json",
                "sha256": core::hash(&index), "bytes": index.len(),
            },
            "schemes": [
                {
                    "id": legacy.scheme_id, "name": legacy.label,
                    "profile": current.scheme_policies[&legacy.scheme_id].parameter_profile,
                    "archives": [legacy.archive],
                },
                {
                    "id": crate::encore::SCHEME, "name": "RTX Encore",
                    "profile": crate::encore::PROFILE, "min_manager_version": "4.2.9",
                    // Intentionally absent: a skipped scheme must not make
                    // older clients reject every usable scheme in the catalog.
                    "archives": ["new-encore-package.zip"],
                },
            ],
        });
        let parsed: CompactCatalog = serde_json::from_value(compact.clone()).unwrap();
        let older = parsed.expand_for_manager_version(&index, "4.2.8").unwrap();
        assert_eq!(older.packages.len(), 1);
        assert_eq!(older.default_scheme, legacy.scheme_id);
        assert!(older.skipped_schemes.contains_key(crate::encore::SCHEME));
        let mut unknown = compact;
        unknown["schemes"][1]["profile"] = "future_unrecognized_protocol".into();
        unknown["schemes"][1]
            .as_object_mut()
            .unwrap()
            .remove("min_manager_version");
        let parsed: CompactCatalog = serde_json::from_value(unknown).unwrap();
        let result = parsed.expand(&index).unwrap();
        assert!(result.skipped_schemes.contains_key(crate::encore::SCHEME));
    }

    #[test]
    fn initial_scheme_is_retired_and_stale_selection_falls_back() {
        let c = bundled();
        assert!(!c.schemes().iter().any(|p| p.scheme_id == "initial"));
        assert!((0..3).all(|series| !c.supports_series("initial", series)));
        assert_eq!(c.selected("initial").scheme_id, c.default_scheme);
        assert!(!c.scheme_policies.contains_key("initial"));
    }
    #[test]
    fn retired_schemes_are_hidden_and_scheme_order_is_stable() {
        let mut c = bundled();
        assert!((0..3).all(|series| !c.supports_series("native-0.2.6-stable", series)));
        let expected = vec![
            "upstream-0.3.5-310-9",
            DELTA_041_SCHEME,
            "rtxfg-0.3.5-dx12-vulkan",
            crate::upstream040::PIPO_SCHEME,
            "rtx40mfg-1.3.3-hf2",
            "dlssg-transfusion-1.4.5.3",
            "mfg-unlocker-1.6.1-compat",
            crate::anr::SCHEME,
            crate::optiscaler_nr::SCHEME,
            crate::mfg_unlock::SCHEME,
            crate::mfg_unlock::x86::SCHEME,
            "dlssg-0.4.2-stock-compat",
        ];
        assert_eq!(
            c.schemes()
                .iter()
                .map(|p| p.scheme_id.as_str())
                .collect::<Vec<_>>(),
            expected
        );
        c.packages.reverse();
        assert_eq!(
            c.schemes()
                .iter()
                .map(|p| p.scheme_id.as_str())
                .collect::<Vec<_>>(),
            expected
        );
        // Retired package metadata remains readable for owned cleanup/restoration.
        assert!(c.scheme_policies.contains_key("native-0.2.6-stable"));
        let retired = crate::upstream040::PIPO_VULKAN_SCHEME;
        assert_eq!(c.selected(retired).scheme_id, retired);
        assert!((0..3).all(|series| !c.supports_series(retired, series)));
        let entries = ["version.dll".into()];
        assert!(download_files(&c, retired, 1, &entries).is_err());
        assert!(
            prepare_with_progress(
                &c,
                retired,
                1,
                &entries,
                &AtomicBool::new(false),
                |_| panic!("retired package started a transfer")
            )
            .is_err()
        );
    }
    #[test]
    fn legacy_delta_policy_migration_is_idempotent_and_narrow() {
        let mut c = bundled();
        c.scheme_policies.get_mut(DELTA_SCHEME).unwrap().gpu_paths =
            vec!["SM75".into(), "SM86".into()];
        c.enable_legacy_delta_sm89();
        c.enable_legacy_delta_sm89();
        assert_eq!(
            c.scheme_policies[DELTA_SCHEME].gpu_paths,
            ["SM75", "SM86", "SM89"]
        );
        assert!(c.supports_series(&c.default_scheme, 2));
        c.scheme_policies.get_mut(DELTA_SCHEME).unwrap().gpu_paths = vec!["SM86".into()];
        c.enable_legacy_delta_sm89();
        // Hardware hints must never gate a user's explicit scheme selection.
        assert_eq!(c.scheme_policies[DELTA_SCHEME].gpu_paths, ["SM86"]);
        assert!(c.supports_series(DELTA_SCHEME, 2));
    }
    #[test]
    fn transfusion_routes_are_single_exact_proxy_and_independent_json() {
        // The stable scheme ID now points at Encore in current catalogs. Keep
        // exercising the immutable legacy protocol with its published index.
        let mut c = bundled();
        let id = "dlssg-transfusion-1.4.5.3";
        c.history.remove(id);
        let historical: serde_json::Value = serde_json::from_str(include_str!(
            "../../cloud/indexes/payload-index-r-27e17f68f3e68de7a12c.json"
        ))
        .unwrap();
        c.packages.retain(|p| p.scheme_id != id);
        c.packages.extend(
            historical["packages"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|p| p["scheme_id"] == id)
                .map(|p| serde_json::from_value::<Package>(p.clone()).unwrap()),
        );
        c.scheme_policies.insert(
            id.into(),
            Policy {
                gpu_paths: vec!["SM75".into(), "SM86".into(), "SM89".into()],
                max_selected_proxies: 1,
                ini_policy: "transfusion_json".into(),
                parameter_profile: crate::transfusion::PROFILE.into(),
                defaults: BTreeMap::new(),
                capabilities: BTreeSet::new(),
            },
        );
        c.validate().unwrap();
        assert!((0..=2).all(|series| c.supports_series(id, series)));
        assert!(!c.supports_series(id, 3));
        assert!(!c.supports_series("absent", 0));
        assert_eq!(c.scheme_source_url(id), Some(crate::transfusion::SOURCE));
        let proxies = c.proxies(id);
        assert_eq!(proxies.len(), 4);
        assert!(
            proxies
                .iter()
                .all(|p| crate::transfusion::PROXIES.contains(&p.as_str()))
        );
        let mut invalid = c.clone();
        invalid
            .scheme_policies
            .get_mut(id)
            .unwrap()
            .max_selected_proxies = 2;
        assert!(invalid.validate().is_err());
        let mut invalid = c.clone();
        invalid
            .packages
            .iter_mut()
            .find(|p| p.scheme_id == id)
            .unwrap()
            .files
            .iter_mut()
            .find(|f| f.name == crate::transfusion::CONFIG)
            .unwrap()
            .name = crate::rtxmfg::CONFIG.into();
        assert!(invalid.validate().is_err());
        assert!(c.supports_series("rtx40mfg-1.3.3-hf2", 0));
        assert!(c.supports_series("rtx40mfg-1.3.3-hf2", 2));
    }
    #[test]
    #[cfg(feature = "fixture-tests")]
    fn all_prepared_packages_match_and_keep_route_configuration() {
        #[derive(Deserialize)]
        struct HistoricalIndex {
            packages: Vec<Package>,
        }
        let c = fixture_catalog_422().unwrap();
        let mut packages = c.packages.clone();
        for index in [
            include_str!("../../tests/fixtures/catalog425/index.json"),
            include_str!("../../cloud/indexes/payload-index-r-27e17f68f3e68de7a12c.json"),
        ] {
            let index: HistoricalIndex = serde_json::from_str(index).unwrap();
            packages.extend(index.packages.into_iter().filter(|p| {
                matches!(
                    p.scheme_id.as_str(),
                    "rtx40mfg-1.3.3-hf2" | "dlssg-transfusion-1.4.5.3"
                )
            }));
        }
        assert_eq!(packages.len(), 26);
        for p in &packages {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/runtime/packages")
                .join(&p.archive);
            let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            let mut files = unpack(p, &bytes).unwrap();
            for backend in &p.backends {
                let original = files[&p.proxy].clone();
                if c.scheme_policies
                    .get(&p.scheme_id)
                    .is_some_and(|policy| policy.parameter_profile == crate::presets::MFG_VULKAN)
                {
                    let values =
                        crate::presets::defaults(crate::presets::MFG_VULKAN, &BTreeMap::new());
                    assert_eq!(
                        crate::presets::configure(
                            &files[core::INI],
                            crate::presets::MFG_VULKAN,
                            &values
                        )
                        .unwrap(),
                        files[core::INI]
                    );
                    continue;
                }
                core::configure_package(backend, &mut files).unwrap();
                assert_eq!(original, files[&p.proxy]);
                if backend == crate::rtxmfg::BACKEND {
                    assert!(!files.contains_key(core::INI));
                    assert_eq!(
                        crate::rtxmfg::read(&files[crate::rtxmfg::CONFIG]).unwrap()["rtx_mode"],
                        "follow"
                    );
                    continue;
                }
                if backend == crate::transfusion::BACKEND {
                    assert!(!files.contains_key(core::INI));
                    assert_eq!(
                        crate::transfusion::read(&files[crate::transfusion::CONFIG]).unwrap()["tf_mode"],
                        "game"
                    );
                    continue;
                }
                if backend == crate::encore::BACKEND {
                    assert!(!files.contains_key(core::INI));
                    crate::encore::validate_cloud_config(&files[crate::encore::CONFIG]).unwrap();
                    assert!(files.contains_key(crate::encore::NOTICES));
                    continue;
                }
                let ini =
                    crate::cleanup::parse_ini(std::str::from_utf8(&files[core::INI]).unwrap());
                if backend == "upstream_sm86" {
                    assert!(!ini["Compatibility"].contains_key("Router"));
                }
                if backend.starts_with("native") {
                    assert_eq!(
                        ini["Compatibility"]["Router"],
                        if backend.ends_with("20") {
                            "SM75"
                        } else {
                            "SM86"
                        }
                    );
                }
                if backend == "upstream_sm86" {
                    assert_eq!(ini["Logging"]["Directory"], "dlssg_sm86\\logs");
                    assert_eq!(ini["Runtime"]["CacheDirectory"], "");
                } else {
                    assert_eq!(ini["Logging"]["Directory"], format!("{}\\logs", core::OWN));
                }
            }
        }
    }
    #[test]
    fn bundle_offline_start_uses_own_cache_and_preserves_previous_clients_cache() {
        let root = tempfile::tempdir().unwrap();
        let old = include_bytes!("../../tests/fixtures/catalog429/catalog.json");
        fs::write(root.path().join("cloud-catalog.json"), old).unwrap();
        assert_eq!(cached_at(root.path()).revision, bundled().revision);
        assert_eq!(
            fs::read(root.path().join("cloud-catalog.json")).unwrap(),
            old
        );
        let mut next = bundled();
        next.revision = "cached-bundle-revision".into();
        next.prefer_github = true;
        core::atomic_json(&root.path().join("cloud-catalog-v3.json"), &next).unwrap();
        assert_eq!(cached_at(root.path()).revision, bundled().revision);
        core::atomic_json(&root.path().join("cloud-catalog-bundles.json"), &next).unwrap();
        assert_eq!(cached_at(root.path()).revision, "cached-bundle-revision");
        fs::write(root.path().join("cloud-catalog-bundles.json"), b"broken").unwrap();
        assert_eq!(cached_at(root.path()).revision, bundled().revision);
    }
    #[test]
    fn reject_invalid_catalog_and_urls() {
        let mut c = bundled();
        c.validate().unwrap();
        c.packages[0].archive = "../evil.zip".into();
        assert!(c.validate().is_err());
        for u in [
            "http://example.org/",
            "file:///c:/a",
            "https://user:pw@example.org/",
        ] {
            assert!(safe_url(u).is_err());
        }
        let mut c = bundled();
        c.packages.push(c.packages[0].clone());
        assert!(c.validate().is_err());
    }
    #[test]
    fn reject_zip_paths_even_with_matching_archive_hash() {
        use std::io::Write;
        let mut p = bundled().packages[0].clone();
        let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
        z.start_file("../version.dll", zip::write::SimpleFileOptions::default())
            .unwrap();
        z.write_all(b"unsafe").unwrap();
        z.start_file(core::INI, zip::write::SimpleFileOptions::default())
            .unwrap();
        z.write_all(b"[Logging]\nLevel=1").unwrap();
        let bytes = z.finish().unwrap().into_inner();
        p.bytes = bytes.len() as u64;
        p.sha256 = core::hash(&bytes);
        assert!(unpack(&p, &bytes).is_err());
    }
    #[test]
    fn reject_corrupt_archive_and_cancel_before_download() {
        let c = bundled();
        assert!(unpack(&c.packages[0], b"wrong").is_err());
        assert!(
            prepare(
                &c,
                &c.default_scheme,
                1,
                &["version.dll".into()],
                &AtomicBool::new(true),
                |_| {}
            )
            .is_err()
        );
        assert!(
            prepare(
                &c,
                "initial-rtx30",
                0,
                &["version.dll".into()],
                &AtomicBool::new(false),
                |_| {}
            )
            .is_err()
        );
    }
}
