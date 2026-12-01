#!/bin/bash
# Build "Vector Protocol.app", self-contained: the menu (vp-play), the arena,
# the viewer, the bot server and the asset forge in Contents/MacOS, and the
# procedural assets and tracked config in Contents/Resources
# (assets/generated, config/cluster.toml, and optional sample replays).
#
# At run time the app works in ~/Library/Application Support/Vector Protocol:
# replays/, console/ and config/cluster.local.toml (your endpoint addresses)
# live there; --install copies this checkout's cluster.local.toml there if it
# has none yet.
#
#   scripts/make-app.sh                 # builds target/Vector Protocol.app
#   scripts/make-app.sh --install       # and installs it in /Applications
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
app="$root/target/Vector Protocol.app"
gen="$root/assets/generated"

version="${VP_VERSION:-}"
if [ -z "$version" ]; then
    version="$(awk -F'"' '/^version = / {print $2; exit}' "$root/Cargo.toml")"
fi
version="${version#v}"
[ -n "$version" ] || version="1.0.0"

if [ ! -d "$gen/models" ]; then
    cargo run --release --manifest-path "$root/Cargo.toml" -p vp-forge -- --out "$gen"
fi

if [ "${VP_SKIP_BUILD:-0}" != "1" ]; then
    cargo build --release --manifest-path "$root/Cargo.toml" \
        -p vp-viewer -p vp-arena -p vp-bots -p vp-forge
fi

copy_tree() {
    cp -cR "$1" "$2" 2>/dev/null || cp -R "$1" "$2"
}

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources/assets" "$app/Contents/Resources/config"

for b in vp-play vp-arena vp-viewer vp-botd vp-forge; do
    cp "$root/target/release/$b" "$app/Contents/MacOS/"
done

res="$app/Contents/Resources"
copy_tree "$gen" "$res/assets/generated"
cp "$root/config/cluster.toml" "$res/config/cluster.toml"

if [ -n "${VP_SAMPLE_REPLAY:-}" ] && [ -f "$VP_SAMPLE_REPLAY" ]; then
    mkdir -p "$res/replays"
    cp "$VP_SAMPLE_REPLAY" "$res/replays/"
fi

# The icon: packaging/AppIcon.png (1024 px) at every size macOS asks for.
set_dir="$(mktemp -d)/AppIcon.iconset"
mkdir -p "$set_dir"
for s in 16 32 128 256 512; do
    sips -z $s $s "$root/packaging/AppIcon.png" --out "$set_dir/icon_${s}x${s}.png" >/dev/null
    d=$((s * 2))
    sips -z $d $d "$root/packaging/AppIcon.png" --out "$set_dir/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$set_dir" -o "$res/AppIcon.icns"
rm -rf "$(dirname "$set_dir")"

cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>Vector Protocol</string>
    <key>CFBundleDisplayName</key><string>Vector Protocol</string>
    <key>CFBundleIdentifier</key><string>dev.vectorprotocol.app</string>
    <key>CFBundleExecutable</key><string>vp-play</string>
    <key>CFBundleIconFile</key><string>AppIcon</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>${version}</string>
    <key>CFBundleVersion</key><string>$(git -C "$root" rev-list --count HEAD)</string>
    <key>LSMinimumSystemVersion</key><string>13.0</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSLocalNetworkUsageDescription</key>
    <string>Vector Protocol talks to the language models serving seats on your local network.</string>
</dict>
</plist>
EOF

identity="${VP_SIGN_IDENTITY:-}"
if [ -z "$identity" ]; then
    # untrusted self-signed identities are listed too (no -v)
    identity="$(security find-identity -p codesigning 2>/dev/null | awk -F'"' '/"/ {print $2; exit}' || true)"
fi
if [ -n "$identity" ]; then
    echo "signing with \"$identity\""
else
    echo "no code-signing identity: signing ad hoc (Local Network approval will not survive rebuilds)"
    identity="-"
fi
for b in vp-arena vp-viewer vp-botd vp-forge vp-play; do
    codesign --force --sign "$identity" --identifier "dev.vectorprotocol.$b" "$app/Contents/MacOS/$b"
done
codesign --force --sign "$identity" "$app"
codesign --verify --strict "$app"
echo "built $app ($(du -sh "$app" | cut -f1) apparent)"

if [ "${1:-}" = "--install" ]; then
    rm -rf "/Applications/Vector Protocol.app"
    copy_tree "$app" "/Applications/Vector Protocol.app"
    data="$HOME/Library/Application Support/Vector Protocol"
    mkdir -p "$data/config"
    if [ ! -e "$data/config/cluster.local.toml" ] && [ -f "$root/config/cluster.local.toml" ]; then
        cp "$root/config/cluster.local.toml" "$data/config/cluster.local.toml"
        echo "copied config/cluster.local.toml to $data/config"
    fi
    echo "installed /Applications/Vector Protocol.app"
fi
