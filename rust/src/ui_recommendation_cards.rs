//! The editor and the feed render the same card. Never run actions on a draft.
use super::*;
use gpui::IntoElement;
use gpui::assets::IconName as Glyph;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Placement {
    Draft,
    Personal,
    Public(usize),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Achievement {
    Recommended,
    Featured,
    Trending,
    Hot,
    TopHit,
}

fn achievements(likes: u64, downloads: Option<u64>) -> [Option<Achievement>; 2] {
    use Achievement::{Featured, Hot, Recommended, TopHit, Trending};
    [
        match likes {
            21.. => Some(Featured),
            11.. => Some(Recommended),
            _ => None,
        },
        match downloads {
            Some(2000..) => Some(TopHit),
            Some(1000..) => Some(Hot),
            Some(50..) => Some(Trending),
            _ => None,
        },
    ]
}

impl Achievement {
    fn badge(self, id: &str, tr: &i18n::Translator, cx: &App) -> impl IntoElement {
        let (glyph, label, tooltip, index) = match self {
            Self::Recommended => (Glyph::BadgeCheck, "推荐", "获得超过 10 个赞", 0),
            Self::Featured => (Glyph::Gem, "精品", "获得超过 20 个赞", 1),
            Self::Trending => (Glyph::TrendingUp, "热门", "下载量达到 50 次", 2),
            Self::Hot => (Glyph::Flame, "火爆", "下载量达到 1,000 次", 3),
            Self::TopHit => (Glyph::Crown, "爆款", "下载量达到 2,000 次", 4),
        };
        let ink = crate::ui_themes::badge_ink(cx.theme())[index];
        let hint = tr.t(tooltip);
        div()
            .id(SharedString::from(format!("badge-{id}-{index}")))
            .h_flex()
            .flex_shrink_0()
            .items_center()
            .gap_1()
            .px_1p5()
            .h(rems(1.32))
            .rounded_md()
            .bg(ink.opacity(0.10))
            .text_color(ink)
            .text_xs()
            .child(Icon::new(glyph).size(rems(0.92)))
            .child(tr.t(label))
            .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
    }
}

#[derive(IntoElement)]
struct VideoPlay(f32);

impl RenderOnce for VideoPlay {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        use std::f32::consts::TAU;
        let color: Hsla = if cx.theme().is_dark() {
            rgb(0x79b8ff)
        } else {
            rgb(0x2174e0)
        }
        .into();
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let unit = bounds.size.width.min(bounds.size.height) / 24.;
                let center = bounds.center();
                let at = |x: f32, y: f32| point(center.x + unit * x, center.y + unit * y);
                let angle = TAU * self.0;
                let pulse = 1. + angle.sin() * 0.07;
                let mut triangle = PathBuilder::fill();
                triangle.move_to(at(-2.65 * pulse, -4.6 * pulse));
                triangle.line_to(at(4.8 * pulse, 0.));
                triangle.line_to(at(-2.65 * pulse, 4.6 * pulse));
                triangle.close();
                if let Ok(path) = triangle.build() {
                    window.paint_path(path, color);
                }
                for (length, shade) in [(1.0, color.opacity(0.24)), (0.61, color)] {
                    let mut arc = PathBuilder::stroke(unit * 2.3);
                    let radius = unit * 9.65;
                    let on_ring = |a: f32| at(a.cos() * 9.65, a.sin() * 9.65);
                    arc.move_to(on_ring(angle));
                    for i in 1..=3 {
                        arc.arc_to(
                            point(radius, radius),
                            px(0.),
                            false,
                            true,
                            on_ring(angle + TAU * length * i as f32 / 3.),
                        );
                    }
                    if let Ok(path) = arc.build() {
                        window.paint_path(path, shade);
                    }
                }
            },
        )
        .size(rems(1.45))
        .flex_shrink_0()
    }
}

