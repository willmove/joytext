use super::i18n::{InterfaceLanguage, Message as M};
use cpui::{Action, Key, KeyCode, Keymap, Shortcut, Ui};

cpui::actions! {
    pub enum Command {
        New = "file.new", Open = "file.open", Save = "file.save", SaveAs = "file.save-as",
        Close = "file.close", Preferences = "app.preferences", Quit = "app.quit",
        NextTab = "tab.next", PreviousTab = "tab.previous",
        Undo = "edit.undo", Redo = "edit.redo", Copy = "edit.copy", Cut = "edit.cut",
        Paste = "edit.paste", SelectAll = "edit.select-all", Duplicate = "edit.duplicate-line",
        Trim = "edit.trim", Upper = "edit.upper", Lower = "edit.lower",
        Find = "search.find", Replace = "search.replace", Next = "search.next",
        Previous = "search.previous", FindInDirectory = "search.directory", GoTo = "navigate.line",
        Numbers = "view.numbers", Wrap = "view.wrap",
        MarkdownPreview = "view.markdown-preview",
        MarkdownPreviewOnly = "view.markdown-preview-only",
        ZoomIn = "view.zoom-in",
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
    (Preferences, M::PreferencesMenu, "mod-,"),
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
    (MarkdownPreview, M::MarkdownPreview, "mod-shift-m"),
    (MarkdownPreviewOnly, M::MarkdownPreviewOnly, ""),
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
pub const GROUPS: &[(M, &[Item])] = &[
    (M::File, FILE),
    (M::Edit, EDIT),
    (M::Search, SEARCH),
    (M::View, VIEW),
    (M::Help, HELP),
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

pub fn label(cmd: Command) -> M {
    GROUPS
        .iter()
        .flat_map(|(_, items)| items.iter())
        .find(|&&(entry, _, _)| entry == cmd)
        .map_or(M::Preferences, |&(_, message, _)| message)
}

pub fn by_name(name: &str) -> Option<Command> {
    Command::all()
        .iter()
        .copied()
        .find(|cmd| cmd.name() == name)
}

pub fn is_bindable(shortcut: Shortcut) -> bool {
    if shortcut.to_text().is_none() {
        return false;
    }
    let has_mod = shortcut.mods.cmd || shortcut.mods.ctrl || shortcut.mods.alt;
    match shortcut.key {
        KeyCode::Char(_) => has_mod,
        KeyCode::Named(
            Key::F1
            | Key::F2
            | Key::F3
            | Key::F4
            | Key::F5
            | Key::F6
            | Key::F7
            | Key::F8
            | Key::F9
            | Key::F10
            | Key::F11
            | Key::F12,
        ) => true,
        KeyCode::Named(Key::Escape) => false,
        KeyCode::Named(_) => has_mod,
    }
}

pub fn differs_from_default(current: &Keymap, defaults: &Keymap, cmd: Command) -> bool {
    let cur: Vec<_> = current.keys(cmd).collect();
    let def: Vec<_> = defaults.keys(cmd).collect();
    cur != def
}

pub fn has_custom_bindings(current: &Keymap) -> bool {
    let defaults = keymap();
    Command::all()
        .iter()
        .any(|&cmd| differs_from_default(current, &defaults, cmd))
}

pub fn serialize_overrides(current: &Keymap) -> String {
    let defaults = keymap();
    let mut changed = Vec::new();
    for &cmd in Command::all() {
        if differs_from_default(current, &defaults, cmd) {
            let keys: Vec<String> = current.keys(cmd).filter_map(Shortcut::to_text).collect();
            changed.push((cmd, keys));
        }
    }
    if changed.is_empty() {
        return String::new();
    }
    let mut output = String::from("# JoyText keyboard shortcuts\n");
    // Clear overridden commands first so key swaps reload with zero conflict warnings.
    for (cmd, _) in &changed {
        output.push_str(cmd.name());
        output.push_str(" =\n");
    }
    for (cmd, keys) in &changed {
        if !keys.is_empty() {
            output.push_str(cmd.name());
            output.push_str(" = ");
            output.push_str(&keys.join(", "));
            output.push('\n');
        }
    }
    output
}
