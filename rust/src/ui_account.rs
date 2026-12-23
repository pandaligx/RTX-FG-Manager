//! Account controls shared by the library and every open recommendations window.
use super::*;
use gpui_component::popover::Popover;
use rtx_fg_manager::recommendations as rec;

pub(super) struct Account {
    data: PathBuf,
    pub(super) client: Option<rec::Client>,
    pub(super) generation: u64,
    pub(super) avatar: Option<u8>,
    pub(super) nickname: String,
    pub(super) nickname_edited: bool,
    pub(super) profiles: Option<rec::LinkedProfiles>,
    pub(super) busy: bool,
    login: Option<(WeakEntity<Login>, AnyWindowHandle)>,
    challenge: Option<(rec::Challenge, String, Instant)>,
    resend: Option<(String, Instant)>,
}

impl Account {
    pub(super) fn new(data: PathBuf, cx: &mut Context<Self>) -> Self {
        let root = data.clone();
        cx.spawn(async move |this, cx| {
            let result = smol::unblock(move || {
                if !root.join("recommendations/session.json").is_file() {
                    return None;
                }
                rec::Client::new(&root).ok()
            })
            .await;
            if let Some(client) = result {
                let _ = this.update(cx, |account, cx| {
                    if account.generation == 0 && account.client.is_none() {
                        account.adopt(client, cx);
                    }
                });
            }
        })
        .detach();
        Self {
            data,
            client: None,
            generation: 0,
            avatar: None,
            nickname: String::new(),
            nickname_edited: false,
            profiles: None,
            busy: false,
            login: None,
            challenge: None,
            resend: None,
        }
    }

    fn resend_in(&self, email: &str) -> u64 {
        self.resend
            .as_ref()
            .filter(|(sent, _)| sent.eq_ignore_ascii_case(email.trim()))
            .map_or(0, |(_, until)| seconds_left(*until))
    }

    pub(super) fn author(&self) -> Option<String> {
        self.client.as_ref().and_then(rec::Client::author_id)
    }

    pub(super) fn accept_profiles(&mut self, value: rec::LinkedProfiles, cx: &mut Context<Self>) {
        if value.is_newer_for(self.author().as_deref(), self.profiles.as_ref()) {
            self.profiles = Some(value);
            cx.notify();
        }
    }

    pub(super) fn linked(&self) -> Option<&rec::CreatorLinks> {
        self.profiles
            .as_ref()
            .filter(|p| p.revision > 0 && self.author().as_ref() == Some(&p.user))
            .map(|p| &p.links)
    }

