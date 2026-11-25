# Handoff: second GUI review of delgui

Written 25 November 2026 for whoever runs the next end-to-end review, person or agent. It assumes no knowledge of the earlier sessions.

## What is asked

Run the scenarios in [`docs/gui-scenarios/`](../gui-scenarios/README.md) against the native delgui window and report what a user would experience. There are two parts.

1. **Regression pass.** The dependencies were updated today, after the first review and its retest. Rerun the earlier scenarios that depend on the updated libraries.
2. **First run of sixteen new scenarios.** They were written from the source and have never been run in the window.

This is a review. Report findings with evidence and a proposed fix; do not change application code. The one thing you may edit outside `docs/gui-review/` is a scenario file whose expected result turns out to be wrong, and then say so in that scenario's report.

## Read first

- [`CLAUDE.md`](../../CLAUDE.md) at the repository root: build commands, architecture, and the constraints that look arbitrary but are not.
- [`docs/gui-scenarios/README.md`](../gui-scenarios/README.md): the scenario index, the feature coverage map, the meaning of an **Observe** step, and the disposable profile.
- [`README.md`](README.md) and [`verification.md`](verification.md) in this folder: the first review's findings and retest. They define the report format and the evidence standard to match.
- [`docs/reference.md`](../reference.md): every option, chord, flag and limit, generated from the source. Use it to decide whether an observed behaviour is intended.

## State of the repository

Branch `main` at commit `0053011`, with a large amount of uncommitted work. Leave all of it in place, and do not commit, push, or run `cargo fmt`.

- **Fixes from the first review**, in `crates/`, `README.md`, `CHANGELOG.md` and `docs/reference.md`. All nine reported issues passed their retest on 24 November.
- **Scenarios.** Ten from the first review and sixteen added today, all in `docs/gui-scenarios/`.
- **Dependency update**, made today in `Cargo.lock`, `crates/delgui/Cargo.toml` and the two hotkey source files. See the next section.

### What the dependency update changed

| Library | Before | Now | Where a user could notice |
| --- | --- | --- | --- |
| egui, eframe, egui-winit | 0.36.1 | 0.36.2 | everything drawn; keyboard and paste handling |
| global-hotkey | 0.8.0 | 0.10.0 | `--hotkey` capture from other applications |
| rfd | 0.17.2 | 0.18.0 | Open and Save dialogs, the startup error dialog |
| notify | 8.2.0 | 8.2.2 | following files on disk (the macOS FSEvents binding was replaced upstream) |
| arboard | 3.6.1 | 3.7.0 | paste, **Copy diff**, **Copy** |
| wgpu | 30.0.0 | 30.0.2 | rendering |

About ninety transitive packages moved with them. The one source change renames the capture shortcut's modifier from `SUPER` to `META`, which global-hotkey 0.10 treats as the same key.

After the update, the build, clippy and the documentation build pass with warnings denied, all 291 tests pass, a Linux cross-compile check is clean, and `cargo deny check advisories` reports none. Nothing was opened in a window. The two Linux-only shortcut tests need an X11 display and run only in CI.

Two behaviours deserve a deliberate look.

- **Paste into a fresh panel.** The first review's highest-impact finding was that `⌘⇧V` pasted into the focused editor. Its cause was how egui-winit 0.36.1 classifies paste keystrokes, and the fix was built against that version. The unit tests pass on 0.36.2, but the window has not been retested.
- **A capture shortcut that is already taken.** On macOS, global-hotkey 0.10 refuses a shortcut that another application holds exclusively. delgui should then show *Global capture unavailable* in the window and in the keyboard overlay. The first review could not get `⌘⇧D` delivered at all, so check whether this machine now reports the shortcut as taken.

Not updated, by decision: egui 0.37 needs a porting pass of about thirty sites and would change how everything is drawn; notify 9 opens about eleven file descriptors per watched directory on macOS; read-fonts must stay on the version egui's text layout uses.

## Build and tools

```sh
cargo build --release
export PATH="$PWD/target/release:$PATH"
delgui --version && delta --version && git --version
```

Record those three versions in every report. The first review used a debug build of delgui 0.2.0 with delta 0.22.0 and Git 2.56.1 on macOS 27.2. Use the release build this time, because `review-a-long-diff` judges responsiveness.

You need a terminal and a way to drive and observe a native macOS window: pointer, keyboard, screenshots, and the accessibility text. The first review wrapped the binary in a temporary application bundle so that its desktop controller could address the window. If you do the same, make sure the process still gets a `PATH` that contains delta and Git, which a Finder-launched process does not.

