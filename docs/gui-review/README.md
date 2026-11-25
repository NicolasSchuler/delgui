# End-to-end GUI review of delgui

The findings below describe the original build. See the [native GUI retest](verification.md) for the fixes, screenshots and outcomes across all ten workflows.

Two interactions can undermine the comparison itself. **Paste into a fresh panel** appended a proposal to the baseline, and **Wrap** in a narrow window omitted the only changed character. The next most consequential moments were deciding which candidate was on screen and whether a saved Git merge was ready to close.

| Workflow | Impact | Where a user could get stuck or lose track |
| --- | --- | --- |
| 1. [Compare pasted notes](compare-pasted-text.md) | Low | Copy diff preserved both weekdays but lost the A/B labels and color that communicated direction. |
| 2. [Find a meaningful change](find-a-meaningful-change.md) | Low | Find said **No matches** for a setting visible in both editors. Switching from **Changes only** to **Whole file** found it. |
| 3. [Compare three versions](compare-three-versions.md) | Medium | Loading C focused its editor while the title, selected tab, and diff continued to show B. |
| 4. [Follow a changing file](follow-a-changing-file.md) | Low | A paused watch was visible in the header. Checking whether follow was active required reopening the panel menu. |
| 5. [Combine and save](combine-and-save.md) | Low | The first Save opened in a previously visited folder, away from the two source files. Taking, undoing, editing, and saving produced the intended file. |
| 6. [Read a narrow diff](read-a-diff-in-a-narrow-window.md) | High | At 720 × 480 and 18 pt, enabling Wrap still cut off both operators. The changed equals sign was absent from the side-by-side output. |
| 7. [Capture from another app](capture-from-another-app.md) | High | The in-app fresh-panel shortcut appended the second query to A while B stayed empty. Explicitly selecting a destination recovered the comparison. |
| 8. [Compare large exports](compare-large-exports.md) | No material issue observed | Delgui explained the manual comparison, kept the previous file after a refused open, and disabled copying while the diff was stale. |
| 9. [Review a Git changeset](review-a-git-changeset.md) | Low | Git's temporary path dominated one source label and the other ended in a dangling dash. Closing advanced to the next file correctly. |
| 10. [Resolve a Git conflict](resolve-a-git-conflict.md) | Medium | After Save, the result said **saved** while the banner still instructed the user to edit before saving. Closing staged the intended resolution. |

## How the review was run

I exercised the ten workflows in the order above using the native macOS GUI built from commit `0053011` (delgui 0.2.0, debug), macOS 27.2.1, delta 0.22.0 and Git 2.56.1. The runs used a temporary macOS bundle containing the workspace binary, a disposable preferences profile, and scratch files and repositories. I inspected the rendered windows and accessibility text, pasted copied output into TextEdit, and checked saved files, Git exit statuses and the index. These are observations from a guided walkthrough of the [ten scenarios](../gui-scenarios/README.md).

**Coverage limits.** I used the native Open picker for the third candidate. The window-scoped controller could locate the fixture in Finder but could not verify the cross-window drop or its hover feedback. The same controller could send the global capture chord to TextEdit but could not establish delivery to macOS's global hotkey handler. The reports identify both limits separately from issues reproduced inside delgui. Linux and physical-keyboard use were outside this run.

## Second round, 25 November 2026

Run after the dependency update with the delgui 0.2.0 release build of the working tree at `0053011`, delta 0.22.0 and Git 2.56.1 on macOS 27.2.1, through a disposable profile. Every scenario in both parts has a status and a report except `use-delgui-on-linux`, which needs a Linux desktop.

Nothing in this round lost or exposed a user's data, so no finding is rated High. The dependency update itself caused no regression that could be observed. Twelve findings are Medium: each leaves the user looking at a comparison that is wrong, unreadable or unexplained. The owner asked for findings to be fixed while the review ran; the last section says which were, and how far each fix was checked.

### How this round was run

The owner asked for the desktop not to be taken over, so the window was driven in the background: accessibility presses, and synthetic clicks and keystrokes addressed to the delgui window only. That shaped the results.

