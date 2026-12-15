//! Only bundled, numbered artwork is rendered. Remote cards cannot provide SVG.
use super::*;
use crate::ui_assets::PLAYER_AVATARS;
use rtx_fg_manager::recommendations::avatar_slot;
use std::sync::Arc;

const TAG: &str = r#"<g><animateTransform attributeName="transform" type=""#;
const SAMPLES: &str = r#"" dur="3200ms" repeatCount="indefinite" values=""#;
const FRAMES: usize = 32;
// Match the new collection's nominal size rather than upsampling a smaller
// frame when the picker uses the largest text scale.
const SIDE: u32 = 80;

static ANIMATED: std::sync::LazyLock<[bool; PLAYER_AVATARS.len()]> =
    std::sync::LazyLock::new(|| std::array::from_fn(|i| animated(PLAYER_AVATARS[i].1)));

/// Warm only the small, static first frames for the fetched batch. The much
/// larger animation sequences are created lazily for visible avatars.
pub(super) fn preload(choice: u8, author: &str, cx: &mut App) {
    let slot = avatar_slot(choice, author);
    let (path, _) = PLAYER_AVATARS[usize::from(slot - 1)];
    let _ = cx.fetch_asset::<ImgResourceLoader>(&Resource::Embedded(path.into()));
}

pub(super) fn portrait(
    choice: u8,
    author: &str,
    id: impl Into<ElementId>,
    extent: f32,
    cx: &App,
) -> Div {
    draw(choice, author, id, extent, !cx.reduce_motion(), cx)
}

// A rankings table can show ten avatars at once. Keep it idle between
// interactions rather than running ten animation timelines off screen.
pub(super) fn still(
    choice: u8,
    author: &str,
    id: impl Into<ElementId>,
    extent: f32,
    cx: &App,
) -> Div {
    draw(choice, author, id, extent, false, cx)
}

fn draw(
    choice: u8,
    author: &str,
    id: impl Into<ElementId>,
    extent: f32,
    animate: bool,
    cx: &App,
) -> Div {
    let slot = avatar_slot(choice, author);
    let index = usize::from(slot - 1);
    let path = PLAYER_AVATARS[index].0;
    let source = if animate && ANIMATED[index] {
        ImageSource::Custom(Arc::new(move |window, cx| {
            window
                .use_asset::<Motion>(&slot, cx)
                .filter(Result::is_ok)
                .or_else(|| {
                    // Display the vector still while the first sequence is being prepared.
                    window.use_asset::<ImgResourceLoader>(&Resource::Embedded(path.into()), cx)
                })
        }))
    } else {
        ImageSource::from(path)
    };
    div()
        .size(rems(extent))
        .bg(cx.theme().muted)
        .flex_shrink_0()
        .rounded_full()
        .overflow_hidden()
        .child(
            img(source)
                .id(id)
                .size_full()
                .rounded_full()
                .object_fit(ObjectFit::Contain),
        )
}

fn animated(svg: &[u8]) -> bool {
    std::str::from_utf8(svg).is_ok_and(|s| s.contains(TAG))
}

#[derive(Clone)]
enum Motion {}
impl gpui::Asset for Motion {
    type Source = u8;
    type Output = std::result::Result<Arc<RenderImage>, ImageCacheError>;
    fn load(slot: u8, cx: &mut App) -> impl Future<Output = Self::Output> + Send + 'static {
        let renderer = cx.svg_renderer();
        async move { sequence(&renderer, slot).map_err(Into::into) }
    }
}

// The SVG rasterizer renders only the still frame. Sample our fixed 3.2s
// animation format once on the asset worker. GPUI shares the frames between
// cards and schedules playback only for visible images.
fn pose(source: &str, frame: usize) -> Option<String> {
    let mut parts = source.split(TAG);
    let mut result = String::with_capacity(source.len());
    result.push_str(parts.next()?);
    for part in parts {
        let (kind, rest) = part.split_once(SAMPLES)?;
        if !matches!(kind, "rotate" | "scale" | "translate") {
            return None;
        }
        let (values, rest) = rest.split_once("\"/>")?;
        let value = values.split(';').nth(frame)?;
        result.push_str(&format!("<g transform=\"{kind}({value})\">"));
        result.push_str(rest);
    }
    Some(result)
}

