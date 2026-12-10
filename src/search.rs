use crate::document::{Document, Eol};
use regex::{NoExpand, Regex, RegexBuilder};
use ropey::Rope;
use std::{fmt, ops::Range};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    pub pattern: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
}

#[derive(Debug)]
pub enum SearchError {
    EmptyQuery,
    InvalidRegex(regex::Error),
    Cancelled,
}

impl fmt::Display for SearchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyQuery => f.write_str("请输入查找内容"),
            Self::InvalidRegex(error) => write!(f, "正则表达式无效：{error}"),
            Self::Cancelled => f.write_str("查找已取消"),
        }
    }
}

impl std::error::Error for SearchError {}

impl Query {
    pub fn compile(&self) -> Result<Regex, SearchError> {
        if self.pattern.is_empty() {
            return Err(SearchError::EmptyQuery);
        }
        let mut pattern = if self.regex {
            self.pattern.clone()
        } else {
            regex::escape(&self.pattern)
        };
        if self.whole_word {
            pattern = format!(r"\b(?:{pattern})\b");
        }
        RegexBuilder::new(&pattern)
            .case_insensitive(!self.case_sensitive)
            .multi_line(true)
            .crlf(true)
            .build()
            .map_err(SearchError::InvalidRegex)
    }
}

pub struct Matches {
    regex: Regex,
    expand: bool,
    text: String,
    anchors: Vec<Range<usize>>,
    count: usize,
}

const STRIDE: usize = 64;

impl Matches {
    pub fn build(doc: &Document, query: &Query) -> Result<Self, SearchError> {
        Self::from_rope(doc.text(), query, || false)
    }
    pub fn from_rope(
        rope: &Rope,
        query: &Query,
        cancelled: impl Fn() -> bool,
    ) -> Result<Self, SearchError> {
        let regex = query.compile()?;
        let text = rope.to_string();
        let mut anchors = Vec::new();
        let mut count = 0usize;
        for found in regex.find_iter(&text) {
            if count.is_multiple_of(STRIDE) {
                if cancelled() {
                    return Err(SearchError::Cancelled);
                }
                anchors.push(found.range());
            }
            count += 1;
        }
        Ok(Self {
            regex,
            expand: query.regex,
            text,
            anchors,
            count,
        })
    }
    pub fn len(&self) -> usize {
        self.count
    }
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
    // Resume with full haystack context so anchors, word breaks and captures keep their meaning.
    fn following(&self, previous: &Range<usize>) -> Range<usize> {
        let mut found = self.regex.find_at(&self.text, previous.end).unwrap();
        if found.is_empty() && found.end() == previous.end {
            let step = self.text[previous.end..].chars().next().unwrap().len_utf8();
            found = self.regex.find_at(&self.text, previous.end + step).unwrap();
        }
        found.range()
    }
    fn range(&self, index: usize) -> Range<usize> {
        let mut range = self.anchors[index / STRIDE].clone();
        for _ in 0..index % STRIDE {
            range = self.following(&range);
        }
        range
    }
    fn partition(&self, before: impl Fn(&Range<usize>) -> bool) -> usize {
        let group = self.anchors.partition_point(&before);
        if group == 0 {
            return 0;
        }
        let start = (group - 1) * STRIDE;
        let mut range = self.anchors[group - 1].clone();
        let end = (start + STRIDE).min(self.count);
        for index in start + 1..end {
            range = self.following(&range);
            if !before(&range) {
                return index;
            }
        }
        end
    }
    pub fn locate(&self, doc: &Document, forward: bool, repeat: bool) -> Option<usize> {
        if self.is_empty() {
            return None;
        }
        let selected = doc.selection().range();
        let start = doc.text().char_to_byte(selected.start);
        let end = doc.text().char_to_byte(selected.end);
        if forward {
            let index =
                self.partition(|r| r.start < end || (repeat && start == end && *r == (start..end)));
            Some(index % self.len())
        } else {
            let index = self.partition(|r| {
                r.end < start || (r.end == start && !(repeat && start == end && r.is_empty()))
            });
            Some(index.checked_sub(1).unwrap_or(self.len() - 1))
        }
    }
    pub fn char_range(&self, doc: &Document, index: usize) -> Range<usize> {
        let r = self.range(index);
        doc.text().byte_to_char(r.start)..doc.text().byte_to_char(r.end)
    }
    pub fn exact(&self, doc: &Document) -> Option<usize> {
        let selected = doc.selection().range();
        let bytes = doc.text().char_to_byte(selected.start)..doc.text().char_to_byte(selected.end);
        let index = self.partition(|r| r.start < bytes.start);
        (index < self.count && self.range(index) == bytes).then_some(index)
    }
    pub fn replacement(&self, index: usize, replacement: &str) -> String {
        if !self.expand {
            return replacement.to_owned();
        }
        let mut expanded = String::new();
        if let Some(captures) = self.regex.captures_at(&self.text, self.range(index).start) {
            captures.expand(replacement, &mut expanded);
        }
        expanded
    }
    pub fn replaced_text(&self, eol: Eol, replacement: &str) -> Option<Rope> {
        if self.is_empty() {
            return None;
        }
        let replacement = eol.normalize(replacement);
        let text = if self.expand {
            self.regex.replace_all(&self.text, replacement.as_ref())
        } else {
            self.regex.replace_all(&self.text, NoExpand(&replacement))
        };
        (text != self.text).then(|| Rope::from_str(&text))
    }
    pub fn replace_all(&self, doc: &mut Document, replacement: &str) {
        if let Some(text) = self.replaced_text(doc.eol(), replacement) {
            doc.replace_buffer(text);
        }
    }
}