    pub(super) fn adopt(&mut self, client: rec::Client, cx: &mut Context<Self>) {
        self.client = Some(client.clone());
        self.avatar = None;
        self.nickname.clear();
        self.nickname_edited = false;
        self.profiles = None;
        cx.notify();
        let Some(author) = client.author_id() else {
            return;
        };
        let generation = self.generation;
        cx.spawn(async move |this, cx| {
            let result = smol::unblock(move || {
                client.player_profile().or_else(|_| {
                    // Previous services only offer an avatar, without the nickname.
                    client.avatar().map(|avatar| rec::PlayerProfile {
                        avatar,
                        ..Default::default()
                    })
                })
            })
            .await;
            let _ = this.update(cx, |account, cx| {
                if account.generation == generation {
                    if account.author().as_ref() == Some(&author)
                        && let Ok(profile) = result
                    {
                        // Setting a portrait while the initial GET is in flight
                        // must not discard the account's saved nickname.
                        account.avatar.get_or_insert(profile.avatar);
                        if let Some(links) = profile.linked_profiles {
                            account.accept_profiles(links, cx);
                        }
                        if !account.nickname_edited {
                            account.nickname = profile.nickname;
                        }
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn change(&mut self, client: rec::Client, cx: &mut Context<Self>) {
        self.generation += 1;
        self.challenge = None;
        self.resend = None;
        self.adopt(client, cx);
    }

    pub(super) fn sign_out(
        account: &Entity<Self>,
        tr: i18n::Translator,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(mut client) = account
            .read(cx)
            .client
            .clone()
            .filter(rec::Client::logged_in)
        else {
            return;
        };
        if account.read(cx).busy
            || account
                .read(cx)
                .login
                .as_ref()
                .is_some_and(|(form, _)| form.upgrade().is_some())
        {
            return;
        }
        let handle = window.window_handle();
        account.update(cx, |account, cx| {
            account.busy = true;
            cx.notify();
            cx.spawn(async move |this, cx| {
                let (result, client) = smol::unblock(move || (client.logout(), client)).await;
                let _ = this.update(cx, |account, cx| {
                    account.busy = false;
                    if result.is_ok() || !client.logged_in() {
                        account.change(client, cx);
                    }
                    cx.notify();
                });
                if let Err(e) = result {
                    let _ = handle.update(cx, |_, w, cx| {
                        tasks::notify(tasks::FeedbackKind::Error, tr.t(&e.to_string()), w, cx)
                    });
                }
            })
            .detach();
        });
    }

    pub(super) fn login(
        account: &Entity<Self>,
        tr: i18n::Translator,
        window: &mut Window,
        cx: &mut App,
        cancel: impl Fn(&mut App) + 'static,
    ) -> bool {
        if window.has_active_dialog(cx) || account.read(cx).busy {
            return false;
        }
        if cfg!(target_os = "linux") {
            tasks::notify(
                tasks::FeedbackKind::Info,
                tr.t(rec::LOGIN_UNAVAILABLE),
                window,
                cx,
            );
            return false;
        }
        if let Some((form, handle)) = &account.read(cx).login
            && form.upgrade().is_some()
        {
            let handle = *handle;
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, w, _| w.activate_window());
            });
            return false;
        }
        let title: SharedString = tr
            .t(if account.read(cx).author().is_some() {
                "切换账号"
            } else {
                "邮箱登录"
            })
            .into();
        let editor = cx.new(|cx| Login::new(account.clone(), tr, window, cx));
        account.update(cx, |a, _| {
            a.login = Some((editor.downgrade(), window.window_handle()))
        });
        let email = editor.read(cx).email.clone();
        let owner = editor.clone();
        let cancel = Rc::new(cancel);
        let shared = account.clone();
        let dialog_id = window.open_dialog(cx, move |dialog, window, cx| {
            let cancel = cancel.clone();
            let shared = shared.clone();
            let can_close = !shared.read(cx).busy;
            dialog
                .centered()
                .width(
                    (window.rem_size() * 26.)
                        .min(window.viewport_size().width - window.rem_size() * 2.),
                )
                .title(title.clone())
                .keyboard(can_close)
                .overlay_closable(can_close)
                .close_button(can_close)
                .child(editor.clone())
                .on_close(move |_, _, cx| {
                    shared.update(cx, |a, _| a.login = None);
                    cancel(cx);
                })
        });
        owner.update(cx, |form, _| form.dialog_id = Some(dialog_id));
        window.defer(cx, move |window, cx| {
            email.read(cx).focus_handle(cx).focus(window, cx)
        });
        true
    }
}

impl Manager {
    pub(super) fn account_button(&self, collapsed: bool, cx: &Context<Self>) -> AnyElement {
        let account = self.account.read(cx);
        let author = account.author();
        let hint = self.t(if author.is_some() {
            "账号设置"
        } else {
            "邮箱登录"
        });
        let trigger = Button::new("sidebar-account")
            .ghost()
            .tab_stop(true)
            .focus_ring(crate::ui_focus::visible(cx))
            .accessibility_label(hint.clone())
            .tooltip(hint.clone())
            .p_0()
            .h(rems(2.7))
            .w_full()
            .disabled(account.busy)
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .when(collapsed, |d| d.justify_center())
                    .when(!collapsed, |d| d.w_full().px_1())
                    .child(if let Some(author) = &author {
                        avatars::portrait(
                            account.avatar.unwrap_or_default(),
                            author,
                            "account-face",
                            2.05,
                            cx,
                        )
                        .into_any_element()
                    } else {
                        Icon::new(gpui::assets::IconName::CircleUserRound)
                            .size(rems(1.62))
                            .into_any_element()
                    })
                    .when(!collapsed, |d| d.child(div().text_sm().child(hint))),
            );
        let Some(author) = author else {
            return trigger
                .on_click(cx.listener(|this, _, window, cx| {
                    if !this.dialog_active {
                        Account::login(&this.account, this.c.tr.clone(), window, cx, |_| {});
                    }
                }))
                .into_any_element();
        };
        let mut popup = Popover::new("sidebar-profile-popup")
            .anchor(Anchor::BottomLeft)
            .trigger(trigger)
            .open(self.account_menu)
            .on_open_change(cx.listener(|this, open, _, cx| {
                this.account_menu = *open;
                cx.notify();
            }))
            .w(rems(15.6))
            .p_1()
            .gap_0p5();
        if self.account_menu {
            popup = popup
                .child(
                    div()
                        .h_flex()
                        .gap_2()
                        .items_center()
                        .p_2()
                        .child(avatars::portrait(
                            account.avatar.unwrap_or_default(),
                            &author,
                            "menu-account-face",
                            2.2,
                            cx,
                        ))
                        .child(div().min_w_0().flex_1().text_sm().truncate().child(
                            if account.nickname.is_empty() {
                                format!(
                                    "{} {}",
                                    self.t("玩家"),
                                    author.chars().take(6).collect::<String>()
                                )
                            } else {
                                account.nickname.clone()
                            },
                        )),
                )
                .child(div().h(px(1.)).w_full().bg(cx.theme().border));
            for (key, icon, label) in [
                (0usize, gpui::assets::IconName::UserRoundPen, "更换头像"),
                (3, gpui::assets::IconName::SquarePen, "修改昵称"),
                (4, gpui::assets::IconName::Link2, "关联平台"),
                (1, gpui::assets::IconName::ArrowRightLeft, "切换账号"),
                (2, gpui::assets::IconName::LogOut, "退出登录"),
            ] {
                popup = popup.child(
                    Button::new(("profile-control", key))
                        .ghost()
                        .small()
                        .w_full()
                        .h(rems(2.3))
                        .tab_stop(true)
                        .disabled(account.busy)
                        .accessibility_label(self.t(label))
                        .child(
                            div()
                                .h_flex()
                                .w_full()
                                .items_center()
                                .gap_2()
                                .child(Icon::new(icon).size(rems(1.1)))
                                .child(
                                    div()
                                        .text_sm()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .child(self.t(label)),
                                )
                                .when(key == 4, |mut row| {
                                    if let Some(links) = account.linked() {
                                        for (_, path, url) in account_links::platforms(links) {
                                            if !url.is_empty() {
                                                row = row.child(account_links::platform_icon(
                                                    path, 1.0, cx,
                                                ));
                                            }
                                        }
                                    }
                                    row
                                }),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.account_menu = false;
                            cx.notify();
                            let account = this.account.clone();
                            let tr = this.c.tr.clone();
                            window.defer(cx, move |w, cx| match key {
                                0 => avatars::choose(&account, tr, w, cx),
                                3 => edit_nickname(&account, tr, w, cx),
                                4 => account_links::open(&account, tr, w, cx),
                                1 => {
                                    Account::login(&account, tr, w, cx, |_| {});
                                }
                                _ => Account::sign_out(&account, tr, w, cx),
                            });
                        })),
                );
            }
        }
        popup.into_any_element()
    }
}

pub(super) fn edit_nickname(
    account: &Entity<Account>,
    tr: i18n::Translator,
    window: &mut Window,
    cx: &mut App,
) {
    if window.has_active_dialog(cx) || account.read(cx).busy || account.read(cx).author().is_none()
    {
        return;
    }
    let original = account.read(cx).nickname.clone();
    let generation = account.read(cx).generation;
    let title: SharedString = tr.t("修改昵称").into();
    let input = cx.new(|cx| {
        let mut input = InputState::new(window, cx).placeholder(tr.t("玩家昵称"));
        input.set_value(original.clone(), window, cx);
        input
    });
    let form = cx.new(|cx: &mut Context<Nickname>| {
        cx.subscribe(&input, |view, _, _: &InputEvent, cx| {
            view.error.clear();
            cx.notify()
        })
        .detach();
        cx.observe(account, |_, _, cx| cx.notify()).detach();
        Nickname {
            account: account.clone(),
            generation,
            input: input.clone(),
            original,
            tr,
            saving: false,
            error: String::new(),
        }
    });
    window.open_dialog(cx, move |dialog, window, cx| {
        let closable = !form.read(cx).saving;
        dialog
            .centered()
            .width(
                (window.rem_size() * 25.)
                    .min(window.viewport_size().width - window.rem_size() * 2.),
            )
            .title(title.clone())
            .keyboard(closable)
            .overlay_closable(closable)
            .close_button(closable)
            .child(form.clone())
    });
    window.defer(cx, move |window, cx| {
        input.read(cx).focus_handle(cx).focus(window, cx)
    });
}

struct Nickname {
    account: Entity<Account>,
    generation: u64,
    input: Entity<InputState>,
    original: String,
    tr: i18n::Translator,
    saving: bool,
    error: String,
}
impl Nickname {
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let account = self.account.clone();
        let state = account.read(cx);
        if state.busy || self.saving || state.generation != self.generation {
            return;
        }
        let Some(client) = state.client.clone().filter(rec::Client::logged_in) else {
            return;
        };
        let value = self.input.read(cx).value().trim().to_owned();
        if !rec::valid_nickname(&value) || value == self.original {
            return;
        }
        self.saving = true;
        let generation = self.generation;
        account.update(cx, |a, cx| {
            a.busy = true;
            cx.notify()
        });
        cx.notify();
        let handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let result = smol::unblock(move || client.set_nickname(&value)).await;
            cx.update(|cx| {
                account.update(cx, |a, cx| {
                    if a.generation == generation
                        && let Ok(profile) = &result
                    {
                        a.nickname = profile.nickname.clone();
                        a.nickname_edited = true;
                        a.avatar = Some(profile.avatar);
                        if let Some(links) = &profile.linked_profiles {
                            a.accept_profiles(links.clone(), cx);
                        }
                    }
                    a.busy = false;
                    cx.notify();
                });
                let _ = handle.update(cx, |_, w, cx| {
                    let _ = this.update(cx, |editor, cx| {
                        editor.saving = false;
                        match result {
                            Ok(_) => {
                                w.close_dialog(cx);
                                tasks::notify(
                                    tasks::FeedbackKind::Success,
                                    editor.tr.t("昵称已更新"),
                                    w,
                                    cx,
                                );
                            }
                            Err(e) => editor.error = editor.tr.t(&e.to_string()),
                        }
                        cx.notify();
                    });
                });
            });
        })
        .detach();
    }
}
impl Render for Nickname {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.account.read(cx);
        let input = self.input.read(cx).value();
        let text = input.trim();
        let valid = rec::valid_nickname(text);
        let disable = self.saving
            || state.busy
            || self.generation != state.generation
            || state.author().is_none();
        let message = if !valid {
            self.tr.t("昵称最多 32 个字符，请勿使用邮箱或链接")
        } else {
            self.error.clone()
        };
        div()
            .v_flex()
            .gap_3()
            .w_full()
            .text_sm()
            .child(
                div()
                    .h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(avatars::portrait(
                        state.avatar.unwrap_or_default(),
                        &state.author().unwrap_or_default(),
                        "nickname-face",
                        2.4,
                        cx,
                    ))
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.input)
                                .disabled(disable)
                                .focus_ring(crate::ui_focus::visible(cx)),
                        ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(if valid {
                                cx.theme().muted_foreground
                            } else {
                                cx.theme().danger
                            })
                            .child(format!("{}/32", text.chars().count())),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .whitespace_normal()
                    .child(
                        self.tr
                            .t("昵称会显示在你分享的所有方案上。清空后恢复各方案原来的署名。"),
                    ),
            )
            .when(!message.is_empty(), |d| {
                d.child(div().text_sm().text_color(cx.theme().danger).child(message))
            })
            .child(
                div().h_flex().justify_end().child(
                    Button::new("save-nickname")
                        .small()
                        .primary()
                        .label(self.tr.t("保存"))
                        .disabled(disable || !valid || text == self.original)
                        .loading(self.saving)
                        .on_click(cx.listener(|editor, _, w, cx| editor.save(w, cx))),
                ),
            )
            .capture_key_down(cx.listener(|editor, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "enter" && !e.is_held && !editor.input.read(cx).is_composing()
                {
                    editor.save(w, cx);
                    w.prevent_default();
                    cx.stop_propagation();
                }
            }))
    }
}

