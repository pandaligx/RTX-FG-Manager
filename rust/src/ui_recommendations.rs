//! A single game-scoped dialog; browsing, login, sharing and preview keep context.
use super::account::Account;
use super::avatars::portrait;
use super::*;
#[path = "ui_recommendation_cards.rs"]
mod cards;
#[path = "ui_notes.rs"]
mod note_ui;
#[path = "ui_recommendation_release.rs"]
mod release;
use gpui_component::button::DropdownButton;
use gpui_component::input::{Textarea, TextareaState};
use gpui_component::scroll::{Scrollbar, ScrollbarMode};
use gpui_component::table::{Table, TableBody, TableCell, TableHead, TableHeader, TableRow};
use rtx_fg_manager::{cloud, game_names, recommendations as rec, scanner::Game};
use rtx_fg_manager::{encore, recommendation_presets, recommendation_runtimes};
use rtx_fg_manager::{presets, recommendation_presets::Action as RecipeAction};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Browse,
    Identity,
    Login,
    Share,
    Preview,
    Selected,
    Remove,
    Report,
}
enum Update {
    Init(rec::Client),
    ExactGroup(String, rec::GameIdentity, rec::FeedPage, bool),
    Games(String, Vec<rec::GameCandidate>),
    Draft(rec::Recipe, bool),
    Card(rec::Card),
    Voted(rec::Card),
    Removed,
    Reported(rec::Card),
}
// Keep a retry-bound failure separate from unrelated errors in this window.
struct FeedFailure;

// A public cache read can arrive before the network response. Keep both
// independent of editor mutations and ignore responses to old filters.
enum Reply {
    Job(u64, Box<std::result::Result<Update, String>>),
    Feed {
        epoch: u64,
        append: bool,
        warm: bool,
        result: std::result::Result<rec::FeedPage, String>,
    },
}

