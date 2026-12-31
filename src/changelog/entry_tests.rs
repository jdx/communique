use super::*;

fn section(body: &str) -> Section {
    let text = format!("Intro.\n\n## Changelog\n\n{body}");
    let section = parse(&text, Source::Description)
        .unwrap_or_else(|p| panic!("{body}\n{p:#?}"))
        .unwrap();
    let commit = squash(&text);
    assert_eq!(
        parse(&commit, Source::Commit).as_ref(),
        Ok(&Some(parse(&text, Source::Description).unwrap().unwrap())),
        "differs after squashing:\n{commit}"
    );
    section
}

fn problems(body: &str) -> String {
    parse(&format!("## Changelog\n\n{body}"), Source::Description)
        .expect_err(body)
        .join("\n")
}

/// What GitHub does to a description in a squash commit: it wraps the text at 72
/// characters, drops the indentation of the wrapped text and keeps code blocks.
pub fn squash(text: &str) -> String {
    let mut out = String::new();
    for line in scan(text) {
        if line.class != Class::Text {
            out.push_str(line.text);
            out.push('\n');
            continue;
        }
        let mut width = 0;
        for word in line.text.split_whitespace() {
            if width > 0 && width + 1 + word.len() > 72 {
                out.push('\n');
                width = 0;
            } else if width > 0 {
                out.push(' ');
                width += 1;
            }
            out.push_str(word);
            width += word.len();
        }
        out.push('\n');
    }
    out
}

/// The `md` code blocks of a page that contain a section.
pub fn examples(page: &str) -> Vec<String> {
    let mut examples = Vec::new();
    let mut current: Option<String> = None;
    for line in scan(page) {
        match (line.class, &mut current) {
            (Class::Fence, _) => {
                current = line.text.trim().ends_with("`md").then(String::new);
            }
            (Class::Code, Some(text)) => {
                if line.text.trim_start().starts_with("```") && !text.is_empty() {
                    let text = current.take().unwrap();
                    if text.contains("## Changelog") {
                        examples.push(text);
                    }
                } else {
                    text.push_str(line.text);
                    text.push('\n');
                }
            }
            _ => {}
        }
    }
    examples
}

#[test]
fn examples_in_the_skill_and_the_docs_are_valid() {
    for (page, count) in [
        (include_str!("../../skills/communique-pr/SKILL.md"), 6),
        (include_str!("../../docs/guide/changelog.md"), 4),
    ] {
        let examples = examples(page);
        assert_eq!(examples.len(), count, "{examples:#?}");
        for example in examples {
            let parsed = parse(&example, Source::Description).unwrap_or_else(|p| panic!("{p:#?}"));
            assert!(parsed.is_some(), "{example}");
            assert_eq!(
                parse(&squash(&example), Source::Commit).unwrap(),
                parsed,
                "{example}"
            );
        }
    }
}

#[test]
fn reads_entries_with_all_their_lines() {
    let section = section(
        "- Changed: The macOS sandbox now blocks the Keychain, so `gh`, `git` and coding\n  \
         agents that sign in through it appear signed out.\n  \
         Upgrade: To allow it again, set `sandbox_allow_keychain = true`.\n\
         * Deprecated: `run --all` is replaced.\n  \
         Upgrade: Use `--every`.\n  Removal: 2027-06-01\n  Package: mbx-cache-core\n",
    );
    assert_eq!(
        section.entries,
        [
            Entry {
                kind: Kind::Changed,
                experimental: false,
                text:
                    "The macOS sandbox now blocks the Keychain, so `gh`, `git` and coding agents \
                       that sign in through it appear signed out."
                        .into(),
                upgrade: Some("To allow it again, set `sandbox_allow_keychain = true`.".into()),
                announced_in: None,
                removal: None,
                package: None,
            },
            Entry {
                kind: Kind::Deprecated,
                experimental: false,
                text: "`run --all` is replaced.".into(),
                upgrade: Some("Use `--every`.".into()),
                announced_in: None,
                removal: Some("2027-06-01".into()),
                package: Some("mbx-cache-core".into()),
            },
        ]
    );
}

