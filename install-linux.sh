#!/usr/bin/env bash
# Build and install the Linux port of QUANT for the current user.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PREFIX="${PREFIX:-$HOME/.local/lib/quant}"
BIN_DIR="${BIN_DIR:-$HOME/.local/bin}"
APPS_DIR="${APPS_DIR:-$HOME/.local/share/applications}"
ICON_DIR="${ICON_DIR:-$HOME/.local/share/icons}"
MODEL_URL="https://github.com/danielgatis/rembg/releases/download/v0.0.0/u2netp.onnx"
MODEL_SHA="309c8469258dda742793dce0ebea8e6dd393174f89934733ecc8b14c76f4ddd8"

cd "$ROOT"
cargo build --release --bin QUANT --locked

mkdir -p "$PREFIX/tools" "$BIN_DIR" "$APPS_DIR" "$ICON_DIR"
install -m 0755 "$ROOT/target/release/QUANT" "$PREFIX/QUANT"

if [[ ! -f "$ROOT/tools/u2netp.onnx" ]]; then
  echo "Downloading u2netp.onnx..."
  curl -L --fail --silent --show-error -o "$ROOT/tools/u2netp.onnx" "$MODEL_URL"
fi
if ! echo "$MODEL_SHA  $ROOT/tools/u2netp.onnx" | sha256sum -c - >/dev/null; then
  echo "u2netp.onnx checksum mismatch" >&2
  exit 1
fi
install -m 0644 "$ROOT/tools/u2netp.onnx" "$PREFIX/tools/u2netp.onnx"

ln -sfn "$PREFIX/QUANT" "$BIN_DIR/QUANT"
install -m 0644 "$ROOT/tray.png" "$ICON_DIR/quant.png"
cat > "$APPS_DIR/quant.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=QUANT
Comment=Record game clips, translate on-screen text, connect your phone
Exec=$PREFIX/QUANT
Icon=$ICON_DIR/quant.png
Terminal=false
Categories=Utility;AudioVideo;Graphics;
StartupWMClass=quant
EOF

echo "Installed QUANT to $PREFIX/QUANT"
echo "Run: QUANT  (make sure $BIN_DIR is in PATH)"
