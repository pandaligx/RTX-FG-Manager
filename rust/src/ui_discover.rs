//! Public rankings. Only the existing, game-scoped recipe window can apply a plan.
use super::*;
use gpui::assets::IconName as Glyph;
use gpui_component::chart::PieChart;
use rtx_fg_manager::recommendations::{
    self as rec,
    discover::{Board, GameSummary, PAGE_SIZE, Query},
};
use std::sync::Arc;

struct Loaded {
    board: Board,
    offset: usize,
    at: Instant,
    time: String,
}

pub(super) struct Discovery {
    pub(super) search: Entity<InputState>,
    _watch: Subscription,
    query: Query,
    overview: Option<Loaded>,
    detail: Option<Loaded>,
    loading: bool,
    failed: bool,
    by_gpu: bool,
    generation: u64,
    overview_scroll: ScrollHandle,
    local: HashMap<String, String>,
    artwork: HashMap<String, Arc<RenderImage>>,
    steam_art: HashMap<u32, Option<Arc<RenderImage>>>,
    art_queue: std::collections::VecDeque<String>,
    loading_art: bool,
}

impl Discovery {
    pub(super) fn new(hint: String, window: &mut Window, cx: &mut Context<Manager>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let watch = cx.subscribe(&search, |owner, state, event, cx| {
            if matches!(event, InputEvent::Change) && owner.discovery.query.game.is_none() {
                owner.discovery.overview_scroll = ScrollHandle::new();
                let value = state
                    .read(cx)
                    .value()
                    .trim()
                    .chars()
                    .take(120)
                    .collect::<String>();
                if !owner.discovery.query.filter.is_empty()
                    || owner
                        .discovery
                        .overview
                        .as_ref()
                        .is_some_and(|loaded| loaded.board.totals.games > PAGE_SIZE)
                {
                    owner.discovery.query = Query {
                        filter: value,
                        ..Default::default()
                    };
                    owner.fetch_discovery(true, cx);
                }
                cx.notify();
            }
        });
        Self {
            search,
            _watch: watch,
            query: Query::default(),
            overview: None,
            detail: None,
            loading: false,
            failed: false,
            by_gpu: false,
            generation: 0,
            overview_scroll: ScrollHandle::new(),
            local: HashMap::new(),
            artwork: HashMap::new(),
            steam_art: HashMap::new(),
            art_queue: Default::default(),
            loading_art: false,
        }
    }

    fn current(&self) -> Option<&Loaded> {
        if self.query.game.is_some() {
            self.detail.as_ref()
        } else {
            self.overview.as_ref()
        }
    }

    pub(super) fn has_data(&self) -> bool {
        self.current()
            .is_some_and(|entry| entry.board.totals.recipes > 0)
    }

    // A library may contain two copies of the same game. Only attach a shortcut
    // to a unique target. Always re-resolve the target when the user clicks.
    fn index(c: &Controller) -> HashMap<String, String> {
        let mut local = HashMap::new();
        for g in &c.games {
            let Some(primary) = rec::identify(g, &c.game_names)
                .or_else(|| rec::manual_public_group(g, &c.game_names))
            else {
                continue;
            };
            let secondary = rec::GameLink::saved(g, &primary).map(|pair| pair.historical.id);
            for id in std::iter::once(primary.id).chain(secondary) {
                local
                    .entry(id)
                    .and_modify(|path: &mut String| {
                        if path != &g.exe {
                            path.clear();
                        }
                    })
                    .or_insert_with(|| g.exe.clone());
            }
        }
        local
    }

    fn target<'a>(local: &'a HashMap<String, String>, game: &GameSummary) -> Option<&'a str> {
        let mut candidates = std::iter::once(&game.id)
            .chain(&game.keys)
            .filter_map(|id| local.get(id));
        let first = candidates.next()?;
        (!first.is_empty() && candidates.all(|path| path == first)).then_some(first.as_str())
    }
}

fn number(value: u64) -> String {
    let s = value.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn colors(cx: &App) -> [Hsla; 5] {
    let t = cx.theme();
    // Some Kit themes use five adjacent shades for a sequential scale.
    // Separate categories need hue as well as luminance contrast.
    [t.blue, t.green, t.magenta, t.yellow, t.cyan]
}

fn brand(id: &str) -> &str {
    match id {
        "dlssg-transfusion-1.4.5.3" => "RTX Encore",
        "rtx40mfg-1.3.3-hf2" => "MFG Unlocker",
        "mfg-unlocker-1.6.1-compat" => "MFG Unlocker 1.6.1",
        "optiscaler-nr-presr-mfg" => "OptiScaler NR",
        "upstream-0.3.5-310-9" => "Dlssg_for_sm86",
        "dlssg-0.4.2-stock-compat" => "Dlssg 0.4.2",
        "native-0.2.6-stable" => "Dlssg 0.2.6",
        "rtxfg-0.3.5-dx12-vulkan" => "Dlssg 0.3.5 Vulkan",
        "rtxfg-0.4.1-dx12-vulkan" => "Dlssg Vulkan",
        "anr-fg" => "ANR FG",
        "pipotoufik-mfg-vulkan-sm86-7" => "MFG Vulkan",
        "pipo-sm86-10" => "Dlssg MFG",
        _ => id,
    }
}

fn panel(cx: &App) -> Div {
    div()
        .v_flex()
        .min_w_0()
        .min_h_0()
        .rounded_lg()
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().background)
        .overflow_hidden()
}