struct Login {
    account: Entity<Account>,
    dialog_id: Option<gpui_component::dialog::DialogId>,
    tr: i18n::Translator,
    email: Entity<InputState>,
    show_suffixes: bool,
    suffix_index: usize,
    code: Entity<gpui::base::OtpState>,
    challenge: Option<(rec::Challenge, String)>,
    cooldown: u64,
    busy: bool,
    message: String,
    error: bool,
}
impl Login {
    fn new(
        account: Entity<Account>,
        tr: i18n::Translator,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let email = cx.new(|cx| InputState::new(window, cx).placeholder(tr.t("邮箱地址")));
        cx.subscribe_in(&email, window, |this, _, event, window, cx| {
            match event {
                InputEvent::Change => {
                    this.show_suffixes = true;
                    this.suffix_index = 0;
                    let address = this.email.read(cx).value().to_string();
                    let account = this.account.read(cx);
                    this.cooldown = account.resend_in(&address);
                    let matching = account.challenge.as_ref().filter(|(_, email, expires)| {
                        *expires > Instant::now() && email.eq_ignore_ascii_case(address.trim())
                    });
                    if this.challenge.as_ref().map(|(token, _)| &token.challenge)
                        != matching.map(|(token, _, _)| &token.challenge)
                    {
                        this.challenge =
                            matching.map(|(token, email, _)| (token.clone(), email.clone()));
                        this.code.update(cx, |s, cx| s.set_value("", window, cx));
                    }
                    this.message.clear();
                }
                InputEvent::Focus => this.show_suffixes = true,
                InputEvent::Blur => this.show_suffixes = false,
                _ => return,
            }
            cx.notify();
        })
        .detach();
        let code = cx.new(|cx| gpui::base::OtpState::new(6, window, cx).masked(false));
        cx.subscribe(&code, |_, _, _: &gpui::base::OtpEvent, cx| cx.notify())
            .detach();

        let challenge = account
            .read(cx)
            .challenge
            .as_ref()
            .filter(|(_, _, expires)| *expires > Instant::now())
            .map(|(token, email, _)| (token.clone(), email.clone()));
        if let Some((_, address)) = &challenge {
            email.update(cx, |input, cx| input.set_value(address.clone(), window, cx));
        }
        let cooldown = account.read(cx).resend_in(&email.read(cx).value());
        cx.spawn(async move |this, cx| {
            loop {
                smol::Timer::after(Duration::from_millis(250)).await;
                let Ok(()) = this.update(cx, |form, cx| {
                    let remaining = form
                        .account
                        .read(cx)
                        .resend_in(&form.email.read(cx).value());
                    if form.cooldown != remaining {
                        form.cooldown = remaining;
                        cx.notify();
                    }
                }) else {
                    break;
                };
            }
        })
        .detach();
        Self {
            account,
            tr,
            email,
            code,
            dialog_id: None,
            show_suffixes: false,
            suffix_index: 0,
            challenge,
            cooldown,
            busy: false,
            message: String::new(),
            error: false,
        }
    }

