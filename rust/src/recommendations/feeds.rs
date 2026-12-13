//! A reviewed game can acquire a new store ID after players have shared setups.
//! Read its existing groups without changing the game ID on a player's card.
use super::*;
use std::collections::HashSet;

impl GameIdentity {
    fn reviewed_entry<'a>(&self, names: &'a game_names::Catalog) -> Option<&'a game_names::Entry> {
        if let Some(id) = self.id.strip_prefix("catalog:") {
            names.entry(&id.to_ascii_uppercase())
        } else {
            names.matched(std::slice::from_ref(&self.id))
        }
    }

    pub fn accepts_group(&self, id: &str, names: &game_names::Catalog) -> bool {
        self.id == id
            || self
                .reviewed_entry(names)
                .is_some_and(|entry| member(entry, id))
    }
}

fn member(entry: &game_names::Entry, id: &str) -> bool {
    id.strip_prefix("catalog:")
        .is_some_and(|q| entry.id().eq_ignore_ascii_case(q))
        || entry.platform_keys().iter().any(|key| key == id)
}

/// Present one choice per reviewed title. Unreviewed identities remain separate
/// even when their display names are identical.
pub fn game_choices(
    names: &game_names::Catalog,
    online: &[GameCandidate],
    local: &[game_names::Entry],
) -> Vec<GameCandidate> {
    let mut result: Vec<GameCandidate> = Vec::new();
    let mut seen = HashSet::new();
    for hit in online
        .iter()
        .cloned()
        .chain(local.iter().filter_map(GameCandidate::from_entry))
    {
        if !seen.insert(hit.identity.id.clone()) {
            continue;
        }
        let reviewed = hit
            .identity
            .reviewed_entry(names)
            .and_then(GameCandidate::from_entry);
        let Some(mut choice) = reviewed else {
            result.push(hit);
            continue;
        };
        if let Some(previous) = result
            .iter_mut()
            .find(|c| c.identity.id == choice.identity.id)
        {
            previous.shared_count = previous.shared_count.saturating_add(hit.shared_count);
        } else {
            choice.shared_count = hit.shared_count;
            result.push(choice);
        }
    }
    result
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FeedFilter {
    Public,
    Mine,
    Reported,
}

#[derive(Clone, PartialEq, Eq)]
pub struct FeedCursor(Vec<(GameIdentity, u32)>);

#[derive(Clone)]
pub struct FeedPage {
    pub items: Vec<Card>,
    pub total: u64,
    pub next: Option<FeedCursor>,
    pub notice: Option<&'static str>,
    pub my_avatar: Option<u8>,
    pub my_profiles: Option<Box<LinkedProfiles>>,
}

fn first_routes(
    game: &GameIdentity,
    entry: &game_names::Entry,
    hits: &[GameCandidate],
) -> FeedCursor {
    let stable = format!("catalog:{}", entry.id().to_ascii_lowercase());
    let mut keys = vec![game.id.as_str(), stable.as_str()];
    if let Some(steam) = entry
        .platform_keys()
        .iter()
        .find(|id| id.starts_with("steam:"))
    {
        keys.push(steam);
    }
    // The service may know more groups, or already serve several keys together.
    // Only locally reviewed IDs may become routes, regardless of title or votes.
    for hit in hits.iter().filter(|hit| hit.shared_count > 0) {
        if let Some(id) = std::iter::once(&hit.identity.id)
            .chain(&hit.keys)
            .find(|id| member(entry, id))
        {
            keys.push(id);
        }
    }
    let mut seen = HashSet::new();
    let routes = keys
        .into_iter()
        .filter_map(|id| {
            let group = hits
                .iter()
                .find(|hit| hit.identity.id == id || hit.keys.iter().any(|k| k == id))
                .map_or(id, |hit| hit.identity.id.as_str());
            seen.insert(group).then(|| {
                (
                    GameIdentity {
                        id: id.to_owned(),
                        name: entry.chinese().to_owned(),
                    },
                    0,
                )
            })
        })
        .collect();
    FeedCursor(routes)
}

impl Client {
    /// An offline preview contains public cards only. Do not let an old cursor
    /// drive paging, or cache a private filter, a personal vote or ownership.
    pub fn cached_feeds(
        &self,
        game: &GameIdentity,
        names: &game_names::Catalog,
        catalog: &cloud::Catalog,
        sort: CardSort,
    ) -> Option<FeedPage> {
        let mut keys = vec![game.clone()];
        if let Some(entry) = game.reviewed_entry(names) {
            let stable = format!("catalog:{}", entry.id().to_ascii_lowercase());
            for key in std::iter::once(&stable)
                .chain(entry.platform_keys())
                .take(24)
            {
                if key != &game.id
                    && let Ok(identity) = GameIdentity::new(key.clone(), entry.chinese().to_owned())
                {
                    keys.push(identity);
                }
            }
        }
        let mut covered = HashSet::new();
        let mut pages = Vec::new();
        for key in keys {
            if covered.insert(key.id.clone())
                && let Some(page) = self.cached_sorted(&key, catalog, sort)
            {
                covered.extend(page.group_keys.iter().cloned());
                pages.push((key, 0, page));
            }
        }
        let mut result = merge_pages(pages, sort);
        result.next = None;
        (!result.items.is_empty()).then_some(result)
    }

    pub fn browse_feeds(
        &self,
        game: &GameIdentity,
        names: &game_names::Catalog,
        catalog: &cloud::Catalog,
        filter: FeedFilter,
        more: Option<FeedCursor>,
        sort: CardSort,
    ) -> Result<FeedPage> {
        let first = more.is_none();
        let routes = more.unwrap_or_else(|| FeedCursor(vec![(game.clone(), 0)]));
        let mut queue = std::collections::VecDeque::from(routes.0);
        let mut pages = Vec::new();
        let mut notice = None;
        let mut failed = None;
        while let Some((group, offset)) = queue.pop_front() {
            let page = match self.browse_sorted(
                &group,
                catalog,
                offset,
                filter == FeedFilter::Mine,
                filter == FeedFilter::Reported,
                sort,
            ) {
                Ok(page) => page,
                Err(e) if allows_offline_cache(&e) && first && filter == FeedFilter::Public => {
                    if let Some(page) = self.cached_sorted(&group, catalog, sort) {
                        notice = Some(offline_cache_notice(&e));
                        page
                    } else {
                        if group.id == game.id
                            && let Some(entry) = game.reviewed_entry(names)
                        {
                            queue.extend(first_routes(game, entry, &[]).0.into_iter().skip(1));
                        }
                        failed = Some(e);
                        continue;
                    }
                }
                Err(e) => return Err(e),
            };
            // Modern services describe the merged keys on the first page.
            // Skip the directory round trip only for a fully covered entry.
            // Keep the legacy discovery path for unmerged store histories.
            if first
                && group.id == game.id
                && let Some(entry) = game.reviewed_entry(names)
            {
                let stable = format!("catalog:{}", entry.id().to_ascii_lowercase());
                if !page.group_keys.contains(&game.id)
                    || !page.group_keys.contains(&stable)
                    || !entry
                        .platform_keys()
                        .iter()
                        .all(|k| page.group_keys.contains(k))
                {
                    let matches = self.search(entry.chinese()).unwrap_or_default();
                    queue.extend(
                        first_routes(game, entry, &matches)
                            .0
                            .into_iter()
                            .filter(|(g, _)| g.id != game.id && !page.group_keys.contains(&g.id)),
                    );
                }
            }
            pages.push((group, offset, page));
        }
        if let Some(e) = failed {
            if pages.is_empty() {
                return Err(e);
            }
            notice = Some("部分推荐未能加载，请刷新重试");
        }
        let mut result = merge_pages(pages, sort);
        result.notice = notice;
        if notice.is_some() {
            // Do not issue background requests from an incomplete snapshot.
            result.next = None;
        }
        Ok(result)
    }
}

// Each source uses the selected order and the same stable tie breakers. Advance only
// past the prefix actually displayed so the next global page cannot skip cards.
fn merge_pages(mut pages: Vec<(GameIdentity, u32, Page)>, sort: CardSort) -> FeedPage {
    const PAGE_SIZE: usize = 24;
    let my_avatar = pages.iter().find_map(|(_, _, page)| page.my_avatar);
    let my_profiles = pages
        .iter_mut()
        .filter_map(|(_, _, p)| p.my_profiles.take())
        .max_by_key(|p| p.revision)
        .map(Box::new);
    let mut streams = Vec::new();
    let mut rows = Vec::new();
    let mut first_ids = HashSet::new();
    let mut total = 0;
    for (game, offset, page) in pages {
        if page
            .items
            .first()
            .is_some_and(|c| !first_ids.insert(c.id.clone()))
        {
            continue; // The service has already combined these routes.
        }
        total += page.total;
        let stream = streams.len();
        streams.push((game, offset, page.items.len(), page.next_offset));
        rows.extend(page.items.into_iter().map(|card| (stream, card)));
    }
    rows.sort_by(|(_, a), (_, b)| sort.compare(a, b));
    let mut consumed = vec![0; streams.len()];
    let mut seen = HashSet::new();
    let mut items = Vec::new();
    for (stream, card) in rows {
        if !seen.contains(&card.id) && items.len() == PAGE_SIZE {
            break;
        }
        consumed[stream] += 1;
        if seen.insert(card.id.clone()) {
            items.push(card);
        }
    }
    let next: Vec<_> = streams
        .into_iter()
        .zip(consumed)
        .filter_map(|((game, offset, len, next), used)| {
            let cursor = if used < len {
                Some(offset + used as u32)
            } else {
                next
            };
            cursor.map(|n| (game, n))
        })
        .collect();
    FeedPage {
        items,
        total,
        next: (!next.is_empty()).then_some(FeedCursor(next)),
        notice: None,
        my_avatar,
        my_profiles,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recommendations::tests::{card, mock_service, online_test_client};

    const STEAM: &str = "steam:4732690";
    const LEGACY: &str = "catalog:q112049342";
    const EPIC: &str = "epic_slug:arknightsendfield-f0f167";
    const TITLE: &str = "明日方舟：终末地";

    #[test]
    fn download_order_pages_across_store_groups_and_breaks_ties_by_update() {
        let make_page = |id: &str, start: u64| {
            let items = (0..20)
                .map(|i| {
                    let mut c = card("RTX 3060", "", i);
                    c.downloads = Some(100 - i);
                    c.updated_at = start;
                    c
                })
                .collect();
            (
                identity(id),
                0,
                Page {
                    items,
                    total: 20,
                    next_offset: None,
                    group_keys: vec![],
                    my_avatar: None,
                    my_profiles: None,
                },
            )
        };
        let page = merge_pages(
            vec![make_page(STEAM, 2), make_page(LEGACY, 1)],
            CardSort::Downloads,
        );
        assert_eq!(page.total, 40);
        assert_eq!(page.items.len(), 24);
        assert_eq!(page.items[0].updated_at, 2);
        assert_eq!(page.items[1].updated_at, 1);
        assert_eq!(page.items[23].downloads, Some(89));
        assert!(page.next.unwrap().0.iter().all(|(_, offset)| *offset == 12));
    }

    fn identity(id: &str) -> GameIdentity {
        GameIdentity::new(id.into(), TITLE.into()).unwrap()
    }

    fn page(id: &str, votes: impl IntoIterator<Item = u64>) -> Page {
        let items: Vec<_> = votes
            .into_iter()
            .map(|v| {
                let mut c = card("RTX 3060", "", v);
                c.content.game = identity(id);
                c
            })
            .collect();
        Page {
            total: items.len() as u64,
            items,
            next_offset: None,
            group_keys: vec![],
            my_avatar: None,
            my_profiles: None,
        }
    }

    #[test]
    fn first_open_manual_game_recovers_exact_public_cards_without_sending_its_title() -> Result<()>
    {
        let names = game_names::bundled();
        let mut game = Game {
            exe: r"D:\Games\AzurPromilia\AzurPromilia.exe".into(),
            title: "AzurPromilia.exe".into(),
            ..Default::default()
        };
        assert!(identify(&game, &names).is_none());
        let group = manual_public_group(&game, &names).unwrap();
        assert_eq!(
            group.id,
            "custom:79f17237b601b4d74fc54801e308dc52ae558d180dad50352bb08392e4f9ceb8"
        );
        let mut cards = page(STEAM, [3, 1]);
        for card in &mut cards.items {
            card.content.game = group.clone();
        }
        let (origin, server) = mock_service(vec![(200, json!(cards))]);
        let dir = tempfile::tempdir()?;
        let client = online_test_client(dir.path(), origin);
        let found = client.browse_feeds(
            &group,
            &names,
            &cloud::bundled(),
            FeedFilter::Public,
            None,
            CardSort::Likes,
        )?;
        assert_eq!((found.total, found.items.len()), (2, 2));
        assert!(
            found
                .items
                .iter()
                .all(|c| GameLink::accepts(&game, &names, &c.content.game.id))
        );
        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 1);
        assert!(!requests[0].contains("AzurPromilia"));
        assert!(!GameLink::accepts(
            &game,
            &names,
            &GameIdentity::custom("AzurPromilia 2")?.id
        ));
        game.extra
            .insert("title_override".into(), json!("My private nickname"));
        assert!(manual_public_group(&game, &names).is_none());
        game.extra.clear();
        game.exe = "D:/Games/Client-Win64-Shipping.exe".into();
        assert_eq!(manual_public_group(&game, &names), Some(group));
        game.title = "Client-Win64-Shipping".into();
        assert!(manual_public_group(&game, &names).is_none());
        Ok(())
    }

    #[test]
    fn modern_group_opens_in_one_get_and_cached_page_drops_private_state() -> Result<()> {
        let names = game_names::bundled();
        let id = identity(STEAM);
        let entry = id.reviewed_entry(&names).unwrap();
        let mut data = page(STEAM, (1..=24).rev());
        data.group_keys = entry.platform_keys().to_vec();
        data.group_keys.push(LEGACY.into());
        data.next_offset = Some(24);
        data.items[0].liked = true;
        data.items[0].mine = true;
        data.items[0].avatar = 8;
        data.items[0].content.cpu_model = "i5-12450H".into();
        data.items[0].content.subtitle = "2K".into();
        let mut payload = json!(data);
        payload["myAvatar"] = json!(11);
        let (origin, server) = mock_service(vec![(200, payload)]);
        let dir = tempfile::tempdir()?;
        let client = online_test_client(dir.path(), origin);
        let catalog = cloud::bundled();
        let live = client.browse_feeds(
            &id,
            &names,
            &catalog,
            FeedFilter::Public,
            None,
            CardSort::Likes,
        )?;
        assert_eq!(live.items.len(), 24);
        assert!(live.next.is_some());
        let calls = server.join().unwrap();
        assert_eq!(calls.len(), 1);
        assert!(calls[0].contains("application/vnd.rtxfg.cards-v2+json"));
        assert_eq!(live.my_avatar, Some(11));
        assert!(live.items[0].mine && live.items[0].liked);
        let cached = core::read_json(&client.cache_path(STEAM), RESPONSE_LIMIT)?;
        assert!(cached.get("myAvatar").is_none());
        assert_eq!(cached["items"][0]["mine"], false);
        assert_eq!(cached["items"][0]["liked"], false);
        let mut times = vec![];
        for _ in 0..25 {
            let start = std::time::Instant::now();
            let warm = client
                .cached_feeds(&id, &names, &catalog, CardSort::Likes)
                .unwrap();
            times.push(start.elapsed().as_micros());
            assert_eq!(warm.items.len(), 24);
            assert!(warm.next.is_none());
            let card = &warm.items[0];
            assert!(!card.mine && !card.liked);
            assert_eq!(card.avatar, 8);
            assert!(card.content.card_lines().1.contains("i5-12450H"));
        }
        times.sort_unstable();
        println!(
            "24-card public cache (25 samples), median={}us p95={}us",
            times[12], times[23]
        );
        assert!(
            client
                .cached_feeds(&id, &names, &catalog, CardSort::Downloads)
                .is_none()
        );
        Ok(())
    }

    #[test]
    fn repeated_offset_does_not_start_a_scroll_loop() -> Result<()> {
        let (origin, server) =
            mock_service(vec![(200, json!({"items":[],"nextOffset":24,"total":60}))]);
        let data = tempfile::tempdir()?;
        let client = online_test_client(data.path(), origin);
        assert!(
            client
                .browse(&identity(STEAM), &cloud::bundled(), 24, false, false)
                .is_err()
        );
        assert_eq!(server.join().unwrap().len(), 1);
        Ok(())
    }

    #[test]
    fn first_open_collects_both_verified_groups_and_keeps_each_card_route() -> Result<()> {
        let names = game_names::bundled();
        let game: Game =
            serde_json::from_value(json!({"exe":"D:/Games/Endfield.exe","title":TITLE,
            "name_identity":{"keys":[STEAM]}}))?;
        let id = identify(&game, &names).unwrap();
        assert_eq!(id.id, STEAM);
        let directory = json!({"items":[
            {"id":STEAM,"name":TITLE,"keys":[STEAM],"recipes":1},
            {"id":LEGACY,"name":TITLE,"original":"Arknights: Endfield","keys":[LEGACY,EPIC],"recipes":8},
            {"id":"steam:292030","name":TITLE,"keys":["steam:292030"],"recipes":99}]});
        let (origin, server) = mock_service(vec![
            (200, json!(page(STEAM, [2]))),
            (200, directory),
            (200, json!(page(LEGACY, (3..11).rev()))),
        ]);
        let data = tempfile::tempdir()?;
        let client = online_test_client(data.path(), origin);
        let result = client.browse_feeds(
            &id,
            &names,
            &cloud::bundled(),
            FeedFilter::Public,
            None,
            CardSort::Likes,
        )?;
        assert_eq!((result.total, result.items.len()), (9, 9));
        assert!(result.next.is_none() && result.notice.is_none());
        assert!(result.items.windows(2).all(|p| p[0].likes >= p[1].likes));
        assert_eq!(
            result
                .items
                .iter()
                .filter(|c| c.content.game.id == LEGACY)
                .count(),
            8
        );
        assert!(
            result
                .items
                .iter()
                .all(|c| GameLink::accepts(&game, &names, &c.content.game.id))
        );
        assert!(!GameLink::accepts(&game, &names, "steam:292030"));
        assert!(recipe_route(&result.items[0], "vote")?.contains("catalog%3Aq112049342"));
        let calls = server.join().unwrap();
        assert!(!calls.iter().any(
            |r| r.contains("Endfield.exe") || r.to_ascii_lowercase().contains("authorization:")
        ));
        Ok(())
    }

    #[test]
    fn joined_server_is_read_once_and_unverified_names_do_not_link() {
        let names = game_names::bundled();
        let id = identity(EPIC);
        let entry = id.reviewed_entry(&names).unwrap();
        let hit = GameCandidate {
            identity: identity(LEGACY),
            keys: vec![STEAM.into(), LEGACY.into(), EPIC.into()],
            shared_count: 9,
            original: String::new(),
            platforms: vec![],
        };
        let cursors = first_routes(&id, entry, &[hit]);
        assert_eq!(cursors.0.len(), 1);
        assert_eq!(cursors.0[0].0.id, EPIC);
        assert_eq!(
            public_search_title(&names, "Arknights: Endfield").as_deref(),
            Some(TITLE)
        );
        assert!(public_search_title(&names, "D:/private/Endfield.exe").is_none());
        assert!(public_search_title(&names, "Arknights: Endfield II Remastered").is_none());
        assert!(
            !GameIdentity::custom(TITLE)
                .unwrap()
                .accepts_group(STEAM, &names)
        );
    }

    #[test]
    fn association_picker_combines_reviewed_ids_but_keeps_unverified_homonyms_separate() {
        let names = game_names::bundled();
        let mut hits: Vec<_> = [(STEAM, 1), (LEGACY, 8)]
            .into_iter()
            .map(|(id, count)| GameCandidate {
                identity: identity(id),
                keys: vec![id.to_owned()],
                original: String::new(),
                platforms: vec![],
                shared_count: count,
            })
            .collect();
        hits.push(GameCandidate {
            identity: GameIdentity::custom(TITLE).unwrap(),
            keys: vec![],
            original: String::new(),
            platforms: vec![],
            shared_count: 2,
        });
        let options = game_choices(&names, &hits, &names.search(TITLE));
        assert_eq!(options.len(), 2);
        assert_eq!(
            (&options[0].identity.id, options[0].shared_count),
            (&STEAM.to_owned(), 9)
        );
        assert_eq!(options[1].shared_count, 2);
    }

    #[test]
    fn interleaved_pages_keep_global_rank_and_advance_only_consumed_items() {
        let a = page(STEAM, (0..31).rev().map(|v| 2 * v));
        let b = page(LEGACY, (0..31).rev().map(|v| 2 * v + 1));
        let mut cursor = FeedCursor(vec![(identity(STEAM), 0), (identity(LEGACY), 0)]);
        let mut votes = vec![];
        loop {
            let pages = cursor
                .0
                .into_iter()
                .map(|(g, offset)| {
                    let p = if g.id == STEAM { &a } else { &b };
                    let end = (offset as usize + 24).min(p.items.len());
                    let part = Page {
                        items: p.items[offset as usize..end].to_vec(),
                        total: p.total,
                        next_offset: (end < p.items.len()).then_some(end as u32),
                        group_keys: vec![],
                        my_avatar: None,
                        my_profiles: None,
                    };
                    (g, offset, part)
                })
                .collect();
            let loaded = merge_pages(pages, CardSort::Likes);
            votes.extend(loaded.items.iter().map(|c| c.likes));
            let Some(next) = loaded.next else { break };
            cursor = next;
        }
        assert_eq!(votes, (0..62).rev().collect::<Vec<_>>());
        let merged = merge_pages(
            vec![(identity(STEAM), 0, b.clone()), (identity(LEGACY), 0, b)],
            CardSort::Likes,
        );
        assert_eq!(merged.total, 31);
        assert_eq!(merged.items.len(), 24);
    }

    #[test]
    #[ignore = "Read-only public recommendation service; run explicitly"]
    fn public_endfield() -> Result<()> {
        let data = tempfile::tempdir()?;
        let client = Client::new(data.path())?;
        let names = game_names::bundled();
        let catalog = cloud::bundled();
        let hits = client.search(TITLE)?;
        let routes = first_routes(
            &identity(STEAM),
            identity(STEAM).reviewed_entry(&names).unwrap(),
            &hits,
        );
        let mut ids = HashSet::new();
        for (group, _) in routes.0 {
            let mut offset = 0;
            loop {
                let page = client.browse(&group, &catalog, offset, false, false)?;
                ids.extend(page.items.into_iter().map(|c| c.id));
                let Some(next) = page.next_offset else { break };
                offset = next;
            }
        }
        let mut loaded = HashSet::new();
        let mut more = None;
        let started = std::time::Instant::now();
        loop {
            let page = client.browse_feeds(
                &identity(STEAM),
                &names,
                &catalog,
                FeedFilter::Public,
                more,
                CardSort::Likes,
            )?;
            assert!(page.notice.is_none());
            if loaded.is_empty() {
                println!(
                    "First live batch: {} cards in {:?}",
                    page.items.len(),
                    started.elapsed()
                );
            }
            loaded.extend(page.items.into_iter().map(|c| c.id));
            more = page.next;
            if more.is_none() {
                break;
            }
        }
        assert!(!ids.is_empty());
        assert_eq!(loaded, ids);
        println!("Verified {} distinct public setups.", loaded.len());
        Ok(())
    }
}
