//! Editor and details share a local, inert Markdown view. Do not construct
//! links, WebViews, image resources or HTML widgets from public notes.
use super::*;
use markdown::mdast::{AlignKind, Node};
#[path = "ui_notes_edit.rs"]
mod edit;
#[path = "ui_notes_ink.rs"]
mod ink;
#[path = "ui_notes_paste.rs"]
mod paste;
use edit::{Edit, Mark};

pub(super) struct Document {
    raw: String,
    root: Option<Node>,
}

impl Document {
    fn root(raw: &str) -> Option<Node> {
        // Formatting is optional. Bound pathological nesting and cell expansion
        // before parsing untrusted input, and always retain the original text.
        let format = raw.len() <= rec::NOTES_LIMIT * 4
            && raw.chars().count() <= rec::NOTES_LIMIT
            && raw.lines().count() <= 400
            && raw.matches('|').count() <= 700
            && raw.matches('[').count() <= 80
            && !raw.lines().any(|l| {
                l.matches("› ").count() > 16
                    || l.matches("> ").count() > 16
                    || l.matches("* ").count() > 100
            });
        if format {
            let mut options = markdown::ParseOptions::gfm();
            options.gfm_strikethrough_single_tilde = false;
            markdown::to_mdast(raw, &options)
                .ok()
                .filter(|n| bounded(n, 0))
        } else {
            None
        }
    }
    fn parse(raw: &str) -> Self {
        let markdown = raw
            .lines()
            .map(|line| {
                if let Some(quote) = line.strip_prefix("› ") {
                    format!("> {quote}")
                } else {
                    line.to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        Self {
            raw: raw.to_string(),
            root: Self::root(&markdown),
        }
    }
}

fn bounded(node: &Node, depth: usize) -> bool {
    if depth > 16 {
        return false;
    }
    if let Node::Table(table) = node {
        let width = table.align.len();
        if width == 0 || width > 16 || table.children.len() * width > 450 {
            return false;
        }
    }
    node.children()
        .is_none_or(|children| children.iter().all(|child| bounded(child, depth + 1)))
}

#[derive(Default)]
struct Inline {
    text: String,
    spans: Vec<(std::ops::Range<usize>, HighlightStyle)>,
}
impl Inline {
    fn append(&mut self, text: &str, style: HighlightStyle) {
        if text.is_empty() {
            return;
        }
        let start = self.text.len();
        self.text.push_str(text);
        self.spans.push((start..self.text.len(), style));
    }
    fn read(&mut self, node: &Node, mut style: HighlightStyle, cx: &App) {
        match node {
            Node::Text(t) => self.append(&t.value, style),
            Node::InlineCode(t) => {
                style.background_color = Some(cx.theme().muted);
                style.font_weight = Some(FontWeight::MEDIUM);
                self.append(&t.value, style);
            }
            Node::Link(link) => {
                if let Some(ink) = ink::lookup(&link.url) {
                    style.color = Some(rgb(ink.color(cx.theme().is_dark())).into());
                }
            }
            Node::Strong(_) => style.font_weight = Some(FontWeight::BOLD),
            Node::Emphasis(_) => style.font_style = Some(FontStyle::Italic),
            Node::Delete(_) => {
                style.strikethrough = Some(StrikethroughStyle {
                    thickness: px(1.),
                    color: None,
                })
            }
            Node::Break(_) => self.append("\n", style),
            Node::Image(value) => self.append(&value.alt, style),
            Node::ImageReference(value) => self.append(&value.alt, style),
            Node::Html(value) => self.append(&value.value, style),
            Node::FootnoteReference(value) => self.append(&value.identifier, style),
            _ => {}
        }
        if let Some(children) = node.children() {
            for child in children {
                self.read(child, style, cx);
            }
        }
    }
}

fn inline(node: &Node, cx: &App) -> StyledText {
    let mut result = Inline::default();
    result.read(node, HighlightStyle::default(), cx);
    StyledText::new(result.text).with_highlights(result.spans)
}

fn render_table(id: usize, table: &markdown::mdast::Table, cx: &App) -> Div {
    let cols = table.align.len();
    let mut grid = div()
        .v_flex()
        .min_w_0()
        .rounded_md()
        .overflow_hidden()
        .border_1()
        .border_color(cx.theme().border)
        .when(cols <= 4, |d| d.w_full())
        .when(cols > 4, |d| d.flex_none().w(rems(cols as f32 * 7.5)));
    for (index, row) in table.children.iter().enumerate() {
        let Some(cells) = row.children() else {
            continue;
        };
        grid = grid.child(
            div()
                .h_flex()
                .items_stretch()
                .w_full()
                .flex_shrink_0()
                .when(index == 0, |d| {
                    d.bg(cx.theme().muted).font_weight(FontWeight::SEMIBOLD)
                })
                .when(index > 0, |d| {
                    d.border_t_1().border_color(cx.theme().border)
                })
                .when(index > 0 && index % 2 == 0, |d| {
                    d.bg(cx.theme().muted.opacity(0.26))
                })
                .children(table.align.iter().enumerate().map(|(i, align)| {
                    div()
                        .min_w_0()
                        .flex_1()
                        .py_1()
                        .px_2()
                        .text_size(rems(0.84))
                        .whitespace_normal()
                        .line_height(relative(1.45))
                        .when(i > 0, |d| d.border_l_1().border_color(cx.theme().border))
                        .when(*align == AlignKind::Center, |d| d.text_center())
                        .when(*align == AlignKind::Right, |d| d.text_right())
                        .when_some(cells.get(i), |d, n| d.child(inline(n, cx)))
                })),
        );
    }
    div().min_w_0().flex_shrink_0().w_full().child(
        div()
            .id(("note-table", id))
            .w_full()
            .min_w_0()
            .overflow_x_scroll()
            .child(grid),
    )
}

fn render_blocks(children: &[Node], cx: &App) -> Div {
    let mut out = div()
        .v_flex()
        .gap_2()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .whitespace_normal()
        .text_size(rems(0.9))
        .line_height(relative(1.55));
    for (index, node) in children.iter().enumerate() {
        let base = div().w_full().min_w_0().flex_shrink_0().whitespace_normal();
        let paragraph = match node {
            Node::Heading(h) => {
                let size = match h.depth {
                    1 => 1.19,
                    2 => 1.04,
                    3 => 0.96,
                    4 => 0.92,
                    5 => 0.88,
                    _ => 0.82,
                };
                base.text_size(rems(size))
                    .line_height(relative(1.42))
                    .when(index > 0, |d| d.pt_1())
                    .when(h.depth < 6, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .when(h.depth == 6, |d| d.text_color(cx.theme().muted_foreground))
                    .child(inline(node, cx))
            }
            Node::List(list) => {
                base.v_flex()
                    .gap_1()
                    .children(list.children.iter().enumerate().map(|(i, item)| {
                        let prefix = match item {
                            Node::ListItem(item) if item.checked == Some(true) => "☑".into(),
                            Node::ListItem(item) if item.checked == Some(false) => "☐".into(),
                            _ if list.ordered => {
                                format!("{}.", list.start.unwrap_or(1).saturating_add(i as u32))
                            }
                            _ => "•".into(),
                        };
                        div()
                            .h_flex()
                            .items_start()
                            .gap_1p5()
                            .min_w_0()
                            .w_full()
                            .child(
                                div()
                                    .min_w(rems(1.0))
                                    .flex_shrink_0()
                                    .text_right()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(prefix),
                            )
                            .when_some(item.children(), |d, items| {
                                d.child(div().flex_1().min_w_0().child(render_blocks(items, cx)))
                            })
                    }))
            }
            Node::Table(table) => {
                render_table(node.position().map_or(index, |p| p.start.offset), table, cx)
            }
            Node::Blockquote(q) => base
                .rounded_md()
                .p_2()
                .bg(cx.theme().muted.opacity(0.5))
                .child(render_blocks(&q.children, cx)),
            Node::Code(code) => base
                .rounded_md()
                .p_2()
                .bg(cx.theme().muted.opacity(0.65))
                .text_size(rems(0.83))
                .child(code.value.clone()),
            Node::ThematicBreak(_) => base.h(px(1.)).bg(cx.theme().border),
            Node::FootnoteDefinition(note) => base.child(render_blocks(&note.children, cx)),
            Node::Definition(_) => continue,
            _ => base.child(inline(node, cx)),
        };
        out = out.child(paragraph);
    }
    out
}

impl Recommendations {
    fn formatted_notes(&self, notes: &str, cx: &App) -> Div {
        let mut cached = self.formatted_note.borrow_mut();
        if cached.as_ref().is_none_or(|doc| doc.raw != notes) {
            *cached = Some(Document::parse(notes));
        }
        if let Some(Node::Root(root)) = cached.as_ref().and_then(|doc| doc.root.as_ref()) {
            return render_blocks(&root.children, cx);
        }
        div()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .text_sm()
            .whitespace_normal()
            .line_height(relative(1.45))
            .child(notes.to_owned())
    }

    pub(super) fn notes_toggle(&self, cx: &Context<Self>) -> Button {
        let expanded = self.notes_expanded;
        let hint = self.t(if expanded {
            "收起玩家备注"
        } else {
            "展开玩家备注"
        });
        let icon = if expanded {
            gpui::assets::IconName::PanelRightClose
        } else {
            gpui::assets::IconName::PanelRightOpen
        };
        Button::new("notes-pane-toggle")
            .small()
            .ghost()
            .icon(icon)
            .when(!expanded, |b| b.label(self.t("玩家备注")))
            .focus_ring(crate::ui_focus::visible(cx))
            .tab_stop(true)
            .tooltip(hint.clone())
            .accessibility_label(hint)
            .on_click(cx.listener(|view, _, _, cx| {
                view.notes_expanded = !view.notes_expanded;
                cx.notify();
            }))
    }

    fn notes_header(&self, notes: &str, editing: bool, cx: &Context<Self>) -> Div {
        let copy = notes.to_owned();
        let hint = self.t("复制备注");
        div()
            .h_flex()
            .items_center()
            .gap_1()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex_1()
                    .child(self.t(if editing {
                        "备注预览"
                    } else {
                        "玩家备注"
                    })),
            )
            .when(!notes.trim().is_empty(), |d| {
                d.child(
                    Button::new("recipe-copy-notes")
                        .ghost()
                        .small()
                        .icon(IconName::Copy)
                        .tooltip(hint.clone())
                        .accessibility_label(hint)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                            view.message = view.t("备注已复制");
                            cx.notify();
                        })),
                )
            })
            .when(!editing, |d| d.child(self.notes_toggle(cx)))
    }

