//! Plain Markdown is the interchange format. An edit replaces one UTF-8 byte
//! range, so the toolkit can undo it as a single operation.
use std::ops::Range;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Mark {
    Body,
    Large,
    Medium,
    Small,
    Bold,
    Italic,
    Strike,
    Code,
    Bullet,
    Number,
    Table,
}

#[derive(Debug, PartialEq)]
pub(super) struct Edit {
    pub range: Range<usize>,
    pub text: String,
    pub selection: Range<usize>,
}

impl Edit {
    pub fn insert(range: Range<usize>, text: String) -> Self {
        let end = range.start + text.len();
        Self {
            range,
            text,
            selection: end..end,
        }
    }

    pub fn within_limit(&self, src: &str, limit: usize) -> bool {
        let Some(removed) = src.get(self.range.clone()) else {
            return false;
        };
        let before = src.chars().count();
        before - removed.chars().count() + self.text.chars().count() <= limit.max(before)
    }
}

fn cell(s: &str) -> String {
    s.trim().replace('|', "\\|")
}
fn table(value: &str, headings: [String; 2]) -> (String, Range<usize>) {
    // Spreadsheet selections are tab-separated plain text on the clipboard.
    let mut rows = value
        .lines()
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.split('\t').map(cell).collect::<Vec<_>>())
        .collect::<Vec<_>>();
    let empty = rows.is_empty();
    if empty {
        rows.push(headings.to_vec());
        rows.push(vec!["DLSS".into(), "4X".into()]);
    } else if rows.iter().all(|r| r.len() == 1) {
        rows.insert(0, headings.to_vec());
    }
    let cols = rows.iter().map(Vec::len).max().unwrap_or(2).max(2);
    let mut text = String::new();
    for (i, row) in rows.iter().enumerate() {
        if i != 0 {
            text.push('\n');
        }
        text.push('|');
        for col in 0..cols {
            text.push(' ');
            if let Some(value) = row.get(col) {
                text.push_str(value);
            }
            text.push_str(" |");
        }
        if i == 0 {
            text.push_str("\n|");
            text.push_str(&" --- |".repeat(cols));
        }
        if text.len() > rtx_fg_manager::recommendations::NOTES_LIMIT * 4 {
            break;
        }
    }
    let select = if empty && let Some(i) = text.find("DLSS") {
        i..i + 4
    } else {
        text.len()..text.len()
    };
    (text, select)
}

fn line_body(line: &str) -> &str {
    for mark in [
        "###### ", "##### ", "#### ", "### ", "## ", "# ", "* ", "- ", "+ ",
    ] {
        if let Some(body) = line.strip_prefix(mark) {
            return body;
        }
    }
    if let Some((index, body)) = line.split_once(". ")
        && !index.is_empty()
        && index.bytes().all(|b| b.is_ascii_digit())
    {
        return body;
    }
    line
}

pub(super) fn format_edit(
    source: &str,
    selected: Range<usize>,
    mark: Mark,
    headings: [String; 2],
) -> Option<Edit> {
    let value = source.get(selected.clone())?;
    let marker = match mark {
        Mark::Bold => "**",
        Mark::Italic => "_",
        Mark::Strike => "~~",
        Mark::Code => "`",
        _ => "",
    };
    if !marker.is_empty() {
        let n = marker.len();
        let (start, end) = (selected.start, selected.end);
        if source[..start].ends_with(marker) && source[end..].starts_with(marker) {
            return Some(Edit {
                range: start - n..end + n,
                text: value.to_owned(),
                selection: start - n..end - n,
            });
        }
        if let Some(inner) = value
            .strip_prefix(marker)
            .and_then(|v| v.strip_suffix(marker))
        {
            return Some(Edit {
                range: selected,
                text: inner.to_owned(),
                selection: start..start + inner.len(),
            });
        }
        let text = format!("{marker}{value}{marker}");
        return Some(Edit {
            range: selected,
            text,
            selection: start + n..end + n,
        });
    }
    if mark == Mark::Table {
        let before = if selected.start == 0 || source[..selected.start].ends_with('\n') {
            ""
        } else {
            "\n\n"
        };
        let after = if source[selected.end..].starts_with('\n') {
            ""
        } else {
            "\n"
        };
        let (data, select) = table(value, headings);
        let offset = selected.start + before.len();
        return Some(Edit {
            range: selected,
            text: format!("{before}{data}{after}"),
            selection: select.start + offset..select.end + offset,
        });
    }
    let start = source[..selected.start].rfind('\n').map_or(0, |p| p + 1);
    let end = if value.ends_with('\n') {
        selected.end - 1
    } else {
        source[selected.end..]
            .find('\n')
            .map_or(source.len(), |p| p + selected.end)
    };
    let original = &source[start..end];
    let first = match mark {
        Mark::Large => "# ",
        Mark::Medium => "## ",
        Mark::Small => "###### ",
        Mark::Bullet => "- ",
        Mark::Number => "1. ",
        _ => "",
    };
    let clear = original.starts_with(first) && !first.is_empty();
    let mut text = String::new();
    for (i, line) in original.split('\n').enumerate() {
        if i != 0 {
            text.push('\n');
        }
        if !clear {
            if mark == Mark::Number {
                text.push_str(&format!("{}. ", i + 1));
            } else {
                text.push_str(first);
            }
        }
        text.push_str(line_body(line));
    }
    let cursor = start + text.len();
    let selection = if selected.is_empty() {
        cursor..cursor
    } else {
        start..cursor
    };
    Some(Edit {
        range: start..end,
        text,
        selection,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn edit(s: &str, r: Range<usize>, m: Mark) -> (String, Range<usize>) {
        let e = format_edit(s, r, m, ["参数".into(), "推荐值".into()]).unwrap();
        let mut out = s.to_string();
        out.replace_range(e.range, &e.text);
        assert!(out.get(e.selection.clone()).is_some());
        (out, e.selection)
    }
    #[test]
    fn reversible_unicode_formatting_and_undo_range() {
        let src = "中文📷 / GPU";
        for m in [Mark::Bold, Mark::Italic, Mark::Strike, Mark::Code] {
            let (out, r) = edit(src, 3..10, m);
            assert_eq!(&out[r.clone()], "文📷");
            assert_eq!(edit(&out, r, m).0, src);
        }
        let (out, r) = edit("帧", 3..3, Mark::Bold);
        assert_eq!((out, r), ("帧****".into(), 5..5));
        assert!(format_edit(src, 1..2, Mark::Code, Default::default()).is_none());
    }
    #[test]
    fn headings_lists_and_table_templates_preserve_lines() {
        let text = "标题\nA\nB\nC";
        assert_eq!(edit(text, 2 * 3..2 * 3, Mark::Medium).0, "## 标题\nA\nB\nC");
        assert_eq!(edit(text, 7..11, Mark::Number).0, "标题\n1. A\n2. B\nC");
        assert_eq!(edit("## 说明", 0..0, Mark::Body).0, "说明");
        let (out, r) = edit("", 0..0, Mark::Table);
        assert_eq!(&out[r], "DLSS");
        let tab = "A\tB\n一\t二";
        assert!(
            edit(tab, 0..tab.len(), Mark::Table)
                .0
                .contains("| 一 | 二 |")
        );
        assert!(Edit::insert(0..0, "🎮".into()).within_limit("", 1));
        assert!(!Edit::insert(0..0, "🎮".into()).within_limit("A", 1));
    }
}