fn heading(icon: Glyph, label: SharedString, cx: &App) -> Div {
    div()
        .h_flex()
        .gap_2()
        .min_w_0()
        .child(
            Icon::new(icon)
                .size_4()
                .text_color(cx.theme().muted_foreground),
        )
        .child(div().font_semibold().truncate().child(label))
}

fn tile(game: &GameSummary, image: Option<Arc<RenderImage>>, side: f32, cx: &App) -> Div {
    let key = game.id.bytes().fold(0u32, |hash, b| {
        hash.wrapping_mul(31).wrapping_add(u32::from(b))
    });
    let tint = colors(cx)[(key % 5) as usize];
    div()
        .h_flex()
        .items_center()
        .justify_center()
        .size(rems(side))
        .flex_shrink_0()
        .rounded_md()
        .overflow_hidden()
        .when_some(image.clone(), |d, image| {
            d.bg(cx.theme().muted)
                .child(img(image).size_full().object_fit(ObjectFit::Contain))
        })
        .when(image.is_none(), |d| {
            d.bg(tint.opacity(0.15))
                .text_color(tint)
                .child(Icon::new(GAME_ICON).size(rems(side * 0.62)))
        })
}

impl Manager {
    pub(super) fn open_discovery(&mut self, cx: &mut Context<Self>) {
        self.c.page = 1;
        self.search_open = false;
        self.discovery.local = Discovery::index(&self.c);
        if !self.discovery.loading
            && (self.discovery.failed
                || self
                    .discovery
                    .current()
                    .is_none_or(|loaded| loaded.at.elapsed() > Duration::from_secs(60)))
        {
            self.fetch_discovery(false, cx);
        }
    }