fn sequence(renderer: &SvgRenderer, slot: u8) -> Result<Arc<RenderImage>> {
    let raw = std::str::from_utf8(PLAYER_AVATARS[usize::from(slot - 1)].1)?;
    let mut frames = Vec::with_capacity(FRAMES);
    let mut previous = String::new();
    let mut duration = 0;
    let mut push = |src: &str, duration: u32| -> Result<()> {
        let tree = renderer.parse_svg(src.as_bytes())?;
        let raster =
            renderer.render_parsed(&tree, SvgSize::ExactSize(size(SIDE.into(), SIDE.into())))?;
        let pixels = raster
            .as_bytes(0)
            .ok_or_else(|| anyhow::anyhow!("Empty portrait"))?;
        let frame = image::RgbaImage::from_raw(SIDE, SIDE, pixels.to_vec())
            .ok_or_else(|| anyhow::anyhow!("Invalid portrait size"))?;
        frames.push(image::Frame::from_parts(
            frame,
            0,
            0,
            image::Delay::from_numer_denom_ms(duration, 1),
        ));
        Ok(())
    };
    for step in 0..FRAMES {
        let current =
            pose(raw, step).ok_or_else(|| anyhow::anyhow!("Invalid portrait animation"))?;
        if previous != current {
            if duration > 0 {
                push(&previous, duration)?;
            }
            previous = current;
            duration = 0;
        }
        duration += 100;
    }
    push(&previous, duration)?;
    Ok(Arc::new(RenderImage::new(frames)))
}

use super::account::Account;
use gpui_component::scroll::{Scrollbar, ScrollbarMode};

// Number ranges are part of the public card contract. Changing category order
// is harmless; moving artwork to another slot would change existing profiles.
const COLLECTIONS: [(&str, u8, u8); 5] = [
    ("插画", 49, 73),
    ("机甲", 74, 98),
    ("萌宠", 99, 123),
    ("奇境", 124, 148),
    ("经典", 1, 48),
];

// The padding, tabs and footer are outside the scroller. Pick the largest
// comfortable size that still shows a whole number of rows on the first paint.
struct PortraitGrid {
    columns: usize,
    unit: f32,
    height: f32,
    scrolls: bool,
}
impl PortraitGrid {
    fn fit(width: f32, height: f32, classic: bool) -> Self {
        let (columns, rows, ideal, minimum) = if classic {
            (8, 6, 3.0, 2.55_f32)
        } else {
            (5, 5, 4.55, 3.25_f32)
        };
        let max_unit = ((width - 6.).min(25.) / columns as f32).clamp(1.5, ideal);
        let available = (height - 13.).max(3.25);
        let visible =
            (((available + 0.25) / (minimum.min(max_unit) + 0.25)).floor() as usize).clamp(1, rows);
        let unit = max_unit.min((available + 0.25) / visible as f32 - 0.25);
        Self {
            columns,
            unit,
            height: (unit + 0.25) * visible as f32 - 0.25,
            scrolls: visible < rows,
        }
    }
}

struct Picker {
    account: Entity<Account>,
    generation: u64,
    tr: i18n::Translator,
    category: usize,
    scroll: ScrollHandle,
    option: u8,
    saving: bool,
}

