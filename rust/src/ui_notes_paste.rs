//! Clipboard rich text is converted to inert Markdown, never displayed as HTML.
//! Do not fetch images, navigate URLs, or use the source URL in a CF_HTML header.
use html5ever::tokenizer::{
    BufferQueue, Tag, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer,
};
use regex::Regex;
use std::sync::LazyLock;

const BYTE_LIMIT: usize = 512 * 1024;

#[cfg(windows)]
fn clipboard_html() -> Option<String> {
    use windows::Win32::{
        Foundation::HGLOBAL,
        System::{
            DataExchange::{
                CloseClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW,
            },
            Memory::{GlobalLock, GlobalSize, GlobalUnlock},
        },
    };
    struct Open;
    impl Drop for Open {
        fn drop(&mut self) {
            // SAFETY: created only after successfully opening on this thread.
            unsafe {
                let _ = CloseClipboard();
            }
        }
    }
    struct Memory(HGLOBAL);
    impl Drop for Memory {
        fn drop(&mut self) {
            // SAFETY: only paired with a successful GlobalLock on this handle.
            unsafe {
                let _ = GlobalUnlock(self.0);
            }
        }
    }
    // SAFETY: the copied buffer stays locked and the clipboard stays open for
    // the entire read. No handle, reference or pointer escapes this function.
    unsafe {
        let format = RegisterClipboardFormatW(windows::core::w!("HTML Format"));
        if format == 0 {
            return None;
        }
        OpenClipboard(None).ok()?;
        let _open = Open;
        let handle = HGLOBAL(GetClipboardData(format).ok()?.0);
        let size = GlobalSize(handle);
        if !(1..=BYTE_LIMIT).contains(&size) {
            return None;
        }
        let ptr = GlobalLock(handle);
        if ptr.is_null() {
            return None;
        }
        let _lock = Memory(handle);
        let bytes = std::slice::from_raw_parts(ptr.cast::<u8>(), size);
        let end = bytes.iter().position(|&c| c == 0).unwrap_or(size);
        Some(std::str::from_utf8(&bytes[..end]).ok()?.to_owned())
    }
}

#[cfg(not(windows))]
fn clipboard_html() -> Option<String> {
    None
}

fn fragment(raw: &str) -> Option<&str> {
    if raw.len() > BYTE_LIMIT {
        return None;
    }
    let offset = |name: &str| {
        raw.lines()
            .take(14)
            .find_map(|line| line.strip_prefix(name)?.trim().parse::<usize>().ok())
    };
    if let (Some(start), Some(end)) = (offset("StartFragment:"), offset("EndFragment:"))
        && let Some(s) = raw.get(start..end)
        && !s.trim().is_empty()
        && !s.starts_with("Version:")
    {
        return Some(s);
    }
    if let Some((_, tail)) = raw.split_once("<!--StartFragment-->") {
        return tail.split_once("<!--EndFragment-->").map(|(s, _)| s);
    }
    if raw.starts_with("Version:") {
        return None;
    }
    raw.trim_start().starts_with('<').then_some(raw)
}

#[derive(Default)]
pub(super) struct Paste {
    pub text: String,
    pub omitted: bool,
}

#[derive(Default)]
struct Sink {
    output: Paste,
    ignore: Option<String>,
    pre: bool,
    lists: Vec<usize>,
    row: Vec<String>,
    cell: Option<String>,
    first_row: bool,
    span: Vec<String>,
    formatted: bool,
    pending_space: bool,
    in_heading: bool,
}

fn style_value<'a>(style: &'a str, name: &str) -> Option<&'a str> {
    style.split(';').find_map(|s| {
        let (key, value) = s.split_once(':')?;
        (key.trim() == name).then(|| value.trim())
    })
}

