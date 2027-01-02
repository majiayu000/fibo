use super::*;

fn para(block: &Block) -> &Text {
    match block {
        Block::Para(t) | Block::Heading(t) => t,
        other => panic!("not words: {other:?}"),
    }
}
/// The words that stand out, with how.
fn marked(source: &str) -> Vec<(String, Look)> {
    let t = inline(source);
    (t.looks.iter())
        .map(|(r, l)| (t.text[r.clone()].to_owned(), *l))
        .collect()
}
const PLAIN: Look = Look {
    bold: false,
    italic: false,
    code: false,
    strike: false,
    link: false,
};

#[test]
fn bold_code_and_links_in_chinese_without_spaces() {
    let bold = Look {
        bold: true,
        ..PLAIN
    };
    let code = Look {
        code: true,
        ..PLAIN
    };
    assert_eq!(
        marked("**派给原来那个会话了。**先在`dev`预装"),
        [("派给原来那个会话了。".into(), bold), ("dev".into(), code)]
    );
    assert_eq!(inline("**派了。**先装").text, "派了。先装");
    let t = inline("看 [PR 12](https://x.test/12)，或 https://x.test/a_b_c。好");
    assert_eq!(t.text, "看 PR 12，或 https://x.test/a_b_c。好");
    let to: Vec<&str> = t.links.iter().map(|(_, to)| to.as_str()).collect();
    assert_eq!(to, ["https://x.test/12", "https://x.test/a_b_c"]);
}

#[test]
fn what_opens_nothing_stays_as_written() {
    for source in [
        "2 * 3 * 4",
        "fibo_core_name",
        "**没合上",
        "`没合上",
        "a ** b",
        "[不是链接]",
        "~/code",
    ] {
        let t = inline(source);
        assert_eq!(t.text, source);
        assert!(t.looks.is_empty(), "{source}: {:?}", t.looks);
    }
    assert_eq!(inline(r"\*星\*").text, "*星*");
    // Bold with italic in it, and one right after the other.
    let both = Look {
        bold: true,
        italic: true,
        ..PLAIN
    };
    assert_eq!(marked("**甲*乙*丙**")[1], ("乙".into(), both));
    assert_eq!(marked("**甲*乙***")[1], ("乙".into(), both));
    assert_eq!(marked("***重***")[0], ("重".into(), both));
    // A star alone before them closes none of theirs.
    for source in ["把 *.rs 改了。***注意***：别动", "2*3 和 ***重点***说明"] {
        let (words, look) = &marked(source)[0];
        assert_eq!((words.chars().count(), *look), (2, both), "{source}");
    }
}

#[test]
fn a_list_keeps_its_nesting_its_numbers_and_what_hangs_under_an_item() {
    let source = "1. 第一\n  - 里面\n  - 还有\n\n2. 第二\n   接着说\n\n   > 引用\n\n后面";
    let all = parse(source);
    let Block::List {
        from: Some(1),
        items,
    } = &all[0]
    else {
        panic!("{all:?}")
    };
    assert_eq!(items.len(), 2);
    let Block::List {
        from: None,
        items: inner,
    } = &items[0][1]
    else {
        panic!("{items:?}")
    };
    assert_eq!(inner.len(), 2);
    assert_eq!(para(&items[1][0]).text, "第二\n接着说");
    assert!(matches!(&items[1][1], Block::Quote(q) if para(&q[0]).text == "引用"));
    assert_eq!(para(&all[1]).text, "后面");
}

#[test]
fn a_table_has_every_cell_even_when_a_row_is_short() {
    let all = parse("前面\n| 事 | 在等 |\n|---|:--|\n| a | `x|y` |\n| b |\n\n后面");
    let Block::Table { head, rows } = &all[1] else {
        panic!("{all:?}")
    };
    assert_eq!((head.len(), rows.len()), (2, 2));
    assert_eq!(rows[0][1].text, "x|y");
    assert_eq!(rows[1].len(), 2);
    assert_eq!(para(&all[2]).text, "后面");
}

#[test]
fn code_is_kept_line_for_line_even_unclosed() {
    let all = parse("跑：\n```sh\nfibo list\n\n  # 缩进\n```\n好");
    assert_eq!(all[1], Block::Code("fibo list\n\n  # 缩进".into()));
    assert_eq!(all.len(), 3);
    assert_eq!(parse("```\na\nb"), [Block::Code("a\nb".into())]);
    assert_eq!(
        parse("---\n# 标题"),
        [Block::Rule, Block::Heading(inline("标题"))]
    );
}

#[test]
fn what_only_looks_like_a_mark_is_a_word() {
    assert_eq!(parse("## 用 C#"), [Block::Heading(inline("用 C#"))]);
    assert_eq!(parse("## 用法 ##"), [Block::Heading(inline("用法"))]);
    assert_eq!(
        words(&parse("```git push``` 说明\n后面")),
        "git push 说明\n后面"
    );
    let Block::Table { head, rows } = &parse("| 事 |\n|--|\n| a | 多出来的 |")[0] else {
        panic!()
    };
    assert_eq!((head.len(), rows[0][1].text.as_str()), (2, "多出来的"));
}

/// Every order of the marks, next to words of more than one byte.
#[test]
fn no_mix_of_marks_ends_it() {
    const PARTS: [&str; 16] = [
        "*", "**", "***", "_", "`", "```", "[", "](", ")", "。", "\u{3000}", "\u{a0}", " ", "\n",
        "- ", "|",
    ];
    for n in 0..PARTS.len().pow(4) {
        let mut source = String::new();
        let mut left = n;
        for _ in 0..4 {
            source += PARTS[left % PARTS.len()];
            source += if left % 3 == 0 { "字" } else { "" };
            left /= PARTS.len();
        }
        source += "尾";
        assert!(words(&parse(&source)).contains('尾'), "{source:?}");
    }
}

#[test]
fn nothing_written_is_lost_or_hangs() {
    // Every letter of a mess comes out somewhere.
    for source in [
        "- \n-\n  - a\n> - b\n> > c\n| d |\n|e",
        "***\n* * *\n**\n__\n_",
        "1) x\n- y\n  1. z\n\t- w",
        "[a](b [c](d)\n![图](e)",
        "`` ` ``\n``` \n",
    ] {
        let out = words(&parse(source));
        for letter in source.chars().filter(char::is_ascii_lowercase) {
            let link = matches!(letter, 'b' | 'd' | 'e') && source.starts_with('[');
            assert!(
                out.contains(letter) || link,
                "{letter} of {source:?}: {out:?}"
            );
        }
    }
    let deep = "> ".repeat(300) + "x";
    assert!(words(&parse(&deep)).contains('x'));
    let long = "**".repeat(4000) + "x";
    assert!(words(&parse(&long)).contains('x'));
}
