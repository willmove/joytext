use super::{
    Editor,
    commands::Command,
    i18n::{InterfaceLanguage, Message as M},
};
use cpui::{Scrollbar, Ui};

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub(super) enum MarkdownTopic {
    #[default]
    Writing,
    Lists,
    Links,
    Code,
}

fn markdown_guide(ui: &mut Ui<'_>, language: InterfaceLanguage, topic: &mut MarkdownTopic) {
    use MarkdownTopic::*;
    let t = |key| language.text(key);
    ui.tabs(
        topic,
        &[
            (Writing, t(M::MdWriting)),
            (Lists, t(M::MdLists)),
            (Links, t(M::MdLinks)),
            (Code, t(M::MdCode)),
        ],
    );
    let (examples, note): (&[(M, &str)], M) = match topic {
        Writing => (
            &[
                (M::MdHeading, t(M::MdHeadingExample)),
                (M::MdBold, t(M::MdBoldExample)),
                (M::MdItalic, t(M::MdItalicExample)),
                (M::MdStrike, t(M::MdStrikeExample)),
                (M::MdEscape, r"\*OK\*"),
                (M::MdRule, "---"),
            ],
            M::MdParagraphNote,
        ),
        Lists => (
            &[
                (M::MdBulletList, t(M::MdBulletExample)),
                (M::MdNumberedList, t(M::MdNumberedExample)),
                (M::MdTasks, t(M::MdTaskExample)),
                (M::MdQuote, t(M::MdQuoteExample)),
            ],
            M::MdIndentNote,
        ),
        Links => (
            &[
                (M::MdLink, t(M::MdLinkExample)),
                (M::MdImage, t(M::MdImageExample)),
                (M::MdAutolink, "<https://example.org>"),
                (M::MdReferenceLink, t(M::MdReferenceExample)),
            ],
            M::MdImageNote,
        ),
        Code => (
            &[
                (M::MdInlineCode, "`print()`"),
                (M::MdCodeBlock, "```python\nprint(\"Hello\")\n```"),
                (M::MdTable, t(M::MdTableExample)),
            ],
            M::MdFenceNote,
        ),
    };

    // Leave the title, tabs and close button in view on shorter windows.
    let height = (ui.window_size().1 - 204.0).clamp(80.0, 312.0);
    let theme = ui.theme();
    let example_background = theme.surface.mix(theme.accent, 0.07);
    let example_text = theme.foreground.mix(theme.accent, 0.6);
    ui.key(*topic, |ui| {
        ui.scroll()
            .w_fill()
            .h(height)
            .gap(8)
            .scrollbar(Scrollbar::Auto)
            .scrollbar_gutter()
            .children(|ui| {
                for &(label, source) in examples {
                    ui.row().w_fill().gap(12).items_center().children(|ui| {
                        ui.text(t(label)).w(120).font_medium();
                        ui.column()
                            .w_fill()
                            .px(12)
                            .py(7)
                            .bg(example_background)
                            .rounded_sm()
                            .children(|ui| {
                                ui.text(source)
                                    .w_fill()
                                    .mono()
                                    .text_color(example_text)
                                    .line_height(20)
                                    .selectable();
                            });
                    });
                }
                ui.separator();
                ui.text(t(note)).w_fill().muted();
            });
    });
}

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
                match page {
                    Command::MarkdownHelp => markdown_guide(ui, language, &mut self.markdown_topic),
                    Command::Help => ui.scroll().w_fill().h(170).children(|ui| {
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
                    }),
                    Command::About => ui.scroll().w_fill().h(170).children(|ui| {
                        const PROJECT_URL: &str = "https://github.com/willmove/joytext";
                        ui.text(format_args!("JoyText {}", env!("CARGO_PKG_VERSION")))
                            .font_semibold();
                        ui.text(language.text(M::AboutDescription)).w_fill();
                        if let Some(url) = ui
                            .rich_text(|text| {
                                text.link(PROJECT_URL, PROJECT_URL).underline();
                            })
                            .clicked_key()
                            && let Err(error) = open::that_detached(url)
                        {
                            self.notice =
                                language.format(M::OpenFailed, &[&url, &error]).to_string();
                        }
                    }),
                    _ => unreachable!(),
                }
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
