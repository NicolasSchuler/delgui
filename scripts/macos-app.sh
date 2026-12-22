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

if [ "$#" -ne 2 ]; then
    echo "usage: scripts/macos-app.sh <delgui binary> <delgui.app>" >&2
    exit 2
fi
binary=$1
app=${2%/}
if [ "${app%.app}" = "$app" ] || [ "$(basename -- "$app")" = ".app" ]; then
    echo "usage: scripts/macos-app.sh <delgui binary> <delgui.app>" >&2
    exit 2
fi
if [ "$(uname -s)" != Darwin ]; then
    echo "macos-app.sh: this needs the tools that come with macOS; run it on a Mac" >&2
    exit 1
fi
if [ ! -f "$binary" ] || [ ! -x "$binary" ]; then
    echo "macos-app.sh: $binary is not an executable file" >&2
    exit 1
fi
binary="$(cd -- "$(dirname -- "$binary")" && pwd -P)/$(basename -- "$binary")"

root="$(cd -- "$(dirname -- "$0")/.." && pwd -P)"
version=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' "$root/Cargo.toml")
# CFBundleVersion requires dotted numeric components (strip any -prerelease/+build).
bundle_version=${version%%[-+]*}
# A binary left over from another version would go out under this one's number.
built=$("$binary" --version)
if [ "$built" != "delgui $version" ]; then
    echo "macos-app.sh: $binary is \"$built\", but this checkout is $version; build it again" >&2
    exit 1
fi

# The old app is replaced only when the new one is complete, using a staging
# directory beside the target so the final move stays on the same filesystem.
parent=$(dirname -- "$app")
mkdir -p -- "$parent"
work=$(mktemp -d "$parent/.delgui-app.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
contents="$work/delgui.app/Contents"
mkdir -p -- "$contents/MacOS" "$contents/Resources" "$work/delgui.iconset"
install -m 755 -- "$binary" "$contents/MacOS/delgui"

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
    <string>$bundle_version</string>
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

xattr -cr "$work/delgui.app"
codesign --force --sign - "$work/delgui.app"
codesign --verify --strict "$work/delgui.app"

if [ -e "$app" ]; then
    mv -- "$app" "$work/previous.app"
fi
mv -- "$work/delgui.app" "$app"
echo "$app is delgui $version"
