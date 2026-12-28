use joytext::markdown::{self, BlockKind, ColumnAlign, InlineObject, ListMarker};

#[test]
fn nested_quotes_share_only_the_containing_bars() {
    let doc =
        markdown::parse("> 一\n> > 二\n> > > 三\n> > > > 四\n>\n> 回到第一层\n\n> 新引用\n\n正文");
    let levels: Vec<_> = doc
        .blocks
        .iter()
        .map(|b| (b.quote_depth, b.quote_join))
        .collect();
    assert_eq!(
        levels,
        [(1, 0), (2, 1), (3, 2), (4, 3), (1, 1), (1, 0), (0, 0)]
    );
}

#[test]
fn footnotes_keep_source_ranges_links_and_first_reference_order_at_the_end() {
    let doc = markdown::parse(concat!(
        "[^b]: 第二条\r\n\r\n",
        "正文[^A]。再次[^a]。另一条[^b]。\r\n\r\n",
        "[^a]: 有 **格式** 的[链接](help.md)\r\n\r\n    继续说明\r\n\r\n",
        "## 结束\r\n\r\n[^unused]: 无引用",
    ));
    assert_eq!(doc.footnotes_start, Some(2));
    assert_eq!(doc.anchor_block("结束"), Some(1));
    assert_eq!(doc.block_for_line(2), 0);
    assert_eq!(doc.block_for_line(usize::MAX), 1);
    assert!(matches!(doc.blocks[2].kind, BlockKind::FootnoteDivider));
    let paragraph = |i: usize| match &doc.blocks[i].kind {
        BlockKind::Paragraph(runs) => runs,
        _ => panic!("expected paragraph at {i}"),
    };
    let refs: Vec<_> = paragraph(0)
        .iter()
        .filter(|r| r.footnote_ref)
        .map(|r| {
            let link = &doc.links[r.link.unwrap() as usize];
            (r.text.as_str(), doc.anchor_block(link))
        })
        .collect();
    assert_eq!(refs, [("[1]", Some(3)), ("[1]", Some(3)), ("[2]", Some(5))]);
    assert_eq!(doc.blocks[3].footnote_number, Some(1));
    assert_eq!(doc.blocks[4].footnote_number, None);
    assert_eq!(doc.blocks[5].footnote_number, Some(2));
    assert_eq!(doc.blocks[5].lines.start, 0);
    assert_eq!(doc.blocks[6].footnote_number, Some(3));
    assert!(
        paragraph(3)
            .iter()
            .any(|r| r.style.bold && r.text == "格式")
    );
    assert!(
        paragraph(3)
            .iter()
            .any(|r| r.link.is_some_and(|i| doc.links[i as usize] == "help.md"))
    );
    for i in [4, 5] {
        let back = paragraph(i).last().unwrap();
        assert_eq!(back.text.trim(), "↩");
        assert_eq!(
            doc.anchor_block(&doc.links[back.link.unwrap() as usize]),
            Some(0)
        );
    }
}

#[test]
fn front_matter_preserves_yaml_source_positions_and_body_rules() {
    let source = "---\r\ntitle: 中文\r\ntags:\r\n  - 测试\r\n---\r\n# 开始\r\n\r\n- [ ] 编辑\r\n\r\n---\r\n再次\r\n\r\n---\r\n";
    let doc = markdown::parse(source);
    assert!(
        matches!(&doc.blocks[0].kind, BlockKind::CodeBlock { language, code, .. }
        if language == "yaml" && code == "title: 中文\ntags:\n  - 测试")
    );
    assert_eq!(doc.blocks[0].lines, 0..5);
    assert_eq!(doc.anchor_block("开始"), Some(1));
    assert_eq!(doc.block_for_line(5), 1);
    let Some(ListMarker::Task { source_range, .. }) = &doc.blocks[2].marker else {
        panic!()
    };
    assert_eq!(&source[source_range.clone()], "[ ]");
    assert_eq!(
        doc.blocks
            .iter()
            .filter(|b| matches!(b.kind, BlockKind::Rule))
            .count(),
        2
    );
    for no_header in ["---\n# 标题\n\n---\n", "---\ntitle: no closing delimiter\n"] {
        assert!(matches!(
            markdown::parse(no_header).blocks[0].kind,
            BlockKind::Rule
        ));
    }
}

#[test]
fn autolinks_keep_visible_text_and_leave_code_and_explicit_links_alone() {
    let source = "https://example.org/a(b).  \nwww.example.org  \ntest@example.org\n\n\
                  [www.example.org](other.md) `https://example.org` README.md <user@example.org>";
    let doc = markdown::parse(source);
    assert_eq!(
        doc.links,
        [
            "https://example.org/a(b)",
            "https://www.example.org",
            "mailto:test@example.org",
            "other.md",
            "mailto:user@example.org"
        ]
    );
    let BlockKind::Paragraph(runs) = &doc.blocks[0].kind else {
        panic!()
    };
    assert_eq!(
        runs.iter().map(|r| r.text.as_str()).collect::<String>(),
        "https://example.org/a(b).\nwww.example.org\ntest@example.org"
    );
}

