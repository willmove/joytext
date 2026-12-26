use super::{
    clipboard,
    commands::Command,
    line::{BidiRow, Line},
    settings::Settings,
};
use cpui::{
    Color, CursorIcon, Font, FontSystem, Key, Painter, Rect, Response, Shortcut, Sizing,
    TextDirection, Theme, Ui, accesskit::Role,
};
use joytext::{
    document::{Document, Selection},
    syntax::{Language, SyntaxCache, Token},
};
use std::{collections::BTreeMap, ops::Range};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Row {
    line: usize,
    part: usize,
}

#[derive(Clone, Copy, Default)]
struct VisibleRow {
    row: Row,
    y: f32,
    extra_after: f32,
}

#[derive(Clone, Copy, Default)]
struct Geometry {
    width: f32,
    height: f32,
    gutter: f32,
    cell: f32,
    line_h: f32,
    paragraph_gap: f32,
    text_y: f32,
    caret_y: f32,
    caret_h: f32,
    proportional: bool,
    cols: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    Text,
    Gutter,
    Scroll(f32),
    Horizontal(f32),
}

#[derive(Default)]
pub struct View {
    top: Row,
    left: usize,
    goal_cells: Vec<f32>,
    pub reveal: bool,
    pub visual_col: usize,
    geometry: Geometry,
    cache_key: Option<(u64, usize, usize, &'static str)>,
    lines: BTreeMap<usize, Line>,
    syntax: SyntaxCache,
    font: Option<(FontSystem, Font)>,
    visible: Vec<VisibleRow>,
    drag: Option<Drag>,
    wheel: f32,
    wheel_x: f32,
    thumb: (f32, f32),
    thumb_x: (f32, f32),
    max_cells: usize,
}

const MARGIN: f32 = 6.0;
const BAR: f32 = 10.0;
const EXTRA_KEYS: &[Key] = &[Key::PageUp, Key::PageDown, Key::Tab, Key::Escape];

impl View {
    pub(super) fn top_line(&self) -> usize {
        self.top.line
    }

    pub(super) fn set_top_line(&mut self, line: usize, total_lines: usize) {
        self.top = Row {
            line: line.min(total_lines.saturating_sub(1)),
            part: 0,
        };
        self.reveal = false;
    }

    #[cfg(test)]
    pub(super) fn line_height(&self) -> f32 {
        self.geometry.line_h
    }

    #[cfg(test)]
    pub(super) fn visible_row_y(&self, index: usize) -> Option<f32> {
        self.visible.get(index).map(|entry| entry.y)
    }

    #[cfg(test)]
    pub(super) fn is_proportional(&self) -> bool {
        self.geometry.proportional
    }

