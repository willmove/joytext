use super::*;
use cpui::{
    App, Context, FrameOutput, Key, Locale, Offscreen, Shortcut, Window,
    accesskit::{Action as AccessAction, ActionRequest, Role, TreeId},
};
use std::time::{Duration, Instant};

struct Desktop {
    app: Editor,
    ctx: Context,
    screen: Offscreen,
}
impl Desktop {
    fn new() -> Self {
        let mut ctx = Context::new(Theme::light());
        ctx.set_locale(Locale::zh_cn());
        ctx.set_keymap(commands::keymap());
        let mut desktop = Self {
            app: Editor::new(
                Settings {
                    language: InterfaceLanguage::SimplifiedChinese,
                    ..Settings::default()
                },
                None,
                vec![],
                String::new(),
            ),
            ctx,
            screen: Offscreen::with_fonts(860.0, 520.0, 1.0, &settings::start_fonts()).unwrap(),
        };
        desktop.frame();
        desktop.frame();
        desktop
    }
    fn frame(&mut self) -> FrameOutput {
        self.ctx.frame(&mut self.screen, &mut self.app)
    }
    fn shortcut(&mut self, key: &str) -> FrameOutput {
        self.ctx.input.shortcuts.push(Shortcut::parse(key).unwrap());
        self.frame()
    }
    fn type_text(&mut self, text: &str) {
        self.ctx.input.text.push_str(text);
        self.frame();
        self.frame();
    }
    fn key(&mut self, key: Key) {
        self.ctx.input.push_key(key);
        self.frame();
        self.frame();
    }
    fn click(&mut self, name: &str) {
        let tree = self.ctx.accessibility();
        let (id, _) = tree
            .nodes
            .iter()
            .find(|(_, n)| n.label() == Some(name))
            .unwrap_or_else(|| {
                panic!(
                    "missing {name}, labels {:?}",
                    tree.nodes
                        .iter()
                        .filter_map(|(_, n)| n.label())
                        .collect::<Vec<_>>()
                )
            });
        assert!(self.ctx.accessibility_action(ActionRequest {
            action: AccessAction::Click,
            target_tree: TreeId::ROOT,
            target_node: *id,
            data: None,
        }));
        self.frame();
        self.frame();
    }
    fn drain(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !self.app.opening.is_empty() || !self.app.saving.is_empty() || self.app.searching {
            assert!(Instant::now() < deadline, "I/O did not finish");
            std::thread::sleep(Duration::from_millis(3));
            self.frame();
        }
    }
    fn wait_for(&mut self, predicate: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !predicate(self) {
            assert!(Instant::now() < deadline, "UI did not update");
            std::thread::sleep(Duration::from_millis(3));
            self.frame();
        }
    }
}

#[test]
fn directory_panel_opens_and_rechecks_a_result_after_edits() {
    let temp = tempfile::tempdir().unwrap();
    let current = temp.path().join("current.txt");
    let target = temp.path().join("match.txt");
    fs::write(&current, "open this first").unwrap();
    fs::write(&target, "甲：找到我 ready\n").unwrap();
    let mut d = Desktop::new();
    d.app.initial.push(current);
    d.frame();
    d.drain();
    d.shortcut("mod-shift-f");
    d.frame();
    d.type_text("找到我");
    d.key(Key::Enter);
    let result = "match.txt:1:3  甲：找到我 ready";
    d.wait_for(|d| {
        d.ctx
            .accessibility()
            .nodes
            .iter()
            .any(|(_, node)| node.label() == Some(result))
    });
    d.click(result);
    d.drain();
    assert_eq!(d.app.tabs[d.app.active].doc.selected_text(), "找到我");
    let doc = &mut d.app.tabs[d.app.active].doc;
    doc.replace(0..0, "新行\n");
    d.frame();
    d.click(result);
    d.wait_for(|d| d.app.tabs[d.app.active].doc.selected_text() == "找到我");
    let doc = &mut d.app.tabs[d.app.active].doc;
    assert_eq!(doc.line_column(doc.selection().range().start), (1, 2));
    doc.insert("removed");
    d.frame();
    d.click(result);
    d.wait_for(|d| d.app.notice.contains("匹配已失效"));
}

#[test]
fn recovery_keeps_dirty_tabs_protects_disk_and_cleans_up_after_save_or_discard() {
    use joytext::document::Encoding;

    let temp = tempfile::tempdir().unwrap();
    let config = temp.path().join("config");
    let file = temp.path().join("named.txt");
    fs::write(&file, b"old\r\nsecond\n").unwrap();
    {
        let mut d = Desktop::new();
        d.app.config = Some(config.clone());
        d.app.restore_recovery();
        d.type_text("未命名草稿");
        d.app.initial.push(file.clone());
        d.frame();
        d.drain();
        let tab = &mut d.app.tabs[d.app.active];
        tab.doc.set_encoding(Encoding::Utf16Le);
        tab.doc.replace(0..0, "local\r\n");
        tab.doc
            .add_selection(joytext::document::Selection::point(0));
        d.frame();

        let mut other = Desktop::new();
        other.app.config = Some(config.clone());
        other.app.restore_recovery();
        assert_eq!(other.app.tabs.len(), 1);
        assert!(!other.app.tabs[0].doc.dirty());
    }
    fs::write(&file, "外部修改").unwrap();
    {
        let mut d = Desktop::new();
        d.app.config = Some(config.clone());
        d.app.restore_recovery();
        assert_eq!(d.app.tabs.len(), 2);
        assert_eq!(d.app.tabs[0].doc.text(), "未命名草稿");
        assert!(d.app.tabs.iter().all(|t| t.doc.dirty()));
        assert_eq!(d.app.tabs[1].doc.text(), "local\r\nold\r\nsecond\n");
        assert_eq!(d.app.tabs[1].doc.encoding(), Encoding::Utf16Le);
        assert_eq!(d.app.tabs[1].doc.selections().count(), 2);
        d.app.activate(1);
        d.frame();
        d.shortcut("mod-s");
        d.drain();
        assert!(d.app.notice.contains("其他程序修改"));
        assert_eq!(fs::read_to_string(&file).unwrap(), "外部修改");
        d.shortcut("mod-w");
        d.click("放弃更改");
        assert_eq!(d.app.tabs.len(), 1);
        d.frame();
        let dialog = d.shortcut("mod-s").file_dialog.unwrap().0;
        d.ctx.input.file_dialog = Some((dialog, vec![temp.path().join("saved.txt")]));
        d.frame();
        d.drain();
        assert!(!d.app.tabs[0].doc.dirty());
    }
    let mut d = Desktop::new();
    d.app.config = Some(config);
    d.app.restore_recovery();
    assert_eq!(d.app.tabs.len(), 1);
    assert!(!d.app.tabs[0].doc.dirty());
    assert_eq!(
        fs::read_to_string(temp.path().join("saved.txt")).unwrap(),
        "未命名草稿"
    );
}

#[test]
fn recovery_skips_a_draft_already_written_to_disk_and_keeps_corrupt_records() {
    let temp = tempfile::tempdir().unwrap();
    let config = temp.path().join("config");
    let file = temp.path().join("saved.txt");
    fs::write(&file, "before").unwrap();
    {
        let mut d = Desktop::new();
        d.app.config = Some(config.clone());
        d.app.restore_recovery();
        d.app.initial.push(file.clone());
        d.frame();
        d.drain();
        d.type_text("after-");
    }
    // The write reached disk, but the editor never processed the save receipt.
    fs::write(&file, "after-before").unwrap();
    let session = config.join("recovery/0");
    fs::write(session.join("broken.json"), b"{").unwrap();
    let mut d = Desktop::new();
    d.app.config = Some(config);
    d.app.restore_recovery();
    assert_eq!(d.app.tabs.len(), 1);
    assert!(!d.app.tabs[0].doc.dirty());
    assert!(d.app.notice.contains("1 个恢复副本无法处理"));
    assert_eq!(
        fs::read_dir(session)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.path().extension().is_some_and(|ext| ext == "json"))
            .map(|e| e.file_name())
            .collect::<Vec<_>>(),
        ["broken.json"]
    );
}

