//! Offline name presentation. Store identities never change deployment paths.
//! Local translations are display hints, never store IDs or sharing keys.
use crate::{core, scanner::Game, transfer};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

const LIMIT: u64 = 8 * 1024 * 1024;
const CACHE: &str = "game-names.json";
const LABEL_CACHE: &str = "game-labels.json";
const DOMESTIC: &str =
    "https://api.gitcode.com/api/v5/repos/gcw_qWIjmve7/RTX-FG-Manager/raw/cloud/";
const GITHUB: &str = "https://raw.githubusercontent.com/pandaligx/RTX-FG-Manager/main/cloud/";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    id: String,
    zh: String,
    en: String,
    keys: Vec<String>,
}
impl Entry {
    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn chinese(&self) -> &str {
        &self.zh
    }
    pub fn original(&self) -> &str {
        &self.en
    }
    /// Reviewed store IDs for cross-store features; never infer identity from a title.
    pub fn platform_keys(&self) -> &[String] {
        &self.keys
    }
}
// These records deliberately have no platform keys. Do not return them from
// entry(), matched(), rule_match() or the public recommendation search.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DisplayTitle {
    pub id: String,
    pub en: String,
    pub zh: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DisplayTitles {
    schema: u32,
    revision: u64,
    entries: Vec<DisplayTitle>,
}

impl DisplayTitles {
    fn parse(data: &[u8]) -> Result<Self> {
        ensure!(data.len() as u64 <= LIMIT, "名称库文件过大");
        let titles: Self = serde_json::from_slice(data)?;
        ensure!(
            titles.schema == 1
                && titles.revision > 0
                && (1..=50000).contains(&titles.entries.len()),
            "名称库格式无效"
        );
        let mut ids = BTreeSet::new();
        for entry in &titles.entries {
            ensure!(
                valid_id(&entry.id)
                    && ids.insert(&entry.id)
                    && valid_title(&entry.en)
                    && valid_title(&entry.zh)
                    && is_chinese(&entry.zh),
                "名称库条目无效"
            );
        }
        Ok(titles)
    }
}

fn valid_id(id: &str) -> bool {
    id.starts_with('Q')
        && (2..=20).contains(&id.len())
        && id[1..].bytes().all(|b| b.is_ascii_digit())
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    schema: u32,
    revision: u64,
    source: String,
    entries: Vec<Entry>,
    #[serde(default)]
    rules: Vec<crate::game_name_rules::Rule>,
    #[serde(skip)]
    by_key: BTreeMap<String, usize>,
    // A collision stays ambiguous, including titles that differ only in punctuation.
    #[serde(skip)]
    by_english: BTreeMap<String, Option<usize>>,
    #[serde(skip)]
    labels: DisplayTitles,
}
pub fn valid_title(value: &str) -> bool {
    !value.trim().is_empty()
        && value.chars().count() <= 160
        && !value.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}
pub(crate) fn is_chinese(value: &str) -> bool {
    value
        .chars()
        .any(|c| ('\u{3400}'..='\u{9fff}').contains(&c))
}
// Search hints only: never use a fuzzy title as an identity or platform ID.
// Keep letters and digits (including sequel numbers); ignore spacing and punctuation.
pub(crate) fn search_key(value: &str) -> String {
    value
        .chars()
        .flat_map(char::to_lowercase)
        .filter(|c| c.is_alphanumeric())
        .collect()
}
/// Retain edition and sequel numbers. Only strip complete build suffixes,
/// never arbitrary words in the middle of a title.
pub(crate) fn program_key(name: &str) -> String {
    let name = name.trim().to_ascii_lowercase();
    let stem = name.strip_suffix(".exe").unwrap_or(&name);
    let title = [
        "-win64-shipping",
        "-wingdk-shipping",
        "-win32-shipping",
        "_win64_shipping",
        "_wingdk_shipping",
        "_win32_shipping",
        "-win64-release",
    ]
    .iter()
    .find_map(|suffix| stem.strip_suffix(suffix))
    .unwrap_or(stem);
    search_key(title)
}

