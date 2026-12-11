# Compare two notes from the clipboard

**Task.** Two messages give different delivery instructions. Find out what changed, copy the comparison into a scratch note, then correct the second message so the two agree.

**Set up.** Start `delgui` without arguments. Have a blank text editor available for the scratch note. Use ordinary paste into the panel editors. The two messages are:

- Original: `Send the draft to Priya on Tuesday.`
- Revision: `Send the draft to Priya on Thursday.`

## Walkthrough

1. Start at the empty window. Locate the two places to put text and the action that compares them. Open the keyboard shortcuts from the welcome area, find the comparison shortcut, and dismiss the overlay with Escape. Both editors should be available again.
2. Paste the original into A and the revision into B. Before comparing, identify which panel is the baseline. Choose **Compare**. Read the result aloud as an edit to the original. It should say that Thursday replaces Tuesday and that the recipient stays Priya.
3. Choose **Copy diff** and paste into the scratch note. Check that the pasted comparison contains both weekdays. This is the text you would send to someone who cannot see the window.
4. In B, replace `Thursday` with `Tuesday` and pause. Look for the comparison to update to an identical pair. Both source messages should still be available to edit.
5. Close the window. At the unsaved-content prompt choose **Keep working** and check the two notes again. Close a second time and choose **Discard and quit** to finish with the disposable inputs.

**Evidence to keep.** Record what first indicated the direction of the change, what actually landed in the scratch note, and how you knew the corrected pair matched.