#[test]
fn native_canvas_input_search_and_tab_focus() {
    let mut d = Desktop::new();
    assert!(d.frame().ime);
    d.ctx.input.preedit = "ni".into();
    d.frame();
    assert_eq!(d.app.tabs[0].doc.text().len_chars(), 0);
    d.ctx.input.preedit.clear();
    d.type_text("中e\u{301}🦀");
    d.key(Key::Backspace);
    assert_eq!(d.app.tabs[0].doc.text(), "中e\u{301}");
    d.key(Key::Undo);
    d.shortcut("mod-n");
    d.frame();
    d.type_text("second");
    assert_eq!(d.app.tabs[1].doc.text(), "second");
    d.shortcut("mod-[");
    d.frame();
    assert_eq!(d.app.active, 0);
    assert_eq!(d.app.tabs[0].doc.text(), "中e\u{301}🦀");
    d.shortcut("mod-f");
    d.frame();
    d.type_text("🦀");
    d.key(Key::Enter);
    assert_eq!(d.app.tabs[0].doc.selected_text(), "🦀");
    d.key(Key::Escape);
    assert!(d.app.panel.is_none());
    d.type_text("尾");
    assert_eq!(d.app.tabs[0].doc.text(), "中e\u{301}尾");
    assert!(!d.app.close_requested(Window::MAIN));
    d.frame();
    d.click("取消");
    assert!(d.app.closing.is_none());
    assert_eq!(d.app.tabs.len(), 2);
}

#[test]
fn dialog_io_uses_document_id_and_written_revision() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.txt");
    let mut d = Desktop::new();
    d.type_text("已提交");
    let dialog = d.shortcut("mod-shift-s").file_dialog.unwrap().0;
    // The result still belongs to the document that started the picker.
    d.app.blank();
    d.ctx.input.file_dialog = Some((dialog, vec![path.clone()]));
    d.frame();
    d.app.tabs[0].doc.insert("，继续写");
    d.drain();
    assert_eq!(fs::read_to_string(&path).unwrap(), "已提交");
    assert!(d.app.tabs[0].doc.dirty());
    assert!(d.app.tabs[1].file.is_none());
    d.ctx.input.dropped.push(path.clone());
    d.frame();
    assert_eq!(d.app.active, 0);
    assert_eq!(d.app.tabs.len(), 2);
    fs::write(&path, "外部更改").unwrap();
    d.shortcut("mod-s");
    d.drain();
    assert!(d.app.notice.contains("其他程序"), "{}", d.app.notice);
    assert_eq!(fs::read_to_string(&path).unwrap(), "外部更改");
    assert!(d.app.tabs[0].doc.dirty());
    d.shortcut("mod-w");
    d.frame();
    d.click("放弃更改");
    assert_eq!(d.app.tabs.len(), 1);
    let pick = d.shortcut("mod-o").file_dialog.unwrap().0;
    d.ctx.input.file_dialog = Some((pick, vec![path]));
    d.frame();
    d.drain();
    assert_eq!(d.app.tabs[d.app.active].doc.text(), "外部更改");
}

#[test]
fn files_and_recovery_copies_survive_without_worker_threads() {
    use joytext::document::{Encoding, Eol};
    use std::sync::atomic::AtomicUsize;

    // A system out of threads runs each job on the caller instead: nothing is lost but the wait.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("inline.txt");
    let woken = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&woken);
    let waker = cpui::Waker::new(move || {
        count.fetch_add(1, Ordering::Relaxed);
    });
    let mut d = Desktop::new();
    for slot in [
        &mut d.app.worker,
        &mut d.app.search_worker,
        &mut d.app.directory_worker,
    ] {
        *slot = Some(Worker::inline(waker.clone()));
    }
    d.type_text("同步完成");
    let dialog = d.shortcut("mod-shift-s").file_dialog.unwrap().0;
    d.ctx.input.file_dialog = Some((dialog, vec![path.clone()]));
    d.frame();
    d.drain();
    assert_eq!(fs::read_to_string(&path).unwrap(), "同步完成");
    assert!(d.app.saving.is_empty());
    assert!(woken.load(Ordering::Relaxed) > 0);
    d.app.blank();
    d.ctx.input.dropped.push(path.clone());
    d.frame();
    d.drain();
    assert_eq!(d.app.tabs[d.app.active].doc.text(), "同步完成");

    // So does the writer of recovery copies.
    let (mut recovery, _, _) = recovery::Recovery::open(dir.path()).unwrap();
    let copy = recovery.allocate();
    let draft = |name: &str| recovery::Draft {
        name: name.into(),
        original: None,
        snapshot: Document::blank(Encoding::Utf8, Eol::Lf).snapshot(),
    };
    recovery.write_now(copy.clone(), Some(draft("inline.txt")));
    assert!(copy.is_file());
    assert!(recovery.error().is_none());
    recovery.write_now(
        dir.path().join("missing").join("copy.json"),
        Some(draft("unwritable")),
    );
    assert!(recovery.error().is_some());
}

#[test]
fn wrapping_and_cell_positions_share_grapheme_boundaries() {
    let line = line::Line::new("汉\te\u{301}👩‍🚀x".into(), vec![], 4, 5);
    assert_eq!(line.parts(), 2);
    assert_eq!(line.stop(line.segment(1).start).cell, 5);
    assert_eq!(line.stop(line.at_scalar(3)).cell, 4);
    assert_eq!(line.stop(line.nearest(1, 1.6)).scalar, 7);
    let mut d = Desktop::new();
    d.type_text(&"A中".repeat(160));
    d.shortcut("mod-alt-w");
    d.frame();
    assert!(d.app.prefs.wrap);
    let end = d.app.tabs[0].doc.selection().caret;
    d.key(Key::Up);
    assert!(d.app.tabs[0].doc.selection().caret < end);
    d.key(Key::Down);
    assert_eq!(d.app.tabs[0].doc.selection().caret, end);
}

#[test]
#[cfg(target_os = "macos")]
fn command_arrows_keep_the_modifiers_at_keypress() {
    let mut d = Desktop::new();
    d.type_text("第一行\n第二行\n末行");
    d.ctx.input.shortcuts.push(Shortcut::command(Key::Up));
    d.key(Key::Up);
    assert_eq!(d.app.tabs[0].doc.selection().caret, 0);
    d.ctx
        .input
        .shortcuts
        .push(Shortcut::command(Key::Down).shift());
    d.key(Key::Down);
    assert_eq!(d.app.tabs[0].doc.selected_text(), "第一行\n第二行\n末行");
}

#[test]
fn update_restart_can_be_cancelled_with_dirty_tabs() {
    let mut desktop = Desktop::new();
    desktop.type_text("未保存的修改");
    desktop.app.closing = Some(Target::Update);
    desktop.frame();
    desktop.frame();
    assert_eq!(desktop.app.prompt, Some(desktop.app.tabs[0].id));
    desktop.click("取消");
    assert!(desktop.app.closing.is_none());
    assert!(desktop.app.restart.take().is_none());
    assert!(desktop.app.tabs[0].doc.dirty());
    assert_eq!(desktop.app.tabs[0].doc.text(), "未保存的修改");
}

#[cfg(target_os = "linux")]
#[test]
fn debian_restart_preserves_edits_on_cancel_and_reopens_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("有空格的 文件.txt");
    fs::write(&path, "original").unwrap();
    let mut d = Desktop::new();
    d.app.initial.push(path.clone());
    d.frame();
    d.drain();
    d.type_text("修改");
    d.app.updater = updater::Updater::installed_for_test();
    d.frame();
    d.click("有可用更新");
    d.click("立即重启");
    d.click("取消");
    assert!(d.app.restart.take().is_none());
    assert!(d.app.tabs[d.app.active].doc.dirty());
    d.click("有可用更新");
    d.click("立即重启");
    d.click("保存");
    d.drain();
    let command = d.app.restart.take().unwrap();
    assert_eq!(command.get_program(), "/usr/bin/joytext");
    assert_eq!(command.get_args().collect::<Vec<_>>(), [path.as_os_str()]);
    assert!(fs::read_to_string(path).unwrap().contains("修改"));
}

#[test]
fn clipboard_indentation_and_pointer_work_in_a_small_window() {
    let mut d = Desktop::new();
    d.screen = Offscreen::with_fonts(560.0, 360.0, 1.0, &settings::start_fonts()).unwrap();
    d.frame();
    d.frame();
    d.type_text("汉");
    d.key(Key::Tab);
    d.type_text("A");
    assert_eq!(d.app.tabs[0].doc.text(), "汉  A");
    d.key(Key::SelectAll);
    d.ctx.input.push_key(Key::Copy);
    assert_eq!(d.frame().clipboard.as_deref(), Some("汉  A"));
    d.ctx.input.push_key(Key::Cut);
    assert_eq!(d.frame().clipboard.as_deref(), Some("汉  A"));
    assert_eq!(d.app.tabs[0].doc.text(), "");
    d.ctx
        .input
        .shortcuts
        .push(Shortcut::parse("mod-v").unwrap());
    d.type_text("a\nb\nc");
    assert_eq!(d.app.tabs[0].doc.text().len_lines(), 3);
    let tree = d.ctx.accessibility();
    let bounds = tree
        .nodes
        .iter()
        .find(|(_, n)| n.label() == Some("文本编辑区"))
        .unwrap()
        .1
        .bounds()
        .unwrap();
    d.ctx.input.pointer = Some((bounds.x0 as f32 + 104.0, bounds.y0 as f32 + 12.0));
    d.ctx.input.pressed = true;
    d.ctx.input.down = true;
    d.frame();
    d.ctx.input.down = false;
    d.ctx.input.released = true;
    d.frame();
    let doc = &d.app.tabs[0].doc;
    assert_eq!(doc.line_column(doc.selection().caret), (0, 1));
    d.shortcut("mod-n");
    d.frame();
    d.ctx.input.command = true;
    d.ctx.input.push_key(Key::Tab);
    d.shortcut("mod-tab");
    d.ctx.input.command = false;
    d.frame();
    assert_eq!(d.app.active, 0);
    assert_eq!(d.app.tabs[1].doc.text().len_chars(), 0);
}

