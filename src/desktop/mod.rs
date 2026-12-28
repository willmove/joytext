mod clipboard;
mod commands;
mod directory;
mod help;
pub(crate) mod i18n;
mod interface;
mod line;
mod preferences;
mod preview;
mod preview_image;
mod recovery;
mod settings;
#[cfg(test)]
mod tests;
mod updater;
mod view;
mod worker;

use commands::Command;
use cpui::{Color, FileDialog, FileDialogOutcome, Keymap, Options, Theme, Ui};
use i18n::{InterfaceLanguage, Message as M};
use joytext::{
    document::Document,
    search::{Matches, Query},
    storage::{self, Expected, Fingerprint},
    syntax::{self, Language},
};
use preview::{PreviewAction, PreviewMode, PreviewState};
use recovery::{Draft, Recovery, Restored};
use settings::Settings;
use std::{
    borrow::Cow,
    cell::Cell,
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use view::View;
use worker::{Completion, Job, SearchOp, SearchTask, Worker};

struct Tab {
    id: u64,
    name: String,
    file: Option<(PathBuf, Fingerprint)>,
    doc: Document,
    view: View,
    language: Option<&'static Language>,
    recovery: Option<(PathBuf, u64)>,
    dirty_since: Option<(u64, Instant)>,
    auto_save_attempted: Option<u64>,
    preview_mode: PreviewMode,
    preview: Option<Box<PreviewState>>,
}

impl Tab {
    fn title(&self, locale: InterfaceLanguage) -> Cow<'_, str> {
        if self.name.is_empty() {
            Cow::Owned(locale.format(M::Untitled, &[&self.id]).to_string())
        } else {
            Cow::Borrowed(&self.name)
        }
    }

    fn language(&self) -> &'static Language {
        self.language
            .unwrap_or_else(|| syntax::detect(self.file.as_ref().map(|(path, _)| path.as_path())))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Tab(u64),
    Window,
    Update,
    Restart,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Panel {
    Find,
    Replace,
    Line,
    Directory,
}

struct SearchCache {
    id: u64,
    revision: u64,
    query: Query,
    matches: Arc<Matches>,
    current: Option<usize>,
}
const BACKGROUND_SEARCH_BYTES: usize = 1 << 20;

pub struct Editor {
    tabs: Vec<Tab>,
    active: usize,
    next_id: u64,
    prefs: Settings,
    locale: InterfaceLanguage,
    config: Option<PathBuf>,
    recovery: Option<Recovery>,
    notice: String,
    focus_editor: bool,
    focus_field: bool,
    panel: Option<Panel>,
    query: Query,
    replacement: String,
    goto: String,
    search: Option<SearchCache>,
    initial: Vec<PathBuf>,
    worker: Option<Worker>,
    search_worker: Option<Worker>,
    directory_worker: Option<Worker>,
    preview_worker: Option<Worker>,
    image_worker: Option<Worker>,
    network_worker: Option<Worker>,
    preview_fraction: f32,
    recent_preview: Option<(u64, Instant, Box<PreviewState>)>,
    directory: directory::DirectoryPanel,
    search_generation: Arc<AtomicU64>,
    searching: bool,
    opening: HashSet<PathBuf>,
    saving: HashMap<u64, PathBuf>,
    save_dialog: Option<u64>,
    closing: Option<Target>,
    prompt: Option<u64>,
    discarded: Vec<(u64, u64)>,
    help: Option<Command>,
    markdown_topic: help::MarkdownTopic,
    syntax_query: String,
    focus_syntax: bool,
    loaded_custom_font: Option<String>,
    /// Whether the window opened with reserve fonts because no system font could.
    reserve_fonts: bool,
    pending_session_active: Option<PathBuf>,
    preferences: preferences::PreferencesState,
    updater: updater::Updater,
    restart: Rc<Cell<Option<std::process::Command>>>,
}

/// The folder of the settings: `JOYTEXT_CONFIG_DIR`, else the system's for `joytext`.
pub(crate) fn config_dir() -> Option<PathBuf> {
    std::env::var_os("JOYTEXT_CONFIG_DIR")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .or_else(|| dirs::config_dir().map(|p| p.join("joytext")))
}

/// The interface language before there is an editor: the saved one, else the system's.
pub(crate) fn interface_language() -> InterfaceLanguage {
    config_dir()
        .and_then(|dir| Settings::read(&dir).ok())
        .map_or_else(
            || InterfaceLanguage::System.resolve(),
            |settings| settings.language.resolve(),
        )
}

impl Editor {
    pub fn startup(files: Vec<PathBuf>) -> (Self, Options) {
        Self::startup_with_dir(config_dir(), files)
    }
    pub fn language(&self) -> InterfaceLanguage {
        self.locale
    }
    fn startup_with_dir(dir: Option<PathBuf>, mut files: Vec<PathBuf>) -> (Self, Options) {
        let system = InterfaceLanguage::System.resolve();
        let mut notice = String::new();
        let prefs = dir
            .as_deref()
            .map(Settings::read)
            .transpose()
            .unwrap_or_else(|e| {
                notice = system.format(M::ReadSettings, &[&e]).to_string();
                None
            })
            .unwrap_or_default();
        let locale = prefs.language.resolve();
        let mut keymap = commands::keymap();
        if let Some(dir) = &dir {
            match fs::read_to_string(dir.join("keymap.conf")) {
                Ok(text) => {
                    let (map, warnings) = keymap.with_overrides::<Command>(&text);
                    keymap = map;
                    if let Some(warning) = warnings.first() {
                        notice = locale.format(M::KeymapWarning, &[warning]).to_string();
                    }
                }
                Err(e) if e.kind() != io::ErrorKind::NotFound => {
                    notice = locale.format(M::ReadKeymap, &[&e]).to_string()
                }
                _ => {}
            }
        }
        let (fonts, loaded_custom_font, reserve) = prefs.startup_font_set(locale);
        let mut pending_session_active = None;
        if files.is_empty() && prefs.restore_session {
            let active_path = prefs.session_files.get(prefs.session_active).cloned();
            files = prefs
                .session_files
                .iter()
                .filter(|path| path.is_file())
                .cloned()
                .collect();
            pending_session_active = active_path
                .filter(|path| path.is_file())
                .map(|path| storage::resolve(&path).unwrap_or(path));
        }
        let options = Options::new("JoyText")
            .size(1060, 710)
            .min_size(560, 360)
            .locale(locale.cpui())
            .appearance(prefs.mode.into())
            .fonts(fonts)
            .keymap(keymap)
            .themes(
                Theme::light().with_accent(Color::hex(0x176e71)),
                Theme::dark().with_accent(Color::hex(0x72c9c1)),
            );
        let icon = cpui::Bitmap::from_png(include_bytes!("../../assets/joytext-window.png"))
            .expect("the bundled JoyText window icon must be a valid PNG");
        #[cfg(target_os = "linux")]
        let options = options.app_id("io.github.willmove.joytext");
        let options = options.icon(icon);
        let mut app = Self::new(prefs, dir, files, notice);
        app.loaded_custom_font = loaded_custom_font;
        app.reserve_fonts = reserve;
        app.pending_session_active = pending_session_active;
        #[cfg(windows)]
        let update_error = crate::update::cleanup();
        #[cfg(not(windows))]
        let update_error = None;
        app.updater =
            updater::Updater::startup(crate::update::Installation::detect(), update_error);
        if app.prefs.crash_recovery {
            app.restore_recovery();
        }
        // Last, so that it stays ahead of the messages recovery leaves.
        if reserve {
            let text = locale.text(M::ReserveFont);
            app.notice = if app.notice.is_empty() {
                text.to_owned()
            } else {
                format!("{text} · {}", app.notice)
            };
        }
        (app, options)
    }
    pub fn restart_handle(&self) -> Rc<Cell<Option<std::process::Command>>> {
        Rc::clone(&self.restart)
    }
    fn new(
        prefs: Settings,
        config: Option<PathBuf>,
        initial: Vec<PathBuf>,
        notice: String,
    ) -> Self {
        let mut app = Self {
            tabs: vec![],
            active: 0,
            next_id: 1,
            locale: prefs.language.resolve(),
            prefs,
            config,
            recovery: None,
            notice,
            focus_editor: true,
            focus_field: false,
            panel: None,
            query: Query::default(),
            replacement: String::new(),
            goto: String::new(),
            search: None,
            initial,
            worker: None,
            search_worker: None,
            directory_worker: None,
            preview_worker: None,
            image_worker: None,
            network_worker: None,
            preview_fraction: 0.5,
            recent_preview: None,
            directory: directory::DirectoryPanel::default(),
            search_generation: Arc::default(),
            searching: false,
            opening: HashSet::new(),
            saving: HashMap::new(),
            save_dialog: None,
            closing: None,
            prompt: None,
            discarded: vec![],
            help: None,
            markdown_topic: help::MarkdownTopic::default(),
            syntax_query: String::new(),
            focus_syntax: false,
            loaded_custom_font: None,
            reserve_fonts: false,
            pending_session_active: None,
            preferences: preferences::PreferencesState::default(),
            updater: updater::Updater::default(),
            restart: Rc::default(),
        };
        app.blank();
        app
    }
    fn blank(&mut self) {
        let id = self.next_id;
        self.next_id += 1;
        let doc = Document::blank(
            self.prefs.default_encoding,
            self.prefs.default_eol.resolve(),
        );
        self.tabs.push(Tab {
            id,
            name: String::new(),
            file: None,
            doc,
            view: View::default(),
            language: None,
            recovery: None,
            dirty_since: None,
            auto_save_attempted: None,
            preview_mode: PreviewMode::Source,
            preview: None,
        });
        self.activate(self.tabs.len() - 1);
    }
    fn activate(&mut self, index: usize) {
        self.active = index;
        self.focus_editor = true;
        self.search = None;
        self.stop_search();
        self.sync_session();
    }
    fn restore_recovery(&mut self) {
        let Some(config) = &self.config else { return };
        let (recovery, drafts, errors) = match Recovery::open(config) {
            Ok(result) => result,
            Err(e) => {
                self.notice = self.locale.format(M::ReadRecovery, &[&e]).to_string();
                return;
            }
        };
        self.recovery = Some(recovery);
        let count = drafts.len();
        if count > 0 {
            self.tabs.clear();
        }
        for Restored {
            path,
            mut name,
            mut original,
            document,
        } in drafts
        {
            if original
                .as_ref()
                .is_some_and(|(p, _)| self.by_path(p).is_some())
            {
                original = None;
                let label = self.locale.format(M::RecoveryCopy, &[&name]).to_string();
                name = label;
            }
            let id = self.next_id;
            self.next_id += 1;
            let mut view = View::default();
            view.reveal = true;
            self.tabs.push(Tab {
                id,
                name,
                file: original,
                recovery: Some((path, document.revision())),
                doc: document,
                view,
                language: None,
                dirty_since: None,
                auto_save_attempted: None,
                preview_mode: PreviewMode::Source,
                preview: None,
            });
        }
        if count > 0 {
            self.notice = self.locale.format(M::Recovered, &[&count]).to_string();
        }
        if errors > 0 {
            self.notice = self
                .locale
                .format(M::RecoveryErrors, &[&count, &errors])
                .to_string();
        }
    }
    fn sync_recovery(&mut self, ui: &Ui<'_>) {
        if !self.prefs.crash_recovery {
            return;
        }
        let Some(recovery) = &mut self.recovery else {
            return;
        };
        if let Some(error) = recovery.error() {
            self.notice = self
                .locale
                .format(M::WriteRecovery, &[&self.locale.storage_error(&error)])
                .to_string();
        }
        let waker = ui.waker();
        for tab in &mut self.tabs {
            if !tab.doc.dirty() {
                if let Some((path, _)) = tab.recovery.take() {
                    recovery.queue(&waker, path, None);
                }
                continue;
            }
            let revision = tab.doc.revision();
            let (path, last) = tab
                .recovery
                .get_or_insert_with(|| (recovery.allocate(), u64::MAX));
            if *last != revision {
                *last = revision;
                recovery.queue(
                    &waker,
                    path.clone(),
                    Some(Draft {
                        name: tab.name.clone(),
                        original: tab.file.clone(),
                        snapshot: tab.doc.snapshot(),
                    }),
                );
            }
        }
    }
    fn set_crash_recovery(&mut self, ui: &Ui<'_>, enabled: bool) {
        self.prefs.crash_recovery = enabled;
        self.persist_prefs();
        if enabled {
            if self.recovery.is_none()
                && let Some(config) = &self.config
            {
                match Recovery::open(config) {
                    Ok((recovery, _, _)) => self.recovery = Some(recovery),
                    Err(e) => {
                        self.notice = self.locale.format(M::ReadRecovery, &[&e]).to_string();
                    }
                }
            }
        } else if let Some(mut recovery) = self.recovery.take() {
            let waker = ui.waker();
            for tab in &mut self.tabs {
                if let Some((path, _)) = tab.recovery.take() {
                    recovery.queue(&waker, path, None);
                }
            }
            drop(recovery);
        }
    }
    fn set_interface_language(&mut self, ui: &mut Ui<'_>, choice: InterfaceLanguage) {
        if choice == self.prefs.language {
            return;
        }
        self.prefs.language = choice;
        self.locale = choice.resolve();
        ui.set_locale(self.locale.cpui());
        self.notice.clear();
        self.focus_editor = self.panel.is_none() && !ui.is_dialog_open("preferences");
        self.persist_prefs();
    }
    fn apply_keymap(&mut self, ui: &mut Ui<'_>, keymap: Keymap) {
        ui.set_keymap(keymap.clone());
        if let Some(dir) = &self.config
            && let Err(e) = settings::write_keymap(dir, &keymap)
        {
            self.notice = self.locale.format(M::WriteKeymap, &[&e]).to_string();
        }
    }
    fn sync_session(&mut self) {
        if !self.prefs.restore_session || !self.initial.is_empty() || !self.opening.is_empty() {
            return;
        }
        let mut files = Vec::new();
        let mut active_index = 0;
        for (i, tab) in self.tabs.iter().enumerate() {
            if let Some((path, _)) = &tab.file {
                if i == self.active {
                    active_index = files.len();
                }
                files.push(path.clone());
            }
        }
        if self.prefs.session_files != files || self.prefs.session_active != active_index {
            self.prefs.session_files = files;
            self.prefs.session_active = active_index;
            self.persist_prefs();
        }
    }
    fn sync_auto_save(&mut self, ui: &mut Ui<'_>) {
        if !self.prefs.auto_save || self.closing.is_some() || self.save_dialog.is_some() {
            for tab in &mut self.tabs {
                tab.dirty_since = None;
            }
            return;
        }
        let interval = Duration::from_secs(u64::from(self.prefs.auto_save_interval));
        let now = Instant::now();
        let mut next_wake: Option<Duration> = None;
        let mut due = Vec::new();
        for tab in &mut self.tabs {
            if !tab.doc.dirty() || tab.file.is_none() {
                tab.dirty_since = None;
                tab.auto_save_attempted = None;
                continue;
            }
            if self.saving.contains_key(&tab.id) {
                continue;
            }
            let rev = tab.doc.revision();
            if tab.auto_save_attempted == Some(rev) {
                continue;
            }
            let started = match tab.dirty_since {
                Some((_, started)) => started,
                None => {
                    tab.dirty_since = Some((rev, now));
                    now
                }
            };
            let elapsed = now.saturating_duration_since(started);
            if elapsed >= interval {
                tab.auto_save_attempted = Some(rev);
                tab.dirty_since = None;
                let (path, hash) = tab.file.clone().unwrap();
                due.push((tab.id, path, hash));
            } else {
                let remaining = interval - elapsed;
                next_wake = Some(next_wake.map_or(remaining, |cur| cur.min(remaining)));
            }
        }
        for (id, path, hash) in due {
            self.write(ui, id, path, Expected::Original(hash), false);
        }
        if let Some(delay) = next_wake {
            ui.request_repaint_after(delay);
        }
    }
    fn reset_all_preferences(&mut self, ui: &mut Ui<'_>) {
        let recent = std::mem::take(&mut self.prefs.recent);
        self.prefs = Settings {
            recent,
            ..Settings::default()
        };
        self.locale = self.prefs.language.resolve();
        ui.set_locale(self.locale.cpui());
        ui.set_appearance(self.prefs.mode.into());
        self.preferences.custom_font_draft.clear();
        self.apply_keymap(ui, commands::keymap());
        self.set_crash_recovery(ui, true);
        self.tabs[self.active].view.reveal = true;
        self.persist_prefs();
    }
    fn prepare_restart(&mut self) -> bool {
        let exe = match self.updater.restart_exe() {
            Ok(exe) => exe,
            Err(error) => {
                self.notice = self.locale.format(M::RestartFailed, &[&error]).to_string();
                return false;
            }
        };
        let mut command = std::process::Command::new(exe);
        for tab in &self.tabs {
            if let Some((path, _)) = &tab.file {
                command.arg(path);
            }
        }
        self.restart.set(Some(command));
        true
    }
    fn stop_search(&mut self) {
        self.search_generation.fetch_add(1, Ordering::Relaxed);
        self.searching = false;
    }
    fn persist_prefs(&mut self) {
        if let Some(dir) = &self.config
            && let Err(e) = self.prefs.write(dir)
        {
            self.notice = self.locale.format(M::WriteSettings, &[&e]).to_string();
        }
    }
    fn remember(&mut self, path: PathBuf) {
        self.prefs.remember(path);
        self.persist_prefs();
    }
    fn by_id(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }
    fn by_path(&self, path: &Path) -> Option<usize> {
        self.tabs
            .iter()
            .position(|t| t.file.as_ref().is_some_and(|(p, _)| p == path))
    }
    fn submit(&mut self, ui: &Ui<'_>, job: Job) -> bool {
        let slot = match &job {
            Job::Search(_) => &mut self.search_worker,
            Job::Directory(_) => &mut self.directory_worker,
            // A slow host must not delay edits, local assets or math rendering.
            Job::LoadImage {
                source: preview_image::PreviewImage::Remote(_),
                ..
            } => &mut self.network_worker,
            Job::LoadImage { .. } => &mut self.image_worker,
            Job::Preview(_) => &mut self.preview_worker,
            _ => &mut self.worker,
        };
        let worker = slot.get_or_insert_with(|| match &job {
            Job::LoadImage {
                source: preview_image::PreviewImage::Remote(_),
                ..
            } => Worker::pool(ui.waker(), 4),
            Job::LoadImage { .. } => Worker::pool(ui.waker(), 2),
            _ => Worker::start(ui.waker()),
        });
        if !worker.submit(job) {
            self.notice = self.locale.text(M::BackgroundInterrupted).into();
            *slot = None;
            return false;
        }
        true
    }
    fn open(&mut self, ui: &Ui<'_>, path: PathBuf) {
        let path = match storage::resolve(&path) {
            Ok(path) => path,
            Err(e) => {
                self.notice = self
                    .locale
                    .format(
                        M::OpenFailed,
                        &[&path.display(), &self.locale.storage_error(&e)],
                    )
                    .to_string();
                return;
            }
        };
        self.open_resolved(ui, path);
    }
    fn open_resolved(&mut self, ui: &Ui<'_>, path: PathBuf) {
        if let Some(index) = self.by_path(&path) {
            self.activate(index);
            return;
        }
        if self.opening.contains(&path) || self.saving.values().any(|p| p == &path) {
            return;
        }
        if self.submit(ui, Job::Open(path.clone())) {
            self.opening.insert(path);
        }
    }
    fn open_dialog(&self, ui: &mut Ui<'_>) {
        let mut dialog = FileDialog::open_files().title(self.locale.text(M::OpenTextFile));
        if let Some((path, _)) = &self.tabs[self.active].file
            && let Some(dir) = path.parent()
        {
            dialog = dialog.directory(dir);
        }
        ui.show_file_dialog("open", dialog);
    }
    fn request_save(&mut self, ui: &mut Ui<'_>, id: u64, save_as: bool) {
        let Some(index) = self.by_id(id) else { return };
        if self.saving.contains_key(&id) || self.save_dialog.is_some() {
            return;
        }
        let tab = &self.tabs[index];
        if !save_as && let Some((path, hash)) = tab.file.clone() {
            self.write(ui, id, path, Expected::Original(hash), true);
        } else {
            let name = if tab.file.is_some() {
                tab.name.clone()
            } else {
                format!("{}.txt", tab.title(self.locale))
            };
            let mut dialog = FileDialog::save_file()
                .title(self.locale.text(M::SaveTextFile))
                .file_name(name);
            if let Some((path, _)) = &tab.file
                && let Some(dir) = path.parent()
            {
                dialog = dialog.directory(dir);
            }
            self.save_dialog = Some(id);
            ui.show_file_dialog("save-as", dialog);
        }
    }
    fn write(
        &mut self,
        ui: &Ui<'_>,
        id: u64,
        path: PathBuf,
        expected: Expected,
        apply_save_format: bool,
    ) {
        let Some(index) = self.by_id(id) else { return };
        if self.by_path(&path).is_some_and(|other| other != index)
            || self.saving.values().any(|p| p == &path)
            || self.opening.contains(&path)
        {
            self.notice = self.locale.text(M::PathInUse).into();
            self.cancel_close();
            return;
        }
        if apply_save_format {
            if self.prefs.trim_trailing_on_save {
                self.tabs[index].doc.trim_line_ends();
            }
            if self.prefs.insert_final_newline {
                self.tabs[index].doc.ensure_final_newline();
            }
        }
        let snapshot = self.tabs[index].doc.snapshot();
        if self.submit(
            ui,
            Job::Save {
                id,
                path: path.clone(),
                expected,
                snapshot,
            },
        ) {
            self.saving.insert(id, path);
        } else {
            self.cancel_close();
        }
    }
    fn dialog_results(&mut self, ui: &mut Ui<'_>) {
        self.directory_dialog_result(ui);
        self.font_dialog_result(ui);
        match ui.file_dialog_outcome("open") {
            Some(FileDialogOutcome::Chosen(paths)) => {
                for p in paths.iter().cloned() {
                    self.open(ui, p);
                }
            }
            Some(FileDialogOutcome::Unavailable) => {
                self.notice = self.locale.text(M::OpenDialogUnavailable).into()
            }
            _ => {}
        }
        if let Some(id) = self.save_dialog
            && let Some(outcome) = ui.file_dialog_outcome("save-as")
        {
            self.save_dialog = None;
            match outcome {
                FileDialogOutcome::Chosen(paths) if !paths.is_empty() => {
                    match storage::resolve(&paths[0]) {
                        Ok(path) => {
                            let original = self
                                .tabs
                                .iter()
                                .find(|t| t.id == id)
                                .and_then(|t| t.file.as_ref())
                                .filter(|(p, _)| p == &path);
                            let expected = if let Some((_, hash)) = original {
                                Expected::Original(*hash)
                            } else if path.exists() {
                                Expected::ConfirmedOverwrite
                            } else {
                                Expected::New
                            };
                            self.write(ui, id, path, expected, true);
                        }
                        Err(e) => {
                            self.notice = self
                                .locale
                                .format(M::InvalidSavePath, &[&self.locale.storage_error(&e)])
                                .to_string();
                            self.cancel_close();
                        }
                    }
                }
                FileDialogOutcome::Unavailable => {
                    self.notice = self.locale.text(M::SaveDialogUnavailable).into();
                    self.cancel_close();
                }
                _ => self.cancel_close(),
            }
        }
    }
    fn complete(&mut self, ui: &Ui<'_>, outcome: Completion) {
        match outcome {
            Completion::Opened(path, result) => {
                self.opening.remove(&path);
                match result {
                    Err(err) => {
                        self.directory.take_jump(&path);
                        self.notice = self
                            .locale
                            .format(
                                M::OpenFailed,
                                &[&path.display(), &self.locale.storage_error(&err)],
                            )
                            .to_string();
                    }
                    Ok(loaded) => {
                        if let Some(index) = self.by_path(&loaded.path) {
                            self.activate(index);
                            self.finish_directory_open(ui, &loaded.path);
                        } else {
                            let reuse = self.tabs.len() == 1
                                && self.tabs[0].file.is_none()
                                && !self.tabs[0].doc.dirty()
                                && self.tabs[0].doc.revision() == 0
                                && self.save_dialog.is_none()
                                && self.saving.is_empty();
                            let id = self.next_id;
                            self.next_id += 1;
                            let tab = Tab {
                                id,
                                name: file_name(&loaded.path),
                                doc: loaded.document,
                                view: View::default(),
                                language: None,
                                file: Some((loaded.path.clone(), loaded.fingerprint)),
                                recovery: None,
                                dirty_since: None,
                                auto_save_attempted: None,
                                preview_mode: PreviewMode::Source,
                                preview: None,
                            };
                            if reuse {
                                self.tabs[0] = tab;
                            } else {
                                self.tabs.push(tab);
                            }
                            self.activate(self.tabs.len() - 1);
                            self.notice.clear();
                            self.remember(loaded.path.clone());
                            self.finish_directory_open(ui, &loaded.path);
                        }
                    }
                }
                if self.opening.is_empty()
                    && self.initial.is_empty()
                    && let Some(target) = self.pending_session_active.take()
                    && let Some(index) = self.by_path(&target)
                {
                    self.activate(index);
                }
            }
            Completion::Saved {
                id,
                path,
                revision,
                result,
            } => {
                self.saving.remove(&id);
                match result {
                    Err(e) => {
                        self.notice = self
                            .locale
                            .format(M::SaveFailed, &[&self.locale.storage_error(&e)])
                            .to_string();
                        self.cancel_close();
                    }
                    Ok(hash) => {
                        if let Some(i) = self.by_id(id) {
                            let tab = &mut self.tabs[i];
                            tab.doc.mark_saved(revision);
                            tab.name = file_name(&path);
                            tab.file = Some((path.clone(), hash));
                            tab.dirty_since = None;
                            tab.auto_save_attempted = None;
                            if let Some((_, last)) = &mut tab.recovery {
                                *last = u64::MAX;
                            }
                            self.notice = self.locale.format(M::Saved, &[&tab.name]).to_string();
                            self.remember(path);
                            self.sync_session();
                        }
                    }
                }
            }
            Completion::Searched {
                task,
                result,
                updated,
            } => {
                if task.serial != self.search_generation.load(Ordering::Relaxed) {
                    return;
                }
                self.searching = false;
                let tab = &mut self.tabs[self.active];
                if task.id != tab.id
                    || task.snapshot.revision != tab.doc.revision()
                    || task.query != self.query
                    || (!matches!(task.op, SearchOp::Find(_))
                        && task.replacement != self.replacement)
                    || (task.op == SearchOp::ReplaceOne
                        && task.snapshot.selection != tab.doc.selection())
                {
                    self.notice = self.locale.text(M::SearchChanged).into();
                    return;
                }
                match result {
                    Err(e) => self.notice = self.locale.search_error(&e),
                    Ok(matches) => {
                        if task.op == SearchOp::ReplaceAll {
                            if let Some(text) = updated {
                                tab.doc.replace_buffer(text);
                            }
                            self.notice = self
                                .locale
                                .format(M::Replaced, &[&matches.len()])
                                .to_string();
                            tab.view.reveal = true;
                            self.search = None;
                        } else {
                            self.search = Some(SearchCache {
                                id: tab.id,
                                revision: tab.doc.revision(),
                                query: task.query,
                                matches,
                                current: None,
                            });
                            self.apply_search(ui, task.op);
                        }
                    }
                }
            }
            Completion::Directory { serial, outcome } => self.directory_complete(serial, outcome),
            Completion::Preview {
                id,
                revision,
                serial,
                document,
            } => {
                if let Some(i) = self.by_id(id) {
                    let tab = &mut self.tabs[i];
                    if let Some(preview) = tab.preview.as_deref_mut() {
                        preview.apply_parsed(tab.doc.revision(), revision, serial, document);
                    }
                }
            }
            Completion::ImageLoaded {
                id,
                source,
                bitmap,
                session,
            } => {
                if session.strong_count() > 0
                    && let Some(i) = self.by_id(id)
                    && let Some(preview) = self.tabs[i].preview.as_deref_mut()
                {
                    preview.apply_image(source, bitmap);
                }
            }
        }
    }
    fn cancel_close(&mut self) {
        self.closing = None;
        self.prompt = None;
        self.discarded.clear();
    }
    fn remove(&mut self, ui: &Ui<'_>, id: u64) {
        let Some(i) = self.by_id(id) else { return };
        let active = self.tabs[self.active].id;
        let tab = self.tabs.remove(i);
        if self
            .recent_preview
            .as_ref()
            .is_some_and(|(cached, ..)| *cached == id)
        {
            self.recent_preview = None;
        }
        if let Some(recovery) = &mut self.recovery
            && let Some((path, _)) = tab.recovery
        {
            recovery.queue(&ui.waker(), path, None);
        }
        if self.tabs.is_empty() {
            self.blank();
        } else {
            self.activate(self.by_id(active).unwrap_or(i.min(self.tabs.len() - 1)));
        }
    }
    fn close_flow(&mut self, ui: &mut Ui<'_>) {
        let Some(target) = self.closing else { return };
        if self.save_dialog.is_some() || self.updater.installing() {
            return;
        }
        if match target {
            Target::Window => !self.saving.is_empty(),
            Target::Update | Target::Restart => !self.saving.is_empty() || !self.opening.is_empty(),
            Target::Tab(id) => self.saving.contains_key(&id),
        } {
            return;
        }
        let needs_save = self.tabs.iter().find(|t| {
            (match target {
                Target::Tab(id) => id == t.id,
                Target::Window | Target::Update | Target::Restart => true,
            }) && t.doc.dirty()
                && !self.discarded.contains(&(t.id, t.doc.revision()))
        });
        let Some(tab) = needs_save else {
            self.cancel_close();
            match target {
                Target::Window | Target::Update | Target::Restart => {
                    if target == Target::Update && !self.install_update(ui) {
                        return;
                    }
                    if target == Target::Restart && !self.prepare_restart() {
                        return;
                    }
                    self.sync_session();
                    if let Some(mut recovery) = self.recovery.take() {
                        let waker = ui.waker();
                        for tab in &mut self.tabs {
                            if let Some((path, _)) = tab.recovery.take() {
                                recovery.queue(&waker, path, None);
                            }
                        }
                        drop(recovery);
                    }
                    ui.close_window();
                }
                Target::Tab(id) => self.remove(ui, id),
            }
            return;
        };
        let id = tab.id;
        if self.prompt != Some(id) {
            ui.open_dialog("unsaved");
            self.prompt = Some(id);
        }
        let choice = ui
            .dialog("unsaved")
            .title(self.locale.text(M::ConfirmSave))
            .children(|ui| {
                ui.text(
                    self.locale
                        .format(M::UnsavedFile, &[&tab.title(self.locale)]),
                );
                ui.row().w_fill().justify_end().gap(8).children(|ui| {
                    if ui.button(self.locale.text(M::Cancel)).clicked() {
                        Some(0)
                    } else if ui.button(self.locale.text(M::Discard)).clicked() {
                        Some(1)
                    } else if ui.button(self.locale.text(M::Save)).primary().clicked() {
                        Some(2)
                    } else {
                        None
                    }
                })
            })
            .flatten();
        if let Some(choice) = choice {
            ui.close_dialog("unsaved");
            self.prompt = None;
            match choice {
                1 => self.discarded.push((id, tab.doc.revision())),
                2 => self.request_save(ui, id, false),
                _ => self.cancel_close(),
            }
            ui.request_repaint();
        } else if !ui.is_dialog_open("unsaved") {
            self.cancel_close();
        }
    }
    fn show_panel(&mut self, panel: Panel) {
        if self.panel == Some(Panel::Directory) {
            self.directory.cancel();
        }
        self.panel = Some(panel);
        self.focus_field = true;
        self.focus_editor = false;
        let doc = &self.tabs[self.active].doc;
        if panel == Panel::Line {
            self.goto = (doc.line_column(doc.selection().caret).0 + 1).to_string();
        } else if !doc.selection().range().is_empty() && doc.selection().range().len() <= 1024 {
            let selected = doc.selected_text();
            if !selected.contains(['\r', '\n']) {
                self.query.pattern = selected;
            }
        }
    }
    fn search_action(&mut self, ui: &Ui<'_>, op: SearchOp) {
        self.stop_search();
        if self.query.pattern.is_empty() {
            if self.panel.is_none() {
                self.show_panel(Panel::Find);
            }
            self.notice = self.locale.text(M::EnterQuery).into();
            return;
        }
        let tab = &self.tabs[self.active];
        let cached = self.search.as_ref().filter(|c| {
            c.id == tab.id && c.revision == tab.doc.revision() && c.query == self.query
        });
        if tab.doc.text().len_bytes() >= BACKGROUND_SEARCH_BYTES
            && (cached.is_none() || op == SearchOp::ReplaceAll)
        {
            let task = SearchTask {
                id: tab.id,
                serial: self.search_generation.load(Ordering::Relaxed),
                generation: self.search_generation.clone(),
                snapshot: tab.doc.snapshot(),
                query: self.query.clone(),
                replacement: self.replacement.clone(),
                op,
                cached: cached.map(|c| c.matches.clone()),
            };
            self.searching = self.submit(ui, Job::Search(Box::new(task)));
            return;
        }
        if cached.is_none() {
            match Matches::build(&tab.doc, &self.query) {
                Ok(matches) => {
                    self.search = Some(SearchCache {
                        id: tab.id,
                        revision: tab.doc.revision(),
                        query: self.query.clone(),
                        matches: Arc::new(matches),
                        current: None,
                    })
                }
                Err(e) => {
                    self.search = None;
                    self.notice = self.locale.search_error(&e);
                    return;
                }
            }
        }
        self.apply_search(ui, op);
    }
    fn find_ready(&mut self, forward: bool) {
        let cache = self.search.as_mut().unwrap();
        let tab = &mut self.tabs[self.active];
        let repeat = cache
            .current
            .is_some_and(|i| cache.matches.char_range(&tab.doc, i) == tab.doc.selection().range());
        if let Some(index) = cache.matches.locate(&tab.doc, forward, repeat) {
            let range = cache.matches.char_range(&tab.doc, index);
            tab.doc.select(range.start, range.end);
            cache.current = Some(index);
            tab.view.reveal = true;
            self.notice = self
                .locale
                .format(M::MatchIndex, &[&(index + 1), &cache.matches.len()])
                .to_string();
        } else {
            self.notice = self.locale.text(M::NoMatches).into();
        }
    }
    fn apply_search(&mut self, ui: &Ui<'_>, op: SearchOp) {
        if let SearchOp::Find(forward) = op {
            self.find_ready(forward);
            return;
        }
        let cache = self.search.as_mut().unwrap();
        let tab = &mut self.tabs[self.active];
        if op == SearchOp::ReplaceAll {
            let n = cache.matches.len();
            cache.matches.replace_all(&mut tab.doc, &self.replacement);
            self.notice = self.locale.format(M::Replaced, &[&n]).to_string();
        } else if let Some(index) = cache.matches.exact(&tab.doc)
            && (!tab.doc.selection().range().is_empty() || cache.current == Some(index))
        {
            let text = cache.matches.replacement(index, &self.replacement);
            let empty = tab.doc.selection().range().is_empty();
            let at_end = tab.doc.selection().caret == tab.doc.text().len_chars();
            let value = tab.doc.eol().normalize(&text);
            tab.doc.replace(tab.doc.selection().range(), &value);
            if empty && !at_end {
                tab.doc
                    .move_to(tab.doc.boundary(tab.doc.selection().caret, true), false);
            }
            self.search = None;
            self.search_action(ui, SearchOp::Find(true));
        } else {
            self.find_ready(true);
        }
        self.tabs[self.active].view.reveal = true;
    }
    fn jump(&mut self) {
        let tab = &mut self.tabs[self.active];
        match self.goto.trim().parse::<usize>() {
            Ok(n) if n > 0 && n <= tab.doc.text().len_lines() => {
                tab.doc.move_to(tab.doc.at_line_column(n - 1, 0), false);
                tab.view.reveal = true;
                self.panel = None;
                self.focus_editor = true;
                self.notice.clear();
            }
            _ => {
                self.notice = self
                    .locale
                    .format(M::InvalidLine, &[&tab.doc.text().len_lines()])
                    .to_string()
            }
        }
    }
    fn expire_preview(&mut self, ui: &mut Ui<'_>) {
        if let Some((id, at, preview)) = &self.recent_preview {
            let ttl = Duration::from_secs(120).saturating_sub(at.elapsed());
            let tab = &self.tabs[self.active];
            if ttl.is_zero() || (*id == tab.id && tab.doc.revision() != preview.revision) {
                self.recent_preview = None;
            } else {
                ui.request_repaint_after(ttl);
            }
        }
    }
    fn set_preview_mode(&mut self, mode: PreviewMode) {
        let tab = &mut self.tabs[self.active];
        if tab.preview_mode == mode {
            return;
        }
        tab.preview_mode = mode;
        if mode == PreviewMode::Source {
            if let Some(mut preview) = tab.preview.take() {
                preview.suspend();
                // Keep at most one modest-sized document while viewing source.
                self.recent_preview = (preview.initialized
                    && preview.doc.source_bytes <= 256 * 1024)
                    .then(|| (tab.id, Instant::now(), preview));
            }
            self.focus_editor = self.panel.is_none();
        } else {
            if tab.preview.is_none() {
                let cached = self.recent_preview.take().filter(|(id, _, preview)| {
                    *id == tab.id && preview.revision == tab.doc.revision()
                });
                tab.preview = Some(cached.map(|(_, _, p)| p).unwrap_or_default());
            }
            if mode == PreviewMode::Split {
                self.focus_editor = self.panel.is_none();
            }
        }
    }
    fn handle_preview_action(&mut self, ui: &mut Ui<'_>, action: PreviewAction) {
        match action {
            PreviewAction::SetMode(mode) => self.set_preview_mode(mode),
            PreviewAction::ToggleSyncScroll => {
                self.prefs.preview_sync_scroll = !self.prefs.preview_sync_scroll;
                self.persist_prefs();
            }
            PreviewAction::CopyCode(code) => {
                clipboard::copy(ui, code);
                self.notice = self.locale.text(M::CodeCopied).into();
            }
            PreviewAction::ToggleTask { range, checked } => {
                let tab = &mut self.tabs[self.active];
                let rope = tab.doc.text();
                if range.end <= rope.len_bytes() && range.len() == 3 {
                    let start_char = rope.byte_to_char(range.start);
                    let end_char = rope.byte_to_char(range.end);
                    let current: String = rope.slice(start_char..end_char).chars().collect();
                    if matches!(current.as_str(), "[ ]" | "[x]" | "[X]") {
                        let replacement = if checked { "[ ]" } else { "[x]" };
                        tab.doc.replace(start_char..end_char, replacement);
                        tab.view.reveal = true;
                    }
                }
            }
            PreviewAction::OpenLink(target) => self.open_preview_link(ui, &target),
        }
        ui.request_repaint();
    }
    fn open_preview_link(&mut self, ui: &mut Ui<'_>, target: &str) {
        let trimmed = target.trim();
        if trimmed.is_empty() {
            return;
        }
        if let Some(fragment) = trimmed.strip_prefix('#') {
            if let Some(preview) = self.tabs[self.active].preview.as_deref_mut() {
                if let Some(block) = preview.doc.anchor_block(fragment) {
                    preview.pending_jump = Some(block);
                } else {
                    self.notice = self
                        .locale
                        .format(M::AnchorNotFound, &[&fragment])
                        .to_string();
                }
            }
            return;
        }
        if preview::is_safe_external_url(trimmed) {
            if let Err(error) = open::that_detached(trimmed) {
                self.notice = self
                    .locale
                    .format(M::OpenFailed, &[&trimmed, &error])
                    .to_string();
            }
            return;
        }
        if preview::has_url_scheme(trimmed) {
            return;
        }
        let path_part = trimmed.split(['#', '?']).next().unwrap_or(trimmed);
        let decoded = preview::decode_percent(path_part);
        let candidate = Path::new(decoded.as_ref());
        let resolved = if candidate.is_absolute() {
            Some(candidate.to_path_buf())
        } else {
            self.tabs[self.active]
                .file
                .as_ref()
                .and_then(|(file, _)| file.parent())
                .map(|dir| dir.join(candidate))
        };
        let Some(path) = resolved.filter(|path| path.is_file()) else {
            self.notice = self.locale.format(M::LinkNotFound, &[&trimmed]).to_string();
            return;
        };
        let external = path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| {
                ext.eq_ignore_ascii_case("pdf")
                    || preview::is_image_extension(&ext.to_ascii_lowercase())
            });
        if external {
            if let Err(error) = open::that_detached(&path) {
                self.notice = self
                    .locale
                    .format(M::OpenFailed, &[&path.display(), &error])
                    .to_string();
            }
        } else {
            self.open(ui, path);
        }
    }
    fn command(&mut self, cmd: Command, ui: &mut Ui<'_>) {
        use Command::*;
        let tab = &mut self.tabs[self.active];
        let id = tab.id;
        let full_preview = tab.preview_mode == PreviewMode::Full;
        match cmd {
            New => self.blank(),
            Open => self.open_dialog(ui),
            Save | SaveAs => self.request_save(ui, id, cmd == SaveAs),
            Close => self.closing = Some(Target::Tab(id)),
            Preferences => self.open_preferences(ui),
            Quit => self.closing = Some(Target::Window),
            NextTab | PreviousTab => {
                let n = self.tabs.len();
                self.activate((self.active + if cmd == NextTab { 1 } else { n - 1 }) % n);
            }
            Find | Replace | GoTo => {
                if full_preview {
                    self.set_preview_mode(PreviewMode::Split);
                }
                self.show_panel(match cmd {
                    Find => Panel::Find,
                    Replace => Panel::Replace,
                    _ => Panel::Line,
                });
            }
            FindInDirectory => self.show_directory(),
            Next | Previous => {
                if full_preview {
                    self.set_preview_mode(PreviewMode::Split);
                }
                self.search_action(ui, SearchOp::Find(cmd == Next));
            }
            Help | MarkdownHelp | About => {
                self.help = Some(cmd);
                ui.open_dialog("help");
            }
            CheckUpdates => self.show_updates(ui),
            MarkdownPreview => self.toggle_preview(ui, PreviewMode::Split),
            MarkdownPreviewOnly => self.toggle_preview(ui, PreviewMode::Full),
            CaretAbove | CaretBelow => {
                if full_preview {
                    return;
                }
                let language = tab.language();
                tab.view.add_caret(
                    &mut tab.doc,
                    language,
                    if cmd == CaretAbove { -1 } else { 1 },
                );
                self.focus_editor = true;
            }
            Numbers | Wrap | ZoomIn | ZoomOut | ZoomReset => {
                match cmd {
                    Numbers => self.prefs.numbers = !self.prefs.numbers,
                    Wrap => self.prefs.wrap = !self.prefs.wrap,
                    ZoomIn => {
                        self.prefs.font_size =
                            (self.prefs.font_size + 1).min(settings::FONT_SIZE_MAX)
                    }
                    ZoomOut => {
                        self.prefs.font_size =
                            (self.prefs.font_size - 1).max(settings::FONT_SIZE_MIN)
                    }
                    _ => self.prefs.font_size = settings::FONT_SIZE_DEFAULT,
                }
                tab.view.reveal = true;
                self.persist_prefs();
            }
            _ => {
                if full_preview {
                    return;
                }
                match cmd {
                    Undo => tab.doc.undo(),
                    Redo => tab.doc.redo(),
                    Copy | Cut => {
                        let text = tab.doc.clipboard_selection();
                        if !text.is_empty() {
                            clipboard::copy(ui, text);
                            if cmd == Cut {
                                tab.doc.insert("");
                            }
                        }
                    }
                    Paste => {
                        if let Some(text) = clipboard::text(ui) {
                            tab.doc.insert(&text);
                        }
                    }
                    SelectAll => tab.doc.select(0, tab.doc.text().len_chars()),
                    Duplicate => tab.doc.duplicate_line(),
                    Trim => tab.doc.trim_line_ends(),
                    Upper | Lower => tab.doc.change_case(cmd == Upper),
                    _ => unreachable!(),
                }
                tab.view.reveal = true;
                self.focus_editor = true;
            }
        }
        ui.request_repaint();
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}