impl Sink {
    fn current(&mut self) -> &mut String {
        self.cell.as_mut().unwrap_or(&mut self.output.text)
    }
    fn br(&mut self, n: usize) {
        self.pending_space = false;
        if self.cell.is_some() {
            self.pending_space = true;
            return;
        }
        let s = &mut self.output.text;
        if s.is_empty() {
            return;
        }
        let tail = s.chars().rev().take_while(|c| *c == '\n').count();
        for _ in tail..n {
            s.push('\n');
        }
    }
    fn write(&mut self, text: &str) {
        if self.pre {
            self.current().push_str(text);
            return;
        }
        for c in text.chars() {
            if c.is_whitespace() {
                self.pending_space = true;
                continue;
            }
            if self.pending_space {
                let s = self.current();
                if !s.is_empty() && !s.ends_with(char::is_whitespace) {
                    s.push(' ');
                }
                self.pending_space = false;
            }
            self.current().push(c);
        }
    }
    fn markdown(&mut self, mark: &str) {
        self.formatted = true;
        self.write(mark);
    }
    fn close_cell(&mut self) {
        if let Some(cell) = self.cell.take() {
            self.row.push(cell.trim().replace('|', "\\|"));
        }
    }
    fn close_row(&mut self) {
        self.close_cell();
        if self.row.is_empty() {
            return;
        }
        self.br(1);
        self.output.text.push_str("| ");
        self.output.text.push_str(&self.row.join(" | "));
        self.output.text.push_str(" |");
        if self.first_row {
            self.output.text.push_str("\n|");
            self.output.text.push_str(&" --- |".repeat(self.row.len()));
            self.first_row = false;
        }
        self.row.clear();
    }
    fn tag(&mut self, tag: Tag) {
        let name = tag.name.as_ref();
        let open = tag.kind == TagKind::StartTag;
        if let Some(ignored) = &self.ignore {
            if !open && name == ignored {
                self.ignore = None;
            }
            return;
        }
        if matches!(
            name,
            "style"
                | "script"
                | "noscript"
                | "template"
                | "head"
                | "svg"
                | "object"
                | "iframe"
                | "canvas"
                | "video"
                | "audio"
        ) {
            if open && !tag.self_closing {
                self.ignore = Some(name.to_owned());
            }
            return;
        }
        if name == "img" || name == "a" {
            self.output.omitted = true;
        }
        if name == "pre" {
            self.br(1);
            self.pre = open;
            self.markdown("\u{0060}\u{0060}\u{0060}");
            self.br(if open { 1 } else { 2 });
            return;
        }
        if self.pre {
            return;
        }
        match name {
            "p" | "div" | "section" | "article" | "blockquote" => self.br(1),
            "br" => self.br(1),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.br(2);
                self.in_heading = open;
                if open {
                    self.markdown(&format!(
                        "{} ",
                        "#".repeat(usize::from(name.as_bytes()[1] - b'0'))
                    ));
                }
            }
            "ul" | "ol" => {
                self.br(if self.lists.is_empty() { 2 } else { 1 });
                if open {
                    self.lists.push(usize::from(name == "ol"));
                } else {
                    self.lists.pop();
                    if self.lists.is_empty() {
                        self.br(2);
                    }
                }
            }
            "li" => {
                self.br(1);
                if open {
                    let level = self.lists.len().saturating_sub(1).min(4);
                    let marker = if let Some(number) = self.lists.last_mut().filter(|v| **v > 0) {
                        let label = format!("{number}. ");
                        *number += 1;
                        label
                    } else {
                        "- ".to_owned()
                    };
                    self.markdown(&format!("{}{marker}", "  ".repeat(level)));
                }
            }
            "table" => {
                if !open {
                    self.close_row();
                }
                self.br(2);
                self.first_row = true;
                self.formatted = true;
            }
            "tr" => self.close_row(),
            "th" | "td" => {
                self.close_cell();
                if open {
                    self.cell = Some(String::new());
                }
            }
            "strong" | "b" if !self.in_heading => self.markdown("**"),
            "i" | "em" => self.markdown("*"),
            "s" | "strike" | "del" => self.markdown("~~"),
            "code" => self.markdown("\u{0060}"),
            "span" if open => {
                let style = tag
                    .attrs
                    .iter()
                    .find(|a| a.name.local.as_ref() == "style")
                    .map(|a| a.value.to_ascii_lowercase())
                    .unwrap_or_default();
                let mut marker = String::new();
                if !self.in_heading
                    && matches!(
                        style_value(&style, "font-weight"),
                        Some("bold" | "600" | "700" | "800" | "900")
                    )
                {
                    marker.push_str("**");
                }
                if style_value(&style, "font-style") == Some("italic") {
                    marker.push('*');
                }
                if !marker.is_empty() {
                    self.markdown(&marker);
                }
                self.span.push(marker);
            }
            "span" => {
                if let Some(m) = self.span.pop().filter(|s| !s.is_empty()) {
                    self.markdown(&m);
                }
            }
            _ => {}
        }
    }
}

impl TokenSink for Sink {
    type Handle = ();
    fn process_token(&mut self, token: Token, _: u64) -> TokenSinkResult<Self::Handle> {
        match token {
            Token::TagToken(tag) => self.tag(tag),
            Token::CharacterTokens(s) if self.ignore.is_none() => self.write(&s),
            _ => {}
        }
        TokenSinkResult::Continue
    }
}

fn from_html(raw: &str) -> Option<Paste> {
    let mut tokens = Tokenizer::new(Sink::default(), Default::default());
    let mut input = BufferQueue::default();
    input.push_back(fragment(raw)?.into());
    let _ = tokens.feed(&mut input);
    tokens.end();
    let mut sink = tokens.sink;
    sink.close_row();
    let mut value = sink.output;
    value.text = value.text.trim().to_owned();
    (sink.formatted || value.omitted).then_some(value)
}