#[test]
fn reads_qualifiers_and_numbers() {
    let section = section(
        "- breaking (experimental): Gone.\n  Upgrade: Move it.\n\n- Removed #17792: No token is sent.\n",
    );
    assert_eq!(section.entries[0].kind, Kind::Breaking);
    assert!(section.entries[0].experimental);
    assert_eq!(section.entries[1].announced_in, Some(17792));
}

#[test]
fn an_upgrade_step_keeps_its_code_block() {
    let section = section(
        "- Breaking: The table has a new name.\n  Upgrade: Rename it:\n\n  ```toml\n  [new]\n    a = 1\n\n  # ## Changelog\n  ```\n- Fixed: Another.\n",
    );
    assert_eq!(
        section.entries[0].upgrade.as_deref(),
        Some("Rename it:\n\n```toml\n[new]\n  a = 1\n\n# ## Changelog\n```")
    );
    assert_eq!(section.entries.len(), 2);
}

#[test]
fn reads_none_and_part_of() {
    for text in ["None", "none.", "- None"] {
        assert!(section(text).none, "{text}");
    }
    assert_eq!(section("Part of #12").part_of, [12]);
    assert_eq!(section("- Part of #12.\n- Part of #13").part_of, [12, 13]);
    let mixed = section("- Part of #12\n- Fixed: Something else.");
    assert_eq!((mixed.part_of.len(), mixed.entries.len()), (1, 1));
}

#[test]
fn the_section_ends_before_what_others_add() {
    for rest in [
        "\n*AI-assisted — Tool: example.*",
        "\n### Notes\n- Fixed: not an entry",
        "\n---------\n\nCo-authored-by: A <a@example.com>",
        "\n<!-- summary -->\n- Fixed: written by a bot",
        "\n```sh\nexample\n```",
        "## Next",
    ] {
        let section = section(&format!("- Fixed: One.\n{rest}\n"));
        assert_eq!(section.entries.len(), 1, "{rest}");
        assert_eq!(section.entries[0].text, "One.", "{rest}");
    }
}

#[test]
fn ignores_headings_in_code_and_comments() {
    for text in [
        "",
        "### Changelog\n- Fixed: x",
        "# Changelog",
        "````md\n```\n## Changelog\n```\n- Fixed: x\n````",
        "~~~\n## Changelog\n~~~",
        "<!--\n## Changelog\n-->",
        "<!-- a --> <!--\n## Changelog\n-->",
        "<div><!--\n## Changelog\n- Fixed: Hidden.\n--></div>",
        "<details open><summary>`a`</summary><!--\n## Changelog\n- Fixed: Hidden.\n-->",
        "##Changelog",
    ] {
        assert_eq!(parse(text, Source::Description), Ok(None), "{text}");
    }
    for text in [
        "```text```\n\n## Changelog\n- Fixed: x",
        "<div><!-- a --></div>\n\n## Changelog\n- Fixed: x",
        "Write `<!--` first.\n## Changelog\n- Fixed: x",
        "<div title=\"<!--\">\n\n## Changelog\n- Fixed: x\n\n</div>",
        "<!-->\n## Changelog\n- Fixed: x",
        "<span>Write</span> `<!--` first.\n\n## Changelog\n- Fixed: x",
    ] {
        let section = parse(text, Source::Description).unwrap();
        assert_eq!(section.expect(text).entries.len(), 1, "{text}");
    }
    let template = "## changelog\r\n<!-- Write `None`\r\nif users don't notice it. -->\r\n\r\n- Fixed: x\r\n  y\r\n";
    let section = parse(template, Source::Description).unwrap().unwrap();
    assert_eq!(section.entries[0].text, "x y");
}

