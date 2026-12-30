//! Game-scoped deployment recipes. Community content never supplies file paths,
//! download URLs or commands. Installation and parameter application are explicit actions.
use crate::{cloud, core, game_names, neural_runtime, scanner::Game};
use anyhow::{Context, Result, ensure};
use reqwest::{Method, blocking::Client as Http};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};
use zeroize::{Zeroize, Zeroizing};

pub mod discover;
mod feeds;
pub mod game_icons;
mod installs;
mod page_cache;
mod player;
pub use feeds::{FeedCursor, FeedFilter, FeedPage, game_choices};
pub use installs::queue_install;
pub use player::{
    AVATAR_COUNT, LinkedProfiles, PlayerProfile, alias_key, avatar_slot, local_cpu_model,
    valid_nickname,
};

const ORIGIN: &str = "https://recommend.lgxng.cn";
// Existing service origin, used only after normal read routes fail. Keep the
// original HTTPS authority/SNI and certificate checks; never use an IP URL.
// If hosting changes, update this fallback; primary routing always uses DNS.
const ORIGIN_HOST: &str = "recommend.lgxng.cn";
const ORIGIN_IPV4: std::net::Ipv4Addr = std::net::Ipv4Addr::new(111, 230, 186, 38);
pub const NOTES_LIMIT: usize = 5000;
const RESPONSE_LIMIT: u64 = 2 * 1024 * 1024;
// Window instances share one on-disk session. Compare and replace it under the
// same lock so a late response cannot delete a newer window's successful login.
static SESSION_FILE_LOCK: Mutex<()> = Mutex::new(());
fn read_session(root: &Path) -> Result<Option<Session>> {
    let path = core::no_links(&root.join("session.json"))?;
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    ensure!(file.metadata()?.len() <= 65536, "登录凭据无效");
    let mut bytes = Vec::new();
    file.take(65537).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 65536, "登录凭据无效");
    let protected: Vec<u8> = serde_json::from_slice(&bytes)?;
    Ok(Some(serde_json::from_slice(&unseal(&protected, false)?)?))
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct GameIdentity {
    pub id: String,
    pub name: String,
}
impl GameIdentity {
    pub fn new(id: String, name: String) -> Result<Self> {
        let value = Self { id, name };
        value.validate()?;
        Ok(value)
    }
    pub fn custom(name: &str) -> Result<Self> {
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        Self::new(
            format!(
                "custom:{:x}",
                Sha256::digest(name.to_lowercase().as_bytes())
            ),
            name,
        )
    }
    fn validate(&self) -> Result<()> {
        let catalog = self.id.strip_prefix("catalog:q").is_some_and(|s| {
            !s.is_empty() && s.len() <= 19 && s.bytes().all(|b| b.is_ascii_digit())
        });
        let custom = self
            .id
            .strip_prefix("custom:")
            .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()));
        ensure!(
            game_names::valid_key(&self.id) || catalog || custom,
            "推荐的游戏身份无效"
        );
        public_text(&self.name, 120, false)?;
        if custom {
            ensure!(
                self.id
                    == format!(
                        "custom:{:x}",
                        Sha256::digest(
                            self.name
                                .split_whitespace()
                                .collect::<Vec<_>>()
                                .join(" ")
                                .to_lowercase()
                                .as_bytes()
                        )
                    ),
                "推荐的游戏名称不匹配"
            );
        }
        Ok(())
    }
}
pub fn identify(game: &Game, catalog: &game_names::Catalog) -> Option<GameIdentity> {
    if let Some(value) = game.extra.get("recommendation_game")
        && let Ok(id) = serde_json::from_value::<GameIdentity>(value.clone())
        && id.validate().is_ok()
    {
        return Some(id);
    }
    automatic_identity(game, catalog)
}

fn automatic_identity(game: &Game, catalog: &game_names::Catalog) -> Option<GameIdentity> {
    let keys = game_names::keys(game);
    if let Some(entry) = game_names::identified(game, catalog) {
        let stable = entry
            .platform_keys()
            .iter()
            .find(|k| k.starts_with("steam:"))
            .cloned()
            .unwrap_or_else(|| format!("catalog:{}", entry.id().to_lowercase()));
        return GameIdentity::new(stable, entry.chinese().into()).ok();
    }
    // Without a reviewed cross-store mapping, do not guess that separate IDs are the same game.
    let key = (keys.len() == 1).then(|| &keys[0])?;
    GameIdentity::new(key.clone(), game_names::original(game)).ok()
}

/// A local, explicitly confirmed pair. The service keeps each share, vote and
/// author in its original game group. New shares use the platform identity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameLink {
    pub platform: GameIdentity,
    pub historical: GameIdentity,
}
impl GameLink {
    fn valid(&self) -> bool {
        !self.platform.id.starts_with("custom:")
            && self.historical.id.starts_with("custom:")
            && self.platform.validate().is_ok()
            && self.historical.validate().is_ok()
    }
    pub fn saved(game: &Game, active: &GameIdentity) -> Option<Self> {
        let pair: Self =
            serde_json::from_value(game.extra.get("recommendation_link")?.clone()).ok()?;
        (pair.platform.id == active.id && pair.valid()).then_some(pair)
    }
    pub fn accepts(game: &Game, catalog: &game_names::Catalog, id: &str) -> bool {
        if let Some(primary) = identify(game, catalog) {
            primary.accepts_group(id, catalog)
                || Self::saved(game, &primary).is_some_and(|link| link.historical.id == id)
        } else {
            manual_public_group(game, catalog).is_some_and(|group| group.id == id)
        }
    }
}

fn title_key(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn exe_stem(name: &str) -> Option<&str> {
    let (stem, extension) = name.rsplit_once('.')?;
    (extension.eq_ignore_ascii_case("exe")
        && !stem.contains(['/', '\\', ':'])
        && title_key(stem).chars().count() >= 4
        && !matches!(
            title_key(stem).as_str(),
            "launcher"
                | "client"
                | "game"
                | "shipping"
                | "clientwin64shipping"
                | "gamelaunchhelper"
        ))
    .then_some(stem)
}

pub fn search_title(name: &str) -> &str {
    let name = name.trim();
    exe_stem(name).unwrap_or(name)
}

/// An unbound, manually added game may already have shares under its exact
/// public custom ID. Query the ID alone; never send a local path or nickname.
pub fn manual_public_group(game: &Game, catalog: &game_names::Catalog) -> Option<GameIdentity> {
    if !game_names::keys(game).is_empty() || identify(game, catalog).is_some() {
        return None;
    }
    let original = game_names::original(game);
    let title = search_title(&original);
    let key = title_key(title);
    if game_names::manual(game).is_some_and(|alias| title_key(search_title(alias)) != key) {
        return None;
    }
    let base = key.strip_suffix("win64shipping").unwrap_or(&key);
    if base.chars().count() < 4
        || matches!(
            base,
            "launcher"
                | "launcher64"
                | "client"
                | "game"
                | "shipping"
                | "gamelaunchhelper"
                | "gamelauncher"
                | "unrealgame"
                | "bootstrapper"
                | "startgame"
        )
    {
        return None;
    }
    GameIdentity::custom(title).ok()
}

/// Automatic lookups may send a reviewed public title, never an arbitrary
/// filename, local nickname or path. These results still require a choice.
pub fn public_search_title(catalog: &game_names::Catalog, name: &str) -> Option<String> {
    let key = title_key(name);
    let hits = catalog.search(name);
    let mut exact = hits.iter().filter(|e| {
        [e.chinese(), e.original()]
            .iter()
            .any(|n| title_key(n) == key)
    });
    let entry = exact.next()?;
    exact.next().is_none().then(|| entry.chinese().to_owned())
}

/// A filename can suggest a choice, but never binds the game on its own.
pub fn local_link_suggestion(game: &Game, catalog: &game_names::Catalog) -> Option<GameLink> {
    let old = identify(game, catalog)?;
    if !old.id.starts_with("custom:") {
        return None;
    }
    let platform = automatic_identity(game, catalog).or_else(|| {
        let stem = exe_stem(&old.name)?;
        let key = title_key(stem);
        let mut matches = catalog.search(stem).into_iter().filter(|e| {
            [e.original(), e.chinese()]
                .iter()
                .any(|s| title_key(s) == key)
        });
        let hit = matches.next()?;
        matches.next().is_none().then_some(())?;
        GameCandidate::from_entry(&hit).map(|c| c.identity)
    })?;
    Some(GameLink {
        platform,
        historical: old,
    })
}

/// Only send an executable stem that also matches a reviewed public game title.
pub fn historical_search_term(
    game: &Game,
    catalog: &game_names::Catalog,
    active: &GameIdentity,
) -> Option<String> {
    if !identify(game, catalog).is_some_and(|current| current.id == active.id)
        || automatic_identity(game, catalog).is_some_and(|detected| detected.id != active.id)
    {
        return None;
    }
    let entry = if let Some(id) = active.id.strip_prefix("catalog:") {
        catalog.entry(&id.to_ascii_uppercase())?
    } else {
        catalog.matched(std::slice::from_ref(&active.id))?
    };
    let stem = exe_stem(game.exe.rsplit(['/', '\\']).next()?)?;
    [entry.original(), entry.chinese()]
        .iter()
        .any(|s| title_key(s) == title_key(stem))
        .then(|| stem.to_owned())
}

pub fn historical_match(term: &str, hits: &[GameCandidate]) -> Option<GameIdentity> {
    let mut exact = hits.iter().filter(|h| {
        h.shared_count > 0
            && h.identity.id.starts_with("custom:")
            && exe_stem(&h.identity.name).is_some_and(|stem| stem.eq_ignore_ascii_case(term))
    });
    let hit = exact.next()?;
    exact.next().is_none().then(|| hit.identity.clone())
}
pub const PLATFORMS: &[(&str, &str)] = &[
    ("unknown", "来源未注明"),
    ("steam", "Steam"),
    ("epic", "Epic Games"),
    ("gog", "GOG"),
    ("ea", "EA App"),
    ("ubisoft", "Ubisoft Connect"),
    ("xbox", "Xbox / Microsoft Store"),
    ("battlenet", "战网"),
    ("wegame", "WeGame"),
    ("netease", "网易游戏"),
    ("hoyo", "米哈游"),
    ("cube", "方块游戏"),
    ("sonkwo", "杉果"),
    ("standalone", "独立客户端"),
];

pub fn platform(game: &Game) -> &'static str {
    let keys = game_names::keys(game);
    let names: BTreeSet<_> = keys
        .iter()
        .filter_map(|k| k.split_once(':').map(|v| v.0))
        .map(|s| match s {
            "gog_slug" => "gog",
            "epic_slug" => "epic",
            v => v,
        })
        .collect();
    if names.is_empty()
        && game
            .extra
            .get("name_identity")
            .and_then(|v| v["source"].as_str())
            == Some("NetEase")
    {
        "netease"
    } else if names.len() == 1 {
        PLATFORMS
            .iter()
            .find(|(code, _)| names.contains(code))
            .map_or("unknown", |p| p.0)
    } else {
        "unknown"
    }
}
pub fn platform_label(platform: &str) -> &'static str {
    let code = match platform {
        "epic_slug" => "epic",
        "gog_slug" => "gog",
        other => other,
    };
    PLATFORMS
        .iter()
        .find(|p| p.0 == code)
        .map_or("来源未注明", |p| p.1)
}
#[derive(Clone)]
pub struct GameCandidate {
    pub identity: GameIdentity,
    keys: Vec<String>,
    pub original: String,
    pub platforms: Vec<String>,
    pub shared_count: u64,
}
impl GameCandidate {
    pub fn from_entry(entry: &game_names::Entry) -> Option<Self> {
        let id = entry
            .platform_keys()
            .iter()
            .find(|k| k.starts_with("steam:"))
            .cloned()
            .unwrap_or_else(|| format!("catalog:{}", entry.id().to_lowercase()));
        Some(Self {
            identity: GameIdentity::new(id, entry.chinese().into()).ok()?,
            keys: entry.platform_keys().to_vec(),
            original: entry.original().into(),
            platforms: candidate_platforms(entry.platform_keys()),
            shared_count: 0,
        })
    }
}
fn candidate_platforms(keys: &[String]) -> Vec<String> {
    keys.iter()
        .filter_map(|k| k.split_once(':'))
        .map(|(p, _)| platform_label(p))
        .filter(|p| *p != "来源未注明")
        .map(str::to_owned)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}