struct Recommendations {
    owner: WeakEntity<Manager>,
    game: Game,
    identity: Option<rec::GameIdentity>,
    link_suggestion: Option<rec::GameLink>,
    show_history: bool,
    catalog: Arc<cloud::Catalog>,
    names: Arc<game_names::Catalog>,
    labels: HashMap<String, String>,
    tr: i18n::Translator,
    client: Option<rec::Client>,
    mode: Mode,
    cards: Vec<rec::Card>,
    sort: rec::CardSort,
    // A dashboard link is only a locator. Resolve it against a fresh, validated
    // game-scoped feed before letting the user inspect or install anything.
    pending_pick: Option<String>,
    scroll_handles: HashMap<String, ScrollHandle>,
    candidates: Vec<rec::GameCandidate>,
    next: Option<rec::FeedCursor>,
    list: gpui::ListState,
    feed_epoch: u64,
    fetching: bool,
    more_failed: bool,
    pending_share: bool,
    preview_expanded: bool,
    notes_expanded: bool,
    note_palette_open: bool,
    preview_scroll: ScrollHandle,
    formatted_note: RefCell<Option<note_ui::Document>>,
    account: Entity<Account>,
    account_generation: u64,
    profile_name: String,
    avatar_slot: Option<u8>,
    alias_picker: Option<Entity<SelectState<gpui_component::select::SearchableVec<ChoiceItem>>>>,
    total: u64,
    loaded: bool,
    mine: bool,
    reported: bool,
    report_reason: String,
    cached: bool,
    busy: bool,
    message: String,
    gpu: String,
    hardware_gpu: String,
    driver: String,
    draft: Option<rec::Recipe>,
    include_game_icon: bool,
    editing: Option<rec::Card>,
    preview: Option<rec::Card>,
    patch_plan: Result<rec::PatchPlan, String>,
    preview_generation: u64,
    runtime_plan: Option<
        std::collections::BTreeMap<(String, String), recommendation_runtimes::RuntimeChange>,
    >,
    recheck_after_install: bool,
    selected_action: RecipeAction,
    selected_parts: [bool; 3],
    operation_busy: bool,
    submission: String,
    title: Entity<InputState>,
    subtitle: Entity<InputState>,
    author_name: Entity<InputState>,
    edition: Entity<InputState>,
    notes: Entity<TextareaState>,
    link_fields: [Entity<InputState>; 4],
    gpu_input: Entity<InputState>,
    query: Entity<InputState>,
    refresh_at: Instant,
    share_after_login: bool,
    tx: smol::channel::Sender<Reply>,
}
impl Recommendations {
    fn new(
        owner: WeakEntity<Manager>,
        game: Game,
        c: &Controller,
        account: Entity<Account>,
        pending_share: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        crate::ui_focus::observe(cx);
        if let Some(owner) = owner.upgrade() {
            cx.observe(&owner, |_, _, cx| cx.notify()).detach();
        }
        cx.observe_global::<Theme>(|_, cx| cx.notify()).detach();
        let identity = rec::identify(&game, &c.game_names);
        let input = |value: &str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut state = InputState::new(window, cx);
                state.set_value(value, window, cx);
                state
            })
        };
        let suggested_link = rec::local_link_suggestion(&game, &c.game_names);
        let query = input(&game_names::display(&game, &c.game_names, true), window, cx);
        cx.subscribe(&query, |this, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.update_candidates(&[], cx);
                cx.notify();
            }
        })
        .detach();
        let title = input("", window, cx);
        let author_name = input("", window, cx);
        let link_fields = [
            "https://v.douyin.com/…",
            "https://b23.tv/…",
            "https://www.xiaoheihe.cn/bbs/user_profile_share?user_id=…",
            "https://v.douyin.com/…  /  https://b23.tv/…",
        ]
        .map(|example| cx.new(|cx| InputState::new(window, cx).placeholder(example)));
        let edition = input("", window, cx);
        let notes = cx.new(|cx| TextareaState::new(window, cx).auto_grow(5, 12));
        cx.subscribe(&notes, |_, _, _: &InputEvent, cx| cx.notify())
            .detach();
        cx.observe_in(&account, window, |view, _, window, cx| {
            view.sync_account(window, cx)
        })
        .detach();
        let (tx, rx) = smol::channel::unbounded();
        // Unmeasured rows should already count toward the scroll extent. GPUI
        // replaces this estimate with the real height as each card is rendered.
        let list = gpui::ListState::new(0, gpui::ListAlignment::Top, px(260.))
            .with_uniform_item_height(window.rem_size() * 7.);
        let weak = cx.weak_entity();
        list.set_scroll_handler(move |event, _, cx| {
            let end = event.visible_range.end;
            let weak = weak.clone();
            cx.defer(move |cx| {
                let _ = weak.update(cx, |view, cx| view.prefetch(end, cx));
            });
        });
        let gpu = c
            .devices
            .get(c.device_index)
            .map(|d| d.original_name.as_ref().unwrap_or(&d.name).clone())
            .unwrap_or_else(|| c.gpu.clone());
        let driver = c
            .devices
            .get(c.device_index)
            .map(|d| d.version.clone())
            .unwrap_or_default();
        let gpu_input = input(&gpu, window, cx);
        let subtitle = input("", window, cx);
        for field in [&title, &subtitle, &author_name, &gpu_input, &edition]
            .into_iter()
            .chain(&link_fields)
        {
            cx.subscribe(field, |view, _, event, cx| {
                if matches!(event, InputEvent::Change)
                    && view.mode == Mode::Share
                    && view.preview_expanded
                {
                    cx.notify();
                }
            })
            .detach();
        }
        let mut view = Self {
            owner,
            game,
            identity: identity.clone(),
            link_suggestion: suggested_link,
            show_history: false,
            catalog: Arc::new(c.catalog.clone()),
            names: c.game_names.clone(),
            labels: c
                .catalog
                .scheme_policies
                .keys()
                .map(|id| (id.clone(), c.cloud_label(c.catalog.selected(id))))
                .collect(),
            tr: c.tr.clone(),
            client: None,
            mode: if identity.is_some() {
                Mode::Browse
            } else {
                Mode::Identity
            },
            cards: vec![],
            sort: rec::CardSort::Likes,
            pending_pick: None,
            scroll_handles: HashMap::new(),
            candidates: vec![],
            next: None,
            list,
            feed_epoch: 0,
            fetching: false,
            more_failed: false,
            pending_share,
            preview_expanded: true,
            notes_expanded: true,
            note_palette_open: false,
            preview_scroll: ScrollHandle::default(),
            formatted_note: RefCell::new(None),
            account_generation: account.read(cx).generation,
            profile_name: account.read(cx).nickname.clone(),
            avatar_slot: account.read(cx).avatar,
            account,
            alias_picker: None,
            total: 0,
            loaded: false,
            mine: false,
            reported: false,
            report_reason: "方案信息不实".into(),
            cached: false,
            busy: false,
            message: String::new(),
            hardware_gpu: gpu.clone(),
            gpu,
            driver,
            draft: None,
            include_game_icon: true,
            editing: None,
            preview: None,
            patch_plan: Err(String::new()),
            preview_generation: 0,
            runtime_plan: None,
            recheck_after_install: false,
            selected_action: RecipeAction::InstallAndApply,
            selected_parts: [true; 3],
            operation_busy: false,
            submission: String::new(),
            title,
            subtitle,
            author_name,
            edition,
            notes,
            link_fields,
            gpu_input,
            query,
            refresh_at: Instant::now() + Duration::from_secs(45),
            share_after_login: false,
            tx,
        };
        // Development-only visual review uses a validated public sample. It never
        // sends requests, and the hook is absent from signed release builds.
        #[cfg(debug_assertions)]
        if let Ok(path) = std::env::var("RTXFG_RECIPE_PREVIEW")
            && let Ok(bytes) = std::fs::read(path)
            && bytes.len() <= 65536
            && let Ok(card) = serde_json::from_slice::<rec::Card>(&bytes)
            && card.content.validate(&view.catalog).is_ok()
        {
            let mode = std::env::var("RTXFG_RECIPE_PREVIEW_MODE");
            if mode.as_deref() == Ok("browse") {
                view.cards = vec![card];
                view.list.reset(1);
                view.total = 1;
                view.loaded = true;
                view.mode = Mode::Browse;
            } else if mode.as_deref() == Ok("share") {
                view.title.update(cx, |s, cx| {
                    s.set_value(card.content.title.clone(), window, cx)
                });
                view.author_name.update(cx, |s, cx| {
                    s.set_value(
                        card.own_signature
                            .as_ref()
                            .unwrap_or(&card.content.author_name)
                            .clone(),
                        window,
                        cx,
                    )
                });
                view.notes.update(cx, |s, cx| {
                    s.set_value(card.content.notes.clone(), window, cx)
                });
                view.fill_links(&card.content.links, window, cx);
                view.subtitle.update(cx, |s, cx| {
                    s.set_value(card.content.subtitle.clone(), window, cx)
                });
                view.gpu_input.update(cx, |s, cx| {
                    s.set_value(card.content.gpu_model.clone(), window, cx)
                });
                view.sync_alias_picker(&card.content, window, cx);
                view.draft = Some(card.content);
                view.mode = Mode::Share;
            } else {
                view.preview = Some(card);
                view.mode = Mode::Preview;
                view.reset_patch_choice(cx);
            }
            Self::listen(rx, window, cx);
            return view;
        }
        let data = c.data.clone();
        let shared = view.account.read(cx).client.clone();
        view.job(move || {
            Ok(Update::Init(match shared {
                Some(client) => client,
                None => rec::Client::new(&data)?,
            }))
        });
        Self::listen(rx, window, cx);
        view
    }
    fn listen(rx: smol::channel::Receiver<Reply>, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let reply = smol::future::or(async { rx.recv().await.ok() }, async {
                    smol::Timer::after(Duration::from_millis(180)).await;
                    None
                })
                .await;
                if rx.is_closed()
                    || cx
                        .update(|window, cx| {
                            this.update(cx, |this, cx| this.poll(reply, window, cx))
                        })
                        .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }
    fn t(&self, s: &str) -> String {
        self.tr.t(s)
    }
    fn button(&self, id: impl Into<ElementId>, label: &str, cx: &Context<Self>) -> Button {
        Button::new(id)
            .small()
            .label(self.t(label))
            .focus_ring(crate::ui_focus::visible(cx))
            .disabled(self.busy)
    }
    fn job(&mut self, f: impl FnOnce() -> anyhow::Result<Update> + Send + 'static) {
        if self.busy {
            return;
        }
        // A cached first page has no paging cursor. After an editor action
        // interrupts its refresh we need a real first page, even if the
        // reader has already scrolled or just added a 25th card.
        if self.fetching && self.cached {
            self.loaded = false;
        }
        self.invalidate_feed();
        self.busy = true;
        self.message = self.t("正在处理…");
        let tx = self.tx.clone();
        let generation = self.account_generation;
        std::thread::spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
                .map_err(|_| "后台操作异常终止".to_string())
                .and_then(|r| r.map_err(|e| e.to_string()));
            let _ = tx.send_blocking(Reply::Job(generation, Box::new(result)));
        });
    }
    fn poll(&mut self, reply: Option<Reply>, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.owner.update(cx, |owner, cx| {
            if owner.accepts_feedback(window) && owner.c.confirm.is_some() {
                owner.dialogs(window, cx);
            }
            if self.operation_busy != owner.c.busy {
                self.operation_busy = owner.c.busy;
                cx.notify();
            }
        });
        if self.recheck_after_install && !self.operation_busy {
            self.recheck_after_install = false;
            if self.mode == Mode::Preview {
                self.inspect_runtime_plan(cx);
            }
        }
        if self.account.read(cx).generation != self.account_generation {
            self.sync_account(window, cx);
        }
        if let Some(Reply::Feed {
            epoch,
            append,
            warm,
            result,
        }) = reply
        {
            if epoch != self.feed_epoch {
                return;
            }
            self.fetching = warm;
            if !self.logged_in() {
                self.avatar_slot = None;
            }
            if (self.mine || self.reported) && !self.logged_in() {
                self.mine = false;
                self.reported = false;
                self.clear_page();
                self.login(false, window, cx);
            } else {
                match result {
                    Ok(page) => {
                        if !warm {
                            window.remove_notification::<FeedFailure>(cx);
                        }
                        // A reader can open a cached card before refresh finishes.
                        // Never silently substitute a different revision at install.
                        if !append
                            && !warm
                            && page.notice.is_none()
                            && self.mode == Mode::Preview
                            && let Some(open) = self.preview.as_ref()
                            && !page.items.iter().any(|fresh| {
                                fresh.id == open.id
                                    && fresh.revision == open.revision
                                    && fresh.updated_at == open.updated_at
                                    && fresh.status == open.status
                            })
                        {
                            self.preview = None;
                            self.mode = Mode::Browse;
                            self.message = self.t("列表已更新，请重新选择方案");
                        }
                        self.show_page(page, append, cx);
                        self.cached |= warm;
                        if !append && !warm {
                            self.open_ranked_pick(cx);
                        }
                    }
                    Err(error) => {
                        self.pending_pick = None;
                        if !append {
                            // Retry the failed refresh, not a cursor from the old snapshot.
                            self.next = None;
                        }
                        self.more_failed = true;
                        let alert = super::tasks::feedback_note(
                            super::tasks::FeedbackKind::Error,
                            self.t(&error),
                        )
                        .id::<FeedFailure>();
                        window.push_notification(alert, cx);
                    }
                }
            }
            cx.notify();
        } else if let Some(Reply::Job(generation, result)) = reply {
            if generation != self.account_generation {
                return;
            }
            self.busy = false;
            self.message.clear();
            if !self.logged_in() {
                self.avatar_slot = None;
                if self.mine || self.reported {
                    self.mine = false;
                    self.reported = false;
                    self.clear_page();
                    self.preview = None;
                    self.mode = Mode::Browse;
                } else {
                    for card in self.cards.iter_mut().chain(self.preview.iter_mut()) {
                        card.clear_viewer_flags();
                    }
                }
            }
            match *result {
                Err(e) => {
                    self.pending_pick = None;
                    if e == "登录已过期，请重新获取邮箱验证码" {
                        self.login(false, window, cx);
                    }
                    super::tasks::notify(super::tasks::FeedbackKind::Error, self.t(&e), window, cx);
                }
                Ok(Update::Init(client)) => {
                    let client = self.account.update(cx, |state, cx| {
                        if let Some(active) = state.client.clone() {
                            return active;
                        }
                        state.adopt(client.clone(), cx);
                        client
                    });
                    self.client = Some(client.clone());
                    if self.identity.is_some() {
                        if !self.pending_share || !self.logged_in() {
                            self.refresh(false);
                        }
                        self.find_historical_shares(cx);
                    } else if let Some(group) = rec::manual_public_group(&self.game, &self.names) {
                        let catalog = self.catalog.clone();
                        let names = self.names.clone();
                        let query = self.query.read(cx).value().to_string();
                        let sort = self.sort;
                        self.job(move || {
                            if let Some(page) = client.cached_feeds(&group, &names, &catalog, sort)
                            {
                                return Ok(Update::ExactGroup(query, group, page, true));
                            }
                            let page = client.browse_feeds(
                                &group,
                                &names,
                                &catalog,
                                rec::FeedFilter::Public,
                                None,
                                sort,
                            )?;
                            Ok(Update::ExactGroup(query, group, page, false))
                        });
                    } else {
                        self.find_candidates(true, cx);
                    }
                }
                Ok(Update::ExactGroup(query, group, page, warm)) => {
                    if self.identity.is_some()
                        || self.mode != Mode::Identity
                        || self.query.read(cx).value().as_str() != query
                    {
                        cx.notify();
                        return;
                    }
                    if page.items.is_empty() {
                        self.pending_pick = None;
                        self.find_candidates(true, cx);
                        cx.notify();
                        return;
                    }
                    self.identity = Some(group);
                    self.mode = Mode::Browse;
                    self.refresh_at = Instant::now() + Duration::from_secs(45);
                    self.show_page(page, false, cx);
                    if warm {
                        self.cached = true;
                        self.refresh(false);
                    } else {
                        self.open_ranked_pick(cx);
                    }
                }
                Ok(Update::Games(query, games)) => {
                    if self.query.read(cx).value().as_str() != query {
                        cx.notify();
                        return;
                    }
                    self.update_candidates(&games, cx);
                    if self.candidates.is_empty() {
                        self.message = self.t("未找到候选，请核对完整游戏名后确认");
                    }
                }
                Ok(Update::Draft(draft, reload)) => {
                    if reload
                        && self.editing.is_none()
                        && self.draft.as_ref().is_some_and(|old| {
                            self.title.read(cx).value().as_str() == old.suggested_title()
                        })
                    {
                        self.title
                            .update(cx, |s, cx| s.set_value(draft.title.clone(), window, cx));
                    }
                    if !reload {
                        self.author_name.update(cx, |s, cx| {
                            s.set_value(draft.author_name.clone(), window, cx)
                        });
                        self.fill_links(&draft.links, window, cx);
                        self.editing = None;
                        self.include_game_icon = true;
                        self.subtitle
                            .update(cx, |s, cx| s.set_value(draft.subtitle.clone(), window, cx));
                        self.title
                            .update(cx, |s, cx| s.set_value(self.tr.t(&draft.title), window, cx));
                        self.notes
                            .update(cx, |s, cx| s.set_value(draft.notes.clone(), window, cx));
                        self.edition
                            .update(cx, |s, cx| s.set_value(draft.edition.clone(), window, cx));
                        self.submission = uuid::Uuid::new_v4().to_string();
                    }
                    self.gpu_input
                        .update(cx, |s, cx| s.set_value(draft.gpu_model.clone(), window, cx));
                    self.sync_alias_picker(&draft, window, cx);
                    self.draft = Some(draft);
                    if !reload {
                        self.preview_scroll = ScrollHandle::default();
                        self.preview_expanded = true;
                        self.note_palette_open = false;
                    }
                    self.mode = Mode::Share;
                }
                Ok(Update::Card(card)) => {
                    let legacy_cpu = self.draft.as_ref().is_some_and(|draft| {
                        !draft.cpu_model.is_empty() && card.content.cpu_model.is_empty()
                    });
                    let published_in_other_group = self
                        .browse_identity()
                        .is_some_and(|id| !id.accepts_group(&card.content.game.id, &self.names));
                    self.editing = None;
                    self.mode = Mode::Browse;
                    if published_in_other_group {
                        self.show_history = false;
                        self.clear_page();
                        self.refresh(false);
                        cx.notify();
                        return;
                    }
                    if let Some(old) = self.cards.iter_mut().find(|v| v.id == card.id) {
                        *old = card;
                    } else {
                        self.cards.insert(0, card);
                        self.total += 1;
                    }
                    self.sort.rank(&mut self.cards);
                    self.list.reset(self.cards.len());
                    if self.cached {
                        self.loaded = false;
                        self.more_failed = false;
                    }
                    self.cached = false;
                    self.message = self.t(if legacy_cpu {
                        "已分享，当前服务暂不显示 CPU 型号"
                    } else {
                        "已更新"
                    });
                }
                Ok(Update::Voted(card)) => {
                    if let Some(preview) = self.preview.as_mut().filter(|p| p.id == card.id) {
                        let edited = preview.revision != card.revision
                            || preview.updated_at != card.updated_at;
                        preview.clone_from(&card);
                        if edited {
                            self.mode = Mode::Preview;
                            self.reset_patch_choice(cx);
                        }
                    }
                    if let Some(existing) = self.cards.iter_mut().find(|c| c.id == card.id) {
                        *existing = card;
                        self.sort.rank(&mut self.cards);
                    }
                    self.message.clear();
                }
                Ok(Update::Removed) => {
                    self.preview = None;
                    self.mode = Mode::Browse;
                    self.refresh(false);
                }
                Ok(Update::Reported(card)) => {
                    self.message = self.t(if card.reported {
                        "已举报，可在我的举报中撤销"
                    } else {
                        "已撤销举报"
                    });
                    if let Some(old) = self.cards.iter_mut().find(|v| v.id == card.id) {
                        *old = card;
                    }
                    self.mode = Mode::Browse;
                    self.refresh(false);
                }
            }
            cx.notify();
        }
        if !self.busy && !self.operation_busy && !self.message.is_empty() {
            super::tasks::notify(
                super::tasks::FeedbackKind::Info,
                std::mem::take(&mut self.message),
                window,
                cx,
            );
            cx.notify();
        }
        if self.mode == Mode::Browse
            && !self.busy
            && self.identity.is_some()
            && self.client.is_some()
        {
            if self.pending_share {
                self.pending_share = false;
                self.open_share(window, cx);
                cx.notify();
            } else if !self.fetching && !self.more_failed {
                let top = self.list.logical_scroll_top().item_ix;
                if !self.loaded {
                    self.refresh(false);
                    cx.notify();
                } else if self.next.is_some() && self.list.is_scrolled_to_end() == Some(true) {
                    self.prefetch(self.cards.len(), cx);
                } else if (self.cached || (top == 0 && self.cards.len() <= 24))
                    && Instant::now() >= self.refresh_at
                {
                    self.refresh(false);
                    cx.notify();
                }
            }
        }
    }

    fn invalidate_feed(&mut self) {
        self.feed_epoch = self.feed_epoch.wrapping_add(1);
        self.fetching = false;
    }

    fn prefetch(&mut self, end: usize, cx: &mut Context<Self>) {
        if self.mode == Mode::Browse
            && self.next.is_some()
            && !self.cached
            && !self.busy
            && !self.fetching
            && !self.more_failed
            && end.saturating_add(6) >= self.cards.len()
        {
            self.refresh(true);
            cx.notify();
        }
    }

    fn open_ranked_pick(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.pending_pick.take() else {
            return;
        };
        if self.cached || self.busy || self.mode != Mode::Browse || self.mine || self.reported {
            return;
        }
        self.open_card(&id, cx);
        if self.mode == Mode::Browse {
            self.message = self.t("列表已更新，请重新选择方案");
        }
    }

    fn show_page(&mut self, page: rec::FeedPage, append: bool, cx: &mut Context<Self>) {
        if let Some(profiles) = page.my_profiles {
            self.account
                .update(cx, |a, cx| a.accept_profiles(*profiles, cx));
        }
        // Do not let a delayed feed overwrite the portrait just saved in another window.
        self.avatar_slot = self
            .account
            .read(cx)
            .avatar
            .or(page.my_avatar)
            .or(self.avatar_slot);
        let old_len = self.cards.len();
        let position = self.list.logical_scroll_top();
        let anchor = self.cards.get(position.item_ix).map(|card| card.id.clone());
        if !append {
            self.cards.clear();
            self.total = page.total;
        }
        let mut indexes: HashMap<_, _> = self
            .cards
            .iter()
            .enumerate()
            .map(|(i, c)| (c.id.clone(), i))
            .collect();
        for card in page.items {
            avatars::preload(card.avatar, &card.author, cx);
            if let Some(&index) = indexes.get(&card.id) {
                self.cards[index] = card;
            } else {
                indexes.insert(card.id.clone(), self.cards.len());
                self.cards.push(card);
            }
        }
        self.sort.rank(&mut self.cards);
        self.next = page.next;
        self.loaded = true;
        self.cached = page.notice.is_some();
        self.more_failed = false;
        if append {
            self.list
                .splice(old_len..old_len, self.cards.len().saturating_sub(old_len));
        } else {
            self.list.reset(self.cards.len());
        }
        // Stores can return overlapping batches. Keep the same card under
        // the pointer if new results rank ahead of the previous viewport.
        if (append || position.item_ix > 0 || position.offset_in_item > px(0.))
            && let Some(id) = anchor
            && let Some(index) = self.cards.iter().position(|c| c.id == id)
        {
            self.list.scroll_to(gpui::ListOffset {
                item_ix: index,
                ..position
            });
        }
        if let Some(message) = page.notice {
            self.message = self.t(message);
        }
    }

    fn refresh(&mut self, append: bool) {
        let (Some(client), Some(id)) = (self.client.clone(), self.browse_identity()) else {
            return;
        };
        if self.busy || self.fetching || (append && self.next.is_none()) {
            return;
        }
        self.invalidate_feed();
        self.fetching = true;
        self.more_failed = false;
        let epoch = self.feed_epoch;
        let tx = self.tx.clone();
        let catalog = self.catalog.clone();
        let names = self.names.clone();
        let more = if append { self.next.clone() } else { None };
        let sort = self.sort;
        let filter = if self.mine {
            rec::FeedFilter::Mine
        } else if self.reported {
            rec::FeedFilter::Reported
        } else {
            rec::FeedFilter::Public
        };
        let warm =
            !append && !self.loaded && self.cards.is_empty() && filter == rec::FeedFilter::Public;
        self.refresh_at = Instant::now() + Duration::from_secs(45);
        std::thread::spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if warm && let Some(page) = client.cached_feeds(&id, &names, &catalog, sort) {
                    let _ = tx.send_blocking(Reply::Feed {
                        epoch,
                        append,
                        warm: true,
                        result: Ok(page),
                    });
                }
                if !append {
                    client.retry_installs();
                }
                client.browse_feeds(&id, &names, &catalog, filter, more, sort)
            }))
            .map_err(|_| "后台操作异常终止".to_string())
            .and_then(|r| r.map_err(|e| e.to_string()));
            let _ = tx.send_blocking(Reply::Feed {
                epoch,
                append,
                warm: false,
                result,
            });
        });
    }
    fn browse_identity(&self) -> Option<rec::GameIdentity> {
        let primary = self.identity.as_ref()?;
        if self.show_history
            && let Some(link) = rec::GameLink::saved(&self.game, primary)
        {
            return Some(link.historical);
        }
        Some(primary.clone())
    }

    fn update_candidates(&mut self, online: &[rec::GameCandidate], cx: &Context<Self>) {
        let query = self.query.read(cx).value();
        let local = self.names.search(rec::search_title(&query));
        self.candidates = rec::game_choices(&self.names, online, &local);
        if rec::platform(&self.game) == "netease"
            && let Some(entry) = game_names::identified(&self.game, &self.names)
        {
            let key = format!("catalog:{}", entry.id().to_ascii_lowercase());
            if let Some(hit) = self
                .candidates
                .iter_mut()
                .find(|c| c.identity.accepts_group(&key, &self.names))
            {
                let label = rec::platform_label("netease");
                if !hit.platforms.iter().any(|p| p == label) {
                    hit.platforms.push(label.into());
                }
            }
        }
    }

    fn find_candidates(&mut self, automatic: bool, cx: &Context<Self>) {
        self.update_candidates(&[], cx);
        let Some(client) = self.client.clone() else {
            return;
        };
        let query = self.query.read(cx).value().to_string();
        let term = if automatic {
            let Some(title) = rec::public_search_title(&self.names, &query) else {
                return;
            };
            title
        } else {
            query.clone()
        };
        self.job(move || Ok(Update::Games(query, client.search(&term)?)));
    }

    fn find_historical_shares(&mut self, cx: &mut Context<Self>) {
        let (Some(primary), Some(client)) = (self.identity.clone(), self.client.clone()) else {
            return;
        };
        if primary.id.starts_with("custom:") || rec::GameLink::saved(&self.game, &primary).is_some()
        {
            return;
        }
        let Some(term) = rec::historical_search_term(&self.game, &self.names, &primary) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let historical =
                smol::unblock(move || rec::historical_match(&term, &client.search(&term).ok()?))
                    .await;
            if let Some(historical) = historical {
                let _ = this.update(cx, |view, cx| {
                    if view.identity.as_ref() == Some(&primary)
                        && rec::GameLink::saved(&view.game, &primary).is_none()
                    {
                        view.link_suggestion = Some(rec::GameLink {
                            platform: primary,
                            historical,
                        });
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    fn inspect_runtime_plan(&mut self, cx: &mut Context<Self>) {
        self.runtime_plan = None;
        self.preview_generation += 1;
        let generation = self.preview_generation;
        let Ok(plan) = &self.patch_plan else {
            self.inspect_retired_install(generation, cx);
            return;
        };
        if !plan.can_install() {
            return;
        }
        let recipe = plan.recipe.clone();
        if recommendation_runtimes::displayed_components(&recipe).is_empty() {
            return;
        }
        let game = self.game.clone();
        cx.spawn(async move |this, cx| {
            let plan = smol::unblock(move || {
                recommendation_runtimes::preview_changes(&recipe, &game.deployment_targets())
            })
            .await;
            let _ = this.update(cx, |view, cx| {
                if view.preview_generation == generation {
                    view.runtime_plan = Some(plan);
                    cx.notify();
                }
            });
        })
        .detach();
    }
    fn logged_in(&self) -> bool {
        self.client.as_ref().is_some_and(|c| c.logged_in())
    }
    fn sync_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let account = self.account.read(cx);
        let reset_name = !self.profile_name.is_empty() && account.nickname.is_empty();
        self.profile_name.clone_from(&account.nickname);
        if self.account_generation != account.generation {
            self.account_generation = account.generation;
            self.client = account.client.clone();
            self.avatar_slot = account.avatar;
            let finish_share =
                self.mode == Mode::Login && self.share_after_login && self.logged_in();
            self.share_after_login = false;
            self.pending_share = false;
            self.busy = false;
            self.message.clear();
            self.mine = false;
            self.reported = false;
            self.preview = None;
            self.editing = None;
            self.draft = None;
            self.submission.clear();
            self.clear_page();
            self.mode = if self.identity.is_some() {
                Mode::Browse
            } else {
                Mode::Identity
            };
            if finish_share && self.identity.is_some() {
                self.open_share(window, cx);
            } else if self.identity.is_some() {
                self.refresh(false);
            } else {
                self.find_candidates(true, cx);
            }
        } else if let (Some(slot), Some(author)) = (account.avatar, account.author())
            && self.logged_in()
        {
            self.avatar_slot = Some(slot);
            for card in self
                .cards
                .iter_mut()
                .chain(self.preview.iter_mut())
                .chain(self.editing.iter_mut())
            {
                if card.author == author {
                    card.avatar = slot;
                }
            }
            if reset_name {
                self.loaded = false;
                if self.mode == Mode::Browse && !self.busy {
                    self.refresh(false);
                }
            }
        }
        cx.notify();
    }

    fn login(&mut self, share: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == Mode::Login {
            return;
        }
        let owner = cx.weak_entity();
        if Account::login(&self.account, self.tr.clone(), window, cx, move |cx| {
            let _ = owner.update(cx, |view, cx| {
                if view.mode == Mode::Login {
                    view.mode = if view.identity.is_some() {
                        Mode::Browse
                    } else {
                        Mode::Identity
                    };
                    view.share_after_login = false;
                    cx.notify();
                }
            });
        }) {
            self.mode = Mode::Login;
            self.share_after_login = share;
            self.message.clear();
        }
    }
    fn open_share(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.logged_in() {
            self.login(true, window, cx);
            return;
        }
        self.read_installed(false);
    }
    fn read_installed(&mut self, reload: bool) {
        if self.operation_busy {
            self.message = self.t("当前正在处理游戏，请稍后再试");
            return;
        }
        let Some(id) = self
            .editing
            .as_ref()
            .filter(|_| reload)
            .map(|c| c.content.game.clone())
            .or_else(|| self.identity.clone())
        else {
            self.mode = Mode::Identity;
            return;
        };
        let game = self.game.clone();
        let catalog = self.catalog.clone();
        let gpu = self.hardware_gpu.clone();
        let alias = if self.gpu == self.hardware_gpu {
            "unchanged"
        } else {
            rec::alias_key(&self.gpu)
        }
        .to_owned();
        let driver = self.driver.clone();
        let client = self.client.clone();
        self.job(move || {
            let mut draft = rec::installed_recipe(&game, id, &catalog, gpu, driver)?;
            draft.cpu_model = rec::local_cpu_model();
            draft.gpu_alias = alias;
            if !reload && let Some(client) = client {
                draft.links = client.profile_defaults();
            }
            Ok(Update::Draft(draft, reload))
        });
    }
    fn fill_links(&self, links: &rec::CreatorLinks, window: &mut Window, cx: &mut Context<Self>) {
        for (field, value) in self.link_fields.iter().zip([
            &links.douyin,
            &links.bilibili,
            &links.heybox,
            &links.tutorial,
        ]) {
            field.update(cx, |s, cx| s.set_value(value.clone(), window, cx));
        }
    }
    fn edit_share(&mut self, card: rec::Card, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.cached || !card.mine || !self.logged_in() {
            return;
        }
        self.title.update(cx, |s, cx| {
            s.set_value(card.content.display_title(), window, cx)
        });
        self.fill_links(&card.content.links, window, cx);
        self.subtitle.update(cx, |s, cx| {
            s.set_value(card.content.subtitle.clone(), window, cx)
        });
        self.author_name.update(cx, |s, cx| {
            s.set_value(card.content.author_name.clone(), window, cx)
        });
        self.notes.update(cx, |s, cx| {
            s.set_value(card.content.notes.clone(), window, cx)
        });
        self.edition.update(cx, |s, cx| {
            s.set_value(card.content.edition.clone(), window, cx)
        });
        self.gpu_input.update(cx, |s, cx| {
            s.set_value(card.content.gpu_model.clone(), window, cx)
        });
        self.sync_alias_picker(&card.content, window, cx);
        // A text-only edit from a second PC must not change the original test hardware.
        // Reloading the installed setup deliberately refreshes both hardware labels.
        let mut draft = card.content.clone();
        if draft.cpu_model.is_empty() {
            draft.cpu_model = rec::local_cpu_model();
        }
        self.draft = Some(draft);
        self.include_game_icon = card.own_game_icon;
        self.editing = Some(card);
        self.preview_scroll = ScrollHandle::default();
        self.preview_expanded = true;
        self.submission.clear();
        self.message.clear();
        self.mode = Mode::Share;
        cx.notify();
    }
    fn save_game_choice(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Game)) -> bool {
        if self.busy {
            return false;
        }
        let exe = &self.game.exe;
        let result = self.owner.update(cx, |owner, cx| {
            anyhow::ensure!(!owner.dialog_active, "请先关闭当前参数或确认窗口");
            anyhow::ensure!(
                !owner.c.busy && !owner.c.read_only,
                "当前正在处理游戏，请稍后再试"
            );
            let game = owner
                .c
                .games
                .iter_mut()
                .find(|g| &g.exe == exe)
                .ok_or_else(|| anyhow::anyhow!("游戏已从库中移除"))?;
            change(game);
            let saved = game.clone();
            owner.c.save();
            cx.notify();
            Ok::<_, anyhow::Error>(saved)
        });
        match result {
            Ok(Ok(game)) => {
                self.game = game;
                true
            }
            Ok(Err(e)) => {
                self.message = self.t(&e.to_string());
                false
            }
            Err(_) => {
                self.message = self.t("游戏已从库中移除");
                false
            }
        }
    }
    fn clear_page(&mut self) {
        self.pending_pick = None;
        self.cards.clear();
        self.total = 0;
        self.loaded = false;
        self.next = None;
        self.list.reset(0);
        self.invalidate_feed();
        self.more_failed = false;
        self.cached = false;
    }
    fn use_group(&mut self, history: bool) {
        self.show_history = history;
        self.clear_page();
        self.mode = if self.identity.is_some() {
            Mode::Browse
        } else {
            Mode::Identity
        };
        self.refresh(false);
    }
    fn set_game_choice(
        &mut self,
        id: Option<rec::GameIdentity>,
        link: Option<rec::GameLink>,
        cx: &mut Context<Self>,
    ) {
        if self.save_game_choice(cx, |game| {
            for key in [
                "recommendation_game",
                "recommendation_link",
                "recommendation_link_ignored",
            ] {
                game.extra.remove(key);
            }
            if let Some(id) = id {
                game.extra
                    .insert("recommendation_game".into(), serde_json::json!(id));
            }
            if let Some(link) = link {
                game.extra
                    .insert("recommendation_link".into(), serde_json::json!(link));
            }
        }) {
            self.identity = rec::identify(&self.game, &self.names);
            self.link_suggestion = rec::local_link_suggestion(&self.game, &self.names);
            self.use_group(false);
            self.find_historical_shares(cx);
        }
        cx.notify();
    }
    fn bind(&mut self, id: rec::GameIdentity, cx: &mut Context<Self>) {
        let link = self
            .link_suggestion
            .as_ref()
            .filter(|pair| {
                pair.platform.id == id.id
                    && self
                        .identity
                        .as_ref()
                        .is_some_and(|old| old.id == pair.historical.id)
            })
            .cloned();
        self.set_game_choice(Some(id), link, cx);
    }
    fn reset_identity(&mut self, cx: &mut Context<Self>) {
        self.set_game_choice(None, None, cx);
    }
    fn apply_selection(
        &mut self,
        action: RecipeAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.cached && self.fetching {
            return;
        }
        let (Some(card), Ok(plan)) = (&self.preview, &self.patch_plan) else {
            return;
        };
        let recipe = &plan.recipe;
        let exe = self.game.exe.clone();
        if !plan.can_install() && (action.installs() || action.runtimes() || !action.parameters()) {
            return;
        }
        if self.mode != Mode::Selected
            && recipe
                .required_gpu_name()
                .is_some_and(|name| self.gpu != name)
        {
            self.selected_action = action;
            self.mode = Mode::Selected;
            self.message.clear();
            cx.notify();
            return;
        }
        let result = self.owner.update(cx, |owner, cx| {
            anyhow::ensure!(!owner.dialog_active, "请先关闭当前参数或确认窗口");
            anyhow::ensure!(
                !owner.c.busy
                    && !owner.c.read_only
                    && owner.c.games.iter().any(|g| g.exe == exe
                        && g.targets == self.game.targets
                        && g.deployment_dir == self.game.deployment_dir),
                "当前游戏已变化，请关闭后重新打开推荐"
            );
            anyhow::ensure!(
                self.browse_identity()
                    .is_some_and(|id| id.accepts_group(&card.content.game.id, &self.names)),
                "推荐不属于当前游戏"
            );
            plan.check_catalog(&owner.c.catalog)?;
            owner.c.focus = Some(exe.clone());
            owner.feedback_window = Some(window.window_handle());
            owner.c.use_recommendation(
                recipe.clone(),
                Some(uuid::Uuid::parse_str(&card.id)?),
                action,
            )?;
            cx.notify();
            Ok::<_, anyhow::Error>(())
        });
        match result {
            Ok(Ok(())) => {
                self.mode = Mode::Preview;
                self.operation_busy = true;
                self.recheck_after_install = true;
                self.message.clear();
            }
            Ok(Err(e)) => self.message = self.t(&e.to_string()),
            Err(_) => self.message = self.t("游戏已从库中移除"),
        }
        cx.notify();
    }
    fn parameter_comparison(&self, recipe: &rec::Recipe, cx: &Context<Self>) -> Div {
        use gpui_component::progress::Progress;
        let mut panel = div().v_flex().w_full().min_w_0();
        let Some(snapshot) = &recipe.presets else {
            return panel
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(self.t("此分享未附带参数，可仅安装方案。"));
        };
        let changes = snapshot.changes();
        panel = panel.child(
            div()
                .h_flex()
                .gap_2()
                .pb_2()
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .child(self.t("预设参数")),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(self.t("仅显示修改项")),
                ),
        );
        if changes.is_empty() {
            return panel.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(self.t("使用默认参数")),
            );
        }
        let mut fields = presets::parameters_for_scheme(&recipe.scheme, &snapshot.profile);
        if recipe.mfg_asi.is_some() {
            fields.extend(rtx_fg_manager::rtxmfg::asi::shared_fields());
        }
        let mut rows = Vec::new();
        for (key, before, after) in changes {
            let field = fields.iter().find(|p| p.key == key);
            let label = field.map(|p| p.label).unwrap_or(key);
            let value = |v: &str| {
                if snapshot.profile == encore::PROFILE
                    && encore::field(key).is_some_and(|f| {
                        matches!(
                            f.kind,
                            encore::FieldKind::Bool | encore::FieldKind::InheritBool
                        )
                    })
                {
                    return self.t(match v {
                        "0" => "关闭",
                        "1" => "开启",
                        "inherit" => "跟随游戏",
                        _ => v,
                    });
                }
                self.t(field
                    .and_then(|p| p.choices.iter().find(|(value, _)| *value == v))
                    .map(|(_, label)| *label)
                    .unwrap_or(v))
            };
            let range = recommendation_presets::numeric_range(&snapshot.profile, key).filter(
                |(min, max)| {
                    [before, after].iter().all(|v| {
                        v.parse::<f64>()
                            .is_ok_and(|n| n.is_finite() && n >= *min && n <= *max)
                    })
                },
            );
            let mut cells = vec![
                div()
                    .whitespace_normal()
                    .child(self.t(label))
                    .into_any_element(),
            ];
            for (side, v) in [before, after].iter().enumerate() {
                let color = if side == 1 {
                    cx.theme().primary
                } else {
                    cx.theme().muted_foreground
                };
                let mut cell = div().flex_1().min_w_0().v_flex().gap_1();
                if let Some((min, max)) = range {
                    let n = v.parse::<f64>().unwrap_or(min);
                    cell = cell.child(div().text_color(color).child(value(v))).child(
                        Progress::new((SharedString::from(format!("recipe-compare-{key}")), side))
                            .value(((n - min) / (max - min) * 100.) as f32)
                            .color(color)
                            .xsmall()
                            .w_full()
                            .accessibility_label(format!(
                                "{} {}: {}",
                                self.t(label),
                                self.t(if side == 0 { "默认值" } else { "玩家值" }),
                                v
                            )),
                    );
                } else {
                    cell = cell.child(
                        div()
                            .text_color(if side == 1 {
                                cx.theme().primary
                            } else {
                                cx.theme().foreground
                            })
                            .whitespace_normal()
                            .child(value(v)),
                    );
                }
                cells.push(cell.into_any_element());
            }
            rows.push(cells);
        }
        panel.child(self.recipe_table("recipe-parameters", &["参数", "默认值", "玩家值"], rows, cx))
    }
    fn runtime_inventory(
        &self,
        recipe: &rec::Recipe,
        available: Option<&str>,
        compatible: bool,
        cx: &Context<Self>,
    ) -> Div {
        use recommendation_runtimes::RuntimeStep;
        let inspecting = self.mode == Mode::Preview;
        let components = recommendation_runtimes::displayed_components(recipe);
        let panel = div().v_flex().gap_1().min_w_0();
        if components.is_empty() || (inspecting && !self.selected_parts[2]) {
            return panel;
        }
        let cell = |value: String| div().whitespace_normal().child(value).into_any_element();
        let mut rows = Vec::new();
        for (kind, group) in recommendation_runtimes::grouped(&components) {
            let label = self.t(match kind {
                "sr" => "DLSS 超分辨率",
                "rr" => "DLSS 光线重建",
                "fg" => "DLSS 帧生成",
                "nr" => "DLSS 神经渲染",
                _ => recommendation_runtimes::label(kind),
            });
            for component in group {
                let wanted = component
                    .package_version
                    .clone()
                    .unwrap_or_else(|| component.versions.join(" / "));
                if !inspecting {
                    let source = match component.source.as_str() {
                        "patch" => "随补丁安装",
                        "managed" => "管理器安装",
                        _ => "游戏目录",
                    };
                    rows.push(vec![
                        cell(label.clone()),
                        cell(self.t(source)),
                        cell(self.t(&wanted)),
                    ]);
                    continue;
                }
                if component.source == "patch" {
                    continue;
                }
                let Some(plan) = self.runtime_plan.as_ref() else {
                    return panel.child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(self.t("正在检查本机…")),
                    );
                };
                let Some(change) = plan.get(&(component.kind.clone(), component.source.clone()))
                else {
                    continue;
                };
                if change.step == RuntimeStep::Keep {
                    continue;
                }
                let action = if available.is_none() || !compatible {
                    "当前无法安装"
                } else {
                    change.step.label()
                };
                let local = if change.installed.is_empty() {
                    self.t(if change.step == RuntimeStep::Install {
                        "未安装"
                    } else {
                        "版本未知"
                    })
                } else {
                    change
                        .installed
                        .iter()
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(" / ")
                };
                rows.push(vec![
                    cell(label.clone()),
                    cell(local),
                    cell(self.t(&wanted)),
                    cell(self.t(action)),
                ]);
            }
        }
        if rows.is_empty() {
            return panel;
        }
        let (title, headers): (&str, &[&str]) = if inspecting {
            ("运行库变更", &["组件", "本机版本", "方案版本", "本次操作"])
        } else {
            ("分享的运行库", &["组件", "来源", "版本"])
        };
        panel
            .child(div().font_weight(FontWeight::MEDIUM).child(self.t(title)))
            .child(self.recipe_table("recipe-runtimes", headers, rows, cx))
    }
    fn sync_alias_picker(
        &mut self,
        recipe: &rec::Recipe,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = if recipe.gpu_alias == "unchanged" {
            1
        } else {
            recipe
                .required_gpu_name()
                .and_then(|name| gpu_alias::NAMES.iter().position(|v| *v == name))
                .map_or(0, |i| i + 2)
        };
        let selected = Some(IndexPath::new(index));
        if let Some(state) = &self.alias_picker {
            state.update(cx, |s, cx| s.set_selected_index(selected, window, cx));
            return;
        }
        let choices = [self.t("未说明").into(), self.t("不需要修改显卡型号").into()]
            .into_iter()
            .chain(gpu_alias::NAMES.iter().map(|s| SharedString::from(*s)))
            .enumerate()
            .map(|(value, label)| ChoiceItem { value, label })
            .collect::<Vec<_>>();
        let state = cx.new(|cx| {
            SelectState::new(
                gpui_component::select::SearchableVec::new(choices),
                selected,
                window,
                cx,
            )
            .searchable(true)
        });
        cx.subscribe(&state, |view, _, event, cx| {
            let SelectEvent::Confirm(value) = event;
            if let Some(index) = *value
                && let Some(draft) = &mut view.draft
            {
                draft.gpu_alias = match index {
                    0 => "unknown",
                    1 => "unchanged",
                    n => gpu_alias::NAMES
                        .get(n - 2)
                        .map_or("unknown", |model| rec::alias_key(model)),
                }
                .to_owned();
                cx.notify();
            }
        })
        .detach();
        self.alias_picker = Some(state);
    }

    fn picker(
        &self,
        key: &'static str,
        value: &str,
        choices: &'static [(&'static str, &'static str)],
        cx: &Context<Self>,
    ) -> AnyElement {
        let owner = cx.entity().downgrade();
        let label = choices
            .iter()
            .find(|v| v.0 == value)
            .map(|v| v.1)
            .unwrap_or("未说明");
        let tr = self.tr.clone();
        self.button(key, label, cx)
            .icon(IconName::ChevronDown)
            .w_full()
            .dropdown_menu(move |mut menu, _, _| {
                for (value, label) in choices {
                    let owner = owner.clone();
                    menu = menu.item(PopupMenuItem::new(tr.t(label)).on_click(move |_, _, cx| {
                        let _ = owner.update(cx, |this, cx| {
                            if key == "recipe-report-reason" {
                                this.report_reason = (*value).into();
                            }
                            if let Some(d) = &mut this.draft {
                                match key {
                                    "recipe-renderer" => d.renderer = (*value).into(),

                                    "recipe-platform" => d.platform = (*value).into(),
                                    _ => {}
                                }
                            }
                            cx.notify();
                        });
                    }));
                }
                menu
            })
            .into_any_element()
    }
    fn recipe_summary(&self, recipe: &rec::Recipe, cx: &Context<Self>) -> Div {
        let name = self
            .labels
            .get(&recipe.scheme)
            .cloned()
            .unwrap_or_else(|| recipe.scheme.clone());
        let base = name.split('·').next().unwrap_or(&name).trim();
        let displayed_version = if let Some(p) = self
            .catalog
            .release_package(&recipe.scheme, &recipe.patch_version)
        {
            p.release_label()
        } else if recipe.scheme == rtx_fg_manager::anr::SCHEME {
            rtx_fg_manager::anr::display_version(&recipe.patch_version)
        } else {
            recipe.patch_version.clone()
        };
        let alias = if let Some(name) = recipe.required_gpu_name() {
            format!(
                "{} {}",
                self.t("修改显卡型号为"),
                name.trim_start_matches("NVIDIA GeForce ")
            )
        } else if recipe.gpu_alias == "unchanged" {
            self.t("不需要修改显卡型号")
        } else {
            self.t("显卡型号修改：玩家未说明")
        };
        let renderer = match recipe.renderer.as_str() {
            "dx12" => "DX12",
            "dx11" => "DX11",
            "vulkan" => "Vulkan",
            _ => "—",
        };
        let neural = if let Some(component) = recipe
            .runtimes
            .as_ref()
            .and_then(|s| s.components.iter().find(|c| c.kind == "nr"))
        {
            component
                .versions
                .iter()
                .map(|v| {
                    if v == "unknown" {
                        self.t("版本未知")
                    } else {
                        v.clone()
                    }
                })
                .collect::<Vec<_>>()
                .join(" / ")
        } else {
            match recipe.neural_runtime.as_str() {
                "none" => self.t("未安装"),
                "unknown" => self.t("版本未知"),
                v => v.into(),
            }
        };
        let platform = format!(
            "{}{}",
            self.t(rec::platform_label(&recipe.platform)),
            if recipe.edition.is_empty() {
                String::new()
            } else {
                format!(" / {}", recipe.edition)
            }
        );
        let fields = [
            ("补丁方案", format!("{base} {displayed_version}")),
            (
                "DLL 入口",
                if let Some(install) = &recipe.mfg_asi {
                    format!("{} + MFGUnlocker.asi", install.host)
                } else {
                    recipe.installation_entries(&self.catalog).join(" / ")
                },
            ),
            ("显卡改名", alias),
            ("图形 / NR", format!("{renderer} / {neural}")),
            ("游戏版本", platform),
            (
                "玩家硬件",
                [recipe.gpu_model.as_str(), recipe.cpu_model.as_str()]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" / "),
            ),
            ("驱动版本", recipe.driver.clone()),
        ];
        let rows = fields
            .into_iter()
            // The share form already displays these editable fields.
            .filter(|(label, _)| {
                self.mode != Mode::Share || !matches!(*label, "显卡改名" | "游戏版本" | "玩家硬件")
            })
            .map(|(label, value)| {
                let content = div()
                    .whitespace_normal()
                    .when(
                        label == "显卡改名" && recipe.required_gpu_name().is_some(),
                        |d| d.text_color(cx.theme().warning),
                    )
                    .child(if value.is_empty() {
                        "—".to_owned()
                    } else {
                        value
                    })
                    .into_any_element();
                vec![
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .child(self.t(label))
                        .into_any_element(),
                    content,
                ]
            })
            .collect();
        self.recipe_table("recipe-summary", &["项目", "方案内容"], rows, cx)
    }

    // Every section uses the same label lane, insets and grid lines. A short
    // static table preserves wrapping without adding DataTable selection state.
    fn recipe_table(
        &self,
        id: &'static str,
        headings: &[&str],
        rows: Vec<Vec<AnyElement>>,
        cx: &Context<Self>,
    ) -> Div {
        let last = headings.len() - 1;
        let label_width = if id == "recipe-runtimes" {
            6.0
        } else if self.mode == Mode::Share {
            9.5
        } else {
            12.0
        };
        let header = TableRow::new().children(headings.iter().enumerate().map(|(i, label)| {
            TableHead::new()
                .min_w_0()
                .text_color(cx.theme().foreground)
                .font_weight(FontWeight::MEDIUM)
                .px_2()
                .py_1()
                .when(i == 0, |cell| cell.w(rems(label_width)).flex_shrink_0())
                .when(i > 0, |cell| cell.flex_1())
                .when(i < last, |cell| {
                    cell.border_r_1().border_color(cx.theme().border)
                })
                .child(div().min_w_0().whitespace_normal().child(self.t(label)))
        }));
        let body = TableBody::new().children(rows.into_iter().map(|cells| {
            TableRow::new().children(cells.into_iter().enumerate().map(|(i, value)| {
                TableCell::new()
                    .min_w_0()
                    .px_2()
                    .py_1()
                    .when(i == 0, |cell| cell.w(rems(label_width)).flex_shrink_0())
                    .when(i > 0, |cell| cell.flex_1())
                    .when(i < last, |cell| {
                        cell.border_r_1().border_color(cx.theme().border)
                    })
                    .child(div().w_full().min_w_0().whitespace_normal().child(value))
            }))
        }));
        div().w_full().min_w_0().flex_shrink_0().child(
            div()
                .id(id)
                .w_full()
                .min_w_0()
                .border_1()
                .border_color(cx.theme().border)
                .rounded_md()
                .overflow_hidden()
                .child(
                    Table::new()
                        .small()
                        .accessibility_label(self.t(headings[1]))
                        .child(TableHeader::new().child(header))
                        .child(body),
                ),
        )
    }

    fn preview_sections(
        &self,
        recipe: &rec::Recipe,
        original: &rec::Recipe,
        available: Option<&str>,
        compatible: bool,
        cx: &Context<Self>,
    ) -> Div {
        let mut sections = div().v_flex().gap_3().min_w_0().flex_shrink_0();
        if let Some(snapshot) = original
            .presets
            .as_ref()
            .filter(|_| recipe.presets.is_none())
        {
            // Conversion was declined. The original card did include settings.
            // Only name edits the selected version is definitely missing.
            let mut fields = presets::parameters_for_scheme(&original.scheme, &snapshot.profile);
            if original.mfg_asi.is_some() {
                fields.extend(rtx_fg_manager::rtxmfg::asi::shared_fields());
            }
            let missing = snapshot
                .changes()
                .into_iter()
                .filter(|(key, _, _)| {
                    !recommendation_presets::supported(
                        &snapshot.profile,
                        key,
                        &recipe.patch_version,
                    )
                })
                .filter_map(|(key, _, _)| fields.iter().find(|p| p.key == key))
                .map(|field| self.t(field.label))
                .collect::<Vec<_>>();
            if !missing.is_empty() {
                sections = sections.child(
                    div()
                        .text_sm()
                        .whitespace_normal()
                        .text_color(cx.theme().foreground)
                        .child(self.t("当前版本不支持的设置") + " · " + &missing.join(" / ")),
                );
            }
        } else {
            sections = sections.child(self.parameter_comparison(recipe, cx));
        }
        sections.child(self.runtime_inventory(recipe, available, compatible, cx))
    }
    fn card_date(&self, card: &rec::Card) -> String {
        let (label, stamp) = if card.has_update() {
            ("更新于 {0}", card.updated_at)
        } else {
            ("分享于 {0}", card.created_at.unwrap_or(card.updated_at))
        };
        self.t(label)
            .replace("{0}", &rec::date(stamp).unwrap_or_else(|| "—".into()))
    }
    fn vote_button(
        &self,
        card: &rec::Card,
        useful: bool,
        sample: bool,
        cx: &Context<Self>,
    ) -> Button {
        let selected = if useful { card.liked } else { card.disliked };
        let vote = card.id.clone();
        let (icon, count, label) = if useful {
            (gpui::assets::IconName::ThumbsUp, card.likes, "有用")
        } else {
            (gpui::assets::IconName::ThumbsDown, card.dislikes, "无用")
        };
        let hint = format!("{} ({count})", self.t(label));
        Button::new(SharedString::from(format!(
            "recipe-vote-{}-{useful}",
            card.id
        )))
        .small()
        .ghost()
        .min_w(rems(2.2))
        .h(rems(2.4))
        .px_1()
        .focus_ring(crate::ui_focus::visible(cx))
        .child(
            div()
                .v_flex()
                .items_center()
                .justify_center()
                .gap(px(1.))
                .child(Icon::new(icon).size(rems(1.05)))
                .child(
                    div()
                        .text_xs()
                        .line_height(rems(1.))
                        .child(count.to_string()),
                ),
        )
        .accessibility_label(hint.clone())
        .tooltip(hint)
        .selected(selected)
        .when(selected, |b| {
            b.text_color(if useful {
                cx.theme().success
            } else {
                cx.theme().danger
            })
        })
        .tab_stop(!sample)
        .disabled(!sample && (self.busy || card.mine || self.cached))
        .on_click(cx.listener(move |this, _, window, cx| {
            if sample {
                return;
            }
            if !this.logged_in() {
                this.login(false, window, cx);
            } else if let Some(client) = this.client.clone() {
                let Some(card) = this.cards.iter().find(|c| c.id == vote).cloned() else {
                    return;
                };
                let value = if selected {
                    0
                } else if useful {
                    1
                } else {
                    -1
                };
                let catalog = this.catalog.clone();
                this.job(move || Ok(Update::Voted(client.vote(&card, value, &catalog)?)));
            }
            cx.notify();
        }))
    }
}
impl Render for Recommendations {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut game_image = None;
        let mut game_title = game_names::original(&self.game);
        let mut target_changed = false;
        if let Some(owner) = self.owner.upgrade() {
            let owner = owner.read(cx);
            if self.tr.language != owner.c.tr.language {
                self.tr = owner.c.tr.clone();
            }
            if self.catalog.revision != owner.c.catalog.revision {
                self.catalog = Arc::new(owner.c.catalog.clone());
                if matches!(self.mode, Mode::Preview | Mode::Selected)
                    && !self
                        .patch_plan
                        .as_ref()
                        .is_ok_and(|plan| plan.check_catalog(&self.catalog).is_ok())
                {
                    self.patch_plan = Err("补丁清单已变化，请重新选择版本。".into());
                    self.mode = Mode::Preview;
                    self.preview_generation += 1;
                    self.runtime_plan = None;
                }
            }
            self.operation_busy = owner.c.busy;
            self.hardware_gpu = owner
                .c
                .devices
                .get(owner.c.device_index)
                .map(|d| d.original_name.as_ref().unwrap_or(&d.name).clone())
                .unwrap_or_else(|| owner.c.gpu.clone());
            self.gpu = owner
                .c
                .devices
                .get(owner.c.device_index)
                .map(|d| {
                    d.modified_name
                        .as_ref()
                        .or(d.original_name.as_ref())
                        .unwrap_or(&d.name)
                        .clone()
                })
                .unwrap_or_else(|| owner.c.gpu.clone());
            game_image = owner.c.icons.get(&self.game.exe).and_then(|v| v.clone());
            if let Some(game) = owner.c.games.iter().find(|g| g.exe == self.game.exe) {
                target_changed = game.targets != self.game.targets
                    || game.deployment_dir != self.game.deployment_dir;
                self.game = game.clone();
                self.game.anti |= owner
                    .c
                    .evidence
                    .get(&game.exe)
                    .and_then(Option::as_ref)
                    .is_some_and(|e| e.anti_cheat);
            }
            game_title = owner.c.game_name(&self.game);
        }
        if target_changed && matches!(self.mode, Mode::Preview | Mode::Selected) {
            self.mode = Mode::Preview;
            if self
                .patch_plan
                .as_ref()
                .is_ok_and(|plan| !plan.can_install())
            {
                self.reset_patch_choice(cx);
            } else {
                self.inspect_runtime_plan(cx);
            }
            self.message = self.t("游戏目录已变化，请重新确认安装内容。");
        }
        let top = self.page_header(cx);
        let mut primary = None;
        let mut install = InstallFooter::default();
        let body = match self.mode {
            Mode::Browse | Mode::Login => self.browse(cx),
            Mode::Identity => self.identity_page(cx),
            Mode::Share => self.share_page(window, &mut primary, game_image.clone(), cx),
            Mode::Preview => self.preview_page(&mut install, cx),
            Mode::Selected => {
                let name = self
                    .preview
                    .as_ref()
                    .and_then(|c| c.content.required_gpu_name())
                    .unwrap_or_default();
                primary = Some(
                    self.button("recipe-gpu-editor", "修改显卡型号", cx)
                        .disabled(self.operation_busy)
                        .primary()
                        .on_click(cx.listener(|this, _, window, cx| {
                            if this.owner.upgrade().is_none_or(|owner| {
                                let owner = owner.read(cx);
                                owner.dialog_active || owner.c.busy || owner.c.read_only
                            }) {
                                this.message = this.t("请先关闭当前参数或确认窗口");
                                cx.notify();
                                return;
                            }
                            let Ok(plan) = &this.patch_plan else {
                                return;
                            };
                            let result = this.owner.update(cx, |owner, cx| {
                                plan.check_catalog(&owner.c.catalog)?;
                                owner.c.select_recommendation(
                                    &this.game.exe,
                                    &plan.recipe,
                                    this.selected_action,
                                )?;
                                owner.feedback_window = Some(window.window_handle());
                                owner.gpu_editor(window, cx);
                                Ok::<_, anyhow::Error>(())
                            });
                            match result {
                                Ok(Ok(())) => return,
                                Ok(Err(e)) => this.message = this.t(&e.to_string()),
                                Err(_) => this.message = this.t("游戏已从库中移除"),
                            }
                            cx.notify();
                        })),
                );
                div().v_flex().gap_3()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(self.t("还需核对显卡型号")))
                    .child(self.t("此推荐要求 Windows 显卡显示名称为 {0}。仅选择补丁不会修改名称；若已符合则无需重复修改。").replace("{0}",name))
                    .child(div().text_sm().text_color(cx.theme().muted_foreground).child(self.t("修改后请按提示重启电脑，再安装补丁并按玩家备注设置游戏。")))
                    .child(self.button("recipe-finish-selection", "已了解，继续", cx).on_click(cx.listener(|this,_,window,cx| this.apply_selection(this.selected_action,window,cx))))
            }
            Mode::Report => {
                primary = Some(
                    self.button("recipe-send-report", "提交举报", cx)
                        .primary()
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let (Some(client), Some(card)) =
                                (this.client.clone(), this.preview.clone())
                            {
                                let reason = this.report_reason.clone();
                                let catalog = this.catalog.clone();
                                this.job(move || {
                                    Ok(Update::Reported(client.report(
                                        &card,
                                        Some(&reason),
                                        &catalog,
                                    )?))
                                });
                            }
                            cx.notify();
                        })),
                );
                div().v_flex().gap_3()
                    .when_some(self.preview.as_ref(), |d,card| d.child(div().font_weight(FontWeight::SEMIBOLD).child(card.content.display_title())))
                    .child(self.t("举报原因"))
                    .child(self.picker("recipe-report-reason", &self.report_reason, &[("方案信息不实","方案信息不实"),("广告或无关内容","广告或无关内容"),("重复分享","重复分享"),("其他问题","其他问题")],cx))
                    .child(div().text_sm().text_color(cx.theme().muted_foreground).child(self.t("仅在你电脑上无效可点“无用”。举报可撤销；三个不同已验证邮箱举报后暂时隐藏，由管理员审核。")))
            }
            Mode::Remove => div()
                .v_flex()
                .gap_3()
                .when_some(self.preview.as_ref(), |d, card| {
                    d.child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(card.content.display_title()),
                    )
                })
                .child(self.t("删除后，其他玩家将无法再查看或评价这个分享。此操作不可撤销。"))
                .child(
                    self.button("recipe-confirm-remove", "确认删除分享", cx)
                        .danger()
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let (Some(client), Some(card)) =
                                (this.client.clone(), this.preview.clone())
                            {
                                this.job(move || {
                                    client.remove(&card)?;
                                    Ok(Update::Removed)
                                });
                            }
                            cx.notify();
                        })),
                ),
        };
        let scroll_id = format!(
            "recommendations-scroll-{}-{}",
            self.mode as usize,
            if matches!(self.mode, Mode::Browse | Mode::Login) {
                "list"
            } else {
                self.preview
                    .as_ref()
                    .map(|c| c.id.as_str())
                    .unwrap_or("form")
            }
        );
        let scroll = self
            .scroll_handles
            .entry(scroll_id.clone())
            .or_default()
            .clone();
        let download_overlay = self
            .owner
            .update(cx, |owner, cx| owner.download_overlay(window, cx))
            .unwrap_or_else(|_| div().into_any_element());
        let is_list = matches!(self.mode, Mode::Browse | Mode::Login);
        let wide_preview = window.viewport_size().width >= window.rem_size() * 56.;
        let show_preview = match self.mode {
            Mode::Share => self.preview_expanded,
            Mode::Preview => {
                self.notes_expanded
                    && self
                        .preview
                        .as_ref()
                        .is_some_and(|c| !c.content.notes.trim().is_empty())
            }
            _ => false,
        };
        let pin_above = show_preview && !wide_preview;
        let body = if is_list {
            body
        } else {
            let editor = body;
            let pane = div()
                .relative()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .h_full()
                .child(
                    div()
                        .id(SharedString::from(scroll_id))
                        .v_flex()
                        .min_h_0()
                        .min_w_0()
                        .h_full()
                        .track_scroll(&scroll)
                        .overflow_y_scroll()
                        .child(editor.flex_shrink_0().min_w_0().pr_3()),
                )
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .child(Scrollbar::vertical(&scroll).mode(ScrollbarMode::Always)),
                );
            div()
                .h_flex()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .items_start()
                .gap_2()
                .child(pane)
                .when(show_preview && wide_preview, |d| {
                    d.child(self.preview_pane(true, window, cx))
                })
        };
        let content = div()
            .v_flex()
            .gap_2()
            .min_w_0()
            .text_sm()
            .when(self.mode != Mode::Preview, |d| d.child(top.flex_shrink_0()))
            .when(pin_above, |d| d.child(self.preview_pane(false, window, cx)))
            .child(body)
            .children(install.notice)
            .children(install.version)
            .child(
                div()
                    .h_flex()
                    // An unlinked game has no recommendation list to return to.
                    .when(
                        self.mode == Mode::Identity && self.identity.is_none(),
                        |d| d.hidden(),
                    )
                    .flex_wrap()
                    .flex_shrink_0()
                    .pt_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .justify_between()
                    .gap_2()
                    .child(
                        self.button(
                            "recipe-back",
                            if is_list || self.identity.is_none() {
                                "更换游戏关联"
                            } else {
                                "返回推荐"
                            },
                            cx,
                        )
                        .when(is_list, |b| b.ghost())
                        .when(!is_list, |b| b.outline().icon(IconName::ChevronLeft))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.pending_share = false;
                            this.mode = if this.mode == Mode::Browse || this.identity.is_none() {
                                this.find_candidates(true, cx);
                                Mode::Identity
                            } else {
                                Mode::Browse
                            };
                            this.message.clear();
                            // Direct entry from the game row skips browsing. Start the
                            // first load now rather than waiting for the next timer tick.
                            if this.mode == Mode::Browse && !this.loaded && !this.more_failed {
                                this.refresh(false);
                            }
                            cx.notify();
                        })),
                    )
                    .child(
                        div()
                            .h_flex()
                            .min_w_0()
                            .max_w_full()
                            .flex_wrap()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .when(is_list && self.more_failed, |d| {
                                d.child(
                                    self.button("recipe-retry", "重试", cx)
                                        .icon(IconName::RefreshCw)
                                        .outline()
                                        .disabled(self.busy || self.fetching)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.refresh(this.next.is_some());
                                            cx.notify();
                                        })),
                                )
                            })
                            .when_some(install.selection, |d, selected| {
                                d.child(
                                    div()
                                        .text_sm()
                                        .text_right()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(selected),
                                )
                            })
                            .child(
                                div()
                                    .h_flex()
                                    .gap_2()
                                    .flex_wrap()
                                    .children(install.menu)
                                    .children(primary),
                            ),
                    ),
            );
        div()
            .v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .font_family("Microsoft YaHei UI")
            .text_sm()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                content_title_bar(cx).child(
                    div()
                        .h_flex()
                        .gap_2()
                        .pl_3()
                        .min_w_0()
                        .child(match game_image {
                            Some(icon) => img(icon)
                                .size_4()
                                .object_fit(ObjectFit::Contain)
                                .into_any_element(),
                            None => Icon::new(GAME_ICON).size_4().into_any_element(),
                        })
                        .child(div().min_w_0().text_sm().child(game_title)),
                ),
            )
            .child(content.p_3().flex_1().min_h_0())
            .relative()
            .child(download_overlay)
    }
}
#[derive(Default)]
struct InstallFooter {
    version: Option<AnyElement>,
    menu: Option<AnyElement>,
    selection: Option<String>,
    notice: Option<AnyElement>,
}
impl Recommendations {
    fn avatar_button(&self, cx: &Context<Self>) -> Button {
        let id = self
            .client
            .as_ref()
            .and_then(rec::Client::author_id)
            .unwrap_or_default();
        let hint = self.t("更换头像");
        Button::new("recipe-avatar")
            .ghost()
            .tab_stop(true)
            .p_0()
            .w(rems(2.15))
            .h(rems(2.15))
            .child(portrait(
                self.avatar_slot.unwrap_or_default(),
                &id,
                "account-entry",
                1.92,
                cx,
            ))
            .tooltip(hint.clone())
            .accessibility_label(hint)
            .disabled(self.busy || self.account.read(cx).busy)
            .on_click(cx.listener(|this, _, window, cx| {
                avatars::choose(&this.account, this.tr.clone(), window, cx)
            }))
    }