#[test]
fn preferences_and_stable_key_bindings() {
    let dir = tempfile::tempdir().unwrap();
    let mut prefs = Settings {
        wrap: true,
        ..Settings::default()
    };
    prefs.remember(dir.path().join("a.txt"));
    prefs.write(dir.path()).unwrap();
    let loaded = Settings::read(dir.path()).unwrap();
    assert!(loaded.wrap);
    assert_eq!(loaded.recent, prefs.recent);
    let (keys, issues) = commands::keymap().with_overrides::<Command>("search.find = mod-k");
    assert!(issues.is_empty());
    let mut d = Desktop::new();
    d.ctx.set_keymap(keys);
    d.shortcut("mod-k");
    assert!(d.app.panel == Some(Panel::Find));
}

#[test]
fn go_to_line_and_cancel_after_discarding_during_quit() {
    let mut d = Desktop::new();
    d.type_text("一\n二\n三");
    d.shortcut("mod-g");
    d.frame();
    d.type_text("2");
    d.key(Key::Enter);
    assert_eq!(
        d.app.tabs[0]
            .doc
            .line_column(d.app.tabs[0].doc.selection().caret),
        (1, 0)
    );
    d.shortcut("mod-n");
    d.frame();
    d.type_text("第二个标签");
    assert!(!d.app.close_requested(Window::MAIN));
    d.frame();
    d.click("放弃更改");
    d.click("取消");
    assert!(d.app.closing.is_none());
    assert_eq!(d.app.tabs.len(), 2);
    assert!(d.app.tabs.iter().all(|t| t.doc.dirty()));
}

#[test]
fn large_background_replace_and_stale_completion() {
    let mut d = Desktop::new();
    let raw = "marker first\r\n".repeat(80_000);
    d.app.tabs[0].doc = Document::new(&raw, joytext::document::Encoding::Utf8);
    d.app.tabs[0].view = View::default();
    d.shortcut("mod-h");
    d.frame();
    d.type_text("marker");
    d.app.replacement = "new".into();
    d.click("全部替换");
    d.drain();
    assert_eq!(d.app.tabs[0].doc.text().line(40000), "new first\r\n");
    d.app.tabs[0].doc.undo();
    assert_eq!(d.app.tabs[0].doc.text(), raw.as_str());

    let tab = &mut d.app.tabs[0];
    let task = SearchTask {
        id: tab.id,
        serial: d.app.search_generation.load(Ordering::Relaxed),
        generation: d.app.search_generation.clone(),
        snapshot: tab.doc.snapshot(),
        query: d.app.query.clone(),
        replacement: d.app.replacement.clone(),
        op: SearchOp::ReplaceAll,
        cached: None,
    };
    tab.doc.insert("后来输入");
    let (done, results) = std::sync::mpsc::channel();
    let completion = Completion::Searched {
        task: Box::new(task),
        result: Ok(Arc::new(
            Matches::build(&Document::default(), &d.app.query).unwrap(),
        )),
        updated: Some(ropey::Rope::new()),
    };
    done.send(completion).unwrap();
    d.app.search_worker = Some(Worker::scripted(results));
    d.frame();
    assert!(
        d.app.tabs[0]
            .doc
            .text()
            .line(0)
            .to_string()
            .starts_with("后来输入")
    );
    assert!(d.app.notice.contains("已改变"));
}

#[test]
#[ignore = "release-mode viewport timing"]
fn viewport_latency() {
    let mut d = Desktop::new();
    let raw = "2026-12-10 INFO 工程记录 editor.log status=ready for editing\n".repeat(530_000);
    d.app.tabs[0].doc = Document::new(&raw, joytext::document::Encoding::Utf8);
    d.app.tabs[0].view = View::default();
    d.frame();
    let mut times = Vec::new();
    for n in 0..240 {
        let tab = &mut d.app.tabs[0];
        tab.doc
            .move_to(tab.doc.at_line_column((n * 104729) % 530_000, 8), false);
        tab.view.reveal = true;
        d.ctx.input.text.push('中');
        let start = Instant::now();
        d.frame();
        d.frame();
        times.push(start.elapsed().as_micros());
    }
    times.sort_unstable();
    println!(
        "{} bytes / 530000 lines / 860x520 pixels / 240 random edit + present samples: median {} us, p95 {} us",
        raw.len(),
        times[120],
        times[228]
    );
}

#[test]
fn help_menu_and_markdown_mode_work_in_the_editor() {
    let mut d = Desktop::new();
    assert!(
        d.ctx
            .accessibility()
            .nodes
            .iter()
            .all(|(_, node)| node.value() != Some("JoyText"))
    );
    d.shortcut("f1");
    d.frame();
    assert_eq!(d.app.help, Some(Command::Help));
    d.click("确定");
    assert!(d.app.help.is_none());
    d.click("帮助");
    d.click("Markdown 语法速查");
    assert_eq!(d.app.help, Some(Command::MarkdownHelp));
    for (topic, example) in [
        (M::MdWriting, M::MdHeadingExample),
        (M::MdLists, M::MdBulletExample),
        (M::MdLinks, M::MdReferenceExample),
        (M::MdCode, M::MdTableExample),
    ] {
        d.click(d.app.locale.text(topic));
        assert!(
            d.ctx
                .accessibility()
                .nodes
                .iter()
                .any(|(_, n)| n.value() == Some(d.app.locale.text(example)))
        );
    }
    d.click("确定");
    d.click("帮助");
    d.click("关于 JoyText");
    assert_eq!(d.app.help, Some(Command::About));
    assert!(d.ctx.accessibility().nodes.iter().any(|(_, node)| {
        node.role() == Role::Link
            && node.label() == Some("https://github.com/willmove/joytext")
            && node.supports_action(AccessAction::Click)
    }));
    d.click("确定");
    d.click("格式");
    d.click("语法高亮");
    d.click("Markdown");
    assert_eq!(d.app.tabs[0].language(), &syntax::MARKDOWN);
    let source = "# 标题\n```rust\nlet n = 42;\n```";
    d.type_text(source);
    let doc = &d.app.tabs[0].doc;
    assert_eq!(doc.text(), doc.eol().normalize(source).as_ref());
}

#[test]
fn keyboard_multicaret_applies_text_and_restores_all_carets_on_undo() {
    let mut d = Desktop::new();
    let eol = d.app.tabs[0].doc.eol();
    let original = eol.normalize("中a\n中b\n中c");
    let edited = eol.normalize("中👩‍🚀a\n中👩‍🚀b\n中👩‍🚀c");
    d.type_text(&original);
    d.app.tabs[0].doc.select(1, 1);
    d.frame();
    for _ in 0..2 {
        d.ctx.input.push_key(Key::Down);
        d.shortcut("mod-alt-down");
    }
    assert_eq!(d.app.tabs[0].doc.selections().count(), 3);
    d.type_text("👩‍🚀");
    assert_eq!(d.app.tabs[0].doc.text(), edited.as_ref());
    d.key(Key::Backspace);
    assert_eq!(d.app.tabs[0].doc.text(), original.as_ref());
    d.ctx.input.push_key(Key::Undo);
    d.shortcut("mod-z");
    assert_eq!(d.app.tabs[0].doc.text(), edited.as_ref());
    assert_eq!(d.app.tabs[0].doc.selections().count(), 3);
    d.key(Key::Escape);
    assert_eq!(d.app.tabs[0].doc.selections().count(), 1);
}