fn public_text(value: &str, max: usize, empty: bool) -> Result<()> {
    static PRIVATE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?i)([a-z]:[\\/]|\\\\|https?://|/Users/|/home/)")
            .expect("public text pattern")
    });
    ensure!(
        (empty || !value.trim().is_empty())
            && value.chars().count() <= max
            && !value
                .chars()
                .any(|c| c.is_control() && c != '\n' && c != '\t'
                    || matches!(c,'<'|'>'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
            && !PRIVATE.is_match(value),
        "备注或名称含有路径、链接或无效字符"
    );
    Ok(())
}
mod creator_links;
mod release;
pub use creator_links::{CreatorLinks, extract_share_url};
pub use release::PatchPlan;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct Recipe {
    pub schema: u32,
    pub game: GameIdentity,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub subtitle: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cpu_model: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author_name: String,
    pub notes: String,
    #[serde(default, skip_serializing_if = "CreatorLinks::is_empty")]
    pub links: CreatorLinks,
    pub scheme: String,
    pub patch_version: String,
    pub entries: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mfg_asi: Option<crate::rtxmfg::sharing::Install>,
    pub renderer: String,
    pub gpu_model: String,
    pub driver: String,
    pub gpu_alias: String,
    pub neural_runtime: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presets: Option<crate::recommendation_presets::Snapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtimes: Option<crate::recommendation_runtimes::Snapshot>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub platform: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub edition: String,
}
impl Recipe {
    // The deployed v1 API and older managers already support standalone plus
    // a human-readable edition. Keep that public format valid across upgrades.
    fn for_service(&self) -> std::borrow::Cow<'_, Self> {
        if self.platform != "netease" {
            return std::borrow::Cow::Borrowed(self);
        }
        let mut wire = self.clone();
        wire.platform = "standalone".into();
        wire.edition = if self.edition.is_empty() {
            NETEASE_EDITION.into()
        } else {
            format!("{NETEASE_EDITION} / {}", self.edition)
        };
        std::borrow::Cow::Owned(wire)
    }

    pub fn check_runtime_selection(&self) -> Result<()> {
        if let Some(snapshot) = &self.runtimes {
            snapshot.compatible_with(&self.scheme, &self.entries)?;
        }
        if self.neural_runtime == "310.9.16" {
            crate::recommendation_runtimes::ensure_nr_scheme(&self.scheme)?;
        }
        Ok(())
    }
    pub fn completes_encore(
        &self,
        available: &str,
        action: crate::recommendation_presets::Action,
    ) -> bool {
        self.scheme == crate::encore::SCHEME
            && crate::encore::supports_200(Some(available))
            && (action.installs() || action.runtimes())
    }
    /// Use the author's recorded revision, including historical patch variants.
    fn project_title(&self) -> String {
        let project = match self.scheme.as_str() {
            crate::upstream040::SCHEME | "dlssg-0.4.2-stock-compat" => "Dlssg",
            cloud::DELTA_SCHEME | cloud::DELTA_041_SCHEME => "小南瓜方案",
            crate::upstream040::PIPO_SCHEME | "pipotoufik-mfg-vulkan-sm86-7" => {
                "Dlssg_for_sm86-MFG-version"
            }
            crate::encore::SCHEME => "RTX Encore",
            "rtx40mfg-1.3.3-hf2" | crate::recommendation_presets::MFG_161_COMPAT => "MFG Unlocker",
            crate::anr::SCHEME => "ANR FG",
            crate::mfg_unlock::SCHEME => "MFG Unlock (RenoDX)",
            crate::mfg_unlock::x86::SCHEME => "MFG Unlock (RenoDX) · 32-bit DXVK",
            crate::optiscaler_nr::SCHEME => "OptiScaler NR",
            other => other,
        };
        let version = if self.scheme == crate::anr::SCHEME {
            crate::anr::display_version(&self.patch_version)
        } else if self.scheme == crate::upstream040::PIPO_SCHEME {
            self.patch_version.trim_end_matches("-pipo").to_owned()
        } else {
            self.patch_version.clone()
        };
        format!("{project} {version}")
    }
    pub fn suggested_title(&self) -> String {
        let suffix = self.project_title();
        let gpu = self.gpu_model.trim();
        let gpu = gpu
            .strip_prefix("NVIDIA GeForce ")
            .or_else(|| gpu.strip_prefix("NVIDIA "))
            .unwrap_or(gpu);
        if gpu.is_empty() || gpu.eq_ignore_ascii_case("unknown") || gpu == "未知" {
            return suffix.chars().take(80).collect();
        }
        let available = 80_usize.saturating_sub(suffix.chars().count() + 3);
        if available == 0 {
            return suffix.chars().take(80).collect();
        }
        let gpu = gpu.chars().take(available).collect::<String>();
        format!("{} · {suffix}", gpu.trim_end())
    }

    pub fn display_title(&self) -> String {
        match self.title.as_str() {
            "我的可用方案" | "My working setup" => self.suggested_title(),
            _ => self.title.clone(),
        }
    }
    pub fn installation_entries(&self, catalog: &cloud::Catalog) -> &[String] {
        if self.scheme == crate::upstream040::PIPO_SCHEME
            && self.patch_version == "0.4.2-pipo"
            && catalog
                .release_package(&self.scheme, &self.patch_version)
                .is_none()
            && catalog.selection_limit(&self.scheme) == 1
        {
            return crate::upstream040::pipo_single_entry(&self.entries);
        }
        &self.entries
    }
    pub fn validate(&self, catalog: &cloud::Catalog) -> Result<()> {
        self.validate_public()?;
        ensure!(
            catalog.is_installable(&self.scheme),
            "此方案已下架，不能自动替换为其他项目"
        );
        let selection = catalog.for_release(&self.scheme, &self.patch_version);
        let catalog = selection.as_ref();
        let allowed = catalog.proxies(&self.scheme);
        ensure!(
            self.installation_entries(catalog).len() <= catalog.selection_limit(&self.scheme)
                && self.entries.iter().all(|p| allowed.contains(p)),
            "当前版本不再支持此推荐的 DLL 入口，请选择其他分享"
        );
        Ok(())
    }
    /// Reading historical cards must not depend on the currently available downloads.
    fn validate_public(&self) -> Result<()> {
        static SCHEME: LazyLock<regex::Regex> =
            LazyLock::new(|| regex::Regex::new(r"^[a-z0-9][a-z0-9.-]+$").expect("scheme pattern"));
        static LOADER: LazyLock<regex::Regex> = LazyLock::new(|| {
            regex::Regex::new(r"^[a-zA-Z0-9_-]+\.(dll|asi)$").expect("loader pattern")
        });
        static VERSION: LazyLock<regex::Regex> = LazyLock::new(|| {
            regex::Regex::new(r"^\d+\.\d+\.\d+(?:[-+][a-zA-Z0-9.-]+)?$").expect("version pattern")
        });
        self.links.normalized()?;
        if let Some(install) = &self.mfg_asi {
            install.validate(&self.scheme, &self.patch_version, &self.entries)?;
            ensure!(
                !self.presets.as_ref().is_some_and(|p| p
                    .values
                    .keys()
                    .any(|key| key.starts_with("rtx_xemfg") || key == "rtx_feed_quality")),
                "此分享需要匹配的 MFG Unlocker 插件版本"
            );
        }
        ensure!(
            self.mfg_asi.is_some()
                || !self
                    .presets
                    .as_ref()
                    .is_some_and(|p| p.values.keys().any(|key| crate::rtxmfg::asi::local(key))),
            "此分享需要匹配的 MFG Unlocker 插件版本"
        );
        if self.scheme == crate::mfg_unlock::x86::SCHEME {
            ensure!(
                self.entries.len() == 1
                    && crate::mfg_unlock::x86::PROXIES.contains(&self.entries[0].as_str()),
                "请选择 DX9 或 DX11"
            );
            ensure!(
                self.neural_runtime == "none"
                    && self
                        .runtimes
                        .as_ref()
                        .is_none_or(|s| s.components.is_empty()),
                "32 位版已包含独立运行库，请勿混用游戏的 64 位运行库。"
            );
        }
        ensure!(self.schema == 1, "此推荐需要更新管理器");
        crate::recommendation_presets::validate_scheme_version(&self.scheme, &self.patch_version)?;
        if self.scheme == crate::recommendation_presets::MFG_161_COMPAT {
            ensure!(
                self.neural_runtime == "none"
                    && self
                        .runtimes
                        .as_ref()
                        .is_none_or(|r| r
                            .components
                            .iter()
                            .all(|c| c.kind != "nr"
                                && (c.source != "managed" || c.kind == "streamline"))),
                "MFG 1.6.1 不支持 DLSSNR 或独立 XeSS 运行库"
            );
        }
        if let Some(presets) = &self.presets {
            presets.validate(&self.scheme, &self.patch_version)?;
        }
        if let Some(runtimes) = &self.runtimes {
            runtimes.validate()?;
            ensure!(
                self.scheme == crate::mfg_unlock::SCHEME
                    || !runtimes
                        .components
                        .iter()
                        .any(|c| c.kind == crate::runtime_files::renodx::KIND),
                "此方案不支持 MFG Unlock 专用 Streamline"
            );
            for ext in runtimes
                .components
                .iter()
                .filter(|c| c.kind == crate::runtime_files::opti_accel::KIND)
            {
                ensure!(
                    self.scheme == crate::optiscaler_nr::SCHEME
                        && ext.package_version.as_ref() == Some(&self.patch_version),
                    "OptiScaler 扩展版本不匹配"
                );
            }
            if runtimes.has_yanyun() {
                ensure!(
                    self.neural_runtime == "none"
                        && crate::runtime_files::yanyun::supports_scheme(
                            &self.scheme,
                            &self.patch_version
                        )
                        && crate::runtime_files::yanyun::version_entry(&self.entries),
                    "燕云套件需要匹配的补丁版本及 version.dll 入口"
                );
            }
        }
        self.game.validate()?;
        ensure!(
            self.platform.is_empty() || PLATFORMS.iter().any(|p| p.0 == self.platform),
            "推荐游戏平台无效"
        );
        public_text(&self.edition, 80, true)?;
        ensure!(
            self.author_name.chars().count() <= 32
                && !self
                    .author_name
                    .chars()
                    .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')),
            "分享者名字最多 32 个字符，只能写一行"
        );
        public_text(&self.author_name, 32, true)?;
        for line in [&self.subtitle, &self.cpu_model] {
            public_text(line, 80, true)?;
            ensure!(
                !line
                    .chars()
                    .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')),
                "副标题和 CPU 型号只能写一行"
            );
        }
        ensure!(
            self.platform != "netease" || self.edition.chars().count() <= 73,
            "网易游戏的版本说明最多可填 73 个字符"
        );
        for (text, max, empty) in [
            (&self.title, 80, false),
            (&self.notes, NOTES_LIMIT, true),
            (&self.gpu_model, 80, true),
            (&self.driver, 40, true),
        ] {
            public_text(text, max, empty)?;
        }
        ensure!(
            self.scheme.len() <= 80 && SCHEME.is_match(&self.scheme),
            "推荐方案标识无效"
        );
        ensure!(self.entries.len() <= 6, "每条分享最多包含 6 个 DLL 入口。");
        ensure!(
            !self.entries.is_empty()
                && (self.scheme != crate::mfg_unlock::SCHEME
                    || self.entries.len() == 1
                        && crate::mfg_unlock::PROXIES.contains(&self.entries[0].as_str()))
                && (self.scheme != crate::rtxmfg_upgrade::SCHEME
                    || !crate::rtxmfg::scene_feed(Some(&self.patch_version))
                    || self.entries.len() == 1)
                && (self.scheme != crate::upstream040::PIPO_SCHEME
                    || self.patch_version != crate::upstream040::PIPO_045
                    || self.entries.len() == 1)
                && self.entries.len() == self.entries.iter().collect::<BTreeSet<_>>().len()
                && self.entries.iter().all(|p| p.len() <= 80
                    && (LOADER.is_match(p) || p == "OptiScaler/plugins/MFGUnlocker.asi")),
            "推荐包含不支持的 DLL 入口"
        );
        ensure!(
            !self
                .entries
                .iter()
                .any(|p| p.to_lowercase().ends_with(".asi"))
                || self.entries.len() == 1,
            "插件与代理入口不能同时使用"
        );
        ensure!(
            self.patch_version.len() <= 40 && VERSION.is_match(&self.patch_version),
            "推荐的补丁版本无效"
        );
        ensure!(
            ["dx12", "dx11", "vulkan", "unknown"].contains(&self.renderer.as_str())
                && (matches!(self.gpu_alias.as_str(), "unknown" | "unchanged")
                    || self.required_gpu_name().is_some())
                && ["none", "310.9.16", "unknown"].contains(&self.neural_runtime.as_str()),
            "推荐包含未知选项"
        );
        Ok(())
    }
    /// Stable scheme IDs identify projects; version differences always remain visible.
    pub fn available_version(&self, catalog: &cloud::Catalog) -> Result<String> {
        self.validate(catalog)?;
        if let Some(exact) = catalog.release_package(&self.scheme, &self.patch_version) {
            return Ok(exact.release().to_owned());
        }
        let payload = catalog.selected(&self.scheme);
        let current = payload
            .upstream_version
            .as_deref()
            .unwrap_or(&payload.version);
        ensure!(
            semver::Version::parse(current)? >= semver::Version::parse(&self.patch_version)?,
            "推荐使用的补丁比当前版本新，请先刷新资源或更新管理器"
        );
        Ok(current.to_owned())
    }
    pub fn required_gpu_name(&self) -> Option<&'static str> {
        // Preserve the two compact IDs from the original API. A model is
        // always resolved through the local catalog, never arbitrary text.
        let name = match self.gpu_alias.as_str() {
            "rtx4060" => "NVIDIA GeForce RTX 4060",
            "rtx5090" => "NVIDIA GeForce RTX 5090",
            other => other,
        };
        crate::gpu_alias::NAMES
            .iter()
            .copied()
            .find(|candidate| *candidate == name)
    }
}
/// Read applied settings and runtime version resources. Known managed XeSS SDK
/// association checks its two owned DLL hashes; no game DLL is uploaded or run.
pub fn installed_recipe(
    game: &Game,
    identity: GameIdentity,
    catalog: &cloud::Catalog,
    gpu: String,
    driver: String,
) -> Result<Recipe> {
    let mut found: Option<Recipe> = None;
    let mut native_plugin = None;
    let mut unverified_native = false;
    let targets = game.deployment_targets();
    let multiple = targets.len() > 1;
    for target in targets {
        let record = core::record(&target.directory)?
            .context("请先为当前游戏安装补丁，再分享已测试的方案")?;
        target.validate_record(&record)?;
        ensure!(!record.cache_pending, "请先处理当前游戏的残留文件");
        let helper = record.backend == crate::mfg_unlock::x86::BACKEND;
        let runtimes = if helper {
            crate::recommendation_runtimes::Snapshot {
                schema: 1,
                components: Vec::new(),
            }
        } else {
            crate::recommendation_runtimes::capture(&target)?
        };
        let nr = neural_runtime::inspect(&target);
        let mut entries = record.selected();
        entries.sort();
        let current = Recipe {
            mfg_asi: crate::rtxmfg::sharing::Install::capture(&target, &record)?,
            author_name: String::new(),
            subtitle: String::new(),
            cpu_model: String::new(),
            links: CreatorLinks::default(),
            schema: 1,
            platform: platform(game).into(),
            edition: String::new(),
            game: identity.clone(),
            title: String::new(),
            notes: String::new(),
            scheme: record
                .scheme_id
                .clone()
                .context("此安装记录没有方案信息，请先升级补丁")?,
            patch_version: record
                .upstream_version
                .clone()
                .or(record.payload_version.clone())
                .context("此安装记录没有补丁版本")?,
            entries,
            renderer: "unknown".into(),
            gpu_model: gpu.clone(),
            driver: driver.clone(),
            gpu_alias: "unknown".into(),
            neural_runtime: if !helper && nr.present && !runtimes.has_yanyun() {
                nr.version
                    .filter(|v| v == "310.9.16")
                    .unwrap_or("unknown".into())
            } else {
                "none".into()
            },
            presets: None,
            runtimes: (!helper).then_some(runtimes),
        };
        let mut current = current;
        current.title = current.suggested_title();
        // MFG's installer manages the ASI host. Its private Streamline receipt
        // is not a standalone OptiScaler NR runtime for the recipient.
        if current.scheme == crate::rtxmfg_upgrade::SCHEME
            && let Some(runtimes) = &mut current.runtimes
        {
            runtimes
                .components
                .retain(|c| c.kind != crate::runtime_files::opti_streamline::KIND);
        }
        if current.scheme == crate::recommendation_presets::MFG_161_COMPAT {
            // Unrelated runtime files can remain after switching patches. They
            // must not become an installation requirement for this older MFG.
            current.neural_runtime = "none".into();
            if let Some(runtimes) = &mut current.runtimes {
                runtimes.components.retain(|c| {
                    c.kind != "nr" && (c.source != "managed" || c.kind == "streamline")
                });
            }
        }
        current.presets = Some(crate::recommendation_presets::capture(
            &target,
            catalog,
            &current.scheme,
            &current.patch_version,
        )?);
        current.validate(catalog)?;
        // A secondary renderer may have no native Streamline integration at all.
        // Compare versions only among renderers that actually use the plugins.
        if multiple && let Some(snapshot) = &mut current.runtimes {
            if let Some(index) = snapshot
                .components
                .iter()
                .position(|c| c.kind == "streamline")
            {
                let component = snapshot.components.remove(index);
                ensure!(
                    native_plugin
                        .as_ref()
                        .is_none_or(|known| known == &component),
                    "各目录的 Streamline 插件版本不同"
                );
                native_plugin = Some(component);
            } else {
                unverified_native |=
                    crate::runtime_files::inspect(&target, "streamline").applicable;
            }
        }
        if let Some(old) = &found {
            ensure!(
                old.scheme == current.scheme
                    && old.entries == current.entries
                    && old.mfg_asi == current.mfg_asi
                    && old.patch_version == current.patch_version
                    && old.presets == current.presets
                    && old.runtimes == current.runtimes
                    && old.neural_runtime == current.neural_runtime,
                "多个目录安装的方案不一致，请先统一后再分享"
            );
        } else {
            found = Some(current);
        }
    }
    let mut recipe = found.context("未找到游戏的部署目录")?;
    if let (Some(component), Some(snapshot)) = (native_plugin, &mut recipe.runtimes) {
        ensure!(!unverified_native, "各目录的 Streamline 插件版本不同");
        snapshot.components.push(component);
    }
    Ok(recipe)
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct Card {
    pub id: String,
    pub author: String,
    #[serde(default)]
    pub avatar: u8,
    /// Owner-only byline under the account nickname. Never persist in the public feed.
    #[serde(default, skip_serializing)]
    pub own_signature: Option<String>,
    #[serde(default, skip_serializing)]
    pub own_game_icon: bool,
    pub revision: u64,
    pub updated_at: u64,
    #[serde(default)]
    pub created_at: Option<u64>,
    pub likes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub downloads: Option<u64>,
    pub liked: bool,
    #[serde(default)]
    pub dislikes: u64,
    #[serde(default)]
    pub disliked: bool,
    #[serde(default)]
    pub reported: bool,
    pub mine: bool,
    pub status: String,
    #[serde(
        deserialize_with = "read_card_content",
        serialize_with = "write_card_content"
    )]
    pub content: Recipe,
}

const NETEASE_EDITION: &str = "网易官服";

fn read_card_content<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Recipe, D::Error> {
    let mut recipe = Recipe::deserialize(d)?;
    if recipe.platform == "standalone" {
        let edition = if recipe.edition == NETEASE_EDITION {
            Some("")
        } else {
            recipe
                .edition
                .strip_prefix(NETEASE_EDITION)
                .and_then(|s| s.strip_prefix(" / "))
        };
        if let Some(edition) = edition {
            recipe.edition = edition.to_owned();
            recipe.platform = "netease".into();
        }
    }
    Ok(recipe)
}

fn write_card_content<S: serde::Serializer>(recipe: &Recipe, s: S) -> Result<S::Ok, S::Error> {
    recipe.for_service().serialize(s)
}
impl Card {
    /// The latest content revision is shown even when the publication date exists.
    pub fn has_update(&self) -> bool {
        self.created_at
            .is_none_or(|created| self.updated_at > created)
    }

    pub fn clear_viewer_flags(&mut self) {
        self.own_signature = None;
        self.own_game_icon = false;
        self.mine = false;
        self.liked = false;
        self.disliked = false;
        self.reported = false;
    }

