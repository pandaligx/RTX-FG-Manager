//! Theme-aware text accents. The wire format is an ordinary Markdown label with
//! a local fragment. Older readers show its text. No markup ever opens a URL.
use super::{Document, Edit, Node};
use std::ops::Range;

#[derive(Clone, Copy)]
pub(super) struct Ink {
    fragment: &'static str,
    pub name: &'static str,
    light: u32,
    dark: u32,
}

impl Ink {
    pub fn color(self, dark: bool) -> u32 {
        if dark { self.dark } else { self.light }
    }
}

pub(super) const PALETTE: [Ink; 6] = [
    Ink {
        fragment: "#fg-red",
        name: "珊瑚红",
        light: 0xb4233a,
        dark: 0xff919f,
    },
    Ink {
        fragment: "#fg-amber",
        name: "琥珀橙",
        light: 0x954600,
        dark: 0xffbc68,
    },
    Ink {
        fragment: "#fg-green",
        name: "松叶绿",
        light: 0x146a38,
        dark: 0x74db93,
    },
    Ink {
        fragment: "#fg-teal",
        name: "湖水青",
        light: 0x00666e,
        dark: 0x5fdbd4,
    },
    Ink {
        fragment: "#fg-blue",
        name: "晴空蓝",
        light: 0x1856bd,
        dark: 0x8cc2ff,
    },
    Ink {
        fragment: "#fg-violet",
        name: "鸢尾紫",
        light: 0x7635b9,
        dark: 0xc9a7ff,
    },
];

pub(super) fn lookup(destination: &str) -> Option<Ink> {
    PALETTE.into_iter().find(|ink| ink.fragment == destination)
}

// The preview treats a leading › as a Markdown block quote. Parse the same
// blocks for editing, but return offsets into the original UTF-8 input.
fn edit_root(source: &str) -> Option<Node> {
    if !source.starts_with("› ") && !source.contains("\n› ") {
        return Document::root(source);
    }

    let mut markdown = String::with_capacity(source.len());
    let mut quotes = Vec::new();
    for line in source.split_inclusive('\n') {
        if let Some(rest) = line.strip_prefix("› ") {
            quotes.push(markdown.len());
            markdown.push_str("> ");
            markdown.push_str(rest);
        } else {
            markdown.push_str(line);
        }
    }
    fn restore_offsets(node: &mut Node, quotes: &[usize]) {
        if let Some(pos) = node.position_mut() {
            for point in [&mut pos.start, &mut pos.end] {
                let preceding = quotes.partition_point(|&start| start < point.offset);
                point.offset += preceding * ("› ".len() - "> ".len());
            }
        }
        for child in node.children_mut().into_iter().flatten() {
            restore_offsets(child, quotes);
        }
    }
    let mut root = Document::root(&markdown)?;
    restore_offsets(&mut root, &quotes);
    Some(root)
}

// Return the span of an existing accent. Reject partial links, code, images
// and intersecting multiple links so a click never rewrites other markup.
fn span(node: &Node, selected: &Range<usize>) -> Result<Option<Range<usize>>, ()> {
    let Some(pos) = node.position() else {
        return Ok(None);
    };
    let range = pos.start.offset..pos.end.offset;
    if range.end <= selected.start || selected.end <= range.start {
        return Ok(None);
    }
    match node {
        Node::Link(link)
            if lookup(&link.url).is_some()
                && range.start <= selected.start
                && selected.end <= range.end =>
        {
            return Ok(Some(range));
        }
        Node::Link(_)
        | Node::LinkReference(_)
        | Node::Image(_)
        | Node::ImageReference(_)
        | Node::Code(_)
        | Node::InlineCode(_)
        | Node::Html(_) => return Err(()),
        _ => {}
    }
    for child in node.children().into_iter().flatten() {
        if let Some(inner) = span(child, selected)? {
            return Ok(Some(inner));
        }
    }
    Ok(None)
}

// Use the actual inline positions, not a hand-written list of Markdown
// prefixes. A whole-line selection may include a heading, list or task marker.
fn inline_bounds(node: &Node, selected: &Range<usize>) -> Option<Range<usize>> {
    let pos = node.position()?;
    if selected.end <= pos.start.offset || pos.end.offset <= selected.start {
        return None;
    }
    let children = node.children()?;
    if matches!(
        node,
        Node::Heading(_) | Node::Paragraph(_) | Node::TableCell(_)
    ) {
        let start = children.first()?.position()?.start.offset;
        let end = children.last()?.position()?.end.offset;
        return Some(start..end);
    }
    children
        .iter()
        .find_map(|child| inline_bounds(child, selected))
}

