use joytext::syntax::{self, Language, Token};
use std::ops::Range;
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
}

impl Line {
    pub fn new(text: String, language: &Language, tab_width: usize, wrap: usize) -> Self {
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
        let colors = syntax::tokens(&text, language);
        let mut line = Self {
            text,
            stops,
            colors,
            breaks: vec![0],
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