- The controller refuses paste and copy chords, cannot post a system-wide keystroke, cannot drag between applications, cannot hover, cannot resize a running window, and may not operate the file list of a native Open or Save dialog. Text was typed into panels or loaded with `--paste`, and files were passed on the command line.
- delgui activates itself when its window opens, which once took three characters the owner was typing elsewhere. After that the scratch copy of the binary was started with a small injected shim that turns the two AppKit activation calls into no-ops. Nothing else about it differed from `target/release/delgui`.
- eframe stops drawing a window that is completely covered, and a background window draws only when an event reaches it. The profile's `app.ron` was seeded with a window position so the window opened on a free part of the screen, and a scroll event was sent where a redraw was needed.
- `start-without-delta` raises a system alert that takes the keyboard. It interrupted the owner seven times before they stopped the run; from then on nothing that raises a system dialog was triggered, native Open and Save panels included.
- The controller sends keys by position and this machine has a German layout, so `⌘Z` had to be sent as the key that produces Z.

### Findings by impact

| Impact | Finding | Report |
| --- | --- | --- |
| Medium | Pasted text without a final newline is drawn as a removed block and a separate added block, with no changed-character highlight. | [read-a-diff-in-a-narrow-window](read-a-diff-in-a-narrow-window.md) |
| Medium | Japanese text is drawn as empty boxes with the default fonts, and the note speaks only of drift. | [choose-fonts-for-mixed-scripts](choose-fonts-for-mixed-scripts.md) |
| Medium | Changing only the interface font turns the diff into wrong glyphs until something re-renders it. | [choose-fonts-for-mixed-scripts](choose-fonts-for-mixed-scripts.md) |
| Medium | The Option key is an empty box in the keyboard overlay. | [choose-fonts-for-mixed-scripts](choose-fonts-for-mixed-scripts.md) |
| Medium | An unknown syntax theme in the gitconfig gives an unreadable diff and no message. | [match-the-terminal-rendering](match-the-terminal-rendering.md) |
| Medium | Re-enabling the gitconfig leaves the toolbar, a notice and the presets out of step with the diff. | [match-the-terminal-rendering](match-the-terminal-rendering.md) |
| Medium | In Whole file view the counter says "1 of 1" for 900 changes and navigation stops. | [review-a-long-diff](review-a-long-diff.md) |
| Medium | When a followed file's directory disappears, the diff is left looking current. | [watch-generated-output](watch-generated-output.md) |
| Medium | A changed binary file under `git difftool` opens as an empty, unlabelled window. | [review-added-deleted-and-binary-files](review-added-deleted-and-binary-files.md) |
| Medium | Removing the result panel leaves a different panel as the baseline. | [assemble-a-result-from-three-drafts](assemble-a-result-from-three-drafts.md) |
| Medium | After an outside edit, the merge quit prompt's main button does nothing and says nothing. | [resolve-an-awkward-conflict](resolve-an-awkward-conflict.md) |
| Medium | The startup error is a system-wide alert that takes the keyboard, even from a terminal. | [start-without-delta](start-without-delta.md) |
| Low | Twenty-three wording, layout and feedback issues. | each scenario's report |

### Status of every scenario