    fn page_header(&self, cx: &Context<Self>) -> Div {
        let mut top = div().v_flex().gap_2();
        if self.mode == Mode::Share {
            let hint = self.t(if self.preview_expanded {
                "收起预览"
            } else {
                "展开预览"
            });
            let icon = if self.preview_expanded {
                gpui::assets::IconName::PanelRightClose
            } else {
                gpui::assets::IconName::PanelRightOpen
            };
            top = top.child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().font_weight(FontWeight::MEDIUM).child(self.t(
                        if self.editing.is_some() {
                            "编辑方案"
                        } else {
                            "分享我的方案"
                        },
                    )))
                    .when(self.logged_in(), |d| d.child(self.avatar_button(cx)))
                    .child(
                        self.button("recipe-toggle-preview", "方案预览", cx)
                            .icon(icon)
                            .ghost()
                            .selected(self.preview_expanded)
                            .tooltip(hint.clone())
                            .accessibility_label(hint)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.preview_expanded = !this.preview_expanded;
                                cx.notify();
                            })),
                    ),
            );
        }
        if self.mode == Mode::Identity {
            top = top.child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.t("更换游戏关联")),
            );
        }
        if matches!(self.mode, Mode::Browse | Mode::Login) {
            let list_controls = if self.loaded || self.busy || self.fetching {
                let summary = if self.loaded {
                    self.t("{0} 个方案").replace("{0}", &self.total.to_string())
                } else {
                    self.t("正在加载推荐…")
                };
                let owner = cx.weak_entity();
                let current = self.sort;
                let options = [
                    rec::CardSort::Likes,
                    rec::CardSort::Updated,
                    rec::CardSort::Downloads,
                ]
                .map(|sort| (sort, self.t(sort.label())));
                let sorting = self
                    .button("recipe-sort", current.label(), cx)
                    .icon(IconName::ChevronDown)
                    .disabled(self.busy)
                    .dropdown_menu(move |mut menu, _, _| {
                        for (sort, label) in options.clone() {
                            let owner = owner.clone();
                            menu = menu.item(
                                PopupMenuItem::new(label).checked(sort == current).on_click(
                                    move |_, _, cx| {
                                        let _ = owner.update(cx, |this, cx| {
                                            if this.sort != sort && !this.busy {
                                                this.sort = sort;
                                                this.clear_page();
                                                this.refresh(false);
                                                cx.notify();
                                            }
                                        });
                                    },
                                ),
                            );
                        }
                        menu
                    });
                Some(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(summary),
                        )
                        .child(sorting)
                        .pr_2()
                        .border_r_1()
                        .border_color(cx.theme().border),
                )
            } else {
                None
            };
            top = top.child(
                div()
                    .h_flex()
                    .gap_2()
                    .items_center()
                    .flex_wrap()
                    .children(list_controls)
                    .child(
                        self.button("recipe-refresh", "刷新", cx)
                            .disabled(self.busy || self.fetching)
                            .icon(IconName::RefreshCw)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.refresh(false);
                                cx.notify();
                            })),
                    )
                    .child(
                        self.button("recipe-share", "分享我的方案", cx)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_share(window, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        self.button(
                            "recipe-mine",
                            if self.mine {
                                "全部推荐"
                            } else {
                                "我的分享"
                            },
                            cx,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            if !this.logged_in() {
                                this.login(false, window, cx);
                            } else {
                                this.mine = !this.mine;
                                this.reported = false;
                                this.clear_page();
                                this.refresh(false);
                            }
                            cx.notify();
                        })),
                    )
                    .child(
                        self.button(
                            "recipe-my-reports",
                            if self.reported {
                                "全部推荐"
                            } else {
                                "我的举报"
                            },
                            cx,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            if !this.logged_in() {
                                this.login(false, window, cx);
                            } else {
                                this.reported = !this.reported;
                                this.mine = false;
                                this.clear_page();
                                this.refresh(false);
                            }
                            cx.notify();
                        })),
                    )
                    .child(div().flex_1())
                    .when(self.logged_in(), |row| row.child(self.avatar_button(cx)))
                    .child(
                        self.button(
                            "recipe-account",
                            if self.logged_in() {
                                "退出登录"
                            } else {
                                "邮箱登录"
                            },
                            cx,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            if this.logged_in() {
                                Account::sign_out(&this.account, this.tr.clone(), window, cx);
                            } else {
                                this.login(false, window, cx);
                            }
                            cx.notify();
                        })),
                    ),
            );
            if let Some(active) = self.identity.as_ref()
                && rec::GameLink::saved(&self.game, active).is_some()
            {
                let historical = self.show_history;
                top = top.child(
                    div().h_flex().gap_2().child(
                        self.button(
                            "recipe-switch-history",
                            if historical {
                                "返回平台条目"
                            } else {
                                "查看历史条目的分享"
                            },
                            cx,
                        )
                        .disabled(self.busy || self.operation_busy)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.use_group(!historical);
                            cx.notify();
                        })),
                    ),
                );
            } else if let Some(pair) = self.link_suggestion.clone()
                && self.game.extra.get("recommendation_link_ignored")
                    != Some(&serde_json::json!(pair))
            {
                let dismissed = serde_json::json!(pair);
                top = top.child(
                    div()
                        .v_flex()
                        .gap_1()
                        .child(
                            div().text_sm().whitespace_normal().child(
                                self.t("这两个条目是同一款游戏吗？{0} / {1}")
                                    .replace("{0}", &pair.platform.name)
                                    .replace("{1}", &pair.historical.name),
                            ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .gap_2()
                                .flex_wrap()
                                .child(
                                    self.button("recipe-confirm-link", "关联并保留历史分享", cx)
                                        .disabled(self.busy || self.operation_busy)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.set_game_choice(
                                                Some(pair.platform.clone()),
                                                Some(pair.clone()),
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    self.button("recipe-ignore-link", "忽略此关联", cx)
                                        .ghost()
                                        .disabled(self.busy || self.operation_busy)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.save_game_choice(cx, |game| {
                                                game.extra.insert(
                                                    "recommendation_link_ignored".into(),
                                                    dismissed.clone(),
                                                );
                                            });
                                            cx.notify();
                                        })),
                                ),
                        ),
                );
            }
        }
        if self.mode == Mode::Browse && self.client.as_ref().is_some_and(rec::Client::login_expired)
        {
            top = top.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(self.t("登录已失效，仍可浏览最新推荐；分享或评价时请重新登录。")),
            );
        }
        top
    }

    fn identity_page(&self, cx: &Context<Self>) -> Div {
        let ring = crate::ui_focus::visible(cx);
        let mut body = div().v_flex().gap_2().child(
            div()
                .h_flex()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(&self.query).small().focus_ring(ring)),
                )
                .child(
                    self.button("recipe-find-game", "查找已有游戏", cx)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.find_candidates(false, cx);
                            cx.notify();
                        })),
                ),
        );
        for candidate in self.candidates.iter().take(20) {
            let id = candidate.identity.clone();
            let mut metadata = Vec::new();
            if !candidate.original.is_empty() && candidate.original != id.name {
                metadata.push(candidate.original.clone());
            }
            metadata.extend(candidate.platforms.iter().map(|platform| self.t(platform)));
            if candidate.shared_count > 0 {
                metadata.push(
                    self.t("{0} 个公开分享")
                        .replace("{0}", &candidate.shared_count.to_string()),
                );
            }
            if metadata.is_empty() {
                metadata.push(self.t("玩家补充的游戏名，请核对后选择"));
            }
            body = body.child(
                div()
                    .h_flex()
                    .gap_2()
                    .px_2()
                    .py_1p5()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(div().font_weight(FontWeight::MEDIUM).child(id.name.clone()))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(metadata.join(" / ")),
                            ),
                    )
                    .child(
                        self.button(
                            SharedString::from(format!("recipe-game-{}", id.id)),
                            "选择这款游戏",
                            cx,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.bind(id.clone(), cx))),
                    ),
            );
        }
        body.when(self.game.extra.contains_key("recommendation_game"), |d| {
            d.child(
                self.button("recipe-reset-game", "恢复自动识别", cx)
                    .on_click(cx.listener(|this, _, _, cx| this.reset_identity(cx))),
            )
        })
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(self.t("没有找到？请填写完整游戏名，再创建独立条目。以后可更换关联。")),
        )
        .child(
            self.button("recipe-custom-game", "使用此名称创建游戏条目", cx)
                .on_click(cx.listener(|this, _, _, cx| {
                    match rec::GameIdentity::custom(&this.query.read(cx).value()) {
                        Ok(id) => this.bind(id, cx),
                        Err(e) => this.message = this.t(&e.to_string()),
                    }
                    cx.notify();
                })),
        )
    }

    // Read one form snapshot for both the preview and the submit action.
    // Link resolution and validation run only in the explicit submit job.
    fn draft_content(&self, cx: &App) -> Option<rec::Recipe> {
        let mut recipe = self.draft.clone()?;
        let title = self.title.read(cx).value().trim().to_owned();
        let update_suggestion = self.editing.is_none() && title == recipe.suggested_title();
        recipe.subtitle = self.subtitle.read(cx).value().trim().to_owned();
        recipe.notes = self.notes.read(cx).value().trim().to_owned();
        recipe.author_name = if self.account.read(cx).nickname.is_empty() {
            self.author_name.read(cx).value().trim().to_owned()
        } else {
            String::new()
        };
        let [douyin, bilibili, heybox, tutorial] = self
            .link_fields
            .each_ref()
            .map(|f| f.read(cx).value().trim().to_owned());
        // Linked homepages are resolved from the author on every read. A
        // snapshot in each post would keep stale URLs after disconnecting.
        recipe.links = if self.account.read(cx).linked().is_some() {
            rec::CreatorLinks {
                tutorial,
                ..Default::default()
            }
        } else {
            rec::CreatorLinks {
                douyin,
                bilibili,
                heybox,
                tutorial,
            }
        };
        recipe.edition = self.edition.read(cx).value().trim().to_owned();
        recipe.gpu_model = self.gpu_input.read(cx).value().trim().to_owned();
        recipe.title = if update_suggestion {
            recipe.suggested_title()
        } else if let Some(old) = &self.editing
            && title == old.content.display_title()
        {
            old.content.title.clone()
        } else {
            title
        };
        Some(recipe)
    }
    fn card_preview(&self, cx: &Context<Self>) -> Div {
        let mut panel = div().v_flex().min_w_0().gap_3().flex_shrink_0();
        if let Some(mut draft) = self.draft_content(cx) {
            if draft.title.is_empty() {
                draft.title = self.t("方案名称");
            }
            let author = self
                .client
                .as_ref()
                .and_then(rec::Client::author_id)
                .unwrap_or_default();
            let avatar = self
                .avatar_slot
                .or_else(|| self.editing.as_ref().map(|c| c.avatar))
                .unwrap_or_default();
            let sample = rec::Card::draft(draft, author, avatar, self.editing.as_ref());
            panel = panel.child(self.render_card(&sample, cards::Placement::Draft, cx));
            panel = panel.child(self.notes_panel(&sample.content.notes, cx));
            if let Some(name) = sample.content.required_gpu_name() {
                panel = panel.child(
                    div()
                        .h_flex()
                        .gap_2()
                        .items_center()
                        .text_sm()
                        .child(
                            div()
                                .text_color(cx.theme().muted_foreground)
                                .child(self.t("显卡改名")),
                        )
                        .child(div().flex_1().min_w_0().child(name.to_owned())),
                );
            }
        }
        panel
    }
    fn share_page(
        &self,
        window: &Window,
        primary: &mut Option<Button>,
        game_image: Option<Arc<RenderImage>>,
        cx: &Context<Self>,
    ) -> Div {
        let ring = crate::ui_focus::visible(cx);
        let mut body = div().v_flex().gap_3().min_w_0();
        if self.editing.is_some() {
            body = body.child(
                div()
                    .h_flex()
                    .gap_2()
                    .items_center()
                    .flex_wrap()
                    .child(
                        self.button("recipe-reload-installed", "读取当前安装方案", cx)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.read_installed(true);
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(self.t("更新后保留原有评价")),
                    ),
            );
        }
        if let Some(draft) = &self.draft {
            let field = |label: &str, control: AnyElement| {
                vec![
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .child(self.t(label))
                        .into_any_element(),
                    control,
                ]
            };
            let notes = self.notes_editor(window, cx);
            let had_icon = self.editing.as_ref().is_some_and(|card| card.own_game_icon);
            let mut fields = Vec::new();
            if game_image.is_some() || had_icon {
                let line = div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .when_some(game_image.clone(), |line, image| {
                        line.child(img(image).size(rems(2.)).object_fit(ObjectFit::Contain))
                    })
                    .child(
                        Checkbox::new("recipe-game-icon")
                            .checked(self.include_game_icon)
                            .disabled(self.busy)
                            .label(self.t(if had_icon {
                                "保留已分享的游戏图标"
                            } else {
                                "附带游戏图标，仅分享缩略图"
                            }))
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.include_game_icon = *checked;
                                cx.notify();
                            })),
                    );
                fields.push(field("游戏图标", line.into_any_element()));
            }
            fields.extend([
                field(
                    "方案名称",
                    Input::new(&self.title).focus_ring(ring).into_any_element(),
                ),
                field(
                    "副标题",
                    Input::new(&self.subtitle)
                        .focus_ring(ring)
                        .into_any_element(),
                ),
                field(
                    "游戏平台",
                    self.picker("recipe-platform", &draft.platform, rec::PLATFORMS, cx),
                ),
                field(
                    "游戏版本",
                    Input::new(&self.edition)
                        .focus_ring(ring)
                        .into_any_element(),
                ),
                field(
                    "实际显卡",
                    Input::new(&self.gpu_input)
                        .focus_ring(ring)
                        .into_any_element(),
                ),
                field(
                    "CPU 型号",
                    div()
                        .px_2()
                        .min_w_0()
                        .whitespace_normal()
                        .child(if draft.cpu_model.is_empty() {
                            self.t("未识别")
                        } else {
                            draft.cpu_model.clone()
                        })
                        .into_any_element(),
                ),
                field(
                    "图形接口",
                    self.picker(
                        "recipe-renderer",
                        &draft.renderer,
                        &[
                            ("unknown", "图形接口：未说明"),
                            ("dx12", "DX12"),
                            ("vulkan", "Vulkan"),
                            ("dx11", "DX11"),
                        ],
                        cx,
                    ),
                ),
                field(
                    "显卡改名",
                    self.alias_picker.as_ref().map_or_else(
                        || div().into_any_element(),
                        |state| {
                            Select::new(state)
                                .w_full()
                                .menu_max_h(rems(18.))
                                .focus_ring(ring)
                                .disabled(self.busy)
                                .into_any_element()
                        },
                    ),
                ),
                field("玩家备注", notes),
                field(
                    "分享者名字",
                    if self.account.read(cx).nickname.is_empty() {
                        Input::new(&self.author_name)
                            .focus_ring(ring)
                            .into_any_element()
                    } else {
                        let hint = self.t("修改昵称");
                        div()
                            .h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .child(self.account.read(cx).nickname.clone()),
                            )
                            .child(
                                Button::new("draft-nickname")
                                    .small()
                                    .ghost()
                                    .icon(gpui::assets::IconName::SquarePen)
                                    .accessibility_label(hint.clone())
                                    .tooltip(hint)
                                    .on_click(cx.listener(|this, _, w, cx| {
                                        account::edit_nickname(
                                            &this.account,
                                            this.tr.clone(),
                                            w,
                                            cx,
                                        )
                                    })),
                            )
                            .into_any_element()
                    },
                ),
            ]);
            let linked = self.account.read(cx).linked();
            if let Some(links) = linked {
                let mut row = div().h_flex().gap_2().items_center().px_1();
                for (_, icon, url) in account_links::platforms(links) {
                    if !url.is_empty() {
                        row = row.child(account_links::platform_icon(icon, 1.22, cx));
                    }
                }
                fields.push(field(
                    "个人主页",
                    row.child(
                        Button::new("draft-homepages")
                            .small()
                            .ghost()
                            .label(self.t("关联平台"))
                            .disabled(self.busy || self.account.read(cx).busy)
                            .on_click(cx.listener(|this, _, w, cx| {
                                account_links::open(&this.account, this.tr.clone(), w, cx)
                            })),
                    )
                    .into_any_element(),
                ));
            }
            for (label, input) in ["抖音主页", "哔哩哔哩主页", "小黑盒主页", "视频教程"]
                .into_iter()
                .zip(&self.link_fields)
                .skip(if linked.is_some() { 3 } else { 0 })
            {
                let target = input.clone();
                fields.push(field(
                    label,
                    Input::new(input)
                        .focus_ring(ring)
                        .on_paste(move |item, window, cx| {
                            account_links::paste(&target, item.text(), window, cx)
                        })
                        .into_any_element(),
                ));
            }
            body = body
                .child(self.recipe_table("recipe-share-fields", &["项目", "分享内容"], fields, cx))
                .child(self.recipe_summary(draft, cx))
                .child(self.parameter_comparison(draft, cx))
                .child(self.runtime_inventory(draft, None, true, cx))
                .child(div().text_xs().text_color(cx.theme().muted_foreground)
                    .child(self.t("以上内容将公开。仅分享你在这款游戏中测试可用的方案；不上传路径、日志、邮箱或原始配置文件。")));
            *primary = Some(
                self.button(
                    "recipe-publish",
                    if self.editing.is_some() {
                        "更新分享"
                    } else {
                        "确认分享"
                    },
                    cx,
                )
                .primary()
                .disabled(
                    self.busy
                        || self.notes.read(cx).value().chars().count() > rec::NOTES_LIMIT
                        || self.subtitle.read(cx).value().trim().chars().count() > 80,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let (Some(client), Some(mut recipe)) =
                        (this.client.clone(), this.draft_content(cx))
                    {
                        let rendered = game_image.clone();
                        let attach = this.include_game_icon;
                        let catalog = this.catalog.clone();
                        let submission = this.submission.clone();
                        let editing = this.editing.clone();
                        this.job(move || {
                            use rec::game_icons::{Change, Thumbnail};
                            let change = match (had_icon, attach, rendered) {
                                (true, false, _) => Change::Clear,
                                (false, true, Some(image)) => {
                                    let size = image.size(0);
                                    image
                                        .as_bytes(0)
                                        .and_then(|data| {
                                            Thumbnail::from_bgra(
                                                size.width.0 as u32,
                                                size.height.0 as u32,
                                                data,
                                            )
                                        })
                                        .map(Change::Attach)
                                        .unwrap_or_default()
                                }
                                _ => Change::Preserve,
                            };
                            recipe.links = recipe.links.prepare_for_sharing()?;
                            let card = if let Some(original) = editing {
                                client
                                    .update_share_with_icon(&original, &recipe, &catalog, &change)?
                            } else {
                                client.share_with_icon(&submission, &recipe, &catalog, &change)?
                            };
                            Ok(Update::Card(card))
                        });
                    }
                    cx.notify();
                })),
            );
        }
        body
    }

    fn preview_page(&self, footer: &mut InstallFooter, cx: &Context<Self>) -> Div {
        let mut body = div().v_flex().gap_2();
        if let Some(card) = &self.preview {
            let plan = self.patch_plan.as_ref();
            let recipe = plan.map_or(&card.content, |plan| &plan.recipe);
            let available = plan.map(|plan| plan.recipe.patch_version.as_str());
            let runtime_error = recipe
                .check_runtime_selection()
                .err()
                .map(|e| e.to_string());
            let blocked_here = self.runtime_plan.as_ref().is_some_and(|p| {
                p.values()
                    .any(|change| change.step == recommendation_runtimes::RuntimeStep::Unavailable)
            });
            let changed = available.is_ok_and(|v| v != card.content.patch_version);
            let (avatar, author_name) = self.byline(card, false, cx);
            let credit = div()
                .h_flex()
                .items_center()
                .flex_wrap()
                .min_w_0()
                .gap_2()
                .text_xs()
                .when(!author_name.is_empty(), |d| {
                    d.child(self.byline_label(card, &author_name, false, cx))
                })
                .child(
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .child(self.card_date(card)),
                );
            body = body
                .child(
                    div()
                        .h_flex()
                        .items_start()
                        .min_w_0()
                        .gap_2()
                        .pb_1()
                        .child(portrait(
                            avatar,
                            &card.author,
                            "detail-author-avatar",
                            2.1,
                            cx,
                        ))
                        .child(
                            div()
                                .v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_1()
                                .child(
                                    div()
                                        .text_size(rems(0.88))
                                        .whitespace_normal()
                                        .child(card.content.display_title()),
                                )
                                .when(!card.content.subtitle.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .text_sm()
                                            .whitespace_normal()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(card.content.subtitle.clone()),
                                    )
                                })
                                .child(credit),
                        )
                        .child(
                            div()
                                .h_flex()
                                .gap_1()
                                .flex_shrink_0()
                                .child(self.vote_button(card, true, false, cx))
                                .child(self.vote_button(card, false, false, cx))
                                .when(
                                    !card.content.notes.trim().is_empty() && !self.notes_expanded,
                                    |d| d.child(self.notes_toggle(cx)),
                                ),
                        ),
                )
                .when(
                    !card.content.platform.is_empty()
                        && card.content.platform != "unknown"
                        && card.content.platform != rec::platform(&self.game),
                    |d| {
                        d.child(
                            div().text_sm().text_color(cx.theme().warning).child(
                                self.t("此方案来自其他平台，请核对游戏版本和图形接口后使用。"),
                            ),
                        )
                    },
                )
                .child(self.recipe_summary(recipe, cx))
                .when(changed, |d| {
                    let original = self
                        .catalog
                        .release_package(&card.content.scheme, &card.content.patch_version)
                        .map_or_else(
                            || card.content.patch_version.clone(),
                            cloud::Package::release_label,
                        );
                    d.child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(
                                self.t("分享版为 {0}，下方显示当前选择的配置。")
                                    .replace("{0}", &original),
                            ),
                    )
                })
                .when_some(available.err(), |d, e| {
                    d.child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().warning)
                            .child(self.t(e)),
                    )
                })
                .children(plan.into_iter().flat_map(|p| &p.notices).map(|msg| {
                    div()
                        .text_sm()
                        .whitespace_normal()
                        .pl_2()
                        .border_l_2()
                        .border_color(cx.theme().warning)
                        .text_color(cx.theme().foreground)
                        .child(self.t(msg))
                }))
                .child(self.preview_sections(
                    recipe,
                    &card.content,
                    available.ok(),
                    runtime_error.is_none(),
                    cx,
                ));
            if changed
                && recipe.presets.is_some()
                && card
                    .content
                    .presets
                    .as_ref()
                    .is_some_and(|s| s.profile == rtx_fg_manager::upstream040::PROFILE)
                && available.is_ok_and(|v| {
                    rtx_fg_manager::upstream040::is_modern(
                        rtx_fg_manager::upstream040::profile_for_version(Some(v)),
                    )
                })
            {
                body = body.child(div().text_xs().text_color(cx.theme().warning)
                    .child(self.t("将按 0.4.1 转换旧参数：无 HUD 开启改为自动，Auto 预设改为 A；已取消的作用档位不再写入。")));
            }
            if changed
                && recipe.presets.is_some()
                && card.content.presets.as_ref().is_some_and(|s| {
                    s.profile == rtx_fg_manager::encore::PROFILE
                        && (s.values.contains_key("vsyncOff")
                            || s.values.contains_key("smoothMotionTuringVariant"))
                })
                && available.is_ok_and(|v| {
                    rtx_fg_manager::encore::field_available(
                        rtx_fg_manager::encore::field("vsync").expect("V-Sync metadata"),
                        Some(v),
                    )
                })
            {
                body =
                    body.child(div().text_xs().text_color(cx.theme().warning).child(self.t(
                        "旧版垂直同步设置将转换；RTX 20 平滑运动从 Encore 1.5.1 起固定使用 V2。",
                    )));
            }
            let runtime_notice = runtime_error
                .as_deref()
                .or(blocked_here.then_some("当前游戏的部分运行库无法安装。"));
            if let Some(error) = runtime_notice
                && self.selected_parts[2]
            {
                footer.notice = Some(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .gap_2()
                        .flex_shrink_0()
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().warning)
                                .child(self.t(error)),
                        )
                        .child(
                            self.button("recipe-skip-runtimes", "取消勾选运行库", cx)
                                .disabled(self.busy || self.operation_busy)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.selected_parts[2] = false;
                                    this.message.clear();
                                    cx.notify();
                                })),
                        )
                        .when(blocked_here, |panel| {
                            panel.child(
                                self.button("recipe-recheck-local", "重新检查", cx)
                                    .disabled(self.operation_busy)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.inspect_runtime_plan(cx);
                                        cx.notify();
                                    })),
                            )
                        })
                        .into_any_element(),
                );
            }
            if recipe.scheme == rtx_fg_manager::mfg_unlock::SCHEME && self.game.anti {
                footer.notice = Some(
                    div()
                        .v_flex()
                        .gap_1()
                        .flex_shrink_0()
                        .child(
                            div()
                                .text_xs()
                                .whitespace_normal()
                                .text_color(cx.theme().warning)
                                .child(self.t(rtx_fg_manager::mfg_unlock::PROTECTED_WARNING)),
                        )
                        .children(footer.notice.take())
                        .into_any_element(),
                );
            }
            // Pin the selector outside both scrolling panes. Keep it visible even
            // for retired releases that currently allow parameters only.
            let release = self
                .catalog
                .release_package(&recipe.scheme, &recipe.patch_version)
                .map_or_else(|| recipe.patch_version.clone(), |p| p.release_label());
            footer.version = Some(
                div()
                    .h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .child(div().text_sm().child(self.t("补丁版本")))
                    .child(self.patch_picker(recipe, &release, cx))
                    .into_any_element(),
            );
            let has_parameters = recipe.presets.is_some();
            if plan.is_ok_and(|p| !p.can_install()) {
                footer.menu = Some(
                    self.button("recipe-apply", "仅应用参数", cx)
                        .primary()
                        .disabled(
                            self.busy || self.operation_busy || (self.cached && self.fetching),
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.apply_selection(RecipeAction::ParametersOnly, window, cx)
                        }))
                        .into_any_element(),
                );
                return body;
            }
            let has_runtimes = recipe
                .runtimes
                .as_ref()
                .is_some_and(|r| !r.components.is_empty())
                || recipe.neural_runtime == "310.9.16";
            let parts = self.selected_parts;
            let action = RecipeAction::Selected {
                patch: parts[0],
                parameters: parts[1] && has_parameters,
                runtimes: parts[2] && has_runtimes,
            };
            if action.parameters()
                && rtx_fg_manager::silver_palace::eligible(
                    std::path::Path::new(&self.game.exe),
                    &recipe.scheme,
                    available.ok(),
                )
                && recipe
                    .presets
                    .as_ref()
                    .is_some_and(|p| rtx_fg_manager::silver_palace::uses_xess(&p.values))
            {
                body = body.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().primary)
                        .child(self.t(rtx_fg_manager::silver_palace::NOTICE)),
                );
            }
            let choices = [
                (0, self.t("补丁方案"), true),
                (1, self.t("参数"), has_parameters),
                (2, self.t("运行库"), has_runtimes),
            ];
            let selected = choices
                .iter()
                .filter(|(index, _, visible)| *visible && parts[*index])
                .map(|(_, label, _)| label.as_str())
                .collect::<Vec<_>>()
                .join(" / ");
            footer.selection = Some(if action.is_empty() {
                self.t("未选择安装内容")
            } else {
                self.t("已选择：{0}").replace("{0}", &selected)
            });
            let view = cx.entity().downgrade();
            footer.menu = Some(
                DropdownButton::new("recipe-install-options")
                    .button(
                        self.button("recipe-apply", "安装并应用", cx)
                            .disabled(
                                self.busy
                                    || self.operation_busy
                                    || (self.cached && self.fetching)
                                    || action.is_empty()
                                    || available.is_err()
                                    || (action.runtimes()
                                        && (runtime_notice.is_some()
                                            || self.runtime_plan.is_none())),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.apply_selection(action, window, cx)
                            })),
                    )
                    .primary()
                    .small()
                    .disabled(self.busy || self.operation_busy)
                    .menu_accessibility_label(self.t("选择安装内容"))
                    .dropdown_menu_with_anchor(Anchor::BottomRight, move |mut menu, _, _| {
                        for (index, label, visible) in &choices {
                            if !visible {
                                continue;
                            }
                            let index = *index;
                            let view = view.clone();
                            menu = menu.item(
                                PopupMenuItem::new(label.clone())
                                    .checked(parts[index])
                                    .on_click(move |_, _, cx| {
                                        let _ = view.update(cx, |this, cx| {
                                            if this.busy || this.operation_busy {
                                                return;
                                            }
                                            this.selected_parts[index] =
                                                !this.selected_parts[index];
                                            cx.notify();
                                        });
                                    }),
                            );
                        }
                        menu
                    })
                    .into_any_element(),
            );
        }
        body
    }
}

