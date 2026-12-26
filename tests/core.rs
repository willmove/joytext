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
fn opening_refuses_folders_and_files_past_the_limit() {
    use joytext::storage::{StorageError, read_within};
    fn cause(error: &std::io::Error) -> Option<&StorageError> {
        error
            .get_ref()
            .and_then(|cause| cause.downcast_ref::<StorageError>())
    }
    let dir = tempfile::tempdir().unwrap();
    assert!(matches!(
        cause(&storage::load(dir.path()).err().unwrap()),
        Some(StorageError::NotRegularFile)
    ));
    let path = dir.path().join("limit.txt");
    fs::write(&path, b"0123456789").unwrap();
    // Each reading starts at the first byte, as when a document is opened.
    let read = |limit| read_within(&fs::File::open(&path).unwrap(), limit);
    assert_eq!(read(10).unwrap(), b"0123456789");
    assert_eq!(read(1 << 40).unwrap(), b"0123456789");
    assert!(matches!(
        cause(&read(9).unwrap_err()),
        Some(StorageError::TooLarge)
    ));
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
        Err(directory::DirectoryError::Cancelled)
    ));
    let found = directory::scan(root.path(), &query, "", || false).unwrap();
    assert_eq!(found.hits.len(), directory::HIT_LIMIT);
    assert!(found.truncated);
}

#[test]
fn multiple_selections_edit_and_undo_as_one_transaction() {
    use joytext::document::Selection;

    let mut doc = Document::new("  a👩‍🚀\r\n  b👩‍🚀\r\n", Encoding::Utf8);
    doc.select(doc.at_line_column(1, 6), doc.at_line_column(1, 6));
    doc.add_selection(Selection::point(doc.at_line_column(0, 6)));
    let before: Vec<_> = doc.selections().collect();
    doc.delete(true);
    assert_eq!(doc.text(), "  a\r\n  b\r\n");
    doc.undo();
    assert_eq!(doc.text(), "  a👩‍🚀\r\n  b👩‍🚀\r\n");
    assert_eq!(doc.selections().collect::<Vec<_>>(), before);
    doc.redo();
    assert_eq!(doc.text(), "  a\r\n  b\r\n");
    doc.newline();
    assert_eq!(doc.text(), "  a\r\n  \r\n  b\r\n  \r\n");
    doc.undo();
    doc.insert("中\n字");
    assert_eq!(doc.text(), "  a中\r\n字\r\n  b中\r\n字\r\n");
    doc.undo();
    doc.set_selections(vec![
        Selection {
            anchor: 3,
            caret: 2,
        },
        Selection::point(2),
        Selection {
            anchor: 7,
            caret: 8,
        },
    ]);
    assert_eq!(doc.selections().count(), 2);
    assert_eq!(doc.clipboard_selection(), "a\r\nb");
    doc.change_case(true);
    assert_eq!(doc.text(), "  A\r\n  B\r\n");
    doc.indent_lines(2, false);
    assert_eq!(doc.text(), "    A\r\n    B\r\n");
    doc.duplicate_line();
    assert_eq!(doc.text(), "    A\r\n    A\r\n    B\r\n    B\r\n");
}

#[test]
fn markdown_fences_keep_language_state_and_relex_after_edits() {
    use joytext::syntax::{self, MARKDOWN, SyntaxCache, Token};
    use std::path::Path;

    let mut doc = Document::new(
        "# 标题 **重点** [项目](https://example.com) `let`\r\n````rust\r\n/* 示例\n```\n内部 */ let n = 42;\n````\n- [x] 完成",
        Encoding::Utf8,
    );
    assert_eq!(syntax::detect(Some(Path::new("notes.MARKDOWN"))), &MARKDOWN);
    let mut cache = SyntaxCache::default();
    cache.update(&doc, &MARKDOWN);
    let kinds = |cache: &mut SyntaxCache, doc: &Document, line| {
        let source = doc.line_body(line).to_string();
        cache
            .tokens(line, &source, &MARKDOWN)
            .into_iter()
            .map(|(range, token)| (source[range].to_string(), token))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        kinds(&mut cache, &doc, 4),
        [
            ("内部 */".into(), Token::Comment),
            ("let".into(), Token::Keyword),
            ("42".into(), Token::Number)
        ]
    );
    assert_eq!(kinds(&mut cache, &doc, 3), [("```".into(), Token::Comment)]);
    assert_eq!(kinds(&mut cache, &doc, 5), [("````".into(), Token::Marker)]);
    assert!(kinds(&mut cache, &doc, 6).contains(&("[x]".into(), Token::Marker)));
    let heading = kinds(&mut cache, &doc, 0);
    assert!(heading.contains(&("# 标题 ".into(), Token::Heading)));
    assert!(heading.contains(&("**重点**".into(), Token::Emphasis)));
    assert!(heading.contains(&("[项目](https://example.com)".into(), Token::Link)));
    assert!(heading.contains(&("`let`".into(), Token::Code)));

    let at = doc.at_line_column(2, 0);
    doc.replace(at..at + 2, "//");
    cache.update(&doc, &MARKDOWN);
    assert!(
        !kinds(&mut cache, &doc, 4)
            .iter()
            .any(|(_, token)| *token == Token::Comment)
    );
    doc.undo();
    cache.update(&doc, &MARKDOWN);
    assert_eq!(kinds(&mut cache, &doc, 4)[0].1, Token::Comment);
}

