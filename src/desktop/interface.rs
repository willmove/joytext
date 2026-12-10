use super::{
    Editor, Panel, SearchOp, Target,
    commands::{self, Command},
    settings::Mode,
};
use cpui::{Action, App, IconName, Key, Ui, Window};
use joytext::{
    document::{Encoding, Eol},
    syntax,
};

impl Editor {
    fn menus(&mut self, ui: &mut Ui<'_>) {
        ui.row()
            .w_fill()
            .h(43)
            .px(10)
            .gap(8)
            .items_center()
            .children(|ui| {
                let accent = ui.theme().accent;
                ui.text("JoyText").font_semibold().text_color(accent);
                ui.menu_bar().children(|ui| {
                    ui.menu("文件").children(|ui| {
                        commands::items(ui, &commands::FILE[..2]);
                        ui.submenu("最近打开").children(|ui| {
                            let mut chosen = None;
                            if self.prefs.recent.is_empty() {
                                ui.menu_item("暂无最近文件").disabled(true);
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
                        commands::items(ui, &commands::FILE[2..]);
                    });
                    ui.menu("编辑").children(|ui| {
                        commands::items(ui, &commands::EDIT[..6]);
                        ui.menu_separator();
                        commands::items(ui, &commands::EDIT[6..]);
                    });
                    ui.menu("搜索")
                        .children(|ui| commands::items(ui, commands::SEARCH));
                    ui.menu("格式").children(|ui| {
                        let tab = &mut self.tabs[self.active];
                        ui.submenu("语法高亮").children(|ui| {
                            if ui
                                .menu_item("按文件类型自动识别")
                                .checked(tab.language.is_none())
                                .clicked()
                            {
                                tab.language = None;
                            }
                            for language in std::iter::once(&syntax::PLAIN).chain(syntax::LANGUAGES)
                            {
                                if ui
                                    .menu_item(language.name)
                                    .checked(tab.language == Some(language))
                                    .clicked()
                                {
                                    tab.language = Some(language);
                                }
                            }
                        });
                        ui.submenu("文件编码").children(|ui| {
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
                        ui.submenu("行尾格式").children(|ui| {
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
                        ui.submenu("制表宽度").children(|ui| {
                            for width in [2, 4, 8] {
                                if ui
                                    .menu_item(format_args!("{width} 列"))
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
                    ui.menu("视图").children(|ui| {
                        ui.menu_item("显示行号")
                            .checked(self.prefs.numbers)
                            .action(Command::Numbers);
                        ui.menu_item("自动折行")
                            .checked(self.prefs.wrap)
                            .action(Command::Wrap);
                        ui.submenu("外观").children(|ui| {
                            for (mode, title) in [
                                (Mode::System, "跟随系统"),
                                (Mode::Light, "浅色"),
                                (Mode::Dark, "深色"),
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
                        commands::items(ui, &commands::VIEW[2..]);
                        ui.submenu("打开的标签").children(|ui| {
                            let mut index = self.active;
                            for (i, tab) in self.tabs.iter().enumerate() {
                                if ui.menu_item(&tab.name).checked(i == self.active).clicked() {
                                    index = i;
                                }
                            }
                            if index != self.active {
                                self.activate(index);
                            }
                        });
                    });
                    ui.menu("帮助")
                        .children(|ui| commands::items(ui, commands::HELP));
                });
                if ui.window_size().0 >= 720.0 {
                    for (label, icon, cmd) in [
                        ("打开文件", IconName::FolderOpen, Command::Open),
                        ("保存文件", IconName::Save, Command::Save),
                        ("查找", IconName::Search, Command::Find),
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
                }
            });
    }
    fn tab_bar(&mut self, ui: &mut Ui<'_>) {
        ui.row()
            .w_fill()
            .h(39)
            .px(6)
            .gap(3)
            .items_center()
            .bg_muted()
            .children(|ui| {
                if ui
                    .button("新建标签")
                    .icon(IconName::Plus)
                    .icon_only()
                    .ghost()
                    .small()
                    .tooltip("新建标签")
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
                        let title: String = t.name.chars().take(32).collect();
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
    }
    fn panel(&mut self, ui: &mut Ui<'_>, panel: Panel) {
        let mut close = false;
        let focus = std::mem::take(&mut self.focus_field);
        ui.column().w_fill().px(12).py(6).gap(5).children(|ui| {
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                if panel == Panel::Line {
                    ui.text("转到行").text_sm();
                    let input = ui
                        .text_input(&mut self.goto)
                        .small()
                        .w(126)
                        .aria_label("行号")
                        .response();
                    if focus {
                        ui.focus(&input);
                        ui.select_text(&input, 0..self.goto.len());
                    }
                    let clicked = ui.button("跳转").primary().small().clicked();
                    if input.submitted() || clicked {
                        self.jump();
                    }
                    ui.spacer();
                } else {
                    let input = ui
                        .text_input(&mut self.query.pattern)
                        .small()
                        .icon(IconName::Search)
                        .placeholder("查找内容")
                        .aria_label("查找内容")
                        .response();
                    if focus {
                        ui.focus(&input);
                        ui.select_text(&input, 0..self.query.pattern.len());
                    }
                    let prev = ui.button("上一个").small().clicked();
                    let next = ui.button("下一个").small().clicked();
                    if input.submitted() || prev || next {
                        self.search_action(
                            ui,
                            SearchOp::Find(!(prev || input.submitted() && ui.input().shift)),
                        );
                    }
                    if ui
                        .button(if panel == Panel::Find {
                            "展开替换"
                        } else {
                            "收起替换"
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
                    .button("关闭")
                    .icon(IconName::Close)
                    .icon_only()
                    .small()
                    .ghost()
                    .tooltip("关闭栏 (Esc)")
                    .clicked();
            });
            if panel == Panel::Replace {
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    let input = ui
                        .text_input(&mut self.replacement)
                        .small()
                        .placeholder("替换为")
                        .aria_label("替换为")
                        .response();
                    let one = ui.button("替换当前").small().clicked();
                    let all = ui.button("全部替换").small().clicked();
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
                    ui.checkbox(&mut self.query.case_sensitive, "区分大小写");
                    ui.checkbox(&mut self.query.whole_word, "全词");
                    ui.checkbox(&mut self.query.regex, "正则");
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
                    "正在保存…"
                } else if !self.opening.is_empty() {
                    "正在打开…"
                } else if self.searching {
                    "正在检索…"
                } else if !self.notice.is_empty() {
                    &self.notice
                } else if tab.doc.dirty() {
                    "有未保存的更改"
                } else {
                    "就绪"
                };
                ui.text(message)
                    .text_sm()
                    .w_fill()
                    .truncate()
                    .tooltip(message);
                if count > 1 {
                    ui.text(format_args!("{count} 个光标")).text_sm();
                }
                if selected > 0 {
                    ui.text(format_args!("选中 {selected}")).text_sm();
                }
                ui.text(format_args!("行 {line}，列 {}", tab.view.visual_col + 1))
                    .text_sm();
                if ui.window_size().0 >= 700.0 {
                    ui.text(lang.name).text_sm().muted();
                }
                ui.text(tab.doc.encoding().label()).text_sm().muted();
                ui.text(tab.doc.eol().label()).text_sm().muted();
            });
    }
}

impl App for Editor {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        let completed: Vec<_> = self
            .worker
            .iter()
            .chain(&self.search_worker)
            .chain(&self.directory_worker)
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
            let tab = &mut self.tabs[self.active];
            let language = tab.language();
            let focus = std::mem::take(&mut self.focus_editor);
            let editor = ui.key(("document", tab.id), |ui| {
                tab.view
                    .show(ui, &mut tab.doc, &self.prefs, language, focus)
            });
            ui.context_menu(&editor).children(|ui| {
                commands::items(ui, &commands::EDIT[..6]);
                ui.menu_separator();
                commands::items(ui, &commands::SEARCH[..2]);
            });
            self.status(ui);
        });
        if self.closing.is_none() {
            for &cmd in Command::all() {
                if ui.action(cmd) {
                    self.command(cmd, ui);
                }
            }
        }
        self.help_dialog(ui);
        self.close_flow(ui);
        self.sync_recovery(ui);
        let t = &self.tabs[self.active];
        if self.search.as_ref().is_some_and(|cache| {
            cache.id != t.id || cache.revision != t.doc.revision() || cache.query != self.query
        }) {
            self.search = None;
        }
        ui.set_title(format_args!(
            "{}{} — JoyText",
            if t.doc.dirty() { "● " } else { "" },
            t.name
        ));
    }
    fn close_requested(&mut self, _: Window) -> bool {
        if self.tabs.iter().any(|t| t.doc.dirty())
            || !self.saving.is_empty()
            || self.save_dialog.is_some()
        {
            self.closing = Some(Target::Window);
            false
        } else {
            true
        }
    }
}
