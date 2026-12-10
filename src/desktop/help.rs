use super::{Editor, commands::Command};
use cpui::Ui;

impl Editor {
    pub(super) fn help_dialog(&mut self, ui: &mut Ui<'_>) {
        let Some(page) = self.help else { return };
        let title = match page {
            Command::Help => "使用帮助",
            Command::MarkdownHelp => "Markdown 语法速查",
            Command::About => "关于 JoyText",
            _ => unreachable!(),
        };
        let close = ui
            .dialog("help")
            .title(title)
            .children(|ui| {
                match page {
                    Command::Help => {
                        let modifier = if cfg!(target_os = "macos") {
                            "⌘"
                        } else {
                            "Ctrl"
                        };
                        ui.text(format_args!(
                            "{modifier}+O 打开文件，{modifier}+S 保存。也可将文件拖入编辑区。"
                        ));
                        ui.text(format_args!(
                            "{modifier}+F 查找，{modifier}+Shift+F 在目录中查找。"
                        ));
                        ui.text(format_args!(
                            "按住 {modifier} 点击可添加或移除光标。Esc 保留主光标。"
                        ));
                        ui.text("从「编辑」菜单也可向上一行或下一行添加光标。");
                        ui.text("「格式 → 语法高亮」可切换当前标签的语言。");
                    }
                    Command::MarkdownHelp => {
                        ui.text("# 标题　　**粗体**　　*斜体*　　~~删除线~~");
                        ui.text("[链接文字](网址)　　`行内代码`");
                        ui.text("> 引用　　- 列表　　- [ ] 待办事项");
                        ui.text("围栏代码块以三个反引号或波浪号开头和结束。");
                        ui.text("在开头的围栏后加 rust、python、js 等语言标签可启用源码着色。");
                    }
                    Command::About => {
                        ui.text(format_args!("JoyText {}", env!("CARGO_PKG_VERSION")))
                            .font_semibold();
                        ui.text("使用 Rust 与 CPUI 构建的原生桌面文本编辑器。");
                        ui.text("github.com/willmove/joytext").muted();
                    }
                    _ => unreachable!(),
                }
                ui.row()
                    .w_fill()
                    .justify_end()
                    .children(|ui| ui.button("确定").primary().clicked())
            })
            .unwrap_or(false);
        if close || !ui.is_dialog_open("help") {
            ui.close_dialog("help");
            self.help = None;
            self.focus_editor = self.panel.is_none();
        }
    }
}
