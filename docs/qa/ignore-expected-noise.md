# Ignore the noise a generator adds

**Task.** Two nightly configuration dumps differ in their timestamp, build number, blank lines and line endings every time. Find out whether anything else changed, and make sure the window never lets you mistake "the same apart from what I ignored" for "the same".

**Set up.** Create the two dumps. Tuesday's has Windows line endings, one extra blank line, a new timestamp and build number, and one real change.

```sh
noise_dir=$(mktemp -d "${TMPDIR:-/tmp}/delgui-noise.XXXXXX")
printf '# generated 2026-11-24T08:15:02Z\nbuild=4117\nhost=alpha\n\nmode=active\nlimit=20\n' \
  > "$noise_dir/monday.conf"
printf '# generated 2026-11-25T08:15:07Z\r\nbuild=4131\r\nhost=alpha\r\n\r\n\r\nmode=active\r\nlimit=25\r\n' \
  > "$noise_dir/tuesday.conf"
delgui "$noise_dir/monday.conf" "$noise_dir/tuesday.conf"
```

Note your current preferences so you can restore them. In **Settings → differences**, start with **Differences only**, **Exact** whitespace, both ignore checkboxes off and an empty **Ignore lines matching** field.

## Walkthrough

1. Read the first comparison. Every line of Monday's dump should be marked as changed and the navigation should report a single difference, because every line ending differs.
2. Turn on **Ignore Windows line endings**. Three differences should remain: the timestamp and build number together, the extra blank line, and the limit. Beside the difference count, look for the words *ignoring line endings*.
3. Turn on **Ignore blank lines**. Two differences should remain, and the note beside the count should now name blank lines and line endings.
4. Type `^(# generated|build=)` into **Ignore lines matching** and press Tab to leave the field. The pattern applies when you leave the field. One difference should remain, `limit=20` becoming `limit=25`, and the note should also name matching lines.
5. Replace the pattern with a single `[` and leave the field. Git refuses an invalid pattern, so an error banner should report that `git diff` failed and include Git's own message. The previous diff should stay on screen, marked as failed with the Compare chord offered for a retry. Put the working pattern back and check that the single difference returns. Record whether the banner cleared by itself or had to be dismissed.
6. Choose **Copy diff** and paste into a scratch note. The pasted diff should contain one hunk, the limit change, with both panel names in its header.
7. In B's editor, change `limit=25` to `limit=20` and pause. The message should say the two panels are identical and, in the same sentence, what is being ignored.
8. Choose **Combine…** and start the result from A. Ignoring is switched off while a result is built, so the diff should again show the line-ending and timestamp differences as takeable, and Settings should say under **differences** that these options are off for now. Open the result's **⋯** menu, choose **Remove the result panel**, and confirm. The identical-pair message from step 7 should return, with its note about what is ignored.
9. Restore the preferences you noted, close the window and remove `$noise_dir`.

**Evidence to keep.** Record the difference count and the wording beside it after each of steps 1 to 4, the error text from step 5, and the identical-pair sentence from step 7. Note any state in which an ignore was active and nothing on screen said so.
