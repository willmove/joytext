use super::{Language, MARKDOWN, Spans, State, lex_line};
use crate::document::{Document, line_body};
use ropey::Rope;
use std::{borrow::Cow, collections::BTreeMap};

/// Stores only the lines where the incoming lexer state changes.
#[derive(Default)]
pub struct SyntaxCache {
    source: Option<(u64, Rope, &'static Language)>,
    frontier: usize,
    states: BTreeMap<usize, State>,
}

impl SyntaxCache {
    pub fn update(&mut self, doc: &Document, language: &'static Language) {
        let stateful = language == &MARKDOWN
            || ["rs", "cpp", "js", "py", "toml"]
                .iter()
                .any(|ext| language.extensions.contains(ext));
        if !stateful {
            *self = Self::default();
            return;
        }

        let text = doc.text();
        if let Some((revision, previous, old_language)) = &self.source
            && *old_language == language
        {
            if *revision == doc.revision() {
                return;
            }
            let limit = previous.line_to_byte(self.frontier);
            let mut bytes = 0;
            for (old, new) in previous.chunks().zip(text.chunks()) {
                if bytes >= limit || !std::ptr::eq(old, new) && old != new {
                    break;
                }
                bytes += new.len();
            }
            self.frontier = self.frontier.min(text.byte_to_line(bytes));
            self.states.split_off(&(self.frontier + 1));
        } else {
            self.frontier = 0;
            self.states.clear();
        }
        self.source = Some((doc.revision(), text.clone(), language));
    }

    pub fn tokens(&mut self, index: usize, text: &str, language: &Language) -> Spans {
        let mut state = self.state_at(index.min(self.frontier));
        if let Some((_, source, _)) = &self.source {
            while self.frontier < index {
                let old = state;
                let line = Cow::from(line_body(source, self.frontier));
                lex_line(&line, language, &mut state, None);
                self.frontier += 1;
                if state != old {
                    self.states.insert(self.frontier, state);
                }
            }
        }
        let old = state;
        let mut spans = Vec::new();
        lex_line(text, language, &mut state, Some(&mut spans));
        if self.source.is_some() && index == self.frontier {
            self.frontier += 1;
            if state != old {
                self.states.insert(self.frontier, state);
            }
        }
        spans
    }

    fn state_at(&self, line: usize) -> State {
        self.states
            .range(..=line)
            .next_back()
            .map_or(State::default(), |(_, state)| *state)
    }
}
