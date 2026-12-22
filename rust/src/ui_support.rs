//! An offline, optional support dialog. Display the original payment images;
//! no URL, payment data, external service or account state is involved.
use super::*;
use gpui_component::dialog::DialogEntrance;
use std::sync::Arc;

#[derive(Clone, Copy, Hash)]
struct Poster {
    asset: &'static str,
    name: &'static str,
    dimensions: (u32, u32),
    // Square viewports in the original image, including the white quiet zone.
    code: (u32, u32, u32),
    mark: (u32, u32, u32),
}

const ALIPAY: Poster = Poster {
    asset: "app/support/alipay.jpg",
    name: "支付宝",
    dimensions: (1200, 1800),
    code: (269, 472, 662),
    mark: (357, 1560, 148),
};
const WECHAT: Poster = Poster {
    asset: "app/support/wechat.jpg",
    name: "微信支付",
    dimensions: (828, 1124),
    code: (189, 243, 450),
    mark: (171, 970, 118),
};

fn embedded_image(path: &str) -> Result<image::RgbaImage> {
    let bytes = crate::ui_assets::Assets
        .load(path)?
        .ok_or_else(|| anyhow::anyhow!("Missing dialog asset {path}"))?;
    Ok(image::load_from_memory(&bytes)?.into_rgba8())
}

fn sprite(mut pixels: image::RgbaImage) -> Arc<RenderImage> {
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2); // GPUI expects BGRA.
    }
    Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]))
}

// GPUI runs this future on its asset worker. Never capture the UI's &mut App.
async fn prepare_image<T>(
    decode: impl FnOnce() -> Result<T>,
) -> std::result::Result<T, ImageCacheError> {
    decode().map_err(Into::into)
}

// Decode once per poster off the UI thread. Only the original pixels displayed
// in the dialog need to be uploaded, not the entire print-sized poster.
#[derive(Clone)]
struct PosterImages {
    code: Arc<RenderImage>,
    mark: Arc<RenderImage>,
}

impl gpui::Asset for PosterImages {
    type Source = Poster;
    type Output = std::result::Result<Self, ImageCacheError>;

    fn load(poster: Poster, _: &mut App) -> impl Future<Output = Self::Output> + Send + 'static {
        prepare_image(move || poster.images())
    }
}

impl Poster {
    fn images(self) -> Result<PosterImages> {
        let source = embedded_image(self.asset)?;
        anyhow::ensure!(
            source.dimensions() == self.dimensions,
            "Unexpected poster size"
        );
        let crop =
            |(x, y, side)| sprite(image::imageops::crop_imm(&source, x, y, side, side).to_image());
        Ok(PosterImages {
            code: crop(self.code),
            mark: crop(self.mark),
        })
    }

    fn viewport(self, part: fn(PosterImages) -> Arc<RenderImage>, edge: f32) -> Div {
        let source = ImageSource::Custom(Arc::new(move |window, cx| {
            window
                .use_asset::<PosterImages>(&self, cx)
                .map(|loaded| loaded.map(part))
        }));
        div()
            .size(px(edge))
            .flex_none()
            .relative()
            .overflow_hidden()
            .child(img(source).absolute().left_0().top_0().size(px(edge)))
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
                self.viewport(|images| images.code, edge)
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
                    .child(self.viewport(|images| images.mark, 22.))
                    .child(label),
            )
    }
}

// The heading shares the normal dialog surface. Keep the glowing cottage and
// stars, but let the active theme show through the night sky on all four sides.
// The asset worker prepares one transparent sprite, independent of theme.
#[derive(Clone)]
enum PumpkinScene {}

impl gpui::Asset for PumpkinScene {
    type Source = ();
    type Output = std::result::Result<Arc<RenderImage>, ImageCacheError>;

    fn load(_: (), _: &mut App) -> impl Future<Output = Self::Output> + Send + 'static {
        prepare_image(pumpkin_scene)
    }
}

fn pumpkin_scene() -> Result<Arc<RenderImage>> {
    use image::imageops::{self, FilterType};
    let source = embedded_image("app/support/starry-pumpkin.png")?;
    // Same fixed source coordinates as the two posters below. Exclude the
    // blank left half of the old banner and leave space for its shooting star.
    anyhow::ensure!(
        source.dimensions() == (2172, 724),
        "Unexpected pumpkin artwork"
    );
    let area = imageops::crop_imm(&source, 808, 96, 1364, 488);
    let mut scene = imageops::resize(&*area, 682, 244, FilterType::Triangle);
    let fade = |t: f32| {
        let t = t.clamp(0., 1.);
        t * t * (3. - 2. * t)
    };
    let (w, h) = scene.dimensions();
    for (x, y, pixel) in scene.enumerate_pixels_mut() {
        let u = x as f32 / (w - 1) as f32;
        let v = y as f32 / (h - 1) as f32;
        let edge = fade(u / 0.33) * fade((1. - u) / 0.18) * fade(v / 0.25) * fade((1. - v) / 0.24);
        let [r, g, b, a] = pixel.0.map(f32::from);
        let lights = fade((r.max(g) - b * 0.55 - 18.) / 57.);
        let mist = 0.55 * fade((b - 42.) / 120.);
        pixel[3] = (a * edge * lights.max(mist)).round() as u8;
    }
    Ok(sprite(scene))
}

