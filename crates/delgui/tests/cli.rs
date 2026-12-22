//! Exercise startup and Git’s exit-status contract without opening a native window.

use std::fs;
use std::io::Write as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::{Command, Output, Stdio};

const DELGUI: &str = env!("CARGO_BIN_EXE_delgui");

fn without_dependencies(args: &[&str]) -> Output {
    let empty = tempfile::tempdir().unwrap();
    Command::new(DELGUI)
        .args(args)
        .env("PATH", empty.path())
        .env("HOME", empty.path())
        .output()
        .unwrap()
}

#[test]
fn help_and_version_do_not_need_delta_or_git() {
    let version = without_dependencies(&["--version"]);
    assert!(version.status.success());
    assert_eq!(version.stdout, concat!("delgui ", env!("CARGO_PKG_VERSION"), "\n").as_bytes());
    for flag in ["-h", "--help"] {
        let help = without_dependencies(&[flag]);
        assert!(help.status.success());
        let usage = String::from_utf8(help.stdout).unwrap();
        assert!(usage.contains(r#"difftool.delgui.cmd 'delgui -- "$LOCAL" "$REMOTE"'"#));
    }
}

#[test]
fn closed_stdout_on_help_or_version_does_not_panic() {
    for flag in ["--version", "--help"] {
        let mut child = Command::new(DELGUI)
            .arg(flag)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        drop(child.stdout.take());
        let status = child.wait().unwrap();
        let mut stderr = String::new();
        std::io::Read::read_to_string(&mut child.stderr.take().unwrap(), &mut stderr).unwrap();
        assert!(status.success(), "{flag} failed on closed stdout: {status:?}, stderr={stderr:?}");
        assert!(!stderr.contains("panicked"), "{flag} panicked on broken pipe: {stderr:?}");
    }
}

#[test]
fn malformed_merges_fail_before_dependency_discovery() {
    let args = ["--mergetool", "--help", "ours", "theirs", "out", "--version"];
    for count in [0, 1, 2, 3, 5] {
        let output = without_dependencies(&args[..=count]);
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8(output.stderr).unwrap().contains("needs exactly four files"));
    }
}

/// The whole help would push the one line that matters off the screen.
#[test]
fn a_usage_error_names_the_mistake_and_the_way_to_the_help() {
    let output = without_dependencies(&["--wach", "a.txt", "b.txt"]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(output.stdout.is_empty());
    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        "delgui: unknown option --wach\nRun `delgui --help` for usage.\n",
    );
}

fn isolated(program: &str, repo: &Path) -> Command {
    let mut command = Command::new(program);
    command.current_dir(repo).env_clear()
        .env("HOME", repo)
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("SHELL", "/bin/sh")
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_NOSYSTEM", "1");
    command
}

fn git(repo: &Path, args: &[&str], input: &[u8]) -> String {
    let mut child = isolated("git", repo).args(args)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .spawn().unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

const CONFLICT: &[u8] = b"<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> incoming\n";

fn conflict(repo: &Path, name: &str) -> String {
    git(repo, &["init", "-q"], b"");
    git(repo, &["config", "mergetool.delgui.trustExitCode", "true"], b"");
    // Three index stages are all mergetool needs. No commits, identity or hooks.
    let mut stages = String::new();
    for (stage, text) in [(1, "base\n"), (2, "ours\n"), (3, "theirs\n")] {
        let oid = git(repo, &["hash-object", "-w", "--stdin"], text.as_bytes());
        stages.push_str(&format!("100644 {} {stage}\t{name}\n", oid.trim()));
    }
    git(repo, &["update-index", "--index-info"], stages.as_bytes());
    fs::write(repo.join(name), CONFLICT).unwrap();
    assert_eq!(git(repo, &["ls-files", "-u"], b""), stages);
    stages
}

fn mergetool(repo: &Path, tool: &str) -> Output {
    git(repo, &["config", "mergetool.delgui.cmd", tool], b"");
    isolated("git", repo).args(["mergetool", "--tool=delgui", "--no-prompt"])
        .env("DELGUI", DELGUI).output().unwrap()
}

#[test]
fn git_cannot_stage_a_conflict_named_like_a_version_request() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    let stages = conflict(repo, "--version");
    // A fifth path stops the executable before any window or dialog. A scan
    // for --version anywhere in argv would succeed and stage the conflict.
    let output = mergetool(repo, concat!(
        r#"test "$MERGED" = --version && PATH="$HOME/empty" "$DELGUI" --mergetool "#,
        r#""$BASE" "$LOCAL" "$REMOTE" "$MERGED" extra"#,
    ));
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("needs exactly four files"), "{output:?}");
    assert_eq!(fs::read(repo.join("--version")).unwrap(), CONFLICT);
    assert_eq!(git(repo, &["ls-files", "-u"], b""), stages);
}

