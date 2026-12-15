use cpui::TextDirection;
use joytext::syntax::Token;
use std::ops::Range;
use unicode_bidi::{BidiClass, bidi_class};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[derive(Clone, Copy, Default)]
pub struct Stop {
    pub byte: usize,
    pub scalar: usize,
    pub cell: usize,
}

// Simple ASCII rows use their byte index directly. Other rows keep one stop per grapheme.
pub struct Line {
    pub text: String,
    stops: Vec<Stop>,
    pub colors: Vec<(Range<usize>, Token)>,
    breaks: Vec<usize>,
    pub bidi: bool,
}

impl Line {
    pub fn new(
        text: String,
        colors: Vec<(Range<usize>, Token)>,
        tab_width: usize,
        wrap: usize,
    ) -> Self {
        let mut stops = Vec::new();
        if !text.is_ascii() || text.contains('\t') {
            let mut end = Stop::default();
            for g in text.graphemes(true) {
                stops.push(end);
                end.byte += g.len();
                end.scalar += g.chars().count();
                end.cell += if g == "\t" {
                    tab_width - end.cell % tab_width
                } else {
                    g.width().max(1)
                };
            }
            stops.push(end);
        }
        let bidi = !text.is_ascii()
            && text.chars().any(|c| {
                matches!(
                    bidi_class(c),
                    BidiClass::AL
                        | BidiClass::R
                        | BidiClass::AN
                        | BidiClass::RLE
                        | BidiClass::RLO
                        | BidiClass::RLI
                        | BidiClass::FSI
                        | BidiClass::LRO
                )
            });
        let mut line = Self {
            text,
            stops,
            colors,
            breaks: vec![0],
            bidi,
        };
        if wrap > 0 {
            let last = line.count();
            let mut start = 0;
            while line.stop(last).cell - line.stop(start).cell > wrap {
                start = line.at_cell(line.stop(start).cell + wrap).max(start + 1);
                if start == last {
                    break;
                }
                line.breaks.push(start);
            }
        }
        line
    }
    pub fn count(&self) -> usize {
        if self.stops.is_empty() {
            self.text.len()
        } else {
            self.stops.len() - 1
        }
    }
    pub fn stop(&self, index: usize) -> Stop {
        if self.stops.is_empty() {
            Stop {
                byte: index,
                scalar: index,
                cell: index,
            }
        } else {
            self.stops[index]
        }
    }
    pub fn at_cell(&self, cell: usize) -> usize {
        if self.stops.is_empty() {
            cell.min(self.count())
        } else {
            self.stops.partition_point(|s| s.cell <= cell) - 1
        }
    }
    pub fn at_byte(&self, byte: usize) -> usize {
        if self.stops.is_empty() {
            byte.min(self.count())
        } else {
            self.stops.partition_point(|s| s.byte <= byte) - 1
        }
    }
    pub fn at_scalar(&self, scalar: usize) -> usize {
        if self.stops.is_empty() {
            scalar.min(self.count())
        } else {
            self.stops.partition_point(|s| s.scalar <= scalar) - 1
        }
    }
    pub fn parts(&self) -> usize {
        self.breaks.len()
    }
    pub fn part_at(&self, index: usize) -> usize {
        self.breaks.partition_point(|&s| s <= index) - 1
    }
    pub fn segment(&self, part: usize) -> Range<usize> {
        self.breaks[part]..self.breaks.get(part + 1).copied().unwrap_or(self.count())
    }
    pub fn nearest(&self, part: usize, cell: f32) -> usize {
        let r = self.segment(part);
        let cell = cell.max(0.0) + self.stop(r.start).cell as f32;
        let lower = self.at_cell(cell as usize).clamp(r.start, r.end);
        if lower < r.end
            && cell - self.stop(lower).cell as f32
                >= (self.stop(lower + 1).cell - self.stop(lower).cell) as f32 / 2.0
        {
            lower + 1
        } else {
            lower
        }
    }
}

pub(super) struct BidiRow<'a> {
    line: &'a Line,
    segment: Range<usize>,
    pub text: std::borrow::Cow<'a, str>,
    expanded: Vec<usize>,
}

