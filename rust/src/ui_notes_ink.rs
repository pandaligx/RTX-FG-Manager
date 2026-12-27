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

pub(super) fn edit(source: &str, selected: Range<usize>, ink: Option<Ink>) -> Option<Edit> {
    source.get(selected.clone())?;
    // Raw parser positions preserve byte offsets, including CRLF and UTF-8.
    let root = Document::root(source)?;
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
        let label = value.trim();
        (start..start + label.len(), label)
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
        if span(&Document::root(&result)?, &expected).ok()?? != expected {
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
}
