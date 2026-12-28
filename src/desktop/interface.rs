use super::{
    Editor, Panel, SearchOp, Target,
    commands::{self, Command},
    i18n::{InterfaceLanguage, Message as M},
    preview::{PreviewEvents, PreviewMode, PreviewState},
    settings::Mode,
    worker::Job,
};
use cpui::{Action, App, IconName, Key, Ui, Window};
use joytext::{
    document::{Encoding, Eol},
    syntax,
};
use std::sync::LazyLock;

impl Editor {
    fn preview_width(&self, window_width: f32, mode: PreviewMode) -> f32 {
        if mode == PreviewMode::Full {
            return window_width;
        }
        let span = (window_width - 5.0).max(1.0);
        (span * self.preview_fraction)
            .round()
            .clamp(180.0, (span - 180.0).max(180.0))
    }

    pub(super) fn toggle_preview(&mut self, ui: &mut Ui<'_>, mode: PreviewMode) {
        let previous = self.tabs[self.active].preview_mode;
        self.set_preview_mode(if previous == mode {
            PreviewMode::Source
        } else {
            mode
        });
        if previous != PreviewMode::Source {
            return;
        }
        let pane_width = self.preview_width(ui.window_size().0, mode);
        let tab = &mut self.tabs[self.active];
        let id = tab.id;
        let line = if self.prefs.preview_sync_scroll {
            tab.view.top_line()
        } else {
            0
        };
        let base = tab.file.as_ref().and_then(|(path, _)| path.parent());
        let Some(preview) = tab.preview.as_mut() else {
            return;
        };
        let job = preview.sync_document(ui, id, &tab.doc);
        let mut events = preview.prime_images(ui, mode, pane_width, base, line);
        self.submit_preview(ui, id, job, &mut events);
    }

    fn submit_preview(
        &mut self,
        ui: &Ui<'_>,
        active_tab_id: u64,
        pending_preview_job: Option<Job>,
        preview_events: &mut PreviewEvents,
    ) {
        if let Some(job) = pending_preview_job {
            self.submit(ui, job);
        }
        for (source, session) in preview_events.load_images.drain(..) {
            self.submit(
                ui,
                Job::LoadImage {
                    session,
                    id: active_tab_id,
                    source,
                    width: preview_events.image_width,
                },
            );
        }
    }

