//! Plan a bounded look-ahead once per viewport, after visible requests.
//! Distant pictures benefit from overlapping the network with reading time.
//! Local decoding and typesetting stay closer to the reader.
use super::*;
use std::collections::VecDeque;

#[derive(Default)]
pub(super) struct Preload {
    anchor: Option<(usize, bool)>,
    remote: VecDeque<PreviewImage>,
    local: VecDeque<PreviewImage>,
}

impl Preload {
    fn plan(
        doc: &PreviewDocument,
        top: usize,
        base: Option<&Path>,
        dark: bool,
        backwards: bool,
        initial: bool,
    ) -> Self {
        let mut plan = Self {
            // The command frame only needs the first screen. Leave the rest
            // for the normal pass after the visible rows have been laid out.
            anchor: (!initial).then_some((top, dark)),
            ..Self::default()
        };
        // Always start at the destination, then favour the direction of travel.
        // On a large jump, images above the viewport must not monopolise the workers.
        let (before, after) = doc.blocks.split_at(top.min(doc.blocks.len()));
        let (visible, ahead) = after.split_at(after.len().min(if initial { 12 } else { 6 }));
        let behind = before.iter().rev().take(if backwards { 34 } else { 6 });
        let order = visible.iter().chain(behind).chain(ahead);
        let mut budget = 2048usize;
        let limit = if initial { visible.len() } else { 320 };
        for (i, block) in order.take(limit).enumerate() {
            let nearby = i < 48 && plan.local.len() < 20;
            if budget == 0 || (!nearby && (!doc.has_remote_images || plan.remote.len() >= 24)) {
                break;
            }
            let mut runs = |items: &[InlineRun]| {
                for run in items.iter().take(budget) {
                    budget -= 1;
                    match &run.object {
                        Some(InlineObject::Image { src, .. }) => plan.image(src, base, nearby),
                        Some(InlineObject::Math { display }) if nearby => {
                            if let Some(math) = math_source(&run.text, *display, dark) {
                                plan.push(math);
                            }
                        }
                        _ => {}
                    }
                }
            };
            match &block.kind {
                BlockKind::Image { src, .. } => plan.image(src, base, nearby),
                BlockKind::Heading { runs: items, .. } | BlockKind::Paragraph(items) => runs(items),
                BlockKind::Table { headers, rows, .. } => {
                    for cell in headers.iter().chain(rows.iter().flatten()).take(256) {
                        runs(cell);
                    }
                }
                BlockKind::CodeBlock {
                    language,
                    code,
                    is_first: true,
                    is_last: true,
                    ..
                } if nearby
                    && language.eq_ignore_ascii_case("mermaid")
                    && code.len() <= markdown::MAX_DIAGRAM_BYTES =>
                {
                    plan.push(PreviewImage::Diagram {
                        code: code.clone(),
                        dark,
                    });
                }
                _ => {}
            }
        }
        plan
    }

    fn image(&mut self, src: &str, base: Option<&Path>, nearby: bool) {
        if self.remote.len() < 24
            && let Some(remote) = PreviewImage::remote(src)
        {
            self.push(remote);
        } else if nearby && let Some(path) = resolve_local_image(src, base) {
            self.push(PreviewImage::Local(path));
        }
    }

    fn push(&mut self, source: PreviewImage) {
        let queue = if matches!(source, PreviewImage::Remote(_)) {
            &mut self.remote
        } else if self.local.len() < 20 {
            &mut self.local
        } else {
            return;
        };
        if !queue.contains(&source) {
            queue.push_back(source);
        }
    }
}

impl PreviewState {
    pub(super) fn preload_first_screen(
        &mut self,
        base: Option<&Path>,
        dark: bool,
        events: &mut PreviewEvents,
    ) {
        self.preload = Preload::plan(&self.doc, self.last_preview_row, base, dark, false, true);
        self.schedule_images(events);
    }

    pub(super) fn preload_assets(
        &mut self,
        base: Option<&Path>,
        dark: bool,
        events: &mut PreviewEvents,
    ) {
        let top = self.last_preview_row;
        if self
            .preload
            .anchor
            .is_none_or(|(row, theme)| row.abs_diff(top) >= 10 || theme != dark)
        {
            let backwards = self.preload.anchor.is_some_and(|(prev, _)| prev > top);
            self.preload = Preload::plan(&self.doc, top, base, dark, backwards, false);
        }
        self.schedule_images(events);
    }

    fn schedule_images(&mut self, events: &mut PreviewEvents) {
        if self.preload.remote.is_empty() && self.preload.local.is_empty() {
            return;
        }
        // Leave room for visible work when the user skips ahead.
        let (mut remote, mut local) = (4usize, 2usize);
        for (key, entry) in &self.images {
            if matches!(entry, ImageEntry::Loading) {
                if matches!(key, PreviewImage::Remote(_)) {
                    remote = remote.saturating_sub(1);
                } else {
                    local = local.saturating_sub(1);
                }
            }
        }
        for (is_remote, slots) in [(true, remote), (false, local)] {
            let mut remaining = slots;
            while remaining > 0 {
                let queue = if is_remote {
                    &mut self.preload.remote
                } else {
                    &mut self.preload.local
                };
                let Some(key) = queue.pop_front() else { break };
                if self.images.iter().any(|(k, _)| *k == key) {
                    continue;
                }
                if !self.queue_image(key, events) {
                    return;
                }
                remaining -= 1;
            }
        }
    }
}
