use joytext::{
    document::{Document, Encoding, Eol},
    search::{Matches, Query},
    storage::{self, Expected},
};
use std::fs;

#[test]
fn edit_graphemes_newlines_and_history() {
    let prefix = "a".repeat(981);
    let original = format!("{prefix}e\u{301}👩‍👩‍👧‍👦\r\n尾");
    let mut doc = Document::new(&original, Encoding::Utf8);
    doc.move_to(doc.at_line_column(1, 0), false);
    for expected in ["\r\n", "👩‍👩‍👧‍👦", "e\u{301}"] {
        let p = doc.selection().caret;
        let prev = doc.boundary(p, false);
        assert_eq!(doc.text().slice(prev..p), expected);
        assert_eq!(doc.boundary(prev, true), p);
        doc.delete(true);
    }
    assert_eq!(doc.text().to_string(), format!("{prefix}尾"));
    for _ in 0..3 {
        doc.undo();
    }
    assert_eq!(doc.text(), original.as_str());
    assert!(!doc.dirty());
    doc.redo();
    let pending = doc.snapshot();
    doc.insert("中");
    doc.mark_saved(pending.revision);
    assert!(doc.dirty());
    doc.undo();
    assert!(!doc.dirty());
    doc.undo();
    doc.insert("另");
    assert!(doc.dirty());
}

#[test]
fn file_formats_round_trip_and_conflict() {
    assert_eq!(
        storage::decode(b"\x1b[31merror\x1b[0m").unwrap().0,
        "\x1b[31merror\x1b[0m"
    );
    let dir = tempfile::tempdir().unwrap();
    for encoding in Encoding::ALL {
        let path = dir.path().join(encoding.label());
        let original = Document::new("中文🧭\r\nA\rB\n", encoding);
        let hash = storage::save(&path, Expected::New, &original.snapshot()).unwrap();
        let bytes = fs::read(&path).unwrap();
        let mut loaded = storage::load(&path).unwrap();
        assert_eq!(loaded.document.encoding(), encoding);
        assert_eq!(loaded.document.text(), original.text());
        assert_eq!(loaded.fingerprint, hash);
        storage::save(&path, Expected::Original(hash), &loaded.document.snapshot()).unwrap();
        assert_eq!(bytes, fs::read(&path).unwrap());
        loaded.document.set_eol(Eol::Lf);
        assert_eq!(loaded.document.text(), "中文🧭\nA\nB\n");
        loaded.document.undo();
        assert_eq!(loaded.document.text(), original.text());
        fs::write(&path, b"external").unwrap();
        assert!(storage::save(&path, Expected::Original(hash), &original.snapshot()).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"external");
        assert!(storage::save(&path, Expected::New, &original.snapshot()).is_err());
    }
    for bytes in [
        &b"\xff\xfe\x00"[..],
        b"\xfe\xff\xd8\x00",
        b"abc\0z",
        b"\xef\xbb\xbf\xff",
    ] {
        assert!(storage::decode(bytes).is_err());
    }
}

#[test]
fn unicode_search_regex_captures_and_one_undo() {
    let mut doc = Document::new("éA1 éa2\r\néA34", Encoding::Utf8);
    let q = Query {
        pattern: r"éa(\d+)".into(),
        regex: true,
        ..Query::default()
    };
    let m = Matches::build(&doc, &q).unwrap();
    assert_eq!(m.len(), 3);
    assert_eq!(m.char_range(&doc, 0), 0..3);
    assert_eq!(m.locate(&doc, false, false), Some(2));
    assert_eq!(m.replacement(1, "数$1"), "数2");
    m.replace_all(&mut doc, "数$1");
    assert_eq!(doc.text(), "数1 数2\r\n数34");
    doc.undo();
    assert!(!doc.dirty());
    let zero = Matches::build(
        &doc,
        &Query {
            pattern: "^".into(),
            regex: true,
            ..q.clone()
        },
    )
    .unwrap();
    assert_eq!(zero.len(), 2);
    assert_eq!(zero.locate(&doc, true, true), Some(1));
    assert_eq!(zero.locate(&doc, false, true), Some(1));
    assert!(
        Matches::build(
            &doc,
            &Query {
                pattern: "(".into(),
                ..q
            }
        )
        .is_err()
    );
}

#[test]
fn dense_regex_index_preserves_boundaries_and_wraparound() {
    let raw = "a a 你 \r\n".repeat(180);
    for pattern in [r"\b", "a*", "^|$", "你", ".*?"] {
        let reference = regex::RegexBuilder::new(pattern)
            .multi_line(true)
            .crlf(true)
            .build()
            .unwrap();
        let expected: Vec<_> = reference.find_iter(&raw).map(|m| m.range()).collect();
        let mut doc = Document::new(&raw, Encoding::Utf8);
        let index = Matches::build(
            &doc,
            &Query {
                pattern: pattern.into(),
                regex: true,
                ..Query::default()
            },
        )
        .unwrap();
        assert_eq!(expected.len(), index.len());
        for i in (0..index.len()).step_by(13) {
            let r = index.char_range(&doc, i);
            assert_eq!(
                doc.text().char_to_byte(r.start)..doc.text().char_to_byte(r.end),
                expected[i]
            );
            doc.select(r.start, r.end);
            assert_eq!(index.exact(&doc), Some(i));
            assert_eq!(index.locate(&doc, true, true), Some((i + 1) % index.len()));
            assert_eq!(
                index.locate(&doc, false, true),
                Some((i + index.len() - 1) % index.len())
            );
        }
    }
}

