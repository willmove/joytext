//! Lift definitions out of the document flow without changing the source ranges.
//! The body stays sorted by line for synchronized scrolling.
use super::*;

#[derive(Default)]
pub(super) struct Notes {
    numbers: HashMap<String, usize>,
    open: Vec<OpenNote>,
    definitions: Vec<Definition>,
}

struct OpenNote {
    label: String,
    start: usize,
    anchor: usize,
    lines: Range<usize>,
    quotes: Vec<Option<AlertKind>>,
    join: u8,
    lists: Vec<ListFrame>,
}

struct Definition {
    label: String,
    blocks: Vec<Block>,
    anchors: Vec<(String, usize)>,
}

impl Builder {
    pub(super) fn reference_footnote(&mut self, label: String) {
        let n = if let Some(&n) = self.notes.numbers.get(&label) {
            n
        } else {
            let n = self.notes.numbers.len() + 1;
            self.notes.numbers.insert(label.clone(), n);
            self.anchors
                .push((format!("fnref:{label}"), self.blocks.len()));
            n
        };
        let link = self.intern_link(format!("#fn:{label}"));
        self.inline_items.push(InlineItem::Run(InlineRun {
            text: format!("[{n}]"),
            object: None,
            style: InlineStyle::default(),
            link: Some(link),
            footnote_ref: true,
        }));
    }

    pub(super) fn start_footnote(&mut self, label: String, range: Range<usize>) {
        let lines = self.byte_range_to_lines(range);
        self.notes.open.push(OpenNote {
            label,
            lines,
            start: self.blocks.len(),
            anchor: self.anchors.len(),
            quotes: std::mem::take(&mut self.quote_stack),
            lists: std::mem::take(&mut self.list_stack),
            join: std::mem::take(&mut self.quote_join),
        });
    }

    pub(super) fn end_footnote(&mut self) {
        let Some(note) = self.notes.open.pop() else {
            return;
        };
        if self.blocks.len() == note.start {
            self.emit_block(BlockKind::Paragraph(Vec::new()), note.lines);
        }
        let mut anchors = self.anchors.split_off(note.anchor);
        for (_, index) in &mut anchors {
            *index -= note.start;
        }
        self.notes.definitions.push(Definition {
            label: note.label,
            blocks: self.blocks.split_off(note.start),
            anchors,
        });
        self.quote_stack = note.quotes;
        self.quote_join = note.join;
        self.list_stack = note.lists;
    }

    pub(super) fn append_footnotes(&mut self) -> Option<usize> {
        let Notes {
            numbers,
            mut definitions,
            ..
        } = std::mem::take(&mut self.notes);
        if definitions.is_empty() {
            return None;
        }
        // Stable order keeps unreferenced definitions after the referenced ones.
        definitions.sort_by_key(|d| numbers.get(&d.label).copied().unwrap_or(usize::MAX));
        let lines = self.blocks.last().map_or(0..1, |b| b.lines.clone());
        let divider = self.emit_block(BlockKind::FootnoteDivider, lines);
        let mut unused = numbers.len();
        for Definition {
            label,
            mut blocks,
            anchors,
        } in definitions
        {
            let first = self.blocks.len();
            self.anchors.push((format!("fn:{label}"), first));
            self.anchors
                .extend(anchors.into_iter().map(|(a, i)| (a, first + i)));
            let number = if let Some(&n) = numbers.get(&label) {
                let link = self.intern_link(format!("#fnref:{label}"));
                let back = InlineRun {
                    text: "  ↩".to_owned(),
                    object: None,
                    link: Some(link),
                    style: InlineStyle::default(),
                    footnote_ref: false,
                };
                if let Some(Block {
                    kind: BlockKind::Paragraph(runs),
                    ..
                }) = blocks.last_mut()
                {
                    runs.push(back);
                } else {
                    let last = blocks.last().unwrap();
                    blocks.push(Block {
                        lines: last.lines.clone(),
                        quote_depth: 0,
                        quote_join: 0,
                        footnote_number: None,
                        alert: None,
                        list_depth: 0,
                        marker: None,
                        continuation: false,
                        centered: false,
                        kind: BlockKind::Paragraph(vec![back]),
                    });
                }
                n
            } else {
                unused += 1;
                unused
            };
            blocks[0].footnote_number = Some(number);
            self.blocks.append(&mut blocks);
        }
        Some(divider)
    }
}
