//! Map a passive subset of HTML to the same blocks and runs as Markdown.
use super::{Builder, CapturedImage, ColumnAlign, TableBuilder};
use html5gum::{StartTag, Token, Tokenizer};
use std::ops::Range;

fn attr<'a>(tag: &'a StartTag<()>, key: &[u8]) -> Option<&'a str> {
    std::str::from_utf8(&tag.attributes.get(key)?.value).ok()
}

fn dimension(tag: &StartTag<()>, key: &str) -> Option<u32> {
    let style = attr(tag, b"style").and_then(|s| {
        s.rsplit(';').find_map(|property| {
            let (name, value) = property.split_once(':')?;
            name.trim().eq_ignore_ascii_case(key).then_some(value)
        })
    });
    let value = style.or_else(|| attr(tag, key.as_bytes()))?.trim();
    value
        .strip_suffix("px")
        .unwrap_or(value)
        .trim()
        .parse()
        .ok()
        .filter(|&n| n > 0)
}

fn centered(tag: &StartTag<()>) -> bool {
    tag.name == b"center"
        || attr(tag, b"align").is_some_and(|s| s.eq_ignore_ascii_case("center"))
        || attr(tag, b"style").is_some_and(|s| {
            s.split(';').any(|property| {
                property.split_once(':').is_some_and(|(name, value)| {
                    name.trim().eq_ignore_ascii_case("text-align")
                        && value.trim().eq_ignore_ascii_case("center")
                })
            })
        })
}

impl Builder {
    pub(super) fn handle_inline_html(&mut self, raw: &str, range: Range<usize>) {
        for token in Tokenizer::new(raw).flatten() {
            self.html_inline(token, &range);
        }
    }

    fn html_inline(&mut self, token: Token, range: &Range<usize>) {
        let (name, open) = match &token {
            Token::StartTag(tag) => (tag.name.as_slice(), Some(tag)),
            Token::EndTag(tag) => (tag.name.as_slice(), None),
            _ => return,
        };
        let counter = match name {
            b"b" | b"strong" | b"summary" => &mut self.strong,
            b"i" | b"em" => &mut self.emphasis,
            b"s" | b"del" | b"strike" => &mut self.strikethrough,
            b"code" | b"kbd" => &mut self.html_code,
            b"a" => {
                if let Some(tag) = open {
                    if let Some(href) = attr(tag, b"href") {
                        let link = self.intern_link(href.to_owned());
                        self.link_stack.push(link);
                    }
                } else {
                    self.link_stack.pop();
                }
                return;
            }
            b"br" if open.is_some() => {
                self.extend_inline_range(range);
                self.push_inline_text("\n", self.current_style(), false);
                return;
            }
            b"img" => {
                let Some(tag) = open else { return };
                let Some(src) = attr(tag, b"src").filter(|s| !s.trim().is_empty()) else {
                    return;
                };
                self.extend_inline_range(range);
                self.push_image(CapturedImage {
                    range: range.clone(),
                    src: src.to_owned(),
                    alt: attr(tag, b"alt").unwrap_or_default().to_owned(),
                    title: attr(tag, b"title").unwrap_or_default().to_owned(),
                    link: self.current_link(),
                    width_hint: dimension(tag, "width"),
                    height_hint: dimension(tag, "height"),
                });
                return;
            }
            _ => return,
        };
        if open.is_some() {
            *counter += 1;
        } else {
            *counter = counter.saturating_sub(1);
        }
    }

    pub(super) fn flush_html_block(&mut self, html: String, range: Range<usize>) {
        let styles = (
            self.strong,
            self.emphasis,
            self.strikethrough,
            self.html_code,
        );
        let saved_links = std::mem::take(&mut self.link_stack);
        let mut alignment = Vec::new();
        let mut hidden = None;
        let mut table: Option<TableBuilder> = None;
        for token in Tokenizer::new(html.as_str()).flatten() {
            if let Some(name) = &hidden {
                if matches!(&token, Token::EndTag(tag) if &tag.name == name) {
                    hidden = None;
                }
                continue;
            }
            match token {
                Token::StartTag(tag)
                    if matches!(tag.name.as_slice(), b"script" | b"style" | b"template") =>
                {
                    hidden = Some(tag.name);
                }
                Token::StartTag(tag) if tag.name == b"table" && table.is_none() => {
                    self.flush_inline();
                    table = Some(TableBuilder {
                        alignments: vec![],
                        headers: vec![],
                        rows: vec![],
                        current_row: vec![],
                        in_head: false,
                        in_cell: false,
                        range: range.clone(),
                    });
                }
                Token::StartTag(tag)
                    if matches!(tag.name.as_slice(), b"td" | b"th") && table.is_some() =>
                {
                    let t = table.as_mut().unwrap();
                    t.in_cell = true;
                    t.in_head |= tag.name == b"th" && t.rows.is_empty() && t.headers.is_empty();
                    let col = t.current_row.len();
                    if let Some(align) = attr(&tag, b"align") {
                        t.alignments
                            .resize(t.alignments.len().max(col + 1), ColumnAlign::None);
                        t.alignments[col] = match align.to_ascii_lowercase().as_str() {
                            "right" => ColumnAlign::Right,
                            "center" => ColumnAlign::Center,
                            _ => ColumnAlign::Left,
                        };
                    }
                }
                Token::EndTag(tag)
                    if matches!(tag.name.as_slice(), b"td" | b"th") && table.is_some() =>
                {
                    let t = table.as_mut().unwrap();
                    t.current_row.push(self.take_runs());
                    t.in_cell = false;
                    self.inline_range = None;
                }
                Token::EndTag(tag) if tag.name == b"tr" && table.is_some() => {
                    let t = table.as_mut().unwrap();
                    let row = std::mem::take(&mut t.current_row);
                    if t.in_head {
                        t.headers = row;
                        t.in_head = false;
                    } else if !row.is_empty() {
                        t.rows.push(row);
                    }
                }
                Token::EndTag(tag) if tag.name == b"table" => {
                    if let Some(t) = table.take() {
                        self.flush_table(t);
                    }
                }
                _ if table.as_ref().is_some_and(|t| !t.in_cell) => {}
                Token::String(text) => {
                    let text = String::from_utf8_lossy(&text.value);
                    if !text.trim().is_empty() {
                        self.extend_inline_range(&range);
                        self.push_inline_text(
                            text.trim_matches(['\n', '\r']),
                            self.current_style(),
                            false,
                        );
                    }
                }
                Token::StartTag(tag) if tag.name == b"hr" => {
                    self.push_event(pulldown_cmark::Event::Rule, range.clone());
                }
                Token::StartTag(tag)
                    if matches!(
                        tag.name.as_slice(),
                        b"div" | b"p" | b"figure" | b"figcaption" | b"center"
                    ) && table.is_none() =>
                {
                    self.flush_inline();
                    alignment.push(self.centered);
                    self.centered |= centered(&tag);
                }
                Token::EndTag(tag)
                    if matches!(
                        tag.name.as_slice(),
                        b"div" | b"p" | b"figure" | b"figcaption" | b"center"
                    ) && table.is_none() =>
                {
                    self.flush_inline();
                    self.centered = alignment.pop().unwrap_or(false);
                }
                _ => self.html_inline(token, &range),
            }
        }
        if let Some(t) = table {
            self.flush_table(t);
        }
        self.flush_inline();
        // Incomplete HTML being edited must not leak styles or links into following Markdown.
        (
            self.strong,
            self.emphasis,
            self.strikethrough,
            self.html_code,
        ) = styles;
        self.link_stack = saved_links;
        self.centered = false;
    }
}
