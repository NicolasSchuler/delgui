//! Tests that pin the assumptions delgui rests on.
//!
//! Each of these corresponds to a finding in `docs/research.md`. They run
//! against the delta binary actually installed, so they double as a canary for
//! delta upgrades changing something underneath us.

mod common;

use common::under_gitconfig;
use delgui_core::ansi::{self, Color, Line};
use delgui_core::comparison::{HunkUnavailable, Mode, WITHOUT_SYNTAX, compare};
use delgui_core::delta::{
    Appearance, Cancel, Delta, DeltaError, Granularity, IgnoreRules, Input, Options, Whitespace,
};
use std::io::Write as _;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

const LEFT: &str = "fn main() {\n\tlet s = \"héllo wörld\";\n\tprintln!(\"{}\", s);\n}\n";
const RIGHT: &str =
    "fn main() {\n\tlet s = \"héllo, wörld!\";\n\tlet n = 42;\n\tprintln!(\"{} {}\", s, n);\n}\n";

fn delta() -> &'static Delta {
    static DELTA: OnceLock<Delta> = OnceLock::new();
    DELTA.get_or_init(|| {
        Delta::discover().expect("these tests require `delta` on PATH (brew install git-delta)")
    })
}

fn buffers() -> (Input, Input) {
    (Input::new(LEFT), Input::new(RIGHT))
}

/// Runs independent subprocess-heavy cases across a bounded worker pool so a
/// matrix test does not serialize dozens of `git diff`/`delta` spawns.
fn par_for_each<T: Sync>(items: &[T], work: impl Fn(&T) + Sync) {
    let workers = std::thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(4)
        .clamp(1, 8)
        .min(items.len());
    if workers <= 1 {
        items.iter().for_each(work);
        return;
    }
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(item) = items.get(i) else { break };
                work(item);
            });
        }
    });
}

/// Every rendering mode delta offers, so a parser gap shows up here rather than
/// as a mis-rendered diff.
fn all_modes() -> Vec<(&'static str, Options)> {
    let base = || Options {
        inherit_gitconfig: false,
        default_language: Some("rs".into()),
        // delta's own default, stated because `BAT_THEME` can name another.
        syntax_theme: Some("Monokai Extended".into()),
        ..Options::default()
    };
    vec![
        ("unified", base()),
        (
            "side-by-side",
            Options {
                side_by_side: true,
                ..base()
            },
        ),
        (
            "side-by-side-no-line-numbers",
            Options {
                side_by_side: true,
                line_numbers: false,
                ..base()
            },
        ),
        (
            "no-line-numbers",
            Options {
                line_numbers: false,
                ..base()
            },
        ),
        (
            "narrow-wrap",
            Options {
                width: 40,
                side_by_side: true,
                ..base()
            },
        ),
        (
            "narrow-truncate",
            Options {
                width: 40,
                side_by_side: true,
                wrap: false,
                ..base()
            },
        ),
        (
            "hyperlinks",
            Options {
                extra_args: vec!["--hyperlinks".into()],
                ..base()
            },
        ),
        (
            "navigate",
            Options {
                extra_args: vec!["--navigate".into()],
                ..base()
            },
        ),
        (
            "color-only",
            Options {
                extra_args: vec!["--color-only".into()],
                ..base()
            },
        ),
        (
            "light",
            Options {
                extra_args: vec!["--light".into()],
                ..base()
            },
        ),
        (
            "theme-none",
            Options {
                syntax_theme: Some("none".into()),
                ..base()
            },
        ),
        (
            "raw",
            Options {
                extra_args: vec!["--raw".into()],
                ..base()
            },
        ),
    ]
}

/// Invoke delta's native two-file mode (`delta left right`) without going
/// through `Delta::diff`, so parity tests compare the owned pipeline against
/// what delta actually draws itself.
fn render_delta_two_file(
    d: &Delta,
    left: &std::path::Path,
    right: &std::path::Path,
    opts: &Options,
) -> Vec<u8> {
    let mut cmd = Command::new(&d.path);
    cmd.args(opts.to_args()).arg("--").arg(left).arg(right);
    cmd.env("COLORTERM", "truecolor");
    if std::env::var_os("TERM").is_none() {
        cmd.env("TERM", "xterm-256color");
    }
    if let Some(dir) = &opts.working_dir {
        cmd.current_dir(dir);
    }
    if !opts.inherit_gitconfig {
        cmd.env("GIT_CONFIG_GLOBAL", "/dev/null");
        cmd.env("GIT_CONFIG_SYSTEM", "/dev/null");
        cmd.env("GIT_CONFIG_NOSYSTEM", "1");
        cmd.env_remove("BAT_THEME");
    }
    // The Git that delta starts here hears everything the owned step shuts out:
    // variables, and attributes that call a file binary.
    for name in ["DELTA_FEATURES", "GIT_DIFF_OPTS", "GIT_EXTERNAL_DIFF", "GIT_CONFIG_PARAMETERS"] {
        cmd.env_remove(name);
    }
    cmd.env("GIT_CONFIG_COUNT", "1")
        .env("GIT_CONFIG_KEY_0", "core.attributesFile")
        .env("GIT_CONFIG_VALUE_0", "/dev/null")
        .env("GIT_ATTR_NOSYSTEM", "1");
    let out = cmd.output().expect("spawn delta two-file mode");
    assert!(
        matches!(out.status.code(), Some(0 | 1)),
        "delta two-file mode failed with {:?}: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr),
    );
    out.stdout
}

/// `delta a b` invokes `git diff --color=always`, which wraps its header
/// (`diff --git`, `index`, `---`, `+++`) in bold (`\x1b[1m...\x1b[m`) and its
/// `@@` hunk header in cyan (`\x1b[36m...\x1b[m`), whereas `Delta::diff`
/// deliberately passes `--no-color`. Under `--color-only` and `--raw`, delta
/// passes those lines through untouched, so strip only those Git header
/// wrappers there. The `index` line goes altogether: Git writes it for files,
/// not for pipes.
fn normalize_passthrough_git_headers(rendered: &[u8]) -> String {
    String::from_utf8_lossy(rendered)
        .lines()
        .map(|line| {
            if let Some(rest) = line.strip_prefix("\x1b[1m").and_then(|s| s.strip_suffix("\x1b[m"))
                && (rest.starts_with("diff --git ")
                    || rest.starts_with("--- ")
                    || rest.starts_with("+++ "))
            {
                rest
            } else if let Some(rest) =
                line.strip_prefix("\x1b[36m").and_then(|s| s.strip_suffix("\x1b[m"))
                && rest.starts_with("@@ ")
            {
                rest
            } else {
                line
            }
        })
        .filter(|line| !line.trim_start_matches("\x1b[1m").starts_with("index "))
        .collect::<Vec<_>>()
        .join("\n")
}

/// `patch` as Git writes it for two files, in place of the pipes that carried
/// the text. delta shows the names in some modes, as links for example.
fn between_files(patch: Vec<u8>, left: &str, right: &str) -> Vec<u8> {
    let patch = String::from_utf8(patch).unwrap();
    let input = |prefix: &str| patch.lines().find_map(|line| line.strip_prefix(prefix)).expect("a named input");
    let (old, new) = (input("--- "), input("+++ "));
    patch.replace(old, &format!("a/{left}")).replace(new, &format!("b/{right}")).into_bytes()
}

/// The frontend runs the `git diff --no-index` step itself for every render,
/// not only while merging, because everything decided before delta sees a patch
/// -- the context width, where each hunk begins and ends -- never reaches
/// delta's argv and cannot be read back out of the rendering.
///
/// That is only safe because delta's own two-file mode does the same thing:
/// `delta a b` is documented as `diff -u a b | delta`, and this is the
/// measurement behind it. It also fires if a delta upgrade changes how the
/// internal diff is invoked, which would be a silent divergence otherwise.
#[test]
fn patch_path_matches_two_file_mode() {
    let d = delta();
    let dir = unique_test_dir("patch-modes");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("left"), LEFT).unwrap();
    std::fs::write(dir.join("right"), RIGHT).unwrap();
    let mut modes = all_modes();
    for (_, opts) in &mut modes {
        opts.working_dir = Some(dir.clone());
    }
    let expected_diff_args = modes[0].1.git_diff_args();
    let expected_working_dir = modes[0].1.working_dir.clone();
    let (left, right) = buffers();
    let patch = between_files(d.diff(&left, &right, &modes[0].1).expect("diff"), "left", "right");
    par_for_each(&modes, |&(name, ref opts)| {
        assert_eq!(opts.git_diff_args(), expected_diff_args, "mode {name:?} changed git_diff_args");
        assert_eq!(opts.working_dir, expected_working_dir, "mode {name:?} changed working_dir");
        let direct = render_delta_two_file(d, "left".as_ref(), "right".as_ref(), opts);
        let piped = d.render_patch(&patch, opts).expect("render patch");
        if matches!(name, "color-only" | "raw") {
            assert_eq!(
                normalize_passthrough_git_headers(&direct),
                normalize_passthrough_git_headers(&piped),
                "mode {name:?}: owning the diff step changed the rendering",
            );
        } else {
            assert_eq!(
                String::from_utf8_lossy(&direct),
                String::from_utf8_lossy(&piped),
                "mode {name:?}: owning the diff step changed the rendering",
            );
        }
    });
    std::fs::remove_dir_all(&dir).ok();
}