    fn menus(&mut self, ui: &mut Ui<'_>) {
        let locale = self.locale;
        let t = |key| locale.text(key);
        ui.row()
            .w_fill()
            .h(43)
            .px(10)
            .gap(8)
            .items_center()
            .children(|ui| {
                ui.key(locale, |ui| {
                    ui.menu_bar().children(|ui| {
                        ui.menu(t(M::File)).children(|ui| {
                            commands::items(ui, &commands::FILE[..2], locale);
                            ui.submenu(t(M::Recent)).children(|ui| {
                                let mut chosen = None;
                                if self.prefs.recent.is_empty() {
                                    ui.menu_item(t(M::NoRecent)).disabled(true);
                                }
                                for path in &self.prefs.recent {
                                    if ui
                                        .menu_item(super::file_name(path))
                                        .tooltip(path.display())
                                        .clicked()
                                    {
                                        chosen = Some(path.clone());
                                    }
                                }
                                if let Some(path) = chosen {
                                    self.open(ui, path);
                                }
                            });
                            ui.menu_separator();
                            commands::items(ui, &commands::FILE[2..5], locale);
                            ui.menu_separator();
                            commands::items(ui, &commands::FILE[5..6], locale);
                            ui.menu_separator();
                            commands::items(ui, &commands::FILE[6..], locale);
                        });
                        ui.menu(t(M::Edit)).children(|ui| {
                            commands::items(ui, &commands::EDIT[..6], locale);
                            ui.menu_separator();
                            commands::items(ui, &commands::EDIT[6..], locale);
                        });
                        ui.menu(t(M::Search))
                            .children(|ui| commands::items(ui, commands::SEARCH, locale));
                        ui.menu(t(M::Format)).children(|ui| {
                            static COMMON: LazyLock<Vec<&'static syntax::Language>> =
                                LazyLock::new(|| {
                                    syntax::COMMON_LANGUAGE_NAMES
                                        .iter()
                                        .filter_map(|name| syntax::by_name(name))
                                        .collect()
                                });
                            static GROUPS: LazyLock<
                                Vec<(&'static str, Vec<&'static syntax::Language>)>,
                            > = LazyLock::new(|| {
                                syntax::ALPHABET_GROUPS
                                    .iter()
                                    .map(|&(label, start, end)| {
                                        (label, syntax::languages_in_group(start, end))
                                    })
                                    .collect()
                            });
                            let tab = &mut self.tabs[self.active];
                            ui.submenu(t(M::Syntax)).children(|ui| {
                                if ui
                                    .menu_item(t(M::AutoSyntax))
                                    .checked(tab.language.is_none())
                                    .clicked()
                                {
                                    tab.language = None;
                                }
                                for language in [&syntax::PLAIN, &syntax::MARKDOWN] {
                                    if ui
                                        .menu_item(syntax_name(language, locale))
                                        .checked(tab.language == Some(language))
                                        .clicked()
                                    {
                                        tab.language = Some(language);
                                    }
                                }
                                if ui.menu_item(t(M::ChooseSyntax)).clicked() {
                                    self.syntax_query.clear();
                                    self.focus_syntax = true;
                                    ui.open_dialog("syntax-picker");
                                }
                                ui.menu_separator();
                                ui.submenu(t(M::CommonSyntax)).children(|ui| {
                                    for &language in COMMON.iter() {
                                        if ui
                                            .menu_item(language.name)
                                            .checked(tab.language == Some(language))
                                            .clicked()
                                        {
                                            tab.language = Some(language);
                                        }
                                    }
                                });
                                ui.menu_separator();
                                for (group_label, languages) in GROUPS.iter() {
                                    ui.submenu(*group_label).children(|ui| {
                                        for &language in languages {
                                            if ui
                                                .menu_item(language.name)
                                                .checked(tab.language == Some(language))
                                                .clicked()
                                            {
                                                tab.language = Some(language);
                                            }
                                        }
                                    });
                                }
                            });
                            ui.submenu(t(M::Encoding)).children(|ui| {
                                for enc in Encoding::ALL {
                                    if ui
                                        .menu_item(enc.label())
                                        .checked(enc == tab.doc.encoding())
                                        .clicked()
                                    {
                                        tab.doc.set_encoding(enc);
                                    }
                                }
                            });
                            ui.submenu(t(M::Eol)).children(|ui| {
                                for eol in [Eol::Lf, Eol::CrLf, Eol::Cr] {
                                    if ui
                                        .menu_item(eol.label())
                                        .checked(eol == tab.doc.eol())
                                        .clicked()
                                    {
                                        tab.doc.set_eol(eol);
                                        tab.view.reveal = true;
                                    }
                                }
                            });
                            ui.submenu(t(M::TabWidth)).children(|ui| {
                                for width in [2, 4, 8] {
                                    if ui
                                        .menu_item(locale.format(M::WidthColumns, &[&width]))
                                        .checked(width == self.prefs.tab_width)
                                        .clicked()
                                    {
                                        self.prefs.tab_width = width;
                                        self.tabs[self.active].view.reveal = true;
                                        self.persist_prefs();
                                    }
                                }
                            });
                        });
                        ui.menu(t(M::View)).children(|ui| {
                            ui.menu_item(t(M::Numbers))
                                .checked(self.prefs.numbers)
                                .action(Command::Numbers);
                            ui.menu_item(t(M::Wrap))
                                .checked(self.prefs.wrap)
                                .action(Command::Wrap);
                            ui.menu_separator();
                            let preview_mode = self.tabs[self.active].preview_mode;
                            ui.menu_item(t(M::MarkdownPreview))
                                .checked(preview_mode == PreviewMode::Split)
                                .action(Command::MarkdownPreview);
                            ui.menu_item(t(M::MarkdownPreviewOnly))
                                .checked(preview_mode == PreviewMode::Full)
                                .action(Command::MarkdownPreviewOnly);
                            ui.menu_separator();
                            ui.submenu(t(M::Appearance)).children(|ui| {
                                for (mode, title) in [
                                    (Mode::System, t(M::FollowSystem)),
                                    (Mode::Light, t(M::Light)),
                                    (Mode::Dark, t(M::Dark)),
                                ] {
                                    if ui
                                        .menu_item(title)
                                        .checked(mode == self.prefs.mode)
                                        .clicked()
                                    {
                                        self.prefs.mode = mode;
                                        ui.set_appearance(mode.into());
                                        self.persist_prefs();
                                    }
                                }
                            });
                            ui.submenu(t(M::InterfaceLanguage)).children(|ui| {
                                for choice in std::iter::once(InterfaceLanguage::System)
                                    .chain(InterfaceLanguage::ALL)
                                {
                                    if ui
                                        .menu_item(choice.name(locale))
                                        .checked(choice == self.prefs.language)
                                        .clicked()
                                    {
                                        self.set_interface_language(ui, choice);
                                    }
                                }
                            });
                            commands::items(ui, &commands::VIEW[4..], locale);
                            ui.submenu(t(M::OpenTabs)).children(|ui| {
                                let mut index = self.active;
                                for (i, tab) in self.tabs.iter().enumerate() {
                                    if ui
                                        .menu_item(tab.title(locale))
                                        .checked(i == self.active)
                                        .clicked()
                                    {
                                        index = i;
                                    }
                                }
                                if index != self.active {
                                    self.activate(index);
                                }
                            });
                        });
                        ui.menu(t(M::Help))
                            .children(|ui| commands::items(ui, commands::HELP, locale));
                    })
                });
                if ui.window_size().0 >= 720.0 {
                    let active_tab = &self.tabs[self.active];
                    let show_preview_btn = active_tab.language() == &syntax::MARKDOWN
                        || active_tab.preview_mode != PreviewMode::Source;
                    let preview_active = active_tab.preview_mode != PreviewMode::Source;
                    for (label, icon, cmd) in [
                        (t(M::OpenFile), IconName::FolderOpen, Command::Open),
                        (t(M::SaveFile), IconName::Save, Command::Save),
                        (t(M::SearchLabel), IconName::Search, Command::Find),
                    ] {
                        if ui
                            .button(label)
                            .icon(icon)
                            .icon_only()
                            .ghost()
                            .small()
                            .tooltip(label)
                            .clicked()
                        {
                            ui.trigger(cmd);
                        }
                    }
                    if show_preview_btn {
                        let label = t(M::MarkdownPreview);
                        let button = ui
                            .button(label)
                            .icon(IconName::SplitView)
                            .icon_only()
                            .small()
                            .tooltip(label);
                        let clicked = if preview_active {
                            button.outline().clicked()
                        } else {
                            button.ghost().clicked()
                        };
                        if clicked {
                            ui.trigger(Command::MarkdownPreview);
                        }
                    }
                    let prefs_label = t(M::Preferences);
                    if ui
                        .button(prefs_label)
                        .icon(IconName::Settings)
                        .icon_only()
                        .ghost()
                        .small()
                        .tooltip(prefs_label)
                        .clicked()
                    {
                        ui.trigger(Command::Preferences);
                    }
                }
            });
    }
    fn syntax_picker(&mut self, ui: &mut Ui<'_>) {
        if !ui.is_dialog_open("syntax-picker") {
            return;
        }
        static SORTED: LazyLock<Vec<&syntax::Language>> = LazyLock::new(syntax::sorted_languages);
        let locale = self.locale;
        let t = |key| locale.text(key);
        let focus = std::mem::take(&mut self.focus_syntax);
        let Some((choice, cancel)) =
            ui.dialog("syntax-picker")
                .title(t(M::Syntax))
                .children(|ui| {
                    let input = ui
                        .text_input(&mut self.syntax_query)
                        .placeholder(t(M::SearchSyntax))
                        .aria_label(t(M::SearchSyntax))
                        .response();
                    if focus {
                        ui.focus(&input);
                    }
                    let query = self.syntax_query.trim().to_ascii_lowercase();
                    let mut results = SORTED
                        .iter()
                        .copied()
                        .filter(|language| language.matches_query(&query))
                        .peekable();
                    let mut choice = input.submitted().then(|| results.peek().copied()).flatten();
                    ui.scroll().w_fill().h(200).children(|ui| {
                        if results.peek().is_none() {
                            ui.text(t(M::NoMatches)).muted();
                        }
                        for language in results {
                            ui.key(language.name, |ui| {
                                if ui.button(language.name).small().ghost().w_fill().clicked() {
                                    choice = Some(language);
                                }
                            });
                        }
                    });
                    let cancel = ui
                        .row()
                        .w_fill()
                        .justify_end()
                        .children(|ui| ui.button(t(M::Cancel)).clicked());
                    (choice, cancel)
                })
        else {
            return;
        };
        if let Some(language) = choice {
            self.tabs[self.active].language = Some(language);
        }
        if choice.is_some() || cancel {
            ui.close_dialog("syntax-picker");
            self.focus_editor = self.panel.is_none();
        }
    }

