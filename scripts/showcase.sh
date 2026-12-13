#!/usr/bin/env bash
# Redraw the screenshots in docs/images/ from the real app, offscreen.
#
# egui_kittest renders each scene of crates/delgui/src/app/showcase.rs into a
# wgpu texture: no window opens, the desktop's focus is never taken, the
# clipboard is never read. What it draws follows the installed delta and fonts,
# so this is run by hand and never in CI, and every image is looked at before
# it is committed. CONTRIBUTING.md, "Updating screenshots", has the checklist.

set -euo pipefail
cd "$(dirname "$0")/.."

# The scenes draw the app as the platform they run on has it: ⌘ or Ctrl in every
# chord label, and that platform's interface font. The README shows the Mac.
if [ "$(uname -s)" != Darwin ]; then
    echo "showcase.sh: the screenshots show the macOS app; run this on a Mac" >&2
    exit 1
fi
command -v magick >/dev/null || { echo "showcase.sh: needs ImageMagick's magick" >&2; exit 1; }

# The scenes write only into DELGUI_SHOWCASE_DIR. docs/images/ is touched once
# every image exists, so a failed run leaves the committed ones as they were.
out=$(mktemp -d)
config=$(mktemp -d)
trap 'rm -rf "$out" "$config"' EXIT

# delta falls back to BAT_THEME for its syntax theme, and --no-gitconfig does
# not switch that off. Unset, every machine draws delta's own default; the
# scenes refuse to run with it set.
unset BAT_THEME
# The app keeps the user's git config out of the diff step, but not git's
# attributes: a user-level file ($XDG_CONFIG_HOME/git/attributes) or a system
# one with a wildcard diff driver (such as `* diff=...`) still matches the
# `/dev/fd/N` paths `git diff --no-index` sees and can rename the hunk headers
# the take controls are labelled with.
export XDG_CONFIG_HOME="$config" GIT_ATTR_NOSYSTEM=1

DELGUI_SHOWCASE_DIR="$out" cargo test -p delgui --bin delgui -- --ignored app::showcase::

names=(delgui delgui-light merge merge-light tutorial tutorial-light)
for name in "${names[@]}"; do
    [ -f "$out/$name.png" ] || {
        echo "showcase.sh: the scenes drew no $name.png; docs/images is unchanged" >&2
        exit 1
    }
done
mkdir -p "$out/compressed"
for name in "${names[@]}"; do
    magick "$out/$name.png" -strip "PNG8:$out/compressed/$name.png"
done
for name in "${names[@]}"; do
    png="docs/images/$name.png"
    mv "$out/compressed/$name.png" "$png"
    kb=$(( $(wc -c < "$png") / 1024 ))
    printf '%-28s %s  %d KB%s\n' "$png" "$(magick identify -format '%wx%h' "$png")" "$kb" \
        "$( [ "$kb" -le 250 ] || echo '  (over the 250 KB budget)' )"
done
