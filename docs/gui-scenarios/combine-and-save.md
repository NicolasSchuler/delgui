# Combine two versions and save a new file

You are preparing a rollout configuration. Take the proposed 45-second timeout, keep the current retry limit of 2, and turn on debug logging for the rollout. Save the result as `rollout.conf` beside the two source files.

## Setup

With the `delgui` build under review, Git, and delta available on `PATH`, create two disposable source files and open them together.

```sh
combine_dir=$(mktemp -d "${TMPDIR:-/tmp}/delgui-combine.XXXXXX")
cat > "$combine_dir/current.conf" <<'EOF'
region=eu-west
timeout_seconds=30
endpoint=internal
retries=2
format=json
log_level=info
EOF
sed -e 's/timeout_seconds=30/timeout_seconds=45/' -e 's/retries=2/retries=5/' \
  "$combine_dir/current.conf" > "$combine_dir/proposal.conf"
printf 'Fixture directory: %s\n' "$combine_dir"
delgui "$combine_dir/current.conf" "$combine_dir/proposal.conf"
```

## Walkthrough

1. Open **Combine…** and choose `current.conf` (panel A) as the starting point. The result should show the current settings and become the baseline. Select `proposal.conf` (panel B) to see two separate differences for the timeout and retries.
2. Click **Use B's version** on the timeout difference. After the comparison refreshes, the result should show `timeout_seconds=45`, and the retries difference should remain. Take the retries difference to try the proposal in full. The result should show `retries=5` and no differences from B.
3. Click **Undo** in the comparison strip. The result should return to `retries=2` and retain `timeout_seconds=45`. The retries difference should reappear.
4. In the result editor, change `log_level=info` to `log_level=debug`. The result should show your manual edit with the timeout and retry choices intact. B should still show `log_level=info`.
5. Click **Save**. The first save should open a destination picker. Choose `rollout.conf` inside the printed fixture directory. Look for the saved filename, then close the window and verify the file on disk.

## Completion

`rollout.conf` should contain exactly these lines, with a final newline. Both source files should still match the setup.

```text
region=eu-west
timeout_seconds=45
endpoint=internal
retries=2
format=json
log_level=debug
```

Capture the result and the remaining retries difference just after Undo, then record the save destination and disk check. Note any step where the controls or their effect were hard to identify.