/// A panel and the same bytes on disk must look alike, since file-vs-paste is the
/// headline use case. In a terminal delta infers the syntax from the file's name.
/// A panel reaches it without one, so delgui states the language instead.
#[test]
fn a_stated_language_draws_what_delta_infers_from_a_file_name() {
    let d = delta();
    let dir = unique_test_dir("file-name");
    std::fs::create_dir_all(&dir).unwrap();
    let (pl, pr) = (dir.join("l.rs"), dir.join("r.rs"));
    std::fs::write(&pl, LEFT).unwrap();
    std::fs::write(&pr, RIGHT).unwrap();
    let inferred = Options {
        inherit_gitconfig: false,
        syntax_theme: Some("Monokai Extended".into()),
        ..Options::default()
    };
    let direct = render_delta_two_file(d, &pl, &pr, &inferred);
    std::fs::remove_dir_all(&dir).ok();

    let (left, right) = buffers();
    let draw = |language: Option<&str>| {
        let opts = Options { default_language: language.map(String::from), ..inferred.clone() };
        String::from_utf8(d.render(&left, &right, &opts).expect("render")).unwrap()
    };
    let direct = String::from_utf8(direct).unwrap();
    assert_eq!(draw(Some("rs")), direct);
    assert_ne!(draw(None), direct, "the fixture is not highlighted, so this proves nothing");
}

/// The one thing every comparable tool offers that delta's two-file mode cannot:
/// `delta -w a b` is not an ignore, it is delta reading `-w` as `--width` and
/// then refusing the filename as a column count. It is reachable only because
/// the app runs the diff step itself.
#[test]
fn whitespace_can_be_ignored_because_the_diff_step_is_ours() {
    let d = delta();
    let left = Input::new("fn main() {\n    let s = 1;\n}\n");
    let right = Input::new("fn main() {\n\tlet   s   =   1;\n}\n");
    let exact = Options {
        inherit_gitconfig: false,
        default_language: Some("rs".into()),
        ..Options::default()
    };
    assert!(
        !d.diff(&left, &right, &exact).expect("diff").is_empty(),
        "the fixture has to differ for this to prove anything",
    );

    for mode in [Whitespace::Amount, Whitespace::All] {
        let opts = Options {
            ignore: IgnoreRules { whitespace: mode, ..IgnoreRules::default() },
            ..exact.clone()
        };
        let patch = d.diff(&left, &right, &opts).expect("diff");
        assert!(patch.is_empty(), "{mode:?} did not reach git diff");
        // An empty patch is an empty diff and not a refusal: delta is handed
        // nothing and says nothing, which is what "no differences" is drawn from.
        assert!(
            d.render_patch(&patch, &opts).expect("render").is_empty(),
            "{mode:?}: an ignored-away difference became an error",
        );
    }
}

/// `-I` is the rule-based half of the same idea, and the one tools like Beyond
/// Compare build a whole grammar language on. Here it is one pattern.
#[test]
fn lines_matching_a_pattern_are_not_differences() {
    let d = delta();
    let left = Input::new("build 4919\nreal change\n");
    let right = Input::new("build 5820\nreal change\n");
    let opts = Options {
        inherit_gitconfig: false,
        ignore: IgnoreRules { matching: Some("^build ".into()), ..IgnoreRules::default() },
        ..Options::default()
    };
    assert!(
        d.diff(&left, &right, &opts).expect("diff").is_empty(),
        "the only changed line matched the pattern",
    );

    let left = Input::new("build 4919\nreal change\n");
    let right = Input::new("build 5820\nreal change, edited\n");
    assert!(
        !d.diff(&left, &right, &opts).expect("diff").is_empty(),
        "a change that is not all pattern is still a difference",
    );
}

/// The text delta picked out *inside* each changed line: the spans whose
/// background is not the one the rest of that line carries, which is the same
/// `ESC[K` colour the erase fill uses.
fn emphasized(rendered: &[u8]) -> Vec<String> {
    let lines = ansi::parse(rendered);
    ansi::body(&lines)
        .iter()
        .filter_map(|line| {
            // Only a removed or added line has one; context lines are unpainted.
            let base = line.fill_to_eol?;
            let text: String = line
                .spans
                .iter()
                .filter(|span| span.style.bg.is_some_and(|bg| bg != base))
                .map(|span| span.text.as_str())
                .collect();
            (!text.is_empty()).then_some(text)
        })
        .collect()
}

/// What the granularity control actually does, measured rather than assumed.
///
/// The two flags behind it are delta's, and neither is validated against
/// anything: a renamed or dropped option would leave the control silently doing
/// nothing, which is precisely the failure this file exists to catch.
#[test]
fn granularity_narrows_what_is_emphasized() {
    let d = delta();
    let left = Input::new("fn main() {\n    let greeting = \"hi\";\n}\n");
    let right = Input::new("fn main() {\n    let greeting = \"hello\";\n}\n");
    let base = Options {
        inherit_gitconfig: false,
        default_language: Some("rs".into()),
        ..Options::default()
    };
    // Granularity only changes delta's argv, so diff once and reuse the patch.
    let patch = d.diff(&left, &right, &base).expect("diff");
    let render = |granularity| {
        let opts = Options {
            granularity,
            ..base.clone()
        };
        emphasized(&d.render_patch(&patch, &opts).expect("render"))
    };

    // `hi` becoming `hello` shares an `h`, and only the finest setting says so.
    assert_eq!(render(Granularity::Character), ["i", "ello"]);
    assert_eq!(render(Granularity::Word), ["hi", "hello"]);
    assert!(
        render(Granularity::Line).is_empty(),
        "whole-line colouring picks nothing out inside the line",
    );
}

/// Text that fills more than one row of the half it is in.
const TOO_LONG: &str = " and so on until the line is far too long for one half of the window";

/// To a reader an emoji made of several, or a letter with its accents, is one
/// character. If delta takes it for more it marks half of it, and side by side it
/// panics on the line as soon as that has to be broken.
#[test]
fn a_character_is_marked_whole_and_leaves_a_long_line_readable() {
    let pairs = [
        ("❤\u{fe0f}", "❤"), ("✔\u{fe0f}", "✖\u{fe0f}"), ("👩\u{200d}💻", "👨\u{200d}💻"), ("👍", "👍🏽"), ("🇩🇪", "🇩🇰"),
        ("1\u{fe0f}\u{20e3}", "2\u{fe0f}\u{20e3}"), ("👨\u{200d}👩\u{200d}👧", "👨\u{200d}👩\u{200d}👦"), ("e\u{301}", "e\u{300}"),
    ];
    par_for_each(&pairs, |&(old, new)| {
        let side = |character: &str| Input::new(format!("so {character}, {TOO_LONG}\n"));
        for granularity in [Granularity::Character, Granularity::Word] {
            for side_by_side in [false, true] {
                let opts = Options { granularity, side_by_side, width: 80, inherit_gitconfig: false, ..Options::default() };
                let drawn = compare(delta(), &side(old), &side(new), &opts, Mode::Read, &Cancel::default())
                    .unwrap_or_else(|error| panic!("{old} to {new}, {granularity:?}, {side_by_side}: {error}"));
                assert_eq!(drawn.warnings, Vec::<String>::new());
                assert!(!side_by_side || drawn.lines.len() > 2, "the line is not broken");
                for character in [old, new] {
                    let is_whole = |line: &Line| line.spans.iter().any(|span| span.text == character);
                    assert!(drawn.lines.iter().any(is_whole), "{character:?} is not marked by itself: {:?}", drawn.lines);
                }
            }
        }
    });
}