pub(super) fn choose(
    account: &Entity<Account>,
    tr: i18n::Translator,
    window: &mut Window,
    cx: &mut App,
) {
    if window.has_active_dialog(cx) {
        return;
    }
    let state = account.read(cx);
    if state.author().is_none() || state.busy {
        return;
    }
    let option = state.avatar.unwrap_or(0);
    let category = COLLECTIONS
        .iter()
        .position(|&(_, a, b)| (a..=b).contains(&option))
        .unwrap_or(0);
    let generation = state.generation;
    let title: SharedString = tr.t("更换头像").into();
    let picker = cx.new(|cx| {
        cx.observe(account, |_, _, cx| cx.notify()).detach();
        Picker {
            account: account.clone(),
            generation,
            tr,
            category,
            scroll: ScrollHandle::default(),
            option,
            saving: false,
        }
    });
    window.open_dialog(cx, move |dialog, window, cx| {
        let closable = !picker.read(cx).saving;
        dialog
            .centered()
            .width(
                (window.rem_size() * 30.)
                    .min(window.viewport_size().width - window.rem_size() * 2.),
            )
            .title(title.clone())
            .keyboard(closable)
            .overlay_closable(closable)
            .close_button(closable)
            .child(picker.clone())
    });
}

impl Picker {
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let account = self.account.clone();
        let state = account.read(cx);
        if self.saving || state.busy {
            return;
        }
        let Some(client) = state
            .client
            .clone()
            .filter(|c| c.logged_in() && self.generation == state.generation)
        else {
            window.close_dialog(cx);
            return;
        };
        let slot = self.option;
        let generation = self.generation;
        if Some(slot) == state.avatar {
            window.close_dialog(cx);
            return;
        }
        self.saving = true;
        account.update(cx, |a, cx| {
            a.busy = true;
            cx.notify();
        });
        cx.notify();
        let handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let result = smol::unblock(move || client.set_avatar(slot)).await;
            cx.update(|cx| {
                account.update(cx, |a, cx| {
                    if a.generation == generation
                        && let Ok(slot) = &result
                    {
                        a.avatar = Some(*slot);
                    }
                    a.busy = false;
                    cx.notify();
                });
                let _ = handle.update(cx, |_, w, cx| {
                    let _ = this.update(cx, |view, cx| {
                        view.saving = false;
                        match result {
                            Ok(_) => {
                                w.close_dialog(cx);
                                tasks::notify(
                                    tasks::FeedbackKind::Success,
                                    view.tr.t("头像已更新"),
                                    w,
                                    cx,
                                );
                            }
                            Err(e) => tasks::notify(
                                tasks::FeedbackKind::Error,
                                view.tr.t(&e.to_string()),
                                w,
                                cx,
                            ),
                        }
                        cx.notify();
                    });
                });
            });
        })
        .detach();
    }
}