    fn t(&self, text: &str) -> String {
        self.tr.t(text)
    }

    fn show_error(&mut self, e: anyhow::Error, cx: &mut Context<Self>) {
        self.message = self.t(&e.to_string());
        self.error = true;
        self.busy = false;
        cx.notify();
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let email = self.email.read(cx).value().trim().to_owned();
        if self.busy || self.cooldown != 0 || !rec::valid_email(&email) {
            return;
        }
        let root = self.account.read(cx).data.clone();
        self.busy = true;
        self.message.clear();
        self.show_suffixes = false;
        cx.notify();
        let account = self.account.clone();
        cx.spawn_in(window, async move |this, cx| {
            let (result, email) = smol::unblock(move || {
                (
                    rec::Client::new(&root).and_then(|client| client.send_code(&email)),
                    email,
                )
            })
            .await;
            let _ = cx.update(|window, cx| {
                account.update(cx, |a, cx| {
                    if !a.login.as_ref().is_some_and(|(form, _)| form == &this) {
                        return;
                    }
                    let delay = match &result {
                        Ok(token) => {
                            a.challenge = Some((
                                token.clone(),
                                email.clone(),
                                Instant::now()
                                    + Duration::from_secs(token.expires_in.min(3600).into()),
                            ));
                            Duration::from_secs(token.retry_after.min(60).into())
                        }
                        Err(e) => {
                            let Some(delay) = rec::code_retry_delay(e) else {
                                return;
                            };
                            delay
                        }
                    };
                    a.resend = Some((email.clone(), Instant::now() + delay));
                    cx.notify();
                });
                let _ = this.update(cx, |form, cx| {
                    form.busy = false;
                    form.cooldown = form
                        .account
                        .read(cx)
                        .resend_in(&form.email.read(cx).value());
                    match result {
                        Ok(token) => {
                            if form
                                .email
                                .read(cx)
                                .value()
                                .trim()
                                .eq_ignore_ascii_case(&email)
                            {
                                form.challenge = Some((token, email));
                                form.show_suffixes = false;
                                form.code.update(cx, |s, cx| {
                                    s.set_value("", window, cx);
                                    s.focus(window, cx)
                                });
                                form.message = form.t("验证码已发送，请查看邮箱（含垃圾箱）");
                                form.error = false;
                            }
                            cx.notify();
                        }
                        Err(e)
                            if form
                                .email
                                .read(cx)
                                .value()
                                .trim()
                                .eq_ignore_ascii_case(&email) =>
                        {
                            form.show_error(e, cx);
                        }
                        Err(_) => cx.notify(),
                    }
                });
            });
        })
        .detach();
    }

