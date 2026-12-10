use ropey::{Rope, RopeSlice};
use serde::{Deserialize, Serialize};
use std::{borrow::Cow, collections::VecDeque, ops::Range};
use unicode_segmentation::{GraphemeCursor, GraphemeIncomplete};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum Encoding {
    #[default]
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    Gb18030,
}

impl Encoding {
    pub const ALL: [Self; 5] = [
        Self::Utf8,
        Self::Utf8Bom,
        Self::Utf16Le,
        Self::Utf16Be,
        Self::Gb18030,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf8Bom => "UTF-8 BOM",
            Self::Utf16Le => "UTF-16 LE",
            Self::Utf16Be => "UTF-16 BE",
            Self::Gb18030 => "GB18030",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Eol {
    Lf,
    CrLf,
    Cr,
}

impl Default for Eol {
    fn default() -> Self {
        if cfg!(windows) { Self::CrLf } else { Self::Lf }
    }
}

impl Eol {
    pub fn text(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::CrLf => "\r\n",
            Self::Cr => "\r",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Lf => "LF",
            Self::CrLf => "CRLF",
            Self::Cr => "CR",
        }
    }
    pub fn detect(text: &str) -> Self {
        match text.find(['\r', '\n']).map(|i| &text[i..]) {
            Some(s) if s.starts_with("\r\n") => Self::CrLf,
            Some(s) if s.starts_with('\r') => Self::Cr,
            Some(_) => Self::Lf,
            None => Self::default(),
        }
    }
    pub fn normalize(self, text: &str) -> Cow<'_, str> {
        if !text.contains(['\r', '\n']) || (self == Self::Lf && !text.contains('\r')) {
            return Cow::Borrowed(text);
        }
        let mut converted = String::with_capacity(text.len());
        let mut remaining = text;
        while let Some(at) = remaining.find(['\r', '\n']) {
            converted.push_str(&remaining[..at]);
            converted.push_str(self.text());
            let skip = if remaining[at..].starts_with("\r\n") {
                2
            } else {
                1
            };
            remaining = &remaining[at + skip..];
        }
        converted.push_str(remaining);
        Cow::Owned(converted)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Selection {
    pub anchor: usize,
    pub caret: usize,
}

impl Selection {
    pub fn range(self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }
    pub fn point(at: usize) -> Self {
        Self {
            anchor: at,
            caret: at,
        }
    }
}

#[derive(Clone)]
pub struct Snapshot {
    pub text: Rope,
    pub selection: Selection,
    pub encoding: Encoding,
    pub eol: Eol,
    pub revision: u64,
}

pub struct Document {
    state: Snapshot,
    undo: VecDeque<Snapshot>,
    redo: Vec<Snapshot>,
    next_revision: u64,
    saved_revision: u64,
}

impl Default for Document {
    fn default() -> Self {
        Self::new("", Encoding::Utf8)
    }
}

impl Document {
    pub fn new(text: &str, encoding: Encoding) -> Self {
        Self {
            state: Snapshot {
                text: Rope::from_str(text),
                selection: Selection::default(),
                encoding,
                eol: Eol::detect(text),
                revision: 0,
            },
            undo: VecDeque::new(),
            redo: Vec::new(),
            next_revision: 1,
            saved_revision: 0,
        }
    }
    pub fn recovered(text: &str, encoding: Encoding, eol: Eol, selection: Selection) -> Self {
        let mut doc = Self::new(text, encoding);
        doc.state.eol = eol;
        doc.state.revision = 1;
        doc.next_revision = 2;
        doc.select(selection.anchor, selection.caret);
        doc
    }
    pub fn text(&self) -> &Rope {
        &self.state.text
    }
    pub fn snapshot(&self) -> Snapshot {
        self.state.clone()
    }
    pub fn revision(&self) -> u64 {
        self.state.revision
    }
    pub fn selection(&self) -> Selection {
        self.state.selection
    }
    pub fn encoding(&self) -> Encoding {
        self.state.encoding
    }
    pub fn eol(&self) -> Eol {
        self.state.eol
    }
    pub fn dirty(&self) -> bool {
        self.revision() != self.saved_revision
    }
    pub fn mark_saved(&mut self, revision: u64) {
        self.saved_revision = revision;
    }

    fn checkpoint(&mut self) {
        if self.undo.len() == 256 {
            self.undo.pop_front();
        }
        self.undo.push_back(self.state.clone());
        self.redo.clear();
        self.state.revision = self.next_revision;
        self.next_revision += 1;
    }
    pub fn undo(&mut self) {
        if let Some(old) = self.undo.pop_back() {
            self.redo.push(std::mem::replace(&mut self.state, old));
        }
    }
    pub fn redo(&mut self) {
        if let Some(new) = self.redo.pop() {
            self.undo.push_back(std::mem::replace(&mut self.state, new));
        }
    }
    pub fn select(&mut self, anchor: usize, caret: usize) {
        let len = self.text().len_chars();
        self.state.selection = Selection {
            anchor: anchor.min(len),
            caret: caret.min(len),
        };
    }
    pub fn move_to(&mut self, at: usize, extend: bool) {
        self.select(if extend { self.selection().anchor } else { at }, at);
    }
    pub fn selected_text(&self) -> String {
        self.text().slice(self.selection().range()).to_string()
    }

    pub fn replace(&mut self, range: Range<usize>, value: &str) {
        let caret = range.start + value.chars().count();
        if self.text().slice(range.clone()) != value {
            self.checkpoint();
            self.state.text.remove(range.clone());
            self.state.text.insert(range.start, value);
        }
        self.move_to(caret, false);
    }
    pub fn insert(&mut self, value: &str) {
        self.replace(self.selection().range(), &self.eol().normalize(value));
    }
    pub fn replace_buffer(&mut self, text: Rope) {
        let caret = self.selection().caret.min(text.len_chars());
        self.checkpoint();
        self.state.text = text;
        self.move_to(caret, false);
    }
    pub fn delete(&mut self, backward: bool) {
        let mut range = self.selection().range();
        if range.is_empty() {
            if backward {
                range.start = self.boundary(range.start, false);
            } else {
                range.end = self.boundary(range.end, true);
            }
        }
        self.replace(range, "");
    }
    pub fn set_encoding(&mut self, encoding: Encoding) {
        if encoding != self.encoding() {
            self.checkpoint();
            self.state.encoding = encoding;
        }
    }
    pub fn set_eol(&mut self, eol: Eol) {
        let raw = self.text().to_string();
        let converted = eol.normalize(&raw);
        if eol == self.eol() && converted == raw {
            return;
        }
        let a = self.line_column(self.selection().anchor);
        let b = self.line_column(self.selection().caret);
        self.checkpoint();
        self.state.text = Rope::from_str(&converted);
        self.state.eol = eol;
        self.select(self.at_line_column(a.0, a.1), self.at_line_column(b.0, b.1));
    }
    pub fn line_column(&self, at: usize) -> (usize, usize) {
        let at = at.min(self.text().len_chars());
        let line = self.text().char_to_line(at);
        (line, at - self.text().line_to_char(line))
    }
    pub fn at_line_column(&self, line: usize, column: usize) -> usize {
        let line = line.min(self.text().len_lines() - 1);
        self.text().line_to_char(line) + column.min(self.line_body(line).len_chars())
    }
    pub fn line_body(&self, line: usize) -> RopeSlice<'_> {
        line_body(&self.state.text, line)
    }

    // GraphemeCursor asks for adjacent chunks when a grapheme spans two rope leaves.
    pub fn boundary(&self, at: usize, forward: bool) -> usize {
        let rope = self.text();
        let byte = rope.char_to_byte(at);
        if (forward && byte == rope.len_bytes()) || (!forward && byte == 0) {
            return at;
        }
        let mut cursor = GraphemeCursor::new(byte, rope.len_bytes(), true);
        let mut lookup = if forward { byte } else { byte - 1 };
        loop {
            let (chunk, start, _, _) = rope.chunk_at_byte(lookup);
            let result = if forward {
                cursor.next_boundary(chunk, start)
            } else {
                cursor.prev_boundary(chunk, start)
            };
            match result {
                Ok(next) => return next.map(|n| rope.byte_to_char(n)).unwrap_or(at),
                Err(GraphemeIncomplete::NextChunk) => lookup = start + chunk.len(),
                Err(GraphemeIncomplete::PrevChunk) => lookup = start - 1,
                Err(GraphemeIncomplete::PreContext(end)) => {
                    let (context, offset, _, _) = rope.chunk_at_byte(end - 1);
                    cursor.provide_context(&context[..end - offset], offset);
                }
                Err(GraphemeIncomplete::InvalidOffset) => {
                    unreachable!("cursor is inside its rope chunk")
                }
            }
        }
    }
    pub fn word_edge(&self, mut at: usize, forward: bool) -> usize {
        let len = self.text().len_chars();
        let classify = |c: char| {
            if c.is_whitespace() {
                0
            } else if c.is_alphanumeric() || c == '_' {
                1
            } else {
                2
            }
        };
        let peek = |at| {
            if forward {
                (at < len).then(|| self.text().char(at))
            } else {
                (at > 0).then(|| self.text().char(at - 1))
            }
        };
        let Some(first) = peek(at) else { return at };
        let class = classify(first);
        while peek(at).is_some_and(|c| classify(c) == class) {
            at = self.boundary(at, forward);
        }
        at
    }
    pub fn duplicate_line(&mut self) {
        let (line, col) = self.line_column(self.selection().caret);
        let body = self.line_body(line).to_string();
        let at = self.at_line_column(line, usize::MAX);
        let ending = self
            .text()
            .line(line)
            .slice(body.chars().count()..)
            .to_string();
        let eol = if ending.is_empty() {
            self.eol().text()
        } else {
            &ending
        };
        self.replace(at..at, &format!("{eol}{body}"));
        self.move_to(self.at_line_column(line + 1, col), false);
    }
    pub fn newline(&mut self) {
        let (line, column) = self.line_column(self.selection().range().start);
        let leading: String = self
            .line_body(line)
            .chars()
            .take(column)
            .take_while(|&c| c == ' ' || c == '\t')
            .collect();
        self.insert(&format!("{}{leading}", self.eol().text()));
    }
    pub fn indent_lines(&mut self, width: usize, remove: bool) {
        let selected = self.selection();
        let range = selected.range();
        let first = self.line_column(range.start).0;
        let last = self
            .line_column(if range.is_empty() {
                range.end
            } else {
                range.end - 1
            })
            .0;
        let start = self.text().line_to_char(first);
        let end = self.text().line_to_char(last + 1);
        let a = self.line_column(selected.anchor);
        let b = self.line_column(selected.caret);
        let mut output = String::new();
        let mut removed = Vec::new();
        for line in first..=last {
            let raw = self.text().line(line);
            let skip = if remove {
                if raw.chars().next() == Some('\t') {
                    1
                } else {
                    raw.chars().take(width).take_while(|&c| c == ' ').count()
                }
            } else {
                output.extend(std::iter::repeat_n(' ', width));
                0
            };
            removed.push(skip);
            for chunk in raw.slice(skip..).chunks() {
                output.push_str(chunk);
            }
        }
        self.replace(start..end, &output);
        let adjust = |(line, col): (usize, usize)| {
            let col = if line < first || line > last || col == 0 && !range.is_empty() {
                col
            } else if remove {
                col.saturating_sub(removed[line - first])
            } else {
                col + width
            };
            self.at_line_column(line, col)
        };
        self.select(adjust(a), adjust(b));
    }
    pub fn change_case(&mut self, upper: bool) {
        let range = self.selection().range();
        let input = self.selected_text();
        let output = if upper {
            input.to_uppercase()
        } else {
            input.to_lowercase()
        };
        self.replace(range.clone(), &output);
        self.select(range.start, self.selection().caret);
    }
    pub fn trim_line_ends(&mut self) {
        let mut output = String::with_capacity(self.text().len_bytes());
        for line in self.text().lines() {
            let raw = line.to_string();
            let body = raw.trim_end_matches(['\n', '\r']);
            output.push_str(body.trim_end_matches([' ', '\t']));
            output.push_str(&raw[body.len()..]);
        }
        let a = self.line_column(self.selection().anchor);
        let b = self.line_column(self.selection().caret);
        self.replace(0..self.text().len_chars(), &output);
        self.select(self.at_line_column(a.0, a.1), self.at_line_column(b.0, b.1));
    }
}

pub(crate) fn line_body(text: &Rope, line: usize) -> RopeSlice<'_> {
    let raw = text.line(line);
    let mut end = raw.len_chars();
    if end > 0 && raw.char(end - 1) == '\n' {
        end -= 1;
    }
    if end > 0 && raw.char(end - 1) == '\r' {
        end -= 1;
    }
    raw.slice(..end)
}