| Scenario | Status | Where a user could get stuck or lose track |
| --- | --- | --- |
| capture-from-another-app (rerun) | Blocked for both capture routes; rest completed with a deviation | Not retested: `⌘⇧V` on egui-winit 0.36.2 and delivery of `⌘⇧D`. Registration works, and a taken shortcut is reported. |
| combine-and-save (rerun) | Completed with a deviation | Nothing. First Save opened beside the inputs; saved file byte-identical. |
| follow-a-changing-file (rerun) | Completed with a deviation | Nothing. notify 8.2.2 behaved as in the retest. |
| compare-pasted-text (rerun) | Completed with a deviation | Text typed, not pasted. **Copy diff** verified on the clipboard. |
| compare-three-versions (rerun) | Completed with a deviation; step 2 not run | Loading C by drag or Open could not be driven. |
| find-a-meaningful-change (smoke) | First two steps, as in the retest | — |
| read-a-diff-in-a-narrow-window (smoke) | First two steps, as in the retest | Unpaired rows for text without a final newline; boxes in the single-column gutter. |
| compare-large-exports (smoke) | Step 1 as written, step 2 with a deviation | — |
| review-a-git-changeset (smoke) | Completed as written | — |
| resolve-a-git-conflict (smoke) | First two steps, as in the retest | — |
| compare-confidential-text | Completed with a deviation | Nothing. No trace of the marker outside the window and the clipboard. |
| resolve-an-awkward-conflict | Completed with a deviation; both Export steps not run | The dead button in the quit prompt after an outside edit. |
| assemble-a-result-from-three-drafts | Completed with deviations; scenario fixture corrected | The baseline after removing the result; **Save as…** suggesting a different file. |
| review-added-deleted-and-binary-files | Completed as written | The binary file's empty window. |
| fill-all-six-panels | Completed with a deviation; drop and paste steps not run | **Combine…** offered when no panel is free. |
| launch-from-the-command-line | Completed as written | `--paste` silently skipped on an empty clipboard. |
| start-without-delta | Completed with a deviation | The alert itself; "found delta delta 0.17.0". |
| ignore-expected-noise | Completed with a deviation | Nothing; every ignore was named beside the count. |
| match-the-terminal-rendering | Completed with deviations; step 5 not run | Toolbar and diff disagreeing; unreadable diff with an unknown theme. |
| return-after-my-setup-changed | Completed as written | Silent reset after an unreadable settings file. |
| watch-generated-output | Completed as written | The removed-directory case. |
| review-a-long-diff | Completed with deviations; steps 2, 6 and 8 not run as written | The counter in Whole file view. |
| work-from-the-keyboard | Completed with deviations; file-dialog steps and step 11 not run | A panel still marked edited after undo. |
| compare-pasted-code-and-prose | Completed with deviations | Nothing; every language guess was right. |
| choose-fonts-for-mixed-scripts | Completed with deviations | Unreadable Japanese; garbled diff after an interface font change. |
| use-delgui-on-linux | Not run | No Linux desktop on this Mac. |

### Could not be verified

These need a person at the keyboard, or permission to take over the screen for a few minutes.

1. `⌘⇧V` with text selected in A fills B, and with B occupied creates C. This was the first review's highest-impact finding and is the main open question after the egui-winit update.
2. Ordinary `⌘V` into a panel editor, and what a paste leaves behind in the confidential-text scenario.
3. `⌘⇧D` pressed while another application is in front.
4. Dragging one or several files from Finder onto a panel, with the hover outline and the "too many files" notice.
5. Choosing a file in the native Open dialog, and navigating a Save or Export dialog to another folder.
6. Whether keyboard focus is visibly outlined, and the Tab order; a background window never shows a focus ring.
7. Every tooltip.
8. Dragging the scrollbar, selecting across screens, and resizing the window while a diff is shown.
9. Following the system's light and dark appearance.
10. A screen reader pass.
11. The startup alert's title and text on screen.

Five screenshots named `r2-capture-global-shortcut-*`, `r2-capture-language-override` and `r2-capture-help-shortcut-unavailable` were in the evidence folder before this run started, from an earlier unfinished session. They appear to show panels filled through the global shortcut. This run did not produce them and cannot vouch for them.

### Fixes made during the round

The owner allowed the findings to be fixed while the review ran. The changes are uncommitted in the working tree, each with a regression test unless the table says otherwise, and `CHANGELOG.md` lists them. After the last change, `cargo clippy --workspace --all-targets`, `cargo doc` with warnings denied and `cargo test --workspace` pass. No fix was checked through a system dialog, a file picker, a paste chord or a tooltip, for the reasons given above.

"Seen in the window" means the release build of the fixed tree was started through a disposable profile and the result was read from the window in the background. "Test only" means the regression test is the only check so far.

#### Medium findings

