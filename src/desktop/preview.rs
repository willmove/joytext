use super::{
    i18n::{InterfaceLanguage, Message as M},
    settings::Settings,
    view::token_color,
    worker::{Job, PreviewTask},
};
use cpui::{
    Align, Bitmap, Color, Container, CursorIcon, FontWeight, IconName, Response, Scrollbar, Sizing,
    Theme, Ui,
};
use joytext::{
    document::Document,
    markdown::{
        self, AlertKind, Block, BlockKind, ColumnAlign, InlineRun, ListMarker, PreviewDocument,
    },
    syntax::{self, Token},
};
use std::{
    borrow::Cow,
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

/// Documents smaller than this parse synchronously (< 0.2 ms) for zero-latency live preview.
pub(super) const SYNC_PARSE_LIMIT_BYTES: usize = 32 * 1024;
const LARGE_DOC_DEBOUNCE: Duration = Duration::from_millis(120);
const MAX_CODE_CACHE_ENTRIES: usize = 64;
const MAX_IMAGE_CACHE_ENTRIES: usize = 24;
const FULL_PREVIEW_MAX_WIDTH: f32 = 860.0;

/// Single monomorphization point for CPUI container closures to avoid code bloat.
#[inline(never)]
fn group(container: Container<'_, '_>, body: &mut dyn FnMut(&mut Ui<'_>)) {
    container.children(|ui| body(ui));
}

#[inline(never)]
fn group_resp(container: Container<'_, '_>, body: &mut dyn FnMut(&mut Ui<'_>)) -> Response {
    container.children_with_response(|ui| body(ui)).1
}

fn empty_box(container: Container<'_, '_>) {
    group(container, &mut |_| {});
}

#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn rich_runs<'d>(
    ui: &mut Ui<'_>,
    runs: &'d [InlineRun],
    links: &'d [String],
    default_bold: bool,
    size: f32,
    lh: f32,
    color: Color,
    align: Align,
) -> Option<String> {
    ui.rich_text::<&str>(|t| {
        emit_runs(t, runs, links, default_bold, color);
    })
    .text_size(size)
    .line_height(lh)
    .text_color(color)
    .text_align(align)
    .w_fill()
    .selectable()
    .clicked_key()
    .map(str::to_owned)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum PreviewMode {
    #[default]
    Source,
    Split,
    Full,
}

enum ImageEntry {
    Loading,
    Ready(Bitmap),
    Failed,
}

type HighlightedLines = Arc<Vec<Vec<(Range<usize>, Token)>>>;

pub(super) struct PreviewState {
    pub(super) revision: u64,
    pub(super) doc: Arc<PreviewDocument>,
    pub(super) initialized: bool,
    pub(super) debounce_until: Option<Instant>,
    pub(super) pending_revision: Option<u64>,
    pub(super) generation: Arc<AtomicU64>,
    last_editor_line: usize,
    last_preview_row: usize,
    suppress_reverse_sync: u8,
    pub(super) pending_jump: Option<usize>,
    code_cache: Vec<(u64, HighlightedLines)>,
    images: Vec<(PathBuf, ImageEntry)>,
}

impl Default for PreviewState {
    fn default() -> Self {
        Self {
            revision: u64::MAX,
            doc: Arc::new(PreviewDocument::default()),
            initialized: false,
            debounce_until: None,
            pending_revision: None,
            generation: Arc::default(),
            last_editor_line: usize::MAX,
            last_preview_row: 0,
            suppress_reverse_sync: 2,
            pending_jump: None,
            code_cache: Vec::new(),
            images: Vec::new(),
        }
    }
}

pub(super) enum PreviewAction {
    SetMode(PreviewMode),
    ToggleSyncScroll,
    OpenLink(String),
    CopyCode(String),
    ToggleTask { range: Range<usize>, checked: bool },
}

#[derive(Default)]
pub(super) struct PreviewEvents {
    pub(super) action: Option<PreviewAction>,
    pub(super) load_images: Vec<PathBuf>,
    pub(super) scroll_editor_to: Option<usize>,
}

impl PreviewState {
    pub(super) fn cancel(&mut self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
        self.pending_revision = None;
        self.debounce_until = None;
    }

    pub(super) fn apply_parsed(
        &mut self,
        revision: u64,
        serial: u64,
        document: Arc<PreviewDocument>,
    ) -> bool {
        if serial != self.generation.load(Ordering::Relaxed) {
            return false;
        }
        self.revision = revision;
        self.doc = document;
        self.initialized = true;
        if self.pending_revision == Some(revision) {
            self.pending_revision = None;
        }
        self.suppress_reverse_sync = self.suppress_reverse_sync.max(1);
        true
    }

    pub(super) fn apply_image(&mut self, path: PathBuf, bitmap: Option<Bitmap>) {
        let entry = match bitmap {
            Some(bmp) => ImageEntry::Ready(bmp),
            None => ImageEntry::Failed,
        };
        if let Some((_, existing)) = self.images.iter_mut().find(|(p, _)| p == &path) {
            *existing = entry;
            return;
        }
        if self.images.len() >= MAX_IMAGE_CACHE_ENTRIES {
            self.images.remove(0);
        }
        self.images.push((path, entry));
    }

    /// Synchronizes parsed Markdown state with `doc`, returning an optional background `Job` for large documents.
    pub(super) fn sync_document(
        &mut self,
        ui: &mut Ui<'_>,
        tab_id: u64,
        doc: &Document,
    ) -> Option<Job> {
        let rev = doc.revision();
        if self.initialized && self.revision == rev {
            self.debounce_until = None;
            return None;
        }
        if doc.text().len_bytes() < SYNC_PARSE_LIMIT_BYTES {
            self.cancel();
            let parsed = markdown::parse_rope(doc.text(), || false)
                .expect("synchronous preview parse cannot cancel");
            self.doc = Arc::new(parsed);
            self.revision = rev;
            self.initialized = true;
            self.suppress_reverse_sync = self.suppress_reverse_sync.max(1);
            return None;
        }
        if self.pending_revision == Some(rev) {
            return None;
        }
        let now = Instant::now();
        if self.initialized {
            match self.debounce_until {
                None => {
                    self.debounce_until = Some(now + LARGE_DOC_DEBOUNCE);
                    ui.request_repaint_after(LARGE_DOC_DEBOUNCE);
                    return None;
                }
                Some(deadline) if now < deadline => {
                    ui.request_repaint_after(deadline - now);
                    return None;
                }
                Some(_) => {
                    self.debounce_until = None;
                }
            }
        }
        let serial = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        self.pending_revision = Some(rev);
        Some(Job::Preview(Box::new(PreviewTask {
            id: tab_id,
            serial,
            generation: Arc::clone(&self.generation),
            snapshot: doc.snapshot(),
        })))
    }

    fn highlight_chunk(&mut self, language: &str, code: &str, hash: u64) -> HighlightedLines {
        if let Some((_, cached)) = self.code_cache.iter().find(|(k, _)| *k == hash) {
            return Arc::clone(cached);
        }
        if self.code_cache.len() >= MAX_CODE_CACHE_ENTRIES {
            self.code_cache.remove(0);
        }
        let lang = syntax::for_fence(language);
        let spans = if lang == &syntax::PLAIN {
            Vec::new()
        } else {
            syntax::highlight_lines(code, lang)
        };
        let entry = Arc::new(spans);
        self.code_cache.push((hash, Arc::clone(&entry)));
        entry
    }

    #[allow(clippy::too_many_arguments)]
    #[inline(never)]
    pub(super) fn show(
        &mut self,
        ui: &mut Ui<'_>,
        mode: PreviewMode,
        prefs: &Settings,
        locale: InterfaceLanguage,
        base_dir: Option<&Path>,
        editor_top_line: usize,
        doc_changed: bool,
    ) -> PreviewEvents {
        let mut events = PreviewEvents::default();
        let t = |key| locale.text(key);
        let theme = ui.theme();
        let base_size = f32::from(prefs.font_size).clamp(10.0, 36.0);
        let body_lh = (base_size * prefs.line_height.max(1.45)).round();
        let updating = self.pending_revision.is_some() || self.debounce_until.is_some();

        group(ui.column().fill().bg(theme.background), &mut |ui| {
            // Compact preview header bar.
            group(
                ui.row()
                    .w_fill()
                    .h(32)
                    .px(12)
                    .gap(6)
                    .items_center()
                    .bg_muted(),
                &mut |ui| {
                    ui.icon(IconName::FileMarkdown)
                        .size(15)
                        .text_color(theme.accent);
                    ui.text(t(M::MarkdownPreview)).text_sm().font_medium();
                    if updating {
                        ui.text(t(M::PreviewUpdating)).text_sm().muted();
                    }
                    ui.spacer();
                    if mode == PreviewMode::Split {
                        let sync_btn = ui
                            .button(t(M::SyncScroll))
                            .icon(IconName::Link)
                            .icon_only()
                            .small()
                            .tooltip(t(M::SyncScroll));
                        let sync_clicked = if prefs.preview_sync_scroll {
                            sync_btn.outline().clicked()
                        } else {
                            sync_btn.ghost().clicked()
                        };
                        if sync_clicked {
                            events.action = Some(PreviewAction::ToggleSyncScroll);
                        }
                        if ui
                            .button(t(M::MarkdownPreviewOnly))
                            .icon(IconName::WindowMaximize)
                            .icon_only()
                            .small()
                            .ghost()
                            .tooltip(t(M::MarkdownPreviewOnly))
                            .clicked()
                        {
                            events.action = Some(PreviewAction::SetMode(PreviewMode::Full));
                        }
                        if ui
                            .button(t(M::ClosePreview))
                            .icon(IconName::Close)
                            .icon_only()
                            .small()
                            .ghost()
                            .tooltip(t(M::ClosePreview))
                            .clicked()
                        {
                            events.action = Some(PreviewAction::SetMode(PreviewMode::Source));
                        }
                    } else {
                        if ui
                            .button(t(M::SplitPreview))
                            .icon(IconName::SplitView)
                            .small()
                            .ghost()
                            .tooltip(t(M::SplitPreview))
                            .clicked()
                        {
                            events.action = Some(PreviewAction::SetMode(PreviewMode::Split));
                        }
                        if ui
                            .button(t(M::EditSource))
                            .icon(IconName::Edit)
                            .small()
                            .ghost()
                            .tooltip(t(M::EditSource))
                            .clicked()
                        {
                            events.action = Some(PreviewAction::SetMode(PreviewMode::Source));
                        }
                    }
                },
            );
            ui.separator();

            let doc = Arc::clone(&self.doc);
            if doc.truncated {
                group(ui.row().w_fill().px(16).py(6).bg(theme.muted), &mut |ui| {
                    ui.text(locale.format(M::PreviewTruncated, &[&"2 MiB"]))
                        .text_sm()
                        .muted();
                });
                ui.separator();
            }

            if doc.blocks.is_empty() {
                group(ui.column().fill().p(24), &mut |ui| {
                    ui.text(t(M::PreviewEmpty)).muted();
                });
                return;
            }

            let center_full = mode == PreviewMode::Full;
            let list = ui
                .list(doc.blocks.len())
                .estimated_row_height((body_lh * 1.8).round())
                .fill()
                .scrollbar(Scrollbar::Auto)
                .scrollbar_gutter()
                .show(|ui, index| {
                    let block = &doc.blocks[index];
                    let pad_top = if index == 0 { 16.0 } else { 0.0 };
                    let pad_bottom = if index + 1 == doc.blocks.len() {
                        28.0
                    } else {
                        block_bottom_gap(block, doc.blocks.get(index + 1))
                    };
                    if center_full {
                        group(
                            ui.row()
                                .w_fill()
                                .justify_center()
                                .pt(pad_top)
                                .pb(pad_bottom),
                            &mut |ui| {
                                group(
                                    ui.column().w_fill().max_w(FULL_PREVIEW_MAX_WIDTH).px(28),
                                    &mut |ui| {
                                        self.render_block(
                                            ui,
                                            &doc,
                                            block,
                                            base_size,
                                            body_lh,
                                            &theme,
                                            locale,
                                            base_dir,
                                            &mut events,
                                        );
                                    },
                                );
                            },
                        );
                    } else {
                        group(
                            ui.column().w_fill().px(20).pt(pad_top).pb(pad_bottom),
                            &mut |ui| {
                                self.render_block(
                                    ui,
                                    &doc,
                                    block,
                                    base_size,
                                    body_lh,
                                    &theme,
                                    locale,
                                    base_dir,
                                    &mut events,
                                );
                            },
                        );
                    }
                });

            // Handle explicit anchor jump first.
            if let Some(target) = self.pending_jump.take() {
                let clamped = target.min(doc.blocks.len().saturating_sub(1));
                ui.set_top_row(&list, clamped, 0.0);
                self.last_preview_row = clamped;
                self.suppress_reverse_sync = 2;
                if mode == PreviewMode::Split
                    && prefs.preview_sync_scroll
                    && let Some(block) = doc.blocks.get(clamped)
                {
                    events.scroll_editor_to = Some(block.lines.start);
                    self.last_editor_line = block.lines.start;
                }
            } else if mode == PreviewMode::Split && prefs.preview_sync_scroll && self.initialized {
                let (preview_row, _) = ui.top_row(&list);
                if editor_top_line != self.last_editor_line {
                    let target = doc.block_for_line(editor_top_line);
                    ui.set_top_row(&list, target, 0.0);
                    self.last_editor_line = editor_top_line;
                    self.last_preview_row = target;
                    self.suppress_reverse_sync = 2;
                } else if self.suppress_reverse_sync > 0 {
                    self.suppress_reverse_sync -= 1;
                    self.last_preview_row = preview_row;
                } else if !doc_changed && preview_row != self.last_preview_row {
                    self.last_preview_row = preview_row;
                    if let Some(block) = doc.blocks.get(preview_row) {
                        let line = block.lines.start;
                        self.last_editor_line = line;
                        events.scroll_editor_to = Some(line);
                    }
                }
            } else {
                self.last_editor_line = editor_top_line;
            }
        });

        events
    }

    #[allow(clippy::too_many_arguments)]
    fn render_block(
        &mut self,
        ui: &mut Ui<'_>,
        doc: &PreviewDocument,
        block: &Block,
        base_size: f32,
        body_lh: f32,
        theme: &Theme,
        locale: InterfaceLanguage,
        base_dir: Option<&Path>,
        events: &mut PreviewEvents,
    ) {
        let list_indent = f32::from(block.list_depth.saturating_sub(1)) * 20.0
            + if block.continuation { 20.0 } else { 0.0 };
        if block.quote_depth > 0 {
            let bar_color = block
                .alert
                .map_or(theme.border_strong, |alert| alert_color(theme, alert));
            let quote_bg = block.alert.map(|alert| {
                alert_color(theme, alert).alpha(if theme.is_dark() { 0.10 } else { 0.06 })
            });
            group(ui.row().w_fill().items_stretch(), &mut |ui| {
                for level in 0..block.quote_depth {
                    let color = if level + 1 == block.quote_depth {
                        bar_color
                    } else {
                        theme.border_strong
                    };
                    empty_box(ui.column().w(3).h_fill().mr(10).bg(color));
                }
                let mut content = ui.column().w_fill().py(2);
                if let Some(bg) = quote_bg {
                    content = content.px(10).py(4).bg(bg);
                }
                if list_indent > 0.0 {
                    content = content.pl(list_indent + if quote_bg.is_some() { 10.0 } else { 0.0 });
                }
                group(content, &mut |ui| {
                    self.render_block_inner(
                        ui, doc, block, base_size, body_lh, theme, locale, base_dir, true, events,
                    );
                });
            });
        } else if list_indent > 0.0 {
            group(ui.column().w_fill().pl(list_indent), &mut |ui| {
                self.render_block_inner(
                    ui, doc, block, base_size, body_lh, theme, locale, base_dir, false, events,
                );
            });
        } else {
            self.render_block_inner(
                ui, doc, block, base_size, body_lh, theme, locale, base_dir, false, events,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_block_inner(
        &mut self,
        ui: &mut Ui<'_>,
        doc: &PreviewDocument,
        block: &Block,
        base_size: f32,
        body_lh: f32,
        theme: &Theme,
        locale: InterfaceLanguage,
        base_dir: Option<&Path>,
        in_quote: bool,
        events: &mut PreviewEvents,
    ) {
        if let Some(marker) = &block.marker {
            group(ui.row().w_fill().gap(8).items_start(), &mut |ui| {
                match marker {
                    ListMarker::Bullet(depth) => {
                        let glyph = match depth % 3 {
                            0 => "•",
                            1 => "◦",
                            _ => "▪",
                        };
                        ui.text(glyph)
                            .text_size(base_size)
                            .line_height(body_lh)
                            .w(16)
                            .text_align(Align::Center)
                            .muted();
                    }
                    ListMarker::Ordered(n) => {
                        ui.text(format_args!("{n}."))
                            .text_size(base_size)
                            .line_height(body_lh)
                            .tabular_nums(true)
                            .muted();
                    }
                    ListMarker::Task {
                        checked,
                        source_range,
                    } => {
                        let mut value = *checked;
                        let label = block_plain_text(&block.kind);
                        let box_pad = ((body_lh - (theme.font_size + 2.0)) * 0.5).max(0.0);
                        group(ui.column().pt(box_pad), &mut |ui| {
                            if ui.checkbox(&mut value, "").aria_label(&label).changed() {
                                events.action = Some(PreviewAction::ToggleTask {
                                    range: source_range.clone(),
                                    checked: *checked,
                                });
                            }
                        });
                    }
                }
                group(ui.column().w_fill(), &mut |ui| {
                    self.render_kind(
                        ui,
                        doc,
                        &block.kind,
                        base_size,
                        body_lh,
                        theme,
                        locale,
                        base_dir,
                        in_quote,
                        events,
                    );
                });
            });
        } else {
            self.render_kind(
                ui,
                doc,
                &block.kind,
                base_size,
                body_lh,
                theme,
                locale,
                base_dir,
                in_quote,
                events,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_kind(
        &mut self,
        ui: &mut Ui<'_>,
        doc: &PreviewDocument,
        kind: &BlockKind,
        base_size: f32,
        body_lh: f32,
        theme: &Theme,
        locale: InterfaceLanguage,
        base_dir: Option<&Path>,
        in_quote: bool,
        events: &mut PreviewEvents,
    ) {
        match kind {
            BlockKind::Heading { level, runs } => {
                let scale = match level {
                    1 => 1.75,
                    2 => 1.45,
                    3 => 1.25,
                    4 => 1.12,
                    5 => 1.0,
                    _ => 0.92,
                };
                let size = (base_size * scale).round();
                let lh = (size * 1.32).round();
                let color = if *level == 6 {
                    theme.muted_foreground
                } else {
                    theme.foreground
                };
                let top_pad = match level {
                    1 | 2 => 8.0,
                    3 => 6.0,
                    _ => 3.0,
                };
                group(ui.column().w_fill().pt(top_pad).gap(5), &mut |ui| {
                    if let Some(url) =
                        rich_runs(ui, runs, &doc.links, true, size, lh, color, Align::Start)
                    {
                        events.action = Some(PreviewAction::OpenLink(url));
                    }
                    if *level <= 2 {
                        empty_box(ui.column().w_fill().h(1).bg(theme.border));
                    }
                });
            }
            BlockKind::Paragraph(runs) => {
                if runs.is_empty() {
                    return;
                }
                let color = if in_quote {
                    theme.foreground.mix(theme.muted_foreground, 0.28)
                } else {
                    theme.foreground
                };
                if let Some(url) = rich_runs(
                    ui,
                    runs,
                    &doc.links,
                    false,
                    base_size,
                    body_lh,
                    color,
                    Align::Start,
                ) {
                    events.action = Some(PreviewAction::OpenLink(url));
                }
            }
            BlockKind::AlertHeader(alert) => {
                let color = alert_color(theme, *alert);
                let (icon, msg) = match alert {
                    AlertKind::Note => (IconName::Info, M::AlertNote),
                    AlertKind::Tip => (IconName::Lightbulb, M::AlertTip),
                    AlertKind::Important => (IconName::Info, M::AlertImportant),
                    AlertKind::Warning => (IconName::Warning, M::AlertWarning),
                    AlertKind::Caution => (IconName::Alert, M::AlertCaution),
                };
                group(ui.row().w_fill().gap(6).items_center(), &mut |ui| {
                    ui.icon(icon).size(base_size + 1.0).text_color(color);
                    ui.text(locale.text(msg))
                        .text_size(base_size)
                        .font_semibold()
                        .text_color(color);
                });
            }
            BlockKind::CodeBlock {
                language,
                code,
                is_first,
                is_last,
                group: code_group,
                content_hash,
            } => {
                let code_size = (base_size * 0.92).max(10.0).round();
                let code_lh = (code_size * 1.48).round();
                let code_bg = theme
                    .surface
                    .mix(theme.accent, if theme.is_dark() { 0.06 } else { 0.04 });
                let header_bg = theme.muted.mix(theme.border, 0.25);
                let highlighted = self.highlight_chunk(language, code, *content_hash);
                let r = theme.radius;
                let mut card = ui.column().w_fill().bg(code_bg).border(1, theme.border);
                card = match (*is_first, *is_last) {
                    (true, true) => card.rounded(r),
                    (true, false) => card.rounded_t(r).rounded_b(0),
                    (false, true) => card.rounded_t(0).rounded_b(r),
                    (false, false) => card.rounded(0),
                };
                group(card, &mut |ui| {
                    if *is_first {
                        group(
                            ui.row().w_fill().px(12).py(4).bg(header_bg).items_center(),
                            &mut |ui| {
                                let label = if language.is_empty() {
                                    "code"
                                } else {
                                    language.as_str()
                                };
                                ui.text(label).text_sm().mono().muted();
                                ui.spacer();
                                if ui
                                    .button(locale.text(M::CopyCode))
                                    .icon(IconName::Copy)
                                    .icon_only()
                                    .small()
                                    .ghost()
                                    .tooltip(locale.text(M::CopyCode))
                                    .clicked()
                                {
                                    events.action = Some(PreviewAction::CopyCode(
                                        doc.code_group_text(*code_group),
                                    ));
                                }
                            },
                        );
                        ui.separator();
                    }
                    group(
                        ui.scroll().flex_row().w_fill().scrollbar(Scrollbar::Hover),
                        &mut |ui| {
                            group(
                                ui.column()
                                    .px(12)
                                    .pt(if *is_first { 8 } else { 2 })
                                    .pb(if *is_last { 8 } else { 2 }),
                                &mut |ui| {
                                    ui.rich_text::<&str>(|t| {
                                        emit_code_runs(t, code, &highlighted, theme);
                                    })
                                    .text_size(code_size)
                                    .line_height(code_lh)
                                    .text_color(theme.foreground)
                                    .selectable();
                                },
                            );
                        },
                    );
                });
            }
            BlockKind::Table {
                alignments,
                headers,
                rows,
                col_weights,
                has_header,
                is_last,
            } => {
                let table_size = (base_size * 0.94).max(10.0).round();
                let table_lh = (table_size * 1.42).round();
                let col_widths: Vec<f32> = col_weights
                    .iter()
                    .map(|&cells| (cells as f32 * table_size * 0.62 + 24.0).clamp(76.0, 320.0))
                    .collect();
                let total_w: f32 = col_widths.iter().sum();
                let r = theme.radius_sm;
                group(
                    ui.scroll().flex_row().w_fill().scrollbar(Scrollbar::Hover),
                    &mut |ui| {
                        let mut frame = ui.column().min_w(total_w).border(1, theme.border);
                        frame = match (*has_header, *is_last) {
                            (true, true) => frame.rounded(r),
                            (true, false) => frame.rounded_t(r).rounded_b(0),
                            (false, true) => frame.rounded_t(0).rounded_b(r),
                            (false, false) => frame.rounded(0),
                        };
                        group(frame, &mut |ui| {
                            if *has_header && !headers.is_empty() {
                                render_table_row(
                                    ui,
                                    headers,
                                    alignments,
                                    &col_widths,
                                    &doc.links,
                                    true,
                                    theme.muted,
                                    table_size,
                                    table_lh,
                                    theme,
                                    events,
                                );
                            }
                            let stripe = theme.surface.mix(theme.muted, 0.45);
                            for (row_idx, row) in rows.iter().enumerate() {
                                if *has_header || row_idx > 0 {
                                    empty_box(ui.column().w_fill().h(1).bg(theme.border));
                                }
                                let bg = if row_idx % 2 == 1 {
                                    stripe
                                } else {
                                    theme.background
                                };
                                render_table_row(
                                    ui,
                                    row,
                                    alignments,
                                    &col_widths,
                                    &doc.links,
                                    false,
                                    bg,
                                    table_size,
                                    table_lh,
                                    theme,
                                    events,
                                );
                            }
                        });
                    },
                );
            }
            BlockKind::Rule => {
                group(ui.column().w_fill().py(8), &mut |ui| {
                    ui.separator();
                });
            }
            BlockKind::Image {
                src,
                alt,
                title,
                link,
                width_hint,
            } => {
                self.render_image_block(
                    ui,
                    doc,
                    src,
                    alt,
                    title,
                    *link,
                    *width_hint,
                    base_size,
                    theme,
                    base_dir,
                    events,
                );
            }
            BlockKind::FootnoteHeader(label) => {
                group(ui.row().w_fill().pt(6).gap(6).items_center(), &mut |ui| {
                    ui.text(format_args!("[^{label}]"))
                        .text_sm()
                        .font_semibold()
                        .text_color(theme.accent);
                    empty_box(ui.column().w_fill().h(1).bg(theme.border));
                });
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_image_block(
        &mut self,
        ui: &mut Ui<'_>,
        doc: &PreviewDocument,
        src: &str,
        alt: &str,
        title: &str,
        link: Option<u32>,
        width_hint: Option<u32>,
        base_size: f32,
        theme: &Theme,
        base_dir: Option<&Path>,
        events: &mut PreviewEvents,
    ) {
        let local_png = resolve_local_png(src, base_dir);
        let bitmap = if let Some(path) = &local_png {
            match self.images.iter().find(|(p, _)| p == path).map(|(_, e)| e) {
                Some(ImageEntry::Ready(bmp)) => Some(bmp.clone()),
                Some(ImageEntry::Loading | ImageEntry::Failed) => None,
                None => {
                    if self.images.len() >= MAX_IMAGE_CACHE_ENTRIES {
                        self.images.remove(0);
                    }
                    self.images.push((path.clone(), ImageEntry::Loading));
                    events.load_images.push(path.clone());
                    None
                }
            }
        } else {
            None
        };

        let click_target = link
            .and_then(|idx| doc.links.get(idx as usize).cloned())
            .or_else(|| (!src.is_empty()).then(|| src.to_owned()));

        if let Some(bmp) = bitmap {
            let (raw_w, raw_h) = bmp.size();
            if raw_w > 0 && raw_h > 0 {
                let max_w = (ui.window_size().0 * 0.45).clamp(220.0, 760.0);
                let natural_w = width_hint.map_or(raw_w as f32, |w| w as f32);
                let mut w = natural_w.min(max_w);
                let mut h = w * (raw_h as f32 / raw_w as f32);
                const MAX_H: f32 = 480.0;
                if h > MAX_H {
                    h = MAX_H;
                    w = h * (raw_w as f32 / raw_h as f32);
                }
                let caption = if !alt.is_empty() { alt } else { title };
                let resp = group_resp(ui.column().gap(4), &mut |ui| {
                    let mut img = ui.image(&bmp).size(w.round(), h.round());
                    if !caption.is_empty() {
                        img = img.alt(caption);
                    }
                    img.response();
                    if !caption.is_empty() {
                        ui.text(caption).text_sm().muted();
                    }
                });
                if click_target.is_some() && resp.hovered() {
                    ui.set_cursor(CursorIcon::Pointer);
                }
                if resp.clicked()
                    && let Some(target) = click_target
                {
                    events.action = Some(PreviewAction::OpenLink(target));
                }
                return;
            }
        }

        // Clean fallback card for remote URLs, non-PNG formats, or images currently loading.
        let display_label = if !alt.is_empty() {
            alt
        } else if !title.is_empty() {
            title
        } else {
            src
        };
        let card = group_resp(
            ui.row()
                .px(12)
                .py(8)
                .gap(8)
                .items_center()
                .bg_muted()
                .border(1, theme.border)
                .rounded_sm(),
            &mut |ui| {
                ui.icon(IconName::FileImage)
                    .size(base_size + 2.0)
                    .text_color(theme.muted_foreground);
                group(ui.column().gap(2), &mut |ui| {
                    ui.text(display_label).text_sm().font_medium();
                    if display_label != src && !src.is_empty() {
                        ui.text(src).text_sm().muted().truncate();
                    }
                });
            },
        );
        if click_target.is_some() && card.hovered() {
            ui.set_cursor(CursorIcon::Pointer);
        }
        if card.clicked()
            && let Some(target) = click_target
        {
            events.action = Some(PreviewAction::OpenLink(target));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_table_row(
    ui: &mut Ui<'_>,
    cells: &[Vec<InlineRun>],
    alignments: &[ColumnAlign],
    col_widths: &[f32],
    links: &[String],
    is_header: bool,
    bg: Color,
    size: f32,
    lh: f32,
    theme: &Theme,
    events: &mut PreviewEvents,
) {
    group(ui.row().w_fill().bg(bg).items_stretch(), &mut |ui| {
        for (col_idx, cell) in cells.iter().enumerate() {
            if col_idx > 0 {
                empty_box(ui.column().w(1).h_fill().bg(theme.border));
            }
            let width = col_widths.get(col_idx).copied().unwrap_or(120.0);
            let align = match alignments.get(col_idx).copied().unwrap_or_default() {
                ColumnAlign::Center => Align::Center,
                ColumnAlign::Right => Align::End,
                ColumnAlign::None | ColumnAlign::Left => Align::Start,
            };
            group(
                ui.column().w(Sizing::Fixed(width)).px(10).py(6),
                &mut |ui| {
                    if cell.is_empty() {
                        return;
                    }
                    if let Some(url) = rich_runs(
                        ui,
                        cell,
                        links,
                        is_header,
                        size,
                        lh,
                        theme.foreground,
                        align,
                    ) {
                        events.action = Some(PreviewAction::OpenLink(url));
                    }
                },
            );
        }
    });
}

fn emit_runs<'d>(
    t: &mut cpui::RichTextUi<'_, '_, &'d str>,
    runs: &'d [InlineRun],
    links: &'d [String],
    default_bold: bool,
    base_color: Color,
) {
    for run in runs {
        let mut tr = if let Some(idx) = run.link
            && let Some(dest) = links.get(idx as usize)
        {
            let tr = t.link(run.text.as_str(), dest.as_str());
            if run.style.code { tr.mono() } else { tr }
        } else if run.style.code {
            t.code(run.text.as_str())
        } else {
            t.text(run.text.as_str()).text_color(base_color)
        };
        if run.style.bold || default_bold {
            tr = tr.font_weight(if default_bold && !run.style.bold {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::BOLD
            });
        }
        if run.style.italic {
            tr = tr.italic();
        }
        if run.style.strikethrough {
            tr = tr.line_through().muted();
        }
        if run.footnote_ref {
            tr = tr.font_weight(FontWeight::SEMIBOLD);
        }
        let _ = tr;
    }
}

fn emit_code_runs<'d>(
    t: &mut cpui::RichTextUi<'_, '_, &'d str>,
    code: &'d str,
    highlighted: &[Vec<(Range<usize>, Token)>],
    theme: &Theme,
) {
    for (line_idx, line) in code.split('\n').enumerate() {
        if line_idx > 0 {
            t.text("\n").mono();
        }
        let spans = highlighted.get(line_idx).map(Vec::as_slice).unwrap_or(&[]);
        if spans.is_empty() {
            if !line.is_empty() {
                t.text(line).mono().text_color(theme.foreground);
            }
            continue;
        }
        let mut cursor = 0usize;
        for (range, token) in spans {
            let start = range.start.min(line.len());
            let end = range.end.min(line.len());
            if end <= cursor || start >= end {
                continue;
            }
            if start > cursor && line.is_char_boundary(cursor) && line.is_char_boundary(start) {
                t.text(&line[cursor..start])
                    .mono()
                    .text_color(theme.foreground);
            }
            let a = start.max(cursor);
            if a < end && line.is_char_boundary(a) && line.is_char_boundary(end) {
                t.text(&line[a..end])
                    .mono()
                    .text_color(token_color(theme, Some(*token)));
                cursor = end;
            }
        }
        if cursor < line.len() && line.is_char_boundary(cursor) {
            t.text(&line[cursor..]).mono().text_color(theme.foreground);
        }
    }
}

fn block_bottom_gap(current: &Block, next: Option<&Block>) -> f32 {
    match (&current.kind, next.map(|b| &b.kind)) {
        (BlockKind::CodeBlock { is_last: false, .. }, _) => 0.0,
        (BlockKind::Table { is_last: false, .. }, _) => 0.0,
        (BlockKind::AlertHeader(_), _) => 0.0,
        (_, _)
            if current.quote_depth > 0
                && next.is_some_and(|n| {
                    n.quote_depth == current.quote_depth && n.alert == current.alert
                }) =>
        {
            0.0
        }
        (_, _) if current.list_depth > 0 && next.is_some_and(|n| n.list_depth > 0) => 4.0,
        (BlockKind::Heading { .. }, _) => 8.0,
        _ => 10.0,
    }
}

fn block_plain_text(kind: &BlockKind) -> String {
    match kind {
        BlockKind::Paragraph(runs) | BlockKind::Heading { runs, .. } => {
            runs.iter().map(|r| r.text.as_str()).collect()
        }
        _ => String::new(),
    }
}

fn alert_color(theme: &Theme, alert: AlertKind) -> Color {
    match alert {
        AlertKind::Note => theme.accent,
        AlertKind::Tip => theme.success,
        AlertKind::Important => Color::hex(if theme.is_dark() { 0xb5a8ff } else { 0x6740a2 }),
        AlertKind::Warning => theme.warning,
        AlertKind::Caution => theme.danger,
    }
}

fn resolve_local_png(src: &str, base_dir: Option<&Path>) -> Option<PathBuf> {
    let trimmed = src.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') || has_url_scheme(trimmed) {
        return None;
    }
    let without_query = trimmed.split(['?', '#']).next().unwrap_or(trimmed);
    let decoded = decode_percent(without_query);
    let path = Path::new(decoded.as_ref());
    let ext = path.extension().and_then(|e| e.to_str())?;
    if !ext.eq_ignore_ascii_case("png") {
        return None;
    }
    if path.is_absolute() {
        Some(path.to_path_buf())
    } else {
        Some(base_dir?.join(path))
    }
}

pub(super) fn has_url_scheme(value: &str) -> bool {
    let Some((scheme, _)) = value.split_once(':') else {
        return false;
    };
    // Avoid mistaking Windows drive letters like `C:\...` for URL schemes.
    scheme.len() > 1
        && scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
}

pub(super) fn is_safe_external_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")
}

pub(super) fn decode_percent(input: &str) -> Cow<'_, str> {
    if !input.contains('%') {
        return Cow::Borrowed(input);
    }
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    match String::from_utf8(out) {
        Ok(s) => Cow::Owned(s),
        Err(_) => Cow::Borrowed(input),
    }
}

fn hex_val(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}
