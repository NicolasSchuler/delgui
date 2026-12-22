//! Guessing a syntax from pasted text.
//!
//! delta infers highlighting from a filename, and a pasted panel has none. A
//! file panel can borrow the file's name, but a paste has to be sniffed.
//!
//! The bias here is deliberately towards **returning `None`**. Prose is a normal
//! thing to paste, and delta renders unhighlighted text perfectly well, whereas
//! prose mistaken for code gets sprayed with meaningless colour. A wrong guess
//! is worse than no guess, so every rule below demands positive evidence and
//! ties are resolved as "don't know". Words are not enough evidence for most
//! languages, because many keywords are everyday English: the text also has to
//! contain the punctuation of code.

use std::cmp::Reverse;

/// Minimum score before we claim to recognise anything.
const THRESHOLD: u32 = 3;

/// Sniffing happens while the user edits, so one pasted minified line must not
/// make each keystroke clone megabytes before delta's own size guard is reached.
/// This is bytes rather than characters because allocation is the cost being
/// bounded; [`sample`] backs up to a UTF-8 boundary when the limit cuts a line.
const MAX_SAMPLE_BYTES: usize = 64 * 1024;
const MAX_SAMPLE_LINES: usize = 400;

/// Returns an extension token suitable for `--default-language`, or `None` when
/// the text does not look like code.
///
/// # Examples
///
/// ```
/// use delgui_core::language::detect;
///
/// let code = "fn main() {\n    let mut x: Vec<u8> = vec![];\n    x.push(1);\n}";
/// assert_eq!(detect(code), Some("rs"));
/// assert_eq!(detect("The quick brown fox jumps over the lazy dog."), None);
/// ```
pub fn detect(text: &str) -> Option<&'static str> {
    let sample = sample(text);
    let trimmed = sample.trim_start();
    if trimmed.is_empty() {
        return None;
    }

    // Unambiguous openings first: these are structural, not statistical. Rust
    // files may begin with an attribute, `#![allow(…)]`, which is no shebang.
    if let Some(rest) = trimmed.strip_prefix("#!").filter(|rest| !rest.starts_with('[')) {
        let line = rest.lines().next().unwrap_or_default().trim();
        let interpreter = shebang_interpreter(line);
        for (needle, lang) in [
            ("python", "py"),
            ("node", "js"),
            ("ruby", "rb"),
            ("perl", "pl"),
            ("bash", "sh"),
            ("zsh", "sh"),
            ("sh", "sh"),
        ] {
            if interpreter.starts_with(needle) {
                return Some(lang);
            }
        }
        return Some("sh");
    }
    if trimmed.starts_with("<?xml") {
        return Some("xml");
    }
    if trimmed.get(..14).is_some_and(|head| head.eq_ignore_ascii_case("<!doctype html")) {
        return Some("html");
    }
    if looks_like_json(trimmed, text) {
        return Some("json");
    }
    if sample
        .lines()
        .any(|l| l.starts_with("@@ -") || l.starts_with("diff --git "))
    {
        return Some("diff");
    }

    let mut scores: Vec<(&'static str, u32)> = RULES
        .iter()
        .map(|(lang, needles)| {
            let hits = needles
                .iter()
                .filter(|n| contains_token(&sample, n))
                .count() as u32;
            (*lang, hits)
        })
        .collect();
    scores.sort_by_key(|(_, score)| Reverse(*score));

    // A clear winner, or a tie we refuse to break.
    let [(lang, best), rest @ ..] = scores.as_slice() else { return None };
    let clear = *best >= THRESHOLD && rest.first().is_none_or(|(_, second)| second < best);
    // YAML and SQL are mostly words, and their needles are not English ones.
    // Plain Ruby (`module`/`def` ... `end`) can also have no punctuation.
    let is_code = || {
        matches!(*lang, "yaml" | "sql")
            || (*lang == "rb" && has_ruby_structure(&sample))
            || has_code_punctuation(&sample)
    };
    (clear && is_code()).then_some(*lang)
}