fn markdown_body(raw: &str) -> &str {
    let fence = "\u{0060}\u{0060}\u{0060}";
    let Some((start, rest)) = raw.trim().split_once('\n') else {
        return raw;
    };
    if let Some(lang) = start.strip_prefix(fence)
        && matches!(
            lang.trim().to_ascii_lowercase().as_str(),
            "markdown" | "md" | "gfm"
        )
        && let Some(body) = rest.strip_suffix(fence)
    {
        return body.trim_end_matches('\n');
    }
    raw
}

// Keep raw Markdown from an AI copy button, even when its entire output was
// wrapped in a code block. Do not persist remote URLs from clipboard markup.
fn convert(plain: &str, html: Option<&str>, plain_only: bool) -> Paste {
    static LINKS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)!?\[([^\]\n]*)\]\((?:https?://|file:|data:|javascript:)[^)\n]*\)").unwrap()
    });
    static URLS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?i)\bhttps?://[^\s<>"，。；、）\]]+"#).unwrap());
    let normalized = plain.replace("\r\n", "\n").replace('\r', "\n");
    if plain_only {
        return Paste {
            text: normalized,
            omitted: false,
        };
    }
    let md = markdown_body(&normalized);
    let plain_markdown = md != normalized
        || (md.contains("| ---")
            || md.contains("|---")
            || md
                .lines()
                .any(|l| l.starts_with("# ") || l.starts_with("## ")))
            && html.is_some_and(|s| s.contains("<pre"));
    let mut paste = if plain_markdown {
        None
    } else {
        html.and_then(from_html)
    }
    .or_else(|| {
        md.trim_start()
            .starts_with('<')
            .then(|| from_html(md))
            .flatten()
    })
    .unwrap_or_else(|| Paste {
        text: md.to_owned(),
        omitted: false,
    });
    let labeled = LINKS.replace_all(&paste.text, "$1");
    let clean = URLS.replace_all(&labeled, "");
    paste.omitted |= clean != paste.text;
    paste.text = clean.replace('<', "＜").replace('>', "›");
    paste
}

pub(super) fn read(plain: &str, plain_only: bool) -> Paste {
    if plain.len() > BYTE_LIMIT {
        return Paste {
            text: plain.to_owned(),
            omitted: false,
        };
    }
    let html = if plain_only { None } else { clipboard_html() };
    convert(plain, html.as_deref(), plain_only)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn html_clipboard_retains_headings_lists_styles_and_table_alignment() {
        let raw = "Version:1.0\r\nStartFragment:999999\r\nEndFragment:3\r\nSourceURL:https://secret.invalid\r\n<!--StartFragment--><h2>画质</h2><p><strong>高</strong> &amp; <span style=\"font-weight: 700;\">稳</span></p><ol><li>打开</li><li>重启</li></ol><table><tr><th>模式</th><th>倍率</th></tr><tr><td>DLSS</td><td>4X</td></tr></table><!--EndFragment-->";
        let output = convert("plain", Some(raw), false);
        assert!(
            output.text.starts_with("## 画质\n\n**高** & **稳**"),
            "{}",
            output.text
        );
        assert!(output.text.contains("1. 打开\n2. 重启"));
        assert!(
            output
                .text
                .contains("| 模式 | 倍率 |\n| --- | --- |\n| DLSS | 4X |")
        );
        assert!(!output.text.contains("secret"));
    }
    #[test]
    fn html_ignores_images_urls_scripts_and_unsafe_headers() {
        let raw = "<b>本地</b><a href='file:///test'>标题</a><img src='https://x'><script>secret()</script><style>color:red</style>";
        let output = convert("plain", Some(raw), false);
        assert!(output.omitted);
        assert_eq!(output.text, "**本地**标题");
        assert_eq!(convert("原文", Some(raw), true).text, "原文");
        assert!(fragment("Version:1.0\nStartFragment:999999999\nEndFragment:1").is_none());
        assert!(fragment(&"x".repeat(BYTE_LIMIT + 1)).is_none());
    }
    #[test]
    fn ai_markdown_fences_and_plain_unicode_are_supported() {
        let body = "\u{0060}\u{0060}\u{0060}markdown\r\n## 你好\r\n**画质** [链接](https://example.com)\r\n\u{0060}\u{0060}\u{0060}";
        assert_eq!(convert(body, None, false).text, "## 你好\n**画质** 链接");
        assert_eq!(
            convert("原有文字\nDX12\n🌙", None, false).text,
            "原有文字\nDX12\n🌙"
        );
    }
}