| Finding | Outcome | Checked |
| --- | --- | --- |
| Diff garbled after an interface font change | Fixed. The shaped rows are dropped once the new faces are live. | Seen in the window. [Diff after choosing Georgia](evidence/r2-fixed-diff-after-interface-font.jpg) |
| Option key drawn as a box in the keyboard overlay | Fixed. Chords have their own font chain that ends in the system font, which has `⌥`. | Seen in the window. [Overlay](evidence/r2-fixed-overlay-option-key.jpg) |
| Unknown syntax theme in the gitconfig, no message | Fixed. A warning delta prints during a successful render is shown once: "delta rendered this with a warning: [bat warning]: Unknown theme 'NoSuchTheme', using default." | Seen in the window. [Notice](evidence/r2-fixed-theme-warning-and-unreadable-preferences.jpg) |
| Re-enabling the gitconfig leaves toolbar, notice and presets out of step | Fixed. **Side by side** shows what the gitconfig forces, the override notice goes, and the preset ticked before stays ticked. | Seen in the window. [After re-enabling](evidence/r2-fixed-gitconfig-resumed.jpg) |
| Whole file view counts "1 of 1" for many changes | Partly fixed. The strip adds "3 changes in 1 block" and the disabled Previous and Next say why. Stepping from change to change inside the block is not built: in the two-column layout delta decides which rows a change occupies, and the project does not read positions back out of the rendering. | Seen in the window. [Count](evidence/r2-fixed-whole-file-change-count.jpg) |
| Followed file's directory removed, diff looks current | Fixed. The panel shows **RELOAD FAILED**, the diff is marked stale, **Copy diff** is off, and the message reads "actual.txt and its folder are gone, so it is no longer followed. The last readable version is still shown; Reload from disk retries it." | Seen in the window, for the folder deleted and for a folder above it renamed. [Removed folder](evidence/r2-fixed-followed-folder-removed.jpg) |
| Binary file under `git difftool` opens empty and unlabelled | Fixed. The panels keep **Before** and **After**, carry a "not text" chip, and the diff area says the file is not text. | Seen in the window. [Binary pair](evidence/r2-fixed-binary-file-labelled.jpg) |
| Removing the result leaves a different baseline | Fixed. The baseline the result displaced comes back, unless another was chosen since. | Seen in the window. |
| Merge quit prompt's main button dead after an outside edit | Fixed. The prompt drops the Save button, says the file changed and points to **Export copy…** and **Quit unresolved**. | Test only. |
| Startup error is a system alert even from a terminal | Fixed. The error always goes to stderr; the alert is shown only when stderr is not a terminal. | Not checked: no test can cover it, and trying it risks the alert. |
| Text without a final newline drawn as unpaired rows | Not changed. This is delta's own rendering of the pair. | — |
| Japanese drawn as empty boxes | Not changed. CJK coverage is an open item in `docs/research.md` and the owner's decision. | — |

#### Low findings