#[test]
fn block_indent_preserves_line_endings_direction_and_final_boundary() {
    let mut doc = Document::new("one\r\n\ttwo\nthree", Encoding::Utf8);
    let end = doc.at_line_column(2, 0);
    doc.select(end, 0);
    doc.indent_lines(2, false);
    assert_eq!(doc.text(), "  one\r\n  \ttwo\nthree");
    assert_eq!(doc.selection().anchor, doc.at_line_column(2, 0));
    assert_eq!(doc.selection().caret, 0);
    doc.indent_lines(2, true);
    assert_eq!(doc.text(), "one\r\n\ttwo\nthree");
    doc.move_to(doc.at_line_column(1, 4), false);
    doc.newline();
    assert_eq!(doc.text(), "one\r\n\ttwo\r\n\t\nthree");
    doc.move_to(doc.text().len_chars(), false);
    doc.indent_lines(4, false);
    assert!(doc.text().to_string().ends_with("    three"));
}

#[test]
fn literal_whole_words_multiline_and_language_rules() {
    let mut doc = Document::new("Cat cat scatter cat_1\r\n中文。中", Encoding::Utf8);
    let mut q = Query {
        pattern: "cat".into(),
        whole_word: true,
        ..Query::default()
    };
    assert_eq!(Matches::build(&doc, &q).unwrap().len(), 2);
    q.case_sensitive = true;
    Matches::build(&doc, &q)
        .unwrap()
        .replace_all(&mut doc, "$1");
    assert_eq!(doc.text(), "Cat $1 scatter cat_1\r\n中文。中");
    q.pattern = "中".into();
    assert_eq!(Matches::build(&doc, &q).unwrap().len(), 1);
    q.pattern = "never".into();
    assert!(Matches::build(&doc, &q).unwrap().is_empty());
    q = Query {
        pattern: r"(?<digit>\d)\r?\n中文".into(),
        regex: true,
        ..Query::default()
    };
    let m = Matches::build(&doc, &q).unwrap();
    assert_eq!(m.len(), 1);
    assert_eq!(m.replacement(0, "值$digit"), "值1");

    use joytext::syntax::{Token, detect, tokens};
    let language = detect(Some(std::path::Path::new("示例.RS")));
    assert_eq!(language.name, "Rust");
    let line = r#"let a = "中//文"; // comment"#;
    let styled: Vec<_> = tokens(line, language)
        .into_iter()
        .map(|(r, t)| (&line[r], t))
        .collect();
    assert_eq!(
        styled,
        vec![
            ("let", Token::Keyword),
            ("\"中//文\"", Token::String),
            ("// comment", Token::Comment)
        ]
    );
}
#[test]
fn directory_search_filters_decodes_and_revalidates_results() {
    use joytext::directory;
    use std::{fs, path::Path};

    let root = tempfile::tempdir().unwrap();
    let p = root.path();
    for dir in ["src/nested", ".git"] {
        fs::create_dir_all(p.join(dir)).unwrap();
    }
    fs::write(p.join("src/a.rs"), "甲：标记 A\r\n另一行：标记 B").unwrap();
    let mut utf16 = vec![0xff, 0xfe];
    utf16.extend("标记 C".encode_utf16().flat_map(u16::to_le_bytes));
    fs::write(p.join("src/nested/b.rs"), utf16).unwrap();
    fs::write(p.join("config.toml"), "标记 D").unwrap();
    fs::write(p.join("ignored.txt"), "标记 E").unwrap();
    fs::write(p.join(".git/internal.toml"), "标记 F").unwrap();
    fs::write(p.join("src/nested/bin.rs"), [0, 1, 2]).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(p.join("src"), p.join("src/nested/loop")).unwrap();

    let query = Query {
        pattern: "标记".into(),
        ..Query::default()
    };
    let found = directory::scan(p, &query, "src/**/*.rs, *.toml", || false).unwrap();
    assert_eq!(found.skipped, 1);
    assert_eq!(found.hits.len(), 4);
    assert_eq!(found.hits[0].path, Path::new("config.toml"));
    assert_eq!(found.hits[1].path, Path::new("src/a.rs"));
    assert_eq!((found.hits[1].line, found.hits[1].column), (0, 2));
    assert_eq!(found.hits[3].path, Path::new("src/nested/b.rs"));
    let hit = &found.hits[1];
    for updated in [
        "添加一行\n甲：标记 A\r\n另一行：标记 B",
        "插入前缀甲：标记 A\r\n另一行：标记 B",
    ] {
        let rope = ropey::Rope::from_str(updated);
        let chosen = hit.revalidate(&rope, &query, || false).unwrap().unwrap();
        assert_eq!(rope.slice(chosen.clone()), "标记");
        assert_eq!(rope.char(chosen.end + 1), 'A');
    }
    let removed = ropey::Rope::from_str("甲：已删除\r\n另一行：标记 B");
    assert_eq!(hit.revalidate(&removed, &query, || false).unwrap(), None);
    let ambiguous = ropey::Rope::from_str("空行\n甲：标记 A\n甲：标记 A");
    assert_eq!(hit.revalidate(&ambiguous, &query, || false).unwrap(), None);
}

#[test]
fn directory_search_can_cancel_during_read_and_caps_results() {
    use joytext::directory;
    use std::{cell::Cell, fs};

    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("many.txt"), "X\n".repeat(150_000)).unwrap();
    let query = Query {
        pattern: "^X$".into(),
        regex: true,
        ..Query::default()
    };
    let checks = Cell::new(0);
    assert!(matches!(
        directory::scan(root.path(), &query, "", || {
            checks.set(checks.get() + 1);
            checks.get() >= 5
        }),
        Err(message) if message.contains("取消")
    ));
    let found = directory::scan(root.path(), &query, "", || false).unwrap();
    assert_eq!(found.hits.len(), directory::HIT_LIMIT);
    assert!(found.truncated);
}