#[test]
#[ignore = "release-mode viewport timing for a single logical line"]
fn long_line_latency() {
    let mut d = Desktop::new();
    for (label, record, repeats) in [
        ("ASCII", "2026-12-10 INFO editor.log status=ready ", 27_000),
        ("mixed LTR", "2026-12-10 INFO 编辑器\tΔοκιμή 🧭 ", 24_000),
        (
            "mixed RTL",
            "2026-12-10 English العربية עברית 123 中文 🔎 ",
            280,
        ),
    ] {
        let text = record.repeat(repeats);
        for wrap in [false, true] {
            d.app.prefs.wrap = wrap;
            d.app.tabs[0].doc = Document::new(&text, joytext::document::Encoding::Utf8);
            d.app.tabs[0].view = View::default();
            let start = Instant::now();
            d.frame();
            let first = start.elapsed();
            let count = d.app.tabs[0].doc.text().len_chars();
            let mut times = Vec::new();
            for n in 0..40 {
                let tab = &mut d.app.tabs[0];
                tab.doc
                    .move_to(tab.doc.boundary((n * 104729) % count, true), false);
                tab.view.reveal = true;
                d.ctx.input.text.push('x');
                let start = Instant::now();
                d.frame();
                d.frame();
                times.push(start.elapsed().as_secs_f64() * 1000.0);
            }
            times.sort_by(f64::total_cmp);
            println!(
                "{label}, {} bytes, wrap={wrap}: first {:.2} ms, edit + present median {:.2} ms, p95 {:.2} ms",
                text.len(),
                first.as_secs_f64() * 1000.0,
                times[20],
                times[37]
            );
        }
    }
}

#[test]
fn pointer_adds_a_caret_at_the_visual_position_in_bidi_text() {
    let mut d = Desktop::new();
    let raw = "Latin שלום العربية 中文 e\u{301} 👩‍🚀";
    d.type_text(raw);
    d.app.tabs[0].doc.select(0, 0);

    let fonts = cpui::FontSystem::new(&settings::start_fonts()).unwrap();
    let font = cpui::Font::mono(f32::from(d.app.prefs.font_size));
    let byte = "Latin של".len();
    let x = fonts.caret_x(font, raw, cpui::TextDirection::Ltr, byte);
    let gutter = 22.0 + 2.0 * fonts.measure(font, "0");
    let tree = d.ctx.accessibility();
    let bounds = tree
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some("文本编辑区"))
        .unwrap()
        .1
        .bounds()
        .unwrap();
    d.ctx.input.pointer = Some((bounds.x0 as f32 + gutter + x, bounds.y0 as f32 + 12.0));
    d.ctx.input.command = true;
    d.ctx.input.pressed = true;
    d.ctx.input.down = true;
    d.frame();
    d.ctx.input.command = false;
    d.ctx.input.down = false;
    d.ctx.input.released = true;
    d.frame();

    let doc = &d.app.tabs[0].doc;
    assert_eq!(doc.selection().caret, raw[..byte].chars().count());
    assert_eq!(doc.selections().count(), 2);
    d.type_text("字");
    assert_eq!(
        d.app.tabs[0].doc.text(),
        "字Latin של字ום العربية 中文 e\u{301} 👩‍🚀"
    );
}

#[test]
fn syntax_picker_can_find_a_grammar_by_extension_and_restore_detection() {
    let mut d = Desktop::new();
    d.click("格式");
    d.click("语法高亮");
    d.click("选择语法…");
    d.type_text(".swift");
    d.key(Key::Enter);
    assert_eq!(d.app.tabs[0].language().name, "Swift");

    d.click("格式");
    d.click("语法高亮");
    d.click("按文件类型自动识别");
    assert!(d.app.tabs[0].language.is_none());
}

#[test]
fn language_menu_updates_the_live_editor_and_saves_each_selection() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("settings.json"), r#"{"wrap":true}"#).unwrap();
    let old_prefs = Settings::read(dir.path()).unwrap();
    assert_eq!(old_prefs.language, InterfaceLanguage::System);
    assert!(old_prefs.wrap);

    let mut d = Desktop::new();
    d.app.config = Some(dir.path().to_owned());
    d.app.tabs[0].doc.insert("Unsaved document");
    for language in InterfaceLanguage::ALL {
        let old = d.app.locale;
        d.click(old.text(M::View));
        d.click(old.text(M::InterfaceLanguage));
        d.click(language.name(old));
        assert_eq!(d.app.locale, language);
        assert_eq!(Settings::read(dir.path()).unwrap().language, language);
        assert_eq!(
            d.app.tabs[0].title(language),
            language.format(M::Untitled, &[&1]).to_string()
        );

        d.shortcut("mod-f");
        let tree = d.ctx.accessibility();
        assert!(
            tree.nodes
                .iter()
                .any(|(_, node)| node.label() == Some(language.text(M::Query)))
        );
        d.key(Key::Escape);
    }
    d.shortcut("mod-w");
    d.frame();
    d.click("Cancelar");
    assert!(d.app.closing.is_none());
    assert_eq!(d.app.tabs[0].doc.text(), "Unsaved document");
}

#[test]
fn preferences_menu_shortcut_and_interface_language_setting() {
    let dir = tempfile::tempdir().unwrap();
    let mut d = Desktop::new();
    d.app.config = Some(dir.path().to_owned());

    d.click("文件");
    d.click("系统偏好设置…");
    assert!(
        d.ctx
            .accessibility()
            .nodes
            .iter()
            .any(|(_, node)| node.label() == Some("系统偏好设置") && node.role() == Role::Dialog)
    );
    d.click("完成");
    assert!(
        d.ctx
            .accessibility()
            .nodes
            .iter()
            .all(|(_, node)| node.role() != Role::Dialog)
    );

    d.shortcut("mod-,");
    d.frame();
    assert!(
        d.ctx
            .accessibility()
            .nodes
            .iter()
            .any(|(_, node)| node.label() == Some("系统偏好设置") && node.role() == Role::Dialog)
    );

    // Switch interface language inside Preferences -> General.
    d.click("界面语言");
    d.click("English");
    assert_eq!(d.app.locale, InterfaceLanguage::English);
    assert_eq!(
        Settings::read(dir.path()).unwrap().language,
        InterfaceLanguage::English
    );
    assert!(
        d.ctx
            .accessibility()
            .nodes
            .iter()
            .any(|(_, node)| node.label() == Some("Preferences") && node.role() == Role::Dialog)
    );
    d.click("Done");
}

#[test]
fn font_presets_line_spacing_and_paragraph_spacing_affect_layout_and_hit_testing() {
    use settings::{FontPreset, SERIF_FONT_KIND};

    let dir = tempfile::tempdir().unwrap();
    let mut prefs = Settings {
        language: InterfaceLanguage::SimplifiedChinese,
        ..Settings::default()
    };
    let (fonts, _, _) = prefs.startup_font_set(InterfaceLanguage::SimplifiedChinese);
    let mut ctx = Context::new(Theme::light());
    ctx.set_locale(Locale::zh_cn());
    ctx.set_keymap(commands::keymap());
    let mut d = Desktop {
        app: Editor::new(
            prefs.clone(),
            Some(dir.path().to_owned()),
            vec![],
            String::new(),
        ),
        ctx,
        screen: Offscreen::with_fonts(860.0, 520.0, 1.0, &fonts).unwrap(),
    };
    d.frame();
    d.frame();

    d.type_text("let alpha = 1;\nlet beta = 2;\nlet gamma = 3;");
    d.app.tabs[0].language = syntax::by_name("Rust");
    d.frame();

    let base_line_h = d.app.tabs[0].view.line_height();
    let base_y0 = d.app.tabs[0].view.visible_row_y(0).unwrap();
    let base_y1 = d.app.tabs[0].view.visible_row_y(1).unwrap();
    assert!((base_y1 - base_y0 - base_line_h).abs() < 0.01);

    // Increase line spacing and paragraph spacing.
    d.app.prefs.line_height = 2.4;
    d.app.prefs.paragraph_spacing = 18;
    d.app.prefs.font_size = 20;
    d.app.prefs.font_weight = 700;
    d.frame();

    let tall_line_h = d.app.tabs[0].view.line_height();
    assert!(tall_line_h > base_line_h + 15.0);
    let y0 = d.app.tabs[0].view.visible_row_y(0).unwrap();
    let y1 = d.app.tabs[0].view.visible_row_y(1).unwrap();
    let y2 = d.app.tabs[0].view.visible_row_y(2).unwrap();
    assert!((y1 - y0 - (tall_line_h + 18.0)).abs() < 0.01);
    assert!((y2 - y1 - (tall_line_h + 18.0)).abs() < 0.01);

    // Click inside logical line 2 (index 2) and verify hit testing accounts for paragraph spacing.
    let bounds = d
        .ctx
        .accessibility()
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some("文本编辑区"))
        .unwrap()
        .1
        .bounds()
        .unwrap();
    d.ctx.input.pointer = Some((bounds.x0 as f32 + 120.0, bounds.y0 as f32 + y2 + 10.0));
    d.ctx.input.pressed = true;
    d.ctx.input.down = true;
    d.frame();
    d.ctx.input.down = false;
    d.ctx.input.released = true;
    d.frame();
    let (line, _) = d.app.tabs[0]
        .doc
        .line_column(d.app.tabs[0].doc.selection().caret);
    assert_eq!(line, 2);

    // Wrapped visual rows within the same logical line do NOT add paragraph spacing between them.
    d.app.prefs.wrap = true;
    d.app.tabs[0].doc = Document::new(
        &format!("{}\nnext", "A".repeat(120)),
        joytext::document::Encoding::Utf8,
    );
    d.app.tabs[0].view = View::default();
    d.frame();
    let wy0 = d.app.tabs[0].view.visible_row_y(0).unwrap();
    let wy1 = d.app.tabs[0].view.visible_row_y(1).unwrap();
    let wy2 = d.app.tabs[0].view.visible_row_y(2).unwrap();
    assert!((wy1 - wy0 - d.app.tabs[0].view.line_height()).abs() < 0.01);
    assert!((wy2 - wy1 - (d.app.tabs[0].view.line_height() + 18.0)).abs() < 0.01);

    // Proportional font preset (Sans-Serif & Serif) shapes syntax-highlighted lines cleanly.
    d.app.prefs.wrap = false;
    d.app.prefs.font_preset = FontPreset::SansSerif;
    d.frame();
    assert!(d.app.tabs[0].view.is_proportional());
    assert_eq!(d.app.prefs.editor_font(None).kind, cpui::FontKind::Ui);

    d.app.prefs.font_preset = FontPreset::Serif;
    d.frame();
    assert_eq!(d.app.prefs.editor_font(None).kind, SERIF_FONT_KIND);

    // Custom font persistence & validation.
    prefs.font_preset = FontPreset::Custom;
    prefs.font_family = "DejaVu Sans Mono".into();
    prefs.line_height = 1.85;
    prefs.paragraph_spacing = 12;
    prefs.write(dir.path()).unwrap();
    let loaded = Settings::read(dir.path()).unwrap();
    assert_eq!(loaded.font_preset, FontPreset::Custom);
    assert_eq!(loaded.font_family, "DejaVu Sans Mono");
    assert!((loaded.line_height - 1.85).abs() < 0.001);
    assert_eq!(loaded.paragraph_spacing, 12);
    assert!(loaded.font_restart_needed(None));
    assert!(!loaded.font_restart_needed(Some("DejaVu Sans Mono")));
}