fn shebang_interpreter(line: &str) -> &str {
    let mut parts = line.split_whitespace();
    let Some(first) = parts.next() else { return "" };
    let program = first.rsplit('/').next().unwrap_or(first);
    if program == "env" {
        for arg in parts {
            if arg == "-S" || arg.starts_with('-') || arg.contains('=') {
                continue;
            }
            return arg.rsplit('/').next().unwrap_or(arg);
        }
    }
    program
}

fn has_ruby_structure(sample: &str) -> bool {
    let starts_block = sample.lines().any(|line| {
        let trimmed = line.trim_start();
        trimmed.starts_with("def ") || trimmed.starts_with("module ") || trimmed.starts_with("class ")
    });
    let ends_block = sample.lines().any(|line| line.trim() == "end");
    starts_block && ends_block
}

/// Copy a representative prefix without splitting a UTF-8 code point.
///
/// `str::lines` also preserves the old CRLF behaviour: the carriage return is
/// stripped before lines are joined with a single newline.
fn sample(text: &str) -> String {
    let mut sample = String::with_capacity(text.len().min(MAX_SAMPLE_BYTES));
    for (index, line) in text.lines().take(MAX_SAMPLE_LINES).enumerate() {
        if index > 0 {
            if sample.len() == MAX_SAMPLE_BYTES {
                break;
            }
            sample.push('\n');
        }

        let remaining = MAX_SAMPLE_BYTES - sample.len();
        let mut end = line.len().min(remaining);
        while !line.is_char_boundary(end) {
            end -= 1;
        }
        sample.push_str(&line[..end]);
        if end < line.len() {
            break;
        }
    }
    sample
}

/// Match a needle only when it stands alone, so that "in" inside "point" or
/// "fn" inside "info" does not count.
///
/// Prose still scores with needles that are words of their own: "new", "public"
/// and "class" are three for Java. [`has_code_punctuation`] is what rejects it.
fn contains_token(haystack: &str, needle: &str) -> bool {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let boundary = |c: Option<char>| c.is_none_or(|c| !is_word(c));
    let check_start = needle.chars().next().is_some_and(is_word);
    let check_end = needle.chars().next_back().is_some_and(is_word);
    let mut from = 0;
    while let Some(idx) = haystack[from..].find(needle) {
        let start = from + idx;
        let end = start + needle.len();
        let before = haystack[..start].chars().next_back();
        let after = haystack[end..].chars().next();
        if (!check_start || boundary(before)) && (!check_end || boundary(after)) {
            return true;
        }
        from = end;
    }
    false
}

/// Whether at least two in a hundred visible characters are ones that code is
/// full of and prose is not.
///
/// A long line counts with its beginning only. Otherwise one line of minified
/// data would outweigh all the lines around it.
fn has_code_punctuation(sample: &str) -> bool {
    let (mut marks, mut all) = (0usize, 0usize);
    for c in sample.lines().flat_map(|line| line.chars().take(200)).filter(|c| !c.is_whitespace()) {
        all += 1;
        marks += usize::from("{}()[];=<>_$&|#@".contains(c));
    }
    marks * 100 >= all * 2
}

/// `whole` is the text that `sample` begins: the bracket that closes a document
/// is at the end of it, however long it is.
fn looks_like_json(sample: &str, whole: &str) -> bool {
    let end = whole.trim_end();
    let paired = (sample.starts_with('{') && end.ends_with('}'))
        || (sample.starts_with('[') && end.ends_with(']'));
    if !paired || !sample.contains("\":") {
        return false;
    }
    // Check the first non-whitespace token inside the outer container so
    // prose (`[Note: "hi": bye]`) and JS/Rust blocks (`{ const x = {"a": 1}; }`)
    // are not mistaken for JSON.
    let inner = sample[1..].trim_start();
    if sample.starts_with('{') {
        inner.starts_with('"') || inner.starts_with('}')
    } else {
        inner.starts_with(['{', '[', '"', ']'])
    }
}