    fn fetch_discovery(&mut self, debounce: bool, cx: &mut Context<Self>) {
        self.discovery.generation += 1;
        let request = self.discovery.generation;
        let query = self
            .discovery
            .query
            .game
            .as_deref()
            .map(Query::detail)
            .unwrap_or_else(|| self.discovery.query.clone());
        let data = self.c.data.clone();
        let client = self.account.read(cx).client.clone();
        let fixture = self.c.smoke.as_ref().map(|_| {
            self.c.state["smoke_discover"][query.game.as_deref().unwrap_or("all")].clone()
        });
        self.discovery.loading = true;
        self.discovery.failed = false;
        cx.notify();
        cx.spawn(async move |this, cx| {
            if debounce {
                smol::Timer::after(Duration::from_millis(280)).await;
                if !this
                    .update(cx, |owner, _| {
                        owner.discovery.generation == request && !owner.c.closing
                    })
                    .unwrap_or(false)
                {
                    return;
                }
            }
            let result = smol::unblock(move || -> Result<Board> {
                if let Some(json) = fixture {
                    let board: Board = serde_json::from_value(json)?;
                    board.validate(&query)?;
                    return Ok(board);
                }
                match client {
                    Some(client) => client,
                    None => rec::Client::new(&data)?,
                }
                .discover(&query)
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                let view = &mut this.discovery;
                if view.generation != request || this.c.closing {
                    return;
                }
                view.loading = false;
                match result {
                    Ok(board) => {
                        for p in &board.players {
                            avatars::preload(p.avatar, &p.id, cx);
                        }
                        let entry = Some(Loaded {
                            board,
                            offset: view.query.offset,
                            at: Instant::now(),
                            time: chrono::Local::now().format("%H:%M").to_string(),
                        });
                        if view.query.game.is_some() {
                            view.detail = entry;
                        } else {
                            view.overview = entry;
                        }
                        this.queue_game_icons(cx);
                    }
                    Err(e) => {
                        view.failed = true;
                        this.c.log(&format!("Cloud rankings: {e}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    // Never stall the list for thumbnails. Keep the current overview and
    // detail only, and never apply a response by row number or display name.
    fn queue_game_icons(&mut self, cx: &mut Context<Self>) {
        let view = &mut self.discovery;
        let mut wanted = std::collections::HashSet::new();
        let mut queue = std::collections::VecDeque::new();
        for board in view.detail.iter().chain(&view.overview) {
            for game in &board.board.items {
                let Some(hash) = &game.icon else { continue };
                if wanted.insert(hash.clone())
                    && !view.artwork.contains_key(hash)
                    && Discovery::target(&view.local, game)
                        .and_then(|exe| self.c.icons.get(exe))
                        .is_none_or(Option::is_none)
                {
                    queue.push_back(hash.clone());
                }
            }
        }
        view.artwork.retain(|k, _| wanted.contains(k));
        view.art_queue = queue;
        self.fetch_game_icons(cx);
        self.load_library_art(cx);
    }

    fn load_library_art(&mut self, cx: &mut Context<Self>) {
        let view = &mut self.discovery;
        let needed = view
            .detail
            .iter()
            .chain(&view.overview)
            .flat_map(|list| &list.board.items)
            .filter(|g| {
                g.icon.is_none()
                    && Discovery::target(&view.local, g)
                        .and_then(|exe| self.c.icons.get(exe))
                        .is_none_or(Option::is_none)
            })
            .filter_map(GameSummary::steam_id)
            .collect::<std::collections::BTreeSet<_>>();
        view.steam_art.retain(|id, _| needed.contains(id));
        let ids: Vec<_> = needed
            .into_iter()
            .filter(|id| !view.steam_art.contains_key(id))
            .collect();
        if ids.is_empty() {
            return;
        }
        for id in &ids {
            view.steam_art.insert(*id, None);
        }
        cx.spawn(async move |this, cx| {
            let icons = smol::unblock(move || {
                ids.into_iter()
                    .filter_map(|id| {
                        let mut image = crate::steam_artwork::cached_app_icon(id)?;
                        if image.width() > 96 {
                            image = image::imageops::resize(
                                &image,
                                96,
                                96,
                                image::imageops::FilterType::Lanczos3,
                            );
                        }
                        for p in image.pixels_mut() {
                            p.0.swap(0, 2);
                        }
                        Some((id, image))
                    })
                    .collect::<Vec<_>>()
            })
            .await;
            let _ = this.update(cx, |owner, cx| {
                if owner.c.closing {
                    return;
                }
                for (id, image) in icons {
                    if let Some(slot) = owner.discovery.steam_art.get_mut(&id) {
                        *slot = Some(Arc::new(RenderImage::new(vec![image::Frame::new(image)])));
                    }
                }
                if owner.c.page == 1 {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn fetch_game_icons(&mut self, cx: &mut Context<Self>) {
        use rec::game_icons;
        let view = &mut self.discovery;
        if self.c.closing || view.loading_art || view.art_queue.is_empty() {
            return;
        }
        view.loading_art = true;
        let n = view.art_queue.len().min(game_icons::BATCH);
        let batch = view.art_queue.drain(..n).collect::<Vec<_>>();
        let data = self.c.data.clone();
        let client = self.account.read(cx).client.clone();
        let fixture = self
            .c
            .smoke
            .as_ref()
            .map(|_| self.c.state["smoke_discover_icons"].clone());
        cx.spawn(async move |this, cx| {
            let images = smol::unblock(move || -> Result<_> {
                if let Some(values) = fixture {
                    return Ok(game_icons::preview(&batch, &values));
                }
                match client {
                    Some(client) => client,
                    None => rec::Client::new(&data)?,
                }
                .discover_icons(&batch)
            })
            .await;
            let _ = this.update(cx, |owner, cx| {
                let view = &mut owner.discovery;
                view.loading_art = false;
                if owner.c.closing {
                    return;
                }
                // Optional artwork must not turn a successful ranking into an error page.
                let Ok(images) = images else {
                    view.art_queue.clear();
                    return;
                };
                for (hash, thumb) in images {
                    if !view
                        .overview
                        .iter()
                        .chain(&view.detail)
                        .any(|b| b.board.items.iter().any(|g| g.icon.as_ref() == Some(&hash)))
                    {
                        continue;
                    }
                    view.art_queue.retain(|id| id != &hash);
                    view.artwork.insert(
                        hash,
                        Arc::new(RenderImage::new(vec![image::Frame::new(thumb.into_bgra())])),
                    );
                }
                owner.fetch_game_icons(cx);
                if owner.c.page == 1 {
                    cx.notify();
                }
            });
        })
        .detach();
    }
    fn game_label<'a>(&self, game: &'a GameSummary) -> &'a str {
        if self.c.tr.language != "zh-CN" && !game.original.is_empty() {
            &game.original
        } else {
            &game.name
        }
    }

    fn game_tile(&self, game: &GameSummary, side: f32, cx: &App) -> Div {
        let image = Discovery::target(&self.discovery.local, game)
            .and_then(|exe| self.c.icons.get(exe))
            .and_then(Clone::clone)
            .or_else(|| self.discovery.artwork.get(game.icon.as_ref()?).cloned())
            .or_else(|| {
                self.discovery
                    .steam_art
                    .get(&game.steam_id()?)
                    .cloned()
                    .flatten()
            });
        tile(game, image, side, cx)
    }

    fn stat(&self, icon: Glyph, label: &str, n: u64, tint: Hsla, cx: &App) -> Div {
        div()
            .h_flex()
            .flex_1()
            .min_w_0()
            .gap_3()
            .px_3()
            .child(
                div()
                    .h_flex()
                    .justify_center()
                    .rounded_lg()
                    .size(rems(2.6))
                    .flex_shrink_0()
                    .bg(tint.opacity(0.12))
                    .child(Icon::new(icon).size_5().text_color(tint)),
            )
            .child(
                div()
                    .v_flex()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .truncate()
                            .child(self.t(label)),
                    )
                    .child(div().text_xl().font_semibold().truncate().child(number(n))),
            )
    }

    fn metrics(&self, b: &Board, narrow: bool, cx: &App) -> Div {
        let t = &b.totals;
        let palette = colors(cx);
        let count = if b.game.is_some() {
            (Glyph::ThumbsUp, "获得点赞", t.likes)
        } else {
            (GAME_ICON, "收录游戏", t.games as u64)
        };
        let rule = || {
            div()
                .w(px(1.))
                .h(rems(2.))
                .flex_shrink_0()
                .bg(cx.theme().border)
        };
        panel(cx)
            .flex_shrink_0()
            .py_3()
            .gap_2()
            .when(!narrow, |d| d.h_flex())
            .child(
                div()
                    .h_flex()
                    .min_w_0()
                    .when(!narrow, |d| d.flex_1())
                    .child(self.stat(
                        Glyph::CloudDownload,
                        "累计安装",
                        t.downloads,
                        palette[0],
                        cx,
                    ))
                    .child(rule())
                    .child(self.stat(Glyph::Layers, "公开方案", t.recipes as u64, palette[1], cx)),
            )
            .when(!narrow, |d| d.child(rule()))
            .child(
                div()
                    .h_flex()
                    .min_w_0()
                    .when(!narrow, |d| d.flex_1())
                    .child(self.stat(count.0, count.1, count.2, palette[2], cx))
                    .child(rule())
                    .child(self.stat(
                        Glyph::UsersRound,
                        "分享玩家",
                        t.players as u64,
                        palette[3],
                        cx,
                    )),
            )
    }

    fn game_ranking(&self, b: &Board, stack: bool, cx: &Context<Self>) -> Div {
        let t = cx.theme();
        let state = &self.discovery;
        let filter = state.search.read(cx).value().trim().to_lowercase();
        let first = b.items.first().map_or(0, |r| r.downloads).max(1);
        let mut rows = div()
            .id("discover-games")
            .v_flex()
            .gap_1()
            .px_2()
            .pb_2()
            .flex_1()
            .min_h_0()
            .track_scroll(&state.overview_scroll)
            .overflow_y_scroll();
        let mut count = 0;
        for (i, g) in b
            .items
            .iter()
            .enumerate()
            .filter(|(_, g)| g.matches(&filter))
        {
            let name = self.game_label(g).to_owned();
            let id = g.id.clone();
            let rank = g.rank;
            let color = t.chart_1;
            let sub = format!(
                "{}  {}     {}  {}",
                number(g.recipes as u64),
                self.t("方案"),
                number(g.likes),
                self.t("点赞")
            );
            let text = format!(
                "{}   {}   {} {}",
                name,
                sub,
                self.t("安装次数"),
                number(g.downloads)
            );
            let label = div()
                .h_flex()
                .gap_3()
                .w_full()
                .min_w_0()
                .child(rank_label(rank, cx))
                .child(self.game_tile(g, 2.45, cx))
                .child(
                    div()
                        .v_flex()
                        .min_w_0()
                        .flex_1()
                        .gap_1()
                        .child(div().truncate().child(name))
                        .child(
                            div()
                                .h_flex()
                                .gap_1()
                                .text_xs()
                                .text_color(t.muted_foreground)
                                .child(Icon::new(Glyph::Layers).size_3())
                                .child(number(g.recipes as u64))
                                .child(Icon::new(Glyph::ThumbsUp).size_3().ml_2())
                                .child(number(g.likes)),
                        ),
                )
                .child(
                    div()
                        .v_flex()
                        .gap_1p5()
                        .items_end()
                        .flex_shrink_0()
                        .w(rems(5.6))
                        .child(div().font_semibold().child(number(g.downloads)))
                        .child(
                            div()
                                .rounded_full()
                                .h(px(4.))
                                .w_full()
                                .bg(t.muted)
                                .overflow_hidden()
                                .child(
                                    div()
                                        .rounded_full()
                                        .h_full()
                                        .w(relative(
                                            (g.downloads as f32 / first as f32).clamp(0., 1.),
                                        ))
                                        .bg(color),
                                ),
                        ),
                )
                .child(
                    Icon::new(IconName::ChevronRight)
                        .size_3p5()
                        .text_color(t.muted_foreground),
                );
            rows = rows.child(
                Button::new(("discover-game", i))
                    .ghost()
                    .small()
                    .focus_ring(crate::ui_focus::visible(cx))
                    .h(rems(3.82))
                    .px_2()
                    .w_full()
                    .flex_shrink_0()
                    .accessibility_label(text.clone())
                    .tooltip(text)
                    .child(label)
                    .on_click(cx.listener(move |owner, _, _, cx| {
                        owner.discovery.detail = None;
                        owner.discovery.query.game = Some(id.clone());
                        owner.fetch_discovery(false, cx);
                    })),
            );
            count += 1;
        }
        if count == 0 {
            rows = rows.child(
                div()
                    .px_3()
                    .py_6()
                    .text_color(t.muted_foreground)
                    .child(self.t(if state.loading {
                        "正在加载…"
                    } else {
                        "没有匹配的游戏"
                    })),
            );
        }
        let more = b.next_offset;
        let offset = state.overview.as_ref().map_or(0, |loaded| loaded.offset);
        let prev = offset.checked_sub(PAGE_SIZE);
        panel(cx)
            .flex_1()
            .when(stack, |d| d.flex_none().h(rems(24.)))
            .child(
                div()
                    .h_flex()
                    .px_4()
                    .py_3()
                    .justify_between()
                    .gap_3()
                    .child(heading(GAME_ICON, self.t("热门游戏"), cx))
                    .child(
                        div().w(rems(12.)).min_w_0().child(
                            Input::new(&state.search).small().cleanable(true).prefix(
                                Icon::new(IconName::Search)
                                    .size_3p5()
                                    .text_color(t.muted_foreground),
                            ),
                        ),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .justify_between()
                    .px_4()
                    .pb_2()
                    .text_xs()
                    .text_color(t.muted_foreground)
                    .child(self.t("游戏"))
                    .child(div().mr_5().child(self.t("安装次数"))),
            )
            .child(rows)
            .when(prev.is_some() || more.is_some(), |d| {
                d.child(
                    div()
                        .h_flex()
                        .justify_center()
                        .py_1()
                        .gap_2()
                        .child(self.page_turn(0, prev, cx))
                        .child(format!(
                            "{} / {}",
                            offset / PAGE_SIZE + 1,
                            b.matches.div_ceil(PAGE_SIZE).max(1)
                        ))
                        .child(self.page_turn(1, more, cx)),
                )
            })
    }

    fn page_turn(&self, index: usize, offset: Option<usize>, cx: &Context<Self>) -> Button {
        let label = self.t(if index == 0 { "上一页" } else { "下一页" });
        Button::new(("discover-turn", index))
            .small()
            .ghost()
            .icon(if index == 0 {
                IconName::ChevronLeft
            } else {
                IconName::ChevronRight
            })
            .disabled(self.discovery.loading || offset.is_none())
            .accessibility_label(label.clone())
            .tooltip(label)
            .on_click(cx.listener(move |owner, _, _, cx| {
                if let Some(offset) = offset {
                    owner.discovery.query.offset = offset;
                    owner.discovery.overview_scroll = ScrollHandle::new();
                    owner.fetch_discovery(false, cx);
                }
            }))
    }

    fn visit_build(
        &mut self,
        game: &GameSummary,
        pick: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = Discovery::index(&self.c);
        if self.c.smoke.is_some() {
            // Fixture IDs are synthetic. Never send them to a production service.
            self.c.notice = Some(self.c.text("示例数据"));
        } else if let Some(exe) = Discovery::target(&index, game) {
            self.recommendations_at(exe.to_owned(), false, pick, window, cx);
        } else {
            self.c.notice = Some(self.c.text("请在游戏库中选择对应游戏"));
        }
        cx.notify();
    }

    fn plan_ranking(&self, b: &Board, stack: bool, cx: &Context<Self>) -> Div {
        let t = cx.theme();
        let mut group = panel(cx)
            .flex_1()
            .when(stack, |d| d.flex_none())
            .p_4()
            .gap_3();
        let Some(g) = b.items.first() else {
            return group.child(self.t("暂无公开方案"));
        };
        let shortcut = Discovery::target(&self.discovery.local, g).is_some();
        let game = g.clone();
        group = group.child(
            div()
                .h_flex()
                .w_full()
                .gap_3()
                .child(self.game_tile(g, 2.9, cx))
                .child(
                    div()
                        .v_flex()
                        .min_w_0()
                        .flex_1()
                        .gap_0p5()
                        .child(
                            div()
                                .text_base()
                                .font_semibold()
                                .truncate()
                                .child(self.game_label(g).to_owned()),
                        )
                        .when(!g.original.is_empty() && g.original != g.name, |d| {
                            d.child(
                                div()
                                    .text_xs()
                                    .text_color(t.muted_foreground)
                                    .truncate()
                                    .child(if self.c.tr.language == "zh-CN" {
                                        g.original.clone()
                                    } else {
                                        g.name.clone()
                                    }),
                            )
                        }),
                )
                .when(shortcut, |d| {
                    d.child(
                        Button::new("discover-open")
                            .small()
                            .primary()
                            .icon(Icon::new(Glyph::ArrowUpRight).size_4())
                            .tooltip(self.t("查看玩家方案"))
                            .accessibility_label(self.t("查看玩家方案"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.visit_build(&game, None, window, cx);
                            })),
                    )
                }),
        );
        group = group.child(div().h(px(1.)).bg(t.border).w_full()).child(
            div()
                .h_flex()
                .justify_between()
                .child(heading(Glyph::Layers, self.t("热门方案"), cx))
                .child(
                    div()
                        .text_xs()
                        .when(shortcut, |d| d.mr_9())
                        .text_color(t.muted_foreground)
                        .child(self.t("安装次数")),
                ),
        );
        let mut plans = div()
            .id("discover-picks")
            .v_flex()
            .min_h_0()
            .gap_1()
            .when(!stack, |d| d.flex_1().overflow_y_scroll());
        for (i, p) in b.picks.iter().enumerate() {
            let tip = p.title.clone();
            plans = plans.child(
                div()
                    .id(("discover-plan", i))
                    .h_flex()
                    .w_full()
                    .gap_3()
                    .py_2()
                    .flex_shrink_0()
                    .child(rank_label(i + 1, cx))
                    .child(
                        div()
                            .v_flex()
                            .gap_1()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().child(p.title.clone()))
                            .child(
                                div()
                                    .h_flex()
                                    .gap_2()
                                    .text_xs()
                                    .text_color(t.muted_foreground)
                                    .child(div().truncate().child(brand(&p.scheme).to_owned()))
                                    .child(Icon::new(Glyph::ThumbsUp).size_3())
                                    .child(number(p.likes)),
                            ),
                    )
                    .child(div().font_semibold().child(number(p.downloads)))
                    .when(shortcut, |d| {
                        let game = g.clone();
                        let id = p.id.clone();
                        d.child(
                            Button::new(("discover-view", i))
                                .small()
                                .ghost()
                                .icon(IconName::ChevronRight)
                                .focus_ring(crate::ui_focus::visible(cx))
                                .tooltip(self.t("查看完整方案"))
                                .accessibility_label(format!(
                                    "{} {}",
                                    self.t("查看完整方案"),
                                    p.title
                                ))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.visit_build(&game, Some(id.clone()), window, cx)
                                })),
                        )
                    })
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)),
            );
        }
        group.child(plans).when(!shortcut, |d| {
            d.child(
                div()
                    .text_xs()
                    .text_color(t.muted_foreground)
                    .child(self.t("在游戏库中添加或选择这款游戏，即可应用玩家方案。")),
            )
        })
    }

    fn breakdown(&self, b: &Board, compact: bool, cx: &Context<Self>) -> Div {
        let palette = colors(cx);
        let gpu = self.discovery.by_gpu;
        let source = if gpu { &b.graphics } else { &b.schemes };
        let mut series: Vec<_> = source
            .iter()
            .filter(|s| s.id != "other")
            .take(5)
            .enumerate()
            .map(|(i, s)| {
                (
                    SharedString::from(brand(&s.id).to_owned()),
                    s.recipes,
                    palette[i],
                )
            })
            .collect();
        if source.len() > series.len() {
            series.truncate(4);
            let other = b
                .totals
                .recipes
                .saturating_sub(series.iter().map(|s| s.1).sum());
            series.push((self.t("其他"), other, palette[4]));
        }
        let mut legend = div().flex_1().min_w_0().v_flex().gap_2();
        for (i, (label, count, color)) in series.iter().enumerate() {
            let tip = format!("{}   {} {}", label, number(*count as u64), self.t("方案"));
            legend = legend.child(
                div()
                    .id(("discover-legend", i))
                    .h_flex()
                    .gap_2()
                    .w_full()
                    .child(div().size_2().rounded_full().bg(*color).flex_shrink_0())
                    .child(
                        div()
                            .text_xs()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(label.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "{:.0}%",
                                100. * (*count as f64) / b.totals.recipes.max(1) as f64
                            )),
                    )
                    .when(!compact, |d| {
                        d.child(
                            div()
                                .text_xs()
                                .w(rems(2.4))
                                .text_right()
                                .font_semibold()
                                .child(number(*count as u64)),
                        )
                    })
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)),
            );
        }
        let title = self.t(if gpu { "显卡分布" } else { "方案分布" });
        let chart = PieChart::new(series)
            .id("discover-donut")
            .name(title.clone())
            .accessibility_label(title.clone())
            .appear(!cx.reduce_motion())
            .appear_key((b.game.clone(), b.totals.recipes, gpu))
            .value(|s| s.1 as f32)
            .inner_radius_ratio(0.76)
            .pad_angle(if source.len() > 1 { 0.035 } else { 0. })
            .color(|s| s.2)
            .tooltip_name(|s| s.0.clone())
            .tooltip_value(|s, _, _| number(s.1 as u64).into());
        let toggle = |by_gpu: bool, glyph: Glyph, text: &str| {
            Button::new(("discover-breakdown", usize::from(by_gpu)))
                .small()
                .ghost()
                .selected(gpu == by_gpu)
                .icon(Icon::new(glyph).size_4())
                .tooltip(self.t(text))
                .accessibility_label(self.t(text))
                .on_click(cx.listener(move |owner, _, _, cx| {
                    owner.discovery.by_gpu = by_gpu;
                    cx.notify();
                }))
        };
        panel(cx)
            .p_4()
            .gap_2()
            .flex_shrink_0()
            .child(
                div()
                    .h_flex()
                    .justify_between()
                    .child(heading(Glyph::ChartPie, title, cx))
                    .child(
                        div()
                            .h_flex()
                            .gap_1()
                            .child(toggle(false, Glyph::Layers, "方案分布"))
                            .child(toggle(true, Glyph::Gpu, "显卡分布")),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .gap_4()
                    .w_full()
                    .child(
                        div()
                            .relative()
                            .size(rems(if compact { 7.25 } else { 8.5 }))
                            .flex_shrink_0()
                            .child(chart)
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .v_flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        div()
                                            .text_lg()
                                            .font_semibold()
                                            .child(number(b.totals.recipes as u64)),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(self.t("方案")),
                                    ),
                            ),
                    )
                    .child(legend),
            )
    }

    fn contributors(&self, b: &Board, stack: bool, cx: &App) -> Div {
        let t = cx.theme();
        let mut rows = div()
            .id("discover-authors")
            .v_flex()
            .min_h_0()
            .px_4()
            .pb_2()
            .when(!stack, |d| d.flex_1().overflow_y_scroll());
        for (i, p) in b.players.iter().enumerate() {
            let name = if p.name.is_empty() {
                format!("{} {}", self.t("玩家"), &p.id[..5])
            } else {
                p.name.clone()
            };
            let tip = format!(
                "{}   {} {}   {} {}   {} {}",
                name,
                number(p.recipes as u64),
                self.t("方案"),
                number(p.likes),
                self.t("点赞"),
                number(p.downloads),
                self.t("安装次数")
            );
            rows = rows.child(
                div()
                    .id(("discover-profile", i))
                    .h_flex()
                    .gap_2()
                    .h(rems(3.))
                    .w_full()
                    .flex_shrink_0()
                    .child(rank_label(i + 1, cx))
                    .child(avatars::still(
                        p.avatar,
                        &p.id,
                        ("discover-avatar", i),
                        1.95,
                        cx,
                    ))
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    .child(
                        div()
                            .h_flex()
                            .gap_1()
                            .text_xs()
                            .text_color(t.muted_foreground)
                            .child(Icon::new(Glyph::Layers).size_3())
                            .child(number(p.recipes as u64)),
                    )
                    .child(
                        div()
                            .text_right()
                            .w(rems(4.5))
                            .font_semibold()
                            .child(number(p.downloads)),
                    )
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)),
            );
        }
        panel(cx)
            .when(!stack, |d| d.flex_1())
            .when(stack, |d| d.flex_shrink_0())
            .child(
                div()
                    .h_flex()
                    .px_4()
                    .py_3()
                    .justify_between()
                    .child(heading(Glyph::Trophy, self.t("玩家排行"), cx))
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.muted_foreground)
                            .child(self.t("安装次数")),
                    ),
            )
            .child(rows)
    }

    pub(super) fn discover_page(&self, window: &Window, cx: &Context<Self>) -> AnyElement {
        let state = &self.discovery;
        let width =
            (f32::from(window.viewport_size().width) - self.layout(window).nav) / self.scale();
        let height = f32::from(window.viewport_size().height) / self.scale();
        let narrow = width < 620.;
        let stack = width < 825. || height < 575.;
        let t = cx.theme();
        let detail = state.query.game.is_some();
        let mut page = div()
            .id("discover-page")
            .v_flex()
            .gap_3()
            .p_4()
            .min_h_0()
            .size_full()
            .when(stack, |d| d.overflow_y_scroll());
        let loaded = state.current();
        let status = if state.failed {
            self.t(if loaded.is_some() {
                "刷新失败，保留上次数据"
            } else {
                "暂时无法加载榜单"
            })
        } else if state.loading {
            self.t("正在加载…")
        } else if let Some(loaded) = loaded {
            format!("{} {}", self.t("更新于"), loaded.time).into()
        } else {
            SharedString::default()
        };
        page = page.child(
            div()
                .h_flex()
                .w_full()
                .flex_shrink_0()
                .gap_2()
                .when(detail, |d| {
                    d.child(
                        Button::new("discover-return")
                            .small()
                            .ghost()
                            .icon(IconName::ChevronLeft)
                            .accessibility_label(self.t("返回全部游戏"))
                            .tooltip(self.t("返回全部游戏"))
                            .on_click(cx.listener(|owner, _, _, cx| {
                                let state = &mut owner.discovery;
                                state.generation += 1;
                                state.query.game = None;
                                state.loading = false;
                                state.failed = false;
                                state.detail = None;
                                owner.open_discovery(cx);
                                cx.notify();
                            })),
                    )
                })
                .child(
                    div()
                        .text_lg()
                        .font_semibold()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(self.t(if detail {
                            "游戏详情"
                        } else {
                            "云端方案"
                        })),
                )
                .when(self.c.smoke.is_some(), |d| {
                    d.child(
                        div()
                            .text_xs()
                            .text_color(t.warning)
                            .child(self.t("示例数据")),
                    )
                })
                .when(!narrow, |d| {
                    d.child(
                        div()
                            .text_xs()
                            .text_color(if state.failed {
                                t.warning
                            } else {
                                t.muted_foreground
                            })
                            .child(status.clone()),
                    )
                })
                .child(
                    Button::new("discover-refresh")
                        .small()
                        .ghost()
                        .icon(IconName::RefreshCw)
                        .disabled(state.loading)
                        .tooltip(self.t("刷新"))
                        .accessibility_label(self.t("刷新"))
                        .on_click(cx.listener(|owner, _, _, cx| {
                            owner.discovery.local = Discovery::index(&owner.c);
                            owner.fetch_discovery(false, cx);
                        })),
                ),
        );
        if let Some(board) = loaded.map(|v| &v.board).filter(|b| b.totals.recipes > 0) {
            if narrow && state.failed {
                page = page.child(div().text_xs().text_color(t.warning).child(status));
            }
            page = page.child(self.metrics(board, narrow, cx));
            let left = if detail {
                self.plan_ranking(board, stack, cx)
            } else {
                self.game_ranking(board, stack, cx)
            };
            let right = div()
                .v_flex()
                .gap_3()
                .min_w_0()
                .min_h_0()
                .when(stack, |d| d.w_full().flex_shrink_0())
                .when(!stack, |d| d.w(relative(0.413)).h_full())
                .child(self.breakdown(board, if stack { width < 468. } else { width < 1050. }, cx))
                .child(self.contributors(board, stack, cx));
            page = page.child(
                div()
                    .gap_3()
                    .min_h_0()
                    .w_full()
                    .when(stack, |d| d.v_flex().flex_shrink_0())
                    .when(!stack, |d| d.h_flex().items_stretch().flex_1())
                    .child(left)
                    .child(right),
            );
        } else {
            page = page.child(
                div()
                    .v_flex()
                    .flex_1()
                    .py_6()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .child(
                        Icon::new(Glyph::ChartColumnIncreasing)
                            .size_8()
                            .text_color(t.muted_foreground),
                    )
                    .child(if state.failed || state.loading {
                        status
                    } else {
                        self.t("暂无公开方案")
                    }),
            );
        }
        page.into_any_element()
    }
}