#[test]
fn shortcut_customization_records_handles_conflicts_persists_and_resets() {
    let dir = tempfile::tempdir().unwrap();
    let mut d = Desktop::new();
    d.app.config = Some(dir.path().to_owned());

    d.shortcut("mod-,");
    d.frame();
    d.click("快捷键");

    // Start recording Find, press Escape: cancels recording without closing Preferences.
    d.click("查找…: 设置");
    assert_eq!(d.app.preferences.recording, Some(Command::Find));
    d.key(Key::Escape);
    assert_eq!(d.app.preferences.recording, None);
    assert!(
        d.ctx
            .accessibility()
            .nodes
            .iter()
            .any(|(_, node)| node.label() == Some("系统偏好设置") && node.role() == Role::Dialog)
    );

    // Record mod-k for Find.
    d.click("查找…: 设置");
    d.shortcut("mod-k");
    d.frame();
    assert_eq!(d.app.preferences.recording, None);
    assert_eq!(
        d.ctx.keymap().keys(Command::Find).collect::<Vec<_>>(),
        vec![Shortcut::parse("mod-k").unwrap()]
    );
    let conf = fs::read_to_string(dir.path().join("keymap.conf")).unwrap();
    assert!(conf.contains("search.find = mod-k"), "{conf}");

    // Close Preferences and verify live shortcut mod-k opens Find!
    d.click("完成");
    d.shortcut("mod-k");
    d.frame();
    assert_eq!(d.app.panel, Some(Panel::Find));
    d.key(Key::Escape);

    // Reopen Preferences and test conflict reassignment + key swap round-trip.
    d.shortcut("mod-,");
    d.frame();
    d.click("快捷键");
    d.click("保存: 设置");
    d.shortcut("mod-k");
    d.frame();
    assert_eq!(
        d.ctx.keymap().keys(Command::Save).collect::<Vec<_>>(),
        vec![Shortcut::parse("mod-k").unwrap()]
    );
    assert_eq!(d.ctx.keymap().keys(Command::Find).count(), 0);
    assert!(
        d.ctx
            .accessibility()
            .nodes
            .iter()
            .any(|(_, node)| node.role() == Role::Alert
                && node.value().is_some_and(|v| v.contains("改绑")))
    );

    // Verify swapped keymap serializes and reloads with zero warnings.
    let (swapped, _) = commands::keymap().with_overrides::<Command>(
        "search.find =\nsearch.replace =\nsearch.find = mod-h\nsearch.replace = mod-f\n",
    );
    let serialized = commands::serialize_overrides(&swapped);
    let (reloaded, warnings) = commands::keymap().with_overrides::<Command>(&serialized);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(
        reloaded.keys(Command::Find).collect::<Vec<_>>(),
        vec![Shortcut::parse("mod-h").unwrap()]
    );
    assert_eq!(
        reloaded.keys(Command::Replace).collect::<Vec<_>>(),
        vec![Shortcut::parse("mod-f").unwrap()]
    );

    // Reset all shortcuts restores defaults and removes keymap.conf.
    d.click("恢复全部默认快捷键");
    assert_eq!(
        d.ctx.keymap().keys(Command::Find).collect::<Vec<_>>(),
        vec![Shortcut::parse("mod-f").unwrap()]
    );
    assert_eq!(
        d.ctx.keymap().keys(Command::Save).collect::<Vec<_>>(),
        vec![Shortcut::parse("mod-s").unwrap()]
    );
    assert!(!dir.path().join("keymap.conf").exists());
}

#[test]
fn save_and_restore_preferences_handle_formatting_defaults_autosave_recovery_and_reset() {
    use joytext::document::{Encoding, Eol};
    use settings::DefaultEol;

    let temp = tempfile::tempdir().unwrap();
    let config = temp.path().join("config");
    let file_a = temp.path().join("alpha.txt");
    let file_b = temp.path().join("beta.txt");
    fs::write(&file_a, "line1   \nline2").unwrap();
    fs::write(&file_b, "second file\n").unwrap();

    let mut d = Desktop::new();
    d.app.config = Some(config.clone());
    d.app.restore_recovery();

    // Open Preferences -> Save & Restore and enable formatting & defaults.
    d.shortcut("mod-,");
    d.frame();
    d.click("保存与恢复");
    d.click("保存时清除行尾空白");
    d.click("保存时确保末尾换行");
    d.click("新建文档默认编码");
    d.click("UTF-8 BOM");
    d.click("新建文档默认行尾");
    d.click("LF");
    d.click("启动时恢复上次打开的文件");
    d.click("完成");

    // New tabs respect configured default encoding and EOL.
    d.shortcut("mod-n");
    d.frame();
    assert_eq!(d.app.tabs[d.app.active].doc.encoding(), Encoding::Utf8Bom);
    assert_eq!(d.app.tabs[d.app.active].doc.eol(), Eol::Lf);
    assert!(!d.app.tabs[d.app.active].doc.dirty());
    d.shortcut("mod-w");
    d.frame();

    // Explicit save applies trim_trailing_on_save & insert_final_newline.
    d.app.initial.push(file_a.clone());
    d.app.initial.push(file_b.clone());
    d.frame();
    d.drain();
    d.app.activate(0);
    d.frame();
    d.shortcut("mod-s");
    d.drain();
    assert_eq!(fs::read_to_string(&file_a).unwrap(), "line1\nline2\n");

    // Verify session files & active tab persisted to settings.json.
    let saved_prefs = Settings::read(&config).unwrap();
    assert!(saved_prefs.restore_session);
    assert_eq!(saved_prefs.default_encoding, Encoding::Utf8Bom);
    assert_eq!(saved_prefs.default_eol, DefaultEol::Lf);
    assert_eq!(saved_prefs.session_files.len(), 2);
    assert_eq!(saved_prefs.session_active, 0);

    // Auto-save writes dirty named file once interval elapses.
    d.app.prefs.auto_save = true;
    d.app.prefs.auto_save_interval = 1;
    d.app.tabs[0].doc.insert("auto ");
    d.frame();
    assert!(d.app.tabs[0].doc.dirty());
    std::thread::sleep(Duration::from_millis(1050));
    d.frame();
    d.drain();
    assert!(!d.app.tabs[0].doc.dirty());
    assert!(fs::read_to_string(&file_a).unwrap().starts_with("auto "));

    // Disabling crash recovery drops active recovery writer and cleans up.
    d.shortcut("mod-,");
    d.frame();
    d.click("保存与恢复");
    d.click("启用崩溃恢复（自动备份未保存草稿）");
    assert!(!d.app.prefs.crash_recovery);
    assert!(d.app.recovery.is_none());

    // Clear recent & reset all preferences.
    assert!(!d.app.prefs.recent.is_empty());
    d.click("清除最近文件");
    assert!(d.app.prefs.recent.is_empty());
    d.click("恢复全部默认设置");
    assert!(d.app.prefs.crash_recovery);
    assert!(!d.app.prefs.auto_save);
    assert!(!d.app.prefs.trim_trailing_on_save);
    assert!(!d.app.prefs.restore_session);
    assert_eq!(d.app.prefs.default_encoding, Encoding::Utf8);
    assert_eq!(d.app.prefs.default_eol, DefaultEol::System);
}

