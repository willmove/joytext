use super::{
    Editor, Panel,
    i18n::{InterfaceLanguage, Message as M},
    worker::{DirectoryAction, DirectoryOutcome, DirectoryTask, Job},
};
use cpui::{FileDialog, FileDialogOutcome, IconName, Key, Ui};
use joytext::{
    directory::{DirectoryError, Hit, Results},
    search::Query,
    storage,
};
use std::{
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

const PAGE_SIZE: usize = 40;

#[derive(Clone, Default, PartialEq, Eq)]
struct Fields {
    root: String,
    filter: String,
    query: Query,
}

#[derive(Default)]
pub(super) struct DirectoryPanel {
    fields: Fields,
    selected_root: Option<PathBuf>,
    generation: Arc<AtomicU64>,
    scanning: bool,
    status: Option<Result<M, DirectoryError>>,
    results: Option<Results>,
    page: usize,
    pending: Option<(PathBuf, Hit)>,
}

impl DirectoryPanel {
    pub fn cancel(&mut self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
        self.pending = None;
        if self.scanning {
            self.status = Some(Ok(M::ScanCanceled));
        }
        self.scanning = false;
    }

    fn clear(&mut self) {
        self.cancel();
        self.results = None;
        self.status = None;
        self.page = 0;
    }

    fn status(&self, language: InterfaceLanguage) -> String {
        match &self.status {
            Some(Ok(message)) => language.text(*message).into(),
            Some(Err(error)) => language.directory_error(error),
            None => match &self.results {
                Some(results) => {
                    let key = if results.truncated {
                        M::TruncatedMatches
                    } else {
                        M::MatchCount
                    };
                    let count = language.format(key, &[&results.hits.len()]).to_string();
                    if results.skipped > 0 {
                        language
                            .format(M::Skipped, &[&count, &results.skipped])
                            .to_string()
                    } else {
                        count
                    }
                }
                None => String::new(),
            },
        }
    }

    fn root(&self) -> PathBuf {
        self.selected_root
            .clone()
            .unwrap_or_else(|| PathBuf::from(self.fields.root.trim()))
    }

    fn set_root(&mut self, path: PathBuf) {
        self.fields.root = path.to_string_lossy().into_owned();
        self.selected_root = Some(path);
        self.clear();
    }

    pub fn take_jump(&mut self, path: &Path) -> Option<Hit> {
        if self.pending.as_ref().is_some_and(|(p, _)| p == path) {
            self.pending.take().map(|(_, hit)| hit)
        } else {
            None
        }
    }
}

impl Editor {
    pub(super) fn show_directory(&mut self) {
        self.stop_search();
        if self.directory.fields.root.is_empty()
            && let Some(root) = self.tabs[self.active]
                .file
                .as_ref()
                .and_then(|(path, _)| path.parent().map(Path::to_owned))
                .or_else(|| std::env::current_dir().ok())
        {
            self.directory.set_root(root);
        }
        self.panel = Some(Panel::Directory);
        self.focus_field = true;
        self.focus_editor = false;
    }

    pub(super) fn directory_dialog_result(&mut self, ui: &mut Ui<'_>) {
        let outcome = ui.file_dialog_outcome("directory-root");
        if self.panel != Some(Panel::Directory) {
            return;
        }
        match outcome {
            Some(FileDialogOutcome::Chosen(paths)) => {
                if let Some(path) = paths.first() {
                    self.directory.set_root(path.clone());
                    self.focus_field = true;
                }
            }
            Some(FileDialogOutcome::Unavailable) => {
                self.directory.status = Some(Ok(M::FolderDialogUnavailable));
            }
            _ => {}
        }
    }

    pub(super) fn directory_panel(&mut self, ui: &mut Ui<'_>) {
        let locale = self.locale;
        let t = |key| locale.text(key);
        let status = self.directory.status(locale);
        let old = self.directory.fields.clone();
        let mut close = false;
        let mut choose = false;
        let mut submit = false;
        let mut cancel = false;
        let mut selected = None;
        let focus = std::mem::take(&mut self.focus_field);
        let panel = &mut self.directory;
        ui.column().w_fill().px(12).py(6).gap(5).children(|ui| {
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                let root = ui
                    .text_input(&mut panel.fields.root)
                    .small()
                    .placeholder(t(M::FolderPath))
                    .aria_label(t(M::SearchFolderLabel))
                    .response();
                submit |= root.submitted();
                choose = ui.button(t(M::ChooseFolder)).small().clicked();
                close = ui
                    .button(t(M::CloseFolderSearch))
                    .icon(IconName::Close)
                    .icon_only()
                    .small()
                    .ghost()
                    .tooltip(t(M::ClosePanel))
                    .clicked();
            });
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                let input = ui
                    .text_input(&mut panel.fields.query.pattern)
                    .small()
                    .icon(IconName::Search)
                    .placeholder(t(M::Query))
                    .aria_label(t(M::DirectoryQuery))
                    .response();
                if focus {
                    ui.focus(&input);
                    ui.select_text(&input, 0..panel.fields.query.pattern.len());
                }
                let filter = ui
                    .text_input(&mut panel.fields.filter)
                    .small()
                    .w(157)
                    .placeholder(t(M::FilterExample))
                    .aria_label(t(M::FileFilter))
                    .response();
                submit |= input.submitted() || filter.submitted();
                if panel.scanning {
                    cancel = ui.button(t(M::CancelScan)).small().clicked();
                } else {
                    submit |= ui.button(t(M::ScanFolder)).small().primary().clicked();
                }
            });
            ui.row().w_fill().gap(12).items_center().children(|ui| {
                ui.checkbox(&mut panel.fields.query.case_sensitive, t(M::MatchCase));
                ui.checkbox(&mut panel.fields.query.whole_word, t(M::WholeWord));
                ui.checkbox(&mut panel.fields.query.regex, t(M::Regex));
                ui.text(&status)
                    .text_sm()
                    .w_fill()
                    .truncate()
                    .tooltip(&status);
            });
            if let Some(results) = &panel.results {
                let pages = results.hits.len().div_ceil(PAGE_SIZE);
                if pages > 1 {
                    ui.row().gap(8).items_center().children(|ui| {
                        if ui
                            .button(t(M::PreviousPage))
                            .small()
                            .disabled(panel.page == 0)
                            .clicked()
                        {
                            panel.page -= 1;
                        }
                        if ui
                            .button(t(M::NextPage))
                            .small()
                            .disabled(panel.page + 1 == pages)
                            .clicked()
                        {
                            panel.page += 1;
                        }
                        ui.text(locale.format(M::PageIndex, &[&(panel.page + 1), &pages]))
                            .text_sm();
                    });
                }
                if !results.hits.is_empty() {
                    let start = panel.page * PAGE_SIZE;
                    let height = (results.hits.len() - start).min(5) as f32 * 28.0;
                    ui.key(("directory-results", panel.page), |ui| {
                        ui.scroll().w_fill().h(height).children(|ui| {
                            for (index, hit) in
                                results.hits.iter().enumerate().skip(start).take(PAGE_SIZE)
                            {
                                let label = format!(
                                    "{}:{}:{}  {}",
                                    hit.path.display(),
                                    hit.line + 1,
                                    hit.column + 1,
                                    hit.preview,
                                );
                                if ui.key(index, |ui| {
                                    ui.button(&label)
                                        .w_fill()
                                        .small()
                                        .ghost()
                                        .tooltip(&label)
                                        .clicked()
                                }) {
                                    selected = Some(index);
                                }
                            }
                        });
                    });
                }
            }
        });
        if close || ui.take_key(Key::Escape) {
            panel.cancel();
            self.panel = None;
            self.focus_editor = true;
            return;
        }
        if old != panel.fields {
            if old.root != panel.fields.root {
                panel.selected_root = None;
            }
            panel.clear();
        }
        if choose {
            let mut dialog = FileDialog::open_folder().title(t(M::SelectSearchDirectory));
            let root = panel.root();
            if root.is_absolute() {
                dialog = dialog.directory(root);
            }
            ui.show_file_dialog("directory-root", dialog);
        } else if cancel {
            panel.clear();
            panel.status = Some(Ok(M::ScanCanceled));
        } else if submit {
            self.scan_directory(ui);
        } else if let Some(index) = selected
            && let Some(results) = &panel.results
        {
            let hit = results.hits[index].clone();
            let path = results.root.join(&hit.path);
            self.open_directory_hit(ui, path, hit);
        }
    }

    fn directory_task(&mut self, ui: &Ui<'_>, action: DirectoryAction) -> bool {
        self.submit(
            ui,
            Job::Directory(Box::new(DirectoryTask {
                serial: self.directory.generation.load(Ordering::Relaxed),
                generation: self.directory.generation.clone(),
                query: self.directory.fields.query.clone(),
                action,
            })),
        )
    }

    fn scan_directory(&mut self, ui: &Ui<'_>) {
        self.directory.clear();
        let root = self.directory.root();
        if root.as_os_str().is_empty() {
            self.directory.status = Some(Ok(M::EnterSearchDirectory));
            return;
        }
        if self.directory.fields.query.pattern.is_empty() {
            self.directory.status = Some(Ok(M::EnterQuery));
            return;
        }
        if self.directory_task(
            ui,
            DirectoryAction::Scan {
                root,
                filter: self.directory.fields.filter.clone(),
            },
        ) {
            self.directory.scanning = true;
            self.directory.status = Some(Ok(M::Scanning));
        }
    }

    fn open_directory_hit(&mut self, ui: &Ui<'_>, path: PathBuf, hit: Hit) {
        self.directory.cancel();
        match storage::resolve(&path) {
            Ok(path) => {
                self.open_resolved(ui, path.clone());
                self.directory.pending = Some((path.clone(), hit));
                if !self.opening.contains(&path) {
                    self.finish_directory_open(ui, &path);
                    if self.by_path(&path).is_none() {
                        self.notice = self.locale.text(M::WaitForSave).into();
                    }
                }
            }
            Err(e) => {
                self.notice = self
                    .locale
                    .format(
                        M::OpenFailed,
                        &[&path.display(), &self.locale.storage_error(&e)],
                    )
                    .to_string()
            }
        }
    }

    pub(super) fn finish_directory_open(&mut self, ui: &Ui<'_>, path: &Path) {
        let Some(hit) = self.directory.take_jump(path) else {
            return;
        };
        let Some(index) = self.by_path(path) else {
            return;
        };
        let tab = &self.tabs[index];
        if !tab.doc.dirty()
            && tab
                .file
                .as_ref()
                .is_some_and(|(_, hash)| *hash == hit.file_hash)
        {
            self.select_directory_match(hit.range);
        } else {
            self.directory_task(
                ui,
                DirectoryAction::Jump {
                    id: tab.id,
                    snapshot: tab.doc.snapshot(),
                    hit: Box::new(hit),
                },
            );
        }
    }

    fn select_directory_match(&mut self, range: Range<usize>) {
        let tab = &mut self.tabs[self.active];
        tab.doc.select(range.start, range.end);
        tab.view.reveal = true;
        self.focus_editor = true;
        self.notice = self.locale.text(M::LocatedMatch).into();
    }

    pub(super) fn directory_complete(&mut self, serial: u64, outcome: DirectoryOutcome) {
        if serial != self.directory.generation.load(Ordering::Relaxed) {
            return;
        }
        match outcome {
            DirectoryOutcome::Scan(result) => {
                self.directory.scanning = false;
                match result {
                    Ok(results) => {
                        self.directory.status = None;
                        self.directory.results = Some(results);
                    }
                    Err(e) => self.directory.status = Some(Err(e)),
                }
            }
            DirectoryOutcome::Jump {
                id,
                revision,
                result,
            } => {
                let tab = &self.tabs[self.active];
                if tab.id != id {
                    return;
                }
                if tab.doc.revision() != revision {
                    self.notice = self.locale.text(M::DocumentChanged).into();
                    return;
                }
                match result {
                    Ok(Some(range)) => self.select_directory_match(range),
                    Ok(None) => self.notice = self.locale.text(M::StaleMatch).into(),
                    Err(e) => self.notice = self.locale.directory_error(&e),
                }
            }
        }
    }
}