// Text can split when a new span is inserted. Formatting cannot. In
// particular, never consume half of an emphasis or strikethrough delimiter.
fn formatting(node: &Node) -> Vec<Option<std::mem::Discriminant<Node>>> {
    fn walk(n: &Node, out: &mut Vec<Option<std::mem::Discriminant<Node>>>) {
        let mark = !matches!(n, Node::Text(_))
            && !matches!(n, Node::Link(link) if lookup(&link.url).is_some());
        if mark {
            out.push(Some(std::mem::discriminant(n)));
        }
        for child in n.children().into_iter().flatten() {
            walk(child, out);
        }
        if mark {
            out.push(None);
        }
    }
    let mut marks = Vec::new();
    walk(node, &mut marks);
    marks
}

pub(super) fn edit(source: &str, selected: Range<usize>, ink: Option<Ink>) -> Option<Edit> {
    source.get(selected.clone())?;
    let root = edit_root(source)?;
    let existing = span(&root, &selected).ok()?;
    let (range, label) = if let Some(range) = existing {
        let (label, dest) = source
            .get(range.clone())?
            .strip_prefix('[')?
            .rsplit_once("](")?;
        lookup(dest.strip_suffix(')')?)?;
        (range, label)
    } else {
        ink?;
        let value = source.get(selected.clone())?;
        let start = selected.start + value.len() - value.trim_start().len();
        let range = start..start + value.trim().len();
        if range.is_empty() || source[range.clone()].contains(['\r', '\n', '|']) {
            return None;
        }
        let content = inline_bounds(&root, &range)?;
        let range = range.start.max(content.start)..range.end.min(content.end);
        let label = source.get(range.clone())?;
        (range, label)
    };
    if label.is_empty() || label.contains(['\r', '\n', '[', ']', '|']) {
        return None;
    }
    let start = range.start + usize::from(ink.is_some());
    let text = if let Some(ink) = ink {
        let marked = format!("[{label}]({})", ink.fragment);
        // A trailing backslash or a leading '!' can change Markdown syntax.
        // Ensure the proposed edit is actually parsed as our own link.
        let mut result = source.to_string();
        result.replace_range(range.clone(), &marked);
        let expected = range.start..range.start + marked.len();
        let updated = edit_root(&result)?;
        if span(&updated, &expected).ok()?? != expected || formatting(&root) != formatting(&updated)
        {
            return None;
        }
        marked
    } else {
        label.to_owned()
    };
    Some(Edit {
        range,
        text,
        selection: start..start + label.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn color_change_and_reset_preserve_unicode_and_formatting() {
        let original = "› 🎮 建议\r\n开启 **抗锯齿** 即可";
        let start = original.find(" **").unwrap();
        let end = original.find("即可").unwrap();
        let mut s = original.to_owned();
        let mut selection = start..end;
        for color in PALETTE {
            let e = edit(&s, selection, Some(color)).unwrap();
            assert!(e.within_limit(&s, 200));
            s.replace_range(e.range, &e.text);
            selection = e.selection;
            assert_eq!(&s[selection.clone()], "**抗锯齿**");
            assert_eq!(s.matches("#fg-").count(), 1);
            assert!(s.contains(color.fragment));
        }
        let e = edit(&s, selection.start + 2..selection.start + 2, None).unwrap();
        s.replace_range(e.range, &e.text);
        assert_eq!(s, original);
        assert_eq!(&s[e.selection], "**抗锯齿**");
    }

    #[test]
    fn only_known_fragments_and_safe_selections_can_be_colored() {
        for value in [
            "#fg-black",
            "#fg-red?x",
            "https://example.com/#fg-red",
            "javascript:void(0)",
        ] {
            assert!(lookup(value).is_none());
        }
        for (s, r) in [
            ("abc", 1..1),
            ("🎮", 1..3),
            ("a\nb", 0..3),
            ("a|b", 0..3),
            ("!hi", 1..3),
            ("[a](https://example.org)", 1..2),
            ("a [b](#fg-blue)", 0..3),
            ("\u{60}abc\u{60}", 1..4),
            ("~~~\ncode\n~~~", 4..8),
        ] {
            assert!(edit(s, r, Some(PALETTE[1])).is_none(), "{s}");
        }
        let s = "| DLSS | 4X |\n|:---|:---|";
        let e = edit(s, 9..11, Some(PALETTE[4])).unwrap();
        assert_eq!(e.text, "[4X](#fg-blue)");
        assert!(!e.within_limit(s, s.len()));
    }

    #[test]
    fn accents_meet_normal_text_contrast_on_light_and_dark_cards() {
        fn lum(hex: u32) -> f64 {
            let channel = |s: u32| {
                let x = f64::from((hex >> s) & 255) / 255.;
                if x <= 0.04045 {
                    x / 12.92
                } else {
                    ((x + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
        }
        for ink in PALETTE {
            assert!(
                (lum(0xf2f2f2) + 0.05) / (lum(ink.light) + 0.05) >= 4.5,
                "{}",
                ink.name
            );
            assert!(
                (lum(ink.dark) + 0.05) / (lum(0x303030) + 0.05) >= 4.5,
                "{}",
                ink.name
            );
        }
    }

    #[test]
    fn selection_next_to_or_across_a_colored_span() {
        let source = "[A](#fg-blue)B";
        let end = source.len();
        let e =
            edit(source, end - 1..end, Some(PALETTE[0])).expect("adjacent letter can be marked");
        assert_eq!(e.range, end - 1..end);
        assert!(edit(source, 1..end, Some(PALETTE[0])).is_none());
        assert!(edit(source, 1..end, None).is_none());
    }

    #[test]
    fn coloring_whole_lines_preserves_their_block_type() {
        for source in ["## 简要说明", "- 先开启抗锯齿", "> 注意"] {
            let e = edit(source, 0..source.len(), Some(PALETTE[0])).unwrap();
            let before = Document::root(source).unwrap();
            let mut after = source.to_owned();
            after.replace_range(e.range, &e.text);
            let parsed = Document::root(&after).unwrap();
            assert_eq!(
                std::mem::discriminant(&before.children().unwrap()[0]),
                std::mem::discriminant(&parsed.children().unwrap()[0]),
                "original={source} actual={after}"
            );
        }
    }

    // The editor uses a custom quote character. Inspect the document that the
    // preview actually renders, in addition to the parser of the editable source.
    fn preview_structure(input: &str) -> Vec<std::mem::Discriminant<Node>> {
        fn walk(n: &Node, shape: &mut Vec<std::mem::Discriminant<Node>>) {
            if !matches!(n, Node::Text(_) | Node::Link(_)) {
                shape.push(std::mem::discriminant(n));
            }
            for child in n.children().into_iter().flatten() {
                walk(child, shape);
            }
        }
        let d = Document::parse(input);
        let mut shape = vec![];
        walk(d.root.as_ref().unwrap(), &mut shape);
        shape
    }

    #[test]
    fn whole_lines_round_trip_across_markdown_styles() {
        for src in [
            "# 主标题",
            "## 简要说明",
            "#### 修改前 🎮",
            "- 先开启抗锯齿",
            "1. 步骤",
            "3) 调整参数",
            "> 注意",
            "› 游戏先启动",
            "- [x] 已验证",
            "- [ ] 未验证",
            "> 1. 注意",
            "- **列表加粗**",
            "### 示例 ###",
            "正常段落",
            "**加粗**",
            "~~已弃用~~",
            "*倾斜*",
            "中文 🎮",
            "DLSS 4.0",
            "无序列表\n\n第二段",
        ] {
            let origin = src.rfind('\n').map_or(0, |x| x + 1);
            let e = edit(src, origin..src.len(), Some(PALETTE[0]))
                .unwrap_or_else(|| panic!("cannot color {src:?}"));
            let mut painted = src.to_owned();
            painted.replace_range(e.range, &e.text);
            assert_eq!(
                preview_structure(src),
                preview_structure(&painted),
                "{src:?}"
            );
            let reset = edit(&painted, e.selection, None).unwrap();
            painted.replace_range(reset.range, &reset.text);
            assert_eq!(painted, src, "reset must recover all marks");
        }
    }

    #[test]
    fn partial_marks_never_change_sibling_formatting() {
        let mut edits = 0;
        for src in [
            "**抗锯齿** 开启",
            "注意 *注解*",
            "~~旧设置~~ 新设置",
            "- [ ] 游戏选项",
            "> 驱动",
            "## 画面 🎮",
            "› 先还原",
            "说明\r\n\r\n> 注册表",
            "开 **启** 后",
            "[已标记](#fg-blue) 其他",
            "尝试 2× 4× 6×",
        ] {
            let mut boundaries = src.char_indices().map(|(i, _)| i).collect::<Vec<_>>();
            boundaries.push(src.len());
            let original = preview_structure(src);
            for a in &boundaries {
                for b in boundaries.iter().filter(|b| *b > a) {
                    let Some(e) = edit(src, *a..*b, Some(PALETTE[1])) else {
                        continue;
                    };
                    edits += 1;
                    let mut painted = src.to_owned();
                    painted.replace_range(e.range, &e.text);
                    assert_eq!(
                        preview_structure(&painted),
                        original,
                        "{src:?}, {a}..{b} → {painted:?}"
                    );
                }
            }
        }
        assert!(edits > 75, "too many valid selections rejected: {edits}");
    }

    #[test]
    fn colors_leave_markers_outside_the_link() {
        for (before, prefix, label, suffix) in [
            ("## 标题", "## ", "标题", ""),
            ("### 标题 ###", "### ", "标题", " ###"),
            ("> 说明", "> ", "说明", ""),
            ("› 推荐", "› ", "推荐", ""),
            ("- 文字", "- ", "文字", ""),
            ("1. 文字", "1. ", "文字", ""),
            ("- [ ] 任务", "- [ ] ", "任务", ""),
            ("- [x] 任务", "- [x] ", "任务", ""),
            ("**画质**", "", "**画质**", ""),
            ("- **标签**", "- ", "**标签**", ""),
            ("🎮 英雄", "", "🎮 英雄", ""),
        ] {
            let e = edit(before, 0..before.len(), Some(PALETTE[0]))
                .unwrap_or_else(|| panic!("{before}"));
            let mut result = before.to_owned();
            result.replace_range(e.range, &e.text);
            assert_eq!(
                result,
                format!("{prefix}[{label}]({}){suffix}", PALETTE[0].fragment)
            );
            assert_eq!(&result[e.selection.clone()], label);
            let clear = edit(&result, e.selection, None).unwrap();
            result.replace_range(clear.range, &clear.text);
            assert_eq!(result, before);
        }
        let table = "| DLSS | 4X |\n|:---|:---|";
        let n = table.find('\n').unwrap();
        assert!(edit(table, 0..n, Some(PALETTE[0])).is_none());
        assert!(edit(table, 2..11, Some(PALETTE[0])).is_none());
        let cell = edit(table, 9..11, Some(PALETTE[0])).unwrap();
        assert_eq!(cell.text, format!("[4X]({})", PALETTE[0].fragment));
        let strong = "**抗锯齿** 开启";
        let partial = strong.find('锯').unwrap();
        assert!(edit(strong, 0..partial, Some(PALETTE[0])).is_none());
    }

    #[test]
    fn preview_quote_keeps_nested_heading_list_and_task_markers() {
        for (marker, content) in [
            ("› ## ", "标题 🎮"),
            ("› - ", "先更新驱动"),
            ("› 1. ", "设置参数"),
            ("› - [x] ", "已完成"),
            ("› > ", "引用"),
        ] {
            let prefix = "› 上一行\r\n\r\n";
            let before = format!("{prefix}{marker}{content}");
            let e = edit(&before, prefix.len()..before.len(), Some(PALETTE[0]))
                .unwrap_or_else(|| panic!("cannot color {before:?}"));
            let mut painted = before.clone();
            painted.replace_range(e.range, &e.text);
            assert_eq!(painted, format!("{prefix}{marker}[{content}](#fg-red)"));
            assert_eq!(preview_structure(&before), preview_structure(&painted));
            assert_eq!(&painted[e.selection.clone()], content);
            let reset = edit(&painted, e.selection, None).unwrap();
            painted.replace_range(reset.range, &reset.text);
            assert_eq!(painted, before);
        }
    }
}