    fn prepare(
        &mut self,
        p: &Painter<'_>,
        doc: &Document,
        prefs: &Settings,
        language: &'static Language,
    ) {
        let (width, height) = p.size();
        let (fonts, font) = self.font.as_ref().unwrap().clone();
        let size = font.size;
        let metrics = fonts.metrics(font);
        let cell = fonts.measure(font, "0").max(1.0);
        let proportional = (fonts.measure(font, "i") - fonts.measure(font, "W")).abs() > 0.5;
        let glyph_h = (metrics.ascent + metrics.descent).max(size);
        let line_h = (size * prefs.line_height).ceil().max(glyph_h.ceil());
        let paragraph_gap = f32::from(prefs.paragraph_spacing);
        let text_y = ((line_h - glyph_h) * 0.5).max(0.0).floor();
        let caret_h = (glyph_h + 2.0).ceil().min(line_h).max(1.0);
        let caret_y = ((line_h - caret_h) * 0.5).max(0.0).floor();
        let digits = doc.text().len_lines().ilog10() + 1;
        let gutter = if prefs.numbers {
            22.0 + digits.max(2) as f32 * cell
        } else {
            9.0
        };
        let cols = (((width - gutter - BAR - 5.0) / cell).floor() as usize).max(2);
        let step_h = (line_h + if prefs.wrap { 0.0 } else { paragraph_gap }).max(1.0);
        let rows = (((height - MARGIN - BAR) / step_h).floor() as usize).max(1);
        let prev_cell = self.geometry.cell;
        let prev_proportional = self.geometry.proportional;
        self.geometry = Geometry {
            width,
            height,
            gutter,
            cell,
            line_h,
            paragraph_gap,
            text_y,
            caret_y,
            caret_h,
            proportional,
            cols,
        };
        if (prev_cell - cell).abs() > 0.01 || prev_proportional != proportional {
            self.max_cells = 0;
        }
        let wrap = if prefs.wrap { cols } else { 0 };
        self.refresh_layout(doc, language, prefs.tab_width, wrap);
        if self.lines.len() > (rows * 4).max(160) {
            self.lines.clear();
        }
        self.top.line = self.top.line.min(doc.text().len_lines() - 1);
        self.top.part = self
            .top
            .part
            .min(self.line(doc, self.top.line, language).parts() - 1);
    }
    fn extra_after(&mut self, doc: &Document, row: Row, language: &Language) -> f32 {
        if self.geometry.paragraph_gap <= 0.0 {
            return 0.0;
        }
        if row.part + 1 >= self.line(doc, row.line, language).parts() {
            self.geometry.paragraph_gap
        } else {
            0.0
        }
    }
    fn refresh_layout(
        &mut self,
        doc: &Document,
        language: &'static Language,
        tab: usize,
        wrap: usize,
    ) {
        let key = (doc.revision(), tab, wrap, language.name);
        if Some(key) != self.cache_key {
            self.cache_key = Some(key);
            self.syntax.update(doc, language);
            self.lines.clear();
            self.max_cells = 0;
        }
    }
    fn line(&mut self, doc: &Document, index: usize, language: &Language) -> &Line {
        let (_, tab, wrap, _) = self.cache_key.unwrap();
        self.lines.entry(index).or_insert_with(|| {
            let text = doc.line_body(index).to_string();
            let colors = self.syntax.tokens(index, &text, language);
            Line::new(text, colors, tab, wrap)
        })
    }
    fn step(&mut self, doc: &Document, pos: Row, delta: isize, language: &Language) -> Row {
        let last = doc.text().len_lines() - 1;
        if self.cache_key.unwrap().2 == 0 {
            return Row {
                line: pos.line.saturating_add_signed(delta).min(last),
                part: 0,
            };
        }
        let mut pos = pos;
        let mut distance = delta.unsigned_abs();
        while distance > 0 {
            if delta < 0 {
                let n = distance.min(pos.part);
                pos.part -= n;
                distance -= n;
                if distance == 0 || pos.line == 0 {
                    break;
                }
                pos.line -= 1;
                pos.part = self.line(doc, pos.line, language).parts() - 1;
            } else {
                let end = self.line(doc, pos.line, language).parts() - 1;
                let n = distance.min(end - pos.part);
                pos.part += n;
                distance -= n;
                if distance == 0 || pos.line == last {
                    break;
                }
                pos.line += 1;
                pos.part = 0;
            }
            distance -= 1;
        }
        pos
    }
    fn caret_pos(&mut self, doc: &Document, language: &Language, at: usize) -> (Row, f32) {
        let (line, scalar) = doc.line_column(at);
        let (fonts, font) = self.font.as_ref().unwrap().clone();
        let cell = self.geometry.cell;
        let proportional = self.geometry.proportional;
        let layout = self.line(doc, line, language);
        let i = layout.at_scalar(scalar);
        let part = layout.part_at(i);
        let x = if let Some(bidi) = BidiRow::shaped(layout, part, proportional) {
            fonts.caret_x(font, &bidi.text, bidi.direction(), bidi.byte_at(i)) / cell
        } else {
            (layout.stop(i).cell - layout.stop(layout.segment(part).start).cell) as f32
        };
        (Row { line, part }, x)
    }
    fn hit_test(&mut self, doc: &Document, language: &Language, row: Row, cell: f32) -> usize {
        let (fonts, font) = self.font.as_ref().unwrap().clone();
        let pixels = cell * self.geometry.cell;
        let proportional = self.geometry.proportional;
        let layout = self.line(doc, row.line, language);
        let index = if let Some(bidi) = BidiRow::shaped(layout, row.part, proportional) {
            let byte = fonts.index_at(font, &bidi.text, bidi.direction(), pixels);
            bidi.index_at(byte)
        } else {
            layout.nearest(row.part, cell)
        };
        doc.at_line_column(row.line, layout.stop(index).scalar)
    }
    fn row_at_y(
        &mut self,
        doc: &Document,
        lang: &Language,
        y: f32,
        allow_edge_scroll: bool,
    ) -> Row {
        if self.visible.is_empty() {
            return self.top;
        }
        if y < MARGIN {
            return if allow_edge_scroll {
                self.step(doc, self.top, -1, lang)
            } else {
                self.visible[0].row
            };
        }
        for entry in &self.visible {
            if y < entry.y + self.geometry.line_h + entry.extra_after {
                return entry.row;
            }
        }
        let last = self.visible.last().unwrap().row;
        if allow_edge_scroll {
            self.step(doc, last, 1, lang)
        } else {
            last
        }
    }
    fn page_rows(&self) -> isize {
        let area_h = self.geometry.height - BAR;
        let full = self
            .visible
            .iter()
            .filter(|entry| entry.y + self.geometry.line_h <= area_h)
            .count();
        full.max(1) as isize
    }
    fn build_rows(&mut self, doc: &Document, language: &Language) {
        let g = self.geometry;
        let area_h = (g.height - BAR).max(MARGIN + g.line_h);
        let (line, scalar) = doc.line_column(doc.selection().caret);
        let layout = self.line(doc, line, language);
        self.visual_col = layout.stop(layout.at_scalar(scalar)).cell;
        let caret = doc.selection().caret;
        let (caret, x) = self.caret_pos(doc, language, caret);
        let x = x.floor().max(0.0) as usize;
        if self.reveal {
            if caret < self.top {
                self.top = caret;
            } else {
                let mut probe = self.top;
                let mut y = MARGIN;
                let mut in_view = false;
                while y + g.line_h <= area_h {
                    if probe == caret {
                        in_view = true;
                        break;
                    }
                    y += g.line_h + self.extra_after(doc, probe, language);
                    let next = self.step(doc, probe, 1, language);
                    if next == probe {
                        break;
                    }
                    probe = next;
                }
                if !in_view {
                    let mut top = caret;
                    let mut used = g.line_h;
                    loop {
                        let prev = self.step(doc, top, -1, language);
                        if prev == top {
                            break;
                        }
                        let add = g.line_h + self.extra_after(doc, prev, language);
                        if MARGIN + used + add > area_h {
                            break;
                        }
                        used += add;
                        top = prev;
                    }
                    self.top = top;
                }
            }
            if x < self.left {
                self.left = x;
            } else if x >= self.left + g.cols {
                self.left = x + 1 - g.cols;
            }
            self.reveal = false;
        }
        if self.cache_key.unwrap().2 > 0 {
            self.left = 0;
        }
        self.visible.clear();
        let mut row = self.top;
        let mut y = MARGIN;
        while y < area_h {
            let layout = self.line(doc, row.line, language);
            let mut width = layout.stop(layout.count()).cell;
            let extra_after = if g.paragraph_gap > 0.0 && row.part + 1 >= layout.parts() {
                g.paragraph_gap
            } else {
                0.0
            };
            if (layout.bidi || g.proportional) && self.cache_key.unwrap().2 == 0 {
                let (fonts, font) = self.font.as_ref().unwrap();
                let shaped = BidiRow::shaped(&self.lines[&row.line], 0, g.proportional).unwrap();
                width = (fonts.measure(*font, &shaped.text) / g.cell).ceil() as usize;
            }
            self.max_cells = self.max_cells.max(width);
            self.visible.push(VisibleRow {
                row,
                y,
                extra_after,
            });
            y += g.line_h + extra_after;
            let next = self.step(doc, row, 1, language);
            if next == row {
                break;
            }
            row = next;
        }
    }
    fn draw(
        &mut self,
        p: &mut Painter<'_>,
        doc: &Document,
        prefs: &Settings,
        language: &'static Language,
    ) {
        if p.size().0 < 1.0 || p.size().1 < 1.0 {
            return;
        }
        self.prepare(p, doc, prefs, language);
        self.build_rows(doc, language);
        let g = self.geometry;
        let theme = *p.theme();
        let (fonts, font) = self.font.as_ref().unwrap().clone();
        p.opaque();
        p.rect(Rect::new(0.0, 0.0, g.width, g.height), theme.background);
        let (caret_row, _) = self.caret_pos(doc, language, doc.selection().caret);
        let mut by_row = BTreeMap::<Row, Vec<(f32, bool)>>::new();
        let last_line = self
            .visible
            .last()
            .map_or(self.top.line, |entry| entry.row.line);
        for (i, selection) in doc.selections().enumerate() {
            let line = doc.line_column(selection.caret).0;
            if line < self.top.line || line > last_line {
                continue;
            }
            let (row, cell) = self.caret_pos(doc, language, selection.caret);
            by_row.entry(row).or_default().push((cell, i == 0));
        }
        let mut selections: Vec<_> = doc
            .selections()
            .map(Selection::range)
            .filter(|range| !range.is_empty())
            .collect();
        selections.sort_unstable_by_key(|range| range.start);
        let area_h = g.height - BAR;
        for &entry in &self.visible {
            let row = entry.row;
            let y = entry.y;
            if y >= area_h {
                break;
            }
            let layout = &self.lines[&row.line];
            let segment = layout.segment(row.part);
            let origin = layout.stop(segment.start).cell + self.left;
            let x = |cell: usize| g.gutter + (cell as f32 - origin as f32) * g.cell;
            if row == caret_row {
                p.rect(Rect::new(0.0, y, g.width - BAR, g.line_h), theme.muted);
            }
            let base = doc.text().line_to_char(row.line);
            let first = base + layout.stop(segment.start).scalar;
            let last = base + layout.stop(segment.end).scalar;
            let bidi = BidiRow::shaped(layout, row.part, g.proportional);
            let bidi_x = g.gutter - self.left as f32 * g.cell;
            let mut highlight = |left: f32, right: f32| {
                let left = left.max(g.gutter);
                let right = right.min(g.width - BAR);
                if right > left {
                    p.rect(
                        Rect::new(left, y, right - left, g.line_h),
                        theme.accent.alpha(0.27),
                    );
                }
            };
            let first_selection = selections.partition_point(|r| r.end <= first);
            for selected in selections[first_selection..]
                .iter()
                .take_while(|r| r.start <= last)
            {
                let a = layout
                    .at_scalar(selected.start.saturating_sub(base))
                    .clamp(segment.start, segment.end);
                let b = layout
                    .at_scalar(selected.end.saturating_sub(base))
                    .clamp(segment.start, segment.end);
                let includes_eol = selected.end > last && segment.end == layout.count();
                if let Some(bidi) = &bidi {
                    fonts.selection_spans(
                        font,
                        &bidi.text,
                        bidi.direction(),
                        bidi.byte_at(a)..bidi.byte_at(b),
                        |left, right| highlight(bidi_x + left, bidi_x + right),
                    );
                    if includes_eol {
                        let end = bidi_x
                            + fonts.caret_x(font, &bidi.text, bidi.direction(), bidi.text.len());
                        if bidi.direction().is_rtl() {
                            highlight(end - g.cell, end);
                        } else {
                            highlight(end, end + g.cell);
                        }
                    }
                } else {
                    let right = x(layout.stop(b).cell) + if includes_eol { g.cell } else { 0.0 };
                    highlight(x(layout.stop(a).cell), right);
                }
            }
            if let Some(bidi) = &bidi {
                if layout.bidi {
                    let bytes = layout.stop(segment.start).byte..layout.stop(segment.end).byte;
                    let token = layout
                        .colors
                        .iter()
                        .find(|(range, _)| range.start <= bytes.start && range.end >= bytes.end)
                        .map(|(_, token)| *token);
                    p.text(
                        font,
                        (bidi_x, y + g.text_y),
                        &bidi.text,
                        token_color(&theme, token),
                    );
                } else {
                    paint_shaped_text(p, &fonts, layout, bidi, font, bidi_x, y + g.text_y);
                }
                if self.left > 0 {
                    // The painter clips to the canvas, so keep scrolled text out of the gutter.
                    let fill = if row == caret_row {
                        theme.muted
                    } else {
                        theme.background
                    };
                    p.rect(Rect::new(0.0, y, g.gutter, g.line_h), fill);
                }
            } else {
                paint_text(p, layout, segment, origin, g, font, y + g.text_y);
            }
            if prefs.numbers && row.part == 0 {
                let digits = (row.line + 1).to_string();
                let color = if row.line == caret_row.line {
                    theme.foreground
                } else {
                    theme.muted_foreground
                };
                p.text(
                    font,
                    (g.gutter - 14.0 - digits.len() as f32 * g.cell, y + g.text_y),
                    digits,
                    color,
                );
            }
            if let Some(carets) = by_row.get(&row).filter(|_| p.response().focused()) {
                for &(caret_cell, primary) in carets {
                    let cx = g.gutter + (caret_cell - self.left as f32) * g.cell;
                    if cx < g.gutter || cx > g.width - BAR {
                        continue;
                    }
                    p.rect(Rect::new(cx, y + g.caret_y, 1.6, g.caret_h), theme.accent);
                    if primary && let Some(ime) = p.ime() {
                        let composed = ime.preedit().to_owned();
                        let offset = ime
                            .preedit_cursor()
                            .map_or(composed.len(), |r| r.end)
                            .min(composed.len());
                        let candidate_x =
                            cx + p.measure(font, &composed[..composed.floor_char_boundary(offset)]);
                        if !composed.is_empty() {
                            let w = p.measure(font, &composed);
                            p.rect(Rect::new(cx, y, w, g.line_h), theme.surface);
                            p.text(font, (cx, y + g.text_y), composed, theme.foreground);
                            p.line(
                                (cx, y + g.line_h - 2.0),
                                (cx + w, y + g.line_h - 2.0),
                                1.0,
                                theme.accent,
                            );
                        }
                        p.ime_caret(Rect::new(candidate_x, y, 1.0, g.line_h));
                    }
                }
            }
        }
        if prefs.numbers {
            p.line(
                (g.gutter - 8.0, 0.0),
                (g.gutter - 8.0, g.height),
                1.0,
                theme.border,
            );
        }
        let top = self.fraction(doc, self.top);
        let bottom = self.visible.last().map_or(self.top, |entry| entry.row);
        let coverage = ((self.fraction(doc, bottom) - top)
            + 1.0 / (doc.text().len_lines() * self.lines[&bottom.line].parts()) as f32)
            .clamp(0.0, 1.0);
        let h = (area_h * coverage).clamp(16.0_f32.min(area_h.max(0.0)), area_h.max(0.0));
        self.thumb = ((area_h - h) * top, h);
        p.rect(
            Rect::new(g.width - BAR, 0.0, BAR, g.height),
            theme.background,
        );
        if h < area_h || self.top != Row::default() {
            p.rounded(
                Rect::new(g.width - BAR + 2.0, self.thumb.0, BAR - 4.0, h),
                3.0,
                theme.border_strong,
            );
        }
        let track = (g.width - g.gutter - BAR).max(1.0);
        let full = self.max_cells.max(self.left + g.cols);
        let w = (track * g.cols as f32 / full as f32).max(16.0).min(track);
        self.thumb_x = (
            g.gutter + (track - w) * self.left as f32 / full.saturating_sub(g.cols).max(1) as f32,
            w,
        );
        p.rect(Rect::new(0.0, area_h, g.width, BAR), theme.background);
        if !prefs.wrap && full > g.cols {
            p.rounded(
                Rect::new(self.thumb_x.0, area_h + 2.0, w, BAR - 4.0),
                3.0,
                theme.border_strong,
            );
        }
    }
    fn fraction(&self, doc: &Document, pos: Row) -> f32 {
        (pos.line as f32 + pos.part as f32 / self.lines[&pos.line].parts() as f32)
            / doc.text().len_lines() as f32
    }
    fn vertical(&mut self, doc: &mut Document, language: &Language, delta: isize, extend: bool) {
        let mut goals = std::mem::take(&mut self.goal_cells);
        let mut i = 0;
        doc.map_selections(|doc, s| {
            let (row, cell) = self.caret_pos(doc, language, s.caret);
            if i == goals.len() {
                goals.push(cell);
            }
            let next = self.step(doc, row, delta, language);
            let at = self.hit_test(doc, language, next, goals[i]);
            i += 1;
            Selection {
                anchor: if extend { s.anchor } else { at },
                caret: at,
            }
        });
        if doc.selections().count() == i {
            self.goal_cells = goals;
        }
    }