impl<'a> BidiRow<'a> {
    #[cfg(test)]
    pub(super) fn new(line: &'a Line, part: usize) -> Option<Self> {
        Self::shaped(line, part, false)
    }

    pub(super) fn shaped(line: &'a Line, part: usize, force_shaped: bool) -> Option<Self> {
        if !line.bidi && !force_shaped {
            return None;
        }
        let segment = line.segment(part);
        let raw = &line.text[line.stop(segment.start).byte..line.stop(segment.end).byte];
        let mut expanded = Vec::new();
        let text = if raw.contains('\t') {
            let mut text = String::with_capacity(raw.len());
            for index in segment.clone() {
                let start = line.stop(index);
                let end = line.stop(index + 1);
                expanded.push(text.len());
                let g = &line.text[start.byte..end.byte];
                if g == "\t" {
                    text.extend(std::iter::repeat_n(' ', end.cell - start.cell));
                } else {
                    text.push_str(g);
                }
            }
            expanded.push(text.len());
            text.into()
        } else {
            raw.into()
        };
        Some(Self {
            line,
            segment,
            text,
            expanded,
        })
    }

    pub(super) fn direction(&self) -> TextDirection {
        TextDirection::of(&self.text)
    }

    pub(super) fn byte_at(&self, index: usize) -> usize {
        if self.expanded.is_empty() {
            self.line.stop(index).byte - self.line.stop(self.segment.start).byte
        } else {
            self.expanded[index - self.segment.start]
        }
    }

    pub(super) fn text_byte_for_source(&self, source_byte: usize) -> usize {
        let start = self.line.stop(self.segment.start).byte;
        let end = self.line.stop(self.segment.end).byte;
        let clamped = source_byte.clamp(start, end);
        if self.expanded.is_empty() {
            clamped - start
        } else {
            let index = self
                .line
                .at_byte(clamped)
                .clamp(self.segment.start, self.segment.end);
            self.byte_at(index)
        }
    }

    pub(super) fn index_at(&self, byte: usize) -> usize {
        if self.expanded.is_empty() {
            self.line
                .at_byte(self.line.stop(self.segment.start).byte + byte)
        } else {
            let index = self.expanded.partition_point(|&at| at <= byte) - 1;
            let nearer_end = self
                .expanded
                .get(index + 1)
                .is_some_and(|&end| byte - self.expanded[index] >= end - byte);
            self.segment.start + index + usize::from(nearer_end)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cpui::{Font, FontSystem};

    #[test]
    fn mixed_direction_rows_share_shaping_with_hit_testing_and_selection() {
        let fonts = FontSystem::new(&crate::desktop::settings::start_fonts()).unwrap();
        let font = Font::mono(15.0);
        let text = "abc\tשלום العربية e\u{301} 中👩‍🚀 xyz";
        let line = Line::new(text.into(), vec![], 8, 0);
        let row = BidiRow::new(&line, 0).unwrap();
        let dir = row.direction();
        assert_eq!(dir, TextDirection::Ltr);
        assert!(row.text.starts_with("abc     "));
        let hebrew = row.text.find("שלום").unwrap();
        let inside = hebrew + "של".len();
        let following = inside + "ו".len();
        let caret = fonts.caret_x(font, &row.text, dir, inside);
        assert!(caret > fonts.caret_x(font, &row.text, dir, following));
        let hit = fonts.index_at(font, &row.text, dir, caret);
        let index = row.index_at(hit);
        assert_eq!(row.byte_at(index), inside);
        assert_eq!(
            &line.text[line.stop(index).byte..line.stop(index + 1).byte],
            "ו"
        );
        let mut spans = Vec::new();
        fonts.selection_spans(font, &row.text, dir, 1..inside, |a, b| spans.push(a..b));
        assert!(spans.len() > 1);
        assert!(spans.windows(2).all(|w| w[0].end <= w[1].start));
        assert_eq!(row.index_at(7), 4); // The right side of a tab lands after the tab.
    }
}