#[test]
fn formulas_stay_in_their_own_runs_and_code_is_literal() {
    let source = concat!(
        "前 $x$ 后 $y$。 `$code$` \\$5\n\n",
        "$$\n\\begin{aligned}\na &= b \\\\\nc &= d\n\\end{aligned}\n$$\n\n",
        "- **$x_i$**\n\n",
        "| 公式 | 图片 |\n|---|---|\n| $\\frac{a}{b}$ | ![图](a.png) |\n\n",
        "```text\n$x$\n```\n"
    );
    let doc = markdown::parse(source);
    let BlockKind::Paragraph(runs) = &doc.blocks[0].kind else {
        panic!()
    };
    let formulas: Vec<_> = runs
        .iter()
        .filter(|r| matches!(r.object, Some(InlineObject::Math { display: false })))
        .map(|r| r.text.as_str())
        .collect();
    assert_eq!(formulas, ["$x$", "$y$"]);
    assert!(
        runs.iter()
            .any(|r| r.text == "$code$" && r.style.code && r.object.is_none())
    );
    let BlockKind::Paragraph(display) = &doc.blocks[1].kind else {
        panic!()
    };
    assert!(matches!(
        display[0].object,
        Some(InlineObject::Math { display: true })
    ));
    assert!(display[0].text.contains("a &= b \\\\\nc &= d"));
    assert!(
        matches!(&doc.blocks[2].kind, BlockKind::Paragraph(runs) if runs[0].style.bold && runs[0].object.is_some())
    );
    let BlockKind::Table { rows, .. } = &doc.blocks[3].kind else {
        panic!()
    };
    assert!(matches!(
        &rows[0][0][0].object,
        Some(InlineObject::Math { display: false })
    ));
    assert!(matches!(&rows[0][1][0].object, Some(InlineObject::Image{src,..}) if src=="a.png"));
    assert_eq!(doc.code_group_text(0), "$x$");
}

#[test]
fn images_retain_individual_positions_and_html_dimensions() {
    let doc = markdown::parse(
        "![first](first.png)\n![second][id]\n\n[id]: https://images.example.org/cat.png",
    );
    assert!(doc.has_remote_images);
    assert_eq!(doc.blocks.len(), 2);
    assert_eq!(doc.block_for_line(0), 0);
    assert_eq!(doc.block_for_line(1), 1);
    let doc = markdown::parse(
        r#"<img src="image.png" width="480" height="270" style="width: 240px">

| picture |
|---|
| <img src="https://images.example.org/thumbnail" style="height: 40px; max-width: 100%"> |"#,
    );
    assert!(doc.has_remote_images);
    assert!(matches!(
        doc.blocks[0].kind,
        BlockKind::Image {
            width_hint: Some(240),
            height_hint: Some(270),
            ..
        }
    ));
    let BlockKind::Table { rows, .. } = &doc.blocks[1].kind else {
        panic!()
    };
    assert!(matches!(
        rows[0][0][0].object,
        Some(InlineObject::Image {
            width_hint: None,
            height_hint: Some(40),
            ..
        })
    ));
    assert!(
        !markdown::parse(
            "[link](https://example.org)\n\n![x](x.jpg)\n\n`![a](https://example.org)`"
        )
        .has_remote_images
    );
}

#[test]
fn html_images_keep_captions_links_and_table_structure() {
    let source = r#"<div style="text-align: center;">
  <a href="target.md"><img src="a.png" width="220" alt="A > B"></a>
  <p>图片说明 &amp; <b>文字</b><br>下一行</p>
  <!-- <img src="hidden.png"> -->
  <script>ignored()</script>
</div>

<table>
<tr><td><img src="x.jpg"></td><td><img src="y.svg"></td></tr>
<tr><td align="center">JPEG</td><td align="right">SVG</td></tr>
</table>

正文"#;
    let doc = markdown::parse(source);
    assert_eq!(doc.blocks.len(), 4);
    assert!(
        matches!(&doc.blocks[0].kind,BlockKind::Image {width_hint:Some(220), alt, link:Some(0),..} if alt=="A > B")
    );
    assert_eq!(doc.links[0], "target.md");
    assert!(doc.blocks[0].centered && doc.blocks[1].centered && !doc.blocks[3].centered);
    let BlockKind::Paragraph(runs) = &doc.blocks[1].kind else {
        panic!()
    };
    assert_eq!(
        runs.iter().map(|r| r.text.as_str()).collect::<String>(),
        "图片说明 & 文字\n下一行"
    );
    assert!(runs.iter().any(|r| r.text == "文字" && r.style.bold));
    let BlockKind::Table {
        alignments,
        rows,
        has_header,
        ..
    } = &doc.blocks[2].kind
    else {
        panic!()
    };
    assert!(!has_header);
    assert_eq!(alignments, &[ColumnAlign::Center, ColumnAlign::Right]);
    assert_eq!(rows.len(), 2);
    assert!(matches!(&rows[0][1][0].object, Some(InlineObject::Image {src,..}) if src=="y.svg"));
    assert_eq!(rows[1][0][0].text, "JPEG");
}

#[test]
fn mermaid_keeps_whole_diagrams_and_chunked_fallback_preserves_copy() {
    for lines in [40, markdown::MAX_DIAGRAM_LINES + 1] {
        let code = format!("graph TD\n{}    A --> B", "    %% comment\n".repeat(lines));
        let doc = markdown::parse(&format!("~~~Mermaid\n{code}\n~~~"));
        assert_eq!(doc.blocks.len() == 1, lines == 40);
        assert_eq!(doc.code_group_text(0), code);
    }
}
