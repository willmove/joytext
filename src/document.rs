use ropey::{Rope, RopeSlice};
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    collections::{BTreeSet, VecDeque},
    ops::Range,
    sync::Arc,
};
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
    pub extra_selections: Arc<[Selection]>,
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
                extra_selections: Arc::default(),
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
    pub fn blank(encoding: Encoding, eol: Eol) -> Self {
        let mut doc = Self::new("", encoding);
        doc.state.eol = eol;
        doc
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
    pub fn selections(&self) -> impl Iterator<Item = Selection> + '_ {
        std::slice::from_ref(&self.state.selection)
            .iter()
            .chain(self.state.extra_selections.iter())
            .copied()
    }
    pub fn clear_extra_selections(&mut self) {
        self.state.extra_selections = Arc::default();
    }
    pub fn add_selection(&mut self, selection: Selection) {
        self.set_selections(self.selections().chain([selection]).collect());
    }
    pub fn toggle_caret(&mut self, at: usize) {
        let mut selections: Vec<_> = self.selections().collect();
        match selections
            .iter()
            .position(|s| s.range().contains(&at) || s.range().end == at)
        {
            Some(i) if selections.len() > 1 => {
                selections.remove(i);
            }
            Some(_) => return,
            None => selections.insert(0, Selection::point(at)),
        }
        self.set_selections(selections);
    }
    pub fn set_selections(&mut self, mut selections: Vec<Selection>) {
        if selections.is_empty() {
            return;
        }
        let limit = self.text().len_chars();
        for s in &mut selections {
            s.anchor = s.anchor.min(limit);
            s.caret = s.caret.min(limit);
        }
        if selections.len() == 1 {
            let s = selections[0];
            self.select(s.anchor, s.caret);
            return;
        }

        // Merge overlaps and coincident carets while retaining the primary selection's direction.
        let mut ordered: Vec<_> = selections.into_iter().enumerate().collect();
        ordered.sort_unstable_by_key(|(_, s)| (s.range().start, s.range().end));
        let mut merged: Vec<(usize, Selection)> = Vec::new();
        for (index, s) in ordered {
            let range = s.range();
            if let Some((previous, last)) = merged.last_mut()
                && (range.start < last.range().end
                    || range.start == last.range().end
                        && (range.is_empty() || last.range().is_empty()))
            {
                let reversed = if index < *previous {
                    s.anchor > s.caret
                } else {
                    last.anchor > last.caret
                };
                let joined = last.range().start..last.range().end.max(range.end);
                *previous = (*previous).min(index);
                *last = if reversed {
                    Selection {
                        anchor: joined.end,
                        caret: joined.start,
                    }
                } else {
                    Selection {
                        anchor: joined.start,
                        caret: joined.end,
                    }
                };
            } else {
                merged.push((index, s));
            }
        }
        let primary = merged.iter().position(|(i, _)| *i == 0).unwrap();
        self.state.selection = merged.remove(primary).1;
        self.state.extra_selections = merged.into_iter().map(|(_, s)| s).collect();
    }
    pub fn map_selections(&mut self, mut map: impl FnMut(&Self, Selection) -> Selection) {
        let selections = self.selections().map(|s| map(self, s)).collect();
        self.set_selections(selections);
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
        self.clear_extra_selections();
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
    pub fn clipboard_selection(&self) -> String {
        let mut ranges: Vec<_> = self
            .selections()
            .map(Selection::range)
            .filter(|r| !r.is_empty())
            .collect();
        ranges.sort_unstable_by_key(|r| r.start);
        let mut text = String::new();
        for (i, range) in ranges.into_iter().enumerate() {
            if i > 0 {
                text.push_str(self.eol().text());
            }
            for chunk in self.text().slice(range).chunks() {
                text.push_str(chunk);
            }
        }
        text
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
        let value = self.eol().normalize(value);
        if self.state.extra_selections.is_empty() {
            self.replace(self.selection().range(), &value);
        } else {
            self.edit_selections(|_, s| (s.range(), Cow::Borrowed(value.as_ref())), false);
        }
    }
    pub fn indent_carets(&mut self, mut width_at: impl FnMut(&Self, usize) -> usize) {
        self.edit_selections(
            |doc, s| (s.range(), Cow::Owned(" ".repeat(width_at(doc, s.caret)))),
            false,
        );
    }

    fn edit_selections<'a>(
        &mut self,
        mut edit: impl FnMut(&Self, Selection) -> (Range<usize>, Cow<'a, str>),
        select_inserted: bool,
    ) {
        let mut edits: Vec<_> = self
            .selections()
            .enumerate()
            .map(|(i, s)| {
                let (range, text) = edit(self, s);
                (range, text, vec![i])
            })
            .collect();
        edits.sort_unstable_by_key(|(range, _, _)| (range.start, range.end));
        let mut merged: Vec<(Range<usize>, Cow<'_, str>, Vec<usize>)> = Vec::new();
        for (range, text, indices) in edits {
            // Grapheme deletion can expand two distinct carets into the same range.
            if let Some((last, previous, positions)) = merged.last_mut()
                && range.start < last.end
                && text.is_empty()
                && previous.is_empty()
            {
                last.end = last.end.max(range.end);
                positions.extend(indices);
            } else {
                merged.push((range, text, indices));
            }
        }
        let mut result = vec![Selection::default(); 1 + self.state.extra_selections.len()];
        let mut offset = 0;
        for (range, text, positions) in &merged {
            let start = range.start.saturating_add_signed(offset);
            let end = start + text.chars().count();
            let selection = Selection {
                anchor: if select_inserted { start } else { end },
                caret: end,
            };
            for &i in positions {
                result[i] = selection;
            }
            offset += text.chars().count() as isize - range.len() as isize;
        }
        self.apply_edits(merged.into_iter().map(|(range, text, _)| (range, text)));
        self.set_selections(result);
    }

    fn apply_edits<'a>(
        &mut self,
        edits: impl DoubleEndedIterator<Item = (Range<usize>, Cow<'a, str>)>,
    ) {
        let mut changed = false;
        for (range, value) in edits.rev() {
            if self.text().slice(range.clone()) != value.as_ref() {
                if !changed {
                    self.checkpoint();
                    changed = true;
                }
                self.state.text.remove(range.clone());
                self.state.text.insert(range.start, &value);
            }
        }
    }

    pub fn replace_buffer(&mut self, text: Rope) {
        let caret = self.selection().caret.min(text.len_chars());
        self.checkpoint();
        self.state.text = text;
        self.move_to(caret, false);
    }
    pub fn delete(&mut self, backward: bool) {
        let deletion = |doc: &Self, s: Selection| {
            let mut range = s.range();
            if range.is_empty() {
                if backward {
                    range.start = doc.boundary(range.start, false);
                } else {
                    range.end = doc.boundary(range.end, true);
                }
            }
            range
        };
        if self.state.extra_selections.is_empty() {
            self.replace(deletion(self, self.selection()), "");
        } else {
            self.edit_selections(|doc, s| (deletion(doc, s), Cow::Borrowed("")), false);
        }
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
        let positions: Vec<_> = self
            .selections()
            .map(|s| (self.line_column(s.anchor), self.line_column(s.caret)))
            .collect();
        self.checkpoint();
        self.state.text = Rope::from_str(&converted);
        self.state.eol = eol;
        self.set_selections(
            positions
                .into_iter()
                .map(|(a, b)| Selection {
                    anchor: self.at_line_column(a.0, a.1),
                    caret: self.at_line_column(b.0, b.1),
                })
                .collect(),
        );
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
        let positions: Vec<_> = self
            .selections()
            .map(|s| self.line_column(s.caret))
            .collect();
        let lines: BTreeSet<_> = positions.iter().map(|&(line, _)| line).collect();
        let edits: Vec<_> = lines
            .iter()
            .map(|&line| {
                let body = self.line_body(line);
                let base = self.text().line_to_char(line);
                let at = base + body.len_chars();
                let ending = self.text().line(line).slice(body.len_chars()..);
                let eol = if ending.len_chars() == 0 {
                    Cow::Borrowed(self.eol().text())
                } else {
                    Cow::from(ending)
                };
                (at..at, Cow::Owned(format!("{eol}{body}")))
            })
            .collect();
        let lines: Vec<_> = lines.into_iter().collect();
        self.apply_edits(edits.into_iter());
        self.set_selections(
            positions
                .into_iter()
                .map(|(line, col)| {
                    let shift = lines.partition_point(|&other| other <= line);
                    Selection::point(self.at_line_column(line + shift, col))
                })
                .collect(),
        );
    }
    pub fn newline(&mut self) {
        let newline_at = |doc: &Self, range: Range<usize>| {
            let (line, column) = doc.line_column(range.start);
            let leading: String = doc
                .line_body(line)
                .chars()
                .take(column)
                .take_while(|&c| c == ' ' || c == '\t')
                .collect();
            format!("{}{leading}", doc.eol().text())
        };
        if self.state.extra_selections.is_empty() {
            self.insert(&newline_at(self, self.selection().range()));
        } else {
            self.edit_selections(
                |doc, s| (s.range(), Cow::Owned(newline_at(doc, s.range()))),
                false,
            );
        }
    }
    pub fn indent_lines(&mut self, width: usize, remove: bool) {
        let leading = |raw: RopeSlice<'_>| {
            if raw.chars().next() == Some('\t') {
                1
            } else {
                raw.chars().take(width).take_while(|&c| c == ' ').count()
            }
        };
        let mut ranges = Vec::new();
        let positions: Vec<_> = self
            .selections()
            .map(|s| {
                let range = s.range();
                let first = self.line_column(range.start).0;
                let last = self
                    .line_column(range.end - usize::from(!range.is_empty()))
                    .0;
                ranges.push(first..last + 1);
                let adjust = |at| {
                    let (line, col) = self.line_column(at);
                    let col = if line > last || col == 0 && !range.is_empty() {
                        col
                    } else if remove {
                        col.saturating_sub(leading(self.line_body(line)))
                    } else {
                        col + width
                    };
                    (line, col)
                };
                (adjust(s.anchor), adjust(s.caret))
            })
            .collect();

        ranges.sort_unstable_by_key(|range| range.start);
        let mut groups: Vec<Range<usize>> = Vec::new();
        for range in ranges {
            if let Some(previous) = groups.last_mut()
                && range.start <= previous.end
            {
                previous.end = previous.end.max(range.end);
            } else {
                groups.push(range);
            }
        }
        let padding = " ".repeat(width);
        let edits: Vec<_> = groups
            .into_iter()
            .map(|range| {
                let chars =
                    self.text().line_to_char(range.start)..self.text().line_to_char(range.end);
                let mut output = String::new();
                for raw in self.text().lines_at(range.start).take(range.len()) {
                    let skip = if remove {
                        leading(raw)
                    } else {
                        output.push_str(&padding);
                        0
                    };
                    for chunk in raw.slice(skip..).chunks() {
                        output.push_str(chunk);
                    }
                }
                (chars, Cow::Owned(output))
            })
            .collect();
        self.apply_edits(edits.into_iter());
        self.set_selections(
            positions
                .into_iter()
                .map(|(a, b)| Selection {
                    anchor: self.at_line_column(a.0, a.1),
                    caret: self.at_line_column(b.0, b.1),
                })
                .collect(),
        );
    }
    pub fn change_case(&mut self, upper: bool) {
        self.edit_selections(
            |doc, s| {
                let range = s.range();
                let input = Cow::from(doc.text().slice(range.clone()));
                let output = if upper {
                    input.to_uppercase()
                } else {
                    input.to_lowercase()
                };
                (range, Cow::Owned(output))
            },
            true,
        );
    }
    pub fn trim_line_ends(&mut self) {
        let mut changed = false;
        let mut output = String::with_capacity(self.text().len_bytes());
        for line in self.text().lines() {
            let raw = Cow::from(line);
            let body = raw.trim_end_matches(['\n', '\r']);
            let trimmed = body.trim_end_matches([' ', '\t']);
            changed |= trimmed.len() != body.len();
            output.push_str(trimmed);
            output.push_str(&raw[body.len()..]);
        }
        if !changed {
            return;
        }
        let positions: Vec<_> = self
            .selections()
            .map(|s| (self.line_column(s.anchor), self.line_column(s.caret)))
            .collect();
        self.replace(0..self.text().len_chars(), &output);
        self.set_selections(
            positions
                .into_iter()
                .map(|(a, b)| Selection {
                    anchor: self.at_line_column(a.0, a.1),
                    caret: self.at_line_column(b.0, b.1),
                })
                .collect(),
        );
    }
    pub fn ensure_final_newline(&mut self) {
        let len = self.text().len_chars();
        if len == 0 || matches!(self.text().char(len - 1), '\n' | '\r') {
            return;
        }
        let selections: Vec<_> = self.selections().collect();
        let eol = self.eol().text();
        self.replace(len..len, eol);
        self.set_selections(selections);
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