That controller had two limits, and both are still open. It could not release a drag from Finder onto a delgui panel, and it could not show that a keystroke sent to another application reached macOS's global shortcut handler. If your tooling can do either, `compare-three-versions` step 2 and `capture-from-another-app` steps 2 and 3 are where they matter. If it cannot, say so again instead of inferring the result.

## Order of work

### Part 1: regression pass

Rerun these five in full, because each exercises an updated library.

| Scenario | Why |
| --- | --- |
| `capture-from-another-app` | fresh-panel paste on egui-winit 0.36.2; shortcut registration on global-hotkey 0.10 |
| `combine-and-save` | the first Save dialog's folder and suggested name on rfd 0.18 |
| `follow-a-changing-file` | notify 8.2.2 on macOS |
| `compare-pasted-text` | paste and **Copy diff** on arboard 3.7 |
| `compare-three-versions` | the native Open picker, baseline and tab state |

For the other five earlier scenarios, run each one's first two steps as a smoke check and stop there unless something looks different from the retest evidence in `evidence/verified-*.jpg`.

### Part 2: the sixteen new scenarios

Run them in this order, which puts the ones that could lose or expose a user's data first.

1. `compare-confidential-text`
2. `resolve-an-awkward-conflict`
3. `assemble-a-result-from-three-drafts`
4. `review-added-deleted-and-binary-files`
5. `fill-all-six-panels`
6. `launch-from-the-command-line`
7. `start-without-delta`
8. `ignore-expected-noise`
9. `match-the-terminal-rendering`
10. `return-after-my-setup-changed`
11. `watch-generated-output`
12. `review-a-long-diff`
13. `work-from-the-keyboard`
14. `compare-pasted-code-and-prose`
15. `choose-fonts-for-mixed-scripts`
16. `use-delgui-on-linux`, only if a Linux desktop is available. On a Mac, report it as not run.

### Suspected issues to confirm or dismiss

These came from reading the source while writing the scenarios. None has been seen in the window.

- Ticking **Use my [delta] gitconfig** again after the toolbar turned side by side off may leave the toolbar button and the diff disagreeing. `match-the-terminal-rendering`, step 9.
- After a hand edit to the result clears the take history, the disabled **Undo** button's tooltip still reads "Nothing taken yet". `assemble-a-result-from-three-drafts`, step 4.
- The notice for dropping too many files reads "only 1 available panel slots". `fill-all-six-panels`, step 4.
- A gitconfig preset that names an unknown syntax theme is ignored without a message, because delta only warns on its own stderr and exits 0. No scenario triggers this; add `syntax-theme = no-such-theme` to a preset in `match-the-terminal-rendering` if time allows.

Every step marked **Observe** needs an answer in the report: what happened, and whether a user would want it.

## Keeping the run safe and repeatable

- Start delgui through the disposable profile for every run, including scenarios that do not ask for it. That keeps the owner's real preferences and gitconfig out of the results and untouched.
- Create fixtures only with the `mktemp` commands in each scenario, and remove them afterwards.
- The scenarios overwrite the system clipboard. `start-without-delta` opens three blocking error dialogs. `capture-from-another-app` registers a system-wide shortcut while it runs.
- The Git scenarios set `GIT_CONFIG_GLOBAL=/dev/null` and configure the tools in their scratch repository only. Do not add delgui to the real global gitconfig.
- Leave no delgui process running between scenarios.

## What to deliver

- **One report per scenario** in this folder, named like its scenario file. Follow the existing reports: a first line with platform, build and versions and a link to the walkthrough; then each finding with an impact of High, Medium or Low, what the user saw, a proposed fix and the check that would confirm it; then the outcome of the run. For the five rerun scenarios, add a dated section to the existing report instead of replacing it.
- **Evidence** as screenshots in `evidence/`, with names that say what they show. Keep terminal output that a checkpoint depends on in the report itself.
- **An updated [`README.md`](README.md)** in this folder: add a second-round table with one row per scenario, giving the impact and where a user could get stuck or lose track. Leave the first-round table as it is.
- **A status for every scenario**: completed as written, completed with a deviation, blocked, or not run, with the reason for the last three.
- **A list of what could not be verified**, kept separate from findings.

The review is complete when every scenario in both parts has a status and a report, the README table is updated, and findings are ranked by impact across the whole round.
