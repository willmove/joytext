use super::{
    i18n::{InterfaceLanguage, Message as M},
    preview_image::{DIAGRAM_SCALE, MATH_EM, MAX_MATH_BYTES, PreviewImage, RenderedImage},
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
        self, AlertKind, Block, BlockKind, ColumnAlign, InlineObject, InlineRun, ListMarker,
        PreviewDocument,
    },
    syntax::{self, Token},
};
use std::{
    borrow::Cow,
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc, Weak,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

mod preload;

/// Keep small updates in the same frame. Larger files get a bounded first page.
pub(super) const SYNC_PARSE_LIMIT_BYTES: usize = 32 * 1024;
const FIRST_PAGE_BYTES: usize = 8 * 1024;
const MIN_PARSE_INTERVAL: Duration = Duration::from_millis(24);
const MAX_CODE_CACHE_ENTRIES: usize = 64;
const MAX_IMAGE_CACHE_ENTRIES: usize = 64;
const FULL_PREVIEW_MAX_WIDTH: f32 = 860.0;
const FULL_PADDING: f32 = 28.0;
const SPLIT_PADDING: f32 = 20.0;
const SCROLLBAR_GUTTER: f32 = 14.0;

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

fn show_bitmap(ui: &mut Ui<'_>, bmp: &Bitmap, width: f32, alt: &str) -> Response {
    let (w, h) = bmp.size();
    let height = width * h as f32 / w as f32;
    ui.image(bmp)
        .size(width.round().max(1.0), height.round().max(1.0))
        .alt(alt)
        .response()
}

#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn text_runs<'d>(
    ui: &mut Ui<'_>,
    runs: &'d [InlineRun],
    links: &'d [String],
    default_bold: bool,
    size: f32,
    lh: f32,
    color: Color,
    align: Align,
    fill: bool,
) -> Option<String> {
    let text = ui
        .rich_text::<&str>(|t| {
            emit_runs(t, runs, links, default_bold, color);
        })
        .text_size(size)
        .line_height(lh)
        .text_color(color)
        .text_align(align);
    (if fill { text.w_fill() } else { text })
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
    Ready(RenderedImage),
    Failed,
}

type HighlightedLines = Arc<Vec<Vec<(Range<usize>, Token)>>>;

pub(super) struct PreviewState {
    pub(super) revision: u64,
    pub(super) doc: Arc<PreviewDocument>,
    pub(super) initialized: bool,
    pub(super) debounce_until: Option<Instant>,
    last_parse: Option<Instant>,
    preload: preload::Preload,
    pub(super) pending_revision: Option<u64>,
    pub(super) generation: Arc<AtomicU64>,
    last_editor_line: usize,
    last_preview_row: usize,
    last_mode: PreviewMode,
    content_width: f32,
    pixel_width: u32,
    resize_until: Option<Instant>,
    upgrading: Option<PreviewImage>,
    suppress_reverse_sync: u8,
    pub(super) pending_jump: Option<usize>,
    code_cache: Vec<(u64, HighlightedLines)>,
    images: Vec<(PreviewImage, ImageEntry)>,
    image_session: Arc<()>,
    expanded_diagram: Option<u64>,
    // The cache is ordered by use. Entries touched this frame stay at the end.
    cold_images: usize,
}

