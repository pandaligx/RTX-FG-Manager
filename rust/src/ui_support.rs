//! An offline, optional support dialog. Display the original payment images;
//! no URL, payment data, external service or account state is involved.
use super::*;

#[derive(Clone, Copy)]
struct Poster {
    asset: &'static str,
    name: &'static str,
    dimensions: (f32, f32),
    // Square viewports in the original image, including the white quiet zone.
    code: (f32, f32, f32),
    mark: (f32, f32, f32),
}

const ALIPAY: Poster = Poster {
    asset: "app/support/alipay.jpg",
    name: "支付宝",
    dimensions: (1200., 1800.),
    code: (269., 472., 662.),
    mark: (357., 1560., 148.),
};
const WECHAT: Poster = Poster {
    asset: "app/support/wechat.jpg",
    name: "微信支付",
    dimensions: (828., 1124.),
    code: (189., 243., 450.),
    mark: (171., 970., 118.),
};

impl Poster {
    fn viewport(self, region: (f32, f32, f32), edge: f32) -> Div {
        let (x, y, side) = region;
        let scale = edge / side;
        div()
            .size(px(edge))
            .flex_none()
            .relative()
            .overflow_hidden()
            .child(
                img(self.asset)
                    .absolute()
                    .left(px(-x * scale))
                    .top(px(-y * scale))
                    .w(px(self.dimensions.0 * scale))
                    .h(px(self.dimensions.1 * scale)),
            )
    }

    fn card(self, label: String, edge: f32, cx: &App) -> Div {
        // Both source posters put text below the symbol. Keep the full quiet
        // zone in white, including at non-integer Windows display scales.
        let visible = (edge * 0.93).floor();
        div()
            .v_flex()
            .items_center()
            .flex_1()
            .min_w_0()
            .pt(px(8.))
            .pb(px(15.))
            .rounded(px(14.))
            .bg(gpui::white())
            .border_1()
            .border_color(cx.theme().border)
            .child(
                self.viewport(self.code, edge)
                    .h(px(visible))
                    .mb(px(edge - visible)),
            )
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .text_color(rgb(0x202633))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.viewport(self.mark, 22.))
                    .child(label),
            )
    }
}

impl Manager {
    pub(super) fn support_button(&self, cx: &Context<Self>) -> AnyElement {
        let label = self.t("支持作者");
        let button = self
            .action_button("titlebar-support", Command::SupportAuthor, cx)
            .accessibility_label(label.clone())
            .h(px((22. * self.scale()).clamp(24., 28.)))
            .text_sm();
        recommendation_entry::BeamButton::new(button, label)
            .support()
            .with_beam(cx)
    }

    pub(super) fn support_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog_active || window.has_active_dialog(cx) {
            return;
        }
        self.dialog_active = true;
        let owner = cx.weak_entity();
        let tr = self.c.tr.clone();
        window.open_dialog(cx, move |dialog, window, cx| {
            let size = window.viewport_size();
            let width = f32::from(size.width).min(576.) - 48.;
            let font = f32::from(window.rem_size());
            let edge = ((width - 88.) / 2.)
                .min(f32::from(size.height) - 154. - font * 6. - (font - 16.).max(0.) * 12.)
                .clamp(132., 216.)
                .floor();
            let owner = owner.clone();
            let heart = if cx.theme().mode.is_dark() {
                rgb(0xff8da4)
            } else {
                rgb(0xbf244d)
            };
            dialog
                .centered()
                .width(px(width))
                .close_button(false)
                .title(crate::ui_focus::dialog_title(tr.t("支持作者").into(), cx))
                .child(
                    div()
                        .v_flex()
                        .gap(px(14.))
                        .w_full()
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(10.))
                                .child(
                                    div()
                                        .size(px(42.))
                                        .rounded_full()
                                        .bg(gpui::white())
                                        .p(px(3.))
                                        .child(
                                            img("app/lgxnglogo.png")
                                                .size_full()
                                                .object_fit(ObjectFit::Contain),
                                        ),
                                )
                                .child(
                                    div()
                                        .v_flex()
                                        .child(
                                            div().font_weight(FontWeight::SEMIBOLD).child("小南瓜"),
                                        )
                                        .child(
                                            div()
                                                .text_sm()
                                                .text_color(cx.theme().muted_foreground)
                                                .child("RTX FG Manager"),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .gap(px(14.))
                                .w_full()
                                .child(ALIPAY.card(tr.t(ALIPAY.name), edge, cx))
                                .child(WECHAT.card(tr.t(WECHAT.name), edge, cx)),
                        )
                        .child(
                            div()
                                .h_flex()
                                .gap(px(6.))
                                .justify_center()
                                .items_center()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(
                                    Icon::new(gpui::assets::IconName::Heart)
                                        .size(px(15.))
                                        .text_color(heart),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .whitespace_normal()
                                        .child(tr.t("用爱发电，软件免费。欢迎自愿打赏支持作者。")),
                                ),
                        ),
                )
                .on_close(move |_, _, cx| {
                    let _ = owner.update(cx, |this, cx| {
                        this.dialog_active = false;
                        cx.notify();
                    });
                })
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{ALIPAY, WECHAT};
    use gpui::AssetSource;
    use rtx_fg_manager::core;

    #[test]
    fn support_posters_are_local_and_unmodified() -> anyhow::Result<()> {
        for (poster, expected) in [
            (
                ALIPAY,
                "213e07f46923ee0db2b6053f45247820daec3b2abff8cc00b8174fb03e229c3f",
            ),
            (
                WECHAT,
                "bbda0c43f7464db81c009c44dbf5ed8f271bdb2cf25fe8a201abd14df83662a0",
            ),
        ] {
            let bytes = crate::ui_assets::Assets.load(poster.asset)?.unwrap();
            assert_eq!(core::hash(&bytes), expected);
            let image = image::load_from_memory(&bytes)?;
            assert_eq!(
                (image.width() as f32, image.height() as f32),
                poster.dimensions
            );
            for (x, y, side) in [poster.code, poster.mark] {
                assert!(x >= 0. && y >= 0. && side > 0.);
                assert!(x + side <= poster.dimensions.0 && y + side <= poster.dimensions.1);
            }
        }
        Ok(())
    }
}