    pub fn add_caret(&mut self, doc: &mut Document, language: &'static Language, delta: isize) {
        if self.cache_key.is_none() {
            return;
        }
        let (_, tab, wrap, _) = self.cache_key.unwrap();
        self.refresh_layout(doc, language, tab, wrap);
        let edge = doc.selections().map(|s| {
            let range = s.range();
            if delta < 0 { range.start } else { range.end }
        });
        let edge = if delta < 0 {
            edge.min().unwrap()
        } else {
            edge.max().unwrap()
        };
        let (mut row, cell) = self.caret_pos(doc, language, edge);
        loop {
            let next = self.step(doc, row, delta, language);
            if next == row {
                break;
            }
            row = next;
            let at = self.hit_test(doc, language, row, cell);
            if doc.selections().all(|s| {
                let range = s.range();
                at < range.start || at > range.end
            }) {
                doc.toggle_caret(at);
                self.goal_cells.clear();
                self.reveal = true;
                break;
            }
        }
    }
    fn pointer(
        &mut self,
        ui: &Ui<'_>,
        response: &Response,
        doc: &mut Document,
        lang: &Language,
    ) -> bool {
        let input = ui.input();
        let g = self.geometry;
        let Some((px, py)) = ui.pointer() else {
            if !input.down {
                self.drag = None;
            }
            return false;
        };
        let (x, y) = (px - response.rect().x, py - response.rect().y);
        if input.pressed && response.hovered() {
            self.drag = Some(if x >= g.width - BAR {
                Drag::Scroll(if y >= self.thumb.0 && y <= self.thumb.0 + self.thumb.1 {
                    y - self.thumb.0
                } else {
                    self.thumb.1 * 0.5
                })
            } else if y >= g.height - BAR && self.cache_key.unwrap().2 == 0 {
                Drag::Horizontal(
                    if x >= self.thumb_x.0 && x <= self.thumb_x.0 + self.thumb_x.1 {
                        x - self.thumb_x.0
                    } else {
                        self.thumb_x.1 * 0.5
                    },
                )
            } else if x < g.gutter - 6.0 {
                Drag::Gutter
            } else {
                Drag::Text
            });
            if self.drag == Some(Drag::Text) && input.command {
                let row = self.row_at_y(doc, lang, y, false);
                let at = self.hit_test(doc, lang, row, (x - g.gutter) / g.cell + self.left as f32);
                doc.toggle_caret(at);
                self.drag = None;
                self.goal_cells.clear();
                return true;
            }
        }
        if let Some(drag) = self.drag
            && (input.down || input.pressed)
        {
            match drag {
                Drag::Scroll(grab) => {
                    let fraction =
                        ((y - grab) / (g.height - BAR - self.thumb.1).max(1.0)).clamp(0.0, 1.0);
                    let approximate = (fraction * doc.text().len_lines() as f32)
                        .min(doc.text().len_lines() as f32 - 0.00001);
                    let line = (approximate as usize).min(doc.text().len_lines() - 1);
                    let parts = self.line(doc, line, lang).parts();
                    self.top = Row {
                        line,
                        part: ((approximate.fract() * parts as f32) as usize).min(parts - 1),
                    };
                }
                Drag::Horizontal(grab) => {
                    let fraction = ((x - g.gutter - grab)
                        / (g.width - g.gutter - BAR - self.thumb_x.1).max(1.0))
                    .clamp(0.0, 1.0);
                    self.left =
                        (fraction * self.max_cells.saturating_sub(g.cols) as f32).round() as usize;
                }
                Drag::Text | Drag::Gutter => {
                    let row = self.row_at_y(doc, lang, y, !input.pressed);
                    let at =
                        self.hit_test(doc, lang, row, (x - g.gutter) / g.cell + self.left as f32);
                    if drag == Drag::Gutter {
                        let a = doc.text().line_to_char(row.line);
                        let b = a + doc.text().line(row.line).len_chars();
                        if input.pressed {
                            doc.select(a, b);
                        } else {
                            doc.move_to(if a < doc.selection().anchor { a } else { b }, true);
                        }
                    } else {
                        doc.move_to(at, input.shift || !input.pressed);
                    }
                    self.goal_cells.clear();
                    self.reveal = true;
                }
            }
            return true;
        }
        if !input.down {
            self.drag = None;
        }
        if response.double_clicked() && y < g.height - BAR && x >= g.gutter {
            let pos = doc.selection().caret;
            let end = doc.word_edge(pos, true);
            doc.select(doc.word_edge(end, false), end);
            return true;
        }
        if response.hovered() && (input.scroll != 0.0 || input.scroll_x != 0.0) {
            let (dx, dy) = if input.shift {
                (input.scroll + input.scroll_x, 0.0)
            } else {
                (input.scroll_x, input.scroll)
            };
            let step_h = (g.line_h
                + if self.cache_key.unwrap().2 == 0 {
                    g.paragraph_gap
                } else {
                    0.0
                })
            .max(1.0);
            self.wheel += dy / step_h;
            self.wheel_x += dx / g.cell;
            self.top = self.step(doc, self.top, self.wheel.trunc() as isize, lang);
            self.left = self
                .left
                .saturating_add_signed(self.wheel_x.trunc() as isize)
                .min(self.max_cells.saturating_sub(g.cols));
            self.wheel = self.wheel.fract();
            self.wheel_x = self.wheel_x.fract();
            return true;
        }
        false
    }
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut Ui<'_>,
        doc: &mut Document,
        prefs: &Settings,
        loaded_custom_font: Option<&str>,
        language: &'static Language,
        focus: bool,
        editor_label: &str,
    ) -> Response {
        self.font = Some((
            ui.font_system().clone(),
            prefs.editor_font(loaded_custom_font),
        ));
        let editor = ui
            .canvas(Sizing::FILL, Sizing::FILL)
            .ime()
            .keys(EXTRA_KEYS)
            .aria_role(Role::MultilineTextInput)
            .aria_label(editor_label)
            .paint(|p| self.draw(p, doc, prefs, language));
        if focus {
            ui.focus(&editor);
        }
        if self.cache_key.is_none() {
            return editor;
        }
        if editor.hovered() {
            ui.set_cursor(CursorIcon::Text);
        }
        let mut changed = self.pointer(ui, &editor, doc, language);
        if let Some(ime) = ui.ime_on(&editor)
            && let Some(text) = clipboard::editor_input(ui, ime.text())
        {
            doc.insert(&text);
            self.goal_cells.clear();
            self.reveal = true;
            changed = true;
        }
        let extend = ui.input().shift;
        for key in ui.input().keys.clone() {
            if !ui.key_pressed_on(&editor, key) {
                continue;
            }
            let (_, tab, wrap, _) = self.cache_key.unwrap();
            self.refresh_layout(doc, language, tab, wrap);
            if matches!(key, Key::Up | Key::Down)
                && let Some(cmd) =
                    [Command::CaretAbove, Command::CaretBelow]
                        .into_iter()
                        .find(|&cmd| {
                            ui.keymap()
                                .keys(cmd)
                                .any(|s| ui.input().shortcuts.contains(&s))
                        })
            {
                ui.take_key(key);
                ui.trigger(cmd);
                continue;
            }
            if key == Key::Tab {
                let cycle = [Command::NextTab, Command::PreviousTab]
                    .into_iter()
                    .find(|cmd| {
                        ui.keymap()
                            .keys(*cmd)
                            .any(|s| ui.input().shortcuts.contains(&s))
                    });
                ui.take_key(Key::Tab);
                if let Some(cmd) = cycle {
                    ui.trigger(cmd);
                    continue;
                }
            }
            let vertical = matches!(key, Key::Up | Key::Down | Key::PageUp | Key::PageDown);
            if cfg!(target_os = "macos") && matches!(key, Key::Up | Key::Down) {
                // The modifier may already be released when this frame handles the key.
                let shortcut = Shortcut::command(key);
                let shortcuts = &ui.input().shortcuts;
                let select = shortcuts.contains(&shortcut.shift());
                if select || shortcuts.contains(&shortcut) {
                    let edge = if key == Key::Up {
                        0
                    } else {
                        doc.text().len_chars()
                    };
                    doc.move_to(edge, select);
                    self.goal_cells.clear();
                    self.reveal = true;
                    changed = true;
                    continue;
                }
            }
            match key {
                Key::Left | Key::Right | Key::WordLeft | Key::WordRight => {
                    let forward = matches!(key, Key::Right | Key::WordRight);
                    doc.map_selections(|doc, s| {
                        let range = s.range();
                        let at = if !extend && !range.is_empty() {
                            if forward { range.end } else { range.start }
                        } else if matches!(key, Key::WordLeft | Key::WordRight) {
                            doc.word_edge(s.caret, forward)
                        } else {
                            doc.boundary(s.caret, forward)
                        };
                        Selection {
                            anchor: if extend { s.anchor } else { at },
                            caret: at,
                        }
                    });
                }
                Key::Up => self.vertical(doc, language, -1, extend),
                Key::Down => self.vertical(doc, language, 1, extend),
                Key::PageUp => self.vertical(doc, language, -self.page_rows(), extend),
                Key::PageDown => self.vertical(doc, language, self.page_rows(), extend),
                Key::Home | Key::End => doc.map_selections(|doc, s| {
                    let start = key == Key::Home;
                    let at = if !cfg!(target_os = "macos") && ui.input().command {
                        if start { 0 } else { doc.text().len_chars() }
                    } else {
                        doc.at_line_column(
                            doc.line_column(s.caret).0,
                            if start { 0 } else { usize::MAX },
                        )
                    };
                    Selection {
                        anchor: if extend { s.anchor } else { at },
                        caret: at,
                    }
                }),
                Key::Escape if doc.selections().count() > 1 => doc.clear_extra_selections(),
                Key::Enter => doc.newline(),
                Key::Tab if extend || doc.selections().any(|s| !s.range().is_empty()) => {
                    doc.indent_lines(prefs.tab_width, extend)
                }
                Key::Tab => doc.indent_carets(|doc, caret| {
                    let (line, scalar) = doc.line_column(caret);
                    let layout = self.line(doc, line, language);
                    let col = layout.stop(layout.at_scalar(scalar)).cell;
                    prefs.tab_width - col % prefs.tab_width
                }),
                Key::Backspace | Key::Delete => doc.delete(key == Key::Backspace),
                Key::Undo => doc.undo(),
                Key::Redo => doc.redo(),
                Key::SelectAll => doc.select(0, doc.text().len_chars()),
                Key::Copy | Key::Cut => {
                    let text = doc.clipboard_selection();
                    if !text.is_empty() {
                        clipboard::copy(ui, text);
                        if key == Key::Cut {
                            doc.insert("");
                        }
                    }
                }
                _ => continue,
            }
            if !vertical {
                self.goal_cells.clear();
            }
            self.reveal = true;
            changed = true;
        }
        if changed {
            ui.request_repaint();
        }
        editor
    }
}

