use super::i18n::{InterfaceLanguage, Message as M};
use cpui::{Keymap, Ui};

cpui::actions! {
    pub enum Command {
        New = "file.new", Open = "file.open", Save = "file.save", SaveAs = "file.save-as",
        Close = "file.close", Quit = "app.quit", NextTab = "tab.next", PreviousTab = "tab.previous",
        Undo = "edit.undo", Redo = "edit.redo", Copy = "edit.copy", Cut = "edit.cut",
        Paste = "edit.paste", SelectAll = "edit.select-all", Duplicate = "edit.duplicate-line",
        Trim = "edit.trim", Upper = "edit.upper", Lower = "edit.lower",
        Find = "search.find", Replace = "search.replace", Next = "search.next",
        Previous = "search.previous", FindInDirectory = "search.directory", GoTo = "navigate.line",
        Numbers = "view.numbers", Wrap = "view.wrap", ZoomIn = "view.zoom-in",
        ZoomOut = "view.zoom-out", ZoomReset = "view.zoom-reset",
        CaretAbove = "edit.caret-above", CaretBelow = "edit.caret-below",
        Help = "help.guide", MarkdownHelp = "help.markdown", About = "help.about",
        CheckUpdates = "help.check-updates",
    }
}

pub type Item = (Command, M, &'static str);
use Command::*;
pub const FILE: &[Item] = &[
    (New, M::New, "mod-n"),
    (Open, M::Open, "mod-o"),
    (Save, M::Save, "mod-s"),
    (SaveAs, M::SaveAs, "mod-shift-s"),
    (Close, M::CloseTab, "mod-w"),
    (Quit, M::Quit, "mod-q"),
];
pub const EDIT: &[Item] = &[
    (Undo, M::Undo, "mod-z"),
    (Redo, M::Redo, "mod-shift-z"),
    (Cut, M::Cut, "mod-x"),
    (Copy, M::Copy, "mod-c"),
    (Paste, M::Paste, "mod-v"),
    (SelectAll, M::SelectAll, "mod-a"),
    (Duplicate, M::Duplicate, "mod-d"),
    (Trim, M::Trim, ""),
    (Upper, M::Upper, ""),
    (Lower, M::Lower, ""),
    (CaretAbove, M::CaretAbove, "mod-alt-up"),
    (CaretBelow, M::CaretBelow, "mod-alt-down"),
];
pub const SEARCH: &[Item] = &[
    (Find, M::Find, "mod-f"),
    (Replace, M::Replace, "mod-h"),
    (FindInDirectory, M::FindInDirectory, "mod-shift-f"),
    (Next, M::NextMatch, "f3"),
    (Previous, M::PreviousMatch, "shift-f3"),
    (GoTo, M::GoToMenu, "mod-g"),
];
pub const VIEW: &[Item] = &[
    (Numbers, M::Numbers, ""),
    (Wrap, M::Wrap, "mod-alt-w"),
    (ZoomIn, M::ZoomIn, "mod-="),
    (ZoomOut, M::ZoomOut, "mod--"),
    (ZoomReset, M::ZoomReset, "mod-0"),
    (NextTab, M::NextTab, "mod-]"),
    (PreviousTab, M::PreviousTab, "mod-["),
];
pub const HELP: &[Item] = &[
    (Help, M::Guide, "f1"),
    (MarkdownHelp, M::MarkdownGuide, ""),
    (CheckUpdates, M::CheckUpdates, ""),
    (About, M::About, ""),
];
pub fn keymap() -> Keymap {
    let mut keys = Keymap::new();
    for &(cmd, _, key) in [FILE, EDIT, SEARCH, VIEW, HELP].into_iter().flatten() {
        if !key.is_empty() {
            keys = keys.bind(key, cmd);
        }
    }
    keys.bind("mod-tab", NextTab)
        .bind("mod-shift-tab", PreviousTab)
}
pub fn items(ui: &mut Ui<'_>, entries: &[Item], language: InterfaceLanguage) {
    for &(cmd, title, _) in entries {
        ui.menu_item(language.text(title)).action(cmd);
    }
}