    fn verify(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((challenge, address)) = &self.challenge else {
            return;
        };
        let code = self.code.read(cx).value().to_string();
        if self.busy
            || self.account.read(cx).busy
            || code.len() != 6
            || !code.bytes().all(|b| b.is_ascii_digit())
            || !self
                .email
                .read(cx)
                .value()
                .trim()
                .eq_ignore_ascii_case(address)
        {
            return;
        }
        self.busy = true;
        self.message.clear();
        let token = challenge.challenge.clone();
        let dialog_id = self.dialog_id;
        let root = self.account.read(cx).data.clone();
        let account = self.account.clone();
        account.update(cx, |a, cx| {
            a.busy = true;
            cx.notify()
        });
        let handle = window.window_handle();
        cx.notify();
        cx.spawn(async move |this, cx| {
            // Keep old requests tied to their original token. Verification
            // commits a distinct session atomically only after success.
            let result = smol::unblock(move || -> Result<_> {
                let mut next = rec::Client::new(&root)?;
                next.verify(&token, &code)?;
                Ok(next)
            })
            .await;
            cx.update(|cx| {
                account.update(cx, |a, cx| {
                    a.busy = false;
                    match result {
                        Ok(next) => {
                            if let Some(mut old) = a.client.take().filter(rec::Client::logged_in) {
                                smol::spawn(smol::unblock(move || {
                                    let _ = old.logout();
                                }))
                                .detach();
                            }
                            a.login = None;
                            a.change(next, cx);
                            cx.defer(move |cx| {
                                if let Some(id) = dialog_id {
                                    let _ = handle.update(cx, |_, window, cx| {
                                        window.close_dialog_by_id(id, cx)
                                    });
                                }
                            });
                        }
                        Err(e) => {
                            let _ = this.update(cx, |view, cx| view.show_error(e, cx));
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }
    fn pick_email(&mut self, value: String, window: &mut Window, cx: &mut Context<Self>) {
        self.email
            .update(cx, |s, cx| s.set_value(value, window, cx));
        self.show_suffixes = false;
        cx.notify();
    }
    fn login_form(&self, window: &Window, cx: &Context<Self>) -> Div {
        let ring = crate::ui_focus::visible(cx);
        let code = self.code.read(cx).value();
        let address = self.email.read(cx).value().trim().to_owned();
        let matches_address = self
            .challenge
            .as_ref()
            .is_some_and(|(_, email)| email.eq_ignore_ascii_case(&address));
        let login = Button::new("recipe-login")
            .small()
            .label(self.t("登录"))
            .focus_ring(ring)
            .primary()
            .w_full()
            .h(rems(2.15))
            .disabled(
                self.busy
                    || !matches_address
                    || code.len() != 6
                    || !code.bytes().all(|b| b.is_ascii_digit()),
            )
            .on_click(cx.listener(|this, _, window, cx| this.verify(window, cx)));
        let caption = if self.cooldown == 0 {
            self.t(if self.challenge.is_some() {
                "重新发送"
            } else {
                "发送验证码"
            })
        } else {
            self.t("{0}s 重新发送")
                .replace("{0}", &self.cooldown.to_string())
        };
        let disabled = self.busy || self.cooldown != 0 || !rec::valid_email(&address);
        let accent: Hsla = if cx.theme().is_dark() {
            rgb(0x79b8ff)
        } else {
            rgb(0x1462bd)
        }
        .into();
        let send = Button::new("recipe-send-code")
            .accessibility_label(caption.clone())
            .small()
            .ghost()
            .child(
                div()
                    .text_sm()
                    .text_color(if disabled && self.cooldown == 0 {
                        cx.theme().muted_foreground
                    } else {
                        accent
                    })
                    .child(caption),
            )
            .focus_ring(ring)
            .flex_shrink_0()
            .h(rems(2.))
            .disabled(disabled)
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        let suggestions = if self.show_suffixes {
            rec::email_suggestions(&address)
        } else {
            Vec::new()
        };
        let rows = suggestions.iter().enumerate().map(|(index, email)| {
            let email = email.clone();
            div()
                .id(("recipe-email-suggestion", index))
                .text_sm()
                .px_2()
                .py_0p5()
                .cursor_pointer()
                .when(index == self.suffix_index, |r| r.bg(cx.theme().muted))
                .hover(|r| r.bg(cx.theme().muted))
                .child(email.clone())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.pick_email(email.clone(), window, cx);
                    }),
                )
        });
        div()
            .v_flex()
            .w_full()
            .gap_3()
            .text_sm()
            .child(
                div()
                    .v_flex()
                    .gap_1()
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .rounded_md()
                            .px_2()
                            .h(rems(2.7))
                            .bg(cx.theme().muted)
                            .child(
                                Input::new(&self.email)
                                    .appearance(false)
                                    .bordered(false)
                                    .focus_ring(ring),
                            ),
                    )
                    .when(!suggestions.is_empty(), |d| {
                        d.child(
                            div()
                                .v_flex()
                                .border_1()
                                .border_color(cx.theme().border)
                                .rounded_sm()
                                .children(rows),
                        )
                    })
                    .capture_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                        if !this.show_suffixes {
                            return;
                        }
                        let list = rec::email_suggestions(this.email.read(cx).value().as_str());
                        if list.is_empty() {
                            return;
                        }
                        match e.keystroke.key.as_str() {
                            "down" => this.suffix_index = (this.suffix_index + 1) % list.len(),
                            "up" => {
                                this.suffix_index =
                                    (this.suffix_index + list.len() - 1) % list.len()
                            }
                            "escape" => this.show_suffixes = false,
                            "enter" => this.pick_email(
                                list[this.suffix_index.min(list.len() - 1)].clone(),
                                window,
                                cx,
                            ),
                            _ => return,
                        }
                        window.prevent_default();
                        cx.stop_propagation();
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .rounded_md()
                    .h(rems(2.7))
                    .bg(cx.theme().muted)
                    .px_2()
                    .gap_1()
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_start()
                            .flex_1()
                            .child(
                                div()
                                    .child(
                                        gpui_component::input::OtpInput::new(&self.code)
                                            .groups(1)
                                            .with_size(
                                                (window.rem_size() * 1.85)
                                                    .min(window.viewport_size().width / 8.),
                                            )
                                            .focus_ring(ring),
                                    )
                                    .capture_key_down(cx.listener(
                                        |this, e: &KeyDownEvent, window, cx| {
                                            if (e.keystroke.modifiers.control
                                                || e.keystroke.modifiers.platform)
                                                && e.keystroke.key == "v"
                                            {
                                                window.prevent_default();
                                                cx.stop_propagation();
                                                if let Some(text) = cx
                                                    .read_from_clipboard()
                                                    .and_then(|item| item.text())
                                                    && let Some(code) = rec::pasted_otp(&text)
                                                {
                                                    this.code.update(cx, |s, cx| {
                                                        s.set_value(code, window, cx)
                                                    });
                                                    cx.notify();
                                                }
                                            }
                                        },
                                    )),
                            ),
                    )
                    .child(send),
            )
            .when(!self.message.is_empty(), |panel| {
                panel.child(
                    div()
                        .text_xs()
                        .text_color(if self.error {
                            cx.theme().danger
                        } else {
                            cx.theme().muted_foreground
                        })
                        .child(self.message.clone()),
                )
            })
            .child(login)
    }
}
fn seconds_left(until: Instant) -> u64 {
    until
        .saturating_duration_since(Instant::now())
        .as_secs_f64()
        .ceil() as u64
}
impl Render for Login {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.login_form(window, cx)
    }
}