    fn validate(&self, game: &str, _catalog: &cloud::Catalog) -> Result<()> {
        ensure!(
            self.content.game.id == game
                && uuid::Uuid::parse_str(&self.id).is_ok()
                && uuid::Uuid::parse_str(&self.author).is_ok()
                && self.revision > 0
                && !(self.liked && self.disliked)
                && ["visible", "hidden"].contains(&self.status.as_str()),
            "推荐不属于当前游戏或格式无效"
        );
        if let Some(name) = &self.own_signature {
            ensure!(self.mine, "推荐服务返回格式无效");
            public_text(name, 32, true)?;
        }
        self.content.validate_public()
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct Page {
    pub items: Vec<Card>,
    pub total: u64,
    pub next_offset: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    group_keys: Vec<String>,
    #[serde(default, skip_serializing)]
    my_avatar: Option<u8>,
    #[serde(default, skip_serializing)]
    my_profiles: Option<LinkedProfiles>,
}
impl Page {
    fn make_public(&mut self) {
        self.my_avatar = None;
        self.my_profiles = None;
        self.items.retain(|card| card.status == "visible");
        for card in &mut self.items {
            card.clear_viewer_flags();
        }
    }

    fn validate(&self, id: &str, catalog: &cloud::Catalog) -> Result<()> {
        ensure!(
            self.items.len() <= 24
                && self.total <= 1000000
                && self.next_offset.is_none_or(|v| v <= 1_000_000)
                && self.group_keys.len() <= 512
                && self.group_keys.iter().all(|key| key.len() <= 190),
            "推荐列表格式无效"
        );
        if let Some(profiles) = &self.my_profiles {
            profiles.validate()?;
        }
        for card in &self.items {
            card.validate(id, catalog)?;
        }
        Ok(())
    }
}
pub fn valid_email(value: &str) -> bool {
    let Some((local, domain)) = value.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !value.chars().any(char::is_whitespace)
        && value.len() <= 254
        && domain.contains('.')
        && !domain.contains('@')
        && domain.split('.').all(|part| !part.is_empty())
}
pub fn email_suggestions(value: &str) -> Vec<String> {
    let value = value.trim();
    if value.is_empty() || value.chars().any(char::is_whitespace) {
        return vec![];
    }
    let (local, prefix) = value.split_once('@').unwrap_or((value, ""));
    const DOMAINS: [&str; 5] = ["qq.com", "163.com", "126.com", "outlook.com", "gmail.com"];
    let prefix = prefix.to_ascii_lowercase();
    if local.is_empty() || prefix.contains('@') {
        return vec![];
    }
    DOMAINS
        .iter()
        .filter(|domain| domain.starts_with(&prefix) && **domain != prefix)
        .map(|d| format!("{local}@{d}"))
        .collect()
}
pub fn pasted_otp(text: &str) -> Option<String> {
    let text = text.trim();
    (text.len() == 6 && text.bytes().all(|b| b.is_ascii_digit())).then(|| text.to_owned())
}
/// A full address takes precedence; a selected suffix only completes an account name.
pub fn complete_email(value: &str, domain: &str) -> String {
    let value = value.trim();
    if value.is_empty() || value.contains('@') || domain.is_empty() {
        value.to_owned()
    } else {
        format!("{value}@{domain}")
    }
}
#[derive(Clone, Copy, Default, Debug, Eq, PartialEq)]
pub enum CardSort {
    #[default]
    Likes,
    Updated,
    Downloads,
}
impl CardSort {
    pub fn key(self) -> &'static str {
        match self {
            Self::Likes => "likes",
            Self::Updated => "updated",
            Self::Downloads => "downloads",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Likes => "点赞最多",
            Self::Updated => "最近更新",
            Self::Downloads => "下载最多",
        }
    }
    fn compare(self, a: &Card, b: &Card) -> std::cmp::Ordering {
        match self {
            Self::Likes => b.likes.cmp(&a.likes),
            Self::Updated => std::cmp::Ordering::Equal,
            Self::Downloads => b.downloads.cmp(&a.downloads),
        }
        .then(b.updated_at.cmp(&a.updated_at))
        .then(a.id.cmp(&b.id))
    }
    pub fn rank(self, items: &mut [Card]) {
        items.sort_by(|a, b| self.compare(a, b));
    }
}
pub fn rank(items: &mut [Card]) {
    CardSort::Likes.rank(items);
}
pub fn date(timestamp: u64) -> Option<String> {
    chrono::DateTime::from_timestamp(i64::try_from(timestamp).ok()?, 0).map(|v| {
        v.with_timezone(&chrono::Local)
            .format("%Y-%m-%d")
            .to_string()
    })
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct Session {
    token: String,
    pub expires_at: i64,
    pub user: User,
}
impl Drop for Session {
    fn drop(&mut self) {
        self.token.zeroize();
    }
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct User {
    pub id: String,
    pub admin: bool,
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct Challenge {
    pub challenge: String,
    pub expires_in: u32,
    pub retry_after: u32,
}
#[derive(Clone)]
pub struct Client {
    network: Arc<Mutex<NetworkRoute>>,
    root: PathBuf,
    auth: Arc<Mutex<AuthState>>,
    #[cfg(test)]
    origin: String,
    #[cfg(test)]
    http_factory: Option<HttpFactory>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NetworkRoute {
    System,
    DirectIpv4,
    OriginIpv4,
}
#[cfg(test)]
type HttpFactory = Arc<dyn Fn(NetworkRoute) -> Result<Http> + Send + Sync>;
fn preferred_network(root: &Path) -> NetworkRoute {
    // Reuse only a recent successful route from our bounded diagnostic. The
    // file cannot supply a URL, proxy or IP; failures always try other routes.
    let read = || -> Option<NetworkRoute> {
        let report = core::read_json(&root.join("connection-status.json"), 4096).ok()?;
        let checked = chrono::DateTime::parse_from_rfc3339(report["checkedAt"].as_str()?).ok()?;
        let age = chrono::Utc::now()
            .signed_duration_since(checked)
            .num_seconds();
        if !(0..=7 * 86400).contains(&age) {
            return None;
        }
        let attempt = report["attempts"]
            .as_array()?
            .iter()
            .rev()
            .find(|a| a["outcome"] == "ok")?;
        match attempt["route"].as_str()? {
            "system" => Some(NetworkRoute::System),
            "direct_ipv4" => Some(NetworkRoute::DirectIpv4),
            "origin_ipv4" => Some(NetworkRoute::OriginIpv4),
            _ => None,
        }
    };
    read().unwrap_or(NetworkRoute::System)
}
#[derive(Default)]
struct AuthState {
    session: Option<Session>,
    expired: bool,
}
#[derive(Debug)]
enum ServiceError {
    LoginExpired,
    Unavailable,
    Connection,
    TimedOut,
    Gateway,
    CodeWait(u64),
    Api(&'static str),
}
impl std::fmt::Display for ServiceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::LoginExpired => "登录已过期，请重新获取邮箱验证码",
            Self::Unavailable => "推荐服务暂时无法连接，请稍后刷新",
            Self::Connection => "连接推荐服务失败，请稍后刷新",
            Self::TimedOut => "连接推荐服务超时，请稍后刷新",
            Self::Gateway => "推荐服务返回非数据页面，请稍后刷新或联系维护者",
            Self::CodeWait(_) => "验证码已请求，请稍后重发",
            Self::Api(message) => message,
        })
    }
}
impl std::error::Error for ServiceError {}

/// Cooldown for this mailbox only. Never retry a code request automatically.
pub fn code_retry_delay(error: &anyhow::Error) -> Option<Duration> {
    match error.downcast_ref::<ServiceError>() {
        Some(ServiceError::CodeWait(seconds)) => Some(Duration::from_secs(*seconds)),
        _ => None,
    }
}

/// Only connection/server outages may be presented as offline browsing.
pub fn allows_offline_cache(error: &anyhow::Error) -> bool {
    matches!(
        error.downcast_ref::<ServiceError>(),
        Some(
            ServiceError::Unavailable
                | ServiceError::Connection
                | ServiceError::TimedOut
                | ServiceError::Gateway
        )
    )
}
pub fn offline_cache_notice(error: &anyhow::Error) -> &'static str {
    match error.downcast_ref::<ServiceError>() {
        Some(ServiceError::TimedOut) => "连接超时，暂显示缓存；请稍后刷新",
        Some(ServiceError::Connection) => "连接失败，暂显示缓存；请稍后刷新",
        Some(ServiceError::Gateway) => "服务响应异常，暂显示缓存；请稍后刷新或联系维护者",
        _ => "推荐服务暂时不可用，当前显示缓存，请稍后刷新",
    }
}
fn connection_attempt<T>(route: NetworkRoute, elapsed: Duration, result: &Result<T>) -> Value {
    let outcome = match result {
        Ok(_) => "ok",
        Err(e) => match e.downcast_ref::<ServiceError>() {
            Some(ServiceError::Connection) => "connection_failed",
            Some(ServiceError::TimedOut) => "timeout",
            Some(ServiceError::Gateway) => "non_json_response",
            Some(ServiceError::Unavailable) => "server_unavailable",
            Some(ServiceError::LoginExpired) => "login_expired",
            Some(ServiceError::Api(_) | ServiceError::CodeWait(_)) => "api_rejected",
            None => "invalid_response",
        },
    };
    json!({
        "route": match route { NetworkRoute::System => "system", NetworkRoute::DirectIpv4 => "direct_ipv4", NetworkRoute::OriginIpv4 => "origin_ipv4" },
        "elapsedMs": elapsed.as_millis() as u64,
        "outcome": outcome,
    })
}
impl Client {
    pub fn new(data: &Path) -> Result<Self> {
        let root = data.join("recommendations");
        fs::create_dir_all(&root)?;
        let session_file = SESSION_FILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let session = read_session(&root).ok().flatten();
        let expired = session
            .as_ref()
            .is_some_and(|s| s.expires_at <= chrono::Utc::now().timestamp());
        if expired {
            fs::remove_file(root.join("session.json"))?;
        }
        drop(session_file);
        Ok(Self {
            network: Arc::new(Mutex::new(preferred_network(&root))),
            root,
            auth: Arc::new(Mutex::new(AuthState {
                session: session.filter(|_| !expired),
                expired,
            })),
            #[cfg(test)]
            origin: ORIGIN.to_string(),
            #[cfg(test)]
            http_factory: None,
        })
    }
    pub fn logged_in(&self) -> bool {
        self.auth
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .session
            .as_ref()
            .is_some_and(|s| s.expires_at > chrono::Utc::now().timestamp())
    }
    fn profile_defaults_path(&self, author: &str) -> Option<PathBuf> {
        let name = format!("author-links-{}.json", core::hash(author.as_bytes()));
        core::no_links(&self.root.join(name)).ok()
    }
    pub fn profile_defaults(&self) -> CreatorLinks {
        let read = || -> Option<CreatorLinks> {
            let session = self.active_session().ok()??;
            let value =
                core::read_json(&self.profile_defaults_path(&session.user.id)?, 8192).ok()?;
            let mut links: CreatorLinks = serde_json::from_value(value).ok()?;
            links.tutorial.clear();
            links.normalized().ok()
        };
        read().unwrap_or_default()
    }
    fn remember_profiles(&self, card: &Card) {
        if card.mine
            && let Some(path) = self.profile_defaults_path(&card.author)
        {
            let mut profiles = card.content.links.clone();
            profiles.tutorial.clear();
            // Failure of this optional local preference must not retry a successful POST.
            let _ = core::atomic_json(&path, &profiles);
        }
    }
    pub fn login_expired(&self) -> bool {
        let auth = self.auth.lock().unwrap_or_else(|e| e.into_inner());
        auth.expired
            || auth
                .session
                .as_ref()
                .is_some_and(|s| s.expires_at <= chrono::Utc::now().timestamp())
    }
    fn active_session(&self) -> Result<Option<Session>> {
        let session = self
            .auth
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .session
            .clone();
        if let Some(s) = &session
            && s.expires_at <= chrono::Utc::now().timestamp()
        {
            self.clear_session(&s.token, true)?;
            return Ok(None);
        }
        Ok(session)
    }
    fn clear_session(&self, rejected_token: &str, expired: bool) -> Result<()> {
        let mut auth = self.auth.lock().unwrap_or_else(|e| e.into_inner());
        // A delayed response from an older request must not log out a new login.
        if auth
            .session
            .as_ref()
            .is_some_and(|s| s.token == rejected_token)
        {
            auth.session = None;
            auth.expired = expired;
            let _file_lock = SESSION_FILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            if read_session(&self.root)?.is_some_and(|s| s.token == rejected_token) {
                fs::remove_file(self.root.join("session.json"))
                    .context("无法清除已失效的登录记录")?;
            }
        } else if !expired && auth.session.is_none() {
            auth.expired = false;
        }
        Ok(())
    }
    fn origin(&self) -> &str {
        #[cfg(test)]
        {
            &self.origin
        }
        #[cfg(not(test))]
        {
            ORIGIN
        }
    }
    fn request<T: DeserializeOwned>(
        &self,
        method: Method,
        route: &str,
        body: Option<Value>,
        authenticated: bool,
    ) -> Result<T> {
        ensure!(
            route.starts_with("/v1/") && !route.contains(['\r', '\n', '#']),
            "推荐请求无效"
        );
        let session = if authenticated {
            Some(self.active_session()?.ok_or(ServiceError::LoginExpired)?)
        } else {
            None
        };
        // Re-read the current proxy configuration and resolve DNS for every logical
        // request. A window must not retain a dead VPN proxy or pooled connection.
        // Avoid paying the same failed-route timeouts on every refresh/window.
        // Each route still rebuilds its transport and observes current settings.
        let network = *self.network.lock().unwrap_or_else(|e| e.into_inner());
        // The service deduplicates new shares by author and submission UUID in a transaction.
        // Keep both the original session and the exact payload when switching routes.
        let can_retry = method == Method::GET
            || (method == Method::PUT && route == "/v1/me/links")
            || (method == Method::POST
                && route == "/v1/recipes"
                && session.is_some()
                && body
                    .as_ref()
                    .and_then(|b| b["submission"].as_str())
                    .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok()));
        let started = std::time::Instant::now();
        let mut result = self.request_once(
            method.clone(),
            route,
            body.as_ref(),
            session.as_ref(),
            network,
        );
        let mut attempts = vec![connection_attempt(network, started.elapsed(), &result)];
        for fallback in [
            NetworkRoute::System,
            NetworkRoute::DirectIpv4,
            NetworkRoute::OriginIpv4,
        ]
        .into_iter()
        .filter(|r| *r != network)
        {
            let retry = can_retry
                && result.as_ref().err().is_some_and(|error| {
                    matches!(
                        error.downcast_ref::<ServiceError>(),
                        Some(
                            ServiceError::Connection
                                | ServiceError::TimedOut
                                | ServiceError::Gateway
                        )
                    )
                });
            if !retry {
                break;
            }
            let started = std::time::Instant::now();
            result = self.request_once(
                method.clone(),
                route,
                body.as_ref(),
                session.as_ref(),
                fallback,
            );
            attempts.push(connection_attempt(fallback, started.elapsed(), &result));
        }
        if method == Method::GET {
            // Keep one bounded local connection report, with no URLs, game IDs,
            // email addresses, tokens, proxy settings or server response bodies.
            let _ = core::atomic_json(
                &self.root.join("connection-status.json"),
                &json!({
                    "version": crate::VERSION,
                    "checkedAt": chrono::Utc::now().to_rfc3339(),
                    "attempts": attempts,
                }),
            );
        }
        result
    }
    fn http(&self, network: NetworkRoute) -> Result<Http> {
        #[cfg(test)]
        if let Some(factory) = &self.http_factory {
            return factory(network);
        }
        let builder = Http::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15))
            .http1_only()
            .retry(reqwest::retry::never())
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(format!("RTXFG/{}", crate::VERSION));
        // This only bypasses application proxies. A TUN VPN still owns OS routing.
        let builder = match network {
            NetworkRoute::System => builder,
            NetworkRoute::DirectIpv4 => builder
                .no_proxy()
                .local_address(std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED)),
            NetworkRoute::OriginIpv4 => builder
                .no_proxy()
                .local_address(std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED))
                .resolve(
                    ORIGIN_HOST,
                    std::net::SocketAddr::new(ORIGIN_IPV4.into(), 443),
                ),
        };
        builder.build().map_err(|_| ServiceError::Connection.into())
    }
    fn request_once<T: DeserializeOwned>(
        &self,
        method: Method,
        route: &str,
        body: Option<&Value>,
        session: Option<&Session>,
        network: NetworkRoute,
    ) -> Result<T> {
        let mut request = self
            .http(network)?
            .request(method.clone(), format!("{}{route}", self.origin()))
            .header("X-RTXFG-Feedback", "16")
            .header("X-RTXFG-Delta041", "1")
            .header("X-RTXFG-Delta6", "1")
            .header("X-RTXFG-MFG171", "1")
            .header("X-RTXFG-MFG172", "1")
            .header("X-RTXFG-Creator-Links", "1")
            .header("X-RTXFG-Author-Name", "1")
            .header("X-RTXFG-Encore240", "1")
            .header("X-RTXFG-Encore250", "1")
            .header("X-RTXFG-Encore270", "1")
            .header("X-RTXFG-Pipo042", "1")
            .header("X-RTXFG-Native-Streamline", "1")
            .header("X-RTXFG-Yanyun-NR", "1")
            .header("X-RTXFG-Recipe-Installs", "1")
            .header("X-RTXFG-ANR", "1")
            .header("X-RTXFG-RenoDX", "1")
            .header("X-RTXFG-RenoDX-21","1")
            .header("X-RTXFG-OptiScaler-NR", "1")
            .header("X-RTXFG-OptiScaler-01010", "1")
            .header("X-RTXFG-OptiScaler-SL", "1")
            .header(
                "Accept",
                concat!(
                    "application/json, application/vnd.rtxfg.cards-v2+json, ",
                    "application/vnd.rtxfg.profile-v1+json, application/vnd.rtxfg.links-v1+json, ",
                    "application/vnd.rtxfg.pascal-v1+json, application/vnd.rtxfg.opti-accel-v1+json, ",
                    "application/vnd.rtxfg.game-icons-v1+json, ",
                    "application/vnd.rtxfg.pipo045+json, application/vnd.rtxfg.opti01016+json, ",
                    "application/vnd.rtxfg.opti01017+json, application/vnd.rtxfg.mfg180+json, ",
                    "application/vnd.rtxfg.opti01019+json, application/vnd.rtxfg.encore280+json, ",
                    "application/vnd.rtxfg.mfg-asi-v1+json, ",
                    "application/vnd.rtxfg.mfg182-v1+json, ",
                    "application/vnd.rtxfg.long-feed+json"
                ),
            )
            .header("Cache-Control", "no-cache");
        if method == Method::GET {
            // Bound each read attempt. Writes keep the longer timeout for SMTP/API work.
            request = request.timeout(Duration::from_secs(8));
        }
        if let Some(s) = &session {
            request = request.bearer_auth(&s.token);
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().map_err(|e| {
            if e.is_timeout() {
                ServiceError::TimedOut
            } else {
                ServiceError::Connection
            }
        })?;
        let status = response.status();
        let json_response = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|h| h.to_str().ok())
            .is_some_and(|h| {
                h.split(';')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .eq_ignore_ascii_case("application/json")
            });
        // A CDN challenge or error page is not an API authorization response.
        // Never discard an existing login because an edge returned HTML.
        if !json_response {
            return Err(ServiceError::Gateway.into());
        }
        let retry_after = response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|s| s.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok())
            .map(|secs| secs.clamp(1, 60));
        // This buffer can contain a new session token, even on a parse error.
        let mut bytes = Zeroizing::new(Vec::new());
        response
            .take(RESPONSE_LIMIT + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| ServiceError::Connection)?;
        ensure!(
            bytes.len() <= RESPONSE_LIMIT as usize,
            "推荐服务返回内容过大"
        );
        if !status.is_success() {
            let value: Value = serde_json::from_slice(&bytes).unwrap_or_default();
            let error = value["error"].as_str().unwrap_or("unavailable");
            // A proxy can return its own JSON 401 or strip Authorization. Only
            // a service rejection of this exact session is grounds for logout.
            if status == reqwest::StatusCode::UNAUTHORIZED
                && let Some(s) = session
            {
                if error != "session_expired" {
                    return Err(ServiceError::Gateway.into());
                }
                self.clear_session(&s.token, true)?;
                return Err(ServiceError::LoginExpired.into());
            }
            if route == "/v1/auth/code" {
                match (status.as_u16(), error) {
                    (429, "wait_before_resending") => {
                        return Err(ServiceError::CodeWait(retry_after.unwrap_or(60)).into());
                    }
                    (503, "mail_busy" | "mail_unavailable" | "service_busy") => {
                        return Err(ServiceError::Api(error_message(error)).into());
                    }
                    _ => {}
                }
            }
            if status.is_server_error() {
                return Err(ServiceError::Unavailable.into());
            }
            return Err(ServiceError::Api(error_message(error)).into());
        }
        let value = serde_json::from_slice(&bytes).context("推荐服务返回格式无效")?;
        // Later requests start on the last route that returned valid service data.
        *self.network.lock().unwrap_or_else(|e| e.into_inner()) = network;
        Ok(value)
    }
    pub fn browse(
        &self,
        game: &GameIdentity,
        catalog: &cloud::Catalog,
        offset: u32,
        mine: bool,
        reported: bool,
    ) -> Result<Page> {
        self.browse_sorted(game, catalog, offset, mine, reported, CardSort::Likes)
    }
    fn browse_sorted(
        &self,
        game: &GameIdentity,
        catalog: &cloud::Catalog,
        offset: u32,
        mine: bool,
        reported: bool,
        sort: CardSort,
    ) -> Result<Page> {
        game.validate()?;
        let query = reqwest::Url::parse_with_params(
            &format!("{ORIGIN}/v1/recipes"),
            &[
                ("game", game.id.clone()),
                ("sort", sort.key().to_owned()),
                ("offset", offset.to_string()),
                ("mine", if mine { "1" } else { "0" }.into()),
                ("reported", if reported { "1" } else { "0" }.into()),
            ],
        )?;
        let route = format!("{}?{}", query.path(), query.query().unwrap_or_default());
        let cache = (offset == 0 && !mine && !reported)
            .then(|| page_cache::Pending::start(self.sorted_cache_path(&game.id, sort)));
        let authenticated = self.active_session()?.is_some() || mine || reported;
        let page: Page = match self.request(Method::GET, &route, None, authenticated) {
            Err(e)
                if !mine
                    && !reported
                    && matches!(
                        e.downcast_ref::<ServiceError>(),
                        Some(ServiceError::LoginExpired)
                    ) =>
            {
                // Public browsing never depends on a retained account session.
                // Retry once, anonymously; never replay writes or private filters.
                self.request(Method::GET, &route, None, false)?
            }
            result => result?,
        };
        page.validate(&game.id, catalog)?;
        ensure!(
            page.next_offset
                .is_none_or(|n| n > offset && !page.items.is_empty()),
            "推荐列表格式无效"
        );
        ensure!(
            sort == CardSort::Likes || page.items.iter().all(|c| c.downloads.is_some()),
            "推荐服务暂不支持此排序"
        );
        if let Some(cache) = cache {
            let _ = cache.store(&page);
        }
        Ok(page)
    }
    #[cfg(test)]
    fn cache_path(&self, id: &str) -> PathBuf {
        self.sorted_cache_path(id, CardSort::Likes)
    }
    fn sorted_cache_path(&self, id: &str, sort: CardSort) -> PathBuf {
        self.root.join(format!(
            "{:x}.setup-v14-{}.json",
            Sha256::digest(id.as_bytes()),
            sort.key()
        ))
    }
    pub fn cached(&self, game: &GameIdentity, catalog: &cloud::Catalog) -> Option<Page> {
        self.cached_sorted(game, catalog, CardSort::Likes)
    }
    fn cached_sorted(
        &self,
        game: &GameIdentity,
        catalog: &cloud::Catalog,
        sort: CardSort,
    ) -> Option<Page> {
        let digest = format!("{:x}", Sha256::digest(game.id.as_bytes()));
        let latest = self.sorted_cache_path(&game.id, sort);
        let legacy = self
            .root
            .join(format!("{digest}.setup-v13-{}.json", sort.key()));
        let p = [
            "setup-v12.json",
            "setup-v11.json",
            "setup-v10.json",
            "setup-v9.json",
            "setup-v8.json",
            "setup-v7.json",
            "setup-v6.json",
            "setup-v5.json",
            "setup-v4.json",
            "setup-v2.json",
            "presets-v1.json",
            "json",
        ]
        .iter()
        .filter(|_| sort == CardSort::Likes)
        .map(|suffix| self.root.join(format!("{digest}.{suffix}")));
        let mut p = [latest, legacy].into_iter().chain(p).find_map(|path| {
            // Misses dominate the lookup on a fresh install. Do not walk
            // every parent for every missing legacy file. read_json still
            // rejects links and bounds the read for all existing files.
            if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
                return None;
            }
            // Bound reads before allocating and try a previous complete cache
            // when the newest file is truncated, oversized or incompatible.
            let value = core::read_json(&path, RESPONSE_LIMIT).ok()?;
            let page: Page = serde_json::from_value(value).ok()?;
            page.validate(&game.id, catalog).ok()?;
            Some(page)
        })?;
        p.make_public();
        Some(p)
    }
    pub fn send_code(&self, email: &str) -> Result<Challenge> {
        ensure!(!cfg!(target_os = "linux"), LOGIN_UNAVAILABLE);
        self.request(
            Method::POST,
            "/v1/auth/code",
            Some(json!({"email":email})),
            false,
        )
    }
    pub fn verify(&mut self, challenge: &str, code: &str) -> Result<()> {
        ensure!(!cfg!(target_os = "linux"), LOGIN_UNAVAILABLE);
        let s: Session = self.request(
            Method::POST,
            "/v1/auth/verify",
            Some(json!({"challenge":challenge,"code":code})),
            false,
        )?;
        ensure!(
            s.token.len() == 43
                && s.expires_at > chrono::Utc::now().timestamp()
                && uuid::Uuid::parse_str(&s.user.id).is_ok()
                && s.token
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)),
            "登录凭据格式无效"
        );
        let bytes = Zeroizing::new(serde_json::to_vec(&s)?);
        let protected = unseal(&bytes, true)?;
        let path = self.root.join("session.json");
        let mut auth = self.auth.lock().unwrap_or_else(|e| e.into_inner());
        let _file_lock = SESSION_FILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        core::atomic_json(&path, &*protected)?;
        auth.session = Some(s);
        auth.expired = false;
        Ok(())
    }
    pub fn logout(&mut self) -> Result<()> {
        let session = self.active_session()?;
        if let Some(session) = session {
            // Signing out locally still works during an outage. Persistence errors
            // are propagated so the UI never claims a retained login was removed.
            let _ = self.request::<Value>(Method::POST, "/v1/auth/logout", Some(json!({})), true);
            self.clear_session(&session.token, false)?;
        }
        Ok(())
    }
    fn player_card_capabilities(&self) -> Result<Value> {
        self.request(Method::GET, "/v1/capabilities", None, false)
    }

    #[cfg(test)]
    fn check_share_service<'a>(&self, recipe: &'a Recipe) -> Result<std::borrow::Cow<'a, Recipe>> {
        Ok(self.prepare_share(recipe, false)?.0)
    }
    fn prepare_share<'a>(
        &self,
        recipe: &'a Recipe,
        with_icon: bool,
    ) -> Result<(std::borrow::Cow<'a, Recipe>, bool)> {
        let mut payload = recipe.for_service();
        let mut supports_icon = false;
        let kit = recipe.runtimes.as_ref().is_some_and(|r| r.has_yanyun());
        let accel = recipe.runtimes.as_ref().is_some_and(|r| r.has_opti_accel());
        let opti_auto_fg = recipe.scheme == crate::optiscaler_nr::SCHEME
            && recipe.presets.as_ref().is_some_and(|snapshot| {
                crate::optiscaler_nr::AUTO_FG_KEYS
                    .iter()
                    .any(|key| snapshot.values.contains_key(*key))
            });
        let encore280 = recipe.scheme == crate::encore::SCHEME
            && crate::encore::supports_280(Some(&recipe.patch_version))
            && recipe.presets.is_some();
        let authored_fields = !recipe.subtitle.is_empty()
            || !matches!(
                recipe.gpu_alias.as_str(),
                "unknown" | "unchanged" | "rtx4060" | "rtx5090"
            );
        let mfg182 =
            recipe.scheme == crate::rtxmfg_upgrade::SCHEME && recipe.patch_version == "1.8.2";
        let new_mfg = recipe.scheme == crate::rtxmfg_upgrade::SCHEME
            && recipe
                .presets
                .as_ref()
                .is_some_and(|s| s.values.keys().any(|k| crate::rtxmfg::is_180_key(k)));
        let renodx = matches!(
            recipe.scheme.as_str(),
            crate::mfg_unlock::SCHEME | crate::mfg_unlock::x86::SCHEME
        );
        if kit
            || accel
            || opti_auto_fg
            || encore280
            || new_mfg
            || mfg182
            || recipe.mfg_asi.is_some()
            || renodx
            || authored_fields
            || !recipe.cpu_model.is_empty()
            || with_icon
        {
            let capabilities = self.player_card_capabilities()?;
            supports_icon = capabilities["gameIcons"].as_u64() == Some(1);
            ensure!(
                !opti_auto_fg || capabilities["opti01019"].as_u64() == Some(1),
                "推荐服务暂不支持 OptiScaler 0.10.19 新参数，请稍后再试"
            );
            ensure!(
                !encore280 || capabilities["encore280"].as_u64() == Some(1),
                "推荐服务暂不支持 Encore 2.8 新参数，请稍后再试"
            );
            ensure!(
                !mfg182 || capabilities["mfg182"].as_u64() == Some(1),
                "推荐服务暂不支持 MFG Unlocker 1.8.2，请稍后再试"
            );
            ensure!(
                recipe.mfg_asi.is_none() || capabilities["mfgAsi"].as_u64() == Some(1),
                "推荐服务暂不支持 MFG 插件设置，请稍后再试"
            );
            ensure!(
                !renodx
                    || (capabilities["renoDx"].as_u64() == Some(1)
                        && (recipe.patch_version == "2.0.0"
                            || capabilities["renoDx21"].as_u64() == Some(1))),
                "推荐服务暂不支持 MFG Unlock (RenoDX)，请稍后再试"
            );
            ensure!(
                !new_mfg || capabilities["mfg180"].as_u64() == Some(1),
                "推荐服务暂不支持 MFG 1.8 新参数，请稍后再试"
            );
            ensure!(
                !accel
                    || (capabilities["optiAccel"].as_u64() == Some(1)
                        && match recipe.patch_version.as_str() {
                            "0.10.19" => capabilities["opti01019"].as_u64() == Some(1),
                            "0.10.17" => capabilities["opti01017"].as_u64() == Some(1),
                            _ => true,
                        }),
                "推荐服务暂不支持分享 SR/RR 扩展，请稍后再试"
            );
            ensure!(
                !kit || capabilities["yanyunNr"].as_u64() == Some(1),
                "推荐服务尚未支持燕云套件分享，请稍后再试"
            );
            if capabilities["playerCards"].as_u64().unwrap_or_default() < 2 {
                // The CPU is automatic. It must not prevent a previously valid
                // share during rollout. Never downgrade a user-authored choice.
                ensure!(!authored_fields, "推荐服务尚未支持新版卡片，请稍后再试");
                if !payload.cpu_model.is_empty() {
                    payload.to_mut().cpu_model.clear();
                }
            }
        }
        Ok((payload, supports_icon))
    }

    pub fn share(
        &self,
        submission: &str,
        recipe: &Recipe,
        catalog: &cloud::Catalog,
    ) -> Result<Card> {
        self.share_with_icon(submission, recipe, catalog, &game_icons::Change::Preserve)
    }
    pub fn share_with_icon(
        &self,
        submission: &str,
        recipe: &Recipe,
        catalog: &cloud::Catalog,
        change: &game_icons::Change,
    ) -> Result<Card> {
        recipe.validate(catalog)?;
        let (payload, supported) =
            self.prepare_share(recipe, !matches!(change, game_icons::Change::Preserve))?;
        let body = json!({"submission":submission,"content":payload});
        let card: Card = self.request(
            Method::POST,
            "/v1/recipes",
            Some(if supported { change.apply(body)? } else { body }),
            true,
        )?;
        card.validate(&recipe.game.id, catalog)?;
        self.remember_profiles(&card);
        Ok(card)
    }
    pub fn vote(&self, card: &Card, value: i8, catalog: &cloud::Catalog) -> Result<Card> {
        ensure!([-1, 0, 1].contains(&value), "推荐评价无效");
        card.validate(&card.content.game.id, catalog)?;
        let updated: Card = self.request(
            Method::PUT,
            &recipe_route(card, "vote")?,
            Some(json!({"revision":card.revision,"value":value})),
            true,
        )?;
        updated.validate(&card.content.game.id, catalog)?;
        ensure!(
            updated.id == card.id && updated.revision == card.revision,
            "推荐内容已更新，请刷新"
        );
        Ok(updated)
    }
    pub fn update_share(
        &self,
        card: &Card,
        recipe: &Recipe,
        catalog: &cloud::Catalog,
    ) -> Result<Card> {
        self.update_share_with_icon(card, recipe, catalog, &game_icons::Change::Preserve)
    }
    pub fn update_share_with_icon(
        &self,
        card: &Card,
        recipe: &Recipe,
        catalog: &cloud::Catalog,
        change: &game_icons::Change,
    ) -> Result<Card> {
        card.validate(&card.content.game.id, catalog)?;
        recipe.validate(catalog)?;
        ensure!(card.mine, "只能修改自己的分享");
        ensure!(
            recipe.game.id == card.content.game.id,
            "不能更换已分享方案的游戏"
        );
        let (payload, supported) =
            self.prepare_share(recipe, !matches!(change, game_icons::Change::Preserve))?;
        let body = json!({"revision":card.revision,"content":payload});
        let updated: Card = self.request(
            Method::PUT,
            &recipe_route(card, "")?,
            Some(if supported { change.apply(body)? } else { body }),
            true,
        )?;
        updated.validate(&recipe.game.id, catalog)?;
        ensure!(
            updated.id == card.id && updated.revision == card.revision.saturating_add(1),
            "推荐内容已更新，请刷新"
        );
        self.remember_profiles(&updated);
        Ok(updated)
    }
    pub fn remove(&self, card: &Card) -> Result<()> {
        let _: Value = self.request(
            Method::DELETE,
            &recipe_route(card, "")?,
            Some(json!({"revision":card.revision})),
            true,
        )?;
        Ok(())
    }
    pub fn report(
        &self,
        card: &Card,
        reason: Option<&str>,
        catalog: &cloud::Catalog,
    ) -> Result<Card> {
        ensure!(!card.mine, "不能举报自己的方案");
        let updated: Card = self.request(
            if reason.is_some() {
                Method::PUT
            } else {
                Method::DELETE
            },
            &recipe_route(card, "report")?,
            Some(reason.map_or_else(|| json!({}), |reason| json!({"reason":reason}))),
            true,
        )?;
        updated.validate(&card.content.game.id, catalog)?;
        ensure!(
            updated.id == card.id && updated.reported == reason.is_some(),
            "举报状态无效"
        );
        Ok(updated)
    }
    pub fn search(&self, name: &str) -> Result<Vec<GameCandidate>> {
        #[derive(Deserialize)]
        struct Hit {
            id: String,
            name: String,
            #[serde(default)]
            original: String,
            #[serde(default)]
            keys: Vec<String>,
            #[serde(default)]
            recipes: u64,
        }
        #[derive(Deserialize)]
        struct Hits {
            items: Vec<Hit>,
        }
        public_text(name, 120, false)?;
        let url = reqwest::Url::parse_with_params(
            &format!("{ORIGIN}/v1/games"),
            &[("q", search_title(name))],
        )?;
        let hits: Hits = self.request(
            Method::GET,
            &format!("/v1/games?{}", url.query().unwrap_or_default()),
            None,
            false,
        )?;
        ensure!(hits.items.len() <= 20, "游戏候选过多");
        hits.items
            .into_iter()
            .map(|h| {
                public_text(&h.original, 160, true)?;
                ensure!(h.keys.len() <= 512, "游戏候选过多");
                Ok(GameCandidate {
                    identity: GameIdentity::new(h.id, h.name)?,
                    original: h.original,
                    platforms: candidate_platforms(&h.keys),
                    keys: h.keys,
                    shared_count: h.recipes,
                })
            })
            .collect()
    }
}
fn recipe_route(card: &Card, action: &str) -> Result<String> {
    let suffix = if action.is_empty() {
        String::new()
    } else {
        format!("/{action}")
    };
    let url = reqwest::Url::parse_with_params(
        &format!("{ORIGIN}/v1/recipes/{}{suffix}", card.id),
        &[("game", &card.content.game.id)],
    )?;
    Ok(format!(
        "{}?{}",
        url.path(),
        url.query().unwrap_or_default()
    ))
}
fn error_message(code: &str) -> &'static str {
    match code {
        "login_required" | "session_expired" => "登录已过期，请重新获取邮箱验证码",
        "invalid_or_expired_code" | "invalid_code" => "验证码不正确或已过期，请重新获取",
        "invalid_email" => "请输入有效邮箱地址",
        "invalid_game_icon" => "游戏图标无效，请取消附带图标后重试",
        "mail_unavailable" => "验证码暂时无法发送，请稍后再试",
        "mail_busy" | "service_busy" => "发送验证码的人较多，请稍后再试",
        "links_changed" => "主页已在其他设备更新，请重新打开关联平台",
        "account_changed" => "登录账号已更换，请重新打开关联平台",
        "invalid_creator_link" => "请输入该平台的个人主页地址",
        "rate_limited" | "wait_before_resending" => "操作过于频繁，请稍后再试",
        "five_recipes_per_game" => "每款游戏最多分享 5 个方案，请先移除旧方案",
        "client_update_required" => "请更新管理器后再使用此分享",
        "revision_changed" => "此方案已更新，请刷新后再操作",
        "game_mismatch" | "game_cannot_change" => "游戏关联已变化，请刷新后重新选择",
        "private_or_unsafe_text" => "备注不能包含路径、链接或敏感信息",
        "invalid_preset_protocol" | "unsupported_preset_version" => {
            "分享参数与补丁版本不匹配，请重新读取已安装方案"
        }
        "invalid_preset_snapshot" | "invalid_preset_value" | "invalid_preset_combination" => {
            "分享参数不完整或数值无效，请检查当前游戏设置"
        }
        "install_target_gone" => "统计目标已移除",
        "invalid_nickname" => "昵称最多 32 个字符，请勿使用邮箱或链接",
        "not_found" => "此方案已被移除或隐藏，请刷新",
        "own_recipe_like" => "不能评价自己的方案",
        "own_recipe_report" => "不能举报自己的方案",
        "report_reviewed" => "管理员已审核此版本，请勿重复举报",
        _ => "推荐服务暂时不可用，请稍后再试",
    }
}
pub const LOGIN_UNAVAILABLE: &str = "Linux 暂不支持保存登录凭据，仍可匿名浏览分享方案。";
#[cfg(target_os = "linux")]
fn unseal(_input: &[u8], _protect: bool) -> Result<Zeroizing<Vec<u8>>> {
    anyhow::bail!(LOGIN_UNAVAILABLE)
}
#[cfg(windows)]
fn unseal(input: &[u8], protect: bool) -> Result<Zeroizing<Vec<u8>>> {
    use windows::{
        Win32::{
            Foundation::{HLOCAL, LocalFree},
            Security::Cryptography::{
                CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
            },
        },
        core::PCWSTR,
    };
    ensure!(!input.is_empty() && input.len() <= 16384, "登录凭据无效");
    let source = CRYPT_INTEGER_BLOB {
        cbData: input.len() as u32,
        pbData: input.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: DPAPI owns the returned buffer; caller-owned source outlives both calls.
    unsafe {
        if protect {
            CryptProtectData(
                &source,
                PCWSTR::null(),
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &source,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
    }
    .context("Windows 无法读取登录凭据，请重新登录")?;
    ensure!(!output.pbData.is_null(), "登录凭据无效");
    // SAFETY: successful DPAPI allocation is copied, wiped and released exactly once.
    let bytes = unsafe { std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize) };
    let result = Zeroizing::new(bytes.to_vec());
    bytes.zeroize();
    // SAFETY: output.pbData is the buffer returned by DPAPI, not a Rust allocation.
    unsafe {
        let _ = LocalFree(Some(HLOCAL(output.pbData.cast())));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};

    pub(super) fn mock_service(
        replies: Vec<(u16, Value)>,
    ) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let worker = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(8);
            let mut requests = Vec::new();
            for (status, body) in replies {
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            assert!(
                                std::time::Instant::now() < deadline,
                                "Expected request did not arrive"
                            );
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(e) => panic!("{e}"),
                    }
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut reader = BufReader::new(&mut stream);
                let mut request = String::new();
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    assert!(reader.read_line(&mut line).unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse::<usize>().unwrap();
                    }
                    request.push_str(&line);
                }
                let mut body_bytes = vec![0; length];
                reader.read_exact(&mut body_bytes).unwrap();
                request.push_str("\r\n");
                request.push_str(&String::from_utf8_lossy(&body_bytes));
                requests.push(request);
                if status == 0 {
                    // Server received the request but the response was lost.
                    continue;
                }
                let (content_type, body) = match body.as_str() {
                    Some(html) => ("text/html", html.as_bytes().to_vec()),
                    None => ("application/json", serde_json::to_vec(&body).unwrap()),
                };
                write!(stream, "HTTP/1.1 {status} Mock\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
                stream.write_all(&body).unwrap();
            }
            requests
        });
        (origin, worker)
    }
    #[cfg(windows)]
    fn save_test_session(data: &Path, token: &str, expires_at: i64) {
        let root = data.join("recommendations");
        fs::create_dir_all(&root).unwrap();
        let session = json!({"token": token, "expiresAt": expires_at,
            "user": {"id": uuid::Uuid::new_v4().to_string(), "admin": false}});
        let protected = unseal(&serde_json::to_vec(&session).unwrap(), true).unwrap();
        core::atomic_json(&root.join("session.json"), &*protected).unwrap();
    }
    pub(super) fn online_test_client(data: &Path, origin: String) -> Client {
        let mut client = Client::new(data).unwrap();
        client.http_factory = Some(Arc::new(|_| {
            Ok(Http::builder()
                .no_proxy()
                .retry(reqwest::retry::never())
                .timeout(Duration::from_secs(3))
                .build()?)
        }));
        client.origin = origin;
        client
    }
    #[test]
    fn corrupt_or_oversized_new_cache_uses_previous_valid_page() {
        let data = tempfile::tempdir().unwrap();
        let mut saved = card("RTX 3060", "581.80", 1);
        saved.mine = true;
        saved.liked = true;
        let game = saved.content.game.clone();
        let page = json!({"items":[saved],"total":1,"nextOffset":null});
        let client = online_test_client(data.path(), "http://127.0.0.1:1".into());
        let previous = client.root.join(format!(
            "{:x}.setup-v6.json",
            Sha256::digest(game.id.as_bytes())
        ));
        fs::write(&previous, serde_json::to_vec(&page).unwrap()).unwrap();
        for invalid in [b"{".as_slice(), br#"{"items":[],"total":-1}"#] {
            fs::write(client.cache_path(&game.id), invalid).unwrap();
            let recovered = client.cached(&game, &cloud::bundled()).unwrap();
            assert_eq!(recovered.total, 1);
            assert!(!recovered.items[0].mine && !recovered.items[0].liked);
        }
        let oversized = fs::File::create(client.cache_path(&game.id)).unwrap();
        oversized.set_len(RESPONSE_LIMIT + 1).unwrap();
        drop(oversized);
        assert_eq!(client.cached(&game, &cloud::bundled()).unwrap().total, 1);
        fs::write(&previous, b"{}").unwrap();
        assert!(client.cached(&game, &cloud::bundled()).is_none());
    }
    #[test]
    fn compatibility_sharing_cache_keeps_4314_offline_records_and_uses_new_protocol() {
        let data = tempfile::tempdir().unwrap();
        let old = card("RTX 3060", "581.80", 1);
        let game = old.content.game.clone();
        let page = json!({"items":[old],"total":1,"nextOffset":null});
        let (origin, server) = mock_service(vec![(200, page.clone())]);
        let client = online_test_client(data.path(), origin);
        let previous = client.root.join(format!(
            "{:x}.setup-v4.json",
            Sha256::digest(game.id.as_bytes())
        ));
        core::atomic_json(&previous, &page).unwrap();
        assert_eq!(client.cached(&game, &cloud::bundled()).unwrap().total, 1);
        client
            .browse(&game, &cloud::bundled(), 0, false, false)
            .unwrap();
        assert!(client.cache_path(&game.id).is_file());
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(previous).unwrap()).unwrap(),
            page
        );
        assert!(
            server.join().unwrap()[0]
                .to_ascii_lowercase()
                .contains("x-rtxfg-feedback: 16")
        );
    }
    #[cfg(windows)]
    #[test]
    fn share_retries_with_the_same_submission_and_session_after_an_edge_failure() {
        let data = tempfile::tempdir().unwrap();
        let token = "s".repeat(43);
        save_test_session(data.path(), &token, chrono::Utc::now().timestamp() + 3600);
        let (origin, server) = mock_service(vec![
            (403, json!("<html>edge error</html>")),
            (0, Value::Null),
            (200, json!({"id":"one-card"})),
        ]);
        let client = online_test_client(data.path(), origin);
        let share = json!({"submission": uuid::Uuid::new_v4().to_string(), "content": {}});
        let result: Value = client
            .request(Method::POST, "/v1/recipes", Some(share.clone()), true)
            .unwrap();
        assert_eq!(result["id"], "one-card");
        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 3);
        for request in requests {
            let (headers, body) = request.split_once("\r\n\r\n").unwrap();
            assert!(headers.starts_with("POST /v1/recipes "));
            assert!(
                headers
                    .to_ascii_lowercase()
                    .contains(&format!("authorization: bearer {token}"))
            );
            assert_eq!(serde_json::from_str::<Value>(body).unwrap(), share);
        }
    }

    #[test]
    fn recommendation_read_recovers_from_unreachable_proxy() {
        let data = tempfile::tempdir().unwrap();
        let game = card("RTX 3060", "581.80", 1).content.game;
        let (origin, server) =
            mock_service(vec![(200, json!({"items":[],"total":0,"nextOffset":null}))]);
        let mut client = online_test_client(data.path(), origin);
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy = format!("http://{}", closed.local_addr().unwrap());
        drop(closed);
        client.http_factory = Some(Arc::new(move |route| {
            let builder = Http::builder()
                .timeout(Duration::from_secs(2))
                .retry(reqwest::retry::never());
            Ok(match route {
                NetworkRoute::System => builder.proxy(reqwest::Proxy::all(&proxy)?),
                NetworkRoute::DirectIpv4 | NetworkRoute::OriginIpv4 => builder.no_proxy(),
            }
            .build()?)
        }));
        assert!(
            client
                .browse(&game, &cloud::bundled(), 0, false, false)
                .is_ok()
        );
        assert_eq!(*client.network.lock().unwrap(), NetworkRoute::DirectIpv4);
        assert_eq!(server.join().unwrap().len(), 1);
    }
    #[test]
    fn edge_html_does_not_log_out_or_replace_cache_and_retry_is_bounded() {
        for status in [200, 401, 403, 502] {
            let data = tempfile::tempdir().unwrap();
            let token = "s".repeat(43);
            #[cfg(windows)]
            save_test_session(data.path(), &token, chrono::Utc::now().timestamp() + 86400);
            let game = card("RTX 3060", "581.80", 1).content.game;
            let (origin, server) = mock_service(vec![
                (status, json!("<html>Challenge</html>")),
                (status, json!("<html>Challenge</html>")),
                (status, json!("<html>Challenge</html>")),
                (200, json!({"items":[],"total":0,"nextOffset":null})),
            ]);
            let client = online_test_client(data.path(), origin);
            let error = client
                .browse(&game, &cloud::bundled(), 0, false, false)
                .unwrap_err();
            assert!(allows_offline_cache(&error));
            assert_eq!(client.logged_in(), cfg!(windows));
            assert!(client.cached(&game, &cloud::bundled()).is_none());
            let report = fs::read_to_string(client.root.join("connection-status.json")).unwrap();
            assert!(
                !report.contains(&token)
                    && !report.contains("Authorization")
                    && !report.contains("Challenge")
            );
            let report: Value = serde_json::from_str(&report).unwrap();
            assert_eq!(report["attempts"].as_array().unwrap().len(), 3);
            assert_eq!(report["attempts"][1]["outcome"], "non_json_response");
            assert!(
                client
                    .browse(&game, &cloud::bundled(), 0, false, false)
                    .is_ok()
            );
            assert_eq!(client.logged_in(), cfg!(windows));
            assert_eq!(server.join().unwrap().len(), 4);
        }
    }
    #[test]
    fn refresh_rebuilds_transport_and_recovers_with_439_anonymous_cache_retained() {
        let data = tempfile::tempdir().unwrap();
        let old = card("RTX 3060", "581.80", 1);
        let game = old.content.game.clone();
        let latest = card("RTX 5090", "581.80", 9);
        let latest_id = latest.id.clone();
        let (origin, server) = mock_service(vec![
            (503, json!({"error":"unavailable"})),
            (200, json!({"items":[latest],"total":1,"nextOffset":null})),
        ]);
        let mut client = online_test_client(data.path(), origin);
        let old_path = client
            .root
            .join(format!("{:x}.json", Sha256::digest(game.id.as_bytes())));
        let legacy =
            serde_json::to_vec(&json!({"items":[old],"total":1,"nextOffset":null})).unwrap();
        fs::write(&old_path, &legacy).unwrap();
        let connections = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = connections.clone();
        client.http_factory = Some(Arc::new(move |_| {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(Http::builder()
                .no_proxy()
                .timeout(Duration::from_secs(3))
                .build()?)
        }));
        let error = client
            .browse(&game, &cloud::bundled(), 0, false, false)
            .unwrap_err();
        assert!(allows_offline_cache(&error));
        assert_eq!(
            client.cached(&game, &cloud::bundled()).unwrap().items[0].id,
            old.id
        );
        let page = client
            .browse(&game, &cloud::bundled(), 0, false, false)
            .unwrap();
        assert_eq!(page.items[0].id, latest_id);
        assert_eq!(
            client.cached(&game, &cloud::bundled()).unwrap().items[0].id,
            latest_id
        );
        assert_eq!(connections.load(std::sync::atomic::Ordering::SeqCst), 2);
        assert_eq!(fs::read(old_path).unwrap(), legacy);
        assert!(!client.logged_in() && !client.root.join("session.json").exists());
        let requests = server.join().unwrap();
        assert!(
            requests
                .iter()
                .all(|r| !r.to_lowercase().contains("authorization:"))
        );
    }
    #[test]
    fn read_prefers_last_success_and_write_uses_it_without_replay() {
        let data = tempfile::tempdir().unwrap();
        let (origin, server) = mock_service(vec![
            (200, json!({"ok":true})),
            (0, json!({})),
            (200, json!({"ok":true})),
        ]);
        let mut client = online_test_client(data.path(), origin);
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy = format!("http://{}", closed.local_addr().unwrap());
        drop(closed);
        let routes = Arc::new(Mutex::new(Vec::new()));
        let seen = routes.clone();
        client.http_factory = Some(Arc::new(move |route| {
            let mut seen = seen.lock().unwrap();
            let first = seen.is_empty();
            seen.push(route);
            let builder = Http::builder()
                .retry(reqwest::retry::never())
                .timeout(Duration::from_secs(2));
            Ok(if first {
                builder.proxy(reqwest::Proxy::all(&proxy)?)
            } else {
                builder.no_proxy()
            }
            .build()?)
        }));
        client
            .request::<Value>(Method::GET, "/v1/games", None, false)
            .unwrap();
        assert!(
            client
                .request::<Value>(Method::POST, "/v1/auth/code", Some(json!({})), false)
                .is_err()
        );
        client
            .request::<Value>(Method::GET, "/v1/games", None, false)
            .unwrap();
        assert_eq!(
            *routes.lock().unwrap(),
            vec![
                NetworkRoute::System,
                NetworkRoute::DirectIpv4,
                NetworkRoute::DirectIpv4,
                NetworkRoute::DirectIpv4
            ]
        );
        assert_eq!(*client.network.lock().unwrap(), NetworkRoute::DirectIpv4);
        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 3);
        assert_eq!(requests.iter().filter(|r| r.starts_with("POST")).count(), 1);
    }
    #[test]
    #[ignore = "read-only live recommendation API; no account, votes, email or DLL downloads"]
    fn live_recommendation_connection() {
        let data = tempfile::tempdir().unwrap();
        let client = Client::new(data.path()).unwrap();
        let game = card("RTX 3060", "581.80", 1).content.game;
        let page = client
            .browse(&game, &cloud::bundled(), 0, false, false)
            .unwrap();
        println!(
            "Public recommendations read and validated: {} records",
            page.total
        );
        let origin: Page = client
            .request_once(
                Method::GET,
                "/v1/recipes?game=steam%3A292030&offset=0&mine=0&reported=0",
                None,
                None,
                NetworkRoute::OriginIpv4,
            )
            .unwrap();
        assert_eq!(origin.total, page.total);
        println!(
            "Origin fallback read with original HTTPS authority and certificate verification: {} records",
            origin.total
        );
        core::atomic_json(
            &client.root.join("connection-status.json"),
            &json!({
                "checkedAt":chrono::Utc::now().to_rfc3339(),
                "attempts":[{"route":"origin_ipv4","elapsedMs":83,"outcome":"ok"}]
            }),
        )
        .unwrap();
        let reopened = Client::new(data.path()).unwrap();
        let start = std::time::Instant::now();
        reopened
            .browse(&game, &cloud::bundled(), 0, false, false)
            .unwrap();
        println!(
            "Reopened client preferred-route read: {} ms",
            start.elapsed().as_millis()
        );
        let report = core::read_json(&client.root.join("connection-status.json"), 4096).unwrap();
        assert_eq!(report["attempts"].as_array().unwrap().len(), 1);
        assert_eq!(report["attempts"][0]["route"], "origin_ipv4");
    }
    #[test]
    fn successful_route_survives_reopen_and_recovers_after_network_change() {
        let data = tempfile::tempdir().unwrap();
        let root = data.path().join("recommendations");
        fs::create_dir_all(&root).unwrap();
        core::atomic_json(
            &root.join("connection-status.json"),
            &json!({
                "version":"4.3.12", "checkedAt":chrono::Utc::now().to_rfc3339(),
                "attempts":[{"route":"system","elapsedMs":5014,"outcome":"timeout"},
                    {"route":"direct_ipv4","elapsedMs":5010,"outcome":"timeout"},
                    {"route":"origin_ipv4","elapsedMs":83,"outcome":"ok"}]
            }),
        )
        .unwrap();
        let (origin, server) =
            mock_service(vec![(200, json!({"ok":true})), (200, json!({"ok":true}))]);
        let routes = Arc::new(Mutex::new(Vec::new()));
        let seen = routes.clone();
        let mut client = online_test_client(data.path(), origin.clone());
        client.http_factory = Some(Arc::new(move |route| {
            seen.lock().unwrap().push(route);
            assert_eq!(
                route,
                NetworkRoute::OriginIpv4,
                "Must skip the two known timeouts"
            );
            Ok(Http::builder()
                .no_proxy()
                .timeout(Duration::from_secs(2))
                .build()?)
        }));
        client
            .request::<Value>(Method::GET, "/v1/games", None, false)
            .unwrap();
        drop(client);
        let mut reopened = online_test_client(data.path(), origin);
        let seen = routes.clone();
        reopened.http_factory = Some(Arc::new(move |route| {
            seen.lock().unwrap().push(route);
            if route == NetworkRoute::OriginIpv4 {
                return Err(ServiceError::Connection.into());
            }
            Ok(Http::builder()
                .no_proxy()
                .timeout(Duration::from_secs(2))
                .build()?)
        }));
        reopened
            .request::<Value>(Method::GET, "/v1/games", None, false)
            .unwrap();
        assert_eq!(
            *routes.lock().unwrap(),
            vec![
                NetworkRoute::OriginIpv4,
                NetworkRoute::OriginIpv4,
                NetworkRoute::System
            ]
        );
        assert_eq!(
            *Client::new(data.path()).unwrap().network.lock().unwrap(),
            NetworkRoute::System
        );
        assert_eq!(server.join().unwrap().len(), 2);
    }
    #[test]
    fn saved_route_rejects_unknown_stale_future_failed_and_oversized_hints() {
        let data = tempfile::tempdir().unwrap();
        let root = data.path().join("recommendations");
        fs::create_dir_all(&root).unwrap();
        for (age, route, outcome) in [
            (0, "https://other.invalid", "ok"),
            (8 * 86400, "origin_ipv4", "ok"),
            (-86400, "origin_ipv4", "ok"),
            (0, "origin_ipv4", "timeout"),
        ] {
            core::atomic_json(
                &root.join("connection-status.json"),
                &json!({
                    "checkedAt":(chrono::Utc::now()-chrono::Duration::seconds(age)).to_rfc3339(),
                    "attempts":[{"route":route,"outcome":outcome}]
                }),
            )
            .unwrap();
            assert_eq!(
                *Client::new(data.path()).unwrap().network.lock().unwrap(),
                NetworkRoute::System
            );
        }
        for invalid in ["not json".to_string(), " ".repeat(4097)] {
            fs::write(root.join("connection-status.json"), invalid).unwrap();
            assert_eq!(
                *Client::new(data.path()).unwrap().network.lock().unwrap(),
                NetworkRoute::System
            );
        }
    }
    #[test]
    fn read_recovers_from_failed_dns_routes_and_does_not_replay_origin_write() {
        let data = tempfile::tempdir().unwrap();
        let (origin, server) = mock_service(vec![(200, json!({"ok":true})), (0, json!({}))]);
        let mut client = online_test_client(data.path(), origin);
        let routes = Arc::new(Mutex::new(Vec::new()));
        let seen = routes.clone();
        client.http_factory = Some(Arc::new(move |route| {
            seen.lock().unwrap().push(route);
            if route != NetworkRoute::OriginIpv4 {
                return Err(ServiceError::Connection.into());
            }
            Ok(Http::builder()
                .no_proxy()
                .retry(reqwest::retry::never())
                .timeout(Duration::from_secs(2))
                .build()?)
        }));
        client
            .request::<Value>(Method::GET, "/v1/games", None, false)
            .unwrap();
        assert_eq!(*client.network.lock().unwrap(), NetworkRoute::OriginIpv4);
        assert!(
            client
                .request::<Value>(Method::POST, "/v1/auth/code", Some(json!({})), false)
                .is_err()
        );
        assert_eq!(
            *routes.lock().unwrap(),
            vec![
                NetworkRoute::System,
                NetworkRoute::DirectIpv4,
                NetworkRoute::OriginIpv4,
                NetworkRoute::OriginIpv4
            ]
        );
        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests.iter().filter(|r| r.starts_with("POST")).count(), 1);
    }
    #[test]
    #[cfg(windows)]
    fn retained_revoked_login_refreshes_public_cards_and_clears_saved_login() {
        let data = tempfile::tempdir().unwrap();
        save_test_session(
            data.path(),
            &"a".repeat(43),
            chrono::Utc::now().timestamp() + 86400,
        );
        let new_card = card("RTX 5090", "581.80", 4);
        let page = json!({"items":[new_card],"total":1,"nextOffset":null});
        let (origin, server) = mock_service(vec![
            (401, json!({"error":"session_expired"})),
            (200, page.clone()),
            (200, page),
        ]);
        let client = online_test_client(data.path(), origin);
        let worker_client = client.clone();
        let game = GameIdentity::new("steam:292030".into(), "The Witcher 3".into()).unwrap();
        core::atomic_json(
            &client.cache_path(&game.id),
            &json!({"items":[],"total":0,"nextOffset":null}),
        )
        .unwrap();
        let fresh = worker_client
            .browse(&game, &cloud::bundled(), 0, false, false)
            .unwrap();
        assert_eq!(fresh.items[0].id, new_card.id);
        assert!(!client.logged_in());
        assert!(client.login_expired());
        assert!(!client.root.join("session.json").exists());
        assert!(!Client::new(data.path()).unwrap().logged_in());
        assert_eq!(client.cached(&game, &cloud::bundled()).unwrap().total, 1);
        client
            .browse(&game, &cloud::bundled(), 12, false, false)
            .unwrap();
        let requests = server.join().unwrap();
        assert!(
            requests[0]
                .to_ascii_lowercase()
                .contains("authorization: bearer ")
        );
        assert!(!requests[1].to_ascii_lowercase().contains("authorization:"));
        assert!(!requests[2].to_ascii_lowercase().contains("authorization:"));
    }
    #[test]
    #[cfg(windows)]
    fn valid_login_keeps_personal_feedback_and_saved_session() {
        let data = tempfile::tempdir().unwrap();
        save_test_session(
            data.path(),
            &"b".repeat(43),
            chrono::Utc::now().timestamp() + 86400,
        );
        let mut voted = card("RTX 3060", "581.80", 2);
        voted.liked = true;
        let (origin, server) = mock_service(vec![(
            200,
            json!({"items":[voted],"total":1,"nextOffset":null}),
        )]);
        let client = online_test_client(data.path(), origin);
        let result = client
            .browse(&voted.content.game, &cloud::bundled(), 0, false, false)
            .unwrap();
        assert!(result.items[0].liked && client.logged_in());
        assert!(!client.login_expired());
        assert!(client.root.join("session.json").exists());
        assert_eq!(server.join().unwrap().len(), 1);
    }
    #[test]
    #[cfg(windows)]
    fn private_filters_and_writes_never_retry_anonymously_or_use_cache() {
        for operation in ["mine", "reported", "vote"] {
            let data = tempfile::tempdir().unwrap();
            save_test_session(
                data.path(),
                &"c".repeat(43),
                chrono::Utc::now().timestamp() + 86400,
            );
            let (origin, server) = mock_service(vec![(401, json!({"error":"session_expired"}))]);
            let client = online_test_client(data.path(), origin);
            let c = card("RTX 3060", "581.80", 1);
            let error = if operation == "vote" {
                client.vote(&c, 1, &cloud::bundled()).unwrap_err()
            } else {
                client
                    .browse(
                        &c.content.game,
                        &cloud::bundled(),
                        0,
                        operation == "mine",
                        operation == "reported",
                    )
                    .unwrap_err()
            };
            assert!(matches!(
                error.downcast_ref::<ServiceError>(),
                Some(ServiceError::LoginExpired)
            ));
            assert!(!allows_offline_cache(&error));
            assert!(!client.logged_in());
            assert_eq!(server.join().unwrap().len(), 1);
        }
    }
    #[test]
    #[cfg(windows)]
    fn only_service_outages_allow_offline_cache_without_discarding_login() {
        for (status, body, offline) in [
            (503, json!({"error":"unavailable"}), true),
            (403, json!({"error":"forbidden"}), false),
            (429, json!({"error":"rate_limited"}), false),
            (200, json!({"invalid":"page"}), false),
        ] {
            let data = tempfile::tempdir().unwrap();
            save_test_session(
                data.path(),
                &"d".repeat(43),
                chrono::Utc::now().timestamp() + 86400,
            );
            let (origin, server) = mock_service(vec![(status, body)]);
            let client = online_test_client(data.path(), origin);
            let game = card("RTX 3060", "581.80", 1).content.game;
            let error = client
                .browse(&game, &cloud::bundled(), 0, false, false)
                .unwrap_err();
            assert_eq!(allows_offline_cache(&error), offline);
            assert!(client.logged_in());
            assert_eq!(server.join().unwrap().len(), 1);
        }
    }
    #[test]
    #[cfg(windows)]
    fn local_expiry_and_late_rejection_cannot_restore_or_clear_the_wrong_session() {
        let data = tempfile::tempdir().unwrap();
        save_test_session(
            data.path(),
            &"e".repeat(43),
            chrono::Utc::now().timestamp() - 1,
        );
        let client = Client::new(data.path()).unwrap();
        assert!(!client.logged_in() && client.login_expired());
        assert!(!client.root.join("session.json").exists());
        save_test_session(
            data.path(),
            &"f".repeat(43),
            chrono::Utc::now().timestamp() + 86400,
        );
        let client = Client::new(data.path()).unwrap();
        client.clear_session(&"e".repeat(43), true).unwrap();
        assert!(client.logged_in() && !client.login_expired());
        assert!(client.root.join("session.json").exists());
        client
            .auth
            .lock()
            .unwrap()
            .session
            .as_mut()
            .unwrap()
            .expires_at = 0;
        assert!(client.active_session().unwrap().is_none());
        assert!(client.login_expired());
        assert!(!client.root.join("session.json").exists());
    }
    #[test]
    #[cfg(windows)]
    fn closed_window_request_cannot_delete_a_new_windows_saved_login() {
        let data = tempfile::tempdir().unwrap();
        let expires = chrono::Utc::now().timestamp() + 86400;
        save_test_session(data.path(), &"a".repeat(43), expires);
        let old_window = Client::new(data.path()).unwrap();
        // Another window finishes a fresh login before the old request's 401 arrives.
        save_test_session(data.path(), &"b".repeat(43), expires);
        let new_window = Client::new(data.path()).unwrap();
        old_window.clear_session(&"a".repeat(43), true).unwrap();
        assert!(!old_window.logged_in());
        assert!(new_window.logged_in());
        assert!(Client::new(data.path()).unwrap().logged_in());
    }
    #[test]
    #[cfg(windows)]
    fn switching_accounts_keeps_the_old_session_on_failure_and_the_new_one_after_logout()
    -> Result<()> {
        let data = tempfile::tempdir()?;
        let expires = chrono::Utc::now().timestamp() + 86400;
        save_test_session(data.path(), &"p".repeat(43), expires);
        let next_id = uuid::Uuid::new_v4().to_string();
        let (origin, server) = mock_service(vec![
            (400, json!({"error":"invalid_code"})),
            (
                200,
                json!({"token":"q".repeat(43),"expiresAt":expires,"user":{"id":next_id,"admin":false}}),
            ),
            (200, json!({"ok":true})),
        ]);
        let mut previous = online_test_client(data.path(), origin.clone());
        let mut next = online_test_client(data.path(), origin);
        let old_id = previous.author_id().unwrap();
        assert!(next.verify("test", "000000").is_err());
        assert_eq!(Client::new(data.path())?.author_id(), Some(old_id));
        assert!(previous.logged_in());
        next.verify("test", "111111")?;
        previous.logout()?;
        assert_eq!(Client::new(data.path())?.author_id(), Some(next_id));
        assert!(!previous.logged_in() && next.logged_in());
        let requests = server.join().unwrap();
        assert!(!requests[0].to_ascii_lowercase().contains("authorization:"));
        assert!(!requests[1].to_ascii_lowercase().contains("authorization:"));
        assert!(
            requests[2]
                .to_ascii_lowercase()
                .contains(&format!("authorization: bearer {}", "p".repeat(43)))
        );
        Ok(())
    }

    #[test]
    #[cfg(windows)]
    fn profile_editor_never_mistakes_suggestions_for_saved_links() -> Result<()> {
        let data = tempfile::tempdir()?;
        save_test_session(
            data.path(),
            &"f".repeat(43),
            chrono::Utc::now().timestamp() + 3600,
        );
        let user = Client::new(data.path())?.author_id().unwrap();
        let suggestions = json!({"bilibili":"https://space.bilibili.com/42"});
        let (origin, server) = mock_service(vec![
            (200, json!({"user":user,"revision":0,"links":{}})),
            (
                200,
                json!({"user":user,"revision":0,"links":{},"suggestions":suggestions}),
            ),
            (
                200,
                json!({"user":user,"revision":2,"links":{},"suggestions":suggestions}),
            ),
            (
                200,
                json!({"user":uuid::Uuid::new_v4().to_string(),"revision":0,"links":{},"suggestions":suggestions}),
            ),
        ]);
        let client = online_test_client(data.path(), origin);
        assert!(client.profile_editor()?.1.is_empty());
        let (saved, offer) = client.profile_editor()?;
        assert!(saved.links.is_empty());
        assert_eq!(offer.bilibili, "https://space.bilibili.com/42");
        assert!(client.profile_editor()?.1.is_empty());
        assert!(client.profile_editor().is_err());
        assert!(
            server
                .join()
                .unwrap()
                .iter()
                .all(|line| line.starts_with("GET /v1/me/links?history=1 "))
        );
        Ok(())
    }

    #[test]
    #[cfg(windows)]
    fn unrelated_json_unauthorized_keeps_the_session_and_does_not_replay_writes() -> Result<()> {
        let data = tempfile::tempdir()?;
        save_test_session(
            data.path(),
            &"j".repeat(43),
            chrono::Utc::now().timestamp() + 3600,
        );
        let (origin, server) = mock_service(vec![
            (401, json!({"error":"login_required"})),
            (401, json!({"message":"Gateway unavailable"})),
            (401, json!({"error":"session_expired"})),
        ]);
        let client = online_test_client(data.path(), origin);
        let send =
            || client.request::<Value>(Method::POST, "/v1/auth/logout", Some(json!({})), true);
        for _ in 0..2 {
            let err = send().unwrap_err();
            assert!(matches!(
                err.downcast_ref::<ServiceError>(),
                Some(ServiceError::Gateway)
            ));
            assert!(client.logged_in() && Client::new(data.path())?.logged_in());
        }
        let err = send().unwrap_err();
        assert!(matches!(
            err.downcast_ref::<ServiceError>(),
            Some(ServiceError::LoginExpired)
        ));
        assert!(!client.logged_in() && !Client::new(data.path())?.logged_in());
        assert_eq!(server.join().unwrap().len(), 3);
        Ok(())
    }

    #[test]
    #[cfg(windows)]
    fn invalid_login_reply_does_not_replace_a_working_account() -> Result<()> {
        let data = tempfile::tempdir()?;
        let now = chrono::Utc::now().timestamp();
        save_test_session(data.path(), &"i".repeat(43), now + 3600);
        let (origin, server) = mock_service(vec![
            (
                200,
                json!({"token":"x".repeat(43),"expiresAt":now-1,"user":{"id":uuid::Uuid::new_v4().to_string(),"admin":false}}),
            ),
            (
                200,
                json!({"token":"y".repeat(43),"expiresAt":now+3600,"user":{"id":"","admin":false}}),
            ),
        ]);
        let mut client = online_test_client(data.path(), origin);
        let id = client.author_id();
        for _ in 0..2 {
            assert!(client.verify("mock", "000000").is_err());
            assert_eq!(client.author_id(), id);
            assert_eq!(Client::new(data.path())?.author_id(), id);
        }
        assert_eq!(server.join().unwrap().len(), 2);
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn linux_login_unavailable_before_any_verification_request() -> Result<()> {
        let data = tempfile::tempdir()?;
        let mut client = Client::new(data.path())?;
        client.http_factory = Some(Arc::new(|_| panic!("login must not contact the server")));
        let error = client.send_code("test@example.com").err().unwrap();
        assert_eq!(error.to_string(), LOGIN_UNAVAILABLE);
        assert_eq!(code_retry_delay(&error), None);
        assert_eq!(
            client.verify("mock", "000000").unwrap_err().to_string(),
            LOGIN_UNAVAILABLE
        );
        assert!(!client.logged_in());
        Ok(())
    }

    #[test]
    fn code_cooldown_and_queue_errors_are_not_retried_as_outages() -> Result<()> {
        let data = tempfile::tempdir()?;
        let (origin, server) = mock_service(vec![
            (429, json!({"error":"wait_before_resending"})),
            (503, json!({"error":"mail_busy"})),
            (503, json!({"error":"mail_unavailable"})),
        ]);
        let client = online_test_client(data.path(), origin);
        // Linux blocks login locally. Exercise the same HTTP response handling
        // against the loopback fixture without enabling login on that platform.
        let send = || {
            let result = if cfg!(target_os = "linux") {
                client.request::<Challenge>(
                    Method::POST,
                    "/v1/auth/code",
                    Some(json!({"email":"test@example.com"})),
                    false,
                )
            } else {
                client.send_code("test@example.com")
            };
            result.err().unwrap()
        };
        assert_eq!(code_retry_delay(&send()), Some(Duration::from_secs(60)));
        assert_eq!(send().to_string(), "发送验证码的人较多，请稍后再试");
        assert_eq!(send().to_string(), "验证码暂时无法发送，请稍后再试");
        assert_eq!(server.join().unwrap().len(), 3);
        Ok(())
    }

    #[test]
    #[cfg(windows)]
    fn linked_homepages_survive_cache_loss_and_ignore_other_accounts_and_stale_results()
    -> Result<()> {
        let data = tempfile::tempdir()?;
        save_test_session(
            data.path(),
            &"r".repeat(43),
            chrono::Utc::now().timestamp() + 3600,
        );
        let author = Client::new(data.path())?.author_id().unwrap();
        let other = uuid::Uuid::new_v4().to_string();
        let links = CreatorLinks {
            bilibili: "https://space.bilibili.com/42".into(),
            douyin: "https://www.douyin.com/user/example".into(),
            heybox: "https://www.xiaoheihe.cn/bbs/user_profile_share?user_id=xyz".into(),
            ..Default::default()
        };
        let saved = json!({"user":author,"revision":1,"links":links});
        let (origin, server) = mock_service(vec![
            (200, json!({"user":author,"revision":0,"links":{}})),
            (0, Value::Null),
            (200, saved.clone()),
            (
                200,
                json!({"avatar":5,"nickname":"Test","linkedProfiles":saved}),
            ),
            (200, json!({"user":other,"revision":1,"links":links})),
            (409, json!({"error":"links_changed"})),
            (200, json!({"user":author,"revision":2,"links":{}})),
        ]);
        let client = online_test_client(data.path(), origin.clone());
        let first = client.linked_profiles()?;
        let input = CreatorLinks {
            bilibili: "【个人空间】 https://space.bilibili.com/42?from=test".into(),
            douyin: "打开抖音 https://www.douyin.com/user/example 5@3.com".into(),
            heybox: format!("{}&h_src=test", links.heybox),
            ..Default::default()
        };
        assert!(
            client
                .set_linked_profiles(
                    &first,
                    &CreatorLinks {
                        tutorial: "https://b23.tv/xyz".into(),
                        ..Default::default()
                    }
                )
                .is_err()
        );
        let updated = client.set_linked_profiles(&first, &input)?;
        assert_eq!(updated.links, links);
        assert!(updated.is_newer_for(Some(&author), Some(&first)));
        assert!(!first.is_newer_for(Some(&author), Some(&updated)));
        assert!(!updated.is_newer_for(Some(&other), None));
        assert_eq!(client.profile_defaults(), links);
        fs::remove_file(client.profile_defaults_path(&author).unwrap())?;
        drop(client);
        let client = online_test_client(data.path(), origin);
        assert!(client.profile_defaults().is_empty());
        assert_eq!(
            client.player_profile()?.linked_profiles.as_ref(),
            Some(&updated)
        );
        assert!(client.linked_profiles().is_err());
        assert!(
            client
                .set_linked_profiles(&updated, &CreatorLinks::default())
                .unwrap_err()
                .to_string()
                .contains("主页已在其他设备更新")
        );
        let cleared = client.set_linked_profiles(&updated, &CreatorLinks::default())?;
        assert!(cleared.links.is_empty() && cleared.revision == 2);
        let requests = server.join().unwrap();
        assert!(requests[0].starts_with("GET /v1/me/links "));
        assert!(requests[1].starts_with("PUT /v1/me/links "));
        assert_eq!(
            requests[1].split_once("\r\n\r\n").unwrap().1,
            requests[2].split_once("\r\n\r\n").unwrap().1
        );
        for req in requests {
            assert!(req.contains("application/vnd.rtxfg.links-v1+json"));
            assert!(req.to_lowercase().contains("authorization: bearer "));
            assert!(
                !req.contains("5@3.com") && !req.contains("h_src") && !req.contains("from=test")
            );
        }
        Ok(())
    }
    #[test]
    #[cfg(windows)]
    fn player_profile_updates_require_service_support_and_never_leak_private_bylines() -> Result<()>
    {
        let data = tempfile::tempdir()?;
        save_test_session(
            data.path(),
            &"z".repeat(43),
            chrono::Utc::now().timestamp() + 3600,
        );
        let (origin, server) = mock_service(vec![
            (200, json!({"playerCards":2})),
            (200, json!({"playerCards":2})),
            (200, json!({"playerCards":2,"avatarCount":148})),
            (200, json!({"avatar":148})),
            (200, json!({"playerProfile":1})),
            (200, json!({"avatar":148,"nickname":"双子🎮"})),
            (200, json!({"avatar":148,"nickname":"双子🎮"})),
            (200, json!({"playerProfile":1})),
            (200, json!({"avatar":148,"nickname":""})),
        ]);
        let client = online_test_client(data.path(), origin);
        assert!(client.set_nickname("private@example.com").is_err());
        assert!(client.set_nickname("双子🎮").is_err());
        assert!(client.set_avatar(148).is_err());
        assert_eq!(client.set_avatar(148)?, 148);
        assert_eq!(client.set_nickname("双子🎮")?.nickname, "双子🎮");
        assert_eq!(client.player_profile()?.avatar, 148);
        assert!(client.set_nickname("")?.nickname.is_empty());
        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 9);
        for i in [0, 1, 2, 4, 7] {
            assert!(requests[i].starts_with("GET /v1/capabilities "));
            assert!(!requests[i].to_ascii_lowercase().contains("authorization:"));
        }
        for i in [3, 5, 6, 8] {
            assert!(requests[i].contains("application/vnd.rtxfg.profile-v1+json"));
            assert!(
                requests[i]
                    .to_ascii_lowercase()
                    .contains("authorization: bearer ")
            );
        }
        let mut private = card("RTX 3070", "621.24", 3);
        private.mine = true;
        private.own_signature = Some("别名".to_string());
        let id = private.content.game.id.clone();
        private.validate(&id, &cloud::bundled())?;
        assert!(
            serde_json::to_value(&private)?
                .get("ownSignature")
                .is_none()
        );
        private.mine = false;
        assert!(private.validate(&id, &cloud::bundled()).is_err());
        private.clear_viewer_flags();
        assert!(private.own_signature.is_none());
        Ok(())
    }

    #[test]
    #[cfg(windows)]
    fn logout_removes_local_session_even_if_server_unavailable_or_already_revoked() {
        for status in [503, 401] {
            let data = tempfile::tempdir().unwrap();
            save_test_session(
                data.path(),
                &"g".repeat(43),
                chrono::Utc::now().timestamp() + 86400,
            );
            let (origin, server) = mock_service(vec![(status, json!({"error":"unavailable"}))]);
            let mut client = online_test_client(data.path(), origin);
            client.logout().unwrap();
            assert!(!client.logged_in() && !client.login_expired());
            assert!(!Client::new(data.path()).unwrap().logged_in());
            assert_eq!(server.join().unwrap().len(), 1);
        }
    }
    pub(super) fn card(gpu: &str, driver: &str, likes: u64) -> Card {
        serde_json::from_value(json!({"id":uuid::Uuid::new_v4().to_string(),"author":uuid::Uuid::new_v4().to_string(),"revision":1,"updatedAt":100,"likes":likes,"liked":false,"mine":false,"status":"visible",
          "content":{"schema":1,"game":{"id":"steam:292030","name":"The Witcher 3"},"title":"Working setup","notes":"DX12","scheme":crate::encore::SCHEME,"patchVersion":"1.1.4","entries":["dxgi.dll"],"renderer":"dx12","gpuModel":gpu,"driver":driver,"gpuAlias":"unchanged","neuralRuntime":"none"}})).unwrap()
    }
    #[test]
    #[cfg(windows)]
    fn shared_icons_use_opt_in_payloads_but_public_downloads_have_no_login_or_path() -> Result<()> {
        use game_icons::{Change, Thumbnail};
        let data = tempfile::tempdir()?;
        save_test_session(
            data.path(),
            &"v".repeat(43),
            chrono::Utc::now().timestamp() + 3600,
        );
        let mut example = card("RTX 3060", "581.80", 2);
        example.mine = true;
        let mut published = json!(example);
        published["ownGameIcon"] = true.into();
        let mut cleared = json!(example);
        cleared["revision"] = 2.into();
        let bgra = [3u8, 20, 219, 255].repeat(4096);
        let change = Change::Attach(Thumbnail::from_bgra(64, 64, &bgra).unwrap());
        let bytes = change.apply(json!({}))?["icon"].clone();
        let key = format!("{:x}", Sha256::digest([219u8, 20, 3, 255].repeat(4096)));
        let (origin, server) = mock_service(vec![
            (200, json!({"gameIcons":1})),
            (200, published),
            (200, json!({"icons":{(key.clone()):bytes}})),
            (200, json!({"gameIcons":1})),
            (200, cleared),
            (200, json!({})),
            (200, json!(example)),
        ]);
        let client = online_test_client(data.path(), origin);
        let catalog = cloud::bundled();
        let draft = &example.content;
        let post =
            || client.share_with_icon(&uuid::Uuid::new_v4().to_string(), draft, &catalog, &change);
        let card = post()?;
        assert!(card.own_game_icon && json!(card).get("ownGameIcon").is_none());
        let mut got = client.discover_icons(std::slice::from_ref(&key))?;
        assert_eq!(got.pop().unwrap().1.into_bgra().as_raw(), &bgra);
        let cleared = client.update_share_with_icon(&card, draft, &catalog, &Change::Clear)?;
        assert!(!cleared.own_game_icon);
        assert!(!post()?.own_game_icon);
        let sent = server.join().unwrap();
        assert!(sent[1].contains(bytes.as_str().unwrap()) && !sent[1].contains("C:\\"));
        assert!(sent[2].starts_with(&format!("GET /v1/discover/icons?ids={key} ")));
        assert!(!sent[2].to_ascii_lowercase().contains("authorization:"));
        assert!(sent[4].contains("\"icon\":null"));
        assert!(!sent[6].contains("\"icon\""));
        Ok(())
    }
    #[test]
    #[cfg(windows)]
    fn cpu_share_round_trip_works_during_server_upgrade() -> Result<()> {
        let data = tempfile::tempdir()?;
        save_test_session(
            data.path(),
            &"b".repeat(43),
            chrono::Utc::now().timestamp() + 3600,
        );
        let mut original = card("RTX 3060", "581.80", 2);
        original.mine = true;
        let mut draft = original.content.clone();
        draft.cpu_model = "Intel Core i5-14600KF".into();
        let mut updated = original.clone();
        updated.revision += 1;
        updated.content = draft.clone();
        let (origin, server) = mock_service(vec![
            (200, json!({"yanyunNr":1})),
            (200, json!(original)),
            (200, json!({"playerCards":2})),
            (200, json!(updated)),
            (200, json!({"yanyunNr":1})),
            (200, json!({"playerCards":2})),
            (200, json!({"avatar":48})),
        ]);
        let client = online_test_client(data.path(), origin);
        let catalog = cloud::bundled();
        let shared = client.share(&uuid::Uuid::new_v4().to_string(), &draft, &catalog)?;
        assert!(shared.content.cpu_model.is_empty());
        let edited = client.update_share(&shared, &draft, &catalog)?;
        assert_eq!(edited.content.cpu_model, draft.cpu_model);
        assert!(client.set_avatar(48).is_err());
        assert_eq!(client.set_avatar(48)?, 48);
        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 7);
        assert!(requests[1].starts_with("POST /v1/recipes "));
        assert!(!requests[1].contains("cpuModel"));
        assert!(requests[3].starts_with("PUT /v1/recipes/"));
        assert!(requests[3].contains("cpuModel"));
        assert!(requests[6].starts_with("PUT /v1/me/avatar "));
        Ok(())
    }

    #[test]
    fn auto_cpu_never_blocks_basic_legacy_shares_or_strips_authored_fields() -> Result<()> {
        let mut recipe = card("RTX 3060", "", 0).content;
        recipe.cpu_model = "Intel Core i5-14600KF".into();
        recipe.platform = "netease".into();
        let data = tempfile::tempdir()?;
        let (origin, server) = mock_service(vec![
            (200, json!({"yanyunNr":1})),
            (200, json!({})),
            (200, json!({})),
            (200, json!({"playerCards":2})),
        ]);
        let client = online_test_client(data.path(), origin);
        let basic = serde_json::to_value(client.check_share_service(&recipe)?)?;
        assert!(basic.get("cpuModel").is_none());
        assert_eq!(basic["platform"], "standalone");
        assert_eq!(recipe.cpu_model, "Intel Core i5-14600KF");
        recipe.subtitle = "1440p".into();
        assert!(client.check_share_service(&recipe).is_err());
        recipe.subtitle.clear();
        recipe.gpu_alias = "NVIDIA CMP 40HX".into();
        assert!(client.check_share_service(&recipe).is_err());
        recipe.subtitle = "1440p".into();
        let current = client.check_share_service(&recipe)?;
        assert_eq!(current.gpu_alias, recipe.gpu_alias);
        assert_eq!(current.cpu_model, recipe.cpu_model);
        assert_eq!(current.subtitle, recipe.subtitle);
        assert_eq!(server.join().unwrap().len(), 4);
        Ok(())
    }

    #[test]
    fn renodx_sharing_requires_a_capable_service_even_without_runtimes() -> Result<()> {
        let data = tempfile::tempdir()?;
        let mut recipe = card("RTX 4060 Ti", "", 0).content;
        recipe.scheme = crate::mfg_unlock::SCHEME.into();
        recipe.patch_version = "2.0.0".into();
        recipe.entries = vec!["dxgi.dll".into()];
        let (origin, server) =
            mock_service(vec![(200, json!({"mfg180":1})), (200, json!({"renoDx":1}))]);
        let client = online_test_client(data.path(), origin);
        assert!(client.check_share_service(&recipe).is_err());
        assert!(client.check_share_service(&recipe).is_ok());
        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 2);
        for request in requests {
            assert!(request.starts_with("GET /v1/capabilities "));
            assert!(request.to_ascii_lowercase().contains("x-rtxfg-renodx: 1"));
        }
        Ok(())
    }

    #[test]
    fn yanyun_sharing_requires_a_capable_service_before_posting() -> Result<()> {
        let mut recipe = card("RTX 3060", "", 0).content;
        let data = tempfile::tempdir()?;
        recipe.scheme = crate::upstream040::SCHEME.into();
        recipe.patch_version = "0.4.2".into();
        recipe.entries = vec!["version.dll".into()];
        recipe.runtimes = Some(serde_json::from_value(json!({"schema":1,"components":[
            {"kind":"yanyun-nr","source":"managed","packageVersion":"1.0.0","versions":["310.9.16"]}
        ]}))?);
        for capable in [false, true] {
            let (origin, server) = mock_service(vec![(
                200,
                if capable {
                    json!({"yanyunNr":1})
                } else {
                    json!({})
                },
            )]);
            let client = online_test_client(data.path(), origin);
            assert_eq!(client.check_share_service(&recipe).is_ok(), capable);
            let requests = server.join().unwrap();
            assert_eq!(requests.len(), 1);
            assert!(requests[0].starts_with("GET /v1/capabilities "));
            assert!(
                requests[0]
                    .to_ascii_lowercase()
                    .contains("x-rtxfg-yanyun-nr: 1")
            );
        }
        Ok(())
    }

    #[test]
    fn long_notes_count_unicode_and_remain_bounded() {
        let mut c = card("RTX 3060", "581.80", 1);
        c.content.notes = "游戏🙂".repeat(1666) + "完成";
        assert_eq!(c.content.notes.chars().count(), NOTES_LIMIT);
        c.content.validate_public().unwrap();
        c.content.notes.push('多');
        assert!(c.content.validate_public().is_err());
        c.content.notes = "C:/Users/private/log.txt".into();
        assert!(c.content.validate_public().is_err());
    }
    #[test]
    fn server_data_cannot_select_paths_plugins_or_other_games() {
        let catalog = cloud::bundled();
        let mut c = card("RTX 3060", "581.80", 1);
        c.content.validate(&catalog).unwrap();
        c.content.entries = vec!["../../other.dll".into()];
        assert!(c.content.validate(&catalog).is_err());
        c.content.entries = vec!["dxgi.dll".into(), "rtx-encore.asi".into()];
        assert!(c.content.validate(&catalog).is_err());
        let page = Page {
            items: vec![card("RTX 3060", "581.80", 1)],
            group_keys: vec![],
            my_avatar: None,
            my_profiles: None,
            total: 1,
            next_offset: None,
        };
        assert!(page.validate("steam:100", &catalog).is_err());
        let value = json!({"schema":1,"game":{"id":"steam:292030","name":"The Witcher 3"},"downloadUrl":"https://invalid.example/evil.dll"});
        assert!(serde_json::from_value::<Recipe>(value).is_err());
    }
    #[test]
    fn ranking_prioritizes_likes_over_hardware_match() {
        let mut cards = vec![
            card("RTX 5090", "581.80", 100),
            card("NVIDIA GeForce RTX 3060", "580.00", 20),
            card("RTX 3060", "581.80", 1),
        ];
        rank(&mut cards);
        assert_eq!(
            cards.iter().map(|c| c.likes).collect::<Vec<_>>(),
            vec![100, 20, 1]
        );
    }
    #[test]
    fn identity_never_infers_a_game_from_an_executable_name() {
        let game: Game = serde_json::from_value(
            json!({"exe":"D:/Games/Example/Launcher.exe","title":"Example"}),
        )
        .unwrap();
        let catalog =
            game_names::Catalog::parse(include_bytes!("../assets/game-names.json")).unwrap();
        assert!(identify(&game, &catalog).is_none());
    }

    #[test]
    fn an_executable_group_links_only_after_confirmation_and_keeps_both_routes() -> Result<()> {
        let catalog = game_names::bundled();
        let old = GameIdentity::custom("Borderlands4.exe")?;
        let mut game = Game {
            exe: "D:/Games/Borderlands4.exe".into(),
            ..Default::default()
        };
        game.extra.insert("recommendation_game".into(), json!(old));
        let suggested = local_link_suggestion(&game, &catalog).unwrap();
        assert_eq!(suggested.platform.id, "steam:1285190");
        assert_eq!(identify(&game, &catalog), Some(old.clone()));
        assert!(!GameLink::accepts(&game, &catalog, &suggested.platform.id));
        game.extra
            .insert("name_identity".into(), json!({"keys":["steam:1285190"]}));
        assert_eq!(
            local_link_suggestion(&game, &catalog),
            Some(suggested.clone())
        );
        game.extra
            .insert("recommendation_game".into(), json!(suggested.platform));
        assert!(!GameLink::accepts(&game, &catalog, &old.id));
        game.extra
            .insert("recommendation_link".into(), json!(suggested));
        assert_eq!(identify(&game, &catalog), Some(suggested.platform.clone()));
        assert!(GameLink::accepts(&game, &catalog, &old.id));
        assert!(GameLink::accepts(&game, &catalog, "steam:1285190"));
        assert!(!GameLink::accepts(&game, &catalog, "steam:49520"));
        assert_eq!(
            historical_search_term(&game, &catalog, &suggested.platform).as_deref(),
            Some("Borderlands4")
        );
        game.extra.remove("name_identity");
        assert_eq!(
            historical_search_term(&game, &catalog, &suggested.platform).as_deref(),
            Some("Borderlands4")
        );
        game.extra
            .insert("name_identity".into(), json!({"keys":["steam:49520"]}));
        assert!(historical_search_term(&game, &catalog, &suggested.platform).is_none());
        let mut historical = card("", "", 0);
        historical.content.game = old.clone();
        assert!(recipe_route(&historical, "vote")?.contains(&old.id.replace(':', "%3A")));
        game.extra.remove("recommendation_link");
        assert!(!GameLink::accepts(&game, &catalog, &old.id));
        Ok(())
    }

    #[test]
    fn filename_hints_require_distinctive_names_visible_shares_and_the_exact_edition() -> Result<()>
    {
        let candidate = |name: &str, count| -> Result<GameCandidate> {
            Ok(GameCandidate {
                identity: GameIdentity::custom(name)?,
                keys: vec![],
                original: String::new(),
                platforms: vec![],
                shared_count: count,
            })
        };
        let hits = [
            candidate("Borderlands3.exe", 4)?,
            candidate("Borderlands4.exe", 1)?,
        ];
        assert_eq!(
            historical_match("Borderlands4", &hits),
            Some(hits[1].identity.clone())
        );
        assert!(historical_match("Borderlands", &hits).is_none());
        assert!(historical_match("Borderlands4", &[candidate("Borderlands4.exe", 0)?]).is_none());
        assert!(exe_stem("Client-Win64-Shipping.exe").is_none());
        assert!(exe_stem("C:/Games/Borderlands4.exe").is_none());
        assert_eq!(search_title("Borderlands4.EXE"), "Borderlands4");
        let names = game_names::bundled();
        let mut game = Game {
            exe: "D:/Games/AnotherGame.exe".into(),
            ..Default::default()
        };
        game.extra
            .insert("name_identity".into(), json!({"keys":["steam:1285190"]}));
        assert!(historical_search_term(&game, &names, &identify(&game, &names).unwrap()).is_none());
        Ok(())
    }

    #[test]
    fn pipo_preserves_multi_entry_cards_unless_the_older_release_is_unavailable() {
        let mut catalog = cloud::bundled();
        let mut recipe = card("NVIDIA GeForce RTX 3070", "", 0).content;
        recipe.scheme = crate::upstream040::PIPO_SCHEME.into();
        recipe.patch_version = "0.4.2-pipo".into();
        recipe.entries = vec!["winmm.dll".into(), "version.dll".into()];
        assert_eq!(recipe.available_version(&catalog).unwrap(), "0.4.2-pipo");
        assert_eq!(
            recipe.installation_entries(&catalog),
            ["winmm.dll", "version.dll"]
        );
        catalog.history.remove(&recipe.scheme);
        assert_eq!(
            recipe.available_version(&catalog).unwrap(),
            crate::upstream040::PIPO_045
        );
        assert_eq!(recipe.installation_entries(&catalog), ["version.dll"]);
        assert_eq!(recipe.entries.len(), 2);
        recipe.entries[1] = "dxgi.dll".into();
        assert_eq!(recipe.installation_entries(&catalog), ["winmm.dll"]);
        recipe.entries[1] = "unexpected.dll".into();
        assert!(recipe.validate(&catalog).is_err());
        recipe.entries[1] = "version.dll".into();
        recipe.patch_version = crate::upstream040::PIPO_045.into();
        assert!(recipe.validate_public().is_err());
        for proxy in crate::upstream040::PROXIES {
            recipe.entries = vec![proxy.into()];
            recipe.validate(&catalog).unwrap();
        }
    }

    #[test]
    fn shared_card_keeps_the_authored_title_and_shows_hardware_once() {
        let mut setup = card("NVIDIA GeForce RTX 3070", "", 0).content;
        setup.scheme = "dlssg-0.4.2-stock-compat".into();
        setup.patch_version = "0.4.2".into();
        setup.cpu_model = "Ryzen 7 7800X3D".into();
        setup.subtitle = "1440p 4X".into();
        setup.title = setup.suggested_title();
        let (title, summary) = setup.card_lines();
        assert_eq!(title, "RTX 3070 · Dlssg 0.4.2");
        assert_eq!(summary, "1440p 4X  /  Ryzen 7 7800X3D");
        setup.title = "4K 流畅".into();
        setup.scheme = crate::upstream040::PIPO_SCHEME.into();
        setup.patch_version = "0.4.2-pipo".into();
        let (title, summary) = setup.card_lines();
        assert_eq!(title, setup.title);
        assert!(summary.ends_with("Dlssg_for_sm86-MFG-version 0.4.2"));
        assert_eq!(summary.matches("RTX 3070").count(), 1);
        setup.cpu_model.clear();
        setup.subtitle.clear();
        assert_eq!(
            setup.card_lines().1,
            "RTX 3070  /  Dlssg_for_sm86-MFG-version 0.4.2"
        );
    }

    #[test]
    fn sharing_resolves_every_local_gpu_and_rejects_unlisted_names() {
        let mut recipe = card("NVIDIA GeForce RTX 3070", "", 0).content;
        for gpu in crate::gpu_alias::NAMES {
            recipe.gpu_alias = alias_key(gpu).to_owned();
            assert_eq!(recipe.required_gpu_name(), Some(*gpu));
        }
        for invalid in [
            "unknown",
            "unchanged",
            "NVIDIA GeForce RTX 5090\n",
            "RTX 90000",
        ] {
            recipe.gpu_alias = invalid.into();
            assert_eq!(recipe.required_gpu_name(), None);
        }
    }

    #[test]
    fn historical_default_titles_use_the_recorded_variant_and_leave_custom_titles_alone() {
        let mut r = card("NVIDIA GeForce RTX 2060 SUPER", "", 0).content;
        r.title = "我的可用方案".into();
        r.patch_version = "0.4.2".into();
        for (id, label) in [
            (crate::upstream040::SCHEME, "Dlssg"),
            (cloud::DELTA_041_SCHEME, "小南瓜方案"),
            (
                crate::upstream040::PIPO_SCHEME,
                "Dlssg_for_sm86-MFG-version",
            ),
        ] {
            r.scheme = id.into();
            assert_eq!(r.display_title(), format!("RTX 2060 SUPER · {label} 0.4.2"));
        }
        r.scheme = crate::anr::SCHEME.into();
        r.patch_version = "0.0.16-B16".into();
        r.gpu_model.clear();
        r.title = "My working setup".into();
        assert_eq!(r.display_title(), "ANR FG V.B16");
        assert_eq!(r.title, "My working setup");
        r.title = "我的可用方案 2K".into();
        assert_eq!(r.display_title(), r.title);
        r.gpu_model = "显".repeat(80);
        assert_eq!(r.suggested_title().chars().count(), 80);
        assert!(r.suggested_title().ends_with("ANR FG V.B16"));
    }
    #[test]
    fn sharing_reuses_reviewed_rules_but_never_stale_or_conflicting_matches() {
        let names = game_names::bundled();
        let mut game = Game {
            title: "Client-Win64-Shipping".into(),
            ..Default::default()
        };
        assert!(identify(&game, &names).is_none());
        game.extra.insert(
            "name_identity".into(),
            json!({"catalog_id":"Q117750031","revision":names.revision()}),
        );
        let found = identify(&game, &names).unwrap();
        assert_eq!(found.name, "鸣潮");
        assert_eq!(found.id, "steam:3513350");
        assert_eq!(platform(&game), "unknown");
        game.extra.get_mut("name_identity").unwrap()["revision"] = json!(names.revision() - 1);
        assert!(identify(&game, &names).is_none());
        game.extra.get_mut("name_identity").unwrap()["keys"] =
            json!(["steam:3513350", "steam:292030"]);
        game.extra.get_mut("name_identity").unwrap()["revision"] = json!(names.revision());
        assert!(identify(&game, &names).is_none());
        let manual = GameIdentity::custom("玩家明确选择的游戏").unwrap();
        game.extra.insert(
            "recommendation_game".into(),
            serde_json::to_value(&manual).unwrap(),
        );
        assert_eq!(identify(&game, &names).unwrap(), manual);
    }
    #[test]
    fn platform_context_is_optional_private_paths_rejected_and_routes_keep_game_context() {
        let mut c = card("RTX 3060", "581.80", 1);
        assert!(c.content.platform.is_empty() && c.content.edition.is_empty());
        c.content.platform = "epic".into();
        c.content.edition = "1.4 · 重制版".into();
        c.content.validate(&cloud::bundled()).unwrap();
        let route = recipe_route(&c, "vote").unwrap();
        let url = reqwest::Url::parse(&format!("{ORIGIN}{route}")).unwrap();
        assert_eq!(
            url.query_pairs().find(|(k, _)| k == "game").unwrap().1,
            "steam:292030"
        );
        c.content.edition = "D:/Games/Private".into();
        assert!(c.content.validate(&cloud::bundled()).is_err());
        let game:Game=serde_json::from_value(json!({"exe":"D:/Games/Game.exe","title":"Game","name_identity":{"keys":["epic:namespace/item","epic_slug:game"]}})).unwrap();
        assert_eq!(platform(&game), "epic");
    }
    #[test]
    fn custom_game_identity_and_private_content() {
        assert_eq!(
            GameIdentity::custom(" My   GAME ").unwrap().id,
            GameIdentity::custom("my game").unwrap().id
        );
        assert!(GameIdentity::custom("C:\\Users\\name\\game").is_err());
        assert!(public_text("RTX 3060，DX12", 80, false).is_ok());
        assert!(public_text("https://download.invalid/file.dll", 80, false).is_err());
    }
    #[test]
    fn netease_cards_round_trip_through_the_deployed_v1_format() {
        let mut c = card("RTX 3060", "", 1);
        c.content.platform = "netease".into();
        for edition in [String::new(), "国服 2.1 / 正式服".into(), "版".repeat(73)] {
            c.content.edition = edition.clone();
            c.content.validate_public().unwrap();
            let wire = serde_json::to_value(&c).unwrap();
            let recipe = &wire["content"];
            assert_eq!(recipe["platform"], "standalone");
            assert!(recipe["edition"].as_str().unwrap().chars().count() <= 80);
            assert_eq!(
                *recipe,
                serde_json::to_value(c.content.for_service()).unwrap()
            );
            let back: Card = serde_json::from_value(wire).unwrap();
            assert_eq!(back.content.platform, "netease");
            assert_eq!(back.content.edition, edition);
            assert_eq!(back.content.game.id, c.content.game.id);
        }
        c.content.edition.push('版');
        assert!(c.content.validate_public().is_err());
        c.content.platform = "standalone".into();
        c.content.edition = "与网易官服跨平台".into();
        let back: Card = serde_json::from_value(serde_json::to_value(c).unwrap()).unwrap();
        assert_eq!(back.content.platform, "standalone");
        assert_eq!(back.content.edition, "与网易官服跨平台");
    }
    #[test]
    #[cfg(windows)]
    fn saved_session_is_dpapi_protected() {
        let input = b"test-opaque-session";
        let sealed = unseal(input, true).unwrap();
        assert!(!sealed.windows(input.len()).any(|w| w == input));
        assert_eq!(&*unseal(&sealed, false).unwrap(), input);
    }
    #[test]
    fn login_suggests_only_missing_suffixes_and_accepts_six_digit_paste() {
        assert_eq!(email_suggestions("player")[0], "player@qq.com");
        assert_eq!(email_suggestions("player@Q"), ["player@qq.com"]);
        for input in ["player@qq.com", "player@example.com", "@qq", "a@@q"] {
            assert!(email_suggestions(input).is_empty());
        }
        assert!(valid_email("player@example.com"));
        for invalid in ["player", "player@", "player@a..cn", "player@qq.com@qq.com"] {
            assert!(!valid_email(invalid));
        }
        assert_eq!(pasted_otp(" 012345\n").as_deref(), Some("012345"));
        for invalid in ["12345", "1234567", "12 345", "12345a"] {
            assert_eq!(pasted_otp(invalid), None);
        }
    }

    #[test]
    fn email_suffix_never_overwrites_a_full_address() {
        assert_eq!(complete_email(" 12345678 ", "qq.com"), "12345678@qq.com");
        assert_eq!(complete_email("player", "163.com"), "player@163.com");
        assert_eq!(
            complete_email("player@example.org", "qq.com"),
            "player@example.org"
        );
        assert_eq!(complete_email("player", ""), "player");
        assert_eq!(complete_email("  ", "qq.com"), "");
    }
    #[test]
    fn negative_feedback_does_not_override_like_order() {
        let mut old = card("RTX 3060", "581.80", 3);
        assert!(!old.disliked && old.dislikes == 0);
        old.dislikes = 4;
        let mut cards = vec![old.clone(), card("RTX 3060", "581.80", 1)];
        rank(&mut cards);
        assert_eq!(cards[0].likes, 3);
        old.liked = true;
        old.disliked = true;
        assert!(old.validate("steam:292030", &cloud::bundled()).is_err());
    }
    #[test]
    fn unavailable_recommendations_remain_readable_but_cannot_be_applied() {
        let catalog = cloud::bundled();
        let mut old = card("RTX 3060", "581.80", 1);
        old.content.patch_version = "1.0.0".into();
        assert!(old.content.available_version(&catalog).is_ok());
        old.content.patch_version = "99.0.0".into();
        assert!(old.content.available_version(&catalog).is_err());
        old.content.scheme = "retired-project".into();
        old.validate("steam:292030", &catalog).unwrap();
        assert!(old.content.available_version(&catalog).is_err());
        old.content.scheme = crate::upstream040::PIPO_VULKAN_SCHEME.into();
        old.content.patch_version = catalog.selected(&old.content.scheme).version.clone();
        old.content.entries = vec!["version.dll".into()];
        old.validate("steam:292030", &catalog).unwrap();
        assert!(old.content.available_version(&catalog).is_err());
        old.content.scheme = crate::encore::SCHEME.into();
        old.content.entries = vec!["retired.dll".into()];
        old.validate("steam:292030", &catalog).unwrap();
        assert!(old.content.available_version(&catalog).is_err());
        old.content.entries = vec!["../evil.dll".into()];
        assert!(old.validate("steam:292030", &catalog).is_err());
    }
    #[test]
    fn gpu_requirement_and_publication_date_are_explicit() {
        let mut c = card("RTX 3060", "581.80", 0);
        assert!(c.created_at.is_none());
        assert!(c.content.required_gpu_name().is_none());
        c.content.gpu_alias = "rtx5090".into();
        assert_eq!(
            c.content.required_gpu_name(),
            Some(crate::gpu_alias::NAMES[1])
        );
        assert!(date(1792636800).unwrap().starts_with("2026-10-"));
        assert!(date(u64::MAX).is_none());
    }
    #[test]
    fn revised_cards_show_update_instead_of_original_publication() {
        let mut c = card("RTX 3060", "581.80", 0);
        c.updated_at = 1794000000;
        assert!(
            c.has_update(),
            "old responses without createdAt show their known update"
        );
        c.created_at = Some(c.updated_at);
        assert!(!c.has_update(), "a new share retains the publication label");
        c.updated_at += 60;
        assert!(c.has_update(), "an edit on the same day must show updated");
        c.created_at = Some(c.updated_at + 60);
        assert!(
            !c.has_update(),
            "inconsistent timestamps must not invent an update"
        );
    }
}
