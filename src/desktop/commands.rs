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
    }
}

pub type Item = (Command, &'static str, &'static str);
use Command::*;
pub const FILE: &[Item] = &[
    (New, "新建", "mod-n"),
    (Open, "打开…", "mod-o"),
    (Save, "保存", "mod-s"),
    (SaveAs, "另存为…", "mod-shift-s"),
    (Close, "关闭标签", "mod-w"),
    (Quit, "退出", "mod-q"),
];
pub const EDIT: &[Item] = &[
    (Undo, "撤销", "mod-z"),
    (Redo, "重做", "mod-shift-z"),
    (Cut, "剪切", "mod-x"),
    (Copy, "复制", "mod-c"),
    (Paste, "粘贴", "mod-v"),
    (SelectAll, "全选", "mod-a"),
    (Duplicate, "复制当前行", "mod-d"),
    (Trim, "清除行尾空白", ""),
    (Upper, "选区转为大写", ""),
    (Lower, "选区转为小写", ""),
    (CaretAbove, "向上添加光标", "mod-alt-up"),
    (CaretBelow, "向下添加光标", "mod-alt-down"),
];
pub const SEARCH: &[Item] = &[
    (Find, "查找…", "mod-f"),
    (Replace, "替换…", "mod-h"),
    (FindInDirectory, "在目录中查找…", "mod-shift-f"),
    (Next, "下一个匹配", "f3"),
    (Previous, "上一个匹配", "shift-f3"),
    (GoTo, "转到行…", "mod-g"),
];
pub const VIEW: &[Item] = &[
    (Numbers, "显示行号", ""),
    (Wrap, "自动折行", "mod-alt-w"),
    (ZoomIn, "放大字号", "mod-="),
    (ZoomOut, "缩小字号", "mod--"),
    (ZoomReset, "恢复默认字号", "mod-0"),
    (NextTab, "下一个标签", "mod-]"),
    (PreviousTab, "上一个标签", "mod-["),
];
pub const HELP: &[Item] = &[
    (Help, "使用帮助", "f1"),
    (MarkdownHelp, "Markdown 语法速查", ""),
    (About, "关于 JoyText", ""),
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
pub fn items(ui: &mut Ui<'_>, entries: &[Item]) {
    for &(cmd, title, _) in entries {
        ui.menu_item(title).action(cmd);
    }
}
