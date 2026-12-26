use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd,
};
use ropey::Rope;
use std::ops::Range;
use unicode_width::UnicodeWidthStr;

/// Upper bound of source bytes parsed into the preview to keep memory and CPU bounded on huge files.
pub const MAX_PREVIEW_BYTES: usize = 2 * 1024 * 1024;

const CODE_CHUNK_LINES: usize = 32;
const TABLE_CHUNK_ROWS: usize = 32;
const TABLE_SPLIT_THRESHOLD: usize = 48;
const CANCEL_CHECK_MASK: usize = 511;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlertKind {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

impl From<BlockQuoteKind> for AlertKind {
    fn from(kind: BlockQuoteKind) -> Self {
        match kind {
            BlockQuoteKind::Note => Self::Note,
            BlockQuoteKind::Tip => Self::Tip,
            BlockQuoteKind::Important => Self::Important,
            BlockQuoteKind::Warning => Self::Warning,
            BlockQuoteKind::Caution => Self::Caution,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColumnAlign {
    #[default]
    None,
    Left,
    Center,
    Right,
}

impl From<Alignment> for ColumnAlign {
    fn from(align: Alignment) -> Self {
        match align {
            Alignment::None => Self::None,
            Alignment::Left => Self::Left,
            Alignment::Center => Self::Center,
            Alignment::Right => Self::Right,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InlineStyle {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub strikethrough: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineRun {
    pub text: String,
    pub style: InlineStyle,
    /// Index into [`PreviewDocument::links`].
    pub link: Option<u32>,
    pub footnote_ref: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListMarker {
    Bullet(u8),
    Ordered(u64),
    Task {
        checked: bool,
        /// Byte range of `[ ]` / `[x]` in the source Markdown buffer.
        source_range: Range<usize>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlockKind {
    Heading {
        level: u8,
        runs: Vec<InlineRun>,
    },
    Paragraph(Vec<InlineRun>),
    AlertHeader(AlertKind),
    CodeBlock {
        language: String,
        code: String,
        is_first: bool,
        is_last: bool,
        group: usize,
        content_hash: u64,
    },
    Table {
        alignments: Vec<ColumnAlign>,
        headers: Vec<Vec<InlineRun>>,
        rows: Vec<Vec<Vec<InlineRun>>>,
        col_weights: Vec<usize>,
        has_header: bool,
        is_last: bool,
    },
    Rule,
    Image {
        src: String,
        alt: String,
        title: String,
        link: Option<u32>,
        width_hint: Option<u32>,
    },
    FootnoteHeader(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    /// 0-based inclusive..exclusive logical line range in source Markdown.
    pub lines: Range<usize>,
    pub quote_depth: u8,
    pub alert: Option<AlertKind>,
    pub list_depth: u8,
    pub marker: Option<ListMarker>,
    pub continuation: bool,
    pub kind: BlockKind,
}

#[derive(Clone, Debug, Default)]
pub struct PreviewDocument {
    pub blocks: Vec<Block>,
    pub links: Vec<String>,
    pub anchors: Vec<(String, usize)>,
    pub truncated: bool,
    pub source_bytes: usize,
}

impl PreviewDocument {
    /// Returns the block index corresponding to a 0-based source line.
    pub fn block_for_line(&self, line: usize) -> usize {
        if self.blocks.is_empty() {
            return 0;
        }
        self.blocks
            .partition_point(|block| block.lines.start <= line)
            .saturating_sub(1)
            .min(self.blocks.len() - 1)
    }

    /// Finds the target block index for a `#fragment` anchor.
    pub fn anchor_block(&self, fragment: &str) -> Option<usize> {
        let trimmed = fragment.trim().trim_start_matches('#');
        if trimmed.is_empty() {
            return Some(0);
        }
        let lower = trimmed.to_lowercase();
        let slug = slugify(trimmed);
        self.anchors
            .iter()
            .find(|(anchor, _)| anchor == &lower || anchor == &slug)
            .map(|&(_, index)| index)
    }

    /// Reassembles the full source text of a (possibly chunked) code block group.
    pub fn code_group_text(&self, group: usize) -> String {
        let mut out = String::new();
        let mut first = true;
        for block in &self.blocks {
            if let BlockKind::CodeBlock {
                group: g,
                code,
                is_last,
                ..
            } = &block.kind
                && *g == group
            {
                if !first {
                    out.push('\n');
                }
                out.push_str(code);
                first = false;
                if *is_last {
                    break;
                }
            }
        }
        out
    }
}

pub fn parse(source: &str) -> PreviewDocument {
    parse_cancellable_dyn(source, &|| false).expect("non-cancellable parse always completes")
}

pub fn parse_rope(rope: &Rope, cancel: impl Fn() -> bool) -> Option<PreviewDocument> {
    parse_rope_dyn(rope, &cancel)
}

pub fn parse_cancellable(source: &str, cancel: impl Fn() -> bool) -> Option<PreviewDocument> {
    parse_cancellable_dyn(source, &cancel)
}

#[inline(never)]
fn parse_rope_dyn(rope: &Rope, cancel: &dyn Fn() -> bool) -> Option<PreviewDocument> {
    let total = rope.len_bytes();
    let truncated = total > MAX_PREVIEW_BYTES;
    let limit = if truncated {
        let line = rope.byte_to_line(MAX_PREVIEW_BYTES);
        if line > 0 {
            rope.line_to_byte(line)
        } else {
            rope.char_to_byte(rope.byte_to_char(MAX_PREVIEW_BYTES))
        }
    } else {
        total
    };
    let mut source = String::with_capacity(limit);
    let mut copied = 0usize;
    for (chunks, chunk) in rope.byte_slice(..limit).chunks().enumerate() {
        if chunks & 63 == 0 && cancel() {
            return None;
        }
        source.push_str(chunk);
        copied += chunk.len();
    }
    debug_assert_eq!(copied, limit);
    let mut doc = parse_cancellable_dyn(&source, cancel)?;
    doc.truncated = truncated;
    Some(doc)
}

#[inline(never)]
fn parse_cancellable_dyn(source: &str, cancel: &dyn Fn() -> bool) -> Option<PreviewDocument> {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_GFM
        | Options::ENABLE_HEADING_ATTRIBUTES;
    let mut builder = Builder::new(source);
    for (step, (event, range)) in Parser::new_ext(source, options)
        .into_offset_iter()
        .enumerate()
    {
        if step & CANCEL_CHECK_MASK == 0 && cancel() {
            return None;
        }
        builder.push_event(event, range);
    }
    Some(builder.finish())
}

struct ListFrame {
    ordered: Option<u64>,
    item_has_block: bool,
    pending_marker: Option<ListMarker>,
}

struct CapturedImage {
    src: String,
    alt: String,
    title: String,
    link: Option<u32>,
    width_hint: Option<u32>,
}

enum InlineItem {
    Run(InlineRun),
    Image(CapturedImage),
}

struct TableBuilder {
    alignments: Vec<ColumnAlign>,
    headers: Vec<Vec<InlineRun>>,
    rows: Vec<Vec<Vec<InlineRun>>>,
    current_row: Vec<Vec<InlineRun>>,
    in_head: bool,
    in_cell: bool,
    range: Range<usize>,
}

struct Builder {
    starts: Vec<usize>,
    source_bytes: usize,
    blocks: Vec<Block>,
    links: Vec<String>,
    anchors: Vec<(String, usize)>,
    slug_counts: Vec<(String, usize)>,
    last_start_line: usize,
    next_code_group: usize,

    quote_stack: Vec<Option<AlertKind>>,
    list_stack: Vec<ListFrame>,

    strong: usize,
    emphasis: usize,
    strikethrough: usize,
    html_code: usize,
    link_stack: Vec<u32>,

    heading: Option<(u8, Option<String>, Range<usize>)>,
    in_paragraph: bool,
    inline_items: Vec<InlineItem>,
    inline_range: Option<Range<usize>>,
    image_capture: Option<CapturedImage>,

    code_block: Option<(String, String, Range<usize>)>,
    html_block: Option<(String, Range<usize>)>,
    table: Option<TableBuilder>,
}

impl Builder {
    fn new(source: &str) -> Self {
        Self {
            starts: line_starts(source),
            source_bytes: source.len(),
            blocks: Vec::new(),
            links: Vec::new(),
            anchors: Vec::new(),
            slug_counts: Vec::new(),
            last_start_line: 0,
            next_code_group: 0,
            quote_stack: Vec::new(),
            list_stack: Vec::new(),
            strong: 0,
            emphasis: 0,
            strikethrough: 0,
            html_code: 0,
            link_stack: Vec::new(),
            heading: None,
            in_paragraph: false,
            inline_items: Vec::new(),
            inline_range: None,
            image_capture: None,
            code_block: None,
            html_block: None,
            table: None,
        }
    }

    fn finish(mut self) -> PreviewDocument {
        self.flush_inline();
        PreviewDocument {
            blocks: self.blocks,
            links: self.links,
            anchors: self.anchors,
            truncated: false,
            source_bytes: self.source_bytes,
        }
    }

    fn byte_to_line(&self, byte: usize) -> usize {
        self.starts
            .partition_point(|&start| start <= byte)
            .saturating_sub(1)
    }

    fn byte_range_to_lines(&mut self, range: Range<usize>) -> Range<usize> {
        let start = self.byte_to_line(range.start).max(self.last_start_line);
        let end_byte = range.end.saturating_sub(1).max(range.start);
        let end = self.byte_to_line(end_byte).max(start) + 1;
        self.last_start_line = start;
        start..end
    }

    fn current_style(&self) -> InlineStyle {
        InlineStyle {
            bold: self.strong > 0,
            italic: self.emphasis > 0,
            code: self.html_code > 0,
            strikethrough: self.strikethrough > 0,
        }
    }

    fn current_link(&self) -> Option<u32> {
        self.link_stack.last().copied()
    }

    fn intern_link(&mut self, url: String) -> u32 {
        let idx = self.links.len() as u32;
        self.links.push(url);
        idx
    }

    fn active_alert(&self) -> Option<AlertKind> {
        self.quote_stack.iter().rev().copied().flatten().next()
    }

    fn emit_block(&mut self, kind: BlockKind, lines: Range<usize>) -> usize {
        let quote_depth = self.quote_stack.len().min(u8::MAX as usize) as u8;
        let alert = self.active_alert();
        let list_depth = self.list_stack.len().min(u8::MAX as usize) as u8;
        let (marker, continuation) = if let Some(frame) = self.list_stack.last_mut() {
            let marker = frame.pending_marker.take();
            let cont = frame.item_has_block && marker.is_none();
            frame.item_has_block = true;
            (marker, cont)
        } else {
            (None, false)
        };
        let index = self.blocks.len();
        self.blocks.push(Block {
            lines,
            quote_depth,
            alert,
            list_depth,
            marker,
            continuation,
            kind,
        });
        index
    }

    fn extend_inline_range(&mut self, range: &Range<usize>) {
        self.inline_range = Some(match &self.inline_range {
            Some(existing) => existing.start.min(range.start)..existing.end.max(range.end),
            None => range.clone(),
        });
    }

    fn push_inline_text(&mut self, text: &str, style: InlineStyle, footnote_ref: bool) {
        if text.is_empty() {
            return;
        }
        if let Some(img) = &mut self.image_capture {
            img.alt.push_str(text);
            return;
        }
        let link = self.current_link();
        if let Some(InlineItem::Run(last)) = self.inline_items.last_mut()
            && last.style == style
            && last.link == link
            && last.footnote_ref == footnote_ref
        {
            last.text.push_str(text);
            return;
        }
        self.inline_items.push(InlineItem::Run(InlineRun {
            text: text.to_owned(),
            style,
            link,
            footnote_ref,
        }));
    }

    fn take_runs(&mut self) -> Vec<InlineRun> {
        let items = std::mem::take(&mut self.inline_items);
        let mut runs: Vec<InlineRun> = Vec::with_capacity(items.len());
        for item in items {
            let run = match item {
                InlineItem::Run(run) => run,
                InlineItem::Image(img) => {
                    let label = if img.alt.trim().is_empty() {
                        format!("[{}]", img.src)
                    } else {
                        format!("[{}]", img.alt.trim())
                    };
                    let link = img.link.or_else(|| {
                        (!img.src.is_empty()).then(|| self.intern_link(img.src.clone()))
                    });
                    InlineRun {
                        text: label,
                        style: InlineStyle::default(),
                        link,
                        footnote_ref: false,
                    }
                }
            };
            if let Some(last) = runs.last_mut()
                && last.style == run.style
                && last.link == run.link
                && last.footnote_ref == run.footnote_ref
            {
                last.text.push_str(&run.text);
            } else {
                runs.push(run);
            }
        }
        runs
    }

    fn flush_inline(&mut self) {
        if self.inline_items.is_empty() {
            self.inline_range = None;
            return;
        }
        let range = self.inline_range.take().unwrap_or(0..0);
        let lines = self.byte_range_to_lines(range);
        let has_image = self
            .inline_items
            .iter()
            .any(|item| matches!(item, InlineItem::Image(_)));
        let only_images = has_image
            && self.inline_items.iter().all(|item| match item {
                InlineItem::Image(_) => true,
                InlineItem::Run(run) => run.text.trim().is_empty(),
            });
        if only_images {
            let items = std::mem::take(&mut self.inline_items);
            for item in items {
                if let InlineItem::Image(img) = item {
                    self.emit_block(
                        BlockKind::Image {
                            src: img.src,
                            alt: img.alt,
                            title: img.title,
                            link: img.link,
                            width_hint: img.width_hint,
                        },
                        lines.clone(),
                    );
                }
            }
            return;
        }
        let runs = self.take_runs();
        if !runs.is_empty() {
            self.emit_block(BlockKind::Paragraph(runs), lines);
        }
    }

    fn register_heading_anchor(&mut self, text: &str, explicit_id: Option<String>, block: usize) {
        if let Some(id) = explicit_id
            && !id.is_empty()
        {
            self.anchors.push((id.to_lowercase(), block));
        }
        let base = slugify(text);
        if base.is_empty() {
            return;
        }
        let count = if let Some((_, n)) = self.slug_counts.iter_mut().find(|(k, _)| k == &base) {
            *n += 1;
            *n
        } else {
            self.slug_counts.push((base.clone(), 0));
            0
        };
        let slug = if count == 0 {
            base
        } else {
            format!("{base}-{count}")
        };
        self.anchors.push((slug, block));
    }

    fn flush_code_block(&mut self, language: String, mut code: String, range: Range<usize>) {
        if code.ends_with('\n') {
            code.pop();
            if code.ends_with('\r') {
                code.pop();
            }
        }
        let block_lines = self.byte_range_to_lines(range);
        let group = self.next_code_group;
        self.next_code_group += 1;
        let all_lines: Vec<&str> = code
            .split('\n')
            .map(|line| line.strip_suffix('\r').unwrap_or(line))
            .collect();
        let total_chunks = all_lines.len().div_ceil(CODE_CHUNK_LINES).max(1);
        for chunk_idx in 0..total_chunks {
            let start = chunk_idx * CODE_CHUNK_LINES;
            let end = (start + CODE_CHUNK_LINES).min(all_lines.len());
            let chunk_code = all_lines[start..end].join("\n");
            let content_hash = hash_code_chunk(&language, &chunk_code);
            let line_start = (block_lines.start + start).min(block_lines.end.saturating_sub(1));
            let line_end = (block_lines.start + end + 1)
                .min(block_lines.end)
                .max(line_start + 1);
            let lines = if total_chunks == 1 {
                block_lines.clone()
            } else {
                line_start..line_end
            };
            self.emit_block(
                BlockKind::CodeBlock {
                    language: language.clone(),
                    code: chunk_code,
                    is_first: chunk_idx == 0,
                    is_last: chunk_idx + 1 == total_chunks,
                    group,
                    content_hash,
                },
                lines,
            );
        }
    }

    fn flush_table(&mut self, mut table: TableBuilder) {
        let cols = table
            .alignments
            .len()
            .max(table.headers.len())
            .max(table.rows.iter().map(Vec::len).max().unwrap_or(0));
        if cols == 0 {
            return;
        }
        table.alignments.resize(cols, ColumnAlign::None);
        table.headers.resize_with(cols, Vec::new);
        let mut weights = vec![4usize; cols];
        for (i, cell) in table.headers.iter().enumerate() {
            weights[i] = weights[i].max(runs_display_width(cell).min(42));
        }
        for row in &mut table.rows {
            row.resize_with(cols, Vec::new);
            for (i, cell) in row.iter().enumerate() {
                weights[i] = weights[i].max(runs_display_width(cell).min(42));
            }
        }
        let lines = self.byte_range_to_lines(table.range);
        if table.rows.len() <= TABLE_SPLIT_THRESHOLD {
            self.emit_block(
                BlockKind::Table {
                    alignments: table.alignments,
                    headers: table.headers,
                    rows: table.rows,
                    col_weights: weights,
                    has_header: true,
                    is_last: true,
                },
                lines,
            );
            return;
        }
        let total_rows = table.rows.len();
        let total_chunks = total_rows.div_ceil(TABLE_CHUNK_ROWS);
        let mut iter = table.rows.into_iter();
        let span = lines.end.saturating_sub(lines.start).max(1);
        for chunk_idx in 0..total_chunks {
            let chunk_rows: Vec<_> = iter.by_ref().take(TABLE_CHUNK_ROWS).collect();
            let c_start = lines.start + span * chunk_idx / total_chunks;
            let c_end = (lines.start + span * (chunk_idx + 1) / total_chunks).max(c_start + 1);
            self.emit_block(
                BlockKind::Table {
                    alignments: table.alignments.clone(),
                    headers: if chunk_idx == 0 {
                        std::mem::take(&mut table.headers)
                    } else {
                        Vec::new()
                    },
                    rows: chunk_rows,
                    col_weights: weights.clone(),
                    has_header: chunk_idx == 0,
                    is_last: chunk_idx + 1 == total_chunks,
                },
                c_start..c_end,
            );
        }
    }

    fn flush_html_block(&mut self, html: String, range: Range<usize>) {
        let stripped = strip_html_comments(&html);
        let trimmed = stripped.trim();
        if trimmed.is_empty() {
            return;
        }
        let lines = self.byte_range_to_lines(range);
        let mut emitted = false;
        let mut rest = trimmed;
        while let Some(pos) = find_ascii_ci(rest, "<img") {
            let after = &rest[pos..];
            let Some(end) = after.find('>') else {
                break;
            };
            let tag = &after[..=end];
            if let Some(img) = parse_html_img(tag, None) {
                self.emit_block(
                    BlockKind::Image {
                        src: img.src,
                        alt: img.alt,
                        title: img.title,
                        link: img.link,
                        width_hint: img.width_hint,
                    },
                    lines.clone(),
                );
                emitted = true;
            }
            rest = &after[end + 1..];
        }
        if emitted {
            return;
        }
        if trimmed.eq_ignore_ascii_case("<hr>")
            || trimmed.eq_ignore_ascii_case("<hr/>")
            || trimmed.eq_ignore_ascii_case("<hr />")
        {
            self.emit_block(BlockKind::Rule, lines);
            return;
        }
        let plain = strip_simple_html_tags(trimmed);
        let plain = plain.trim();
        if !plain.is_empty() {
            self.emit_block(
                BlockKind::Paragraph(vec![InlineRun {
                    text: plain.to_owned(),
                    style: InlineStyle::default(),
                    link: None,
                    footnote_ref: false,
                }]),
                lines,
            );
        }
    }

    fn handle_inline_html(&mut self, raw: &str, range: Range<usize>) {
        let trimmed = raw.trim();
        if trimmed.starts_with("<!--") {
            return;
        }
        let lower = trimmed.to_ascii_lowercase();
        if lower == "<br>" || lower == "<br/>" || lower == "<br />" {
            self.extend_inline_range(&range);
            self.push_inline_text("\n", self.current_style(), false);
            return;
        }
        if lower.starts_with("<img") {
            if let Some(img) = parse_html_img(trimmed, self.current_link()) {
                self.extend_inline_range(&range);
                self.inline_items.push(InlineItem::Image(img));
            }
            return;
        }
        if lower == "<b>" || lower == "<strong>" || lower == "<summary>" {
            self.strong += 1;
        } else if lower == "</b>" || lower == "</strong>" || lower == "</summary>" {
            self.strong = self.strong.saturating_sub(1);
        } else if lower == "<i>" || lower == "<em>" {
            self.emphasis += 1;
        } else if lower == "</i>" || lower == "</em>" {
            self.emphasis = self.emphasis.saturating_sub(1);
        } else if lower == "<s>" || lower == "<del>" || lower == "<strike>" {
            self.strikethrough += 1;
        } else if lower == "</s>" || lower == "</del>" || lower == "</strike>" {
            self.strikethrough = self.strikethrough.saturating_sub(1);
        } else if lower == "<code>" || lower == "<kbd>" {
            self.html_code += 1;
        } else if lower == "</code>" || lower == "</kbd>" {
            self.html_code = self.html_code.saturating_sub(1);
        } else if lower.starts_with("<a ")
            && let Some(href) = extract_html_attr(trimmed, "href")
        {
            let link = self.intern_link(href);
            self.link_stack.push(link);
        } else if lower == "</a>" {
            self.link_stack.pop();
        }
    }

    fn push_event(&mut self, event: Event<'_>, range: Range<usize>) {
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => {
                    self.flush_inline();
                    self.in_paragraph = true;
                    self.inline_range = Some(range);
                }
                Tag::Heading { level, id, .. } => {
                    self.flush_inline();
                    let lvl = match level {
                        HeadingLevel::H1 => 1,
                        HeadingLevel::H2 => 2,
                        HeadingLevel::H3 => 3,
                        HeadingLevel::H4 => 4,
                        HeadingLevel::H5 => 5,
                        HeadingLevel::H6 => 6,
                    };
                    self.heading = Some((lvl, id.map(|s| s.into_string()), range));
                }
                Tag::BlockQuote(kind) => {
                    self.flush_inline();
                    let alert = kind.map(AlertKind::from);
                    self.quote_stack.push(alert);
                    if let Some(alert) = alert {
                        let lines = self.byte_range_to_lines(range);
                        self.emit_block(BlockKind::AlertHeader(alert), lines);
                    }
                }
                Tag::CodeBlock(kind) => {
                    self.flush_inline();
                    let language = match kind {
                        CodeBlockKind::Fenced(info) => info
                            .split_ascii_whitespace()
                            .next()
                            .unwrap_or("")
                            .to_owned(),
                        CodeBlockKind::Indented => String::new(),
                    };
                    self.code_block = Some((language, String::new(), range));
                }
                Tag::HtmlBlock => {
                    self.flush_inline();
                    self.html_block = Some((String::new(), range));
                }
                Tag::List(start) => {
                    self.flush_inline();
                    self.list_stack.push(ListFrame {
                        ordered: start,
                        item_has_block: false,
                        pending_marker: None,
                    });
                }
                Tag::Item => {
                    self.flush_inline();
                    let depth = self
                        .list_stack
                        .len()
                        .saturating_sub(1)
                        .min(u8::MAX as usize) as u8;
                    if let Some(frame) = self.list_stack.last_mut() {
                        let marker = match &mut frame.ordered {
                            Some(n) => {
                                let current = *n;
                                *n = n.saturating_add(1);
                                ListMarker::Ordered(current)
                            }
                            None => ListMarker::Bullet(depth),
                        };
                        frame.item_has_block = false;
                        frame.pending_marker = Some(marker);
                    }
                }
                Tag::FootnoteDefinition(label) => {
                    self.flush_inline();
                    let label_str = label.into_string();
                    let lines = self.byte_range_to_lines(range);
                    let block =
                        self.emit_block(BlockKind::FootnoteHeader(label_str.clone()), lines);
                    self.anchors
                        .push((format!("fn:{}", label_str.to_lowercase()), block));
                }
                Tag::Table(alignments) => {
                    self.flush_inline();
                    self.table = Some(TableBuilder {
                        alignments: alignments.into_iter().map(ColumnAlign::from).collect(),
                        headers: Vec::new(),
                        rows: Vec::new(),
                        current_row: Vec::new(),
                        in_head: false,
                        in_cell: false,
                        range,
                    });
                }
                Tag::TableHead => {
                    if let Some(table) = &mut self.table {
                        table.in_head = true;
                        table.current_row.clear();
                    }
                }
                Tag::TableRow => {
                    if let Some(table) = &mut self.table {
                        table.current_row.clear();
                    }
                }
                Tag::TableCell => {
                    if let Some(table) = &mut self.table {
                        table.in_cell = true;
                    }
                    self.inline_items.clear();
                }
                Tag::Emphasis => self.emphasis += 1,
                Tag::Strong => self.strong += 1,
                Tag::Strikethrough => self.strikethrough += 1,
                Tag::Link { dest_url, .. } => {
                    let link = self.intern_link(dest_url.into_string());
                    self.link_stack.push(link);
                }
                Tag::Image {
                    dest_url, title, ..
                } => {
                    self.extend_inline_range(&range);
                    self.image_capture = Some(CapturedImage {
                        src: dest_url.into_string(),
                        alt: String::new(),
                        title: title.into_string(),
                        link: self.current_link(),
                        width_hint: None,
                    });
                }
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph => {
                    self.in_paragraph = false;
                    self.flush_inline();
                }
                TagEnd::Heading(_) => {
                    if let Some((level, explicit_id, h_range)) = self.heading.take() {
                        let runs = self.take_runs();
                        let plain: String = runs.iter().map(|r| r.text.as_str()).collect();
                        let lines = self.byte_range_to_lines(h_range);
                        let index = self.emit_block(BlockKind::Heading { level, runs }, lines);
                        self.register_heading_anchor(&plain, explicit_id, index);
                    }
                    self.inline_range = None;
                }
                TagEnd::BlockQuote(_) => {
                    self.flush_inline();
                    self.quote_stack.pop();
                }
                TagEnd::CodeBlock => {
                    if let Some((language, code, c_range)) = self.code_block.take() {
                        self.flush_code_block(language, code, c_range);
                    }
                }
                TagEnd::HtmlBlock => {
                    if let Some((html, h_range)) = self.html_block.take() {
                        self.flush_html_block(html, h_range);
                    }
                }
                TagEnd::List(_) => {
                    self.flush_inline();
                    self.list_stack.pop();
                }
                TagEnd::Item => {
                    self.flush_inline();
                    if self
                        .list_stack
                        .last()
                        .is_some_and(|frame| frame.pending_marker.is_some())
                    {
                        let lines = self.byte_range_to_lines(range);
                        self.emit_block(BlockKind::Paragraph(Vec::new()), lines);
                    }
                }
                TagEnd::FootnoteDefinition => {
                    self.flush_inline();
                }
                TagEnd::Table => {
                    if let Some(table) = self.table.take() {
                        self.flush_table(table);
                    }
                }
                TagEnd::TableHead => {
                    if let Some(table) = &mut self.table {
                        table.headers = std::mem::take(&mut table.current_row);
                        table.in_head = false;
                    }
                }
                TagEnd::TableRow => {
                    if let Some(table) = &mut self.table {
                        let row = std::mem::take(&mut table.current_row);
                        table.rows.push(row);
                    }
                }
                TagEnd::TableCell => {
                    let runs = self.take_runs();
                    if let Some(table) = &mut self.table {
                        table.current_row.push(runs);
                        table.in_cell = false;
                    }
                    self.inline_range = None;
                }
                TagEnd::Emphasis => self.emphasis = self.emphasis.saturating_sub(1),
                TagEnd::Strong => self.strong = self.strong.saturating_sub(1),
                TagEnd::Strikethrough => self.strikethrough = self.strikethrough.saturating_sub(1),
                TagEnd::Link => {
                    self.link_stack.pop();
                }
                TagEnd::Image => {
                    if let Some(img) = self.image_capture.take() {
                        self.inline_items.push(InlineItem::Image(img));
                    }
                }
                _ => {}
            },
            Event::Text(text) => {
                if let Some((_, code, _)) = &mut self.code_block {
                    code.push_str(&text);
                } else if let Some((html, _)) = &mut self.html_block {
                    html.push_str(&text);
                } else {
                    self.extend_inline_range(&range);
                    self.push_inline_text(&text, self.current_style(), false);
                }
            }
            Event::Code(code) => {
                self.extend_inline_range(&range);
                let mut style = self.current_style();
                style.code = true;
                self.push_inline_text(&code, style, false);
            }
            Event::InlineMath(math) | Event::DisplayMath(math) => {
                self.extend_inline_range(&range);
                let mut style = self.current_style();
                style.code = true;
                self.push_inline_text(&math, style, false);
            }
            Event::Html(html) => {
                if let Some((buf, _)) = &mut self.html_block {
                    buf.push_str(&html);
                } else {
                    self.handle_inline_html(&html, range);
                }
            }
            Event::InlineHtml(html) => {
                self.handle_inline_html(&html, range);
            }
            Event::FootnoteReference(label) => {
                self.extend_inline_range(&range);
                let anchor = format!("#fn:{}", label.to_lowercase());
                let link = self.intern_link(anchor);
                let text = format!("[{label}]");
                self.inline_items.push(InlineItem::Run(InlineRun {
                    text,
                    style: self.current_style(),
                    link: Some(link),
                    footnote_ref: true,
                }));
            }
            Event::SoftBreak => {
                self.extend_inline_range(&range);
                self.push_inline_text(" ", self.current_style(), false);
            }
            Event::HardBreak => {
                self.extend_inline_range(&range);
                self.push_inline_text("\n", self.current_style(), false);
            }
            Event::Rule => {
                self.flush_inline();
                let lines = self.byte_range_to_lines(range);
                self.emit_block(BlockKind::Rule, lines);
            }
            Event::TaskListMarker(checked) => {
                if let Some(frame) = self.list_stack.last_mut() {
                    frame.pending_marker = Some(ListMarker::Task {
                        checked,
                        source_range: range,
                    });
                }
            }
        }
    }
}

fn line_starts(source: &str) -> Vec<usize> {
    let bytes = source.as_bytes();
    let mut starts = vec![0];
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\n' => {
                starts.push(i + 1);
                i += 1;
            }
            b'\r' => {
                if bytes.get(i + 1) == Some(&b'\n') {
                    starts.push(i + 2);
                    i += 2;
                } else {
                    starts.push(i + 1);
                    i += 1;
                }
            }
            _ => i += 1,
        }
    }
    starts
}

fn runs_display_width(runs: &[InlineRun]) -> usize {
    runs.iter().map(|run| run.text.width()).sum()
}

/// FNV-1a 64-bit hash used to reuse syntax highlighting across unchanged code chunks.
fn hash_code_chunk(language: &str, code: &str) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in language
        .bytes()
        .chain(std::iter::once(0xff))
        .chain(code.bytes())
    {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

/// Generates a GitHub-style heading anchor slug (preserving Unicode letters/digits).
pub fn slugify(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.trim().chars() {
        if ch == ' ' || ch == '-' {
            out.push('-');
        } else if ch == '_' || ch.is_alphanumeric() {
            for lower in ch.to_lowercase() {
                out.push(lower);
            }
        }
    }
    out
}

fn find_ascii_ci(haystack: &str, needle: &str) -> Option<usize> {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || n.len() > h.len() {
        return None;
    }
    h.windows(n.len())
        .position(|window| window.eq_ignore_ascii_case(n))
}

fn strip_html_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        if let Some(end) = rest[start + 4..].find("-->") {
            rest = &rest[start + 4 + end + 3..];
        } else {
            return out;
        }
    }
    out.push_str(rest);
    out
}

fn strip_simple_html_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

fn extract_html_attr(tag: &str, name: &str) -> Option<String> {
    let bytes = tag.as_bytes();
    let needle = name.as_bytes();
    let mut i = 0;
    while i + needle.len() < bytes.len() {
        let boundary = i == 0 || bytes[i - 1].is_ascii_whitespace() || bytes[i - 1] == b'<';
        if boundary && bytes[i..i + needle.len()].eq_ignore_ascii_case(needle) {
            let mut j = i + needle.len();
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if bytes.get(j) == Some(&b'=') {
                j += 1;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j >= bytes.len() {
                    return None;
                }
                let quote = bytes[j];
                if quote == b'"' || quote == b'\'' {
                    let start = j + 1;
                    let end = tag[start..].find(quote as char)?;
                    return Some(tag[start..start + end].to_owned());
                }
                let start = j;
                let end = tag[start..]
                    .find(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/')
                    .unwrap_or(tag.len() - start);
                return Some(tag[start..start + end].to_owned());
            }
        }
        i += 1;
    }
    None
}

fn parse_html_img(tag: &str, link: Option<u32>) -> Option<CapturedImage> {
    let src = extract_html_attr(tag, "src")?;
    if src.trim().is_empty() {
        return None;
    }
    let alt = extract_html_attr(tag, "alt").unwrap_or_default();
    let title = extract_html_attr(tag, "title").unwrap_or_default();
    let width_hint = extract_html_attr(tag, "width")
        .and_then(|w| w.trim().trim_end_matches("px").parse::<u32>().ok())
        .filter(|&w| w > 0);
    Some(CapturedImage {
        src,
        alt,
        title,
        link,
        width_hint,
    })
}
