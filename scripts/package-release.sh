#!/bin/bash
# Package a standalone Vector Protocol release archive for macOS (.dmg) or Linux (.tar.gz).
#
# Usage:
#   scripts/package-release.sh <version> <target>
#
# Examples:
#   scripts/package-release.sh v1.0.0 macos-arm64
#   scripts/package-release.sh v1.0.0 linux-x86_64
set -euo pipefail

if [ $# -lt 2 ]; then
    echo "usage: $0 <version> <target>" >&2
    exit 1
fi

version="$1"
target="$2"
root="$(cd "$(dirname "$0")/.." && pwd)"
dist="$root/dist"
gen="$root/assets/generated"
name="Vector-Protocol-${version}-${target}"

mkdir -p "$dist"

echo "==> Forging clean-room procedural assets..."
cargo run --release --manifest-path "$root/Cargo.toml" -p vp-forge -- --out "$gen"

echo "==> Building release binaries..."
cargo build --release --manifest-path "$root/Cargo.toml" \
    -p vp-viewer -p vp-arena -p vp-bots -p vp-forge

# Record a short deterministic Rules v13 sample replay so Watch Replay works immediately.
work_tmp="$(mktemp -d)"
botd_pid=""
cleanup() {
    if [ -n "$botd_pid" ]; then
        kill "$botd_pid" 2>/dev/null || true
    fi
    rm -rf "$work_tmp"
}
trap cleanup EXIT

sample_replay="$work_tmp/demo-bot-easy-vs-bot-hard-seed201.vpr"
echo "==> Recording sample Rules v13 replay..."
(
    cd "$root"
    ./target/release/vp-botd 127.0.0.1:18898 >"$work_tmp/botd.log" 2>&1 &
    botd_pid=$!
    for _ in $(seq 1 30); do
        if (exec 3<>/dev/tcp/127.0.0.1/18898) 2>/dev/null; then
            exec 3>&-
            break
        fi
        sleep 0.1
    done
    cat > "$work_tmp/cluster.toml" <<'TOML'
[defaults]
temperature = 0.6
max_tokens = 16384
retries = 1

[agents.bot-easy]
base_url = "http://127.0.0.1:18898/v1"
model = "bot-easy"

[agents.bot-hard]
base_url = "http://127.0.0.1:18898/v1"
model = "bot-hard"
TOML
    VP_CLUSTER_CONFIG="$work_tmp/cluster.toml" \
        ./target/release/vp-arena 201 --agent0 bot-easy --agent1 bot-hard \
        --max-windows 30 --record "$sample_replay" >/dev/null
    kill "$botd_pid" 2>/dev/null || true
)

write_quickstart() {
    local dest="$1"
    local kind="$2"
    if [ "$kind" = "macos" ]; then
        cat > "$dest" <<EOF
Vector Protocol ${version} (macOS)
==================================

INSTALL
1. Drag "Vector Protocol.app" into your Applications folder.
2. Because this open-source build is ad-hoc signed (not notarized by Apple),
   clear macOS quarantine once before opening:

     xattr -cr "/Applications/Vector Protocol.app"

3. Open "Vector Protocol" from Applications (or right-click -> Open).

PLAY IMMEDIATELY
- Click "Play" to play Human vs Bot or Bot vs Bot right out of the box.
- Click "Watch Replay" to watch the bundled demo match immediately.

CONNECT YOUR OWN LLMS
The app stores replays, console logs, and local config in:
  ~/Library/Application Support/Vector Protocol/

Create ~/Library/Application Support/Vector Protocol/config/cluster.local.toml
pointing at any OpenAI-compatible /v1 endpoint:

  [agents.my_llm]
  base_url = "http://127.0.0.1:8000/v1"
  model = "my-model-name"
  api_key = "optional-key"

CLI ACCESS
All CLI tools are bundled inside the app:
  "/Applications/Vector Protocol.app/Contents/MacOS/vp-arena" --help
  "/Applications/Vector Protocol.app/Contents/MacOS/vp-viewer" --help
  "/Applications/Vector Protocol.app/Contents/MacOS/vp-botd"

Source & docs: https://github.com/BobClawblaw/vector-protocol-open
License: Dual-licensed under MIT OR Apache-2.0.
EOF
    else
        cat > "$dest" <<EOF
Vector Protocol ${version} (Linux x86_64)
=========================================

QUICK START
1. Extract this archive anywhere you like.
2. Run the GUI launcher (Play vs Bots, LLM vs LLM, or Watch Replay):

     ./vp-play

   (or run ./play.sh)

RUNTIME REQUIREMENTS (LINUX)
Requires Vulkan or OpenGL GPU drivers and standard desktop libraries
(libasound2, libx11, libwayland-client, libxkbcommon, libudev).
On Debian/Ubuntu:
  sudo apt-get install -y libasound2 libx11-6 libxkbcommon0 libwayland-client0

CLI USAGE
  ./vp-botd &
  ./vp-arena 201 --agent0 bot-easy --agent1 bot-hard --verify --record replays/seed201.vpr
  ./vp-viewer replays/seed201.vpr --director --planet earth

CONNECT YOUR OWN LLMS
Copy config/cluster.toml to config/cluster.local.toml and point agents at any
OpenAI-compatible /v1 endpoint:

  [agents.my_llm]
  base_url = "http://127.0.0.1:8000/v1"
  model = "my-model-name"
  api_key = "optional-key"

Source & docs: https://github.com/BobClawblaw/vector-protocol-open
License: Dual-licensed under MIT OR Apache-2.0.
EOF
    fi
}

case "$target" in
    macos-*)
        echo "==> Building Vector Protocol.app..."
        VP_VERSION="$version" VP_SKIP_BUILD=1 VP_SAMPLE_REPLAY="$sample_replay" \
            "$root/scripts/make-app.sh"

        stage="$work_tmp/dmg"
        mkdir -p "$stage"
        cp -cR "$root/target/Vector Protocol.app" "$stage/Vector Protocol.app" 2>/dev/null \
            || cp -R "$root/target/Vector Protocol.app" "$stage/Vector Protocol.app"
        ln -s /Applications "$stage/Applications"
        write_quickstart "$stage/QUICKSTART.txt" "macos"
        cp "$root/LICENSE-MIT" "$root/LICENSE-APACHE" "$stage/"

        dmg="$dist/${name}.dmg"
        rm -f "$dmg"
        echo "==> Creating $dmg..."
        hdiutil create \
            -volname "Vector Protocol ${version}" \
            -srcfolder "$stage" \
            -ov \
            -format UDZO \
            "$dmg"
        echo "==> Created $dmg ($(du -h "$dmg" | cut -f1))"
        ;;
    linux-*)
        stage="$work_tmp/$name"
        mkdir -p "$stage/assets" "$stage/config" "$stage/replays"
        for b in vp-play vp-viewer vp-arena vp-botd vp-forge; do
            cp "$root/target/release/$b" "$stage/"
            chmod +x "$stage/$b"
        done
        cp -R "$gen" "$stage/assets/generated"
        cp "$root/config/cluster.toml" "$stage/config/cluster.toml"
        cp "$sample_replay" "$stage/replays/"
        cp "$root/LICENSE-MIT" "$root/LICENSE-APACHE" "$stage/"
        write_quickstart "$stage/QUICKSTART.txt" "linux"
        cat > "$stage/play.sh" <<'SH'
#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
exec ./vp-play "$@"
SH
        chmod +x "$stage/play.sh"

        tarball="$dist/${name}.tar.gz"
        rm -f "$tarball"
        echo "==> Creating $tarball..."
        tar -C "$work_tmp" -czf "$tarball" "$name"
        echo "==> Created $tarball ($(du -h "$tarball" | cut -f1))"
        ;;
    *)
        echo "unsupported target: $target (expected macos-* or linux-*)" >&2
        exit 1
        ;;
esac
