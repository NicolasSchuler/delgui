# Read a long line in a narrow window

**Task.** While working beside another application, determine whether the new dispatch rule includes an order worth exactly €100. Make the diff readable at your usual text size and keep that reading setup for the next session.

**Set up.** Start `delgui` without arguments. Paste each of these single lines into its own panel, preserving the entire line. A is the old rule and B is the proposed one.

```text
allow_dispatch = order.is_paid and address.is_verified and warehouse.has_stock and carrier.is_available and order.total_eur > 100
```

```text
allow_dispatch = order.is_paid and address.is_verified and warehouse.has_stock and carrier.is_available and order.total_eur >= 100
```

## Walkthrough

1. Compare the rules in a wide window. Note the current theme, interface and diff sizes, and the **Side by side**, **Numbers** and **Wrap** selections. With side-by-side and numbers enabled, identify the single character that decides the answer.
2. Tile or resize the window to roughly 720 × 480 logical pixels. Increase **Diff size** in Settings and close the drawer. Try **Wrap** off, then on. While it is off, a note beside the difference counter should say how many changed lines are cut off, with a **Show in one column** button next to it. Use the keyboard to reach the view controls and toggle **Side by side** to read the change in a single column, where **Wrap** should be disabled and say why. Note how you reached the operator at the end in each layout and where keyboard focus was visible.
3. Choose a light or dark appearance different from the starting preference and leave the new text size and layout selected. Close Settings. The reviewer should still be able to read both operators and explain that exactly €100 becomes eligible when the other conditions hold.
4. Quit. Nothing should ask about the two pasted rules. Relaunch `delgui` without arguments. Check the selected layout, theme and diff size, and look at what is in panels A and B. The reading preferences should carry over and the editors should start empty.
5. Return the window and the preferences you changed to their starting values.

**Evidence to keep.** Capture the same changed operator at the wide and narrow sizes. Record the actual window sizes, the layout and text size you found usable, and what you found after relaunch.
