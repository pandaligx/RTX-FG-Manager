//! Public homepages belong to the signed-in player. No platform credentials.
use super::account::Account;
use super::*;
use rtx_fg_manager::recommendations as rec;

pub(super) fn platforms(links: &rec::CreatorLinks) -> [(&'static str, &'static str, &String); 3] {
    [
        ("哔哩哔哩", "app/profile-bilibili.svg", &links.bilibili),
        ("抖音", "app/profile-douyin.svg", &links.douyin),
        ("小黑盒", "app/profile-heybox.svg", &links.heybox),
    ]
}

pub(super) fn platform_icon(path: &'static str, size: f32, cx: &App) -> Icon {
    let tone = match path {
        "app/profile-bilibili.svg" => cx.theme().magenta,
        "app/profile-heybox.svg" => cx.theme().blue,
        _ => cx.theme().foreground,
    };
    Icon::default().path(path).size(rems(size)).text_color(tone)
}

pub(super) fn paste(
    field: &Entity<InputState>,
    text: Option<String>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let Some(text) = text else {
        return false;
    };
    // Extract before single-line inputs strip the share message's line breaks.
    let clean = rec::extract_share_url(&text).unwrap_or_else(|_| text.replace(['\r', '\n'], " "));
    if clean == text {
        return false;
    }
    field.update(cx, |state, cx| state.replace(clean, window, cx));
    true
}

pub(super) fn open(
    account: &Entity<Account>,
    tr: i18n::Translator,
    window: &mut Window,
    cx: &mut App,
) {
    if window.has_active_dialog(cx) || account.read(cx).busy || account.read(cx).author().is_none()
    {
        return;
    }
    let title: SharedString = tr.t("关联平台").into();
    let form = cx.new(|cx: &mut Context<Profiles>| {
        let fields = [
            "https://space.bilibili.com/…",
            "https://www.douyin.com/user/…",
            "https://www.xiaoheihe.cn/bbs/user_profile_share?…",
        ]
        .map(|url| cx.new(|cx| InputState::new(window, cx).placeholder(url)));
        // Keep the last confirmed values visible during refresh, but never make
        // them writable before the editor has read the owner's current revision.
        if let Some(links) = account.read(cx).linked().cloned() {
            for (field, (_, _, url)) in fields.iter().zip(platforms(&links)) {
                field.update(cx, |s, cx| s.set_value(url.clone(), window, cx));
            }
        }
        for field in &fields {
            cx.subscribe(field, |this, _, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) {
                    this.error.clear();
                    cx.notify();
                }
            })
            .detach();
        }
        cx.observe(account, |_, _, cx| cx.notify()).detach();
        Profiles {
            account: account.clone(),
            generation: account.read(cx).generation,
            fields,
            tr,
            initial: None,
            suggestions: rec::CreatorLinks::default(),
            loading: false,
            saving: false,
            error: String::new(),
        }
    });
    let editor = form.clone();
    window.open_dialog(cx, move |dialog, w, cx| {
        let can_close = !form.read(cx).saving;
        dialog
            .centered()
            .width((w.rem_size() * 35.).min(w.viewport_size().width - w.rem_size() * 2.))
            .title(title.clone())
            .keyboard(can_close)
            .overlay_closable(false)
            .close_button(can_close)
            .child(form.clone())
    });
    window.defer(cx, move |w, cx| {
        editor.update(cx, |this, cx| this.load(w, cx))
    });
}

struct Profiles {
    account: Entity<Account>,
    generation: u64,
    fields: [Entity<InputState>; 3],
    tr: i18n::Translator,
    initial: Option<rec::LinkedProfiles>,
    suggestions: rec::CreatorLinks,
    loading: bool,
    saving: bool,
    error: String,
}