| Finding | Outcome | Checked |
| --- | --- | --- |
| "found delta delta 0.17.0" | Fixed. | Test only. |
| "only 1 available panel slots" | Fixed. | Test only. |
| Disabled Undo gives the wrong reason after a hand edit | Fixed: "Editing the result cleared the take history". | Test only; tooltips cannot be read in the background. |
| "Capture unavailable" notice shows debug text | Fixed: "⌘⇧D is already in use, possibly by another delgui window". | Seen in the window. |
| Keyboard overlay cuts long rows off | Fixed. Rows and the footer wrap. | Seen in the window. |
| **Save as…** and **Export copy…** start in the wrong place | Fixed. **Save as…** starts from the result's current file, **Export copy…** from the target's folder with a `.copy` name. | Test only; needs the native dialog. |
| Directory diff gets a message about one path | Fixed: "Both arguments are folders. delgui compares one pair of files at a time; from Git, run git difftool without --dir-diff." | Seen in the window. |
| Seventh file dropped without being named | Fixed: "Only 6 panels can be opened. Not loaded: v7.txt, v8.txt." | Seen in the window. [Notice](evidence/r2-fixed-seven-files-named.jpg) |
| **Combine…** offered with no free panel | Fixed. Disabled, with the reason **+ Panel** gives. | Seen in the window. |
| Unusable merge window asks before closing | Fixed. It closes at once and Git still gets exit status 1. | Seen in the window. |
| `--paste` skipped silently on an empty clipboard | Fixed: "The clipboard held no text, so --paste was skipped." The first version missed a clipboard emptied with `pbcopy </dev/null`; the second covers it. | Seen in the window. |
| Read failures all say "as text" | Fixed. Only an encoding failure mentions text. | Seen in the window. |
| A close request right after **Keep working** is ignored | Hardened, not reproduced. A dismissal no longer wins over a close request that arrives in the same frame. In a background window a deferred redraw gives the same observation without any fault in the application. | Test only. |
| Empty box in the single-column line-number gutter | Not fixed. No bundled or stock monospaced font has U+22EE, and a narrower fallback would shift every numbered row. A diff font that has the glyph draws it. | — |
| "Not monospaced" warning one font change behind | Fixed. | Seen in the window. [Warning with the font that causes it](evidence/r2-fixed-proportional-warning-at-once.jpg) |
| Panel still marked edited after undoing back to the file | Fixed. The mark goes when the buffer equals the file on disk, and following resumes. | Seen in the window. |
| Paused panel does not say the file changed underneath | Fixed. The header adds **CHANGED ON DISK**. | Seen in the window. [Header](evidence/r2-fixed-paused-changed-on-disk.jpg) |
| "Feature disabled" notice does not name the feature | Fixed: "The saved delta feature “gone-preset” is no longer defined by your gitconfig, so it was disabled." | Seen in the window. |
| Sizes and an unreadable settings file corrected silently | Fixed. Clamped sizes are reported with the sizes now in use. An unreadable file is reported and kept beside the new one as `app.unreadable.ron`. | Seen in the window. |
| Last window closed overwrites the other's preferences | Fixed. A save rereads the file and writes only what this window changed. | Seen in the window: **Wrap** turned off in one window and **Numbers** in another both survived closing them in turn. |
| Language field gives no sign for a name delta does not know | Fixed. A warning line appears under the field; the name is still used. | Seen in the window. [Warning](evidence/r2-fixed-unknown-language-marked.jpg) |
| `⌘F` with Find open does not select the query | Fixed. | Seen in the window. |
| Two lines on stderr per render; memory use on a long diff | Not changed, by the owner's choice of scope. | — |

#### Found while checking the fixes

Two further defects turned up while the fixes were checked in the window. Both are fixed and were seen working afterwards.

| Finding | Outcome | Checked |
| --- | --- | --- |
| **Medium — An idle window was not told that a followed file's folder had gone.** With the first version of the fix above, the header still said **FOLLOWING** eight seconds after `rm -r` of the folder, and changed only when something else made the window redraw. macOS reports the removal for the folder alone and the watcher matched events by file, so it never woke the window. | Fixed. A removal or rename of a watched folder now reports the files followed in it. A folder further up produces no event at all, so a followed panel's folder is also checked every two seconds. | Seen in the window: **RELOAD FAILED** within two seconds, with no input, in both cases. |
| **Medium — The language field of a file panel kept only the first typed character.** In a panel opened from a file, typing `toml` into the chip's field left `t`: the hint line above the field disappears with the first character, the field's identity changed with it, and the keyboard focus was lost. Pasted panels were not affected, which is why the first round's `sql` went in. | Fixed. The field keeps its identity, and a click inside the menu no longer closes it. | Typing seen in the window (`toml`, then `tomlx` with the warning). The click is covered by the test only. |

#### Still open

- Everything under "Could not be verified" above. The fresh-panel paste on egui-winit 0.36.2 remains the first thing to try by hand.
- The fixes marked "Test only" or "Not checked" have not been seen on screen.
- Read from eframe 0.36's source and not run: when the window is minimized or completely covered, eframe runs only `App::logic`, and delgui cancels a close request only while drawing. A close request in that state may quit without the unsaved-content prompt. This would lose typed text and deserves a check before the next release.
- `crates/delgui/Cargo.toml` now names `ron` directly. It was already in the tree through eframe; the preference checks read the file themselves.
- `CLAUDE.md` does not yet describe the chord font chain, the deferred font invalidation, merged preference saves, the change count or the two-second folder check.
- The watcher change for a removed folder ran on macOS only. On Linux it follows inotify's documented events but was not run, and a folder that is removed and created again is, from reading the code, not picked up again there.