impl Default for PreviewState {
    fn default() -> Self {
        Self {
            revision: u64::MAX,
            doc: Arc::new(PreviewDocument::default()),
            initialized: false,
            debounce_until: None,
            last_parse: None,
            preload: preload::Preload::default(),
            pending_revision: None,
            generation: Arc::default(),
            last_editor_line: usize::MAX,
            last_preview_row: 0,
            last_mode: PreviewMode::Source,
            content_width: f32::INFINITY,
            pixel_width: 0,
            resize_until: None,
            upgrading: None,
            suppress_reverse_sync: 2,
            pending_jump: None,
            code_cache: Vec::new(),
            images: Vec::new(),
            image_session: Arc::new(()),
            expanded_diagram: None,
            cold_images: 0,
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
    pub(super) image_width: u32,
    pub(super) action: Option<PreviewAction>,
    pub(super) load_images: Vec<(PreviewImage, Weak<()>)>,
    repaint_after: Option<Duration>,
    pub(super) scroll_editor_to: Option<usize>,
}

impl PreviewState {
    /// Reuse only completed, immutable results when the same tab reopens.
    /// Pending jobs carry a weak session token and will be skipped by workers.
    pub(super) fn suspend(&mut self) {
        self.cancel();
        self.image_session = Arc::new(());
        self.upgrading = None;
        self.images.retain(|(key, entry)| {
            !matches!(key, PreviewImage::Local(_)) && matches!(entry, ImageEntry::Ready(_))
        });
        self.cold_images = self.images.len();
        self.preload = preload::Preload::default();
        self.last_mode = PreviewMode::Source;
        self.last_editor_line = usize::MAX;
        self.last_preview_row = 0;
        self.pending_jump = None;
        self.last_parse = None;
        self.suppress_reverse_sync = 2;
    }

    pub(super) fn cancel(&mut self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
        self.pending_revision = None;
        self.debounce_until = None;
    }

    pub(super) fn apply_parsed(
        &mut self,
        current: u64,
        revision: u64,
        serial: u64,
        document: Arc<PreviewDocument>,
    ) -> bool {
        if serial != self.generation.load(Ordering::Relaxed)
            || self.pending_revision != Some(revision)
        {
            return false;
        }
        self.pending_revision = None;
        if revision != current {
            return false;
        }
        self.revision = revision;
        self.doc = document;
        self.preload = preload::Preload::default();
        self.initialized = true;
        self.suppress_reverse_sync = self.suppress_reverse_sync.max(1);
        true
    }

    pub(super) fn apply_image(&mut self, source: PreviewImage, bitmap: Option<RenderedImage>) {
        let upgrading = self.upgrading.as_ref() == Some(&source);
        if upgrading {
            self.upgrading = None;
        }
        if !self.images.iter().any(|(key, _)| *key == source) {
            return;
        }
        const MAX_PIXELS: u64 = 16 * 1024 * 1024; // 64 MiB in RGBA
        let bitmap = bitmap.filter(|bmp| {
            let mut total = bmp.pixels();
            for (key, entry) in &self.images {
                if *key != source
                    && let ImageEntry::Ready(image) = entry
                {
                    total += image.pixels();
                }
            }
            while total > MAX_PIXELS {
                let Some(i) = self.images[..self.cold_images]
                    .iter()
                    .position(|(key, entry)| {
                        *key != source
                            && self.upgrading.as_ref() != Some(key)
                            && matches!(entry, ImageEntry::Ready(_))
                    })
                else {
                    return false;
                };
                if let (_, ImageEntry::Ready(removed)) = self.images.remove(i) {
                    total -= removed.pixels();
                }
                self.cold_images -= 1;
            }
            true
        });
        if (!upgrading || bitmap.is_some())
            && let Some((_, entry)) = self.images.iter_mut().find(|(key, _)| *key == source)
        {
            *entry = bitmap.map_or(ImageEntry::Failed, ImageEntry::Ready);
        }
    }

    fn bitmap(
        &mut self,
        source: PreviewImage,
        events: &mut PreviewEvents,
    ) -> Option<(Bitmap, (u32, u32))> {
        let remote = matches!(source, PreviewImage::Remote(_));
        if let Some(index) = self.images.iter().position(|(key, _)| *key == source) {
            if index < self.cold_images {
                self.cold_images -= 1;
            }
            let mut entry = self.images.remove(index);
            let result = match &mut entry.1 {
                ImageEntry::Ready(image) => {
                    let original = if let RenderedImage::Fitted {
                        natural, requested, ..
                    } = image
                    {
                        if self.pixel_width > *requested + 16
                            && self.upgrading.is_none()
                            && self.resize_until.is_none()
                        {
                            // Upgrade one visible image at a time, keeping the old frame during I/O.
                            *requested = self.pixel_width;
                            self.upgrading = Some(source.clone());
                            events
                                .load_images
                                .push((source, Arc::downgrade(&self.image_session)));
                        }
                        Some(*natural)
                    } else {
                        None
                    };
                    let (bitmap, next) = image.frame(Instant::now());
                    if let Some(delay) = next {
                        events.repaint_after =
                            Some(events.repaint_after.map_or(delay, |d| d.min(delay)));
                    }
                    Some((bitmap.clone(), original.unwrap_or_else(|| bitmap.size())))
                }
                _ => None,
            };
            self.images.push(entry);
            return result;
        }
        // Limit work in flight even for a single table with thousands of inline objects.
        if self
            .images
            .iter()
            .filter(|(key, v)| {
                matches!(v, ImageEntry::Loading) && matches!(key, PreviewImage::Remote(_)) == remote
            })
            .count()
            >= if remote { 6 } else { 12 }
        {
            return None;
        }
        self.queue_image(source, events);
        None
    }

    /// Both visible and look-ahead requests may evict a cold entry, but never
    /// one used on screen this frame or one still owned by a worker.
    fn queue_image(&mut self, source: PreviewImage, events: &mut PreviewEvents) -> bool {
        if self.images.len() >= MAX_IMAGE_CACHE_ENTRIES {
            let Some(oldest) = self.images[..self.cold_images].iter().position(|(key, v)| {
                self.upgrading.as_ref() != Some(key) && !matches!(v, ImageEntry::Loading)
            }) else {
                return false;
            };
            self.images.remove(oldest);
            self.cold_images -= 1;
        }
        self.images.push((source.clone(), ImageEntry::Loading));
        events
            .load_images
            .push((source, Arc::downgrade(&self.image_session)));
        true
    }

    fn layout_width(&mut self, ui: &mut Ui<'_>, mode: PreviewMode, pane_width: f32) -> u32 {
        // Before the first layout available_width() falls back to the whole
        // window, which makes cold split previews decode oversized images.
        let viewport = pane_width - SCROLLBAR_GUTTER;
        self.content_width = if mode == PreviewMode::Full {
            viewport.min(FULL_PREVIEW_MAX_WIDTH) - 2.0 * FULL_PADDING
        } else {
            viewport - 2.0 * SPLIT_PADDING
        }
        .max(1.0);
        let width = (self.content_width * ui.scale_factor())
            .round()
            .clamp(128.0, 2048.0) as u32;
        if self.pixel_width != width {
            if self.pixel_width != 0 {
                self.resize_until = Some(Instant::now() + Duration::from_millis(90));
            }
            self.pixel_width = width;
        }
        if let Some(until) = self.resize_until {
            let delay = until.saturating_duration_since(Instant::now());
            if delay.is_zero() {
                self.resize_until = None;
            } else {
                ui.request_repaint_after(delay);
            }
        }
        width
    }

    /// Start work from the command frame, while the source view is still being
    /// painted. The first preview frame can already use completed bitmaps.
    pub(super) fn prime_images(
        &mut self,
        ui: &mut Ui<'_>,
        mode: PreviewMode,
        pane_width: f32,
        base: Option<&Path>,
        line: usize,
    ) -> PreviewEvents {
        let mut events = PreviewEvents::default();
        if self.initialized {
            self.last_preview_row = self.doc.block_for_line(line);
            events.image_width = self.layout_width(ui, mode, pane_width);
            self.preload_first_screen(base, ui.theme().is_dark(), &mut events);
        }
        events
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
            if self.pending_revision.is_some() {
                self.cancel();
            }
            self.debounce_until = None;
            return None;
        }
        if doc.text().len_bytes() < SYNC_PARSE_LIMIT_BYTES {
            self.cancel();
            let parsed = markdown::parse_rope(doc.text(), || false)
                .expect("synchronous preview parse cannot cancel");
            self.doc = Arc::new(parsed);
            self.preload = preload::Preload::default();
            self.revision = rev;
            self.initialized = true;
            self.suppress_reverse_sync = self.suppress_reverse_sync.max(1);
            return None;
        }
        if self.pending_revision == Some(rev) {
            return None;
        }
        let now = Instant::now();
        if self.pending_revision.is_some() {
            self.cancel();
        }
        // Start immediately after idle. Coalesce bursts without adding a fixed
        // delay to every keystroke or accepting an older revision.
        if let Some(start) = self.last_parse
            && let deadline = start + MIN_PARSE_INTERVAL
            && now < deadline
        {
            self.debounce_until = Some(deadline);
            ui.request_repaint_after(deadline - now);
            return None;
        }
        self.debounce_until = None;
        self.last_parse = Some(now);
        if !self.initialized && self.doc.blocks.is_empty() {
            let rope = doc.text();
            let end = rope.line_to_byte(rope.byte_to_line(FIRST_PAGE_BYTES));
            if end > 0 {
                self.doc = Arc::new(markdown::parse(&rope.byte_slice(..end).to_string()));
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
        pane_width: f32,
        prefs: &Settings,
        locale: InterfaceLanguage,
        base_dir: Option<&Path>,
        editor_top_line: usize,
        doc_changed: bool,
    ) -> PreviewEvents {
        let mut events = PreviewEvents::default();
        self.cold_images = self.images.len();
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
                    if ui.available_width() >= 310.0 {
                        ui.text(t(M::MarkdownPreview)).text_sm().font_medium();
                    }
                    if updating {
                        ui.text(t(M::PreviewUpdating)).text_sm().muted();
                    }
                    ui.spacer();
                    if self.images.iter().any(|(key, entry)| {
                        matches!(key, PreviewImage::Remote(_) | PreviewImage::Local(_))
                            && matches!(entry, ImageEntry::Failed)
                    }) && ui
                        .button(t(M::RetryImages))
                        .icon(IconName::FileImage)
                        .small()
                        .ghost()
                        .icon_only()
                        .tooltip(t(M::RetryImages))
                        .clicked()
                    {
                        self.images.retain(|(key, entry)| {
                            !matches!(key, PreviewImage::Remote(_) | PreviewImage::Local(_))
                                || !matches!(entry, ImageEntry::Failed)
                        });
                        self.cold_images = self.images.len();
                        self.preload = preload::Preload::default();
                    }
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
            events.image_width = self.layout_width(ui, mode, pane_width);
            // set_top_row takes effect on the following layout pass. Give the
            // destination a head start instead of decoding the list's old rows.
            let target = self.pending_jump.or_else(|| {
                (prefs.preview_sync_scroll
                    && editor_top_line != self.last_editor_line
                    && (mode == PreviewMode::Split || self.last_mode == PreviewMode::Source))
                    .then(|| doc.block_for_line(editor_top_line))
            });
            if self.initialized
                && !updating
                && let Some(top) = target
                && top.abs_diff(self.last_preview_row) >= 10
            {
                self.last_preview_row = top;
                self.preload_assets(base_dir, theme.is_dark(), &mut events);
            }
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
                    let in_note = doc.footnotes_start.is_some_and(|start| index > start);
                    let mut render = |ui: &mut Ui<'_>| {
                        let mut body = |ui: &mut Ui<'_>| {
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
                        };
                        if in_note {
                            let indent = 1.75 * base_size;
                            group(ui.row().w_fill().items_start(), &mut |ui| {
                                if let Some(number) = block.footnote_number {
                                    ui.text(format_args!("{number}."))
                                        .text_size(base_size)
                                        .line_height(body_lh)
                                        .text_align(Align::End)
                                        .muted()
                                        .w(indent)
                                        .mr(6);
                                } else {
                                    empty_box(ui.column().w(indent + 6.0));
                                }
                                group(ui.column().w_fill(), &mut body);
                            });
                        } else {
                            body(ui);
                        }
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
                                    ui.column()
                                        .w_fill()
                                        .max_w(FULL_PREVIEW_MAX_WIDTH)
                                        .px(FULL_PADDING),
                                    &mut render,
                                );
                            },
                        );
                    } else {
                        group(
                            ui.column()
                                .w_fill()
                                .px(SPLIT_PADDING)
                                .pt(pad_top)
                                .pb(pad_bottom),
                            &mut render,
                        );
                    }
                });

            // The first page is provisional. Let the full document map the real
            // editor line (which may be thousands of lines beyond that page).
            if !self.initialized {
                return;
            }
            // Split and full preview have independent virtual lists. Restore the
            // same block after a mode change, even when image widths change.
            if mode != self.last_mode {
                if self.last_mode != PreviewMode::Source {
                    self.pending_jump.get_or_insert(self.last_preview_row);
                } else if mode == PreviewMode::Full && prefs.preview_sync_scroll {
                    self.pending_jump
                        .get_or_insert_with(|| doc.block_for_line(editor_top_line));
                }
                self.last_mode = mode;
            }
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
                self.last_preview_row = ui.top_row(&list).0;
            }
        });

        if self.initialized && !updating {
            self.preload_assets(base_dir, theme.is_dark(), &mut events);
        }
        if let Some(delay) = events.repaint_after {
            ui.request_repaint_after(delay);
        }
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
            let depth = block.quote_depth.min(12);
            let gutter = (base_size * 1.35)
                .round()
                .min((self.content_width * 0.7 / f32::from(depth)).max(6.0));
            let bar = (base_size * 0.25).round().clamp(3.0, 5.0);
            let gap = if block.quote_join == 0 {
                0.0
            } else if block.quote_join < depth {
                base_size
            } else if block.list_depth > 0 {
                5.0
            } else {
                8.0
            };
            let grey = theme
                .foreground
                .alpha(if theme.is_dark() { 0.32 } else { 0.15 });
            let bar_color = block.alert.map_or(grey, |alert| alert_color(theme, alert));
            let quote_bg = block.alert.map(|alert| {
                alert_color(theme, alert).alpha(if theme.is_dark() { 0.10 } else { 0.06 })
            });
            group(ui.row().w_fill().items_stretch(), &mut |ui| {
                for level in 0..depth {
                    let color = if level + 1 == depth { bar_color } else { grey };
                    // Only the newly opened bars start below the paragraph gap.
                    // Ancestors stretch all the way to the preceding virtual row.
                    let top = if level < block.quote_join { 0.0 } else { gap };
                    empty_box(
                        ui.column()
                            .w(bar)
                            .h_fill()
                            .mt(top)
                            .mr(gutter - bar)
                            .bg(color),
                    );
                }
                let mut content = ui.column().w_fill().pt(gap);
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
                        ui, doc, block, base_size, body_lh, theme, locale, base_dir, in_quote,
                        events,
                    );
                });
            });
        } else {
            self.render_kind(
                ui, doc, block, base_size, body_lh, theme, locale, base_dir, in_quote, events,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_kind(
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
        match &block.kind {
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
                    if let Some(url) = self.rich_runs(
                        ui,
                        runs,
                        &doc.links,
                        true,
                        size,
                        lh,
                        color,
                        Align::Start,
                        base_dir,
                        events,
                    ) {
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
                    theme.foreground.mix(theme.muted_foreground, 0.84)
                } else {
                    theme.foreground
                };
                if let Some(url) = self.rich_runs(
                    ui,
                    runs,
                    &doc.links,
                    false,
                    base_size,
                    body_lh,
                    color,
                    if block.centered {
                        Align::Center
                    } else {
                        Align::Start
                    },
                    base_dir,
                    events,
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
                let diagram = if *is_first
                    && *is_last
                    && language.eq_ignore_ascii_case("mermaid")
                    && code.len() <= markdown::MAX_DIAGRAM_BYTES
                {
                    self.bitmap(
                        PreviewImage::Diagram {
                            code: code.clone(),
                            dark: theme.is_dark(),
                        },
                        events,
                    )
                    .map(|(bitmap, _)| bitmap)
                } else {
                    None
                };
                let r = theme.radius;
                let mut card = ui.column().w_fill().bg(code_bg).border(1, theme.border);
                card = match (*is_first, *is_last) {
                    (true, true) => card.rounded(r),
                    (true, false) => card.rounded_t(r).rounded_b(0),
                    (false, true) => card.rounded_t(0).rounded_b(r),
                    (false, false) => card.rounded(0),
                };
                group(card, &mut |ui| {
                    let fitted = (ui.available_width().min(self.content_width) - 16.0).max(1.0);
                    let natural = diagram
                        .as_ref()
                        .map_or(0.0, |bmp| bmp.size().0 as f32 / DIAGRAM_SCALE);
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
                                if natural > fitted {
                                    let expanded = self.expanded_diagram == Some(*content_hash);
                                    let (label, icon) = if expanded {
                                        (M::DiagramFit, IconName::ZoomOut)
                                    } else {
                                        (M::DiagramActualSize, IconName::ZoomIn)
                                    };
                                    if ui
                                        .button(locale.text(label))
                                        .icon(icon)
                                        .icon_only()
                                        .small()
                                        .ghost()
                                        .tooltip(locale.text(label))
                                        .clicked()
                                    {
                                        self.expanded_diagram =
                                            (!expanded).then_some(*content_hash);
                                    }
                                }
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
                    if let Some(bmp) = &diagram {
                        if natural > fitted && self.expanded_diagram == Some(*content_hash) {
                            group(
                                ui.scroll().flex_row().w_fill().scrollbar(Scrollbar::Auto),
                                &mut |ui| {
                                    show_bitmap(ui, bmp, natural, code);
                                },
                            );
                        } else {
                            group(ui.row().w_fill().justify_center().py(8), &mut |ui| {
                                show_bitmap(ui, bmp, natural.min(fitted), code);
                            });
                        }
                        return;
                    }
                    let highlighted = self.highlight_chunk(language, code, *content_hash);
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
                let col_widths = table_widths(
                    col_weights,
                    table_size,
                    ui.available_width().min(self.content_width),
                );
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
                                self.render_table_row(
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
                                    base_dir,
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
                                self.render_table_row(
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
                                    base_dir,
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
                height_hint,
            } => {
                let mut render = |ui: &mut Ui<'_>| {
                    self.render_image_block(
                        ui,
                        doc,
                        src,
                        alt,
                        title,
                        *link,
                        *width_hint,
                        *height_hint,
                        base_size,
                        theme,
                        base_dir,
                        events,
                    )
                };
                if block.centered {
                    group(ui.row().w_fill().justify_center(), &mut render);
                } else {
                    render(ui);
                }
            }
            BlockKind::FootnoteDivider => {
                empty_box(ui.column().w_fill().h(3).my(12).bg(theme.border_strong));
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
        height_hint: Option<u32>,
        base_size: f32,
        theme: &Theme,
        base_dir: Option<&Path>,
        events: &mut PreviewEvents,
    ) {
        let bitmap = image_source(src, base_dir).and_then(|source| self.bitmap(source, events));
        let target = link
            .and_then(|idx| doc.links.get(idx as usize))
            .map_or(src, String::as_str);
        let label = [alt, title, src]
            .into_iter()
            .find(|s| !s.is_empty())
            .unwrap_or_default();
        let response = if let Some((bmp, natural)) = bitmap {
            let (w, h) = image_size(
                natural,
                1.0,
                width_hint,
                height_hint,
                ui.available_width().min(self.content_width),
            );
            let image = ui.image(&bmp).size(w, h).alt(label);
            if title.is_empty() {
                image.response()
            } else {
                image.tooltip(title).response()
            }
        } else {
            // A single compact line also keeps lists of missing local files readable.
            group_resp(ui.row().items_center().gap(6), &mut |ui| {
                ui.icon(IconName::FileImage)
                    .size(base_size)
                    .text_color(theme.muted_foreground);
                ui.text(label).text_sm().muted().truncate().tooltip(src);
            })
        };
        if !target.is_empty() {
            if response.hovered() {
                ui.set_cursor(CursorIcon::Pointer);
            }
            if response.clicked() {
                events.action = Some(PreviewAction::OpenLink(target.to_owned()));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn rich_runs(
        &mut self,
        ui: &mut Ui<'_>,
        runs: &[InlineRun],
        links: &[String],
        bold: bool,
        size: f32,
        lh: f32,
        color: Color,
        align: Align,
        base_dir: Option<&Path>,
        events: &mut PreviewEvents,
    ) -> Option<String> {
        let has_note = runs.iter().any(|r| r.footnote_ref);
        if !has_note && runs.iter().all(|run| run.object.is_none()) {
            return text_runs(ui, runs, links, bold, size, lh, color, align, true);
        }
        // A hard break starts a fresh inline layout. Otherwise the punctuation
        // after one raised link can pull the entire next sentence into its cell.
        if has_note
            && runs
                .iter()
                .any(|r| r.text.contains('\n') && r.object.is_none())
        {
            let mut clicked = None;
            let mut line = Vec::new();
            for run in runs {
                if run.object.is_some() || !run.text.contains('\n') {
                    line.push(run.clone());
                    continue;
                }
                for (i, part) in run.text.split('\n').enumerate() {
                    if i > 0 {
                        clicked = self
                            .rich_runs(
                                ui, &line, links, bold, size, lh, color, align, base_dir, events,
                            )
                            .or(clicked);
                        line.clear();
                    }
                    if !part.is_empty() {
                        line.push(InlineRun {
                            text: part.to_owned(),
                            ..run.clone()
                        });
                    }
                }
            }
            return self
                .rich_runs(
                    ui, &line, links, bold, size, lh, color, align, base_dir, events,
                )
                .or(clicked);
        }
        let dark = ui.theme().is_dark();
        let available = ui.available_width().min(self.content_width).max(1.0);
        let mut clicked = None;
        let is_display =
            |run: &InlineRun| matches!(run.object, Some(InlineObject::Math { display: true }));
        // CPUI rich text is text-only. Keep adjacent text runs together and wrap them
        // alongside inline objects, with display equations on rows of their own.
        let mut remaining = runs;
        while !remaining.is_empty() {
            let display = is_display(&remaining[0]);
            let count = if display {
                1
            } else {
                remaining
                    .iter()
                    .position(is_display)
                    .unwrap_or(remaining.len())
            };
            let (line, rest) = remaining.split_at(count);
            remaining = rest;
            let row = ui.row().w_fill().flex_wrap().items_center();
            let row = match align {
                _ if display => row.justify_center().py(4),
                Align::Center => row.justify_center(),
                Align::End => row.justify_end(),
                _ => row,
            };
            group(row, &mut |ui| {
                let mut start = 0;
                for (index, run) in line.iter().enumerate() {
                    if run.footnote_ref
                        && let Some(dest) = run.link.and_then(|i| links.get(i as usize))
                    {
                        if start < index {
                            clicked = text_runs(
                                ui,
                                &line[start..index],
                                links,
                                bold,
                                size,
                                lh,
                                color,
                                align,
                                false,
                            )
                            .or(clicked.take());
                        }
                        let small = (size * 0.68).round().max(8.0);
                        let ink = Color::hex(if dark { 0x84baff } else { 0x1457ad });
                        group(
                            ui.column().h(lh).pt((lh - size).max(0.0) * 0.25),
                            &mut |ui| {
                                if let Some(key) = ui
                                    .rich_text(|t| {
                                        t.link(&run.text, dest.as_str()).text_color(ink);
                                    })
                                    .text_size(small)
                                    .line_height(small + 1.0)
                                    .clicked_key()
                                {
                                    clicked = Some(key.to_owned());
                                }
                            },
                        );
                        start = index + 1;
                        continue;
                    }
                    let Some(object) = &run.object else { continue };
                    let (source, factor, width_hint, height_hint) = match object {
                        InlineObject::Math { display } => {
                            let Some(source) = math_source(&run.text, *display, dark) else {
                                continue;
                            };
                            let em = size * if *display { 1.12 } else { 1.0 };
                            (source, em / MATH_EM, None, None)
                        }
                        InlineObject::Image {
                            src,
                            width_hint,
                            height_hint,
                        } => {
                            let Some(source) = image_source(src, base_dir) else {
                                continue;
                            };
                            (source, 1.0, *width_hint, *height_hint)
                        }
                    };
                    let Some((bmp, natural)) = self.bitmap(source, events) else {
                        continue;
                    };
                    if start < index
                        && let Some(link) = text_runs(
                            ui,
                            &line[start..index],
                            links,
                            bold,
                            size,
                            lh,
                            color,
                            align,
                            false,
                        )
                    {
                        clicked = Some(link);
                    }
                    let (width, height) =
                        image_size(natural, factor, width_hint, height_hint, available);
                    let resp = ui.image(&bmp).size(width, height).alt(&run.text).response();
                    if let Some(link) = run.link.and_then(|i| links.get(i as usize)) {
                        if resp.hovered() {
                            ui.set_cursor(CursorIcon::Pointer);
                        }
                        if resp.clicked() {
                            clicked = Some(link.clone());
                        }
                    }
                    start = index + 1;
                }
                if start < line.len()
                    && let Some(link) = text_runs(
                        ui,
                        &line[start..],
                        links,
                        bold,
                        size,
                        lh,
                        color,
                        align,
                        start == 0,
                    )
                {
                    clicked = Some(link);
                }
            });
        }
        clicked
    }

    #[allow(clippy::too_many_arguments)]
    fn render_table_row(
        &mut self,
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
        base_dir: Option<&Path>,
        events: &mut PreviewEvents,
    ) {
        group(ui.row().w_fill().bg(bg).items_stretch(), &mut |ui| {
            for (col_idx, &width) in col_widths.iter().enumerate() {
                let cell = cells.get(col_idx).map(Vec::as_slice).unwrap_or_default();
                if col_idx > 0 {
                    empty_box(ui.column().w(1).h_fill().bg(theme.border));
                }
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
                        if let Some(url) = self.rich_runs(
                            ui,
                            cell,
                            links,
                            is_header,
                            size,
                            lh,
                            theme.foreground,
                            align,
                            base_dir,
                            events,
                        ) {
                            events.action = Some(PreviewAction::OpenLink(url));
                        }
                    },
                );
            }
        });
    }
}

fn table_widths(weights: &[usize], size: f32, available: f32) -> Vec<f32> {
    const MIN: f32 = 76.0;
    let mut widths: Vec<_> = weights
        .iter()
        .map(|&cells| (cells as f32 * size * 0.62 + 24.0).clamp(MIN, 320.0))
        .collect();
    // Reserve borders and keep small columns legible. Very wide tables can still scroll.
    let budget = available - widths.len() as f32 - 2.0;
    let total = widths.iter().sum::<f32>();
    let minimum = MIN * widths.len() as f32;
    if minimum <= budget && budget < total {
        let factor = (budget - minimum) / (total - minimum);
        for width in &mut widths {
            *width = (MIN + (*width - MIN) * factor).floor();
        }
    }
    widths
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
        (_, _) if next.is_some_and(|n| n.quote_join != 0) => 0.0,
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

fn image_size(
    (w, h): (u32, u32),
    factor: f32,
    width: Option<u32>,
    height: Option<u32>,
    available: f32,
) -> (f32, f32) {
    let ratio = w as f32 / h as f32;
    let (w, h) = match (width, height) {
        (Some(w), Some(h)) => (w as f32, h as f32),
        (Some(w), None) => (w as f32, w as f32 / ratio),
        (None, Some(h)) => (h as f32 * ratio, h as f32),
        (None, None) => (w as f32 * factor, h as f32 * factor),
    };
    let scale = (available.max(1.0) / w).min(720.0 / h).min(1.0);
    ((w * scale).round().max(1.0), (h * scale).round().max(1.0))
}

fn math_source(text: &str, display: bool, dark: bool) -> Option<PreviewImage> {
    let delim = if display { "$$" } else { "$" };
    let tex = text.strip_prefix(delim)?.strip_suffix(delim)?.trim();
    (tex.len() <= MAX_MATH_BYTES).then(|| PreviewImage::Math {
        tex: tex.to_owned(),
        display,
        dark,
    })
}

fn image_source(src: &str, base_dir: Option<&Path>) -> Option<PreviewImage> {
    resolve_local_image(src, base_dir)
        .map(PreviewImage::Local)
        .or_else(|| PreviewImage::remote(src))
}

fn resolve_local_image(src: &str, base_dir: Option<&Path>) -> Option<PathBuf> {
    let trimmed = src.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') || has_url_scheme(trimmed) {
        return None;
    }
    let without_query = trimmed.split(['?', '#']).next().unwrap_or(trimmed);
    let decoded = decode_percent(without_query);
    let path = Path::new(decoded.as_ref());
    let ext = path
        .extension()
        .and_then(|e| e.to_str())?
        .to_ascii_lowercase();
    if decoded.starts_with("//") || decoded.starts_with(r"\\") || !is_image_extension(&ext) {
        return None;
    }
    if path.is_absolute() {
        Some(path.to_path_buf())
    } else {
        Some(base_dir?.join(path))
    }
}

pub(super) fn is_image_extension(ext: &str) -> bool {
    matches!(
        ext,
        "png" | "apng" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "svg"
    ) || (cfg!(windows) && matches!(ext, "avif" | "heif" | "heic" | "tif" | "tiff"))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_widths_fit_normal_previews_but_keep_a_readable_minimum() {
        let widths = table_widths(&[4, 42, 12], 13.0, 478.0);
        assert!(widths.iter().sum::<f32>() + 5.0 <= 478.0);
        assert!(widths[1] > widths[2] && widths[2] > widths[0]);
        assert_eq!(table_widths(&[4, 4, 4], 13.0, 120.0), vec![76.0; 3]);
    }

    #[test]
    fn widening_a_pane_keeps_the_current_image_until_an_upgrade_succeeds() {
        let mut state = PreviewState {
            pixel_width: 320,
            ..PreviewState::default()
        };
        let source = PreviewImage::Local("test.jpg".into());
        let mut events = PreviewEvents::default();
        let fitted = |width: u32| RenderedImage::Fitted {
            bitmap: Bitmap::from_rgba(width, 1, vec![255; width as usize * 4]).unwrap(),
            natural: (1024, 4),
            requested: width,
        };
        assert!(state.bitmap(source.clone(), &mut events).is_none());
        state.apply_image(source.clone(), Some(fitted(320)));
        state.pixel_width = 650;
        let (bitmap, size) = state.bitmap(source.clone(), &mut events).unwrap();
        assert_eq!(bitmap.size(), (320, 1));
        assert_eq!(size, (1024, 4));
        assert!(state.bitmap(source.clone(), &mut events).is_some());
        assert_eq!(events.load_images.len(), 2);
        state.apply_image(source.clone(), None);
        assert!(state.bitmap(source.clone(), &mut events).is_some());
        assert_eq!(events.load_images.len(), 2);
        state.pixel_width = 900;
        state.bitmap(source.clone(), &mut events);
        state.apply_image(source.clone(), Some(fitted(900)));
        assert_eq!(
            state.bitmap(source, &mut events).unwrap().0.size(),
            (900, 1)
        );
    }

    #[test]
    fn remote_images_start_automatically_and_do_not_block_local_work() {
        let mut state = PreviewState::default();
        let mut events = PreviewEvents::default();
        let source = image_source("https://img.example.org/photo?q=1#fragment", None).unwrap();
        assert_eq!(
            source,
            PreviewImage::Remote("https://img.example.org/photo?q=1".into())
        );
        assert!(state.bitmap(source.clone(), &mut events).is_none());
        assert_eq!(events.load_images.len(), 1);
        assert_eq!(events.load_images[0].0, source);
        for n in 0..10 {
            state.bitmap(
                PreviewImage::Remote(format!("https://img.example.org/{n}")),
                &mut events,
            );
        }
        assert_eq!(events.load_images.len(), 6);
        state.bitmap(PreviewImage::Local("image.png".into()), &mut events);
        assert_eq!(events.load_images.len(), 7);
        drop(state);
        assert!(
            events
                .load_images
                .iter()
                .all(|(_, session)| session.upgrade().is_none())
        );
    }

    #[test]
    fn superseded_parse_cannot_replace_a_newer_document() {
        let mut state = PreviewState {
            pending_revision: Some(3),
            ..PreviewState::default()
        };
        let parsed = Arc::new(markdown::parse("# Original"));
        assert!(!state.apply_parsed(4, 3, 0, Arc::clone(&parsed)));
        assert!(state.pending_revision.is_none());
        assert!(!state.initialized);
        state.pending_revision = Some(5);
        assert!(!state.apply_parsed(5, 3, 0, parsed));
        assert_eq!(state.pending_revision, Some(5));
        assert!(state.apply_parsed(5, 5, 0, Arc::new(markdown::parse("# Current"))));
        assert_eq!(state.revision, 5);
    }

    #[test]
    fn lookahead_keeps_working_after_a_full_cache() {
        let mut state = PreviewState {
            doc: Arc::new(markdown::parse("![next](https://img.example.org/next)")),
            ..PreviewState::default()
        };
        for n in 0..MAX_IMAGE_CACHE_ENTRIES {
            state.images.push((
                PreviewImage::Local(format!("{n}.jpg").into()),
                ImageEntry::Failed,
            ));
        }
        state.cold_images = 1;
        let mut events = PreviewEvents::default();
        state.preload_assets(None, false, &mut events);
        assert_eq!(events.load_images.len(), 1);
        assert_eq!(state.images.len(), MAX_IMAGE_CACHE_ENTRIES);
        assert_eq!(state.images[0].0, PreviewImage::Local("1.jpg".into()));
        assert_eq!(state.cold_images, 0);
    }

    #[test]
    fn opening_only_starts_images_near_the_requested_page() {
        let source = format!(
            "![first](first.jpg)\n\n{}![later](https://img.example.org/later.jpg)\n",
            "text\n\n".repeat(20)
        );
        let mut state = PreviewState {
            doc: Arc::new(markdown::parse(&source)),
            ..PreviewState::default()
        };
        let mut events = PreviewEvents::default();
        let base = Some(Path::new("docs"));
        state.preload_first_screen(base, false, &mut events);
        assert_eq!(events.load_images.len(), 1);
        assert!(matches!(events.load_images[0].0, PreviewImage::Local(_)));
        state.preload_assets(base, false, &mut events);
        assert_eq!(events.load_images.len(), 2);
        assert!(matches!(events.load_images[1].0, PreviewImage::Remote(_)));
    }

    #[test]
    fn lookahead_deduplicates_urls_bounds_work_and_cancels_on_close() {
        let mut source = String::from("Math $x$\n\n![local](logo.png)\n\n");
        source.push_str(&"text\n\n".repeat(60));
        source.push_str("| picture |\n|---|\n| ![cell](https://cdn.example.org/0) |\n\n");
        for n in 0..40 {
            source.push_str(&format!("![sample](https://cdn.example.org/{n})\n\n"));
        }
        let mut state = PreviewState {
            doc: Arc::new(markdown::parse(&source)),
            ..PreviewState::default()
        };
        let mut events = PreviewEvents::default();
        for _ in 0..3 {
            state.preload_assets(Some(Path::new("docs")), false, &mut events);
        }
        assert_eq!(events.load_images.len(), 6);
        for (n, (image, _)) in events.load_images.iter().take(4).enumerate() {
            assert_eq!(
                image,
                &PreviewImage::Remote(format!("https://cdn.example.org/{n}"))
            );
        }
        assert!(matches!(events.load_images[4].0, PreviewImage::Math { .. }));
        assert!(matches!(events.load_images[5].0, PreviewImage::Local(_)));
        state.apply_image(events.load_images[0].0.clone(), None);
        state.preload_assets(Some(Path::new("docs")), false, &mut events);
        assert_eq!(events.load_images.len(), 7);
        assert_eq!(
            events.load_images[6].0,
            PreviewImage::Remote("https://cdn.example.org/4".into())
        );
        state.suspend();
        assert!(
            events
                .load_images
                .iter()
                .all(|(_, token)| token.upgrade().is_none())
        );
        assert!(state.images.is_empty());
    }

    #[test]
    fn images_fit_the_pane_and_respect_explicit_html_sizes() {
        let sized = |w, h, pane| image_size((640, 360), 1.0, w, h, pane);
        assert_eq!(sized(None, None, 800.0), (640.0, 360.0));
        assert_eq!(sized(Some(480), Some(270), 320.0), (320.0, 180.0));
        assert_eq!(sized(Some(480), Some(240), 320.0), (320.0, 160.0));
        assert_eq!(sized(None, Some(90), 800.0), (160.0, 90.0));
        assert_eq!(sized(Some(320), None, 800.0), (320.0, 180.0));
    }

    #[test]
    fn image_cache_deduplicates_pending_work_and_remembers_failures() {
        let mut state = PreviewState::default();
        let mut events = PreviewEvents::default();
        let image = PreviewImage::Math {
            tex: "x".into(),
            display: false,
            dark: false,
        };
        assert!(state.bitmap(image.clone(), &mut events).is_none());
        assert!(state.bitmap(image.clone(), &mut events).is_none());
        state.apply_image(image.clone(), None);
        assert!(state.bitmap(image, &mut events).is_none());
        assert_eq!(events.load_images.len(), 1);
        let base = Path::new("docs");
        assert_eq!(
            resolve_local_image("a%20b.JPG?v=2", Some(base)),
            Some(base.join("a b.JPG"))
        );
        for url in [
            "https://example.org/x.png",
            "//example.org/x.jpg",
            r"\\server\file.svg",
            "bad.exe",
        ] {
            assert!(resolve_local_image(url, Some(base)).is_none());
        }
    }
}