#[test]
fn a_wrapped_line_in_a_commit_can_start_with_a_dash() {
    let commit = "## Changelog\n\n- Fixed: One thing\n- or another: both work.\nUpgrade: Nothing\n- to do.\n- Added: Two.\n";
    let section = parse(commit, Source::Commit).unwrap().unwrap();
    assert_eq!(section.entries.len(), 2);
    assert_eq!(
        section.entries[0].text,
        "One thing - or another: both work."
    );
    assert_eq!(
        section.entries[0].upgrade.as_deref(),
        Some("Nothing - to do.")
    );
}

#[test]
fn explains_what_is_wrong() {
    for (body, expected) in [
        ("", "is empty"),
        (
            "Fixed the parser.",
            "This isn't an entry: `Fixed the parser.`",
        ),
        ("- **Fixed:** x", "This isn't an entry"),
        ("- Improved: x", "`Improved` isn't a kind"),
        ("- Fixed:", "has no text"),
        ("- Fixed (beta): x", "Only `(experimental)`"),
        ("- Breaking: x", "needs an `Upgrade:` line"),
        ("- Breaking (experimental): x", "needs an `Upgrade:` line"),
        ("- Deprecated: x", "needs an `Upgrade:` line"),
        ("- Changed: x\n  Upgrade:", "`Upgrade:` has no text"),
        (
            "- Changed: x\n  Upgrade: a\n  Upgrade: b",
            "more than one `Upgrade:`",
        ),
        (
            "- Changed: x. Upgrade: y",
            "Start a new line for `Upgrade:`",
        ),
        (
            "- Deprecated: x after the next upgrade: use JSON.\n  Upgrade: y",
            "Start a new line for `upgrade:`",
        ),
        (
            "- Deprecated: It used `example Upgrade: mode`.\n  Upgrade: y",
            "Start a new line for `Upgrade:`",
        ),
        (
            "- Deprecated: It takes no arguments\tUpgrade: use new.\n  Upgrade: y",
            "Start a new line for `Upgrade:`",
        ),
        (
            "- Fixed: This is text: # comment.",
            "starts with `# comment.` would end",
        ),
        ("- Fixed: x\n  Upgrade: a ---", "starts with `---`"),
        (
            &format!("- Fixed: x --- {}", "y".repeat(80)),
            "starts with `---`",
        ),
        (
            &format!("- Fixed: x - None {}", "y".repeat(80)),
            "starts with `- None`",
        ),
        (
            &format!("- Changed: x\n  Upgrade: {}\n- Fixed: y", "-".repeat(80)),
            "GitHub wraps the text",
        ),
        ("- Fixed: x - Added: y", "starts with `- Added: y`"),
        ("- Fixed: x ``` y", "GitHub wraps the text"),
        ("- Fixed: x <!-- y -->", "GitHub wraps the text"),
        ("- Fixed: x\n  Removal: 3.0.0", "only for `Deprecated`"),
        (
            "- Deprecated: x\n  Upgrade: y\n  Removal: soon",
            "has to be a version",
        ),
        ("- Fixed: x\n  Package: a and b", "name of one package"),
        ("- Removed: x", "name the pull request"),
        ("- Removed (experimental): x", "`Breaking (experimental)`"),
        ("- Fixed #1: x", "Only `Removed` has a number"),
        (
            "- Fixed #18446744073709551616: x",
            "isn't the number of a pull request",
        ),
        (
            "- Removed #18446744073709551616: x",
            "isn't the number of a pull request",
        ),
        ("- None\n- Fixed: x", "can't stand next to"),
        ("- Fixed: x\n  - y", "Lists inside an entry"),
        ("- Fixed: x\n\n  More.", "one paragraph"),
        (
            "- Fixed: x\n  # Usage\n- Foo: y",
            "inside an entry aren't possible: `# Usage`",
        ),
        (
            "- Deprecated: x\n  Upgrade: y\n    ### Migration\n  Removal: 3.0.0",
            "inside an entry aren't possible: `### Migration`",
        ),
        (
            "- Fixed: x\n  ---\n- Added: y",
            "inside an entry aren't possible: `---`",
        ),
        (
            "- Fixed: x\n  <!-- y -->\n- Added: y",
            "inside an entry aren't possible",
        ),
        ("- Fixed: x\n\nMore.\n\n- Added: y", "isn't read"),
        ("- Fixed: x\n  ```\n  y\n  ```", "Only the `Upgrade:` line"),
        ("```\nx\n```", "starts with a code block"),
        (
            "- Changed: x\n  Upgrade: y\n  ```\n  z\n  ```\n  after",
            "would be lost",
        ),
        ("- Fixed: x\n\n## Changelog\n- Added: y", "more than one"),
    ] {
        let found = problems(body);
        assert!(found.contains(expected), "{body}\n{found}");
    }
    // Reading goes on after a heading inside an entry.
    assert!(problems("- Fixed: x\n  # Usage\n- Foo: y").contains("`Foo` isn't a kind"));
    // Everything at once, so nobody has to fix one problem after the other.
    assert_eq!(problems("- Breaking: x\n- Foo: y").lines().count(), 2);
}