#[test]
fn syntax_menu_displays_common_and_alphabetical_submenus_for_languages() {
    let mut d = Desktop::new();

    d.click("格式");
    d.click("语法高亮");
    d.click("常用语言与格式");
    d.click("Rust");
    assert_eq!(d.app.tabs[0].language().name, "Rust");
    d.key(Key::Escape);
    d.key(Key::Escape);
    d.key(Key::Escape);

    d.click("格式");
    d.click("语法高亮");
    d.click("M – P");
    d.click("Python");
    assert_eq!(d.app.tabs[0].language().name, "Python");
    d.key(Key::Escape);
    d.key(Key::Escape);
    d.key(Key::Escape);

    d.click("格式");
    d.click("语法高亮");
    d.click("T – Z");
    d.click("WGSL");
    assert_eq!(d.app.tabs[0].language().name, "WGSL");
}

#[test]
fn startup_restores_session_and_custom_font_and_typography_ui_validates_fonts() {
    use settings::FontPreset;

    let temp = tempfile::tempdir().unwrap();
    let config = temp.path().join("config");
    let file_a = temp.path().join("first.rs");
    let file_b = temp.path().join("second.md");
    fs::write(&file_a, "fn main() {}\n").unwrap();
    fs::write(&file_b, "# Hello\n").unwrap();

    // A font file of JoyText's own: the machine's fonts need not be named or open at all.
    let Some(cpui::FontSpec::Bytes(font)) = settings::reserve_fonts(true).pop() else {
        unreachable!("the reserve fonts end with the bundled font");
    };
    let font_file = temp.path().join("custom-font.ttf");
    fs::write(&font_file, font).unwrap();
    let sample_font = font_file.to_string_lossy().into_owned();

    let saved = Settings {
        language: InterfaceLanguage::SimplifiedChinese,
        font_preset: FontPreset::Custom,
        font_family: sample_font.clone(),
        restore_session: true,
        session_files: vec![file_a.clone(), file_b.clone()],
        session_active: 0,
        ..Settings::default()
    };
    saved.write(&config).unwrap();

    let (app, options) = Editor::startup_with_dir(Some(config.clone()), vec![]);
    assert_eq!(
        app.loaded_custom_font.as_deref(),
        Some(sample_font.as_str())
    );
    let mut ctx = Context::new(Theme::light());
    ctx.set_locale(options.locale);
    ctx.set_keymap(options.keymap);
    let mut d = Desktop {
        app,
        ctx,
        screen: Offscreen::with_fonts(960.0, 620.0, 1.0, &options.fonts).unwrap(),
    };
    d.frame();
    d.drain();
    assert_eq!(d.app.tabs.len(), 2);
    assert_eq!(d.app.active, 0);
    assert_eq!(d.app.tabs[0].name, "first.rs");
    assert_eq!(Settings::read(&config).unwrap().session_files.len(), 2);

    // Open Preferences -> Font & Spacing and validate invalid vs valid custom font.
    d.shortcut("mod-,");
    d.frame();
    d.click("字体与排版");
    d.wait_for(|d| d.app.preferences.detected_fonts.is_some());
    d.app.preferences.custom_font_draft = "NonExistentJoyTextFont999".into();
    d.frame();
    d.click("应用");
    assert!(
        d.ctx
            .accessibility()
            .nodes
            .iter()
            .any(|(_, node)| node.role() == Role::Alert
                && node.value().is_some_and(|v| v.contains("未找到字体")))
    );
    d.app.preferences.custom_font_draft = sample_font;
    d.frame();
    d.click("应用");
    assert!(
        d.ctx
            .accessibility()
            .nodes
            .iter()
            .any(|(_, node)| node.role() == Role::Alert
                && node.value().is_some_and(|v| v.contains("字体已生效")))
    );
    d.click("恢复默认字体与间距");
    assert_eq!(d.app.prefs.font_preset, FontPreset::Monospace);
    assert_eq!(d.app.prefs.font_size, settings::FONT_SIZE_DEFAULT);
    assert!((d.app.prefs.line_height - settings::LINE_HEIGHT_DEFAULT).abs() < 0.001);
    assert_eq!(d.app.prefs.paragraph_spacing, 0);
}

#[test]
fn reserve_fonts_open_without_the_system_and_stay_short_enough() {
    use cpui::FontSpec;

    for monospaced in [true, false] {
        let specs = settings::reserve_fonts(monospaced);
        // CPUI reads the first 16 of a list, so the bundled font has to be among them.
        assert!(specs.len() <= 16, "{monospaced}: {}", specs.len());
        let Some(FontSpec::Bytes(font)) = specs.last() else {
            panic!("the bundled font comes last");
        };
        assert!(FontSpec::Bytes(font).check().is_ok());
    }
}

#[cfg(target_os = "linux")]
#[test]
fn startup_falls_back_to_reserve_fonts_without_system_fonts() {
    // Fontconfig is configured once per process: the test runs itself again with a
    // configuration that lists no font at all.
    const CHILD: &str = "JOYTEXT_TEST_WITHOUT_FONTS";
    if let Some(file) = std::env::var_os(CHILD) {
        assert_eq!(
            std::env::var_os("FONTCONFIG_FILE").as_deref(),
            Some(file.as_os_str())
        );
        assert!(
            cpui::Offscreen::with_fonts(80.0, 60.0, 1.0, &cpui::FontSet::default()).is_err(),
            "fontconfig still offers a font"
        );
        let (app, options) = Editor::startup_with_dir(None, vec![]);
        assert!(settings::fonts_open(&options.fonts), "{}", app.notice);
        let notice = app.notice.clone();
        assert!(
            notice.starts_with(app.locale.text(M::ReserveFont)),
            "{notice}"
        );
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("fonts.conf");
    fs::write(
        &file,
        r#"<fontconfig><selectfont><rejectfont><glob>*</glob></rejectfont></selectfont></fontconfig>"#,
    )
    .unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "desktop::tests::startup_falls_back_to_reserve_fonts_without_system_fonts",
            "--nocapture",
        ])
        .env(CHILD, &file)
        .env("FONTCONFIG_FILE", &file)
        .env("JOYTEXT_NO_DIALOG", "1")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn double_click_on_blank_tab_bar_area_opens_a_new_tab() {
    let mut d = Desktop::new();
    let base = Instant::now();
    let click_at = |d: &mut Desktop, at: (f32, f32), ms: u64| {
        d.ctx.input.time = Some(base + Duration::from_millis(ms));
        d.ctx.input.pointer = Some(at);
        d.ctx.input.pressed = true;
        d.ctx.input.down = true;
        d.frame();
        d.ctx.input.released = true;
        d.ctx.input.down = false;
        d.frame();
        d.ctx.input.time = None;
    };
    let tab_rects = |d: &Desktop| {
        d.ctx
            .accessibility()
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == Role::Tab)
            .map(|(_, n)| n.bounds().unwrap())
            .collect::<Vec<_>>()
    };

    d.frame();
    let first = tab_rects(&d)[0];
    let blank = (
        first.x1 as f32 + 150.0,
        ((first.y0 + first.y1) / 2.0) as f32,
    );

    click_at(&mut d, blank, 1000);
    assert_eq!(d.app.tabs.len(), 1);
    click_at(&mut d, blank, 3000);
    assert_eq!(d.app.tabs.len(), 1);

    click_at(&mut d, blank, 5000);
    assert_eq!(d.app.tabs.len(), 1);
    click_at(&mut d, blank, 5150);
    assert_eq!(d.app.tabs.len(), 2);
    assert_eq!(d.app.active, 1);

    let tab = tab_rects(&d)[0];
    let on_tab = (
        ((tab.x0 + tab.x1) / 2.0) as f32,
        ((tab.y0 + tab.y1) / 2.0) as f32,
    );
    click_at(&mut d, on_tab, 6000);
    click_at(&mut d, on_tab, 6150);
    assert_eq!(d.app.tabs.len(), 2);
    assert_eq!(d.app.active, 0);

    let rects = tab_rects(&d);
    let last = *rects.last().unwrap();
    let next_blank = (last.x1 as f32 + 150.0, ((last.y0 + last.y1) / 2.0) as f32);
    click_at(&mut d, next_blank, 7000);
    click_at(&mut d, next_blank, 7150);
    assert_eq!(d.app.tabs.len(), 3);
}