#[test]
fn git_rolls_back_a_failed_tool_but_keeps_an_export_and_stages_a_success() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    let stages = conflict(repo, "notes.txt");
    let target = repo.join("notes.txt");

    // Model a tool preserving the current disk version before quitting unresolved.
    let failed = mergetool(repo, r#"echo draft >"$MERGED" && cp "$MERGED" saved.txt && exit 1"#);
    assert_eq!(failed.status.code(), Some(1), "{failed:?}");
    assert_eq!(fs::read(repo.join("saved.txt")).unwrap(), b"draft\n");
    assert_eq!(fs::read(&target).unwrap(), CONFLICT);
    assert_eq!(git(repo, &["ls-files", "-u"], b""), stages);

    let saved = mergetool(repo, r#"echo resolved >"$MERGED""#);
    assert!(saved.status.success(), "{saved:?}");
    assert_eq!(fs::read(&target).unwrap(), b"resolved\n");
    assert!(git(repo, &["ls-files", "-u"], b"").is_empty());
    assert_eq!(git(repo, &["show", ":notes.txt"], b""), "resolved\n");
}

/// Runs a shell command with a terminal for its input and output.
fn in_a_terminal(repo: &Path, command: &str) -> Output {
    let mut script = isolated("script", repo);
    if cfg!(target_os = "macos") {
        script.args(["-q", "/dev/null", "sh", "-c", command]);
    } else {
        script.args(["-qec", command, "/dev/null"]);
    }
    script.env("DELGUI", DELGUI).output().unwrap()
}

#[test]
fn git_keeps_a_conflict_that_delgui_could_not_start_for() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    let stages = conflict(repo, "notes.txt");
    let delta = repo.join("old/delta");
    fs::create_dir(repo.join("old")).unwrap();
    fs::write(&delta, "#!/bin/sh\necho delta 0.17.0\n").unwrap();
    fs::set_permissions(&delta, fs::Permissions::from_mode(0o755)).unwrap();
    // Without a terminal to write to, delgui shows its message in a dialog over
    // whatever is on the screen. It must not even start then.
    git(repo, &["config", "mergetool.delgui.cmd", concat!(
        "test -t 2 || exit 3; ",
        r#"PATH="$HOME/old:$PATH" "$DELGUI" --mergetool "$BASE" "$LOCAL" "$REMOTE" "$MERGED""#,
    )], b"");

    let output = in_a_terminal(repo, "git mergetool --tool=delgui --no-prompt; echo mergetool exits $?");
    let said = String::from_utf8_lossy(&output.stdout);
    if !said.contains("mergetool exits") {
        // Some sandboxes have no terminals to give. CI must not pass for that reason.
        assert!(std::env::var_os("CI").is_none(), "nothing ran in the terminal: {output:?}");
        eprintln!("skipped, because this system gave out no terminal: {output:?}");
        return;
    }
    assert!(said.contains("found delta 0.17.0") && said.contains("mergetool exits 1"), "{said}");
    assert_eq!(fs::read(repo.join("notes.txt")).unwrap(), CONFLICT);
    assert_eq!(git(repo, &["ls-files", "-u"], b""), stages);
}