#[test]
fn code_can_start_with_a_wide_space() {
    let section = section("- Changed: x\n  Upgrade: y\n  ```\n\u{2003}a\n   b\n  ```");
    assert_eq!(
        section.entries[0].upgrade.as_deref(),
        Some("y\n\n```\n\u{2003}a\n b\n```")
    );
}

#[test]
fn field_names_in_code_are_text() {
    let found = section("- Fixed: The check reads `Upgrade: x` in a sentence.");
    assert_eq!(found.entries[0].upgrade, None);
}

#[test]
fn signs_in_a_sentence_are_text() {
    for text in [
        "C# and F# work, see #12 and `# comment`.",
        "It takes 3 - 2 = 1, a -- b and `--- a`.",
        "`<!--` and `- Added: x` are read as code.",
        "The upgrade is quick - none of the packages changed.",
    ] {
        assert_eq!(section(&format!("- Fixed: {text}")).entries[0].text, text);
    }
}

#[test]
fn long_words_decide_where_a_line_ends() {
    let code = format!("Read ```{}```.", "a".repeat(80));
    assert_eq!(section(&format!("- Fixed: {code}")).entries[0].text, code);
    let rule = format!(
        "- Deprecated: {} --- {}.\n  Upgrade: Use new.\n  Removal: 3.0.0",
        "a".repeat(55),
        "b".repeat(69)
    );
    assert!(problems(&rule).contains("starts with `---`"));
    // With more indentation, less fits on the line.
    for body in ["- Fixed: x\n          Upgrade: ", "   -    Fixed: "] {
        let entry = format!("{body}{}", "-".repeat(56));
        assert!(
            problems(&entry).contains("GitHub wraps the text"),
            "{entry}"
        );
    }
    let link = format!("https://example.com/{}", "a".repeat(60));
    assert_eq!(section(&format!("- Fixed: {link}")).entries[0].text, link);
    for space in ["\t", "   "] {
        let entry = format!(
            "- Fixed: {} - Added{space}(experimental): y",
            "a".repeat(63)
        );
        assert!(problems(&entry).contains("starts with `- Added (experimental): y`"));
    }
}

