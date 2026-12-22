#!/usr/bin/env bash
# Put a built delgui into an app bundle that Finder, the Dock and Spotlight can
# start.
#
# Usage: scripts/macos-app.sh <delgui binary> <delgui.app>
#
# The bundle is for the Mac that builds it. Its ad-hoc signature seals the
# contents but names nobody, and macOS blocks such an app once it has been
# downloaded. RELEASING.md lists what a download would need.

set -euo pipefail

if [ "$#" -ne 2 ] || [ "${2%.app}" = "$2" ]; then
    echo "usage: scripts/macos-app.sh <delgui binary> <delgui.app>" >&2
    exit 2
fi
binary=$1
app=$2
if [ "$(uname -s)" != Darwin ]; then
    echo "macos-app.sh: this needs the tools that come with macOS; run it on a Mac" >&2
    exit 1
fi

root="$(cd -- "$(dirname -- "$0")/.." && pwd -P)"
version=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' "$root/Cargo.toml")
# A binary left over from another version would go out under this one's number.
built=$("$binary" --version)
if [ "$built" != "delgui $version" ]; then
    echo "macos-app.sh: $binary is \"$built\", but this checkout is $version; build it again" >&2
    exit 1
fi

# The old app is replaced only when the new one is complete.
work=$(mktemp -d "${TMPDIR:-/tmp}/delgui-app.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
contents="$work/delgui.app/Contents"
mkdir -p "$contents/MacOS" "$contents/Resources" "$work/delgui.iconset"
cp "$binary" "$contents/MacOS/delgui"

cat >"$contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleExecutable</key>
    <string>delgui</string>
    <key>CFBundleIconFile</key>
    <string>delgui</string>
    <key>CFBundleIdentifier</key>
    <string>io.github.nicolasschuler.delgui</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>delgui</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>$version</string>
    <key>CFBundleVersion</key>
    <string>$version</string>
    <key>LSApplicationCategoryType</key>
    <string>public.app-category.developer-tools</string>
    <key>NSHighResolutionCapable</key>
    <true/>
</dict>
</plist>
EOF
plutil -lint -s "$contents/Info.plist"

# The ten images an icon set has. The artwork is 512 pixels wide, so only the
# last one is enlarged.
for size in 16 32 128 256 512; do
    for scale in 1 2; do
        image="icon_${size}x${size}"
        [ "$scale" = 1 ] || image="$image@2x"
        pixels=$((size * scale))
        sips -z "$pixels" "$pixels" "$root/docs/images/delgui-icon.png" \
            --out "$work/delgui.iconset/$image.png" >/dev/null
    done
done
iconutil -c icns -o "$contents/Resources/delgui.icns" "$work/delgui.iconset"

codesign --force --sign - "$work/delgui.app"
codesign --verify --strict "$work/delgui.app"

mkdir -p "$(dirname -- "$app")"
rm -rf "$app"
mv "$work/delgui.app" "$app"
echo "$app is delgui $version"
