use super::{Language, Spans, State, lex_line};
use crate::document::{Document, line_body};
use ropey::Rope;
use std::{borrow::Cow, collections::BTreeMap};

// Keep compact lexer transitions and periodic snapshots of the larger grammar state.
const GRAMMAR_CHECKPOINT_INTERVAL: usize = 32;

#[derive(Default)]
pub struct SyntaxCache {
    source: Option<(u64, Rope, &'static Language)>,
    checkpoints: BTreeMap<usize, State>,
    frontier: usize,
    cursor: (usize, State),
}

impl SyntaxCache {
    pub fn update(&mut self, doc: &Document, language: &'static Language) {
        if !language.is_stateful() {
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
            let unchanged = self.frontier.min(text.byte_to_line(bytes));
            self.checkpoints.split_off(&(unchanged + 1));
            if self.cursor.0 > unchanged {
                self.cursor = self.checkpoint_at(unchanged);
            }
            self.frontier = unchanged;
        } else {
            self.frontier = 0;
            self.cursor = (0, State::default());
            self.checkpoints.clear();
        }
        self.source = Some((doc.revision(), text.clone(), language));
    }

    pub fn tokens(&mut self, index: usize, text: &str, language: &Language) -> Spans {
        if self.source.is_none() {
            return super::tokens(text, language);
        }

        // For sequential viewport lines, keep using the live parser state.
        let known = index.min(self.frontier);
        let (checkpoint, state) = self.checkpoint_before(known);
        let grammar = state.is_some_and(|state| state.grammar.is_some());
        if self.cursor.0 > index
            || self.cursor.0 < checkpoint
            || (!grammar && self.cursor.0 < known)
        {
            let from = if grammar { checkpoint } else { known };
            self.cursor = (from, state.cloned().unwrap_or_default());
        }
        if self.cursor.0 < index {
            let source = self.source.as_ref().unwrap().1.clone();
            while self.cursor.0 < index {
                let line = Cow::from(line_body(&source, self.cursor.0));
                self.advance(&line, language, None);
            }
        }
        let mut spans = Vec::new();
        self.advance(text, language, Some(&mut spans));
        spans
    }

    fn advance(&mut self, text: &str, language: &Language, spans: Option<&mut Spans>) {
        let (index, state) = &mut self.cursor;
        let previous = (state.code, state.fence, state.grammar.is_some());
        lex_line(text, language, state, spans);
        *index += 1;
        if *index > self.frontier {
            if previous != (state.code, state.fence, state.grammar.is_some())
                || state.grammar.is_some() && index.is_multiple_of(GRAMMAR_CHECKPOINT_INTERVAL)
            {
                self.checkpoints.insert(*index, state.clone());
            }
            self.frontier = *index;
        }
    }

    fn checkpoint_before(&self, line: usize) -> (usize, Option<&State>) {
        self.checkpoints
            .range(..=line)
            .next_back()
            .map_or((0, None), |(&at, state)| (at, Some(state)))
    }

    fn checkpoint_at(&self, line: usize) -> (usize, State) {
        let (at, state) = self.checkpoint_before(line);
        (at, state.cloned().unwrap_or_default())
    }
}