fn paint_shaped_text(
    p: &mut Painter<'_>,
    fonts: &FontSystem,
    layout: &Line,
    shaped: &BidiRow<'_>,
    font: Font,
    origin_x: f32,
    y: f32,
) {
    let theme = *p.theme();
    let total = shaped.text.len();
    if total == 0 {
        return;
    }
    let mut cursor = 0usize;
    for (range, token) in &layout.colors {
        let a = shaped.text_byte_for_source(range.start);
        let b = shaped.text_byte_for_source(range.end);
        if b <= cursor {
            continue;
        }
        if a > cursor {
            let x = origin_x + fonts.caret_x(font, &shaped.text, TextDirection::Ltr, cursor);
            p.text(font, (x, y), &shaped.text[cursor..a], theme.foreground);
            cursor = a;
        }
        let start = a.max(cursor);
        if b > start {
            let x = origin_x + fonts.caret_x(font, &shaped.text, TextDirection::Ltr, start);
            p.text(
                font,
                (x, y),
                &shaped.text[start..b],
                token_color(&theme, Some(*token)),
            );
            cursor = b;
        }
        if cursor >= total {
            break;
        }
    }
    if cursor < total {
        let x = origin_x + fonts.caret_x(font, &shaped.text, TextDirection::Ltr, cursor);
        p.text(font, (x, y), &shaped.text[cursor..], theme.foreground);
    }
}

