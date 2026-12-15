//! Public statistics have no install authority. Never use an ID or a name
//! returned here as a path, a deployment target or a request origin.
use super::*;

pub const PAGE_SIZE: usize = 100;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Query {
    pub game: Option<String>,
    pub offset: usize,
    pub filter: String,
}

impl Query {
    pub fn detail(id: &str) -> Self {
        Self {
            game: Some(id.into()),
            ..Default::default()
        }
    }
    fn route(&self) -> Result<String> {
        let mut url = reqwest::Url::parse(ORIGIN)?;
        let mut params = url.query_pairs_mut();
        if let Some(game) = &self.game {
            ensure!(
                valid_key(game) && self.offset == 0 && self.filter.is_empty(),
                "推荐的游戏身份无效"
            );
            params.append_pair("game", game);
        } else {
            public_text(&self.filter, 120, true)?;
            ensure!(self.offset < 10_000_000, "推荐请求无效");
            params.append_pair("offset", &self.offset.to_string());
            if !self.filter.is_empty() {
                params.append_pair("q", &self.filter);
            }
        }
        drop(params);
        Ok(format!("/v1/discover?{}", url.query().unwrap_or_default()))
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct Totals {
    pub games: usize,
    pub players: usize,
    pub recipes: usize,
    pub downloads: u64,
    pub likes: u64,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameSummary {
    pub id: String,
    #[serde(default)]
    pub icon: Option<String>,
    pub rank: usize,
    pub name: String,
    pub original: String,
    pub keys: Vec<String>,
    pub players: usize,
    pub recipes: usize,
    pub downloads: u64,
    pub likes: u64,
    pub updated_at: i64,
}
impl GameSummary {
    pub fn steam_id(&self) -> Option<u32> {
        let read = |key: &str| {
            key.strip_prefix("steam:")
                .and_then(|s| s.parse::<u32>().ok())
                .filter(|id| *id > 0)
        };
        if let Some(id) = read(&self.id) {
            return Some(id);
        }
        let mut recognized = self.keys.iter().filter_map(|key| read(key));
        let first = recognized.next()?;
        recognized.all(|id| id == first).then_some(first)
    }
    pub fn covers(&self, key: &str) -> bool {
        self.id == key || self.keys.iter().any(|k| k == key)
    }
}

/// Prepare a local ranking search once per edit. Never use these matches to
/// choose a game directory or link two identities.
#[derive(Debug, Default)]
pub struct TitleFilter {
    text: String,
    program: String,
    historical: Option<String>,
}

impl TitleFilter {
    pub fn new(query: &str) -> Self {
        let text = query.trim().to_lowercase();
        if text.is_empty() {
            return Self::default();
        }
        let program = game_names::program_key(&text);
        let historical = GameIdentity::custom(text.strip_suffix(".exe").unwrap_or(&text))
            .ok()
            .map(|game| game.id);
        Self {
            text,
            program,
            historical,
        }
    }

    pub fn matches(&self, game: &GameSummary) -> bool {
        if self.text.is_empty()
            || game.id.contains(&self.text)
            || self.historical.as_deref().is_some_and(|id| game.covers(id))
        {
            return true;
        }
        for title in [&game.name, &game.original] {
            if title.to_lowercase().contains(&self.text) {
                return true;
            }
            if self.program.is_empty() || game_names::generic_program(&self.program) {
                continue;
            }
            let key = game_names::search_key(title);
            let base = game_names::program_base(&self.program);
            if key.contains(&self.program) || (base.chars().count() >= 10 && key == base) {
                return true;
            }
        }
        false
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct Player {
    pub id: String,
    pub name: String,
    pub avatar: u8,
    pub games: usize,
    pub recipes: usize,
    pub downloads: u64,
    pub likes: u64,
}
#[derive(Clone, Debug, Deserialize)]
pub struct Scheme {
    pub id: String,
    pub recipes: usize,
    pub downloads: u64,
    pub likes: u64,
}
#[derive(Clone, Debug, Deserialize)]
pub struct Pick {
    pub id: String,
    pub title: String,
    pub scheme: String,
    pub downloads: u64,
    pub likes: u64,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Board {
    pub schema: u8,
    pub game: Option<String>,
    pub totals: Totals,
    pub items: Vec<GameSummary>,
    pub players: Vec<Player>,
    pub schemes: Vec<Scheme>,
    pub graphics: Vec<Scheme>,
    pub picks: Vec<Pick>,
    pub matches: usize,
    pub next_offset: Option<usize>,
}

fn valid_key(id: &str) -> bool {
    // Directory keys include opaque aliases outside the scanner's narrower
    // identification rules. Mirror the server's read-only ID grammar.
    static KEY: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
        r"^(?:(?:steam|gog):[1-9][0-9]{0,11}|(?:epic|ea|ubisoft|xbox|battlenet|wegame|hoyo|cube|sonkwo|gog_slug|epic_slug|catalog):[a-z0-9][a-z0-9_./-]{0,159}|custom:[a-f0-9]{64})$"
    ).expect("public game identifier")
    });
    !id.contains("..") && KEY.is_match(id)
}
fn safe_label(s: &str, max: usize, allow_empty: bool) -> Result<()> {
    public_text(s, max, allow_empty)?;
    ensure!(
        !s.contains(['\r', '\n', '\t', '\u{2028}', '\u{2029}']),
        "推荐数据无效"
    );
    Ok(())
}

impl Board {
    pub fn validate(&self, query: &Query) -> Result<()> {
        let t = &self.totals;
        ensure!(
            self.schema == 1
                && self.game == query.game
                && self.items.len() <= PAGE_SIZE
                && self.players.len() <= 10
                && self.schemes.len() <= 64
                && self.picks.len() <= 10
                && self.graphics.len() <= 8
                && self.matches <= t.games
                && t.games <= t.recipes
                && t.players <= t.recipes
                && t.recipes <= 1_000_000_000
                && self.items.len() == self.matches.saturating_sub(query.offset).min(PAGE_SIZE)
                && (self.game.is_none() || t.games <= 1)
                && (self.game.is_some() || self.picks.is_empty()),
            "推荐数据无效"
        );
        let expected_next = query
            .offset
            .checked_add(PAGE_SIZE)
            .filter(|&v| v < self.matches);
        ensure!(self.next_offset == expected_next, "推荐数据无效");
        let mut ids = BTreeSet::new();
        let mut previous_rank = query.offset;
        for entry in &self.items {
            ensure!(
                valid_key(&entry.id)
                    && entry
                        .icon
                        .as_deref()
                        .is_none_or(super::game_icons::valid_hash)
                    && entry.rank > previous_rank
                    && entry.rank <= t.games
                    && (!query.filter.is_empty() || entry.rank == previous_rank + 1)
                    && ids.insert(entry.id.as_str())
                    && self.game.as_ref().is_none_or(|g| g == &entry.id)
                    && entry.keys.len() <= 24
                    && entry.keys.iter().all(|k| valid_key(k))
                    && entry.recipes > 0
                    && entry.recipes <= t.recipes
                    && entry.players > 0
                    && entry.players <= t.players
                    && entry.downloads <= t.downloads
                    && entry.likes <= t.likes
                    && entry.updated_at >= 0,
                "推荐数据无效"
            );
            previous_rank = entry.rank;
            safe_label(&entry.name, 120, false)?;
            safe_label(&entry.original, 160, true)?;
        }
        ids.clear();
        for player in &self.players {
            ensure!(
                player.id.len() == 10
                    && player.id.bytes().all(|b| b.is_ascii_hexdigit())
                    && ids.insert(player.id.as_str())
                    && player.avatar <= AVATAR_COUNT
                    && player.recipes <= t.recipes
                    && player.games <= t.games
                    && player.downloads <= t.downloads
                    && player.likes <= t.likes,
                "推荐数据无效"
            );
            safe_label(&player.name, 32, true)?;
        }
        ids.clear();
        for s in &self.schemes {
            ensure!(
                !s.id.is_empty()
                    && s.id.len() <= 100
                    && s.id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-+._".contains(&b))
                    && ids.insert(s.id.as_str())
                    && s.recipes > 0
                    && s.recipes <= t.recipes
                    && s.downloads <= t.downloads
                    && s.likes <= t.likes,
                "推荐数据无效"
            );
        }
        ensure!(
            self.schemes
                .iter()
                .try_fold(0usize, |n, s| n.checked_add(s.recipes))
                == Some(t.recipes),
            "推荐数据无效"
        );
        let mut families = BTreeSet::new();
        for s in &self.graphics {
            ensure!(
                matches!(
                    s.id.as_str(),
                    "RTX 20"
                        | "RTX 30"
                        | "RTX 40"
                        | "RTX 50"
                        | "GTX"
                        | "Radeon"
                        | "Intel Arc"
                        | "other"
                ) && families.insert(s.id.as_str())
                    && s.recipes > 0
                    && s.recipes <= t.recipes
                    && s.downloads <= t.downloads
                    && s.likes <= t.likes,
                "推荐数据无效"
            );
        }
        ensure!(
            self.graphics
                .iter()
                .try_fold(0usize, |n, s| n.checked_add(s.recipes))
                == Some(t.recipes),
            "推荐数据无效"
        );
        for p in &self.picks {
            ensure!(
                uuid::Uuid::parse_str(&p.id).is_ok()
                    && ids.contains(p.scheme.as_str())
                    && p.downloads <= t.downloads
                    && p.likes <= t.likes,
                "推荐数据无效"
            );
            safe_label(&p.title, 80, false)?;
        }
        Ok(())
    }
}

impl Client {
    pub fn discover(&self, query: &Query) -> Result<Board> {
        let snapshot: Board = self.request(Method::GET, &query.route()?, None, false)?;
        snapshot.validate(query)?;
        Ok(snapshot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloud_title_search_recognizes_old_programs_without_changing_identity() {
        let mut game: GameSummary = serde_json::from_value(json!({
            "id":"catalog:q134465660", "rank":3, "name":"白银之城", "original":"Silver Palace",
            "keys":[], "players":5, "recipes":6, "downloads":2008, "likes":33, "updatedAt":1
        }))
        .unwrap();
        for q in [
            "",
            "白银之城",
            "Silver Palace",
            "SilverPalace",
            "silver-palace",
            "SilverPalaceClient-Win64-Shipping",
            "SilverPalaceClient-Win64-Shipping.exe",
            "SilverPalaceClient64_WinGDK_Shipping.EXE",
            "catalog:q134465660",
        ] {
            assert!(TitleFilter::new(q).matches(&game), "missing {q}");
        }
        for q in [
            "SilverPalace2",
            "SilverPalaceDemo.exe",
            "Client-Win64-Shipping",
            "...",
            ".exe",
        ] {
            assert!(!TitleFilter::new(q).matches(&game), "unexpected {q}");
        }
        game.original = "Silver Palace 2".to_owned();
        assert!(!TitleFilter::new("SilverPalaceClient-Win64-Shipping").matches(&game));
        assert_eq!(game.id, "catalog:q134465660");
        assert!(game.keys.is_empty());
        game.keys
            .push(GameIdentity::custom("NGR-Win64-Shipping").unwrap().id);
        assert!(TitleFilter::new("NGR-Win64-Shipping.exe").matches(&game));
        assert!(!TitleFilter::new("NGR2-Win64-Shipping.exe").matches(&game));
    }

    #[test]
    fn directory_parameters_never_become_paths_or_headers() {
        assert_eq!(
            Query::detail("epic:a/b").route().unwrap(),
            "/v1/discover?game=epic%3Aa%2Fb"
        );
        assert!(Query::detail("steam:1&offset=33").route().is_err());
        assert!(Query::detail("epic:a/../b").route().is_err());
        assert!(Query::detail("custom:123").route().is_err());
        assert!(
            Query {
                filter: "a&game=123".into(),
                ..Default::default()
            }
            .route()
            .unwrap()
            .ends_with("q=a%26game%3D123")
        );
    }
    #[test]
    fn directory_rejects_wrong_scope_and_unsafe_data() {
        let mut board:Board=serde_json::from_value(json!({
           "schema":1,"game":null,"totals":{"games":1,"players":1,"recipes":1,"downloads":0,"likes":0},
           "items":[{"id":"steam:10","rank":1,"name":"甲","original":"Game One","keys":["gog:11"],"players":1,"recipes":1,"downloads":0,"likes":0,"updatedAt":1}],
           "players":[],"schemes":[{"id":"s","recipes":1,"downloads":0,"likes":0}],"graphics":[{"id":"other","recipes":1,"downloads":0,"likes":0}],"picks":[],"matches":1,"nextOffset":null
        })).unwrap();
        let q = Query::default();
        board.validate(&q).unwrap();
        assert_eq!(board.items[0].steam_id(), Some(10));
        let mut other = board.items[0].clone();
        other.id = "gog:11".into();
        other.keys = vec!["steam:77".into(), "steam:76".into()];
        assert_eq!(other.steam_id(), None);
        other.keys = vec!["steam:../../123".into()];
        assert_eq!(other.steam_id(), None);
        board.items[0].icon = Some("file:///bad".into());
        assert!(board.validate(&q).is_err());
        board.items[0].icon = None;
        assert!(
            TitleFilter::new("game one").matches(&board.items[0])
                && board.items[0].covers("gog:11")
        );
        assert!(board.validate(&Query::detail("gog:11")).is_err());
        board.next_offset = Some(0);
        assert!(board.validate(&q).is_err());
        board.next_offset = None;
        board.items[0].rank = 2;
        assert!(board.validate(&q).is_err());
        board.items[0].rank = 1;
        board.items[0].original = "https://untrusted.invalid".into();
        assert!(board.validate(&q).is_err());
    }
}