#[test]
fn blank_document_defaults_and_save_formatting_preserve_selections() {
    let mut doc = Document::blank(Encoding::Utf8Bom, Eol::CrLf);
    assert_eq!(doc.encoding(), Encoding::Utf8Bom);
    assert_eq!(doc.eol(), Eol::CrLf);
    assert!(!doc.dirty());
    assert_eq!(doc.revision(), 0);

    doc.ensure_final_newline();
    assert_eq!(doc.text(), "");
    assert!(!doc.dirty());

    doc.insert("hello   \r\nworld\t ");
    doc.select(2, 5);
    let before_rev = doc.revision();
    doc.trim_line_ends();
    assert_eq!(doc.text(), "hello\r\nworld");
    assert!(doc.revision() > before_rev);
    assert_eq!(doc.selection().range(), 2..5);

    let clean_rev = doc.revision();
    doc.trim_line_ends();
    assert_eq!(doc.revision(), clean_rev);

    doc.ensure_final_newline();
    assert_eq!(doc.text(), "hello\r\nworld\r\n");
    assert_eq!(doc.selection().range(), 2..5);

    let newline_rev = doc.revision();
    doc.ensure_final_newline();
    assert_eq!(doc.revision(), newline_rev);
}

#[test]
fn syntax_menu_groups_cover_every_language_and_new_grammars_parse() {
    use joytext::syntax::{self, Token};
    use std::{collections::HashSet, path::Path};

    assert!(syntax::LANGUAGES.len() >= 140);
    for &name in syntax::COMMON_LANGUAGE_NAMES {
        assert!(
            syntax::by_name(name).is_some(),
            "missing common language {name}"
        );
    }

    let mut seen = HashSet::new();
    for &(_, start, end) in syntax::ALPHABET_GROUPS {
        let group = syntax::languages_in_group(start, end);
        assert!(!group.is_empty(), "empty syntax group {start}..={end}");
        for language in group {
            assert!(
                seen.insert(language.name),
                "duplicate language {}",
                language.name
            );
        }
    }
    assert_eq!(seen.len(), syntax::LANGUAGES.len());

    for (path, expected, sample, token) in [
        ("shader.wgsl", "WGSL", "fn main() {}", Token::Keyword),
        ("main.odin", "Odin", "package main", Token::Keyword),
        ("notes.org", "Org Mode", "* Heading", Token::Heading),
        (
            "service.http",
            "HTTP",
            "GET https://example.com HTTP/1.1",
            Token::Keyword,
        ),
        (
            "proof.lean",
            "Lean 4",
            "theorem demo : True := trivial",
            Token::Keyword,
        ),
        ("boot.asm", "x86_64 Assembly", "; comment", Token::Comment),
    ] {
        let detected = syntax::detect(Some(Path::new(path)));
        assert_eq!(detected.name, expected, "{path}");
        let spans = syntax::tokens(sample, detected);
        assert!(
            spans.iter().any(|(_, kind)| *kind == token),
            "{path}: {spans:?}"
        );
    }
}