impl Manager {
    pub(super) fn recommendations(
        &mut self,
        exe: String,
        share: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.recommendations_at(exe, share, None, window, cx)
    }

    pub(super) fn recommendations_at(
        &mut self,
        exe: String,
        share: bool,
        requested: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dialog_active || self.utility_opening {
            return;
        }
        if let Some(handle) = self.recommendation_windows.get(&exe).copied() {
            cx.defer(move |cx| {
                let _ = handle.update(cx, |root, w, cx| {
                    w.activate_window();
                    if (share || requested.is_some())
                        && let Ok(root) = root.downcast::<Root>()
                        && let Ok(view) = root.read(cx).view().clone().downcast::<Recommendations>()
                    {
                        view.update(cx, |this, cx| {
                            if let Some(id) = requested {
                                // Never discard an editor, login, report, or a pending action.
                                if !this.busy
                                    && !this.pending_share
                                    && this.mode == Mode::Browse
                                    && this.client.is_some()
                                    && this.identity.is_some()
                                {
                                    this.clear_page();
                                    this.mine = false;
                                    this.reported = false;
                                    this.show_history = false;
                                    this.sort = rec::CardSort::Downloads;
                                    this.pending_pick = Some(id);
                                    this.refresh(false);
                                }
                            } else if this.mode == Mode::Login {
                                this.share_after_login = true;
                            } else if !matches!(
                                this.mode,
                                Mode::Share | Mode::Remove | Mode::Report
                            ) {
                                this.pending_share = true;
                                if this.identity.is_some() {
                                    this.mode = Mode::Browse;
                                }
                            }
                            cx.notify();
                        });
                    }
                });
            });
            return;
        }
        let Some(game) = self.c.games.iter().find(|g| g.exe == exe).cloned() else {
            return;
        };
        let work = window
            .display(cx)
            .map(|d| d.visible_bounds())
            .unwrap_or(window.bounds());
        let options = WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some(self.t("其他玩家分享的方案")),
                appears_transparent: true,
                ..Default::default()
            }),
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered_at(
                work.center(),
                size(
                    (window.rem_size() * 68.).min(work.size.width),
                    (window.rem_size() * 42.).min(work.size.height),
                ),
            ))),
            window_min_size: Some(size(
                px(500.).min(work.size.width),
                px(360.).min(work.size.height),
            )),
            ..Default::default()
        };
        let owner = cx.entity();
        // Release Manager before native creation can synchronously draw a view.
        self.utility_opening = true;
        cx.spawn(async move |_, cx| {
            let result_owner = owner.clone();
            let result = cx.open_window(options, move |window, cx| {
                window.on_window_should_close(cx, |window, cx| !window.has_active_dialog(cx));
                let view = owner.update(cx, |manager, cx| {
                    cx.new(|cx| {
                        let mut view = Recommendations::new(
                            owner.downgrade(),
                            game,
                            &manager.c,
                            manager.account.clone(),
                            share,
                            window,
                            cx,
                        );
                        if requested.is_some() {
                            view.sort = rec::CardSort::Downloads;
                            view.pending_pick = requested;
                        }
                        view
                    })
                });
                cx.new(|cx| Root::new(view, window, cx))
            });
            let result = result.await;
            result_owner.update(cx, |owner, cx| {
                owner.utility_opening = false;
                match result {
                    Ok(handle) => {
                        owner.recommendation_windows.insert(exe, handle.into());
                    }
                    Err(error) => owner.c.warning = Some(format!("{error:#}")),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