impl Render for Picker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.account.read(cx);
        let author = state.author().unwrap_or_default();
        let current = avatar_slot(self.option, &author);
        let locked =
            self.saving || state.generation != self.generation || author.is_empty() || state.busy;
        let mut tabs = div().h_flex().w_full().flex_wrap().gap_1();
        for (ix, (title, _, _)) in COLLECTIONS.iter().enumerate() {
            tabs = tabs.child(
                Button::new(("avatar-collection", ix))
                    .small()
                    .ghost()
                    .selected(self.category == ix)
                    .tab_stop(true)
                    .label(self.tr.t(title))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.category = ix;
                        view.scroll = ScrollHandle::default();
                        cx.notify();
                    })),
            );
        }
        let (_, start, end) = COLLECTIONS[self.category];
        let viewport = window.viewport_size();
        let base = f32::from(window.rem_size());
        let plan = PortraitGrid::fit(
            f32::from(viewport.width) / base,
            f32::from(viewport.height) / base,
            start == 1,
        );
        let cols = plan.columns;
        let unit = plan.unit;
        let mut grid = div().v_flex().w_full().flex_shrink_0().gap_1();
        for first in (start..=end).step_by(cols) {
            grid = grid.child(
                div()
                    .h_flex()
                    .w_full()
                    .flex_shrink_0()
                    .justify_between()
                    .children((first..first + cols as u8).map(|slot| {
                        let name = format!("{} {slot}", self.tr.t("头像"));
                        let chosen = current == slot;
                        Button::new(("avatar-slot", usize::from(slot)))
                            .ghost()
                            .tab_stop(true)
                            .p_0()
                            .rounded_full()
                            .size(rems(unit))
                            .accessibility_label(name)
                            .border_2()
                            .border_color(if chosen {
                                cx.theme().ring
                            } else {
                                gpui::transparent_black()
                            })
                            .child(portrait(
                                slot,
                                &author,
                                ("picker-portrait", usize::from(slot)),
                                unit - 0.52,
                                cx,
                            ))
                            .disabled(locked)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.option = slot;
                                cx.notify();
                            }))
                    })),
            );
        }
        div()
            .v_flex()
            .gap_3()
            .w_full()
            .child(tabs)
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(rems(plan.height))
                    .flex_shrink_0()
                    .child(
                        div()
                            .id(("avatar-grid", self.category))
                            .size_full()
                            .when(plan.scrolls, |d| d.pr_3())
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .child(grid),
                    )
                    .when(plan.scrolls, |d| {
                        d.child(
                            div().absolute().inset_0().child(
                                Scrollbar::vertical(&self.scroll).mode(ScrollbarMode::Always),
                            ),
                        )
                    }),
            )
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .w_full()
                    .child(portrait(self.option, &author, "chosen-portrait", 2.2, cx))
                    .child(
                        Button::new("automatic-avatar")
                            .small()
                            .ghost()
                            .label(self.tr.t("默认头像"))
                            .selected(self.option == 0)
                            .disabled(locked)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.option = 0;
                                cx.notify();
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("confirm-avatar")
                            .primary()
                            .small()
                            .label(self.tr.t("保存"))
                            .disabled(locked)
                            .loading(self.saving)
                            .on_click(cx.listener(|view, _, w, cx| view.save(w, cx))),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{FRAMES, PLAYER_AVATARS, SIDE, animated, sequence};
    use anyhow::Result;
    use gpui::{SvgRenderer, SvgSize, size};
    use std::{sync::Arc, time::Duration};

    #[test]
    fn portrait_grid_fits_the_picker_and_keeps_full_rows() {
        for (width, height) in [
            (782., 482.),
            (500., 360.),
            (1012., 625.),
            (1130., 760.),
            (1920., 1080.),
        ] {
            for rem in [13.7, 14.8, 18.3, 22.9] {
                for classic in [false, true] {
                    let grid = super::PortraitGrid::fit(width / rem, height / rem, classic);
                    assert!(grid.height * rem < height);
                    assert!(grid.unit > 1.);
                    assert!(grid.unit * grid.columns as f32 <= width / rem - 5.95);
                    let rows = (grid.height + 0.25) / (grid.unit + 0.25);
                    assert!((rows - rows.round()).abs() < 0.001);
                    if width >= 782. && rem < 15. {
                        assert!(!grid.scrolls);
                    }
                }
            }
        }
    }

    #[test]
    fn bundled_art_is_renderable_and_motion_changes_pixels() -> Result<()> {
        let renderer = SvgRenderer::new(Arc::new(()));
        let mut animated_count = 0;
        for (i, (path, svg)) in PLAYER_AVATARS.iter().enumerate() {
            let tree = renderer.parse_svg(svg)?;
            let raster = renderer
                .render_parsed(&tree, SvgSize::ExactSize(size(SIDE.into(), SIDE.into())))?;
            assert!(
                raster
                    .as_bytes(0)
                    .unwrap()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .filter(|p| p[3] > 0)
                    .count()
                    > 250,
                "{path}"
            );
            if animated(svg) {
                animated_count += 1;
                let image = sequence(&renderer, (i + 1) as u8)?;
                let indices = (0..FRAMES).take_while(|&j| image.as_bytes(j).is_some());
                assert!(
                    indices
                        .clone()
                        .any(|j| image.as_bytes(j) != image.as_bytes(0)),
                    "{path}"
                );
                assert_eq!(
                    indices
                        .map(|j| Duration::from(image.delay(j)))
                        .sum::<Duration>(),
                    Duration::from_millis(3200),
                    "{path}"
                );
            }
        }
        assert_eq!(animated_count, 50);
        Ok(())
    }
}
