# Launch from the command line, including the mistakes

**Task.** You start delgui from a shell several times a day. Check that each way of launching puts the right content in the right panel, and that a typo, a wrong path or too many files is reported instead of quietly producing a different comparison.

**Set up.** Create a scratch directory and run every command from inside it.

```sh
cli_dir=$(mktemp -d "${TMPDIR:-/tmp}/delgui-cli.XXXXXX")
cd "$cli_dir" || exit 1
for n in 1 2 3 4 5 6 7; do printf 'shared line\nversion %s\n' "$n" > "v$n.txt"; done
printf '\377\376\000binary' > image.bin
mkdir folder
```

## Walkthrough

1. Mistype a flag: `delgui --wach v1.txt v2.txt; echo "exit=$?"`. The terminal should say `delgui: unknown option --wach`, point to `delgui --help` in the next line without printing it, and report exit status 2. No window opens.
2. Run `delgui v1.txt v2.txt`. A should hold `v1.txt` and be the baseline, B should hold `v2.txt`, and the comparison should appear without pressing anything. It shows `version 1` becoming `version 2`. Nothing should appear in the terminal. Close the window.
3. Name a file that does not exist: `delgui v1.txt missing.txt`. The window should open with `v1.txt` in A and an error that names `missing.txt` and says it could not be read. B should be empty: the missing file's position is kept, so a later file would not slide into its letter. Close the window.
4. Name a directory and then a binary file: `delgui v1.txt folder`, then `delgui v1.txt image.bin`. The first error should say that `folder` is a folder and that delgui compares one pair of files at a time. The second should say that `image.bin` could not be read as text and that delgui compares text. In both runs A still holds `v1.txt`.
5. Give seven files: `delgui v1.txt v2.txt v3.txt v4.txt v5.txt v6.txt v7.txt`. Six panels, A to F, should hold `v1.txt` to `v6.txt`, with one comparison tab for each of B to F. An error should say that only 6 panels can be opened and name `v7.txt` as not loaded.
6. Copy the words `clipboard draft` from any application, then run `delgui --paste v2.txt`. A should hold `clipboard draft` and B should hold `v2.txt`, already compared. Close the window. Copy an image or empty the clipboard, then run the same command again. With no text on the clipboard, `v2.txt` should now be in A, B should be empty, and a notice should say that the clipboard held no text, so `--paste` was skipped.
7. Run `delgui --combine v1.txt v2.txt`. A result band should be present, holding the text of `v1.txt`, and the diff should offer a take control for the `version` line of B. Close the window. It should not ask anything, because nothing was taken yet.
8. Run `delgui --watch v1.txt v2.txt`. Both panel headers should say **following**. In a second terminal run `printf 'shared line\nversion 2b\n' > "$cli_dir/v2.txt"` and check that the diff updates by itself.
9. Give the merge flag too few files: `delgui --mergetool v1.txt v2.txt; echo "exit=$?"`. The terminal should say that `--mergetool` needs exactly four files, name them as BASE LOCAL REMOTE MERGED, and report exit status 2.

**Evidence to keep.** For each launch, record which panel received which input and where the error appeared, in the terminal or in the window. Note any launch that opened a window without saying that part of the command line was ignored.