impl Profiles {
    fn client(&self, cx: &App) -> Option<rec::Client> {
        let account = self.account.read(cx);
        if account.busy || self.loading || self.saving || account.generation != self.generation {
            return None;
        }
        account.client.clone().filter(rec::Client::logged_in)
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.client(cx) else {
            return;
        };
        self.loading = true;
        self.error.clear();
        cx.notify();
        let handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let result = smol::unblock(move || client.profile_editor()).await;
            let _ = handle.update(cx, |_, w, cx| {
                let _ = this.update(cx, |form, cx| {
                    form.loading = false;
                    let account = form.account.read(cx);
                    if form.generation != account.generation {
                        cx.notify();
                        return;
                    }
                    match result {
                        Ok((value, suggestions))
                            if account.author().as_ref() == Some(&value.user) =>
                        {
                            form.account
                                .update(cx, |a, cx| a.accept_profiles(value, cx));
                            let Some(snapshot) = form.account.read(cx).profiles.clone() else {
                                return;
                            };
                            for (field, (_, _, url)) in
                                form.fields.iter().zip(platforms(&snapshot.links))
                            {
                                field.update(cx, |s, cx| s.set_value(url.clone(), w, cx));
                            }
                            if snapshot.revision == 0 {
                                form.suggestions = suggestions;
                            }
                            form.initial = Some(snapshot);
                            form.fields[0].read(cx).focus_handle(cx).focus(w, cx);
                        }
                        Ok(_) => form.error = form.tr.t("登录账号已更换，请重新打开关联平台"),
                        Err(e) => form.error = form.tr.t(&e.to_string()),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    fn input(&self, cx: &App) -> rec::CreatorLinks {
        let [bilibili, douyin, heybox] = self
            .fields
            .each_ref()
            .map(|f| f.read(cx).value().trim().to_owned());
        rec::CreatorLinks {
            bilibili,
            douyin,
            heybox,
            ..Default::default()
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(client), Some(previous)) = (self.client(cx), self.initial.clone()) else {
            return;
        };
        let input = self.input(cx);
        if input == previous.links || self.account.read(cx).profiles.as_ref() != Some(&previous) {
            return;
        }
        self.saving = true;
        self.error.clear();
        let account = self.account.clone();
        let generation = self.generation;
        account.update(cx, |state, cx| {
            state.busy = true;
            cx.notify();
        });
        cx.notify();
        let handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let saved = smol::unblock(move || client.set_linked_profiles(&previous, &input)).await;
            cx.update(|cx| {
                account.update(cx, |a, cx| {
                    a.busy = false;
                    if a.generation == generation
                        && let Ok(p) = &saved
                    {
                        a.accept_profiles(p.clone(), cx);
                    }
                    cx.notify();
                });
                let _ = handle.update(cx, |_, w, cx| {
                    let _ = this.update(cx, |form, cx| {
                        form.saving = false;
                        match saved {
                            Ok(value) => {
                                w.close_dialog(cx);
                                tasks::notify(
                                    tasks::FeedbackKind::Success,
                                    form.tr.t(if value.links.is_empty() {
                                        "已取消主页关联"
                                    } else {
                                        "主页已保存到账号"
                                    }),
                                    w,
                                    cx,
                                );
                            }
                            Err(e) => form.error = form.tr.t(&e.to_string()),
                        }
                        cx.notify();
                    });
                });
            });
        })
        .detach();
    }
}

impl Render for Profiles {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.account.read(cx);
        let switched = self.generation != state.generation || state.author().is_none();
        let stale = self.initial.is_some() && state.profiles != self.initial;
        let disabled = switched
            || stale
            || self.loading
            || self.saving
            || state.busy
            || self.initial.is_none();
        let message = if switched {
            self.tr.t("登录账号已更换，请重新打开关联平台")
        } else if stale {
            self.tr.t("主页已在其他设备更新，请重新打开关联平台")
        } else {
            self.error.clone()
        };
        let input = self.input(cx);
        let mut body = div().v_flex().gap_3().w_full().text_sm().child(
            div()
                .text_color(cx.theme().muted_foreground)
                .whitespace_normal()
                .child(
                    self.tr
                        .t("粘贴个人主页链接或分享文案。保存后，你的新旧方案都会显示这些主页。"),
                ),
        );
        for (field, (name, icon, _)) in self.fields.iter().zip(platforms(&input)) {
            let target = field.clone();
            body = body.child(
                div()
                    .h_flex()
                    .w_full()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .w(rems(7.0))
                            .flex_shrink_0()
                            .child(platform_icon(icon, 1.3, cx))
                            .child(div().truncate().child(self.tr.t(name))),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(field)
                                .disabled(disabled)
                                .cleanable(!disabled)
                                .focus_ring(crate::ui_focus::visible(cx))
                                .on_paste(move |item, w, cx| paste(&target, item.text(), w, cx)),
                        ),
                    ),
            );
        }
        if !disabled && !self.suggestions.is_empty() && input.is_empty() {
            body = body.child(
                div()
                    .h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .whitespace_normal()
                            .text_color(cx.theme().muted_foreground)
                            .child(self.tr.t("旧方案里有主页链接，导入后请核对并保存。")),
                    )
                    .child(
                        Button::new("profile-links-import")
                            .small()
                            .tab_stop(true)
                            .label(self.tr.t("从我的分享导入"))
                            .on_click(cx.listener(|this, _, w, cx| {
                                if this.client(cx).is_none()
                                    || !this.input(cx).is_empty()
                                    || this.initial.as_ref().is_none_or(|p| p.revision != 0)
                                    || this.account.read(cx).profiles != this.initial
                                {
                                    return;
                                }
                                for (field, (_, _, url)) in
                                    this.fields.iter().zip(platforms(&this.suggestions))
                                {
                                    field.update(cx, |state, cx| {
                                        state.set_value(url.clone(), w, cx)
                                    });
                                }
                                cx.notify();
                            })),
                    ),
            );
        }
        let retry = self.initial.is_none() && !self.loading && !switched;
        let hint = if self.loading {
            "正在读取账号主页…"
        } else if disabled {
            ""
        } else if self.initial.as_ref().is_some_and(|v| v.links != input) {
            "保存后同步到所有设备"
        } else if input.is_empty() {
            "当前账号尚未关联主页"
        } else {
            "已同步，清空链接并保存可取消关联"
        };
        body.when(!message.is_empty(), |d| {
            d.child(
                div()
                    .text_color(cx.theme().danger)
                    .whitespace_normal()
                    .child(message),
            )
        })
        .child(
            div()
                .h_flex()
                .w_full()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal()
                        .text_color(cx.theme().muted_foreground)
                        .child(self.tr.t(hint)),
                )
                .child(
                    Button::new("profile-links-save")
                        .primary()
                        .small()
                        .label(self.tr.t(if retry { "重试" } else { "保存" }))
                        .loading(self.saving || self.loading)
                        .disabled(
                            state.busy
                                || (!retry
                                    && (disabled
                                        || self.initial.as_ref().is_none_or(|v| v.links == input))),
                        )
                        .on_click(cx.listener(move |this, _, w, cx| {
                            if retry {
                                this.load(w, cx)
                            } else {
                                this.save(w, cx)
                            }
                        })),
                ),
        )
        .capture_key_down(cx.listener(|this, e: &KeyDownEvent, w, cx| {
            if e.keystroke.key == "enter"
                && !e.is_held
                && this.fields.iter().all(|f| !f.read(cx).is_composing())
            {
                this.save(w, cx);
                w.prevent_default();
                cx.stop_propagation();
            }
        }))
    }
}
