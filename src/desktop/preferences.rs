use super::{
    Editor, Target,
    commands::{self, Command},
    i18n::{InterfaceLanguage, Message as M},
    settings::{
        self, AUTO_SAVE_MAX, AUTO_SAVE_MIN, DefaultEol, FONT_SIZE_DEFAULT, FONT_SIZE_MAX,
        FONT_SIZE_MIN, FONT_WEIGHTS, FontPreset, LINE_HEIGHT_DEFAULT, LINE_HEIGHT_MAX,
        LINE_HEIGHT_MIN, Mode, PARAGRAPH_SPACING_MAX,
    },
};
use cpui::{
    Action, FileDialog, FileDialogOutcome, FontError, IconName, Key, KeymapProblem, Scrollbar,
    Shortcut, Ui,
};
use joytext::document::Encoding;
use std::{sync::mpsc, thread};

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub(super) enum PrefsTab {
    #[default]
    General,
    Typography,
    Shortcuts,
    SaveRestore,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum FontFeedback {
    Applied,
    RestartRequired,
    NotFound(String),
    Unsupported(String),
    PickerUnavailable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ShortcutFeedback {
    Saved,
    ResetAll,
    Invalid(String),
    Reassigned {
        key: String,
        from: Command,
        to: Command,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SaveFeedback {
    RecentCleared,
    PreferencesReset,
}

#[derive(Default)]
pub(super) struct PreferencesState {
    pub(super) tab: PrefsTab,
    pub(super) custom_font_draft: String,
    font_feedback: Option<FontFeedback>,
    pub(super) detected_fonts: Option<Vec<String>>,
    font_scan: Option<mpsc::Receiver<Vec<String>>>,
    pub(super) shortcut_query: String,
    pub(super) recording: Option<Command>,
    pub(super) manual_shortcut: String,
    shortcut_feedback: Option<ShortcutFeedback>,
    save_feedback: Option<SaveFeedback>,
}

impl Editor {
    pub(super) fn open_preferences(&mut self, ui: &mut Ui<'_>) {
        self.preferences.custom_font_draft = self.prefs.font_family.clone();
        self.preferences.font_feedback = self
            .prefs
            .font_restart_needed(self.loaded_custom_font.as_deref())
            .then_some(FontFeedback::RestartRequired);
        self.preferences.recording = None;
        self.preferences.manual_shortcut.clear();
        self.preferences.shortcut_feedback = None;
        self.preferences.save_feedback = None;
        ui.open_dialog("preferences");
    }

    pub(super) fn font_dialog_result(&mut self, ui: &mut Ui<'_>) {
        let Some(outcome) = ui.file_dialog_outcome("font-file") else {
            return;
        };
        match outcome {
            FileDialogOutcome::Chosen(paths) if !paths.is_empty() => {
                let path = paths[0].to_string_lossy().into_owned();
                self.preferences.custom_font_draft = path;
                self.apply_custom_font();
                ui.request_repaint();
            }
            FileDialogOutcome::Unavailable => {
                self.preferences.font_feedback = Some(FontFeedback::PickerUnavailable);
            }
            _ => {}
        }
    }

    fn poll_font_scan(&mut self, ui: &Ui<'_>) {
        if self.preferences.detected_fonts.is_none() && self.preferences.font_scan.is_none() {
            let (send, recv) = mpsc::channel();
            let waker = ui.waker();
            if thread::Builder::new()
                .name("joytext-fonts".into())
                .spawn(move || {
                    let _ = send.send(settings::discover_installed_fonts());
                    waker.wake();
                })
                .is_ok()
            {
                self.preferences.font_scan = Some(recv);
            } else {
                self.preferences.detected_fonts = Some(Vec::new());
            }
        }
        if let Some(rx) = &self.preferences.font_scan {
            match rx.try_recv() {
                Ok(fonts) => {
                    self.preferences.detected_fonts = Some(fonts);
                    self.preferences.font_scan = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.preferences.detected_fonts = Some(Vec::new());
                    self.preferences.font_scan = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
    }

    fn apply_custom_font(&mut self) {
        let input = self.preferences.custom_font_draft.trim().to_owned();
        if input.is_empty() {
            self.prefs.font_family.clear();
            self.prefs.font_preset = FontPreset::Monospace;
            self.preferences.font_feedback = Some(FontFeedback::Applied);
            self.persist_prefs();
            self.tabs[self.active].view.reveal = true;
            return;
        }
        let spec = settings::font_spec_from_input(&input);
        match spec.check() {
            Ok(()) => {
                self.prefs.font_family = input;
                self.prefs.font_preset = FontPreset::Custom;
                self.persist_prefs();
                self.tabs[self.active].view.reveal = true;
                self.preferences.font_feedback = if self
                    .prefs
                    .font_restart_needed(self.loaded_custom_font.as_deref())
                {
                    Some(FontFeedback::RestartRequired)
                } else {
                    Some(FontFeedback::Applied)
                };
            }
            Err(FontError::NotFound) => {
                self.preferences.font_feedback = Some(FontFeedback::NotFound(input));
            }
            // No system font opened at startup: by name they answer with files that cannot be
            // opened either, so a name is as good as absent. A file path still works.
            Err(_) if self.reserve_fonts && !std::path::Path::new(&input).is_file() => {
                self.preferences.font_feedback = Some(FontFeedback::NotFound(input));
            }
            Err(_) => {
                self.preferences.font_feedback = Some(FontFeedback::Unsupported(input));
            }
        }
    }

    fn assign_shortcut(&mut self, ui: &mut Ui<'_>, cmd: Command, shortcut: Shortcut) {
        let Some(text) = shortcut.to_text() else {
            self.preferences.shortcut_feedback =
                Some(ShortcutFeedback::Invalid(shortcut.to_string()));
            return;
        };
        let line = format!("{} = {text}", cmd.name());
        let (updated, problems) = ui.keymap().with_overrides::<Command>(&line);
        self.apply_keymap(ui, updated);
        let moved = problems.into_iter().find_map(|problem| match problem {
            KeymapProblem::Taken { other, .. } => {
                commands::by_name(other).filter(|&from| from != cmd)
            }
            _ => None,
        });
        self.preferences.shortcut_feedback = Some(match moved {
            Some(from) => ShortcutFeedback::Reassigned {
                key: shortcut.to_string(),
                from,
                to: cmd,
            },
            None => ShortcutFeedback::Saved,
        });
        self.preferences.recording = None;
        self.preferences.manual_shortcut.clear();
    }

    fn clear_shortcut(&mut self, ui: &mut Ui<'_>, cmd: Command) {
        let line = format!("{} =", cmd.name());
        let (updated, _) = ui.keymap().with_overrides::<Command>(&line);
        self.apply_keymap(ui, updated);
        self.preferences.shortcut_feedback = Some(ShortcutFeedback::Saved);
        if self.preferences.recording == Some(cmd) {
            self.preferences.recording = None;
            self.preferences.manual_shortcut.clear();
        }
    }

    fn reset_shortcut(&mut self, ui: &mut Ui<'_>, cmd: Command) {
        let defaults = commands::keymap();
        let keys: Vec<String> = defaults.keys(cmd).filter_map(Shortcut::to_text).collect();
        let line = if keys.is_empty() {
            format!("{} =", cmd.name())
        } else {
            format!("{} = {}", cmd.name(), keys.join(", "))
        };
        let (updated, problems) = ui.keymap().with_overrides::<Command>(&line);
        self.apply_keymap(ui, updated);
        let moved = problems.into_iter().find_map(|problem| match problem {
            KeymapProblem::Taken { key, other, .. } => commands::by_name(other)
                .filter(|&from| from != cmd)
                .map(|from| {
                    let display =
                        Shortcut::parse(&key).map_or(key, |shortcut| shortcut.to_string());
                    (display, from)
                }),
            _ => None,
        });
        self.preferences.shortcut_feedback = Some(match moved {
            Some((key, from)) => ShortcutFeedback::Reassigned { key, from, to: cmd },
            None => ShortcutFeedback::Saved,
        });
        if self.preferences.recording == Some(cmd) {
            self.preferences.recording = None;
            self.preferences.manual_shortcut.clear();
        }
    }

    pub(super) fn preferences_sheet(&mut self, ui: &mut Ui<'_>) {
        if !ui.is_dialog_open("preferences") {
            self.preferences.recording = None;
            return;
        }
        // Pressing Escape while recording cancels recording without closing the sheet.
        if self.preferences.recording.is_some() && ui.take_key(Key::Escape) {
            self.preferences.recording = None;
            self.preferences.manual_shortcut.clear();
            ui.request_repaint();
        }
        if self.preferences.tab == PrefsTab::Typography {
            self.poll_font_scan(ui);
        }
        let locale = self.locale;
        let t = |key| locale.text(key);
        let close = ui
            .sheet("preferences")
            .title(t(M::Preferences))
            .size(620)
            .children(|ui| {
                ui.tabs(
                    &mut self.preferences.tab,
                    &[
                        (PrefsTab::General, t(M::PrefsGeneral)),
                        (PrefsTab::Typography, t(M::PrefsTypography)),
                        (PrefsTab::Shortcuts, t(M::PrefsShortcuts)),
                        (PrefsTab::SaveRestore, t(M::PrefsSaveRestore)),
                    ],
                );
                if self.preferences.tab != PrefsTab::Shortcuts {
                    self.preferences.recording = None;
                }
                let tab = self.preferences.tab;
                let mut restart_requested = false;
                ui.key(tab, |ui| {
                    ui.scroll()
                        .fill()
                        .gap(10)
                        .scrollbar(Scrollbar::Auto)
                        .scrollbar_gutter()
                        .children(|ui| match tab {
                            PrefsTab::General => self.prefs_general_tab(ui),
                            PrefsTab::Typography => {
                                restart_requested = self.prefs_typography_tab(ui);
                            }
                            PrefsTab::Shortcuts => self.prefs_shortcuts_tab(ui),
                            PrefsTab::SaveRestore => self.prefs_save_restore_tab(ui),
                        });
                });
                ui.separator();
                let done = ui
                    .row()
                    .w_fill()
                    .justify_end()
                    .children(|ui| ui.button(t(M::Done)).primary().clicked());
                (done, restart_requested)
            });

        match close {
            Some((done, restart_requested)) => {
                if restart_requested {
                    ui.close_dialog("preferences");
                    self.preferences.recording = None;
                    self.closing = Some(Target::Restart);
                    ui.request_repaint();
                } else if done {
                    ui.close_dialog("preferences");
                    self.preferences.recording = None;
                    self.focus_editor = self.panel.is_none();
                }
            }
            None => {
                self.preferences.recording = None;
                self.focus_editor = self.panel.is_none();
            }
        }
    }

    fn prefs_general_tab(&mut self, ui: &mut Ui<'_>) {
        let locale = self.locale;
        let t = |key| locale.text(key);

        ui.text(t(M::SectionInterface)).font_semibold();

        let lang_options: Vec<(InterfaceLanguage, &str)> =
            std::iter::once(InterfaceLanguage::System)
                .chain(InterfaceLanguage::ALL)
                .map(|choice| (choice, choice.name(locale)))
                .collect();
        let mut language = self.prefs.language;
        ui.row().w_fill().items_center().gap(12).children(|ui| {
            ui.text(t(M::InterfaceLanguage)).w_fill();
            if ui
                .select(&mut language, &lang_options)
                .w(210)
                .aria_label(t(M::InterfaceLanguage))
                .changed()
            {
                self.set_interface_language(ui, language);
            }
        });

        let mode_options = [
            (Mode::System, t(M::FollowSystem)),
            (Mode::Light, t(M::Light)),
            (Mode::Dark, t(M::Dark)),
        ];
        let mut mode = self.prefs.mode;
        ui.row().w_fill().items_center().gap(12).children(|ui| {
            ui.text(t(M::Appearance)).w_fill();
            if ui
                .select(&mut mode, &mode_options)
                .w(210)
                .aria_label(t(M::Appearance))
                .changed()
            {
                self.prefs.mode = mode;
                ui.set_appearance(mode.into());
                self.persist_prefs();
            }
        });

        ui.separator();
        ui.text(t(M::SectionEditor)).font_semibold();

        if ui.switch(&mut self.prefs.numbers, t(M::Numbers)).changed() {
            self.tabs[self.active].view.reveal = true;
            self.persist_prefs();
        }
        if ui.switch(&mut self.prefs.wrap, t(M::Wrap)).changed() {
            self.tabs[self.active].view.reveal = true;
            self.persist_prefs();
        }

        let mut tab_width = self.prefs.tab_width;
        ui.row().w_fill().items_center().gap(12).children(|ui| {
            ui.text(t(M::TabWidth)).w_fill();
            if ui
                .number_input(&mut tab_width, 1..=16)
                .w(120)
                .aria_label(t(M::TabWidth))
                .changed()
            {
                self.prefs.tab_width = tab_width;
                self.tabs[self.active].view.reveal = true;
                self.persist_prefs();
            }
        });
    }

    fn prefs_typography_tab(&mut self, ui: &mut Ui<'_>) -> bool {
        let locale = self.locale;
        let t = |key| locale.text(key);
        let mut restart_requested = false;

        ui.text(t(M::SectionFont)).font_semibold();

        let preset_options = [
            (FontPreset::Monospace, t(M::FontMonospace)),
            (FontPreset::SansSerif, t(M::FontSansSerif)),
            (FontPreset::Serif, t(M::FontSerif)),
            (FontPreset::Custom, t(M::FontCustom)),
        ];
        let mut preset = self.prefs.font_preset;
        ui.row().w_fill().items_center().gap(12).children(|ui| {
            ui.text(t(M::FontStyle)).w_fill();
            if ui
                .select(&mut preset, &preset_options)
                .w(210)
                .aria_label(t(M::FontStyle))
                .changed()
            {
                self.prefs.font_preset = preset;
                if preset != FontPreset::Custom {
                    self.preferences.font_feedback = None;
                } else if self.prefs.font_family.is_empty()
                    && !self.preferences.custom_font_draft.trim().is_empty()
                {
                    self.apply_custom_font();
                } else if self
                    .prefs
                    .font_restart_needed(self.loaded_custom_font.as_deref())
                {
                    self.preferences.font_feedback = Some(FontFeedback::RestartRequired);
                }
                self.tabs[self.active].view.reveal = true;
                self.persist_prefs();
            }
        });

        if self.prefs.font_preset == FontPreset::Custom {
            ui.column().w_fill().gap(8).children(|ui| {
                ui.text(t(M::InstalledFonts)).text_sm().muted();
                if let Some(fonts) = self.preferences.detected_fonts.clone() {
                    if !fonts.is_empty() {
                        let options: Vec<(String, String)> = fonts
                            .iter()
                            .map(|name| (name.clone(), name.clone()))
                            .collect();
                        let mut picked = self.preferences.custom_font_draft.clone();
                        if ui
                            .combobox(&mut picked, &options)
                            .placeholder(t(M::SelectFont))
                            .aria_label(t(M::InstalledFonts))
                            .w_fill()
                            .changed()
                        {
                            self.preferences.custom_font_draft = picked;
                            self.apply_custom_font();
                        }
                    }
                } else {
                    ui.row().gap(8).items_center().children(|ui| {
                        ui.spinner();
                        ui.text(t(M::ScanningFonts)).text_sm().muted();
                    });
                }

                ui.text(t(M::CustomFont)).text_sm().muted();
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    let input = ui
                        .text_input(&mut self.preferences.custom_font_draft)
                        .small()
                        .placeholder(t(M::CustomFontPlaceholder))
                        .aria_label(t(M::CustomFont))
                        .w_fill()
                        .response();
                    let apply = ui.button(t(M::ApplyFont)).small().primary().clicked();
                    if input.submitted() || apply {
                        self.apply_custom_font();
                    }
                    if ui.button(t(M::BrowseFontFile)).small().outline().clicked() {
                        let dialog = FileDialog::open_file()
                            .title(t(M::ChooseFontFileTitle))
                            .filter("Fonts", &["ttf", "otf", "ttc", "otc"]);
                        ui.show_file_dialog("font-file", dialog);
                    }
                });

                if let Some(feedback) = &self.preferences.font_feedback {
                    match feedback {
                        FontFeedback::Applied => {
                            ui.alert(t(M::FontApplied)).success();
                        }
                        FontFeedback::RestartRequired => {
                            ui.alert(t(M::FontRestartNotice)).primary();
                            ui.row().w_fill().justify_end().children(|ui| {
                                if ui.button(t(M::RestartNow)).small().primary().clicked() {
                                    restart_requested = true;
                                }
                            });
                        }
                        FontFeedback::NotFound(name) => {
                            ui.alert(locale.format(M::FontNotFound, &[name])).danger();
                        }
                        FontFeedback::Unsupported(name) => {
                            ui.alert(locale.format(M::FontUnsupported, &[name]))
                                .danger();
                        }
                        FontFeedback::PickerUnavailable => {
                            ui.alert(t(M::FontDialogUnavailable)).warning();
                        }
                    }
                }
            });
        }

        let mut font_size = self.prefs.font_size;
        ui.row().w_fill().items_center().gap(10).children(|ui| {
            ui.text(t(M::FontSize)).w(130);
            let slid = ui
                .slider(&mut font_size, FONT_SIZE_MIN..=FONT_SIZE_MAX)
                .step(1)
                .aria_label(t(M::FontSize))
                .changed();
            let typed = ui
                .number_input(&mut font_size, FONT_SIZE_MIN..=FONT_SIZE_MAX)
                .w(96)
                .aria_label(t(M::FontSize))
                .changed();
            ui.text("px").text_sm().muted();
            if slid || typed {
                self.prefs.font_size = font_size;
                self.tabs[self.active].view.reveal = true;
                self.persist_prefs();
            }
        });

        let weight_options = [
            (FONT_WEIGHTS[0], t(M::WeightLight)),
            (FONT_WEIGHTS[1], t(M::WeightNormal)),
            (FONT_WEIGHTS[2], t(M::WeightMedium)),
            (FONT_WEIGHTS[3], t(M::WeightSemiBold)),
            (FONT_WEIGHTS[4], t(M::WeightBold)),
        ];
        let mut weight = self.prefs.font_weight;
        ui.row().w_fill().items_center().gap(12).children(|ui| {
            ui.text(t(M::FontWeight)).w_fill();
            if ui
                .select(&mut weight, &weight_options)
                .w(210)
                .aria_label(t(M::FontWeight))
                .changed()
            {
                self.prefs.font_weight = weight;
                self.persist_prefs();
            }
        });

        ui.separator();
        ui.text(t(M::SectionSpacing)).font_semibold();

        let mut line_height = self.prefs.line_height;
        ui.row().w_fill().items_center().gap(10).children(|ui| {
            ui.text(t(M::LineSpacing)).w(130);
            let slid = ui
                .slider(&mut line_height, LINE_HEIGHT_MIN..=LINE_HEIGHT_MAX)
                .step(0.05)
                .aria_label(t(M::LineSpacing))
                .changed();
            let typed = ui
                .number_input(&mut line_height, LINE_HEIGHT_MIN..=LINE_HEIGHT_MAX)
                .step(0.05)
                .decimals(2)
                .w(96)
                .aria_label(t(M::LineSpacing))
                .changed();
            ui.text("×").text_sm().muted();
            if slid || typed {
                self.prefs.line_height = settings::sanitize_line_height(line_height);
                self.tabs[self.active].view.reveal = true;
                self.persist_prefs();
            }
        });

        let mut paragraph_spacing = self.prefs.paragraph_spacing;
        ui.row().w_fill().items_center().gap(10).children(|ui| {
            ui.text(t(M::ParagraphSpacing)).w(130);
            let slid = ui
                .slider(&mut paragraph_spacing, 0..=PARAGRAPH_SPACING_MAX)
                .step(1)
                .aria_label(t(M::ParagraphSpacing))
                .changed();
            let typed = ui
                .number_input(&mut paragraph_spacing, 0..=PARAGRAPH_SPACING_MAX)
                .w(96)
                .aria_label(t(M::ParagraphSpacing))
                .changed();
            ui.text("px").text_sm().muted();
            if slid || typed {
                self.prefs.paragraph_spacing = paragraph_spacing;
                self.tabs[self.active].view.reveal = true;
                self.persist_prefs();
            }
        });

        ui.text(t(M::SpacingHint)).w_fill().text_sm().muted();

        ui.row().w_fill().justify_end().children(|ui| {
            if ui.button(t(M::ResetTypography)).small().outline().clicked() {
                self.prefs.font_preset = FontPreset::Monospace;
                self.prefs.font_family.clear();
                self.prefs.font_size = FONT_SIZE_DEFAULT;
                self.prefs.font_weight = 400;
                self.prefs.line_height = LINE_HEIGHT_DEFAULT;
                self.prefs.paragraph_spacing = 0;
                self.preferences.custom_font_draft.clear();
                self.preferences.font_feedback = None;
                self.tabs[self.active].view.reveal = true;
                self.persist_prefs();
            }
        });

        restart_requested
    }

    fn prefs_shortcuts_tab(&mut self, ui: &mut Ui<'_>) {
        let locale = self.locale;
        let t = |key| locale.text(key);

        let custom_any = commands::has_custom_bindings(ui.keymap());
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            ui.text_input(&mut self.preferences.shortcut_query)
                .small()
                .icon(IconName::Search)
                .placeholder(t(M::SearchShortcuts))
                .aria_label(t(M::SearchShortcuts))
                .w_fill();
            if ui
                .button(t(M::ShortcutResetAll))
                .small()
                .outline()
                .disabled(!custom_any)
                .clicked()
            {
                self.apply_keymap(ui, commands::keymap());
                self.preferences.recording = None;
                self.preferences.manual_shortcut.clear();
                self.preferences.shortcut_feedback = Some(ShortcutFeedback::ResetAll);
            }
        });

        if let Some(target) = self.preferences.recording {
            let cmd_label = t(commands::label(target));
            let theme = ui.theme();
            let banner_bg = theme.surface.mix(theme.accent, 0.10);
            let mut cancel_recording = false;
            let mut apply_manual = false;
            let mut manual_focused = false;
            ui.column()
                .w_fill()
                .p(10)
                .gap(8)
                .bg(banner_bg)
                .rounded_sm()
                .children(|ui| {
                    ui.text(locale.format(M::ShortcutRecordingBanner, &[&cmd_label]))
                        .w_fill()
                        .text_sm()
                        .font_medium();
                    ui.row().w_fill().gap(6).items_center().children(|ui| {
                        let input = ui
                            .text_input(&mut self.preferences.manual_shortcut)
                            .small()
                            .placeholder(t(M::ShortcutManualPlaceholder))
                            .aria_label(t(M::ShortcutManualPlaceholder))
                            .w_fill()
                            .response();
                        manual_focused = input.focused();
                        if input.submitted()
                            || ui.button(t(M::ApplyFont)).small().primary().clicked()
                        {
                            apply_manual = true;
                        }
                        if ui.button(t(M::Cancel)).small().ghost().clicked() {
                            cancel_recording = true;
                        }
                    });
                });

            if cancel_recording {
                self.preferences.recording = None;
                self.preferences.manual_shortcut.clear();
            } else if apply_manual {
                let raw = self.preferences.manual_shortcut.trim().to_owned();
                match Shortcut::parse(&raw).filter(|&shortcut| commands::is_bindable(shortcut)) {
                    Some(shortcut) => self.assign_shortcut(ui, target, shortcut),
                    None => {
                        self.preferences.shortcut_feedback = Some(ShortcutFeedback::Invalid(raw));
                    }
                }
            } else if !manual_focused {
                let captured = ui
                    .input()
                    .shortcuts
                    .iter()
                    .copied()
                    .find(|&shortcut| commands::is_bindable(shortcut));
                if let Some(shortcut) = captured {
                    self.assign_shortcut(ui, target, shortcut);
                }
            }
        }

        if let Some(feedback) = &self.preferences.shortcut_feedback {
            match feedback {
                ShortcutFeedback::Saved => {
                    ui.alert(t(M::ShortcutSaved)).success();
                }
                ShortcutFeedback::ResetAll => {
                    ui.alert(t(M::ShortcutResetAllDone)).success();
                }
                ShortcutFeedback::Invalid(raw) => {
                    ui.alert(locale.format(M::ShortcutInvalid, &[raw])).danger();
                }
                ShortcutFeedback::Reassigned { key, from, to } => {
                    let from_name = t(commands::label(*from));
                    let to_name = t(commands::label(*to));
                    ui.alert(locale.format(M::ShortcutReassigned, &[key, &from_name, &to_name]))
                        .warning();
                }
            }
        }

        let query = self.preferences.shortcut_query.trim().to_ascii_lowercase();
        let defaults = commands::keymap();
        let mut any_visible = false;
        let mut pending_record = None;
        let mut pending_clear = None;
        let mut pending_reset = None;

        for &(group_label, entries) in commands::GROUPS {
            let matching: Vec<_> = entries
                .iter()
                .filter(|&&(cmd, title, _)| {
                    if query.is_empty() {
                        return true;
                    }
                    let label = t(title).to_ascii_lowercase();
                    let id = cmd.name().to_ascii_lowercase();
                    let keys_match = ui.keymap().keys(cmd).any(|shortcut| {
                        shortcut.to_string().to_ascii_lowercase().contains(&query)
                            || shortcut
                                .to_text()
                                .is_some_and(|text| text.to_ascii_lowercase().contains(&query))
                    });
                    label.contains(&query) || id.contains(&query) || keys_match
                })
                .collect();
            if matching.is_empty() {
                continue;
            }
            any_visible = true;
            ui.text(t(group_label)).font_semibold().text_sm().muted();
            for &&(cmd, title, _) in &matching {
                let bound: Vec<Shortcut> = ui.keymap().keys(cmd).collect();
                let is_recording = self.preferences.recording == Some(cmd);
                let is_custom = commands::differs_from_default(ui.keymap(), &defaults, cmd);
                let label = t(title);
                ui.key(cmd.name(), |ui| {
                    ui.row().w_fill().items_center().gap(6).children(|ui| {
                        ui.column().w_fill().gap(1).children(|ui| {
                            ui.text(label).text_sm().truncate();
                            ui.text(cmd.name()).text_sm().muted().truncate();
                        });
                        if bound.is_empty() {
                            ui.text(t(M::ShortcutUnassigned)).text_sm().muted();
                        } else {
                            ui.row().gap(4).items_center().children(|ui| {
                                for shortcut in &bound {
                                    ui.kbd(*shortcut);
                                }
                            });
                        }
                        let record_text = if is_recording {
                            t(M::ShortcutRecording)
                        } else {
                            t(M::ShortcutRecord)
                        };
                        let record_aria = format!("{label}: {}", t(M::ShortcutRecord));
                        let mut btn = ui.button(record_text).small().aria_label(record_aria);
                        btn = if is_recording {
                            btn.primary()
                        } else {
                            btn.outline()
                        };
                        if btn.clicked() {
                            pending_record = Some(cmd);
                        }
                        let clear_aria = format!("{label}: {}", t(M::ShortcutClear));
                        if ui
                            .button(t(M::ShortcutClear))
                            .small()
                            .ghost()
                            .aria_label(clear_aria)
                            .disabled(bound.is_empty())
                            .clicked()
                        {
                            pending_clear = Some(cmd);
                        }
                        if is_custom {
                            let reset_aria = format!("{label}: {}", t(M::ShortcutReset));
                            if ui
                                .button(t(M::ShortcutReset))
                                .small()
                                .ghost()
                                .aria_label(reset_aria)
                                .clicked()
                            {
                                pending_reset = Some(cmd);
                            }
                        }
                    });
                });
            }
        }
        if !any_visible {
            ui.text(t(M::NoMatches)).muted();
        }

        if let Some(cmd) = pending_record {
            if self.preferences.recording == Some(cmd) {
                self.preferences.recording = None;
                self.preferences.manual_shortcut.clear();
            } else {
                self.preferences.recording = Some(cmd);
                self.preferences.manual_shortcut.clear();
                self.preferences.shortcut_feedback = None;
                ui.clear_focus();
            }
        }
        if let Some(cmd) = pending_clear {
            self.clear_shortcut(ui, cmd);
        }
        if let Some(cmd) = pending_reset {
            self.reset_shortcut(ui, cmd);
        }
    }

    fn prefs_save_restore_tab(&mut self, ui: &mut Ui<'_>) {
        let locale = self.locale;
        let t = |key| locale.text(key);

        if let Some(feedback) = self.preferences.save_feedback {
            match feedback {
                SaveFeedback::RecentCleared => {
                    ui.alert(t(M::RecentCleared)).success();
                }
                SaveFeedback::PreferencesReset => {
                    ui.alert(t(M::PreferencesReset)).success();
                }
            }
        }

        ui.text(t(M::SectionAutoSave)).font_semibold();

        if ui
            .switch(&mut self.prefs.auto_save, t(M::AutoSave))
            .changed()
        {
            self.persist_prefs();
        }

        let mut interval = self.prefs.auto_save_interval;
        ui.row().w_fill().items_center().gap(10).children(|ui| {
            ui.text(t(M::AutoSaveInterval)).w_fill();
            if ui
                .number_input(&mut interval, AUTO_SAVE_MIN..=AUTO_SAVE_MAX)
                .w(120)
                .aria_label(t(M::AutoSaveInterval))
                .disabled(!self.prefs.auto_save)
                .changed()
            {
                self.prefs.auto_save_interval = interval;
                self.persist_prefs();
            }
        });

        if ui
            .switch(&mut self.prefs.trim_trailing_on_save, t(M::TrimOnSave))
            .changed()
        {
            self.persist_prefs();
        }
        if ui
            .switch(
                &mut self.prefs.insert_final_newline,
                t(M::FinalNewlineOnSave),
            )
            .changed()
        {
            self.persist_prefs();
        }

        let encoding_options: Vec<(Encoding, &str)> = Encoding::ALL
            .into_iter()
            .map(|enc| (enc, enc.label()))
            .collect();
        let mut encoding = self.prefs.default_encoding;
        ui.row().w_fill().items_center().gap(12).children(|ui| {
            ui.text(t(M::DefaultEncoding)).w_fill();
            if ui
                .select(&mut encoding, &encoding_options)
                .w(180)
                .aria_label(t(M::DefaultEncoding))
                .changed()
            {
                self.prefs.default_encoding = encoding;
                self.persist_prefs();
            }
        });

        let eol_options = [
            (DefaultEol::System, t(M::FollowSystem)),
            (DefaultEol::Lf, "LF"),
            (DefaultEol::CrLf, "CRLF"),
            (DefaultEol::Cr, "CR"),
        ];
        let mut eol = self.prefs.default_eol;
        ui.row().w_fill().items_center().gap(12).children(|ui| {
            ui.text(t(M::DefaultEol)).w_fill();
            if ui
                .select(&mut eol, &eol_options)
                .w(180)
                .aria_label(t(M::DefaultEol))
                .changed()
            {
                self.prefs.default_eol = eol;
                self.persist_prefs();
            }
        });

        ui.separator();
        ui.text(t(M::SectionRecovery)).font_semibold();

        let mut crash_recovery = self.prefs.crash_recovery;
        if ui
            .switch(&mut crash_recovery, t(M::CrashRecovery))
            .changed()
        {
            self.set_crash_recovery(ui, crash_recovery);
        }

        let mut restore_session = self.prefs.restore_session;
        if ui
            .switch(&mut restore_session, t(M::RestoreSession))
            .changed()
        {
            self.prefs.restore_session = restore_session;
            if restore_session {
                self.sync_session();
            } else {
                self.prefs.session_files.clear();
                self.prefs.session_active = 0;
                self.persist_prefs();
            }
        }

        ui.separator();
        ui.text(t(M::SectionConfig)).font_semibold();

        if let Some(dir) = self.config.clone() {
            ui.column().w_fill().gap(4).children(|ui| {
                ui.text(t(M::ConfigFolder)).text_sm().muted();
                ui.text(dir.display().to_string())
                    .w_fill()
                    .mono()
                    .text_sm()
                    .selectable();
            });
        }

        ui.row().w_fill().gap(8).items_center().children(|ui| {
            if let Some(dir) = self.config.clone()
                && ui
                    .button(t(M::OpenConfigFolder))
                    .small()
                    .outline()
                    .clicked()
            {
                let _ = std::fs::create_dir_all(&dir);
                if let Err(error) = open::that_detached(&dir) {
                    self.notice = locale
                        .format(M::OpenFailed, &[&dir.display(), &error])
                        .to_string();
                }
            }
            if ui
                .button(t(M::ClearRecent))
                .small()
                .outline()
                .disabled(self.prefs.recent.is_empty())
                .clicked()
            {
                self.prefs.recent.clear();
                self.persist_prefs();
                self.preferences.save_feedback = Some(SaveFeedback::RecentCleared);
            }
            ui.spacer();
            if ui
                .button(t(M::ResetAllPreferences))
                .small()
                .danger()
                .clicked()
            {
                self.reset_all_preferences(ui);
                self.preferences.save_feedback = Some(SaveFeedback::PreferencesReset);
            }
        });
    }
}