impl Recommendations {
    pub(super) fn browse(&self, cx: &Context<Self>) -> Div {
        let mut body = div().v_flex().min_w_0().min_h_0().flex_1();
        if self.cards.is_empty() {
            if self.loaded && !self.busy && !self.fetching && !self.more_failed {
                let empty = if self.reported {
                    "你还没有举报这款游戏的方案"
                } else if self.mine {
                    "此邮箱还没有分享这款游戏的方案。请使用分享时的邮箱登录。"
                } else {
                    "这款游戏还没有推荐方案。测试可用后，欢迎分享。"
                };
                body = body.child(
                    div()
                        .py_6()
                        .text_center()
                        .text_color(cx.theme().muted_foreground)
                        .child(self.t(empty)),
                );
            }
        } else {
            let rows = list(
                self.list.clone(),
                cx.processor(|this, i: usize, _, cx| {
                    let mut row = div().w_full().pb_2().pt_0p5().px_0p5();
                    if let Some(card) = this.cards.get(i) {
                        let placement = if this.mine || this.reported || card.status != "visible" {
                            Placement::Personal
                        } else {
                            Placement::Public(i + 1)
                        };
                        row = row.child(this.render_card(card, placement, cx));
                    }
                    row.into_any_element()
                }),
            )
            .flex_1()
            .min_h_0()
            .pr_3();
            body = body.child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .v_flex()
                    .child(rows)
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .child(Scrollbar::vertical(&self.list).mode(ScrollbarMode::Always)),
                    ),
            );
        }
        body
    }

    pub(super) fn open_card(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.busy || self.mode != Mode::Browse {
            return;
        }
        let Some(card) = self
            .cards
            .iter()
            .find(|c| c.id == id && c.status != "hidden")
        else {
            return;
        };
        self.selected_parts = [true; 3];
        self.preview = Some(card.clone());
        self.notes_expanded = true;
        self.preview_scroll = ScrollHandle::default();
        self.mode = Mode::Preview;
        self.inspect_runtime_plan(cx);
        self.message.clear();
        cx.notify();
    }

    pub(super) fn byline(&self, card: &rec::Card, sample: bool, cx: &App) -> (u8, String) {
        let profile = self.account.read(cx);
        let own = sample || card.mine || profile.author().as_deref() == Some(card.author.as_str());
        let avatar = if own {
            profile.avatar.unwrap_or(card.avatar)
        } else {
            card.avatar
        };
        let name = if own && !profile.nickname.is_empty() {
            &profile.nickname
        } else if own && profile.nickname_edited {
            card.own_signature
                .as_ref()
                .unwrap_or(&card.content.author_name)
        } else {
            &card.content.author_name
        };
        (avatar, name.clone())
    }

    pub(super) fn byline_label(
        &self,
        card: &rec::Card,
        name: &str,
        sample: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let editable = !sample && card.mine && self.logged_in() && !self.busy;
        let hint = if editable {
            self.t("修改昵称")
        } else {
            name.to_owned()
        };
        div()
            .id(SharedString::from(format!("card-signature-{}", card.id)))
            .max_w(rems(8.))
            .truncate()
            .text_color(cx.theme().foreground)
            .child(name.to_owned())
            .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
            .when(editable, |d| {
                d.cursor_pointer()
                    .hover(|s| s.text_color(cx.theme().link))
                    .on_click(cx.listener(|this, _, w, cx| {
                        account::edit_nickname(&this.account, this.tr.clone(), w, cx)
                    }))
            })
    }

    pub(super) fn render_card(
        &self,
        card: &rec::Card,
        placement: Placement,
        cx: &Context<Self>,
    ) -> Div {
        let sample = placement == Placement::Draft;
        let medal = match placement {
            Placement::Public(rank) => {
                crate::ui_themes::podium(cx.theme(), rank).map(|(edge, ink)| (rank, edge, ink))
            }
            _ => None,
        };
        let badges = if sample || card.status != "visible" {
            [None, None]
        } else {
            achievements(card.likes, card.downloads)
        };
        let decorated = badges.iter().any(Option::is_some);
        let (title, subtitle) = card.content.card_lines();
        let (avatar, name) = self.byline(card, sample, cx);
        let mut copy = div().v_flex().flex_1().min_w_0().gap_0p5();
        let active = !sample && !self.busy && card.status != "hidden";
        let title_hint = self.t("查看完整方案");
        let title_id = card.id.clone();
        let label = div()
            .id(SharedString::from(format!("recipe-title-{}", card.id)))
            .text_size(rems(0.82))
            .line_height(rems(1.22))
            .font_weight(FontWeight::NORMAL)
            .whitespace_normal()
            .line_clamp(2)
            .min_w_0()
            .child(title)
            .when(active, |label| {
                label
                    .cursor_pointer()
                    .hover(|s| s.text_color(cx.theme().link))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_card(&title_id, cx)))
                    .tooltip(move |window, cx| Tooltip::new(title_hint.clone()).build(window, cx))
            });
        copy = copy.child(
            div()
                .h_flex()
                .items_start()
                .justify_between()
                .gap_2()
                .min_w_0()
                .child(div().flex_1().min_w_0().child(label))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .flex_shrink_0()
                        .child(self.card_date(card)),
                ),
        );
        if !subtitle.is_empty() || !name.is_empty() || decorated {
            copy = copy.child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .flex_1()
                            .when(!name.is_empty(), |d| {
                                d.child(self.byline_label(card, &name, sample, cx))
                            })
                            .when(!subtitle.is_empty(), |d| {
                                d.child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "recipe-subtitle-{}",
                                            card.id
                                        )))
                                        .min_w_0()
                                        .flex_1()
                                        .when(!name.is_empty(), |d| {
                                            d.border_l_1().border_color(cx.theme().border).pl_2()
                                        })
                                        .whitespace_normal()
                                        .line_clamp(2)
                                        .child(subtitle.clone())
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(subtitle.clone()).build(window, cx)
                                        }),
                                )
                            }),
                    )
                    .when(decorated, |d| {
                        d.child(
                            div().h_flex().gap_1().flex_shrink_0().children(
                                badges
                                    .into_iter()
                                    .flatten()
                                    .map(|b| b.badge(&card.id, &self.tr, cx)),
                            ),
                        )
                    }),
            );
        }
        let header = div()
            .h_flex()
            .items_start()
            .gap_2()
            .min_w_0()
            .child(
                div()
                    .relative()
                    .flex_shrink_0()
                    .child(portrait(
                        avatar,
                        &card.author,
                        SharedString::from(format!("card-avatar-{}", card.id)),
                        2.32,
                        cx,
                    ))
                    .when_some(medal, |d, (rank, edge, ink)| {
                        d.child(
                            div()
                                .absolute()
                                .bottom(rems(-0.22))
                                .right(rems(-0.22))
                                .size(rems(1.14))
                                .rounded_full()
                                .border_1()
                                .border_color(edge)
                                .bg(cx.theme().popover)
                                .text_color(ink)
                                .font_semibold()
                                .text_xs()
                                .h_flex()
                                .items_center()
                                .justify_center()
                                .child(rank.to_string()),
                        )
                    }),
            )
            .child(copy);
        let choose = card.id.clone();
        let action = |key: &str, label: &str, icon: &'static str, light: u32, dark: u32| {
            let hint = self.t(label);
            let color = rgb(if cx.theme().is_dark() { dark } else { light });
            Button::new(SharedString::from(format!("recipe-{key}-{}", card.id)))
                .ghost()
                .p_0()
                .w(rems(1.92))
                .h(rems(1.92))
                .focus_ring(crate::ui_focus::visible(cx))
                .tab_stop(!sample)
                .disabled(!sample && self.busy)
                .child(
                    Icon::default()
                        .path(icon)
                        .text_color(color)
                        .size(rems(1.36)),
                )
                .accessibility_label(hint.clone())
                .tooltip(hint)
        };
        let mut view_actions = div().h_flex().items_center().gap_1().child(
            action(
                "preview",
                "查看完整方案",
                "app/card-view.svg",
                0x2564ce,
                0x80b6ff,
            )
            .disabled(!sample && !active)
            .on_click(cx.listener(move |this, _, _, cx| {
                if !sample {
                    this.open_card(&choose, cx)
                }
            })),
        );
        if card.status != "hidden" && !card.content.links.tutorial.is_empty() {
            let hint = self.t("看视频教程");
            let mut button =
                Button::new(SharedString::from(format!("recipe-tutorial-{}", card.id)))
                    .small()
                    .ghost()
                    .p_0()
                    .w(rems(1.84))
                    .h(rems(1.84))
                    .accessibility_label(hint.clone())
                    .tooltip(hint)
                    .tab_stop(!sample)
                    .focus_ring(crate::ui_focus::visible(cx))
                    .disabled(!sample && self.busy);
            if !sample {
                let url = card.content.links.tutorial.clone();
                button = button.on_click(move |_, _, cx| cx.open_url(&url));
            }
            let video = if cx.reduce_motion() {
                VideoPlay(0.).into_any_element()
            } else {
                VideoPlay(0.)
                    .with_animation(
                        SharedString::from(format!("video-ring-{}", card.id)),
                        Animation::new(Duration::from_millis(2400)).repeat_synced(),
                        |_, t| VideoPlay(t),
                    )
                    .into_any_element()
            };
            view_actions = view_actions.child(button.child(video));
        }
        let state = self.account.read(cx);
        let links = if sample || state.author().as_deref() == Some(card.author.as_str()) {
            state.linked().unwrap_or(&card.content.links)
        } else {
            &card.content.links
        };
        for ((_, icon, url), site) in account_links::platforms(links).into_iter().zip([
            "访问他的哔哩哔哩",
            "访问他的抖音",
            "访问他的小黑盒",
        ]) {
            if url.is_empty() || card.status == "hidden" {
                continue;
            }
            let hint = self.t(site);
            let mut profile =
                Button::new(SharedString::from(format!("profile-{}-{site}", card.id)))
                    .ghost()
                    .p_0()
                    .w(rems(1.68))
                    .h(rems(1.84))
                    .child(account_links::platform_icon(icon, 1.2, cx))
                    .accessibility_label(hint.clone())
                    .tooltip(hint)
                    .tab_stop(!sample);
            if !sample {
                let url = url.clone();
                profile = profile.on_click(move |_, _, cx| cx.open_url(&url));
            }
            view_actions = view_actions.child(profile);
        }
        let mut actions = div()
            .h_flex()
            .items_center()
            .gap_1()
            .flex_wrap()
            .child(view_actions);
        let mut feedback = div()
            .h_flex()
            .gap_1()
            .items_start()
            .child(self.vote_button(card, true, sample, cx))
            .child(self.vote_button(card, false, sample, cx))
            .child(
                div()
                    .id(SharedString::from(format!("recipe-downloads-{}", card.id)))
                    .v_flex()
                    .items_center()
                    .justify_center()
                    .gap(px(1.))
                    .min_w(rems(2.2))
                    .h(rems(2.4))
                    .text_color(cx.theme().muted_foreground)
                    .child(Icon::new(gpui::assets::IconName::Download).size(rems(1.05)))
                    .child(
                        div()
                            .text_xs()
                            .line_height(rems(1.))
                            .child(card.downloads.map_or_else(|| "—".into(), |n| n.to_string())),
                    )
                    .tooltip({
                        let hint = self.t("下载量");
                        move |window, cx| Tooltip::new(hint.clone()).build(window, cx)
                    }),
            );
        if card.mine && !sample {
            let edit = card.id.clone();
            let remove = edit.clone();
            actions = actions
                .child(div().mx_1().h(rems(1.05)).w(px(1.)).bg(cx.theme().border))
                .child(
                    action("edit", "编辑方案", "app/card-edit.svg", 0x107f78, 0x62d3be).on_click(
                        cx.listener(move |this, _, window, cx| {
                            if let Some(card) = this.cards.iter().find(|c| c.id == edit).cloned() {
                                this.edit_share(card, window, cx)
                            }
                        }),
                    ),
                )
                .child(
                    action(
                        "remove",
                        "删除分享",
                        "app/card-remove.svg",
                        0xbf4256,
                        0xff8390,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.preview = this.cards.iter().find(|c| c.id == remove).cloned();
                        this.mode = Mode::Remove;
                        cx.notify();
                    })),
                );
        } else {
            let report = card.id.clone();
            let report_hint = self.t(if card.reported {
                "撤销举报"
            } else {
                "举报"
            });
            feedback = feedback.child(
                self.button(
                    SharedString::from(format!("recipe-report-{}", card.id)),
                    "",
                    cx,
                )
                .small()
                .ghost()
                .icon(gpui::assets::IconName::Flag)
                .h(rems(1.55))
                .selected(card.reported)
                .accessibility_label(report_hint.clone())
                .tooltip(report_hint)
                .tab_stop(!sample)
                .disabled(!sample && (self.busy || self.cached))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if sample {
                        return;
                    }
                    if !this.logged_in() {
                        this.login(false, window, cx);
                    } else if let Some(client) = this.client.clone() {
                        let Some(card) = this.cards.iter().find(|c| c.id == report).cloned() else {
                            return;
                        };
                        if card.reported {
                            let catalog = this.catalog.clone();
                            this.job(move || {
                                Ok(Update::Reported(client.report(&card, None, &catalog)?))
                            });
                        } else {
                            this.preview = Some(card);
                            this.mode = Mode::Report;
                        }
                    }
                    cx.notify();
                })),
            );
        }

        div()
            .v_flex()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .rounded_lg()
            .border_1()
            .border_color(medal.map_or(cx.theme().border, |(_, edge, _)| edge))
            .bg(cx.theme().popover)
            .shadow_xs()
            .overflow_hidden()
            .px_3()
            .pt_2()
            .pb_1p5()
            .gap_1p5()
            .child(header)
            .child(
                div()
                    .h_flex()
                    .justify_between()
                    .items_center()
                    .gap_1()
                    .flex_wrap()
                    .child(actions)
                    .child(feedback),
            )
            .when(card.status == "hidden", |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().warning)
                        .child(self.t("此方案已隐藏，等待维护者审核")),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{Achievement::*, achievements};

    #[test]
    fn vote_thresholds_are_exclusive_and_download_milestones_are_inclusive() {
        for (n, badge) in [
            (0, None),
            (10, None),
            (11, Some(Recommended)),
            (20, Some(Recommended)),
            (21, Some(Featured)),
        ] {
            assert_eq!(achievements(n, None), [badge, None]);
        }
        for (n, badge) in [
            (49, None),
            (50, Some(Trending)),
            (999, Some(Trending)),
            (1000, Some(Hot)),
            (1999, Some(Hot)),
            (2000, Some(TopHit)),
            (u64::MAX, Some(TopHit)),
        ] {
            assert_eq!(achievements(21, Some(n)), [Some(Featured), badge]);
        }
    }
}