#[test]
fn code_highlighting_tracks_multiline_comments_and_strings() {
    use joytext::syntax::{self, SyntaxCache, Token};
    use std::path::Path;

    for (extension, input, boundary) in [
        (
            "rs",
            "/* open\n/* nested */ comment\n*/ let",
            Token::Comment,
        ),
        (
            "rs",
            "let x = r##\"start\n\"# still a string\n\"##; let",
            Token::String,
        ),
        ("rs", "let s = \"open\nline\n\"; let", Token::String),
        (
            "cpp",
            "auto s = R\"tag(open\nraw string\n)tag\"; auto",
            Token::String,
        ),
        (
            "py",
            "x = \"\"\"start\ninside\n\"\"\"; return",
            Token::String,
        ),
        ("ts", "const x = `start\ninside\n`; const", Token::String),
    ] {
        let path = format!("source.{extension}");
        let lang = syntax::detect(Some(Path::new(&path)));
        let doc = Document::new(input, Encoding::Utf8);
        let mut cache = SyntaxCache::default();
        cache.update(&doc, lang);
        let tail = cache.tokens(2, &doc.line_body(2).to_string(), lang);
        assert_eq!(
            tail.iter().map(|(_, token)| *token).collect::<Vec<_>>(),
            [boundary, Token::Keyword],
            "{path}"
        );
        assert_eq!(
            cache.tokens(1, &doc.line_body(1).to_string(), lang)[0].1,
            boundary,
            "{path}"
        );
    }
}

#[test]
fn extended_syntax_detects_extensions_and_special_filenames_and_colors_tokens() {
    use joytext::syntax::{self, Token};
    use std::{collections::HashSet, path::Path};

    let distinct: HashSet<_> = syntax::LANGUAGES
        .iter()
        .map(|language| language.name)
        .collect();
    assert!(distinct.len() >= 42);
    assert_eq!(distinct.len(), syntax::LANGUAGES.len());

    for (path, language, line, sample, token) in [
        ("main.GO", "Go", "package main", "package", Token::Keyword),
        ("Program.cs", "C#", "return 42;", "42", Token::Number),
        ("src/lib.swift", "Swift", "let n = 42", "42", Token::Number),
        (
            "index.html",
            "HTML",
            "<main>é</main>",
            "main",
            Token::Keyword,
        ),
        (
            "template.TSX",
            "TypeScript (TSX)",
            "const tag = <div />;",
            "div",
            Token::Keyword,
        ),
        ("config.svg", "XML", "<svg></svg>", "svg", Token::Keyword),
        (
            "readme.adoc",
            "AsciiDoc",
            "= Heading",
            "Heading",
            Token::Heading,
        ),
        (
            "Dockerfile.prod",
            "Dockerfile",
            "FROM debian:12",
            "FROM",
            Token::Keyword,
        ),
        (
            "Containerfile",
            "Dockerfile",
            "# build image",
            "#",
            Token::Comment,
        ),
        (
            "CMakeLists.txt",
            "CMake",
            "# Build the editor",
            "#",
            Token::Comment,
        ),
        (
            "settings/.env.staging.local",
            "Dotenv",
            "NAME=\"文本\"",
            "文本",
            Token::String,
        ),
        (
            "theme/.editorconfig",
            "INI",
            "# Configure indentation",
            "#",
            Token::Comment,
        ),
        ("Gemfile", "Ruby", "gem 'rack'", "'rack'", Token::String),
        ("Cargo.lock", "TOML", "# generated", "#", Token::Comment),
    ] {
        let detected = syntax::detect(Some(Path::new(path)));
        assert_eq!(detected.name, language, "{path}");
        let spans = syntax::tokens(line, detected);
        assert!(
            spans
                .iter()
                .any(|(range, kind)| *kind == token && line[range.clone()].contains(sample)),
            "{path}: {spans:?}"
        );
        assert!(
            spans
                .windows(2)
                .all(|pair| pair[0].0.end <= pair[1].0.start),
            "{path}"
        );
    }
    assert_eq!(
        syntax::detect(Some(Path::new("data.unknown"))),
        &syntax::PLAIN
    );
}

#[test]
fn grammar_fences_keep_multiline_state_across_random_access_and_undo() {
    use joytext::syntax::{MARKDOWN, SyntaxCache, Token};

    let source = "~~~Go caption\n/* open\n".to_owned()
        + &"内部 👩‍🚀\n".repeat(97)
        + "*/ var n = 42\n~~~\n# Heading";
    let mut doc = Document::new(&source, Encoding::Utf8);
    let mut cache = SyntaxCache::default();
    cache.update(&doc, &MARKDOWN);
    let tokens = |cache: &mut SyntaxCache, doc: &Document, line| {
        let text = doc.line_body(line).to_string();
        cache
            .tokens(line, &text, &MARKDOWN)
            .into_iter()
            .map(|(span, kind)| (text[span].to_owned(), kind))
            .collect::<Vec<_>>()
    };
    assert!(tokens(&mut cache, &doc, 99).contains(&("42".into(), Token::Number)));
    assert_eq!(
        tokens(&mut cache, &doc, 34),
        [("内部 👩‍🚀".into(), Token::Comment)]
    );
    assert_eq!(tokens(&mut cache, &doc, 97)[0].1, Token::Comment);
    assert_eq!(tokens(&mut cache, &doc, 101)[0].1, Token::Heading);

    let at = doc.at_line_column(63, 0);
    doc.replace(at..at, "*/ ");
    cache.update(&doc, &MARKDOWN);
    assert!(tokens(&mut cache, &doc, 97).is_empty());
    doc.undo();
    cache.update(&doc, &MARKDOWN);
    assert_eq!(tokens(&mut cache, &doc, 97)[0].1, Token::Comment);
}