/// Tokens that are common in the language. Kept small on purpose, because many
/// of them are English words as well: more needles means more ways for a
/// paragraph to score.
#[rustfmt::skip]
const RULES: &[(&str, &[&str])] = &[
    ("rs",   &["fn", "let", "impl", "pub", "->", "::", "match", "mut", "use", "&str", "Vec<"]),
    ("py",   &["def", "import", "self", "elif", "None", "True", "lambda", "__init__", "print("]),
    ("js",   &["function", "const", "=>", "var", "return", "require(", "console.log", "null", "let"]),
    ("ts",   &["interface", "=>", "const", "export", "import", "readonly", ": string", ": number"]),
    ("go",   &["func", "package", ":=", "import", "nil", "defer", "chan", "struct"]),
    ("c",    &["#include", "int", "void", "char", "return", "struct", "sizeof", "NULL"]),
    ("java", &["public", "class", "static", "void", "import", "extends", "@Override", "new"]),
    ("rb",   &["def", "end", "require", "module", "nil", "puts", "attr_accessor", "do"]),
    ("sh",   &["echo", "fi", "esac", "$(", "then", "done", "export", "elif"]),
    ("sql",  &["SELECT", "FROM", "WHERE", "JOIN", "INSERT", "UPDATE", "GROUP BY", "CREATE TABLE"]),
    ("html", &["<div", "<span", "</", "<p>", "<a ", "<body", "<script", "<head"]),
    ("css",  &["px", "color:", "margin", "padding", "font-size", "display:", "background"]),
    ("toml", &["[package]", "[dependencies]", "version =", "name =", "true", "false"]),
    ("yaml", &["- name:", "steps:", "image:", "env:", "runs-on:", "version:"]),
];

#[cfg(test)]
mod tests {
    use super::{MAX_SAMPLE_BYTES, MAX_SAMPLE_LINES, detect, sample};

    /// The case that matters most: prose must not be mistaken for code.
    #[test]
    fn prose_is_not_a_language() {
        let samples = [
            "The quick brown fox jumps over the lazy dog. It does this repeatedly,\n\
             and no one is quite sure why.",
            "Dear Nicolas,\n\nThank you for your submission. The reviewers found the\n\
             argument in section 3 compelling, but would like to see the derivation\n\
             expanded before publication.\n\nBest regards",
            "Abstract. We present a method for comparing two texts without first\n\
             writing them to disk. Our approach lets the user paste directly, and\n\
             defers rendering to an existing tool.",
            "shopping list\nmilk\nbread\nsomething for dinner\n",
            // Enough keywords of Java, JavaScript or Rust for a clear winner, in plain sentences.
            "The new policy is open to the public and extends to every class of customer.",
            "The tenant shall return the keys. This contract is null and void if the parties\n\
             let the term lapse. The function room is excluded.",
            "Dear all,\n\nPlease let us know which seats you want to use. The match starts at\n\
             eight; the pub next door is open before the game.\n\nThanks",
            "This License does not grant the public a new class of rights: it extends the ones\n\
             you have. The covered work must carry prominent notices (see section 5), and any\n\
             import into a static archive is void.",
            "",
            "   \n\n  ",
        ];
        for s in samples {
            assert_eq!(detect(s), None, "misdetected prose as code: {s:?}");
        }
    }

    #[test]
    fn recognises_common_languages() {
        assert_eq!(
            detect("fn main() {\n    let mut x: Vec<u8> = vec![];\n    x.push(1);\n}"),
            Some("rs")
        );
        assert_eq!(
            detect("def f(self):\n    import os\n    if x is None:\n        return True"),
            Some("py")
        );
        assert_eq!(
            detect("package main\n\nimport \"fmt\"\n\nfunc main() { x := 1; _ = x }"),
            Some("go")
        );
        assert_eq!(
            detect("SELECT a FROM t JOIN u ON x WHERE y GROUP BY z"),
            Some("sql")
        );
    }