#[test]
fn markdown_footnote_clicks_reach_the_end_and_return_to_the_reference() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("notes.md");
    let body = "中间段落\n\n".repeat(70);
    fs::write(
        &path,
        format!("正文[^ref]。\n\n[^ref]: 注释\n\n{body}## 尾部"),
    )
    .unwrap();
    let mut d = Desktop::new();
    d.app.initial.push(path);
    d.frame();
    d.drain();
    d.shortcut("mod-shift-m");
    d.frame();
    let visible = |d: &Desktop, name: &str| {
        d.ctx.accessibility().nodes.iter().any(|(_, node)| {
            node.label() == Some(name)
                && node.bounds().is_some_and(|r| r.y0 < 520.0 && r.y1 > 100.0)
        })
    };
    assert!(visible(&d, "[1]"));
    d.click("[1]");
    d.wait_for(|d| visible(d, "  ↩"));
    assert!(!visible(&d, "[1]"));
    d.click("  ↩");
    d.wait_for(|d| visible(d, "[1]"));
}

#[test]
fn markdown_preview_split_full_live_edit_tasks_links_and_copy() {
    let temp = tempfile::tempdir().unwrap();
    let main_md = temp.path().join("guide.md");
    let other_md = temp.path().join("other.md");
    let png_path = temp.path().join("logo.png");
    // Minimal valid 1x1 PNG.
    const RED_PNG: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xde, 0x00, 0x00, 0x00, 0x0c, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8,
        0xcf, 0xc0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0xc9, 0xfe, 0x92, 0xef, 0x00, 0x00, 0x00,
        0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];
    fs::write(&png_path, RED_PNG).unwrap();
    fs::write(&other_md, "# 另一个文档\n").unwrap();
    fs::write(
        &main_md,
        "# 主标题\n\n- [ ] 待办事项\n\n参见 [说明文档](other.md) 与 [跳到末尾](#末尾)。\n\n```rust\nlet v = 7;\n```\n\n![红色图标](logo.png)\n\n## 末尾\n",
    )
    .unwrap();

    let mut d = Desktop::new();
    d.app.initial.push(main_md);
    d.frame();
    d.drain();
    assert_eq!(d.app.tabs[0].language(), &syntax::MARKDOWN);
    assert_eq!(d.app.tabs[0].preview_mode, PreviewMode::Source);
    assert!(d.app.tabs[0].preview.is_none());

    // Open Split Preview with Mod+Shift+M.
    d.shortcut("mod-shift-m");
    d.frame();
    assert_eq!(d.app.tabs[0].preview_mode, PreviewMode::Split);
    assert!(
        d.ctx
            .accessibility()
            .nodes
            .iter()
            .any(|(_, n)| n.value() == Some("主标题"))
    );

    // Local PNG loads asynchronously in background and renders as an Image node.
    d.wait_for(|d| {
        d.ctx
            .accessibility()
            .nodes
            .iter()
            .any(|(_, n)| n.role() == Role::Image && n.label() == Some("红色图标"))
    });

    // Live edit updates preview immediately.
    d.app.tabs[0].doc.move_to(0, false);
    d.app.tabs[0].doc.insert("# 实时更新\n\n");
    d.frame();
    assert!(
        d.ctx
            .accessibility()
            .nodes
            .iter()
            .any(|(_, n)| n.value() == Some("实时更新"))
    );

    // Toggling task checkbox in preview edits the Markdown source and supports Undo.
    d.click("待办事项");
    assert!(
        d.app.tabs[0]
            .doc
            .text()
            .to_string()
            .contains("- [x] 待办事项")
    );
    d.key(Key::Undo);
    assert!(
        d.app.tabs[0]
            .doc
            .text()
            .to_string()
            .contains("- [ ] 待办事项")
    );

    // Clicking Copy Code copies the fenced code block contents.
    d.click("复制代码");
    assert!(d.app.notice.contains("代码已复制"));

    // Clicking a relative Markdown link opens the target file in a new tab.
    d.click("说明文档");
    d.drain();
    assert_eq!(d.app.tabs.len(), 2);
    assert_eq!(d.app.active, 1);
    assert!(d.app.tabs[1].doc.text().to_string().contains("另一个文档"));

    // Switch back to tab 0 and test Preview Only mode + Find restoring Split mode.
    d.app.activate(0);
    d.frame();
    d.click("视图");
    d.click("仅预览");
    assert_eq!(d.app.tabs[0].preview_mode, PreviewMode::Full);
    let rev_before = d.app.tabs[0].doc.revision();
    d.shortcut("mod-d");
    assert_eq!(d.app.tabs[0].doc.revision(), rev_before);

    d.shortcut("mod-f");
    d.frame();
    assert_eq!(d.app.tabs[0].preview_mode, PreviewMode::Split);
    d.key(Key::Escape);

    // The source tab no longer has an active preview.
    d.shortcut("mod-shift-m");
    d.frame();
    assert_eq!(d.app.tabs[0].preview_mode, PreviewMode::Source);
    assert!(d.app.tabs[0].preview.is_none());
}

#[test]
fn markdown_split_tracks_window_width_and_user_drag() {
    let mut d = Desktop::new();
    d.app.tabs[0].doc = Document::new("# Split", joytext::document::Encoding::Utf8);
    d.app.tabs[0].language = Some(&syntax::MARKDOWN);
    d.shortcut("mod-shift-m");
    let resize = |d: &mut Desktop, width: f32, fraction: f32| {
        d.screen = Offscreen::with_fonts(width, 520.0, 1.0, &settings::start_fonts()).unwrap();
        for _ in 0..3 {
            d.frame();
        }
        let divider = d
            .ctx
            .accessibility()
            .nodes
            .iter()
            .find(|(_, n)| n.role() == Role::Splitter)
            .and_then(|(_, n)| n.bounds())
            .unwrap();
        let pane = width - divider.x1 as f32;
        let span = width - (divider.x1 - divider.x0) as f32;
        assert!(
            (pane - span * fraction).abs() <= 1.0,
            "width {width} splitter {divider:?}"
        );
        ((divider.x0 + divider.x1) * 0.5) as f32
    };
    resize(&mut d, 860.0, 0.5);
    resize(&mut d, 2229.0, 0.5);
    let x = resize(&mut d, 1005.0, 0.5);
    d.ctx.input.pointer = Some((x, 300.0));
    d.ctx.input.pressed = true;
    d.ctx.input.down = true;
    d.frame();
    d.ctx.input.pointer = Some((x + 150.0, 300.0));
    d.frame();
    d.ctx.input.down = false;
    d.ctx.input.released = true;
    d.frame();
    resize(&mut d, 1805.0, 0.35);
    resize(&mut d, 805.0, 0.35);
}

#[test]
fn markdown_reopen_reuses_only_the_unmodified_tab() {
    let mut d = Desktop::new();
    d.app.tabs[0].doc = Document::new("# First", joytext::document::Encoding::Utf8);
    d.app.tabs[0].language = Some(&syntax::MARKDOWN);
    let toggle = |d: &mut Desktop| {
        d.shortcut("mod-shift-m");
        d.frame();
    };
    toggle(&mut d);
    let original = d.app.tabs[0].preview.as_ref().unwrap().doc.clone();
    toggle(&mut d);
    toggle(&mut d);
    assert!(std::sync::Arc::ptr_eq(
        &original,
        &d.app.tabs[0].preview.as_ref().unwrap().doc
    ));
    toggle(&mut d);
    d.app.tabs[0].doc.insert("Changed ");
    toggle(&mut d);
    assert!(!std::sync::Arc::ptr_eq(
        &original,
        &d.app.tabs[0].preview.as_ref().unwrap().doc
    ));
    toggle(&mut d);
    d.app.blank();
    d.app.tabs[1].language = Some(&syntax::MARKDOWN);
    d.app.tabs[1].doc.insert("# Second");
    d.frame();
    toggle(&mut d);
    assert!(
        d.ctx
            .accessibility()
            .nodes
            .iter()
            .any(|(_, n)| n.value() == Some("Second"))
    );
}

#[test]
fn markdown_large_images_shrink_after_returning_to_split_preview() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("images.md");
    fs::write(dir.path().join("wide.svg"), r#"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="450"><rect width="800" height="450"/></svg>"#).unwrap();
    fs::write(&path, "![wide](wide.svg)").unwrap();
    let mut d = Desktop::new();
    d.app.initial.push(path);
    d.frame();
    d.drain();
    d.app.set_preview_mode(PreviewMode::Full);
    let bounds = |d: &Desktop| {
        d.ctx
            .accessibility()
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::Image && node.label() == Some("wide"))
            .and_then(|(_, node)| node.bounds())
    };
    d.wait_for(|d| bounds(d).is_some());
    let wide = bounds(&d).unwrap();
    assert!(wide.x1 - wide.x0 > 700.0);
    d.app.set_preview_mode(PreviewMode::Split);
    for width in [430.0, 315.0, 550.0] {
        d.app.preview_fraction = width / (860.0 - 5.0);
        for _ in 0..3 {
            d.frame();
        }
        let r = bounds(&d).unwrap();
        let (w, h) = (r.x1 - r.x0, r.y1 - r.y0);
        assert!(
            w <= f64::from(width) - 40.0 && w > f64::from(width) - 70.0,
            "image {w} x {h} in pane {width}"
        );
        assert!((h - w * 450.0 / 800.0).abs() < 1.0);
    }
}