#[test]
fn markdown_preview_parses_blocks_inline_styles_tables_alerts_and_anchors() {
    use joytext::markdown::{
        self, AlertKind, BlockKind, ColumnAlign, ListMarker, MAX_PREVIEW_BYTES,
    };
    use joytext::syntax::{self, Token};
    use ropey::Rope;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let sample = concat!(
        "# JoyText 预览 {#intro}\r\n",
        "\r\n",
        "<img src=\"assets/joytext-window.png\" alt=\"应用图标\" width=\"96\">\r\n",
        "\r\n",
        "段落含 **粗体**、*斜体*、~~删除~~、`code`、[链接](docs/SPEC.md) 和脚注[^1]。\r\n",
        "\r\n",
        "## 小节\r\n",
        "## 小节\r\n",
        "\r\n",
        "> [!TIP]\r\n",
        "> 嵌套提示\r\n",
        "> > 第二层引用\r\n",
        "\r\n",
        "- [x] 已完成\r\n",
        "- [ ] 待办\r\n",
        "  - 嵌套无序\r\n",
        "\r\n",
        "    3. 嵌套编号\r\n",
        "    4. 第二项\r\n",
        "\r\n",
        "| 列A | 列B | 列C |\r\n",
        "| :--- | :---: | ---: |\r\n",
        "| **左** | 中 | `右` |\r\n",
        "\r\n",
        "```rust\r\n",
        "let x = 42;\r\n",
        "```\r\n",
        "\r\n",
        "---\r\n",
        "\r\n",
        "![截图](docs/windows-desktop.png)\r\n",
        "\r\n",
        "[^1]: 脚注说明\r\n",
    );

    let parsed = markdown::parse(sample);
    assert!(!parsed.truncated);
    assert_eq!(parsed.anchor_block("#intro"), Some(0));
    assert_eq!(parsed.anchor_block("joytext-预览"), Some(0));
    let first_sec = parsed.anchor_block("小节").unwrap();
    let second_sec = parsed.anchor_block("小节-1").unwrap();
    assert!(second_sec > first_sec);
    assert!(parsed.anchor_block("fn:1").is_some());

    // Monotonic source lines for binary search scroll sync.
    assert!(
        parsed
            .blocks
            .windows(2)
            .all(|w| w[0].lines.start <= w[1].lines.start && w[0].lines.start < w[0].lines.end)
    );

    // HTML <img> parsed as standalone Image block with width hint.
    assert!(parsed.blocks.iter().any(|b| matches!(
        &b.kind,
        BlockKind::Image { src, alt, width_hint: Some(96), .. }
            if src == "assets/joytext-window.png" && alt == "应用图标"
    )));

    // Markdown image parsed as standalone Image block.
    assert!(parsed.blocks.iter().any(|b| matches!(
        &b.kind,
        BlockKind::Image { src, alt, width_hint: None, .. }
            if src == "docs/windows-desktop.png" && alt == "截图"
    )));

    // Inline runs preserve bold, italic, strikethrough, code, link, footnote ref.
    let para = parsed
        .blocks
        .iter()
        .find_map(|b| match &b.kind {
            BlockKind::Paragraph(runs) if runs.iter().any(|r| r.text.contains("段落含")) => {
                Some(runs)
            }
            _ => None,
        })
        .unwrap();
    assert!(para.iter().any(|r| r.style.bold && r.text == "粗体"));
    assert!(para.iter().any(|r| r.style.italic && r.text == "斜体"));
    assert!(
        para.iter()
            .any(|r| r.style.strikethrough && r.text == "删除")
    );
    assert!(para.iter().any(|r| r.style.code && r.text == "code"));
    assert!(para.iter().any(|r| {
        r.text == "链接"
            && r.link
                .and_then(|i| parsed.links.get(i as usize))
                .map(String::as_str)
                == Some("docs/SPEC.md")
    }));
    assert!(para.iter().any(|r| r.footnote_ref && r.text == "[1]"));

    // GFM Alert + nested blockquote depth.
    assert!(parsed.blocks.iter().any(|b| {
        matches!(b.kind, BlockKind::AlertHeader(AlertKind::Tip))
            && b.quote_depth == 1
            && b.alert == Some(AlertKind::Tip)
    }));
    assert!(parsed.blocks.iter().any(|b| {
        b.quote_depth == 2
            && matches!(&b.kind, BlockKind::Paragraph(runs) if runs.iter().any(|r| r.text.contains("第二层引用")))
    }));

    // Task list source_range points directly to `[x]` and `[ ]` bytes.
    let tasks: Vec<_> = parsed
        .blocks
        .iter()
        .filter_map(|b| match &b.marker {
            Some(ListMarker::Task {
                checked,
                source_range,
            }) => Some((*checked, &sample[source_range.clone()])),
            _ => None,
        })
        .collect();
    assert_eq!(tasks, [(true, "[x]"), (false, "[ ]")]);

    // Nested ordered list starts at 3, 4.
    let ordered: Vec<_> = parsed
        .blocks
        .iter()
        .filter_map(|b| match b.marker {
            Some(ListMarker::Ordered(n)) => Some((b.list_depth, n)),
            _ => None,
        })
        .collect();
    assert_eq!(ordered, [(3, 3), (3, 4)]);

    // Table alignments and cells.
    let table = parsed
        .blocks
        .iter()
        .find_map(|b| match &b.kind {
            BlockKind::Table {
                alignments,
                headers,
                rows,
                has_header,
                is_last,
                ..
            } => Some((alignments, headers, rows, *has_header, *is_last)),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        table.0,
        &[ColumnAlign::Left, ColumnAlign::Center, ColumnAlign::Right]
    );
    assert_eq!(table.1.len(), 3);
    assert_eq!(table.2.len(), 1);
    assert!(table.3 && table.4);

    // Code block highlighting & long code block chunking + reassembly.
    let lang = syntax::for_fence("rust");
    let hl = syntax::highlight_lines("let x = 42;", lang);
    assert!(hl[0].iter().any(|(_, tok)| *tok == Token::Keyword));
    assert!(hl[0].iter().any(|(_, tok)| *tok == Token::Number));

    let long_code = format!(
        "```python\n{}```\n",
        (0..100).map(|i| format!("x = {i}\n")).collect::<String>()
    );
    let chunked = markdown::parse(&long_code);
    let code_chunks: Vec<_> = chunked
        .blocks
        .iter()
        .filter_map(|b| match &b.kind {
            BlockKind::CodeBlock {
                group,
                is_first,
                is_last,
                ..
            } => Some((*group, *is_first, *is_last)),
            _ => None,
        })
        .collect();
    assert!(code_chunks.len() >= 4);
    assert!(code_chunks[0].1 && !code_chunks[0].2);
    assert!(!code_chunks.last().unwrap().1 && code_chunks.last().unwrap().2);
    let joined = chunked.code_group_text(code_chunks[0].0);
    assert_eq!(joined.lines().count(), 100);
    assert!(joined.starts_with("x = 0\n") && joined.ends_with("x = 99"));

    // Huge table chunking keeps virtualization bounded.
    let mut big_table = String::from("| k | v |\n| - | - |\n");
    for i in 0..80 {
        big_table.push_str(&format!("| r{i} | v{i} |\n"));
    }
    let chunked_table = markdown::parse(&big_table);
    let table_blocks = chunked_table
        .blocks
        .iter()
        .filter(|b| matches!(b.kind, BlockKind::Table { .. }))
        .count();
    assert!(table_blocks >= 3);

    // Cancellation stops parsing early.
    let big_md = "段落内容 **加粗** 和 `code`\n\n".repeat(400);
    let checks = AtomicUsize::new(0);
    let cancelled =
        markdown::parse_cancellable(&big_md, || checks.fetch_add(1, Ordering::Relaxed) >= 1);
    assert!(cancelled.is_none());

    // Rope larger than MAX_PREVIEW_BYTES truncates cleanly without OOM.
    let line = "- item line 0123456789abcdef\n";
    let huge = line.repeat((MAX_PREVIEW_BYTES / line.len()) + 500);
    let rope = Rope::from_str(&huge);
    let truncated = markdown::parse_rope(&rope, || false).unwrap();
    assert!(truncated.truncated);
    assert!(truncated.source_bytes <= MAX_PREVIEW_BYTES);
    assert!(!truncated.blocks.is_empty());
}