fn paint_text(
    p: &mut Painter<'_>,
    layout: &Line,
    segment: Range<usize>,
    origin: usize,
    g: Geometry,
    font: Font,
    y: f32,
) {
    let theme = *p.theme();
    let mut index = layout.at_cell(origin).max(segment.start);
    if layout.stop(index).cell < origin {
        index += 1;
    }
    let end = (layout.at_cell(origin + g.cols) + 1).min(segment.end);
    let mut span = layout
        .colors
        .partition_point(|(r, _)| r.end <= layout.stop(index.min(layout.count())).byte);
    while index < end {
        let start = layout.stop(index);
        while span < layout.colors.len() && layout.colors[span].0.end <= start.byte {
            span += 1;
        }
        let current = layout.colors.get(span);
        let token = current
            .filter(|(r, _)| r.contains(&start.byte))
            .map(|(_, t)| *t);
        let limit = current.map_or(usize::MAX, |(r, _)| {
            if r.start > start.byte { r.start } else { r.end }
        });
        index += 1;
        let first = &layout.text[start.byte..layout.stop(index).byte];
        if first == "\t" {
            continue;
        }
        if first.is_ascii() {
            while index < end {
                let a = layout.stop(index).byte;
                let b = layout.stop(index + 1).byte;
                if a >= limit || b - a != 1 || layout.text.as_bytes()[a] == b'\t' {
                    break;
                }
                index += 1;
            }
        }
        let color = token_color(&theme, token);
        let x = g.gutter + (start.cell - origin) as f32 * g.cell;
        p.text(
            font,
            (x, y),
            &layout.text[start.byte..layout.stop(index).byte],
            color,
        );
    }
}

pub(super) fn token_color(theme: &Theme, token: Option<Token>) -> Color {
    let (light, dark) = match token {
        Some(Token::Heading | Token::Marker) => return theme.accent,
        Some(Token::Comment) => return theme.muted_foreground,
        Some(Token::Keyword | Token::Emphasis) => (0x6740a2, 0xb5a8ff),
        Some(Token::String | Token::Code) => (0x167350, 0x85d5a8),
        Some(Token::Number) => (0xa0511d, 0xf5b77c),
        Some(Token::Link) => (0x245f9d, 0x8fbdff),
        None => return theme.foreground,
    };
    Color::hex(if theme.is_dark() { dark } else { light })
}