#[test]
fn markdown_images_keep_their_position_when_expanding_the_preview() {
    let mut d = Desktop::new();
    let mut source = "above\n\n".repeat(64);
    source.push_str("![test image](missing.png)\n\n## Image section\n\n");
    source.push_str(&"below\n\n".repeat(64));
    d.app.tabs[0].doc = Document::new(&source, joytext::document::Encoding::Utf8);
    d.app.tabs[0].language = Some(&syntax::MARKDOWN);
    d.shortcut("mod-shift-m");
    d.frame();
    d.app.tabs[0].preview.as_mut().unwrap().pending_jump = Some(64);
    let visible = |d: &Desktop| {
        d.ctx
            .accessibility()
            .nodes
            .iter()
            .any(|(_, node)| node.value() == Some("Image section"))
    };
    d.wait_for(visible);
    for mode in [PreviewMode::Full, PreviewMode::Split] {
        d.app.set_preview_mode(mode);
        d.frame();
        d.frame();
        d.frame();
        assert!(visible(&d), "switching modes lost the image section");
    }
}

#[test]
fn markdown_preview_parses_large_documents_asynchronously() {
    let mut d = Desktop::new();
    let mut big = String::with_capacity(64 * 1024);
    for i in 0..400 {
        big.push_str(&format!(
            "## Section {i}\n\nParagraph {i} with **bold**, *italic*, and `code_{i}` for async preview testing.\n\n"
        ));
    }
    assert!(big.len() >= preview::SYNC_PARSE_LIMIT_BYTES);
    d.app.tabs[0].doc = Document::new(&big, joytext::document::Encoding::Utf8);
    d.app.tabs[0].language = Some(&syntax::MARKDOWN);
    d.frame();

    d.shortcut("mod-shift-m");
    d.frame();
    assert_eq!(d.app.tabs[0].preview_mode, PreviewMode::Split);
    // The first page must already be on screen before the worker's result.
    assert!(
        d.ctx
            .accessibility()
            .nodes
            .iter()
            .any(|(_, n)| n.value() == Some("Section 0"))
    );
    d.wait_for(|d| {
        d.app.tabs[0]
            .preview
            .as_ref()
            .is_some_and(|p| p.initialized && p.doc.blocks.len() >= 800)
    });
    assert!(
        d.ctx
            .accessibility()
            .nodes
            .iter()
            .any(|(_, n)| n.value() == Some("Section 0"))
    );
}

#[test]
#[ignore = "release-mode scroll timing with 48 large local JPEGs"]
fn markdown_preview_image_scroll_times() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let mut source = String::new();
    // Vary the colour and path of every image. File generation is outside the timing.
    for i in 0..48 {
        let path = root.join(format!("frame-{i}.jpg"));
        let rgb = image::RgbImage::from_fn(1600, 900, |x, y| {
            image::Rgb([
                (x / 7 + i * 5) as u8,
                (y / 4 + i * 11) as u8,
                ((x + y) / 10) as u8,
            ])
        });
        rgb.save(&path).unwrap();
        source.push_str(&format!("## Frame {i}\n\n![photo-{i}](frame-{i}.jpg)\n\n"));
    }
    let path = root.join("gallery.md");
    fs::write(&path, source).unwrap();
    let mut d = Desktop::new();
    d.app.initial.push(path);
    d.frame();
    d.drain();
    let ready = |d: &Desktop, label: &str| {
        d.ctx.accessibility().nodes.iter().any(|(_, n)| {
            n.role() == Role::Image
                && n.label() == Some(label)
                && n.bounds().is_some_and(|r| r.y0 < 520.0 && r.y1 > 100.0)
        })
    };
    let start = Instant::now();
    d.shortcut("mod-shift-m");
    d.frame();
    let first = start.elapsed();
    d.wait_for(|d| ready(d, "photo-0"));
    println!(
        "gallery first frame {first:?}, first JPEG {:?}",
        start.elapsed()
    );
    let mut frames = Vec::new();
    for pass in 0..2 {
        let mut hits = 0;
        for i in 0..46 {
            let n = if pass == 0 { i } else { 45 - i };
            let label = format!("photo-{n}");
            d.app.tabs[0].preview.as_mut().unwrap().pending_jump = Some(2 * n);
            let start = Instant::now();
            d.frame();
            d.frame();
            frames.push(start.elapsed().as_micros());
            hits += usize::from(ready(&d, &label));
            std::thread::sleep(Duration::from_millis(16).saturating_sub(start.elapsed()));
        }
        println!("pass {pass} target image ready on arrival {hits}/46");
    }
    frames.sort_unstable();
    println!(
        "jump + present median {} us, p95 {} us, max {} us",
        frames[46], frames[87], frames[91]
    );
    if std::env::var_os("JOYTEXT_KEEP_GALLERY").is_some() {
        println!("gallery folder {}", temp.keep().display());
    }
}

#[test]
#[ignore = "release-mode preview opening and refresh timing"]
fn markdown_preview_opening_times() {
    let mut d = Desktop::new();
    let path = std::env::var("JOYTEXT_PREVIEW_SAMPLE").unwrap_or("README.md".into());
    let source = fs::read_to_string(path).unwrap();
    d.app.tabs[0].doc = Document::new(&source, joytext::document::Encoding::Utf8);
    d.app.tabs[0].language = Some(&syntax::MARKDOWN);
    d.frame();
    let start = Instant::now();
    d.shortcut("mod-shift-m");
    d.frame();
    println!(
        "split preview, {} bytes, first open and present {:?}",
        source.len(),
        start.elapsed()
    );
    let mut samples = Vec::new();
    for _ in 0..40 {
        d.shortcut("mod-shift-m");
        d.frame();
        let start = Instant::now();
        d.shortcut("mod-shift-m");
        d.frame();
        samples.push(start.elapsed());
    }
    samples.sort_unstable();
    println!("reopen median {:?}, p95 {:?}", samples[20], samples[38]);
    d.shortcut("mod-shift-m");
    let big =
        "## Section\n\nA paragraph with **bold text**, *emphasis*, and [a link](example.md).\n\n"
            .repeat(12000);
    // Real file opens get a fresh tab identity, even when both revisions are zero.
    d.app.blank();
    let next = &mut d.app.tabs[d.app.active];
    next.doc = Document::new(&big, joytext::document::Encoding::Utf8);
    next.language = Some(&syntax::MARKDOWN);
    d.frame();
    let current = |d: &Desktop| {
        let tab = &d.app.tabs[d.app.active];
        tab.preview
            .as_ref()
            .is_some_and(|p| p.initialized && p.revision == tab.doc.revision())
    };
    let start = Instant::now();
    d.shortcut("mod-shift-m");
    d.wait_for(|d| {
        d.ctx
            .accessibility()
            .nodes
            .iter()
            .any(|(_, node)| node.value() == Some("Section"))
    });
    let first = start.elapsed();
    d.wait_for(current);
    println!(
        "{} bytes, first heading {:?}, full parse {:?}",
        big.len(),
        first,
        start.elapsed()
    );
    d.app.tabs[d.app.active].doc.insert("Z");
    let start = Instant::now();
    d.frame();
    d.wait_for(current);
    println!("large edit {:?}", start.elapsed());
}

#[test]
#[ignore = "release-mode markdown preview timing"]
fn markdown_preview_latency() {
    let mut d = Desktop::new();
    let readme = fs::read_to_string("README.md").unwrap();
    d.app.tabs[0].doc = Document::new(&readme, joytext::document::Encoding::Utf8);
    d.app.tabs[0].language = Some(&syntax::MARKDOWN);
    d.shortcut("mod-shift-m");
    d.frame();
    d.frame();
    let mut times = Vec::new();
    for n in 0..120 {
        let tab = &mut d.app.tabs[0];
        let at = tab.doc.at_line_column(n % 40, 0);
        tab.doc.move_to(at, false);
        tab.view.reveal = true;
        d.ctx.input.text.push('a');
        let start = Instant::now();
        d.frame();
        d.frame();
        times.push(start.elapsed().as_micros());
        d.app.tabs[0].doc.undo();
    }
    times.sort_unstable();
    println!(
        "README.md ({} bytes) split preview / 120 live edit + present samples: median {} us, p95 {} us",
        readme.len(),
        times[60],
        times[114]
    );
}