#[test]
fn wrapping_the_text_around_the_section_keeps_it() {
    let entry = "## Changelog\n\n- Fixed: x";
    let (words, long) = ("a".repeat(72), "b".repeat(72));
    for text in [
        format!("{words} ~~~\n\n{entry}"),
        format!("{words} <!-- b\n\n{entry}"),
        format!("{words} <!-- b\n\n```\n-->\n```\n\n{entry}"),
        format!("{words} <!-- b\nc --> <!-- d\n\n{entry}"),
        format!("{words} <!-- b --><!-- c\n\n{entry}"),
        format!("{words} ``` {long} ``` c\n\n{entry}"),
        format!("{words} ## Changelog {long}\n\n{entry}"),
        format!("{entry}\n\n## Other\n\n{words} ## Changelog"),
    ] {
        let found = parse(&text, Source::Description)
            .expect_err(&text)
            .join("\n");
        assert!(found.contains("would hide"), "{text}\n{found}");
    }
    for text in [
        format!("{words} ```b``` <!-- b --> `## Changelog` ## Other\n\n{entry}"),
        format!("{entry}\n\n## Other\n\n{words} ~~~ <!-- b"),
        format!("{words} <!-- note\ncontinued -->\n\n{entry}"),
        format!("{words} <!-- first\n--> <!-- second\n-->\n\n{entry}"),
    ] {
        let section = parse(&text, Source::Description).expect(&text);
        assert_eq!(parse(&squash(&text), Source::Commit), Ok(section), "{text}");
    }
}

/// An accepted description has to mean the same in the commit. This tries many
/// combinations of signs that have a meaning at the start of a line.
#[test]
fn accepted_descriptions_survive_wrapping() {
    let long = [
        "y".repeat(68),
        "-".repeat(75),
        format!("<!--{}", "z".repeat(75)),
    ];
    let mut words = vec![
        "a",
        "word",
        "`code`",
        "`a",
        "b`",
        "#",
        "##",
        "#12",
        "---",
        "-",
        "*",
        "***",
        "- -",
        "+",
        "```",
        "~~~",
        "`````",
        "<!--",
        "-->",
        "<div>",
        "<div><!--",
        "<b>",
        "Upgrade:",
        "upgrade:x",
        "`Upgrade:",
        "Removal:",
        "Package:",
        "None",
        "None.",
        "Part of #1",
        "Fixed:",
        "Added: x",
        "- None",
        "- Fixed: x",
        "\t",
        "\u{2003}",
        "1.",
        ">",
        "|",
        "=====",
        "Changelog",
    ];
    words.extend(long.iter().map(String::as_str));
    let mut around_words = words.clone();
    around_words.extend(["## Changelog", "<!-- a -->", "--><!--", "--> <!-- b"]);
    let mut seed = 1_u64;
    let mut next = |limit: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        usize::try_from(seed >> 33).unwrap() % limit
    };
    let normal = |section: &Section| {
        serde_json::to_string(&section.entries)
            .unwrap()
            .replace("\\t", " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    let mut accepted = 0;
    for _ in 0..20_000 {
        let mut text = String::new();
        let around = |text: &mut String, next: &mut dyn FnMut(usize) -> usize| {
            text.push_str(&"plain ".repeat(next(14)));
            for _ in 0..next(5) {
                text.push_str(around_words[next(around_words.len())]);
                text.push(if next(4) == 0 { '\n' } else { ' ' });
            }
            text.push_str("end\n\n");
        };
        around(&mut text, &mut next);
        text.push_str("## Changelog\n\n");
        for start in ["- Changed: ", "  Upgrade: ", "- Fixed: "] {
            text.push_str(start);
            // Plain words in front, so that the others get to every place in a line.
            text.push_str(&"plain ".repeat(next(14)));
            for _ in 0..=next(3) {
                text.push_str(words[next(words.len())]);
                text.push_str(if next(12) == 0 { "\n    " } else { " " });
            }
            text.push_str("end\n");
        }
        text.push_str("\n## Other\n\n");
        around(&mut text, &mut next);
        let Ok(Some(section)) = parse(&text, Source::Description) else {
            continue;
        };
        accepted += 1;
        let commit = squash(&text);
        match &parse(&commit, Source::Commit) {
            Ok(Some(found)) if normal(found) == normal(&section) => {}
            found => panic!("{text}\n=== commit\n{commit}\n=== {section:#?}\n{found:#?}"),
        }
    }
    assert!(accepted > 1000, "{accepted}");
}