/// delta 0.25 gives the end of an emoji in a template string a colour of its own,
/// and then panics on a line that it has to break.
#[test]
fn a_comparison_is_drawn_without_syntax_colours_if_delta_crashes_over_them() {
    let side = |end: &str| Input::new(format!("const done = `✔\u{fe0f} built{TOO_LONG} {end}`;\n"));
    let opts = Options {
        side_by_side: true, width: 80, default_language: Some("js".into()), inherit_gitconfig: false, ..Options::default()
    };
    let read = |delta: &Delta, opts: &Options| compare(delta, &side("one"), &side("two"), opts, Mode::Read, &Cancel::default());
    let text = |lines: &[Line]| lines.iter().map(|line| line.plain_text() + "\n").collect::<String>();
    let colours = |lines: &[Line]| lines.iter().flat_map(|line| &line.spans).filter(|span| span.style.fg.is_some()).count();
    let plain = read(delta(), &Options { syntax_theme: Some("none".into()), ..opts.clone() }).unwrap();
    assert!(plain.lines.len() > 2, "the line is not broken: {}", text(&plain.lines));

    let drawn = read(delta(), &opts).unwrap();
    assert_eq!(text(&drawn.lines), text(&plain.lines));
    // A delta that no longer crashes keeps the colours, and has nothing to warn about.
    assert_eq!(drawn.warnings.is_empty(), colours(&drawn.lines) > colours(&plain.lines), "{:?}", drawn.warnings);

    // One that crashes for certain, and one that nothing helps.
    let dir = unique_test_dir("panics");
    std::fs::create_dir_all(&dir).unwrap();
    let d = Delta { path: dir.join("delta"), ..delta().clone() };
    let panics = "cat >/dev/null; echo 'delta panicked at paint.rs' >&2; exit 101";
    write_executable(&d.path, &format!("#!/bin/sh\ncase \"$*\" in *--syntax-theme=none*) exec delta \"$@\" ;; esac\n{panics}\n"));
    let drawn = read(&d, &opts).unwrap();
    assert_eq!(drawn.warnings, [WITHOUT_SYNTAX]);
    assert_eq!(drawn.lines, plain.lines);
    write_executable(&d.path, &format!("#!/bin/sh\n{panics}\n"));
    match read(&d, &opts) {
        Err(DeltaError::Refused { code: Some(101), message }) => assert_eq!(message, "delta panicked at paint.rs"),
        other => panic!("{other:?}"),
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// Render every mode in `all_modes()` once per test binary, shared by the
/// escape-coverage and visible-text tests under `cargo test` without changing
/// isolation under `cargo-nextest`.
fn rendered_all_modes() -> &'static [(&'static str, Vec<u8>)] {
    static RENDERED: OnceLock<Vec<(&'static str, Vec<u8>)>> = OnceLock::new();
    RENDERED.get_or_init(|| {
        let d = delta();
        let modes = all_modes();
        let (l, r) = buffers();
        let expected_diff_args = modes[0].1.git_diff_args();
        let expected_working_dir = modes[0].1.working_dir.clone();
        let patch = d.diff(&l, &r, &modes[0].1).expect("diff");
        let slots: Vec<OnceLock<(&'static str, Vec<u8>)>> =
            (0..modes.len()).map(|_| OnceLock::new()).collect();
        let indices: Vec<usize> = (0..modes.len()).collect();
        par_for_each(&indices, |&i| {
            let (name, ref opts) = modes[i];
            assert_eq!(opts.git_diff_args(), expected_diff_args, "mode {name:?} changed git_diff_args");
            assert_eq!(opts.working_dir, expected_working_dir, "mode {name:?} changed working_dir");
            let out = d.render_patch(&patch, opts).expect("render patch");
            let _ = slots[i].set((name, out));
        });
        slots.into_iter().map(|s| s.into_inner().unwrap()).collect()
    })
}

#[test]
fn parser_understands_every_escape_delta_emits() {
    let d = delta();
    for (name, out) in rendered_all_modes() {
        let (_, unknown) = ansi::parse_reporting_unknown(out);
        assert!(
            unknown.is_empty(),
            "mode {name:?} produced escapes the parser does not handle: {unknown:?}\n\
             (delta {} -- if this fires after an upgrade, the parser needs extending)",
            d.version_string,
        );
    }
}

#[test]
fn wrapping_reveals_both_comparison_operators_in_a_narrow_diff() {
    let prefix = "allow_dispatch = order.is_paid and address.is_verified and warehouse.has_stock and carrier.is_available and order.total_eur ";
    let left = Input::new(format!("{prefix}> 100\n"));
    let right = Input::new(format!("{prefix}>= 100\n"));
    let d = delta();
    let mut opts = Options {
        width: 60,
        side_by_side: true,
        inherit_gitconfig: false,
        // A highlighting cutoff must not hide the suffix either.
        extra_args: vec!["--max-syntax-highlighting-length=40".into()],
        ..Options::default()
    };
    let patch = d.diff(&left, &right, &opts).expect("diff");
    for wrap in [false, true] {
        opts.wrap = wrap;
        let out = d.render_patch(&patch, &opts).expect("render patch");
        let rows = ansi::parse(&out);
        for operator in ["> 100", ">= 100"] {
            assert_eq!(rows.iter().any(|row| row.plain_text().contains(operator)), wrap,
                "{operator} in the rendered side-by-side rows with wrap={wrap}");
        }
    }
}

#[test]
fn default_wrapping_renders_long_minified_lines_within_the_budget() {
    let payload = "abcde".repeat(46_200);
    let input = |value| Input::new(format!(
        "{{\"payload\":\"{payload}\",\"value\":{value}}}\n"
    ));
    let opts = Options {
        width: 60,
        side_by_side: true,
        inherit_gitconfig: false,
        default_language: Some("json".into()),
        ..Options::default()
    };
    let out = delta().render(&input(1), &input(2), &opts).expect("render within its normal budget");
    let rows: Vec<_> = ansi::parse(&out).iter().map(|row| row.plain_text())
        .filter(|text| text.contains("abcde")).collect();
    assert!(rows.iter().any(|text| text.contains('→')));
    assert_eq!(rows.len(), 1 + delgui_core::fit::MIN_WRAP_LINES as usize);
}

#[test]
fn listed_language_extensions_control_real_pasted_text_highlighting() {
    let d = delta();
    let known = d.languages().unwrap();
    for extension in ["rs", "py", "json", "txt", "md", "http", "ipynb"] {
        assert!(known.iter().any(|language| language == extension), "{extension} is missing");
    }
    for unknown in ["rust", "plain text", "xtt"] {
        assert!(!known.iter().any(|language| language == unknown));
    }
    assert!(known.iter().all(|language| {
        !language.contains('\u{1b}') && *language == language.to_lowercase()
    }));

    let base = Options {
        inherit_gitconfig: false,
        syntax_theme: Some("Monokai Extended".into()),
        ..Options::default()
    };
    let diff = |left: &str, right: &str| {
        d.diff(
            &Input::new(left),
            &Input::new(right),
            &base,
        )
        .expect("diff for language override")
    };
    let render = |patch: &[u8], language: &str| {
        d.render_patch(
            patch,
            &Options {
                default_language: Some(language.into()),
                ..base.clone()
            },
        )
        .expect("render with a language override")
    };
    let rust_patch = diff("fn main() { let x = 1; }\n", "fn main() { let x = 2; }\n");
    let rust_txt = render(&rust_patch, "txt");
    assert_ne!(render(&rust_patch, "rs"), rust_txt);
    assert_eq!(render(&rust_patch, "Rust"), rust_txt);
    let notebook_patch = diff("{\"answer\": 41}\n", "{\"answer\": 42}\n");
    assert_ne!(render(&notebook_patch, "ipynb"), render(&notebook_patch, "txt"));
}

#[test]
fn parsing_preserves_visible_text_exactly() {
    for (name, out) in rendered_all_modes() {
        let parsed: String = ansi::parse(out)
            .iter()
            .map(|line| line.plain_text())
            .collect::<Vec<_>>()
            .join("\n");
        let stripped = strip_ansi(&String::from_utf8_lossy(out));
        assert_eq!(
            parsed.trim_end(),
            stripped.trim_end(),
            "mode {name:?}: span text diverged from delta's visible output"
        );
    }
}

/// A GUI process has no COLORTERM, and without it delta drops to 256 colours.
/// `Options::apply_env` injects it; this proves the injection actually lands.
#[test]
fn twenty_four_bit_colour_survives_an_empty_environment() {
    let d = delta();
    let (l, r) = buffers();
    let out = d
        .render(
            &l,
            &r,
            &Options {
                inherit_gitconfig: false,
                default_language: Some("rs".into()),
                ..Options::default()
            },
        )
        .expect("render");
    let has_rgb = ansi::parse(&out)
        .iter()
        .flat_map(|line| line.spans.iter())
        .any(|s| {
            matches!(s.style.fg, Some(Color::Rgb(..))) || matches!(s.style.bg, Some(Color::Rgb(..)))
        });
    assert!(
        has_rgb,
        "expected 24-bit colour; delta fell back to the 256-colour palette"
    );
}

/// delta infers syntax from the right-hand path only, so a pasted panel needs
/// `--default-language` or it renders unhighlighted. Both panels are buffers
/// here, which is the worst case.
#[test]
fn default_language_restores_highlighting_for_pasted_panels() {
    let d = delta();
    let (l, r) = buffers();
    let base = Options {
        inherit_gitconfig: false,
        ..Options::default()
    };
    let patch = d.diff(&l, &r, &base).expect("diff");
    let count_colors = |lang: Option<&str>| {
        let opts = Options {
            default_language: lang.map(String::from),
            ..base.clone()
        };
        let out = d.render_patch(&patch, &opts).expect("render");
        let mut seen = std::collections::HashSet::new();
        for line in ansi::parse(&out) {
            for s in line.spans {
                if let Some(Color::Rgb(r, g, b)) = s.style.fg {
                    seen.insert((r, g, b));
                }
            }
        }
        seen.len()
    };
    let without = count_colors(None);
    let with = count_colors(Some("rs"));
    assert!(
        with > without,
        "--default-language=rs should add syntax colours ({with} vs {without})"
    );
}

/// `ESC[K` is how delta reaches the right edge with a diff background. Losing it
/// gives ragged backgrounds, the most visible way to render delta wrongly.
#[test]
fn end_of_line_background_fill_is_captured() {
    let d = delta();
    let (l, r) = buffers();
    let opts = Options {
        inherit_gitconfig: false,
        ..Options::default()
    };
    let out = d.render(&l, &r, &opts).expect("render");
    let filled = ansi::parse(&out)
        .iter()
        .filter(|l| l.fill_to_eol.is_some())
        .count();
    assert!(
        filled > 0,
        "expected some lines to carry an EL background fill"
    );
}

/// The app's default mode is side-by-side, where delta turns line numbers on for
/// itself and offers no flag to say no -- so the toolbar checkbox was dead there
/// until `to_args` learned to empty both column formats instead.
#[test]
fn line_numbers_can_be_switched_off_in_side_by_side() {
    let d = delta();
    let (l, r) = buffers();
    let base = Options {
        inherit_gitconfig: false,
        side_by_side: true,
        default_language: Some("rs".into()),
        ..Options::default()
    };
    let patch = d.diff(&l, &r, &base).expect("diff");
    // Counted as "a digit sits in the gutter before the code", which ignores the
    // hunk header -- that is a line number too, and it stays either way.
    let numbered = |on: bool| {
        let out = d
            .render_patch(
                &patch,
                &Options {
                    line_numbers: on,
                    ..base.clone()
                },
            )
            .expect("render");
        strip_ansi(&String::from_utf8_lossy(&out))
            .lines()
            .filter_map(|line| line.find("fn main").map(|at| line[..at].to_string()))
            .filter(|gutter| gutter.contains(|c: char| c.is_ascii_digit()))
            .count()
    };
    assert!(
        numbered(true) > 0,
        "side-by-side with line numbers should show some"
    );
    assert_eq!(
        numbered(false),
        0,
        "unticking line numbers left them on screen"
    );
}

/// delta decides its plus and minus backgrounds from a terminal query that a GUI
/// cannot answer, so the app states the mode outright. If this stopped working
/// the diff would silently keep dark backgrounds under a light window.
#[test]
fn appearance_picks_delta_s_colour_scheme() {
    let d = delta();
    let (l, r) = buffers();
    let base = Options {
        inherit_gitconfig: false,
        default_language: Some("rs".into()),
        ..Options::default()
    };
    let patch = d.diff(&l, &r, &base).expect("diff");
    let backgrounds = |mode| {
        let out = d
            .render_patch(
                &patch,
                &Options {
                    appearance: Some(mode),
                    ..base.clone()
                },
            )
            .expect("render");
        ansi::parse(&out)
            .iter()
            .filter_map(|line| line.fill_to_eol)
            .collect::<Vec<_>>()
    };
    let dark = backgrounds(Appearance::Dark);
    let light = backgrounds(Appearance::Light);
    assert!(
        !dark.is_empty() && !light.is_empty(),
        "expected filled lines in both modes"
    );
    assert_ne!(
        dark, light,
        "--dark and --light produced the same diff backgrounds"
    );
    // The documented defaults, so a delta change here is visible rather than
    // merely different.
    assert!(
        dark.contains(&Color::Rgb(0x00, 0x28, 0x00)),
        "dark plus background: {dark:?}"
    );
    assert!(
        light.contains(&Color::Rgb(0xd0, 0xff, 0xd0)),
        "light plus background: {light:?}"
    );
}

/// A rejected flag exits 2 with empty stdout, which is byte-for-byte what two
/// identical inputs produce. Reading the status is the only way the GUI can tell
/// "nothing changed" from "delta refused".
#[test]
fn a_rejected_invocation_is_an_error_not_an_empty_diff() {
    let d = delta();
    let (l, r) = buffers();
    let opts = Options {
        inherit_gitconfig: false,
        extra_args: vec!["--not-a-delta-flag".into()],
        ..Options::default()
    };
    match d.render(&l, &r, &opts) {
        Err(DeltaError::Refused { code, message }) => {
            assert_eq!(code, Some(2));
            assert!(!message.is_empty(), "delta's complaint was dropped");
            assert!(
                !message.contains('\u{1b}'),
                "escape codes reached the message: {message:?}"
            );
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
}

/// A child may write a plausible prefix before discovering a fatal error. The
/// status remains authoritative: partial ANSI must never be presented as a
/// successful diff.
#[test]
fn partial_stdout_does_not_hide_a_delta_failure() {
    let dir = unique_test_dir("partial-output");
    std::fs::create_dir_all(&dir).unwrap();
    let fake_delta = dir.join("delta");
    write_executable(
        &fake_delta,
        "#!/bin/sh\nprintf 'partial rendered output\\n'\nprintf 'synthetic failure\\n' >&2\nexit 2\n",
    );
    let d = Delta {
        path: fake_delta,
        version: (0, 19, 2),
        version_string: "delta 0.19.2".into(),
    };
    let opts = Options {
        inherit_gitconfig: false,
        ..Options::default()
    };

    match d.render_patch(b"synthetic patch", &opts) {
        Err(DeltaError::Refused { code, message }) => {
            assert_eq!(code, Some(2));
            assert_eq!(message, "synthetic failure");
        }
        other => panic!("expected a refusal despite partial stdout, got {other:?}"),
    }
    std::fs::remove_dir_all(dir).ok();
}

/// Git exits 1 for two texts that differ, and also when it cannot get at one of
/// them. Then there is no patch, and that must not look like two equal texts.
#[test]
fn a_git_that_cannot_read_its_inputs_is_an_error_and_not_an_empty_diff() {
    const CHILD: &str = "DELGUI_TEST_UNREADABLE_INPUT";
    if std::env::var_os(CHILD).is_some() {
        let (left, right) = buffers();
        let answer = delta().diff(&left, &right, &Options::default());
        assert!(matches!(&answer, Err(DeltaError::GitRefused { code: Some(1 | 128), message })
            if message.contains("Could not access")), "{answer:?}");
        return;
    }
    for status in [1, 128] {
        let script = format!("for input; do :; done\necho \"error: Could not access '$input'\" >&2\nexit {status}\n");
        run_alone_with_git("a_git_that_cannot_read_its_inputs_is_an_error_and_not_an_empty_diff", CHILD, &script);
    }
}

/// The output of a child that left part of its input unread looks complete. It
/// says nothing about the rest of the panels.
#[test]
fn a_program_that_stops_reading_is_an_error_and_not_a_short_diff() {
    const CHILD: &str = "DELGUI_TEST_STOPS_READING";
    if std::env::var_os(CHILD).is_some() {
        let side = |letter: &str| Input::new(letter.repeat(1_000_000));
        let answer = delta().diff(&side("a"), &side("b"), &Options::default());
        assert!(matches!(answer, Err(DeltaError::Io(_))), "{answer:?}");
        return;
    }
    run_alone_with_git("a_program_that_stops_reading_is_an_error_and_not_a_short_diff", CHILD,
        "printf -- '--- a\\n+++ b\\n@@ -1 +1 @@\\n-a\\n+b\\n'\nexit 1\n");

    let dir = unique_test_dir("stops-reading");
    std::fs::create_dir_all(&dir).unwrap();
    let short = dir.join("delta");
    write_executable(&short, "#!/bin/sh\necho 'only the start'\n");
    let d = Delta { path: short, version: (0, 19, 2), version_string: "delta test".into() };
    let answer = d.render_patch(&vec![b'x'; 1_000_000], &Options::default());
    assert!(matches!(answer, Err(DeltaError::Io(_))), "{answer:?}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_nonempty_patch_cannot_become_equal_when_delta_omits_rows_or_markers() {
    let dir = unique_test_dir("missing-render");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("delta");
    let d = Delta { path, version: (0, 19, 2), version_string: "delta test".into() };
    let (left, right) = (Input::new("a\n"), Input::new("b\n"));
    let opts = Options { hunk_headers: false, ..Options::default() };
    for (output, drawn, expected) in [
        ("", "", HunkUnavailable::NoRows),
        ("unmarked text", "unmarked text", HunkUnavailable::Unmapped),
        // The mark of the difference, without a row that belongs to it.
        ("a header\\n␟", "a header", HunkUnavailable::Unmapped),
    ] {
        write_executable(&d.path, &format!("#!/bin/sh\ncat >/dev/null\nprintf '{output}'\n"));
        let result = compare(&d, &left, &right, &opts, Mode::Merge, &Cancel::default()).unwrap();
        assert!(!result.is_equal());
        assert_eq!(result.hunks, Err(expected));
        assert_eq!(result.lines.iter().map(ansi::Line::plain_text).collect::<String>(), drawn);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn catalogs_distinguish_failure_from_empty_and_can_be_retried() {
    let dir = unique_test_dir("catalogs");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("delta");
    let d = Delta { path, version: (0, 19, 2), version_string: "delta test".into() };
    write_executable(&d.path, "#!/bin/sh\necho 'unavailable' >&2\nexit 2\n");
    assert!(matches!(d.languages(), Err(DeltaError::Refused { code: Some(2), .. })));
    assert!(matches!(d.syntax_themes(), Err(DeltaError::Refused { code: Some(2), .. })));

    write_executable(&d.path, "#!/bin/sh\necho 'malformed'\n");
    assert!(d.languages().is_err() && d.syntax_themes().is_err());
    write_executable(&d.path, "#!/bin/sh\nexit 0\n");
    assert!(d.languages().unwrap().is_empty());
    assert!(d.syntax_themes().unwrap().is_empty());

    write_executable(&d.path, "#!/bin/sh\nexec delta \"$@\"\n");
    assert!(d.languages().unwrap().iter().any(|ext| ext == "rs"));
    assert!(!d.syntax_themes().unwrap().is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn git_configuration_can_be_retried_after_a_read_failure() {
    const CHILD: &str = "DELGUI_TEST_CONFIG_RETRY";
    if let Ok(case) = std::env::var(CHILD) {
        let config = delgui_core::config::discover(None);
        match case.as_str() {
            "empty" => assert!(config.unwrap().is_empty()),
            "broken" => assert!(matches!(config, Err(DeltaError::GitRefused { .. }))),
            "recovered" => assert_eq!(config.unwrap().active, ["review"]),
            _ => panic!("unexpected case"),
        }
        return;
    }

    let dir = unique_test_dir("config-retry");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(".gitconfig");
    for (case, text) in [
        ("empty", ""),
        ("broken", "[invalid section\n"),
        ("recovered", "[delta]\nfeatures = review\n"),
    ] {
        std::fs::write(&path, text).unwrap();
        let status = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "git_configuration_can_be_retried_after_a_read_failure"])
            .current_dir(&dir)
            .env(CHILD, case)
            .env("HOME", &dir)
            .env("XDG_CONFIG_HOME", &dir)
            .env_remove("DELTA_FEATURES")
            // Git writes its trace where it complains, but a trace is no complaint.
            .env("GIT_TRACE", "1")
            .status()
            .unwrap();
        assert!(status.success(), "{case}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// Git reads more files than delta does. A preset that only Git finds could be
/// ticked and would change nothing.
#[test]
fn the_listed_presets_are_those_that_delta_reads() {
    const CHILD: &str = "DELGUI_TEST_PRESET";
    if let Ok(expected) = std::env::var(CHILD) {
        let config = delgui_core::config::discover(None).unwrap();
        let listed = config.selectable_features().contains(&"my.preset".to_owned());
        assert_eq!(listed, expected == "listed");
        let (left, right) = buffers();
        let draw = |features: Vec<String>| {
            delta().render(&left, &right, &Options { features, ..Options::default() }).unwrap()
        };
        assert_eq!(draw(vec!["my.preset".into()]) != draw(Vec::new()), listed, "delta disagrees");
        return;
    }

    let dir = unique_test_dir("presets");
    for (file, variable, expected) in [
        ("home/.gitconfig", None, "listed"),
        ("home/.config/git/config", None, "listed"),
        ("repo/.git/config", None, "listed"),
        ("other", Some("GIT_CONFIG_GLOBAL"), "not listed"),
        ("other", Some("GIT_CONFIG_SYSTEM"), "not listed"),
        ("other", Some("GIT_CONFIG"), "not listed"),
        ("elsewhere/.git/config", Some("GIT_DIR"), "not listed"),
    ] {
        for repository in ["repo", "elsewhere"] {
            init_repository(&dir.join(repository));
        }
        std::fs::create_dir_all(dir.join("home/.config/git")).unwrap();
        // Git needs what `init` wrote there, so this goes after it.
        let mut config = std::fs::OpenOptions::new().append(true).create(true).open(dir.join(file)).unwrap();
        config.write_all(b"[delta \"my.preset\"]\nside-by-side = true\n").unwrap();
        run_alone("the_listed_presets_are_those_that_delta_reads", CHILD, |test| {
            test.current_dir(dir.join("repo")).env(CHILD, expected).env("HOME", dir.join("home"));
            for name in ["XDG_CONFIG_HOME", "GIT_CONFIG_GLOBAL", "DELTA_FEATURES"] {
                test.env_remove(name);
            }
            if let Some(variable) = variable {
                let file = dir.join(file);
                test.env(variable, if variable == "GIT_DIR" { file.parent().unwrap() } else { &file });
            }
        });
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

/// Two panels belong to no repository. A file in the folder delgui was started
/// in, or one for all repositories, must neither turn them into "Binary files
/// differ" nor stop delgui from starting.
#[test]
fn no_repository_or_attributes_file_changes_or_stops_a_comparison() {
    const CHILD: &str = "DELGUI_TEST_LAUNCH_FOLDER";
    if std::env::var_os(CHILD).is_some() {
        delgui_core::delta::require_git().expect("delgui starts in this folder");
        for inherit_gitconfig in [false, true] {
            for nul in ["", "\0"] {
                let side = |mark: &str| {
                    let line = |i| if [2, 17].contains(&i) { format!("{mark}{nul}\n") } else { format!("line {i}\n") };
                    Input::new((0..20).map(line).collect::<String>())
                };
                let opts = Options { inherit_gitconfig, ..Options::default() };
                let changed = |mode| {
                    let diff = compare(delta(), &side("old"), &side("new"), &opts, mode, &Cancel::default())
                        .expect("a comparison");
                    diff.hunks.expect("differences to step through and take").into_iter()
                        .map(|(hunk, _)| (hunk.old, hunk.new)).collect::<Vec<_>>()
                };
                assert_eq!(changed(Mode::Read), [(0..6, 0..6), (14..20, 14..20)], "{inherit_gitconfig} {nul:?}");
                assert_eq!(changed(Mode::Merge), [(2..3, 2..3), (17..18, 17..18)], "{inherit_gitconfig} {nul:?}");
            }
        }
        return;
    }

    let cases = [
        ("repo/.gitattributes", "* binary\n"),
        ("repo/.gitattributes", "* -diff\n"),
        ("repo/.git/config", "[broken\n"),
        ("repo/.git/config", "[diff]\norderFile = not-there\n"),
        ("repo/.git/config", "[diff]\ninterHunkContext = 20\n"),
        ("repo/.git", "gitdir: /not/there/.git/worktrees/repo\n"),
        ("home/.config/git/attributes", "* binary\n"),
        ("home/.gitconfig", "[diff]\norderFile = not-there\n"),
    ];
    par_for_each(&cases.into_iter().enumerate().collect::<Vec<_>>(), |&(i, (file, text))| {
        let dir = unique_test_dir(&format!("launch-folder-{i}"));
        std::fs::create_dir_all(dir.join("home/.config/git")).unwrap();
        std::fs::create_dir_all(dir.join("repo")).unwrap();
        if file != "repo/.git" {
            init_repository(&dir.join("repo"));
        }
        std::fs::write(dir.join(file), text).unwrap();
        // `git difftool` starts delgui with these two, and they name the repository
        // wherever Git runs.
        for from_git in [false, true] {
            eprintln!("{file} with {text:?}, started by Git: {from_git}");
            run_alone("no_repository_or_attributes_file_changes_or_stops_a_comparison", CHILD, |test| {
                test.current_dir(dir.join("repo")).env("HOME", dir.join("home"));
                for name in ["XDG_CONFIG_HOME", "GIT_CONFIG_GLOBAL"] {
                    test.env_remove(name);
                }
                if from_git {
                    test.env("GIT_DIR", dir.join("repo/.git")).env("GIT_WORK_TREE", ".");
                }
            });
        }
        std::fs::remove_dir_all(&dir).unwrap();
    });
}

/// An app started from the Dock gets a `PATH` without Homebrew's or Cargo's
/// folder. Each step has to find its program all the same: the check at start-up,
/// the presets, the diff and the rendering.
#[test]
fn every_step_finds_tools_that_are_installed_but_not_on_path() {
    const CHILD: &str = "DELGUI_TEST_SHORT_PATH";
    if std::env::var_os(CHILD).is_some() {
        delgui_core::delta::require_git().unwrap();
        assert_eq!(delgui_core::config::discover(None).unwrap().active, ["review"]);
        let (left, right) = buffers();
        assert!(!delta().render(&left, &right, &Options::default()).unwrap().is_empty());
        return;
    }

    let dir = unique_test_dir("short-path");
    let on_path = |name: &str| {
        let folders = std::env::var_os("PATH").unwrap();
        std::env::split_paths(&folders).map(|folder| folder.join(name)).find(|program| program.is_file()).unwrap()
    };
    for (folder, program) in [(".local/bin", "git"), (".cargo/bin", "delta")] {
        std::fs::create_dir_all(dir.join(folder)).unwrap();
        std::os::unix::fs::symlink(on_path(program), dir.join(folder).join(program)).unwrap();
    }
    std::fs::write(dir.join(".gitconfig"), "[delta]\nfeatures = review\n").unwrap();
    run_alone("every_step_finds_tools_that_are_installed_but_not_on_path", CHILD, |test| {
        test.env("HOME", &dir).env("PATH", dir.join("nothing")).current_dir(&dir);
        test.env_remove("DELTA_FEATURES").env_remove("XDG_CONFIG_HOME");
    });
    std::fs::remove_dir_all(dir).unwrap();
}

/// The GUI owns the Git invocation. Neither the legacy external-diff variable
/// nor Git's environment-only config layer may replace it with a helper, even
/// when normal gitconfig inheritance is enabled.
#[test]
fn hostile_external_diff_environment_is_ignored() {
    const CHILD: &str = "DELGUI_EXTERNAL_DIFF_CHILD";
    const SENTINEL: &str = "DELGUI_EXTERNAL_DIFF_SENTINEL";
    if std::env::var_os(CHILD).is_some() {
        let sentinel = std::path::PathBuf::from(std::env::var_os(SENTINEL).unwrap());
        let d = delta();
        for inherit_gitconfig in [false, true] {
            let (left, right) = buffers();
            d.render(
                &left,
                &right,
                &Options {
                    inherit_gitconfig,
                    default_language: Some("rs".into()),
                    ..Options::default()
                },
            )
            .expect("owned diff should ignore external helpers");
            assert!(
                !sentinel.exists(),
                "an external diff helper ran with inherit_gitconfig={inherit_gitconfig}"
            );
        }
        return;
    }

    let dir = unique_test_dir("external-diff");
    std::fs::create_dir_all(&dir).unwrap();
    let helper = dir.join("hostile-diff");
    let sentinel = dir.join("helper-ran");
    write_executable(
        &helper,
        "#!/bin/sh\nprintf invoked > \"$DELGUI_EXTERNAL_DIFF_SENTINEL\"\nprintf 'not a unified diff\\n'\n",
    );

    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "hostile_external_diff_environment_is_ignored"])
        .env(CHILD, "1")
        .env(SENTINEL, &sentinel)
        .env("GIT_EXTERNAL_DIFF", &helper)
        .env("GIT_CONFIG_COUNT", "1")
        .env("GIT_CONFIG_KEY_0", "diff.external")
        .env("GIT_CONFIG_VALUE_0", &helper)
        .status()
        .expect("spawn isolated test process");
    assert!(status.success(), "isolated helper-injection check failed");
    assert!(!sentinel.exists(), "external helper left its sentinel");
    std::fs::remove_dir_all(dir).ok();
}

/// Check the actual patch, not just the presence of `--unified=0`. Git honours
/// `GIT_DIFF_OPTS` even with an explicit context and can join changes via config.
#[test]
fn tight_context_keeps_changes_separate_under_inherited_git_settings() {
    const CHILD: &str = "DELGUI_TEST_TIGHT_CONTEXT";
    if std::env::var_os(CHILD).is_some() {
        let left = Input::new("a\n1\n2\n3\nb\n");
        let right = Input::new("c\n1\n2\n3\nd\n");
        for pin_hunk_structure in [false, true] {
            let opts = Options { context: 0, pin_hunk_structure, ..Options::default() };
            let patch = delta().diff(&left, &right, &opts).unwrap();
            let hunks = delgui_core::merge::parse(&patch);
            assert_eq!(hunks.len(), 2, "{hunks:?}");
            assert_eq!(hunks[0].old, 0..1);
            assert_eq!(hunks[1].old, 4..5);
        }
        return;
    }

    let dir = unique_test_dir("tight-context");
    std::fs::create_dir_all(&dir).unwrap();
    let config = dir.join(".gitconfig");
    std::fs::write(&config, "[diff]\ninterHunkContext = 5\n").unwrap();
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "tight_context_keeps_changes_separate_under_inherited_git_settings"])
        .current_dir(&dir)
        .env(CHILD, "1")
        .env("GIT_CONFIG_GLOBAL", config)
        .env("GIT_DIFF_OPTS", "-u8")
        .status()
        .unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    assert!(status.success());
}

/// Resolve the environment at discovery. Unticking the feature afterwards must
/// override it, including when the selected list is empty.
#[test]
fn feature_environment_is_applied_once() {
    const CHILD: &str = "DELGUI_TEST_FEATURE_ENVIRONMENT";
    if std::env::var_os(CHILD).is_some() {
        let config = delgui_core::config::discover(None).unwrap();
        if std::env::var("DELTA_FEATURES").unwrap().starts_with('+') {
            assert_eq!(config.active, ["line-numbers", "side-by-side"]);
        } else {
            assert_eq!(config.active, ["side-by-side"]);
        }
        let (left, right) = buffers();
        let opts = Options { line_numbers: false, ..Options::default() };
        let patch = delta().diff(&left, &right, &opts).unwrap();
        let draw = |features: &[&str]| delta().render_patch(
            &patch,
            &Options {
                features: features.iter().map(|name| name.to_string()).collect(),
                ..opts.clone()
            },
        ).unwrap();
        let plain = delta().render_patch(
            &patch,
            &Options { inherit_gitconfig: false, ..opts.clone() },
        ).unwrap();
        assert!(draw(&[]) == plain, "unticked presets still active");
        assert!(draw(&["side-by-side"]) != plain, "selected preset missing");
        return;
    }

    let dir = unique_test_dir("feature-environment");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(".gitconfig"), "[delta]\nfeatures = line-numbers\n").unwrap();
    for features in ["side-by-side", "+side-by-side"] {
        let status = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "feature_environment_is_applied_once"])
            .current_dir(&dir)
            .env(CHILD, "1")
            .env("HOME", &dir)
            .env("XDG_CONFIG_HOME", &dir)
            .env("GIT_CONFIG_COUNT", "1")
            .env("GIT_CONFIG_KEY_0", "delta.features")
            .env("GIT_CONFIG_VALUE_0", "hidden")
            .env("DELTA_FEATURES", features)
            .env_remove("BAT_THEME")
            .status()
            .unwrap();
        assert!(status.success(), "DELTA_FEATURES={features}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// An editor beside the diff has to give a tab the columns delta gives it. Which
/// number that is depends on the user's own configuration, so the answer is
/// compared with what delta writes for the same options.
#[test]
fn the_tab_width_is_the_one_delta_draws_with() {
    const CHILD: &str = "DELGUI_TEST_TAB_WIDTH";
    if let Ok(expected) = std::env::var(CHILD) {
        let config = delgui_core::config::discover(None).unwrap();
        let (features, expected) = expected.split_once(':').unwrap();
        let expected = expected.parse::<usize>().unwrap();
        let options = Options {
            features: features.split_whitespace().map(str::to_owned).collect(),
            line_numbers: false,
            ..Options::default()
        };
        for (options, expected) in [
            (options.clone(), expected),
            (Options { inherit_gitconfig: false, ..options }, delgui_core::delta::DEFAULT_TAB_WIDTH),
        ] {
            let options = Options { inherited: config.inherited_by(&options), ..options };
            assert_eq!(options.tab_width(), expected, "{:?}", config.settings);
            // One tab at the start of a line and one after a letter: delta gives
            // both the same width, wherever they stand.
            let (left, right) = (Input::new("old\n"), Input::new("\ta\tb\n"));
            let out = delta().render(&left, &right, &options).unwrap();
            let lines = ansi::parse(&out);
            let text = lines.iter().map(ansi::Line::plain_text).find(|line| line.contains('b')).unwrap();
            // A tab that delta leaves in the text counts as one column.
            let text = text.replace('\t', " ");
            let (a, b) = (text.find('a').unwrap(), text.find('b').unwrap());
            assert_eq!(b - a - 1, expected, "{text:?}");
        }
        return;
    }

    let dir = unique_test_dir("tab-width");
    std::fs::create_dir_all(&dir).unwrap();
    for (text, features, expected) in [
        ("", "", 8),
        ("[delta]\ntabs = 4\n", "", 4),
        ("[delta]\ntabs = 0\n", "", 1),
        ("[delta \"narrow\"]\ntabs = 2\n", "", 8),
        ("[delta \"narrow\"]\ntabs = 2\n", "narrow", 2),
        ("[delta]\ntabs = 4\n[delta \"narrow\"]\ntabs = 2\n", "narrow", 4),
        ("[delta \"narrow\"]\ntabs = 2\n[delta \"wide\"]\ntabs = 6\n", "narrow wide", 6),
    ] {
        std::fs::write(dir.join(".gitconfig"), text).unwrap();
        let status = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "the_tab_width_is_the_one_delta_draws_with"])
            .current_dir(&dir)
            .env(CHILD, format!("{features}:{expected}"))
            .env("HOME", &dir)
            .env("XDG_CONFIG_HOME", &dir)
            .env_remove("GIT_CONFIG_GLOBAL")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("DELTA_FEATURES")
            .status()
            .unwrap();
        assert!(status.success(), "{text:?} with {features:?}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// A removed, an added and an unchanged line, as a frontend that inherits this
/// process's gitconfig gets them.
fn three_rows(opts: Options) -> Vec<Line> {
    let mut opts = Options { context: 1, hunk_headers: false, ..opts };
    opts.inherited = delgui_core::config::discover(None).unwrap().inherited_by(&opts);
    let input = |text: &str| Input::new(text);
    let diff = compare(delta(), &input("old\nsame\n"), &input("new\nsame\n"), &opts, Mode::Read, &Cancel::default()).unwrap();
    assert_eq!(diff.hunks.as_ref().unwrap()[0].1, 0..diff.lines.len());
    diff.lines.to_vec()
}

fn texts(rows: &[Line]) -> Vec<String> {
    rows.iter().map(Line::plain_text).collect()
}

/// The colour of the first line number in a row.
fn number_colour(row: &Line) -> Option<Color> {
    row.spans.iter().find(|span| span.text.contains(|c: char| c.is_ascii_digit())).expect("a line number").style.fg
}

/// With numbers off in one column nothing but the background is left to tell an
/// added line from a removed one, and not everyone can see that.
#[test]
fn one_column_without_line_numbers_keeps_the_signs() {
    let bare = Options { inherit_gitconfig: false, line_numbers: false, ..Options::default() };
    assert_eq!(texts(&three_rows(bare.clone())), ["-old", "+new", " same"]);
    // Side by side the halves say it.
    let halves = texts(&three_rows(Options { side_by_side: true, ..bare }));
    assert!(halves.iter().all(|row| !row.contains(['-', '+'])), "{halves:?}");
}

/// delta's `⋮` is missing from most fixed-width fonts, Hack among them.
#[test]
fn the_number_columns_are_separated_by_a_line_that_fonts_have() {
    let rows = texts(&three_rows(Options { inherit_gitconfig: false, ..Options::default() }));
    assert_eq!(rows, ["  1 ┊    │old", "    ┊  1 │new", "  2 ┊  2 │same"].map(String::from));
}

/// An argument beats gitconfig, so each of these is only given where neither
/// `[delta]` nor a preset in effect has a value for it.
#[test]
fn what_the_user_configured_is_not_overridden() {
    if !under_gitconfig("what_the_user_configured_is_not_overridden", concat!(
        "[delta]\n\tkeep-plus-minus-markers = false\n\tline-numbers-left-format = \"{nm:>3}|\"\n",
        // Named after a flag, so delta applies it together with that flag.
        "[delta \"line-numbers\"]\n\tline-numbers-minus-style = \"#010203\"\n",
        "[delta \"mine\"]\n\tline-numbers-plus-style = \"#040506\"\n",
    ), &[]) {
        return;
    }
    let rows = three_rows(Options::default());
    assert!(texts(&rows)[0].starts_with("  1|"), "{:?}", texts(&rows));
    let colours = |rows: &[Line]| rows.iter().map(number_colour).collect::<Vec<_>>();
    let (red, grey) = (Some(Color::Rgb(1, 2, 3)), Some(Color::Indexed(8)));
    assert_eq!(colours(&rows), [red, Some(Color::Indexed(2)), grey]);
    let rows = three_rows(Options { features: vec!["mine".into()], ..Options::default() });
    assert_eq!(colours(&rows), [red, Some(Color::Rgb(4, 5, 6)), grey]);

    let bare = Options { line_numbers: false, ..Options::default() };
    assert_eq!(texts(&three_rows(bare.clone())), ["old", "new", "same"]);
    // Without its sign an added blank line is a background and nothing else,
    // and it must not be taken for the space between two hunks.
    let opts = Options { inherited: [("keep-plus-minus-markers".into(), "false".into())].into(), ..bare };
    let input = |text: &str| Input::new(text);
    let diff = compare(delta(), &input(""), &input("\n"), &opts, Mode::Merge, &Cancel::default()).unwrap();
    assert!(diff.lines[0].spans.is_empty() && diff.lines[0].fill_to_eol.is_some());
    assert_eq!(diff.hunks.unwrap()[0].1, 0..1);
}

/// What a theme that does not fit the window is replaced with. An unknown name
/// is no way to get there: delta answers it with the same theme on either ground.
#[test]
fn the_default_theme_is_the_one_delta_picks_for_the_background() {
    let (left, right) = buffers();
    let draw = |appearance, theme: Option<&str>| delta().render(&left, &right, &Options {
        inherit_gitconfig: false,
        default_language: Some("rs".into()),
        appearance: Some(appearance),
        syntax_theme: theme.map(String::from),
        ..Options::default()
    }).unwrap();
    for appearance in [Appearance::Dark, Appearance::Light] {
        assert!(draw(appearance, None) == draw(appearance, Some(appearance.default_syntax_theme())), "{appearance:?}");
    }
    // Which one that is depends on the version, and for 0.18 on a Mac on the system's own appearance.
    let suits = |appearance| draw(appearance, Some("no-such-theme")) == draw(appearance, None);
    assert!(!suits(Appearance::Dark) || !suits(Appearance::Light));
}

#[test]
fn bat_theme_is_part_of_what_the_gitconfig_switch_turns_off() {
    if !under_gitconfig("bat_theme_is_part_of_what_the_gitconfig_switch_turns_off", "", &[("BAT_THEME", "GitHub")]) {
        return;
    }
    let config = delgui_core::config::discover(None).unwrap();
    assert_eq!(config.bat_theme.as_deref(), Some("GitHub"));
    assert!(config.is_empty(), "a variable is not a gitconfig");
    let (left, right) = buffers();
    let draw = |inherit_gitconfig, theme: Option<&str>| delta().render(&left, &right, &Options {
        inherit_gitconfig,
        default_language: Some("rs".into()),
        syntax_theme: theme.map(String::from),
        ..Options::default()
    }).unwrap();
    assert!(draw(true, None) == draw(true, Some("GitHub")), "delta no longer reads BAT_THEME");
    assert!(draw(false, None) == draw(false, Some("Monokai Extended")), "BAT_THEME reached delta");
}

/// Identical inputs are delta's way of saying "no difference": empty stdout and
/// exit 0. The GUI has to tell that apart from a failure, so it is pinned here.
#[test]
fn identical_inputs_render_nothing_and_succeed() {
    let d = delta();
    let same = || Input::new(LEFT);
    let opts = Options {
        inherit_gitconfig: false,
        ..Options::default()
    };
    assert!(
        d.render(&same(), &same(), &opts)
            .expect("render")
            .is_empty()
    );
}

/// Buffers reach delta as `/dev/fd/N`, and the read ends used to be leaked so
/// they would survive into the child. They only need to stay open until the
/// child exits, then be dropped. The leak cost two
/// descriptors per render and the GUI renders per keystroke, so a session ran
/// out of descriptors -- measurably, after about 123 of them -- and then stayed
/// broken. This is the guard.
#[test]
fn rendering_repeatedly_does_not_leak_descriptors() {
    if run_descriptor_check_in_subprocess("rendering_repeatedly_does_not_leak_descriptors") {
        return;
    }
    let d = delta();
    let opts = Options {
        inherit_gitconfig: false,
        ..Options::default()
    };
    let render_once = || {
        let (l, r) = buffers();
        d.render(&l, &r, &opts).expect("render");
    };
    // Warm up first: the first calls settle whatever the runtime opens lazily.
    par_for_each(&[(); 8], |_| render_once());
    let before = open_descriptors();
    // Run the 60 renders concurrently across workers, then count once every
    // worker has joined: descriptors belong to the process, so any leaked pipe
    // stays open in `/dev/fd` after the scope exits.
    par_for_each(&[(); 60], |_| render_once());
    let after = open_descriptors();
    assert!(
        after <= before + 4,
        "60 renders went from {before} open descriptors to {after}; the pipes are leaking again"
    );
}

/// `/dev/fd/N` is resolved *by name*, late, by delta and by the `git diff` it
/// shells out to. Closing the descriptor as soon as `spawn` returns therefore
/// frees the number while a child is still going to look it up -- and a second
/// render on another thread gets handed that number, so the first one fails with
/// "could not access /dev/fd/3". Measured, not theorised: the suite failed only
/// when run in parallel.
#[test]
fn concurrent_renders_do_not_race_over_dev_fd_numbers() {
    let d = delta();
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let d = &d;
                scope.spawn(move || {
                    for _ in 0..8 {
                        let (l, r) = buffers();
                        let opts = Options {
                            inherit_gitconfig: false,
                            ..Options::default()
                        };
                        d.render(&l, &r, &opts).expect("concurrent render");
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().expect("worker");
        }
    });
}

/// A render whose panels have changed is abandoned rather than waited out: the
/// GUI raises the `Cancel` and starts the render it actually wants. Against the
/// real pipeline, a dense pair that takes delta most of a second has to come
/// back `Cancelled` within a poll or two of being asked, whichever of its two
/// steps was running, and leave no descriptor behind -- the pumps feeding
/// `git diff` included, which are mid-write when that child is killed.
#[test]
fn a_cancelled_render_stops_promptly_and_leaks_nothing() {
    if run_descriptor_check_in_subprocess("a_cancelled_render_stops_promptly_and_leaks_nothing") {
        return;
    }
    use std::time::{Duration, Instant};
    let d = delta();
    let opts = Options {
        inherit_gitconfig: false,
        side_by_side: true,
        ..Options::default()
    };
    // Two thirds of half a megabyte of lines changed: most of a second of
    // delta on an Apple M4, against the 100 ms before it is cancelled.
    let left: String = (0..12_000)
        .map(|i| format!("    let value_{i} = render({i}, \"panel\");\n"))
        .collect();
    let right: String = left
        .lines()
        .enumerate()
        .map(|(i, l)| match i % 3 {
            0 => format!("{l}\n"),
            _ => format!("{}\n", l.replacen("let ", "let mut ", 1)),
        })
        .collect();
    let cancel_after = |wait: Duration| {
        let cancel = Cancel::default();
        let raise = cancel.clone();
        let canceller = std::thread::spawn(move || {
            std::thread::sleep(wait);
            raise.cancel();
        });
        let started = Instant::now();
        let (l, r) = (
            Input::new(left.clone()),
            Input::new(right.clone()),
        );
        let result = d
            .diff_cancellable(&l, &r, &opts, &cancel)
            .and_then(|patch| d.render_patch_cancellable(&patch, &opts, &cancel));
        canceller.join().unwrap();
        assert!(
            matches!(result, Err(DeltaError::Cancelled)),
            "a render cancelled after {wait:?} was not reported as cancelled: {:?}",
            result.map(|out| out.len())
        );
        // Noticed within one 10 ms poll; the rest is slack for a loaded
        // machine, and still well short of letting delta finish.
        assert!(
            started.elapsed() < wait + Duration::from_millis(500),
            "cancelled after {wait:?}, returned after {:?}",
            started.elapsed()
        );
    };
    // Early, which usually lands in the diff step with its pumps still
    // writing, and later, which lands in delta.
    cancel_after(Duration::from_millis(5));
    cancel_after(Duration::from_millis(100));
    let before = open_descriptors();
    for _ in 0..4 {
        cancel_after(Duration::from_millis(5));
        cancel_after(Duration::from_millis(100));
    }
    let after = open_descriptors();
    assert!(
        after <= before + 4,
        "8 cancelled renders went from {before} open descriptors to {after}"
    );
}

/// Descriptor counts belong to the whole process. Other fidelity tests open
/// pipes concurrently, so run each resource check alone without serialising
/// the suite or weakening its leak assertion. Returns true in the parent.
fn run_descriptor_check_in_subprocess(test: &str) -> bool {
    const CHILD: &str = "DELGUI_DESCRIPTOR_CHECK_CHILD";
    // `cargo-nextest` in process-per-test mode already isolates each test in
    // its own process, so no sibling test is opening `/dev/fd` pipes.
    let under_nextest =
        std::env::var_os("NEXTEST").as_deref() == Some(std::ffi::OsStr::new("1"))
            && std::env::var_os("NEXTEST_EXECUTION_MODE").as_deref()
                == Some(std::ffi::OsStr::new("process-per-test"));
    if under_nextest
        || std::env::var_os(CHILD).as_deref() == Some(std::ffi::OsStr::new(test))
    {
        return false;
    }
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--test-threads=1"])
        .env(CHILD, test)
        .status()
        .expect("spawn isolated descriptor check");
    assert!(status.success(), "isolated descriptor check {test} failed");
    true
}

/// Runs the test called `name` again in a process of its own, with `child` set so
/// that it takes its other branch. Environment and working folder belong to a
/// whole process, so a test cannot change them for itself.
fn run_alone(name: &str, child: &str, prepare: impl FnOnce(&mut Command)) {
    let mut test = Command::new(std::env::current_exe().unwrap());
    test.args(["--exact", name]).env(child, "1");
    prepare(&mut test);
    let output = test.output().unwrap();
    // The runner prints a failed assertion here too, and calls it a success if
    // the name fits no test.
    let report = String::from_utf8_lossy(&output.stdout);
    assert!(report.contains(" 1 passed"), "{report}{}", String::from_utf8_lossy(&output.stderr));
}

/// [`run_alone`] with a shell script in place of Git.
fn run_alone_with_git(name: &str, child: &str, script: &str) {
    let dir = unique_test_dir("stand-in-git");
    std::fs::create_dir_all(&dir).unwrap();
    write_executable(&dir.join("git"), &format!("#!/bin/sh\n{script}"));
    let mut path = dir.clone().into_os_string();
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap());
    run_alone(name, child, |test| {
        test.env("PATH", path);
    });
    std::fs::remove_dir_all(dir).unwrap();
}

fn init_repository(folder: &std::path::Path) {
    std::fs::create_dir_all(folder).unwrap();
    let mut init = Command::new("git");
    // A Git hook that runs these tests has set both, for another repository.
    init.args(["init", "-q"]).current_dir(folder).env_remove("GIT_DIR").env_remove("GIT_WORK_TREE");
    let output = init.output().unwrap();
    assert!(output.status.success(), "{output:?}");
}

/// How many descriptors this process holds. `/dev/fd` lists exactly that on
/// macOS and Linux both, and reading it is cheaper than parsing `lsof`.
fn open_descriptors() -> usize {
    std::fs::read_dir("/dev/fd")
        .expect("enumerate open descriptors")
        .inspect(|entry| { entry.as_ref().expect("read descriptor entry"); })
        .count()
}

fn unique_test_dir(label: &str) -> std::path::PathBuf {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("delgui-{label}-{}-{nonce}", std::process::id()))
}

fn write_executable(path: &std::path::Path, contents: &str) {
    std::fs::write(path, contents).unwrap();
    let mut permissions = std::fs::metadata(path).unwrap().permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(path, permissions).unwrap();
}

#[test]
fn version_floor_is_enforced() {
    let d = delta();
    assert!(
        (d.version.0, d.version.1) >= delgui_core::delta::MINIMUM_VERSION,
        "discover() should have rejected {}",
        d.version_string
    );
}

/// delta exits 0 for a syntax theme it does not know and draws in another one.
/// Its stderr is the only place that says so, and a successful render used to
/// throw it away.
#[test]
fn a_successful_render_keeps_what_delta_warned_about() {
    let d = delta();
    let opts = Options {
        inherit_gitconfig: false,
        syntax_theme: Some("no-such-theme".into()),
        ..Options::default()
    };
    let (left, right) = (
        Input::new(LEFT),
        Input::new(RIGHT),
    );
    let patch = d.diff(&left, &right, &opts).unwrap();
    let rendering = d
        .render_patch_reporting(&patch, &opts, &Cancel::default())
        .expect("delta falls back to its default theme and succeeds");
    assert!(!rendering.output.is_empty());
    assert!(
        rendering.warnings.iter().any(|w| w.contains("no-such-theme")),
        "{:?}",
        rendering.warnings
    );
    assert!(rendering.warnings.len() <= delgui_core::delta::MAX_WARNINGS);
    assert!(rendering.warnings.iter().all(|w| !w.contains('\u{1b}')));

    let quiet = Options {
        syntax_theme: Some("Monokai Extended".into()),
        ..opts
    };
    let rendering = d
        .render_patch_reporting(&patch, &quiet, &Cancel::default())
        .unwrap();
    assert_eq!(rendering.warnings, Vec::<String>::new());
}

/// `delta --version` prints `delta 0.17.0`, and the message used to quote that
/// whole line after its own "delta": "found delta delta 0.17.0". The path is
/// there because a newer delta elsewhere does not help while `PATH` has this one.
#[test]
fn a_delta_below_the_floor_is_named_by_its_version_number_and_its_path() {
    let dir = unique_test_dir("old-delta");
    std::fs::create_dir_all(&dir).unwrap();
    let old = dir.join("delta");
    write_executable(&old, "#!/bin/sh\nprintf 'delta 0.17.0\\n'\n");
    let error = Delta::discover_at(&old).expect_err("0.17 is below the floor");
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(matches!(error, DeltaError::TooOld { .. }), "got {error:?}");
    let (major, minor) = delgui_core::delta::MINIMUM_VERSION;
    assert_eq!(
        error.to_string().lines().next().unwrap(),
        format!("found delta 0.17.0 at {}, but delgui needs at least {major}.{minor}.", old.display())
    );
}

fn strip_ansi(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('[') => {
                for c in chars.by_ref() {
                    if c.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            Some(']') => {
                while let Some(c) = chars.next() {
                    if c == '\u{7}' {
                        break;
                    }
                    if c == '\u{1b}' {
                        chars.next();
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}
