# Compare pasted code, then pasted prose

First run on macOS 27.2.1 with the delgui 0.2.0 release build of the working tree at `0053011`, delta 0.22.0, Git 2.56.1 and a disposable profile, driven in the background. [Scenario walkthrough](../gui-scenarios/compare-pasted-code-and-prose.md)

**Status: completed with deviations.** Every chip named the language I would have chosen, and prose was left plain. One small issue with the override field.

## Finding

- **Low — The language field accepts any text and gives no sign when delta does not know it.** A slip of mine left `xtt` in B's field instead of `txt`. The chip showed `xtt`, the Rust colouring disappeared, and nothing said that `xtt` is not a language. The effect happened to match what `txt` would have done, so the mistake was invisible. Check the typed name against the languages delta lists and mark an unknown one in the menu. Check: type `xtt` into a chip.

## Outcome

| Step | Chip A | Chip B | Diff |
| --- | --- | --- | --- |
| 1, Python | `py` | `py` | keywords, calls and strings coloured; `, "records"` the only marked change. [Python](evidence/r2-code-python-highlighted.jpg) |
| 2, prose | `prose` | `prose` | changed words marked, no syntax colouring. [Prose](evidence/r2-code-prose-plain.jpg) |
| 3, `md` on B | `prose` | `md`, then `prose` after **Detect automatically** | no visible change in the rendering |
| 4, JSON | `json` | `json` | coloured as JSON. The digit was not marked: the two one-line snippets have no final newline, so they were drawn as a removed line and a separate added line. This is the finding in [read-a-diff-in-a-narrow-window](read-a-diff-in-a-narrow-window.md). [JSON](evidence/r2-code-json-digit-not-marked.jpg) |
| 5, shell | `sh` | `sh` | `one` and `two` marked |
| 6, Rust | `rs` (sniffed) | `rs` (file) | highlighted as Rust. B's chip menu reads "The file extension supplies this language hint. Rendering uses a buffer snapshot, so typing a language below overrides it." |
| 7, override on B | `rs` | `xtt` (see the finding), then `rs` | colouring gone with the override, back after **Detect automatically** |
| 8, **Swap** | `rs` | `rs`, now the baseline | title "config_after.rs vs Pasted text", the additions read as removals, still highlighted |

## Deviations

- Panel A was filled from the clipboard with `--paste` at launch, and B was typed, because the controller refuses paste chords. Each language was a fresh launch instead of a replacement inside one window.
- B's Rust file was given on the command line, not through **Open…**, to avoid the native dialog.
- The chip tooltips were not read; the controller cannot hover. The in-menu sentence for a file-backed panel is quoted above.
- In step 3 a Return key of mine landed in B's editor and split a line. The extra difference in that step is mine, not delgui's.