impl Manager {
    pub(super) fn support_button(&self, cx: &Context<Self>) -> AnyElement {
        let label = self.t("支持作者");
        let button = self
            .action_button("titlebar-support", Command::SupportAuthor, cx)
            .accessibility_label(label.clone())
            .on_hover(|hovered, _, cx| {
                if *hovered {
                    // A direct keyboard activation still loads through use_asset.
                    cx.fetch_asset::<PosterImages>(&ALIPAY);
                    cx.fetch_asset::<PosterImages>(&WECHAT);
                    cx.fetch_asset::<PumpkinScene>(&());
                    cx.fetch_asset::<ImgResourceLoader>(&Resource::Embedded(
                        "app/lgxnglogo.png".into(),
                    ));
                }
            })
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
            let width = (f32::from(size.width) - 48.).clamp(308., 528.);
            let font = f32::from(window.rem_size());
            let heading = if f32::from(size.height) < 540. {
                46.
            } else {
                70.
            };
            let edge = ((width - 88.) / 2.)
                .min(
                    f32::from(size.height)
                        - heading
                        - 112.
                        - font * 6.
                        - (font - 16.).max(0.) * 12.,
                )
                .clamp(112., 216.)
                .floor();
            let owner = owner.clone();
            let heart = if cx.theme().mode.is_dark() {
                rgb(0xff8da4)
            } else {
                rgb(0xbf244d)
            };
            dialog
                .centered()
                // SlideDown moves the center from y=0 and clips the start/end
                // against the window margin. Animate around the resolved center.
                .entrance(DialogEntrance::FadeSlide)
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
                                .min_h(px(heading))
                                .child(
                                    div()
                                        .size(px(42.))
                                        .flex_none()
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
                                        .flex_none()
                                        .child(
                                            div().font_weight(FontWeight::SEMIBOLD).child("小南瓜"),
                                        )
                                        .child(
                                            div()
                                                .text_sm()
                                                .text_color(cx.theme().muted_foreground)
                                                .child("RTX FG Manager"),
                                        ),
                                )
                                .child(
                                    div().relative().flex_1().min_w_0().h(px(heading)).child(
                                        img(ImageSource::Custom(Arc::new(|window, cx| {
                                            window.use_asset::<PumpkinScene>(&(), cx)
                                        })))
                                        .absolute()
                                        .top(px(-14.))
                                        .right_0()
                                        .w_full()
                                        .h(px(heading + 26.))
                                        .object_fit(ObjectFit::Contain),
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
    use super::{ALIPAY, WECHAT, pumpkin_scene};
    use gpui::AssetSource;
    use rtx_fg_manager::core;

    #[test]
    fn pumpkin_background_fades_to_the_dialog_on_every_edge() -> anyhow::Result<()> {
        let scene = pumpkin_scene()?;
        let bytes = scene.as_bytes(0).unwrap();
        let alpha = |x: usize, y: usize| bytes[4 * (y * 682 + x) + 3];
        assert!((0..682).all(|x| alpha(x, 0) == 0 && alpha(x, 243) == 0));
        assert!((0..244).all(|y| alpha(0, y) == 0 && alpha(681, y) == 0));
        assert_eq!(alpha(200, 45), 0, "night sky must not darken a light theme");
        assert!(alpha(480, 142) >= 245, "cottage window must remain lit");
        assert!(
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .any(|p| (20..200).contains(&p[3]))
        );
        Ok(())
    }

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
            let image = image::load_from_memory(&bytes)?.into_rgba8();
            assert_eq!(image.dimensions(), poster.dimensions);
            let sprites = poster.images()?;
            for ((x, y, side), sprite) in [(poster.code, sprites.code), (poster.mark, sprites.mark)]
            {
                assert!(side > 0 && x + side <= image.width() && y + side <= image.height());
                let pixels = sprite.as_bytes(0).unwrap();
                assert_eq!(pixels.len(), (side * side * 4) as usize);
                for (i, &pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
                    let i = i as u32;
                    let [r, g, b, a] = image.get_pixel(x + i % side, y + i / side).0;
                    assert_eq!(pixel, [b, g, r, a]);
                }
            }
        }
        Ok(())
    }
}