    fn tab_bar(&mut self, ui: &mut Ui<'_>) {
        let locale = self.locale;
        let t = |key| locale.text(key);
        let (_, bar) = ui
            .row()
            .w_fill()
            .h(39)
            .px(6)
            .gap(3)
            .items_center()
            .bg_muted()
            .children_with_response(|ui| {
                if ui
                    .button(t(M::NewTab))
                    .icon(IconName::Plus)
                    .icon_only()
                    .ghost()
                    .small()
                    .tooltip(t(M::NewTab))
                    .clicked()
                {
                    self.blank();
                }
                let mut selected = self.active;
                let mut closed = None;
                let labels: Vec<_> = self
                    .tabs
                    .iter()
                    .enumerate()
                    .map(|(i, t)| {
                        let title: String = t.title(locale).chars().take(32).collect();
                        (
                            i,
                            if t.doc.dirty() {
                                format!("● {title}")
                            } else {
                                title
                            },
                        )
                    })
                    .collect();
                ui.scroll().both_axes().w_fill().h(36).children(|ui| {
                    ui.tabs(&mut selected, &labels).line().closable(&mut closed);
                });
                if selected != self.active {
                    self.activate(selected);
                }
                if let Some(i) = closed {
                    self.closing = Some(Target::Tab(self.tabs[i].id));
                }
            });
        if bar.double_clicked() {
            self.blank();
        }
    }
    fn panel(&mut self, ui: &mut Ui<'_>, panel: Panel) {
        let locale = self.locale;
        let t = |key| locale.text(key);
        let mut close = false;
        let focus = std::mem::take(&mut self.focus_field);
        ui.column().w_fill().px(12).py(6).gap(5).children(|ui| {
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                if panel == Panel::Line {
                    ui.text(t(M::GoToLine)).text_sm();
                    let input = ui
                        .text_input(&mut self.goto)
                        .small()
                        .w(126)
                        .aria_label(t(M::LineNumber))
                        .response();
                    if focus {
                        ui.focus(&input);
                        ui.select_text(&input, 0..self.goto.len());
                    }
                    let clicked = ui.button(t(M::Jump)).primary().small().clicked();
                    if input.submitted() || clicked {
                        self.jump();
                    }
                    ui.spacer();
                } else {
                    let input = ui
                        .text_input(&mut self.query.pattern)
                        .small()
                        .icon(IconName::Search)
                        .placeholder(t(M::Query))
                        .aria_label(t(M::Query))
                        .response();
                    if focus {
                        ui.focus(&input);
                        ui.select_text(&input, 0..self.query.pattern.len());
                    }
                    let prev = ui.button(t(M::Previous)).small().clicked();
                    let next = ui.button(t(M::Next)).small().clicked();
                    if input.submitted() || prev || next {
                        self.search_action(
                            ui,
                            SearchOp::Find(!(prev || input.submitted() && ui.input().shift)),
                        );
                    }
                    if ui
                        .button(if panel == Panel::Find {
                            t(M::ShowReplace)
                        } else {
                            t(M::HideReplace)
                        })
                        .small()
                        .ghost()
                        .clicked()
                    {
                        self.panel = Some(if panel == Panel::Find {
                            Panel::Replace
                        } else {
                            Panel::Find
                        });
                    }
                }
                close = ui
                    .button(t(M::Close))
                    .icon(IconName::Close)
                    .icon_only()
                    .small()
                    .ghost()
                    .tooltip(t(M::ClosePanel))
                    .clicked();
            });
            if panel == Panel::Replace {
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    let input = ui
                        .text_input(&mut self.replacement)
                        .small()
                        .placeholder(t(M::Replacement))
                        .aria_label(t(M::Replacement))
                        .response();
                    let one = ui.button(t(M::ReplaceOne)).small().clicked();
                    let all = ui.button(t(M::ReplaceAll)).small().clicked();
                    if input.submitted() || one || all {
                        self.search_action(
                            ui,
                            if all {
                                SearchOp::ReplaceAll
                            } else {
                                SearchOp::ReplaceOne
                            },
                        );
                    }
                });
            }
            if panel != Panel::Line {
                ui.row().gap(14).items_center().children(|ui| {
                    ui.checkbox(&mut self.query.case_sensitive, t(M::MatchCase));
                    ui.checkbox(&mut self.query.whole_word, t(M::WholeWord));
                    ui.checkbox(&mut self.query.regex, t(M::Regex));
                });
            }
        });
        if close || ui.take_key(Key::Escape) {
            self.panel = None;
            self.focus_editor = true;
            self.stop_search();
        }
    }
    fn status(&self, ui: &mut Ui<'_>) {
        let locale = self.locale;
        let t = |key| locale.text(key);
        let tab = &self.tabs[self.active];
        let line = tab.doc.line_column(tab.doc.selection().caret).0 + 1;
        let lang = tab.language();
        let mut count = 0;
        let selected: usize = tab
            .doc
            .selections()
            .map(|s| {
                count += 1;
                s.range().len()
            })
            .sum();
        ui.row()
            .w_fill()
            .h(30)
            .px(12)
            .gap(14)
            .items_center()
            .bg_muted()
            .children(|ui| {
                let message = if self.saving.contains_key(&tab.id) {
                    t(M::Saving)
                } else if !self.opening.is_empty() {
                    t(M::Opening)
                } else if self.searching {
                    t(M::Searching)
                } else if !self.notice.is_empty() {
                    &self.notice
                } else if tab.doc.dirty() {
                    t(M::Unsaved)
                } else {
                    t(M::Ready)
                };
                ui.text(message)
                    .text_sm()
                    .w_fill()
                    .truncate()
                    .tooltip(message);
                if self.updater.pending()
                    && self.closing.is_none()
                    && ui.button(t(M::UpdateAvailable)).clicked()
                {
                    ui.open_dialog("updates");
                }
                if count > 1 {
                    ui.text(locale.format(M::CursorCount, &[&count])).text_sm();
                }
                if selected > 0 {
                    ui.text(locale.format(M::Selected, &[&selected])).text_sm();
                }
                ui.text(locale.format(M::Position, &[&line, &(tab.view.visual_col + 1)]))
                    .text_sm();
                if ui.window_size().0 >= 700.0 {
                    ui.text(syntax_name(lang, locale)).text_sm().muted();
                }
                ui.text(tab.doc.encoding().label()).text_sm().muted();
                ui.text(tab.doc.eol().label()).text_sm().muted();
            });
    }
}