fn rank_label(rank: usize, cx: &App) -> Div {
    let t = cx.theme();
    div()
        .h_flex()
        .items_center()
        .justify_center()
        .min_w(rems(1.85))
        .h(rems(1.55))
        .rounded_md()
        .text_xs()
        .flex_shrink_0()
        .text_color(t.muted_foreground)
        .when(rank <= 3, |d| {
            d.bg(t.chart_1.opacity(0.12))
                .text_color(t.foreground)
                .font_semibold()
        })
        .child(format!("{rank:02}"))
}

#[cfg(test)]
mod tests {
    use super::{Discovery, GameSummary, HashMap, number};
    #[test]
    fn aggregate_is_not_a_deployment_target() {
        let summary = GameSummary {
            icon: None,
            id: "steam:123".into(),
            rank: 1,
            name: "Demo".into(),
            original: String::new(),
            keys: vec!["gog:123".into()],
            players: 2,
            recipes: 5,
            likes: 4,
            downloads: 2,
            updated_at: 4,
        };
        let mut local = HashMap::from([("gog:123".to_owned(), "A".to_owned())]);
        assert_eq!(Discovery::target(&local, &summary), Some("A"));
        local.insert("steam:123".into(), "B".into());
        assert!(Discovery::target(&local, &summary).is_none());
        local.insert("steam:123".into(), String::new());
        assert!(Discovery::target(&local, &summary).is_none());
        assert_eq!(number(10123456), "10,123,456");
    }
}