    pub(super) fn notes_panel(&self, notes: &str, cx: &Context<Self>) -> Div {
        div()
            .v_flex()
            .w_full()
            .min_w_0()
            .gap_2()
            .flex_shrink_0()
            .border_1()
            .rounded_lg()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .px_3()
            .pt_2()
            .pb_3()
            .child(self.notes_header(notes, true, cx))
            .child(div().h(px(1.)).w_full().bg(cx.theme().border))
            .child(if notes.trim().is_empty() {
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(self.t("在左侧填写备注，预览会同步更新"))
            } else {
                self.formatted_notes(notes, cx)
            })
    }

    pub(super) fn preview_pane(&self, wide: bool, window: &Window, cx: &Context<Self>) -> Div {
        let scroll = &self.preview_scroll;
        let cap = (window.viewport_size().height * 0.32).min(window.rem_size() * 14.);
        let editing = self.mode == Mode::Share;
        let notes = self
            .preview
            .as_ref()
            .map_or("", |card| card.content.notes.as_str());
        let contents = if editing {
            self.card_preview(cx)
        } else {
            self.formatted_notes(notes, cx)
        };
        let body = div()
            .id("notes-preview-scroll")
            .min_h_0()
            .min_w_0()
            .w_full()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(scroll)
            .child(
                div()
                    .pr_3()
                    .py_0p5()
                    .min_w_0()
                    .w_full()
                    .when(editing, |d| d.pl_0p5())
                    .when(!editing, |d| d.pl_3().pb_3())
                    .child(contents),
            );
        // Keep the copy and collapse actions reachable while scrolling a long guide.
        div()
            .v_flex()
            .min_h_0()
            .min_w_0()
            .flex_shrink_0()
            .when(wide, |d| {
                d.w((window.viewport_size().width * 0.44).min(window.rem_size() * 36.))
                    .h_full()
            })
            .when(!wide, |d| d.h(cap).w_full())
            .when(!editing, |d| {
                d.border_1()
                    .rounded_lg()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().background)
                    .overflow_hidden()
                    .child(
                        div()
                            .px_3()
                            .pt_2()
                            .pb_1()
                            .flex_shrink_0()
                            .child(self.notes_header(notes, false, cx)),
                    )
                    .child(
                        div()
                            .mx_3()
                            .mb_2()
                            .h(px(1.))
                            .flex_shrink_0()
                            .bg(cx.theme().border),
                    )
            })
            .child(
                div()
                    .relative()
                    .min_h_0()
                    .min_w_0()
                    .w_full()
                    .flex_1()
                    .child(body)
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .child(Scrollbar::vertical(scroll).mode(ScrollbarMode::Scrolling)),
                    ),
            )
    }

    fn apply_note_edit(&self, edit: Edit, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.mode != Mode::Share {
            return;
        }
        let source = self.notes.read(cx).value();
        if !edit.within_limit(source.as_str(), rec::NOTES_LIMIT) {
            tasks::notify(
                tasks::FeedbackKind::Info,
                self.t("粘贴内容超出备注字数限制"),
                window,
                cx,
            );
            return;
        }
        self.notes.update(cx, |input, cx| {
            input.set_selected_range(edit.range, cx);
            input.replace(edit.text, window, cx);
            input.set_selected_range(edit.selection, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    fn set_note_ink(&self, color: Option<ink::Ink>, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.notes.read(cx);
        let source = input.value();
        if let Some(edit) = ink::edit(source.as_str(), input.selected_range(), color) {
            self.apply_note_edit(edit, window, cx);
        } else {
            tasks::notify(
                tasks::FeedbackKind::Info,
                self.t("请先选中同一行内的文字"),
                window,
                cx,
            );
        }
    }

    fn ink_bar(&self, cx: &Context<Self>) -> Div {
        let mut row = div()
            .h_flex()
            .w_full()
            .items_center()
            .flex_wrap()
            .gap_1()
            .px_2()
            .py_1()
            .border_t_1()
            .border_color(cx.theme().border);
        let ring = crate::ui_focus::visible(cx);
        for (i, ink) in ink::PALETTE.into_iter().enumerate() {
            let name = self.t(ink.name);
            row = row.child(
                Button::new(("note-ink", i))
                    .small()
                    .ghost()
                    .p_0()
                    .w(rems(1.64))
                    .h(rems(1.64))
                    .focus_ring(ring)
                    .tab_stop(true)
                    .disabled(self.busy)
                    .accessibility_label(name.clone())
                    .tooltip(name)
                    .child(
                        div()
                            .size(rems(0.91))
                            .rounded_full()
                            .bg(rgb(ink.color(cx.theme().is_dark()))),
                    )
                    .on_click(
                        cx.listener(move |view, _, w, cx| view.set_note_ink(Some(ink), w, cx)),
                    ),
            );
        }
        row.child(
            Button::new("note-ink-reset")
                .ghost()
                .small()
                .focus_ring(ring)
                .disabled(self.busy)
                .tab_stop(true)
                .label(self.t("默认颜色"))
                .on_click(cx.listener(|view, _, w, cx| view.set_note_ink(None, w, cx))),
        )
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(self.t("选中文字后改色")),
        )
    }

    fn format_note(&self, mark: Mark, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.notes.read(cx);
        let source = input.value();
        if let Some(edit) = edit::format_edit(
            source.as_str(),
            input.selected_range(),
            mark,
            [self.t("参数"), self.t("推荐值")],
        ) {
            self.apply_note_edit(edit, window, cx);
        }
    }

    fn paste_notes(
        &self,
        plain: &str,
        plain_only: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let content = paste::read(plain, plain_only);
        if content.omitted {
            tasks::notify(
                tasks::FeedbackKind::Info,
                self.t("已保留文字和排版，跳过链接与图片"),
                window,
                cx,
            );
        }
        if !content.text.is_empty() {
            self.apply_note_edit(
                Edit::insert(self.notes.read(cx).selected_range(), content.text),
                window,
                cx,
            );
        }
    }

    fn paste_text(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|v| v.text()) {
            self.paste_notes(&text, true, window, cx);
        }
    }

    pub(super) fn notes_editor(&self, window: &Window, cx: &Context<Self>) -> AnyElement {
        use gpui::assets::IconName as Glyph;
        let count = self.notes.read(cx).value().chars().count();
        let mut bar = div()
            .h_flex()
            .flex_wrap()
            .items_center()
            .gap_0p5()
            .w_full()
            .px_1()
            .py_1()
            .bg(cx.theme().muted.opacity(0.52));
        let ring = crate::ui_focus::visible(cx);
        let actions = [
            ("正文", Some(Glyph::Type), Some(Mark::Body)),
            ("大标题", Some(Glyph::Heading1), Some(Mark::Large)),
            ("小标题", Some(Glyph::Heading2), Some(Mark::Medium)),
            ("小字", None, Some(Mark::Small)),
            ("加粗", Some(Glyph::Bold), Some(Mark::Bold)),
            ("斜体", Some(Glyph::Italic), Some(Mark::Italic)),
            ("删除线", Some(Glyph::Strikethrough), Some(Mark::Strike)),
            ("行内代码", Some(Glyph::Code), Some(Mark::Code)),
            ("项目列表", Some(Glyph::List), Some(Mark::Bullet)),
            ("编号列表", Some(Glyph::ListOrdered), Some(Mark::Number)),
            ("插入表格", Some(Glyph::Table2), Some(Mark::Table)),
            ("粘贴为纯文本", Some(Glyph::ClipboardPaste), None),
        ];
        for (index, (label, icon, mark)) in actions.into_iter().enumerate() {
            let tip = self.t(label);
            let mut action = Button::new(("note-style", index))
                .ghost()
                .small()
                .tab_stop(true)
                .w(rems(1.66))
                .h(rems(1.76))
                .p_0()
                .focus_ring(ring)
                .accessibility_label(tip.clone())
                .tooltip(tip)
                .disabled(self.busy);
            if let Some(icon) = icon {
                action = action.child(Icon::new(icon).size(rems(0.99)));
            } else {
                action = action.child(div().text_size(rems(0.82)).child("A−"));
            }
            bar = bar.child(action.on_click(cx.listener(move |view, _, w, cx| {
                if let Some(m) = mark {
                    view.format_note(m, w, cx);
                } else {
                    view.paste_text(w, cx);
                }
            })));
        }
        let color_label = self.t("文字颜色");
        bar = bar.child(
            Button::new("note-ink-picker")
                .small()
                .ghost()
                .selected(self.note_palette_open)
                .disabled(self.busy)
                .p_0()
                .w(rems(1.66))
                .h(rems(1.76))
                .focus_ring(ring)
                .tab_stop(true)
                .tooltip(color_label.clone())
                .accessibility_label(color_label)
                .child(Icon::new(IconName::Palette).size(rems(1.02)))
                .on_click(cx.listener(|view, _, _, cx| {
                    view.note_palette_open = !view.note_palette_open;
                    cx.notify();
                })),
        );
        let weak = cx.weak_entity();
        let textarea = Textarea::new(&self.notes)
            .appearance(false)
            .bordered(false)
            .disabled(self.busy)
            .aria_label(self.t("玩家备注"))
            .on_paste(move |item, w, cx| {
                let Some(text) = item.text() else {
                    return false;
                };
                weak.update(cx, |view, cx| view.paste_notes(&text, false, w, cx))
                    .is_ok()
            });
        div()
            .v_flex()
            .w_full()
            .min_w_0()
            .border_1()
            .rounded_md()
            .overflow_hidden()
            .border_color(
                if ring && self.notes.read(cx).focus_handle(cx).is_focused(window) {
                    cx.theme().ring
                } else {
                    cx.theme().border
                },
            )
            .child(bar)
            .when(self.note_palette_open, |d| d.child(self.ink_bar(cx)))
            .child(
                div()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .p_2()
                    .child(textarea)
                    .capture_key_down(cx.listener(|view, e: &KeyDownEvent, w, cx| {
                        let key = &e.keystroke;
                        if !(key.modifiers.control || key.modifiers.platform) || key.modifiers.alt {
                            return;
                        }
                        match (key.key.as_str(), key.modifiers.shift) {
                            ("b", false) => view.format_note(Mark::Bold, w, cx),
                            ("i", false) => view.format_note(Mark::Italic, w, cx),
                            ("v", true) => view.paste_text(w, cx),
                            _ => return,
                        }
                        w.prevent_default();
                        cx.stop_propagation();
                    })),
            )
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .pb_1()
                    .w_full()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .whitespace_normal()
                            .child(self.t("可直接输入或粘贴 Markdown 和富文本")),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .when(count > rec::NOTES_LIMIT, |d| {
                                d.text_color(cx.theme().danger)
                            })
                            .child(format!("{count} / {}", rec::NOTES_LIMIT)),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::Document;
    use markdown::mdast::Node;

    #[test]
    fn rich_notes_parse_tables_and_never_run_html() {
        let input = "## 🎮\n\n**测试**\n\n| 项目 | 值 |\n| :-- | --: |\n| 倍率 | 4X |";
        let doc = Document::parse(input);
        let Node::Root(root) = doc.root.unwrap() else {
            panic!()
        };
        assert!(matches!(
            &root.children[..],
            [Node::Heading(_), Node::Paragraph(_), Node::Table(_)]
        ));
        assert_eq!(doc.raw, input);
        for excessive in [
            "|".repeat(701),
            "\\[".repeat(83),
            "> ".repeat(1000),
            "x".repeat(21000),
        ] {
            assert!(Document::parse(&excessive).root.is_none());
        }
    }
}