pub(crate) fn program_base(program: &str) -> &str {
    ["client64", "client", "game"]
        .iter()
        .find_map(|suffix| program.strip_suffix(suffix))
        .filter(|base| base.chars().count() >= 3)
        .unwrap_or(program)
}
pub(crate) fn generic_program(program: &str) -> bool {
    matches!(
        program,
        "client"
            | "client64"
            | "launcher"
            | "launcher64"
            | "startgame"
            | "game"
            | "gameclient"
            | "gameclient64"
            | "unrealgame"
            | "ue4game"
            | "ue5game"
            | "shipping"
            | "bin"
            | "bin64"
            | "binaries"
            | "win64"
            | "x64"
            | "games"
            | "program"
            | "application"
    )
}
pub fn valid_key(key: &str) -> bool {
    let Some((platform, id)) = key.split_once(':') else {
        return false;
    };
    if id.is_empty()
        || id.len() > 160
        || !id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-/".contains(&b))
    {
        return false;
    }
    match platform {
        "steam" | "gog" => {
            id.len() <= 12 && !id.starts_with('0') && id.bytes().all(|b| b.is_ascii_digit())
        }
        "xbox" => id.len() == 12 && id.bytes().all(|b| b.is_ascii_alphanumeric()),
        "epic" => id
            .split_once('/')
            .is_some_and(|(a, b)| !a.is_empty() && !b.is_empty()),
        "gog_slug" | "epic_slug" | "ea" | "ubisoft" | "battlenet" | "wegame" | "hoyo" | "cube"
        | "sonkwo" => !id.contains('/') && !id.starts_with('.'),
        _ => false,
    }
}
impl Catalog {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        ensure!(bytes.len() as u64 <= LIMIT, "名称库文件过大");
        let mut catalog: Self = serde_json::from_slice(bytes)?;
        ensure!(
            (catalog.schema == 1 || catalog.schema == 2)
                && catalog.revision > 0
                && !catalog.entries.is_empty()
                && catalog.entries.len() <= 50000,
            "名称库格式无效"
        );
        ensure!(valid_title(&catalog.source), "名称库来源无效");
        let mut ids = BTreeSet::new();
        for (ix, entry) in catalog.entries.iter().enumerate() {
            ensure!(
                valid_id(&entry.id) && ids.insert(&entry.id),
                "名称库条目 ID 无效或重复"
            );
            ensure!(
                valid_title(&entry.zh)
                    && valid_title(&entry.en)
                    && !entry.keys.is_empty()
                    && entry.keys.len() <= 64,
                "名称库条目无效"
            );
            for key in &entry.keys {
                ensure!(
                    valid_key(key) && catalog.by_key.insert(key.clone(), ix).is_none(),
                    "名称库平台 ID 无效或冲突"
                );
            }
        }
        ensure!(catalog.rules.len() <= 5000, "名称规则过多");
        let mut rules = BTreeSet::new();
        for rule in &catalog.rules {
            rule.validate()?;
            ensure!(
                ids.contains(&rule.game().to_string()) && rules.insert(rule.id()),
                "名称规则重复或目标无效"
            );
        }
        catalog.index_titles(DisplayTitles::default());
        Ok(catalog)
    }
    fn index_titles(&mut self, mut labels: DisplayTitles) {
        let known: BTreeSet<_> = self.entries.iter().map(|e| e.id.as_str()).collect();
        labels
            .entries
            .retain(|label| !known.contains(label.id.as_str()));
        self.labels = labels;
        self.by_english.clear();
        for (ix, (en, zh)) in self
            .entries
            .iter()
            .map(|e| (&e.en, &e.zh))
            .chain(self.labels.entries.iter().map(|e| (&e.en, &e.zh)))
            .enumerate()
        {
            let key = search_key(en);
            if key.chars().count() >= 5 && !generic_program(&key) && is_chinese(zh) {
                self.by_english
                    .entry(key)
                    .and_modify(|v| *v = None)
                    .or_insert(Some(ix));
            }
        }
    }
    pub fn newer_than(&self, previous: &Self) -> bool {
        let current = (self.revision, self.labels.revision);
        let old = (previous.revision, previous.labels.revision);
        current != old && current.0 >= old.0 && current.1 >= old.1
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn revision_label(&self) -> String {
        let revision = self.revision.max(self.labels.revision).to_string();
        if revision.len() == 12 {
            format!("{}-{}-{}", &revision[..4], &revision[4..6], &revision[6..8])
        } else {
            revision
        }
    }
    pub fn len(&self) -> usize {
        self.entries.len() + self.labels.entries.len()
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    pub fn entry(&self, id: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }
    pub fn matched(&self, keys: &[String]) -> Option<&Entry> {
        let indices: BTreeSet<usize> = keys
            .iter()
            .filter_map(|key| self.by_key.get(key).copied())
            .collect();
        // Conflicting independently detected platforms are never resolved by order.
        (indices.len() == 1).then(|| &self.entries[*indices.first().unwrap()])
    }
    pub(crate) fn unique_registered_title(&self, name: &str) -> Option<&Entry> {
        let name = name.trim();
        let mut hits = self
            .entries
            .iter()
            .filter(|e| !name.is_empty() && (e.zh == name || e.en.eq_ignore_ascii_case(name)));
        let first = hits.next()?;
        hits.next().is_none().then_some(first)
    }
    fn translated_key(&self, key: &str) -> Option<&str> {
        let ix = (*self.by_english.get(key)?)?;
        if ix < self.entries.len() {
            Some(self.entries[ix].chinese())
        } else {
            Some(&self.labels.entries[ix - self.entries.len()].zh)
        }
    }

    /// A product name from PE/Unity can corroborate a registered English
    /// title even when both the binary and its directory use internal codes.
    pub(crate) fn product_label(
        &self,
        exe: &Path,
        root: &Path,
        title: &str,
        products: &[String],
    ) -> Option<&str> {
        if products.is_empty() {
            return None;
        }
        let program = program_key(exe.file_name()?.to_str()?);
        let registered = search_key(title);
        let folder = program_key(
            root.file_name()
                .and_then(|s| s.to_str())
                .unwrap_or_default(),
        );
        let mut labels = products
            .iter()
            .map(|value| search_key(value))
            .filter(|key| {
                if registered.is_empty() {
                    *key == program
                        || key == program_base(&program)
                        || (core::within(exe, root)
                            && (*key == folder || key == program_base(&folder)))
                } else {
                    *key == registered
                }
            })
            .filter_map(|key| self.translated_key(&key));
        let first = labels.next()?;
        labels.all(|label| label == first).then_some(first)
    }

    /// Fallback for manual imports and standalone launchers. This runs without
    /// disk access, including for old library rows while identification is pending.
    fn standalone_label(&self, game: &Game, original: &str) -> Option<&str> {
        let identity = game.extra.get("name_identity");
        if identity.is_some_and(|i| i["source"] == "Steam" || i["name_ambiguous"] == true)
            || crate::game_identity::steam_root(Path::new(&game.exe)).is_some()
            || keys(game)
                .iter()
                .any(|key| key.starts_with("steam:") || self.by_key.contains_key(key))
        {
            return None;
        }
        let file = game.exe.rsplit(['/', '\\']).next()?;
        if !file.to_ascii_lowercase().ends_with(".exe") {
            return None;
        }
        let program = program_key(file);
        let base = program_base(&program);
        let title = program_key(original);
        let matches_program = title == program || title == base;
        let root = Path::new(&game.root);
        if !game.root.is_empty() && !core::within(Path::new(&game.exe), root) {
            return None;
        }
        let folder = program_key(
            root.file_name()
                .and_then(|s| s.to_str())
                .unwrap_or_default(),
        );
        let key = if self.by_english.contains_key(&program) {
            &program
        } else {
            base
        };
        // A store or registry title corroborated by its own folder can also
        // identify a generic Client.exe. Never resolve a conflicting sequel.
        if identity.is_some_and(|i| i["title"].as_str() == Some(original))
            && (folder == title || program_base(&folder) == title)
            && (generic_program(&program) || matches_program)
            && let Some(label) = self.translated_key(&title)
        {
            return Some(label);
        }
        if !folder.is_empty()
            && folder != program
            && folder != base
            && (self.by_english.contains_key(&folder)
                || folder
                    .strip_prefix(key)
                    .is_some_and(|tail| tail.starts_with(|c: char| c.is_ascii_digit())))
        {
            return None;
        }
        if identity.is_some_and(|i| i["title"].as_str() == Some(original))
            && matches_program
            && let Some(label) = self.translated_key(&title)
        {
            return Some(label);
        }
        if !matches_program {
            return None;
        }
        // A distinctive full client name is useful even in a custom folder.
        // Short names require corroboration; never match a title by substring.
        if folder == program
            || folder == base
            || program_base(&folder) == base
            || key.chars().count() >= 10
        {
            return self.translated_key(key);
        }
        None
    }
    /// Public recommendation candidates must have an established store identity.
    pub fn search(&self, query: &str) -> Vec<Entry> {
        self.ranked_titles(query, false)
            .into_iter()
            .map(|ix| self.entries[ix].clone())
            .collect()
    }

    /// The local rename dialog can also offer titles without a store ID.
    pub fn display_candidates(&self, query: &str) -> Vec<DisplayTitle> {
        let mut matches = self.ranked_titles(query, true);
        if matches.is_empty() {
            let program = program_key(query);
            let base = program_base(&program);
            if base != search_key(query) && !generic_program(base) {
                matches = self.ranked_titles(base, true);
            }
        }
        matches
            .into_iter()
            .map(|ix| {
                if let Some(e) = self.entries.get(ix) {
                    DisplayTitle {
                        id: e.id.clone(),
                        en: e.en.clone(),
                        zh: e.zh.clone(),
                    }
                } else {
                    self.labels.entries[ix - self.entries.len()].clone()
                }
            })
            .collect()
    }

    fn ranked_titles(&self, query: &str, include_labels: bool) -> Vec<usize> {
        let query = query.trim().to_lowercase();
        let compact = search_key(&query);
        if compact.chars().count() < 2 {
            return Vec::new();
        }
        let mut hits: Vec<_> = self
            .entries
            .iter()
            .map(|e| (&e.en, &e.zh))
            .chain(
                include_labels
                    .then_some(&self.labels.entries)
                    .into_iter()
                    .flatten()
                    .map(|e| (&e.en, &e.zh)),
            )
            .enumerate()
            .filter_map(|(ix, (english, chinese))| {
                let en = english.to_lowercase();
                let zh = chinese.to_lowercase();
                let en_key = search_key(&en);
                let zh_key = search_key(&zh);
                let exact = en == query || zh == query;
                let compact_exact = en_key == compact || zh_key == compact;
                let direct = en.contains(&query) || zh.contains(&query);
                (direct || en_key.contains(&compact) || zh_key.contains(&compact)).then_some((
                    if exact {
                        0
                    } else if compact_exact {
                        1
                    } else if direct {
                        2
                    } else {
                        3
                    },
                    english,
                    ix,
                ))
            })
            .collect();
        hits.sort_unstable();
        hits.into_iter().take(8).map(|(_, _, ix)| ix).collect()
    }
    pub(crate) fn rule_match(
        &self,
        exe: &Path,
        root: &Path,
        products: &[String],
        keys: &[String],
    ) -> Option<&Entry> {
        let known: BTreeSet<_> = keys.iter().filter_map(|k| self.by_key.get(k)).collect();
        if known.len() > 1 {
            return None;
        }
        let ids: BTreeSet<_> = self
            .rules
            .iter()
            .filter(|r| r.matches(exe, root, products, keys))
            .map(|r| r.game())
            .collect();
        if ids.len() != 1 {
            return None;
        }
        let entry = self.entry(ids.first().copied()?)?;
        if self.matched(keys).is_some_and(|known| known.id != entry.id) {
            return None;
        }
        Some(entry)
    }
}
pub fn bundled() -> Catalog {
    let mut catalog =
        Catalog::parse(include_bytes!("../assets/game-names.json")).expect("bundled game names");
    let labels = DisplayTitles::parse(include_bytes!("../assets/game-labels.json"))
        .expect("bundled Windows game titles");
    catalog.index_titles(labels);
    catalog
}
pub fn cached(data: &Path) -> Catalog {
    let mut catalog = bundled();
    if let Ok(value) = core::read_json(&data.join(CACHE), LIMIT * 2)
        && let Ok(bytes) = serde_json::to_vec(&value)
        && let Ok(mut cached) = Catalog::parse(&bytes)
        && cached.revision > catalog.revision
    {
        cached.index_titles(catalog.labels);
        catalog = cached;
    }
    if let Ok(value) = core::read_json(&data.join(LABEL_CACHE), LIMIT * 2)
        && let Ok(bytes) = serde_json::to_vec(&value)
        && let Ok(labels) = DisplayTitles::parse(&bytes)
        && labels.revision > catalog.labels.revision
    {
        catalog.index_titles(labels);
    }
    catalog
}
fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn refresh_due_at(data: &Path, now: u64) -> bool {
    let check = core::read_json(&data.join("game-names-check.json"), 1024).unwrap_or_default();
    let last = check["attempt"].as_u64().unwrap_or(0);
    let success = check["success"].as_u64().unwrap_or(0);
    // Retry offline checks after an hour, rather than suppressing them for a day.
    // Legacy attempt-only records follow the same failure backoff.
    let interval = if success > 0 && success >= last {
        24 * 60 * 60
    } else {
        60 * 60
    };
    last == 0 || last > now || now - last >= interval
}
pub fn refresh_due(data: &Path) -> bool {
    refresh_due_at(data, now())
}
fn record_check(data: &Path, at: u64, success: bool) {
    let path = data.join("game-names-check.json");
    let check = serde_json::json!({"attempt": at, "success": if success { at } else { 0 }});
    // A status-file write failure must not prevent downloading a valid catalog.
    let _ = core::atomic_json(&path, &check);
}
pub fn keys(game: &Game) -> Vec<String> {
    game.extra
        .get("name_identity")
        .and_then(|m| m.get("keys"))
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .take(16)
        .filter_map(|v| v.as_str())
        .filter(|v| valid_key(v))
        .map(str::to_owned)
        .collect()
}
pub fn original(game: &Game) -> String {
    let title = game.title.trim();
    if valid_title(title) && is_chinese(title) {
        return clean_name(title);
    }
    let metadata = game
        .extra
        .get("name_identity")
        .and_then(|m| m.get("title"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if valid_title(metadata) {
        return clean_name(metadata);
    }
    if valid_title(title) {
        return clean_name(title);
    }
    let leaf = game.exe.rsplit(['/', '\\']).next().unwrap_or(&game.exe);
    clean_name(leaf)
}
fn clean_name(name: &str) -> String {
    let name = name.trim();
    name.get(..name.len().saturating_sub(4))
        .filter(|_| name.to_ascii_lowercase().ends_with(".exe"))
        .unwrap_or(name)
        .into()
}
pub fn manual(game: &Game) -> Option<&str> {
    game.extra
        .get("title_override")
        .and_then(|v| v.as_str())
        .filter(|v| valid_title(v))
}
pub fn automatic(game: &Game, catalog: &Catalog, chinese: bool) -> String {
    let original = original(game);
    // Preserve already localized platform titles, including edition qualifiers.
    if !chinese
        || original
            .chars()
            .any(|c| ('\u{3400}'..='\u{9fff}').contains(&c))
    {
        return original;
    }
    if let Some(localized) = game
        .extra
        .get("name_identity")
        .and_then(|i| i.get("localized_title"))
        .and_then(|v| v.as_str())
        .filter(|s| valid_title(s) && is_chinese(s))
    {
        return localized.into();
    }
    identified(game, catalog)
        .map(|e| e.zh.clone())
        .or_else(|| catalog.standalone_label(game, &original).map(str::to_owned))
        .unwrap_or(original)
}
pub fn identified<'a>(game: &Game, catalog: &'a Catalog) -> Option<&'a Entry> {
    let keys = keys(game);
    catalog.matched(&keys).or_else(|| {
        let identity = game.extra.get("name_identity")?;
        // Rule results are valid only for the catalog that evaluated them.
        if identity["revision"].as_u64()? != catalog.revision {
            return None;
        }
        let entry = catalog.entry(identity["catalog_id"].as_str()?)?;
        keys.iter()
            .all(|key| entry.keys.contains(key))
            .then_some(entry)
    })
}
pub fn display(game: &Game, catalog: &Catalog, chinese: bool) -> String {
    manual(game)
        .map(str::to_owned)
        .unwrap_or_else(|| automatic(game, catalog, chinese))
}
pub fn matches_query(game: &Game, catalog: &Catalog, query: &str) -> bool {
    let original = original(game);
    let automatic = automatic(game, catalog, true);
    let compact = search_key(query);
    let file = game.exe.rsplit(['/', '\\']).next().unwrap_or_default();
    [
        original.as_str(),
        &automatic,
        &game.title,
        manual(game).unwrap_or_default(),
        file,
    ]
    .iter()
    .any(|s| {
        s.to_lowercase().contains(query)
            || (!compact.is_empty() && search_key(s).contains(&compact))
    }) || identified(game, catalog)
        .is_some_and(|e| e.en.to_lowercase().contains(query) || e.zh.to_lowercase().contains(query))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: u32,
    revision: u64,
    file: String,
    bytes: u64,
    sha256: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExtendedManifest {
    schema: u32,
    games: Manifest,
    labels: Manifest,
}
impl Manifest {
    fn validate(&self) -> Result<()> {
        ensure!(
            self.schema == 1
                && self.revision > 0
                && self.bytes > 0
                && self.bytes <= LIMIT
                && core::valid_hash(&self.sha256),
            "名称库更新清单无效"
        );
        ensure!(
            self.file == format!("names-{}.json", &self.sha256[..20]),
            "名称库文件名无效"
        );
        Ok(())
    }
}
fn sources(file: &str, prefer_github: bool) -> Vec<transfer::Source> {
    let mut pairs = [("gitcode", DOMESTIC), ("github", GITHUB)];
    if prefer_github {
        pairs.reverse()
    }
    pairs
        .into_iter()
        .map(|(name, base)| transfer::Source {
            name: name.into(),
            url: format!(
                "{base}{file}{}",
                if name == "gitcode" { "?ref=main" } else { "" }
            ),
        })
        .collect()
}
pub fn refresh(
    data: &Path,
    current: &Catalog,
    prefer_github: bool,
    cancel: &AtomicBool,
) -> Result<Catalog> {
    record_check(data, now(), false);
    let mut mirrors = sources("game-names-v3.json", prefer_github);
    // During a rolling mirror update, a legacy manifest can still refresh IDs.
    mirrors.extend(sources("game-names.json", prefer_github));
    let bytes = transfer::fetch_metadata(mirrors, transfer::UrlPolicy::Official, cancel, |_| {})?;
    let next = refresh_from_manifest(data, current, &bytes, |manifest| {
        download_part(data, manifest, prefer_github, cancel)
    })?;
    record_check(data, now(), true);
    Ok(next)
}

fn refresh_from_manifest(
    data: &Path,
    current: &Catalog,
    bytes: &[u8],
    mut download: impl FnMut(&Manifest) -> Result<Vec<u8>>,
) -> Result<Catalog> {
    let (manifest, supplement) = if let Ok(old) = serde_json::from_slice::<Manifest>(bytes) {
        (old, None)
    } else {
        let feed: ExtendedManifest = serde_json::from_slice(bytes)?;
        ensure!(feed.schema == 3, "名称库更新清单无效");
        feed.labels.validate()?;
        (feed.games, Some(feed.labels))
    };
    manifest.validate()?;
    let new_labels = supplement.filter(|m| m.revision > current.labels.revision);
    if manifest.revision <= current.revision && new_labels.is_none() {
        return Ok(current.clone());
    }
    // Validate every changed part before replacing either cache. Keep store IDs
    // and display-only labels independent when a mirror has an older snapshot.
    let mut next = if manifest.revision > current.revision {
        let next = Catalog::parse(&download(&manifest)?)?;
        ensure!(next.revision == manifest.revision, "名称库更新版本不符");
        next
    } else {
        current.clone()
    };
    let labels = if let Some(m) = new_labels {
        let labels = DisplayTitles::parse(&download(&m)?)?;
        ensure!(labels.revision == m.revision, "名称库更新版本不符");
        core::atomic_json(&data.join(LABEL_CACHE), &labels)?;
        labels
    } else {
        current.labels.clone()
    };
    if next.revision > current.revision {
        core::atomic_json(&data.join(CACHE), &next)?;
    }
    next.index_titles(labels);
    Ok(next)
}

fn download_part(
    data: &Path,
    manifest: &Manifest,
    prefer_github: bool,
    cancel: &AtomicBool,
) -> Result<Vec<u8>> {
    core::no_links(data)?;
    fs::create_dir_all(data)?;
    let temp = tempfile::Builder::new().prefix("names-").tempdir_in(data)?;
    let request = transfer::Request {
        sources: sources(&format!("names/{}", manifest.file), prefer_github),
        bytes: Some(manifest.bytes),
        sha256: Some(manifest.sha256.clone()),
        limit: LIMIT,
        metadata: true,
        policy: transfer::UrlPolicy::Official,
    };
    let path = transfer::download(&request, &temp.path().join("names.json"), cancel, |_| {})?;
    ensure!(!cancel.load(Ordering::Relaxed), "名称库更新已取消");
    Ok(fs::read(path)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn name_refresh_retries_failures_and_backs_off_successes() {
        let dir = tempfile::tempdir().unwrap();
        let at = 200_000;
        assert!(refresh_due_at(dir.path(), at));
        record_check(dir.path(), at, false);
        assert!(!refresh_due_at(dir.path(), at + 3599));
        assert!(refresh_due_at(dir.path(), at + 3600));
        record_check(dir.path(), at, true);
        assert!(!refresh_due_at(dir.path(), at + 86_399));
        assert!(refresh_due_at(dir.path(), at + 86_400));
        // A manual failure in the same second must not inherit a prior success.
        record_check(dir.path(), at, false);
        assert!(refresh_due_at(dir.path(), at + 3600));
        assert!(refresh_due_at(dir.path(), at - 1));
    }
    #[test]
    fn legacy_and_broken_name_check_records_do_not_block_refresh() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("game-names-check.json");
        core::atomic_json(&path, &json!({"attempt": 200_000})).unwrap();
        assert!(!refresh_due_at(dir.path(), 200_001));
        assert!(refresh_due_at(dir.path(), 203_600));
        fs::write(&path, "broken").unwrap();
        assert!(refresh_due_at(dir.path(), 200_001));
        // Failing to persist a check never suppresses a network attempt.
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        record_check(dir.path(), 200_000, true);
        assert!(refresh_due_at(dir.path(), 200_001));
    }
    #[test]
    fn wuthering_waves_generic_client_needs_its_own_directory() {
        let catalog = bundled();
        let parent =
            Path::new("C:/Games/Wuthering Waves/Wuthering Waves Game/Client/Binaries/Win64");
        let exe = parent.join("Client-Win64-Shipping.exe");
        let entry = catalog.rule_match(&exe, parent, &[], &[]).unwrap();
        assert_eq!(entry.chinese(), "鸣潮");
        assert_eq!(entry.id(), "Q117750031");
        let unrelated = Path::new("C:/Games/AnotherGame/Client/Binaries/Win64");
        assert!(
            catalog
                .rule_match(
                    &unrelated.join("Client-Win64-Shipping.exe"),
                    unrelated,
                    &[],
                    &[]
                )
                .is_none()
        );
        assert!(
            catalog
                .rule_match(&exe, parent, &[], &["steam:292030".into()])
                .is_none()
        );
        let mut game = Game {
            title: "Client-Win64-Shipping".into(),
            ..Default::default()
        };
        game.extra.insert(
            "name_identity".into(),
            json!({"catalog_id":entry.id(),"revision":catalog.revision()}),
        );
        assert_eq!(display(&game, &catalog, true), "鸣潮");
    }
    #[test]
    fn rules_reject_conflicting_platforms_unsafe_paths_and_stale_results() {
        let t = tempfile::tempdir().unwrap();
        let exe = t.path().join("Game.exe");
        let mut value = serde_json::to_value(catalog()).unwrap();
        value["rules"] = json!([{"id":"game","game":"Q1","executables":["Game.exe"],"products":["The Witcher 3"]}]);
        let c = Catalog::parse(&serde_json::to_vec(&value).unwrap()).unwrap();
        let product = vec!["The Witcher 3".into()];
        assert!(
            c.rule_match(&exe, t.path(), &product, &["steam:378648".into()])
                .is_none()
        );
        assert!(
            c.rule_match(
                &exe,
                t.path(),
                &product,
                &["steam:292030".into(), "steam:378648".into()]
            )
            .is_none()
        );
        assert_eq!(
            c.rule_match(&exe, t.path(), &product, &[]).unwrap().id(),
            "Q1"
        );
        let mut g = Game {
            title: "Game".into(),
            ..Default::default()
        };
        g.extra.insert(
            "name_identity".into(),
            json!({"catalog_id":"Q1","revision":1}),
        );
        assert_eq!(display(&g, &c, true), "巫师3");
        g.extra.get_mut("name_identity").unwrap()["revision"] = json!(2);
        assert_eq!(display(&g, &c, true), "Game");
        value["rules"][0]["files"] = json!(["../outside"]);
        assert!(Catalog::parse(&serde_json::to_vec(&value).unwrap()).is_err());
        value["rules"][0] = json!({"id":"weak","game":"Q1","executables":["Game.exe"]});
        assert!(Catalog::parse(&serde_json::to_vec(&value).unwrap()).is_err());
    }
    #[test]
    fn imported_executable_titles_keep_the_previous_suffix_cleanup() {
        for title in ["Game.exe", "Game.EXE", "Game.Exe", "  Game.exe  "] {
            assert_eq!(
                original(&Game {
                    title: title.into(),
                    ..Default::default()
                }),
                "Game"
            );
        }
        assert_eq!(
            original(&Game {
                exe: "C:/Games/Game.Exe".into(),
                ..Default::default()
            }),
            "Game"
        );
        assert_eq!(
            original(&Game {
                title: "游戏".into(),
                ..Default::default()
            }),
            "游戏"
        );
    }
    #[test]
    fn broken_update_retains_cache_and_daily_backoff_works() {
        let t = tempfile::tempdir().unwrap();
        let current = catalog();
        core::atomic_json(&t.path().join(CACHE), &current).unwrap();
        let manifest = test_manifest(2);
        let refresh = |bytes: &[u8]| {
            refresh_from_manifest(
                t.path(),
                &current,
                &serde_json::to_vec(&manifest).unwrap(),
                |_| Ok(bytes.to_vec()),
            )
        };
        let before = fs::read(t.path().join(CACHE)).unwrap();
        assert!(refresh(b"broken").is_err());
        assert!(refresh(&serde_json::to_vec(&current).unwrap()).is_err());
        assert_eq!(fs::read(t.path().join(CACHE)).unwrap(), before);
        assert!(refresh_due(t.path()));
        record_check(t.path(), now(), true);
        assert!(!refresh_due(t.path()));
    }
    fn test_manifest(revision: u64) -> serde_json::Value {
        json!({"schema":1, "revision":revision, "bytes":300,
            "file":"names-aaaaaaaaaaaaaaaaaaaa.json","sha256":"a".repeat(64)})
    }
    #[test]
    fn display_feed_refreshes_independently_and_never_creates_a_store_id() -> Result<()> {
        let t = tempfile::tempdir()?;
        let original = bundled();
        let next = original.labels.revision + 1;
        let root = t.path();
        let game = Game {
            title: "AnotherNewPlace".into(),
            exe: "D:/G/AnotherNewPlaceClient-WinGDK-Shipping.exe".into(),
            root: "D:/G".into(),
            ..Default::default()
        };
        assert_eq!(display(&game, &original, true), "AnotherNewPlace");
        let games = test_manifest(original.revision);
        let manifest = serde_json::to_vec(&json!({
            "schema":3,"games":games,"labels":test_manifest(next)
        }))?;
        let data = serde_json::to_vec(&json!({"schema":1,"revision":next,
            "entries":[{"id":"Q91524689001","zh":"新的地方","en":"Another New Place"}]
        }))?;
        let refreshed = refresh_from_manifest(root, &original, &manifest, |request| {
            assert_eq!(request.revision, next);
            Ok(data.clone())
        })?;
        assert!(refreshed.newer_than(&original));
        assert_eq!(refreshed.revision(), original.revision());
        assert!(identified(&game, &refreshed).is_none());
        assert!(refreshed.entry("Q91524689001").is_none());
        assert_eq!(display(&game, &cached(root), true), "新的地方");
        let unchanged =
            refresh_from_manifest(root, &refreshed, &serde_json::to_vec(&games)?, |_| {
                panic!("legacy manifest must not clear or redownload labels")
            })?;
        assert_eq!(display(&game, &unchanged, true), "新的地方");
        let newer = serde_json::to_vec(&json!({"schema":3,
            "games":test_manifest(original.revision+1),"labels":test_manifest(next+1)}))?;
        let mut newer_games = original.clone();
        newer_games.revision += 1;
        assert!(
            refresh_from_manifest(root, &unchanged, &newer, |request| {
                if request.revision == newer_games.revision {
                    Ok(serde_json::to_vec(&newer_games)?)
                } else {
                    Ok(b"broken".to_vec())
                }
            })
            .is_err()
        );
        assert!(!root.join(CACHE).exists());
        assert_eq!(display(&game, &cached(root), true), "新的地方");
        Ok(())
    }
    fn catalog() -> Catalog {
        Catalog::parse(&serde_json::to_vec(&json!({"schema":1,"revision":1,"source":"test","entries":[
        {"id":"Q1","zh":"巫师3","en":"The Witcher 3","keys":["steam:292030","gog:1207664663"]},
        {"id":"Q2","zh":"巫师3：资料片","en":"The Witcher 3 DLC","keys":["steam:378648"]}
    ]})).unwrap()).unwrap()
    }
    #[test]
    fn compact_title_search_is_a_candidate_only_and_keeps_sequels_separate() {
        let c = Catalog::parse(
            &serde_json::to_vec(&json!({"schema":1,"revision":1,"source":"test","entries":[
                {"id":"Q1","zh":"007：初露锋芒","en":"007 First Light","keys":["steam:100"]},
                {"id":"Q2","zh":"007：初露锋芒 2","en":"007 First Light 2","keys":["steam:101"]}
            ]}))
            .unwrap(),
        )
        .unwrap();
        assert_eq!(c.search("007FirstLight")[0].id(), "Q1");
        assert_eq!(c.search("007-first-light")[0].id(), "Q1");
        assert_eq!(c.search("007FirstLight2").len(), 1);
        assert_eq!(c.search("007FirstLight2")[0].id(), "Q2");
        assert!(c.search(".- ").is_empty());
        let game = Game {
            title: "007FirstLight".into(),
            ..Default::default()
        };
        assert!(identified(&game, &c).is_none());
        assert_eq!(display(&game, &c, true), "007FirstLight");
    }
    #[test]
    fn standalone_clients_localize_existing_rows_without_changing_identity() {
        let catalog = bundled();
        for (program, chinese, search) in [
            ("AzurPromilia", "蓝色星原：旅谣", "azur promilia"),
            (
                "SilverPalaceClient-Win64-Shipping",
                "白银之城",
                "silver palace",
            ),
        ] {
            let mut game = Game {
                exe: format!("D:/Games/Install/{program}.EXE"),
                root: "D:/Games/Install".into(),
                title: program.into(),
                ..Default::default()
            };
            game.extra
                .insert("name_identity".into(), json!({"title":"","keys":[]}));
            assert_eq!(display(&game, &catalog, true), chinese);
            assert_eq!(display(&game, &catalog, false), program);
            assert!(matches_query(&game, &catalog, chinese));
            assert!(matches_query(&game, &catalog, search));
            assert!(identified(&game, &catalog).is_none());
            game.extra
                .insert("title_override".into(), json!("手动命名"));
            assert_eq!(display(&game, &catalog, true), "手动命名");
            assert!(matches_query(&game, &catalog, chinese));
            game.extra.clear();
            game.title.clear();
            assert_eq!(display(&game, &catalog, true), chinese);
        }
    }
    #[test]
    fn localized_fallback_requires_distinctive_and_unambiguous_evidence() {
        let catalog = Catalog::parse(
            &serde_json::to_vec(&json!({
            "schema": 1, "revision": 1, "source": "test", "entries": [
                {"id":"Q1","en":"Example Adventure","zh":"冒险之旅","keys":["steam:123"]},
                {"id":"Q2","en":"Example Adventure 2","zh":"冒险之旅 2","keys":["steam:124"]},
                {"id":"Q3","en":"Another Day","zh":"又一天","keys":["steam:125"]},
                {"id":"Q4","en":"Another-Day","zh":"明天","keys":["steam:126"]}
            ]}))
            .unwrap(),
        )
        .unwrap();
        let make = |folder: &str, exe: &str| Game {
            exe: format!("D:/Games/{folder}/Binaries/Win64/{exe}.exe"),
            root: format!("D:/Games/{folder}"),
            ..Default::default()
        };
        let mut g = make(
            "Example Adventure 2",
            "ExampleAdventure2Client-Win64-Shipping",
        );
        assert_eq!(display(&g, &catalog, true), "冒险之旅 2");
        assert!(identified(&g, &catalog).is_none());
        g.extra.insert(
            "name_identity".into(),
            json!({"title":"Example Adventure 2 Deluxe"}),
        );
        assert_eq!(display(&g, &catalog, true), "Example Adventure 2 Deluxe");
        g.extra.insert(
            "name_identity".into(),
            json!({"keys":["steam:123","steam:124"]}),
        );
        assert_eq!(
            display(&g, &catalog, true),
            "ExampleAdventure2Client-Win64-Shipping"
        );
        for (folder, exe) in [
            ("Another Day", "AnotherDay"),
            ("Other", "AnotherDayDemo"),
            ("Other", "Client-Win64-Shipping"),
            ("Example Adventure 2", "ExampleAdventure"),
            ("Example Adventure", "ExampleAdventureDemo"),
            ("AzurPromilia", "AzurPromilia2"),
            ("SilverPalace", "SilverPalaceServer-Win64-Shipping"),
        ] {
            assert_eq!(display(&make(folder, exe), &catalog, true), exe);
        }
    }
    #[test]
    fn distinct_windows_titles_work_across_stores_engines_and_offline_imports() {
        let names = bundled();
        for (title, exe, zh) in [
            ("Blade & Soul", "BladeSoulClient-Win64-Shipping", "剑灵"),
            ("New Install", "JusticeOnline", "逆水寒"),
            ("Unrelated", "Cyberpunk2077", "赛博朋克2077"),
            ("New Install", "WutheringWavesClient-Win64-Shipping", "鸣潮"),
            (
                "New Install",
                "BlackMythWukong-WinGDK-Shipping",
                "黑神话：悟空",
            ),
        ] {
            let g = Game {
                exe: format!("D:/Games/{title}/{exe}.exe"),
                root: format!("D:/Games/{title}"),
                ..Default::default()
            };
            assert_eq!(display(&g, &names, true), zh, "{exe}");
            assert!(identified(&g, &names).is_none());
        }
    }
    #[test]
    fn display_only_candidates_never_become_recommendation_ids() {
        let mut names = catalog();
        names.index_titles(DisplayTitles {
            schema: 1,
            revision: 10,
            entries: vec![DisplayTitle {
                id: "Q777888".into(),
                en: "Fictional Journey".into(),
                zh: "示例旅途".into(),
            }],
        });
        assert!(names.search("Fictional Journey").is_empty());
        assert!(names.entry("Q777888").is_none());
        for term in [
            "Fictional Journey",
            "示例旅途",
            "FictionalJourneyClient-Win64-Shipping.exe",
        ] {
            let found = names.display_candidates(term);
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].zh, "示例旅途");
        }
    }
    #[test]
    fn offline_bulk_display_matches_both_direct_and_unreal_layouts() {
        let names = bundled();
        let mut count = 0;
        for (key, ix) in &names.by_english {
            let Some(ix) = *ix else { continue };
            if key.len() < 10
                || !key.is_ascii()
                || names.by_english.contains_key(&format!("{key}client"))
            {
                continue;
            }
            let expected = if ix < names.entries.len() {
                &names.entries[ix].zh
            } else {
                &names.labels.entries[ix - names.entries.len()].zh
            };
            for suffix in [".exe", "Client-Win64-Shipping.exe"] {
                let g = Game {
                    exe: format!("D:/Library/LocalInstall/{key}{suffix}"),
                    root: "D:/Library/LocalInstall".into(),
                    ..Default::default()
                };
                assert_eq!(display(&g, &names, true), *expected, "{key} {suffix}");
                assert!(identified(&g, &names).is_none());
                count += 1;
            }
        }
        assert!(
            count >= 10000,
            "unexpected loss of catalog coverage: {count}"
        );
        println!("display-only synthetic layouts checked: {count}");
    }
    #[test]
    fn document_and_product_evidence_only_agree_inside_the_same_game() {
        let catalog = bundled();
        let root = Path::new("D:/Games/Infinity Nikki Game");
        let exe = root.join("Client/Binaries/Win64/Client-Win64-Shipping.exe");
        let labels = vec!["Infinity Nikki".to_string()];
        assert_eq!(
            catalog.product_label(&exe, root, "", &labels),
            Some("无限暖暖")
        );
        assert!(
            catalog
                .product_label(&exe, Path::new("D:/Other"), "", &labels)
                .is_none()
        );
        assert!(
            catalog
                .product_label(&exe, root, "Infinity Nikki 2", &labels)
                .is_none()
        );
        let mut game = Game {
            exe: exe.display().to_string(),
            root: root.display().to_string(),
            ..Default::default()
        };
        assert_eq!(display(&game, &catalog, true), "Client-Win64-Shipping");
        game.extra.insert(
            "name_identity".into(),
            json!({"source":"Windows","title":"Infinity Nikki"}),
        );
        assert_eq!(display(&game, &catalog, true), "无限暖暖");
        game.extra.clear();
        game.exe = "D:/Games/Other/InfinityNikkiClient_Win64_Shipping.exe".into();
        game.root = "D:/Games/Other".into();
        assert_eq!(display(&game, &catalog, true), "无限暖暖");
        game.extra
            .insert("name_identity".into(), json!({"name_ambiguous":true}));
        assert_eq!(
            display(&game, &catalog, true),
            "InfinityNikkiClient_Win64_Shipping"
        );
        game.extra.clear();
        game.exe = "D:/Steam/steamapps/common/Other/InfinityNikki.exe".into();
        game.root = "D:/Steam/steamapps/common/Other".into();
        assert_eq!(display(&game, &catalog, true), "InfinityNikki");
    }
    #[test]
    fn exact_ids_only_and_conflicts_do_not_guess() {
        let c = catalog();
        assert!(c.matched(&["steam:99".into()]).is_none());
        assert!(
            c.matched(&["steam:292030".into(), "steam:378648".into()])
                .is_none()
        );
        assert_eq!(c.matched(&["gog:1207664663".into()]).unwrap().id(), "Q1");
        let game = Game {
            title: "The Witcher 3".into(),
            ..Default::default()
        };
        assert_eq!(display(&game, &c, true), "The Witcher 3");
    }
    #[test]
    fn manual_names_and_original_language_are_preserved() {
        let c = catalog();
        let mut g = Game {
            title: "The Witcher 3".into(),
            ..Default::default()
        };
        g.extra
            .insert("name_identity".into(), json!({"keys":["steam:292030"]}));
        assert_eq!(display(&g, &c, true), "巫师3");
        assert_eq!(display(&g, &c, false), "The Witcher 3");
        g.extra.get_mut("name_identity").unwrap()["localized_title"] = json!("巫师3 重制版");
        assert_eq!(display(&g, &c, true), "巫师3 重制版");
        assert_eq!(display(&g, &c, false), "The Witcher 3");
        g.extra.insert("title_override".into(), json!("我的猎魔人"));
        assert_eq!(display(&g, &c, false), "我的猎魔人");
        assert!(matches_query(&g, &c, "witcher"));
        assert!(matches_query(&g, &c, "巫师"));
        g.extra.remove("title_override");
        g.title = "巫师3 重制版".into();
        assert_eq!(display(&g, &c, true), "巫师3 重制版");
    }
    #[test]
    fn malformed_or_conflicting_catalog_is_rejected() {
        let mut c = serde_json::to_value(catalog()).unwrap();
        c["entries"][1]["keys"] = json!(["steam:292030"]);
        assert!(Catalog::parse(&serde_json::to_vec(&c).unwrap()).is_err());
        assert!(!valid_title("bad\u{202e}exe"));
        assert!(!valid_key("xbox:../hello"));
        let m = Manifest {
            schema: 1,
            revision: 2,
            file: "../../outside".into(),
            bytes: 100,
            sha256: "a".repeat(64),
        };
        assert!(m.validate().is_err());
    }
    #[test]
    fn bad_cache_falls_back_and_bundled_ids_are_unique() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(CACHE), "broken").unwrap();
        assert_eq!(cached(dir.path()).revision(), bundled().revision());
        assert!(bundled().len() > 1000);
        assert_eq!(
            bundled().matched(&["steam:292030".into()]).unwrap().id(),
            "Q4267401"
        );
    }
}