fn syntax_name(language: &syntax::Language, locale: InterfaceLanguage) -> &'static str {
    if language == &syntax::PLAIN {
        locale.text(M::Plain)
    } else {
        language.name
    }
}

impl App for Editor {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        self.updater.poll(ui);
        self.expire_preview(ui);
        let completed: Vec<_> = self
            .worker
            .iter()
            .chain(&self.search_worker)
            .chain(&self.directory_worker)
            .chain(&self.preview_worker)
            .chain(&self.image_worker)
            .chain(&self.network_worker)
            .flat_map(|w| w.results.try_iter())
            .collect();
        for result in completed {
            self.complete(ui, result);
        }
        let paths = std::mem::take(&mut self.initial);
        for path in paths.into_iter().chain(ui.dropped_files().to_vec()) {
            self.open(ui, path);
        }
        self.dialog_results(ui);
        ui.column().fill().children(|ui| {
            self.menus(ui);
            self.tab_bar(ui);
            match self.panel {
                Some(Panel::Directory) => self.directory_panel(ui),
                Some(panel) => self.panel(ui, panel),
                None => {}
            }
            ui.separator();
            let locale = self.locale;
            let preview_mode = self.tabs[self.active].preview_mode;
            let focus = std::mem::take(&mut self.focus_editor);
            let mut pending_preview_job = None;
            let mut preview_events = PreviewEvents::default();
            let active_tab_id = self.tabs[self.active].id;

            match preview_mode {
                PreviewMode::Source => {
                    let tab = &mut self.tabs[self.active];
                    let language = tab.language();
                    let editor = ui.key(("document", tab.id), |ui| {
                        tab.view.show(
                            ui,
                            &mut tab.doc,
                            &self.prefs,
                            self.loaded_custom_font.as_deref(),
                            language,
                            focus,
                            locale.text(M::Editor),
                        )
                    });
                    ui.context_menu(&editor).children(|ui| {
                        commands::items(ui, &commands::EDIT[..6], locale);
                        ui.menu_separator();
                        commands::items(ui, &commands::SEARCH[..2], locale);
                    });
                }
                PreviewMode::Split => {
                    // CPUI stores the second pane in logical pixels. Persist only
                    // the user's fraction, excluding its five-pixel divider.
                    let span = (ui.window_size().0 - 5.0).max(1.0);
                    let wanted = self.preview_width(ui.window_size().0, PreviewMode::Split);
                    let mut preview_width = wanted;
                    let tab = &mut self.tabs[self.active];
                    let language = tab.language();
                    let prefs = &self.prefs;
                    let custom_font = self.loaded_custom_font.as_deref();
                    let prev_rev = tab.doc.revision();
                    let base_dir = tab
                        .file
                        .as_ref()
                        .and_then(|(path, _)| path.parent().map(std::path::Path::to_path_buf));
                    ui.resizable(&mut preview_width)
                        .size_second()
                        .min(180)
                        .min_rest(180)
                        .first(|ui| {
                            let editor = ui.key(("document", tab.id), |ui| {
                                tab.view.show(
                                    ui,
                                    &mut tab.doc,
                                    prefs,
                                    custom_font,
                                    language,
                                    focus,
                                    locale.text(M::Editor),
                                )
                            });
                            ui.context_menu(&editor).children(|ui| {
                                commands::items(ui, &commands::EDIT[..6], locale);
                                ui.menu_separator();
                                commands::items(ui, &commands::SEARCH[..2], locale);
                            });
                        })
                        .second(|ui| {
                            let doc_changed = tab.doc.revision() != prev_rev;
                            let top_line = tab.view.top_line();
                            let preview = tab
                                .preview
                                .get_or_insert_with(|| Box::new(PreviewState::default()));
                            pending_preview_job = preview.sync_document(ui, tab.id, &tab.doc);
                            preview_events = ui.key(("preview", tab.id), |ui| {
                                preview.show(
                                    ui,
                                    PreviewMode::Split,
                                    wanted,
                                    prefs,
                                    locale,
                                    base_dir.as_deref(),
                                    top_line,
                                    doc_changed,
                                )
                            });
                        });
                    if preview_width != wanted {
                        self.preview_fraction = (preview_width / span).clamp(0.0, 1.0);
                    }
                }
                PreviewMode::Full => {
                    let tab = &mut self.tabs[self.active];
                    let prefs = &self.prefs;
                    let top_line = tab.view.top_line();
                    let base_dir = tab
                        .file
                        .as_ref()
                        .and_then(|(path, _)| path.parent().map(std::path::Path::to_path_buf));
                    let preview = tab
                        .preview
                        .get_or_insert_with(|| Box::new(PreviewState::default()));
                    pending_preview_job = preview.sync_document(ui, tab.id, &tab.doc);
                    let pane_width = ui.window_size().0;
                    preview_events = ui.key(("preview", tab.id), |ui| {
                        preview.show(
                            ui,
                            PreviewMode::Full,
                            pane_width,
                            prefs,
                            locale,
                            base_dir.as_deref(),
                            top_line,
                            false,
                        )
                    });
                }
            }

            self.submit_preview(ui, active_tab_id, pending_preview_job, &mut preview_events);
            if let Some(line) = preview_events.scroll_editor_to {
                let tab = &mut self.tabs[self.active];
                let total = tab.doc.text().len_lines();
                tab.view.set_top_line(line, total);
                ui.request_repaint();
            }
            if let Some(action) = preview_events.action {
                self.handle_preview_action(ui, action);
            }
            self.status(ui);
        });
        if self.closing.is_none() {
            for &cmd in Command::all() {
                if ui.action(cmd) {
                    self.command(cmd, ui);
                }
            }
        }
        self.preferences_sheet(ui);
        self.syntax_picker(ui);
        self.help_dialog(ui);
        self.update_dialog(ui);
        self.close_flow(ui);
        self.sync_recovery(ui);
        self.sync_auto_save(ui);
        let t = &self.tabs[self.active];
        if self.search.as_ref().is_some_and(|cache| {
            cache.id != t.id || cache.revision != t.doc.revision() || cache.query != self.query
        }) {
            self.search = None;
        }
        ui.set_title(format_args!(
            "{}{} — JoyText",
            if t.doc.dirty() { "● " } else { "" },
            t.title(self.locale)
        ));
    }
    fn close_requested(&mut self, _: Window) -> bool {
        if self.updater.installing()
            || matches!(self.closing, Some(Target::Update | Target::Restart))
        {
            return false;
        }
        if self.tabs.iter().any(|t| t.doc.dirty())
            || !self.saving.is_empty()
            || self.save_dialog.is_some()
        {
            self.closing = Some(Target::Window);
            false
        } else {
            self.sync_session();
            true
        }
    }
}
