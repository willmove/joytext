use super::{commands::Command, line::Line, settings::Settings};
use cpui::{
    Color, CursorIcon, Font, Key, Painter, Rect, Response, Shortcut, Sizing, Ui, accesskit::Role,
};
use joytext::{
    document::Document,
    syntax::{Language, Token},
};
use std::{collections::BTreeMap, ops::Range};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Row {
    line: usize,
    part: usize,
}

#[derive(Clone, Copy, Default)]
struct Geometry {
    width: f32,
    height: f32,
    gutter: f32,
    cell: f32,
    line_h: f32,
    cols: usize,
    rows: usize,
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
    goal_cell: Option<usize>,
    pub reveal: bool,
    pub visual_col: usize,
    geometry: Geometry,
    cache_key: Option<(u64, usize, usize, &'static str)>,
    lines: BTreeMap<usize, Line>,
    visible: Vec<Row>,
    drag: Option<Drag>,
    wheel: f32,
    wheel_x: f32,
    thumb: (f32, f32),
    thumb_x: (f32, f32),
    max_cells: usize,
}

const MARGIN: f32 = 6.0;
const BAR: f32 = 10.0;
const EXTRA_KEYS: &[Key] = &[Key::PageUp, Key::PageDown, Key::Tab];

impl View {
    fn prepare(
        &mut self,
        p: &Painter<'_>,
        doc: &Document,
        prefs: &Settings,
        language: &'static Language,
    ) {
        let (width, height) = p.size();
        let size = f32::from(prefs.font_size);
        let cell = p.measure(Font::mono(size), "0").max(1.0);
        let line_h = (size * 1.50).ceil();
        let digits = doc.text().len_lines().ilog10() + 1;
        let gutter = if prefs.numbers {
            22.0 + digits.max(2) as f32 * cell
        } else {
            9.0
        };
        let cols = (((width - gutter - BAR - 5.0) / cell).floor() as usize).max(2);
        let rows = (((height - MARGIN - BAR) / line_h).floor() as usize).max(1);
        self.geometry = Geometry {
            width,
            height,
            gutter,
            cell,
            line_h,
            cols,
            rows,
        };
        let wrap = if prefs.wrap { cols } else { 0 };
        let key = (doc.revision(), prefs.tab_width, wrap, language.name);
        if Some(key) != self.cache_key {
            self.cache_key = Some(key);
            self.lines.clear();
            self.max_cells = 0;
        }
        if self.lines.len() > (rows * 4).max(160) {
            self.lines.clear();
        }
        self.top.line = self.top.line.min(doc.text().len_lines() - 1);
        self.top.part = self
            .top
            .part
            .min(self.line(doc, self.top.line, language).parts() - 1);
    }
    fn line(&mut self, doc: &Document, index: usize, language: &Language) -> &Line {
        let (_, tab, wrap, _) = self.cache_key.unwrap();
        self.lines
            .entry(index)
            .or_insert_with(|| Line::new(doc.line_body(index).to_string(), language, tab, wrap))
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
    fn caret_pos(&mut self, doc: &Document, language: &Language) -> (Row, usize) {
        let (line, scalar) = doc.line_column(doc.selection().caret);
        let layout = self.line(doc, line, language);
        let i = layout.at_scalar(scalar);
        let part = layout.part_at(i);
        let x = layout.stop(i).cell - layout.stop(layout.segment(part).start).cell;
        self.visual_col = self.lines[&line].stop(i).cell;
        (Row { line, part }, x)
    }
    fn build_rows(&mut self, doc: &Document, language: &Language) {
        let g = self.geometry;
        let (caret, x) = self.caret_pos(doc, language);
        if self.reveal {
            if caret < self.top {
                self.top = caret;
            } else if caret > self.step(doc, self.top, g.rows as isize - 1, language) {
                self.top = self.step(doc, caret, 1 - g.rows as isize, language);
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
        for _ in 0..=g.rows {
            self.visible.push(row);
            let layout = self.line(doc, row.line, language);
            let width = layout.stop(layout.count()).cell;
            self.max_cells = self.max_cells.max(width);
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
        let font = Font::mono(f32::from(prefs.font_size));
        p.opaque();
        p.rect(Rect::new(0.0, 0.0, g.width, g.height), theme.background);
        let (caret_row, caret_cell) = self.caret_pos(doc, language);
        let selected = doc.selection().range();
        let area_h = g.height - BAR;
        for (n, &row) in self.visible.iter().enumerate() {
            let y = MARGIN + n as f32 * g.line_h;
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
            if prefs.numbers && row.part == 0 {
                let digits = (row.line + 1).to_string();
                let color = if row.line == caret_row.line {
                    theme.foreground
                } else {
                    theme.muted_foreground
                };
                p.text(
                    font,
                    (g.gutter - 14.0 - digits.len() as f32 * g.cell, y + 2.0),
                    digits,
                    color,
                );
            }
            let base = doc.text().line_to_char(row.line);
            let first = base + layout.stop(segment.start).scalar;
            let last = base + layout.stop(segment.end).scalar;
            if !selected.is_empty() && selected.start <= last && selected.end > first {
                let a = layout
                    .at_scalar(selected.start.saturating_sub(base))
                    .clamp(segment.start, segment.end);
                let b = layout
                    .at_scalar(selected.end.saturating_sub(base))
                    .clamp(segment.start, segment.end);
                let left = x(layout.stop(a).cell).max(g.gutter);
                let mut right = x(layout.stop(b).cell);
                if selected.end > last && segment.end == layout.count() {
                    right += g.cell;
                }
                let right = right.min(g.width - BAR);
                if right > left {
                    p.rect(
                        Rect::new(left, y, right - left, g.line_h),
                        theme.accent.alpha(0.27),
                    );
                }
            }
            paint_text(p, layout, segment, origin, g, font, y);
            if row == caret_row && p.response().focused() && caret_cell >= self.left {
                let cx = g.gutter + (caret_cell - self.left) as f32 * g.cell;
                if cx <= g.width - BAR {
                    p.rect(Rect::new(cx, y + 2.0, 1.6, g.line_h - 4.0), theme.accent);
                    if let Some(ime) = p.ime() {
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
                            p.text(font, (cx, y + 2.0), composed, theme.foreground);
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
        let bottom = self.visible.last().copied().unwrap_or(self.top);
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
        let (row, cell) = self.caret_pos(doc, language);
        let goal = *self.goal_cell.get_or_insert(cell);
        let next = self.step(doc, row, delta, language);
        let layout = self.line(doc, next.line, language);
        let index = layout.nearest(next.part, goal as f32);
        let col = layout.stop(index).scalar;
        doc.move_to(doc.at_line_column(next.line, col), extend);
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
                    let n = ((y - MARGIN) / g.line_h).floor() as isize;
                    let row = self.step(doc, self.top, n.clamp(-1, g.rows as isize), lang);
                    let left = self.left;
                    let layout = self.line(doc, row.line, lang);
                    let index = layout.nearest(row.part, (x - g.gutter) / g.cell + left as f32);
                    let at = doc.at_line_column(row.line, layout.stop(index).scalar);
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
                    self.goal_cell = None;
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
            self.wheel += dy / g.line_h;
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
    pub fn show(
        &mut self,
        ui: &mut Ui<'_>,
        doc: &mut Document,
        prefs: &Settings,
        language: &'static Language,
        focus: bool,
    ) -> Response {
        let editor = ui
            .canvas(Sizing::FILL, Sizing::FILL)
            .ime()
            .keys(EXTRA_KEYS)
            .aria_role(Role::MultilineTextInput)
            .aria_label("文本编辑区")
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
            && !ime.text().is_empty()
        {
            doc.insert(ime.text());
            self.goal_cell = None;
            self.reveal = true;
            changed = true;
        }
        let extend = ui.input().shift;
        for key in ui.input().keys.clone() {
            if !ui.key_pressed_on(&editor, key) {
                continue;
            }
            if let Some((revision, tab, wrap, name)) = self.cache_key
                && revision != doc.revision()
            {
                self.lines.clear();
                self.max_cells = 0;
                self.cache_key = Some((doc.revision(), tab, wrap, name));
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
            let caret = doc.selection().caret;
            let (line, _) = doc.line_column(caret);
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
                    self.goal_cell = None;
                    self.reveal = true;
                    changed = true;
                    continue;
                }
            }
            match key {
                Key::Left | Key::Right | Key::WordLeft | Key::WordRight => {
                    let forward = matches!(key, Key::Right | Key::WordRight);
                    let range = doc.selection().range();
                    let at = if !extend && !range.is_empty() {
                        if forward { range.end } else { range.start }
                    } else if matches!(key, Key::WordLeft | Key::WordRight) {
                        doc.word_edge(caret, forward)
                    } else {
                        doc.boundary(caret, forward)
                    };
                    doc.move_to(at, extend);
                }
                Key::Up => self.vertical(doc, language, -1, extend),
                Key::Down => self.vertical(doc, language, 1, extend),
                Key::PageUp => self.vertical(doc, language, -(self.geometry.rows as isize), extend),
                Key::PageDown => self.vertical(doc, language, self.geometry.rows as isize, extend),
                Key::Home => doc.move_to(
                    if !cfg!(target_os = "macos") && ui.input().command {
                        0
                    } else {
                        doc.at_line_column(line, 0)
                    },
                    extend,
                ),
                Key::End => doc.move_to(
                    if !cfg!(target_os = "macos") && ui.input().command {
                        doc.text().len_chars()
                    } else {
                        doc.at_line_column(line, usize::MAX)
                    },
                    extend,
                ),
                Key::Enter => doc.newline(),
                Key::Tab if extend || !doc.selection().range().is_empty() => {
                    doc.indent_lines(prefs.tab_width, extend)
                }
                Key::Tab => {
                    self.caret_pos(doc, language);
                    doc.insert(&" ".repeat(prefs.tab_width - self.visual_col % prefs.tab_width))
                }
                Key::Backspace | Key::Delete => doc.delete(key == Key::Backspace),
                Key::Undo => doc.undo(),
                Key::Redo => doc.redo(),
                Key::SelectAll => doc.select(0, doc.text().len_chars()),
                Key::Copy | Key::Cut => {
                    if !doc.selection().range().is_empty() {
                        ui.copy_text(doc.selected_text());
                        if key == Key::Cut {
                            doc.insert("");
                        }
                    }
                }
                _ => continue,
            }
            if !vertical {
                self.goal_cell = None;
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
    let dark = theme.is_dark();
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
        let color = match token {
            Some(Token::Comment) => theme.muted_foreground,
            Some(Token::Keyword) => {
                if dark {
                    Color::hex(0xb5a8ff)
                } else {
                    Color::hex(0x6740a2)
                }
            }
            Some(Token::String) => {
                if dark {
                    Color::hex(0x85d5a8)
                } else {
                    Color::hex(0x167350)
                }
            }
            Some(Token::Number) => {
                if dark {
                    Color::hex(0xf5b77c)
                } else {
                    Color::hex(0xa0511d)
                }
            }
            None => theme.foreground,
        };
        let x = g.gutter + (start.cell - origin) as f32 * g.cell;
        p.text(
            font,
            (x, y + 2.0),
            &layout.text[start.byte..layout.stop(index).byte],
            color,
        );
    }
}
