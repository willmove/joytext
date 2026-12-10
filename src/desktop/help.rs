use super::{Editor, commands::Command, i18n::Message as M};
use cpui::Ui;

impl Editor {
    pub(super) fn help_dialog(&mut self, ui: &mut Ui<'_>) {
        let Some(page) = self.help else { return };
        let language = self.locale;
        let title = match page {
            Command::Help => M::Guide,
            Command::MarkdownHelp => M::MarkdownGuide,
            Command::About => M::About,
            _ => unreachable!(),
        };
        let close = ui
            .dialog("help")
            .title(language.text(title))
            .children(|ui| {
                ui.scroll().w_fill().h(170).children(|ui| match page {
                    Command::Help => {
                        let modifier = if cfg!(target_os = "macos") {
                            "⌘"
                        } else {
                            "Ctrl"
                        };
                        for key in [M::GuideOpen, M::GuideSearch, M::GuideCursors] {
                            ui.text(language.format(key, &[&modifier])).w_fill();
                        }
                        for key in [M::GuideEditMenu, M::GuideSyntax] {
                            ui.text(language.text(key)).w_fill();
                        }
                    }
                    Command::MarkdownHelp => {
                        for key in [
                            M::MarkdownStyles,
                            M::MarkdownLinks,
                            M::MarkdownLists,
                            M::MarkdownFence,
                            M::MarkdownLanguage,
                        ] {
                            ui.text(language.text(key)).w_fill();
                        }
                    }
                    Command::About => {
                        ui.text(format_args!("JoyText {}", env!("CARGO_PKG_VERSION")))
                            .font_semibold();
                        ui.text(language.text(M::AboutDescription)).w_fill();
                        ui.text("github.com/willmove/joytext").muted();
                    }
                    _ => unreachable!(),
                });
                ui.row()
                    .w_fill()
                    .justify_end()
                    .children(|ui| ui.button(language.text(M::Ok)).primary().clicked())
            })
            .unwrap_or(false);
        if close || !ui.is_dialog_open("help") {
            ui.close_dialog("help");
            self.help = None;
            self.focus_editor = self.panel.is_none();
        }
    }
}