    #[test]
    fn structural_formats_win_outright() {
        assert_eq!(detect("#!/usr/bin/env python3\nx = 1\n"), Some("py"));
        assert_eq!(detect("#!/bin/bash\nls\n"), Some("sh"));
        assert_eq!(detect("{\n  \"name\": \"x\",\n  \"v\": 2\n}"), Some("json"));
        assert_eq!(detect("<?xml version=\"1.0\"?><a/>"), Some("xml"));
        assert_eq!(
            detect("diff --git a/x b/x\n@@ -1 +1 @@\n-a\n+b\n"),
            Some("diff")
        );
    }

    #[test]
    fn a_rust_attribute_is_not_a_shebang() {
        let code = "#![allow(dead_code)]\nuse std::fs;\n\nfn main() {\n    let mut x: Vec<u8> = Vec::new();\n    x.push(1);\n}\n";
        assert_eq!(detect(code), Some("rs"));
        assert_eq!(detect("#!/usr/bin/unknown\nx\n"), Some("sh"));
    }

    /// The closing bracket lies outside the sample in both of the long ones.
    #[test]
    fn json_is_recognised_whatever_its_length() {
        for (entries, value) in [(1, "1".to_string()), (MAX_SAMPLE_LINES, "1".into()), (3, format!("\"{}\"", "x".repeat(MAX_SAMPLE_BYTES)))] {
            let lines: Vec<String> = (0..entries).map(|n| format!("  \"key {n}\": {value}")).collect();
            let text = format!("{{\n{}\n}}\n\n", lines.join(",\n"));
            assert_eq!(detect(&text), Some("json"), "{entries} entries, {} bytes", text.len());
            assert_eq!(detect(&format!("{text}and a remark")), None, "{entries} entries and more text");
        }
    }

    /// Markdown is mostly prose, and delta highlights it very lightly. Guessing
    /// wrong here costs more than leaving it alone.
    #[test]
    fn markdown_prose_stays_unhighlighted() {
        assert_eq!(
            detect("# Title\n\nSome ordinary paragraph text goes here.\n"),
            None
        );
    }

    #[test]
    fn sniffing_is_byte_bounded_and_utf8_safe() {
        let text = "é".repeat(MAX_SAMPLE_BYTES);
        let sampled = sample(&text);

        assert!(sampled.len() <= MAX_SAMPLE_BYTES);
        assert!(sampled.is_char_boundary(sampled.len()));
        assert_eq!(sampled.len() % 'é'.len_utf8(), 0);
    }

    #[test]
    fn content_after_the_byte_budget_cannot_change_the_guess() {
        let mut text = "ordinary prose ".repeat(MAX_SAMPLE_BYTES / 4);
        text.push_str("\nfn main() { let mut value: Vec<u8> = Vec::new(); }");

        assert_eq!(detect(&text), None);
    }

    #[test]
    fn early_evidence_survives_a_large_suffix() {
        let mut text = String::from("fn main() { let mut value: Vec<u8> = Vec::new(); }\n");
        text.push_str(&"x".repeat(MAX_SAMPLE_BYTES * 2));

        assert_eq!(detect(&text), Some("rs"));
    }

    #[test]
    fn edge_cases_in_tokens_shebangs_json_html_and_ruby() {
        assert_eq!(detect("[Note: he said \"hello\": then left]"), None);
        assert_eq!(detect("@@ note: revisit later\n"), None);
        assert_eq!(detect("<!doctype html><html><body>hi</body></html>"), Some("html"));
        assert_eq!(detect("#!/Users/pythonista/bin/ruby\nputs 1\n"), Some("rb"));
        assert_eq!(detect("module Greeter\n  def greet\n    puts name\n  end\nend\n"), Some("rb"));
        assert!(super::contains_token("Vec<u8>", "Vec<"));
        assert!(super::contains_token("print(x)", "print("));
        assert!(!super::contains_token("&string", "&str"));
        assert!(!super::contains_token("my__init__x", "__init__"));
    }
}
