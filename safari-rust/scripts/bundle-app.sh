#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

cargo build --offline --release --bin safari-rust

APP_DIR="$ROOT/target/bundle/SafariRust.app"
rm -rf "$APP_DIR"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources"

cp "$ROOT/target/x86_64-apple-darwin/release/safari-rust" "$APP_DIR/Contents/MacOS/safari-rust"
cp "$ROOT/Info.plist" "$APP_DIR/Contents/Info.plist"
if [ -f "$ROOT/assets/AppIcon.icns" ]; then
  cp "$ROOT/assets/AppIcon.icns" "$APP_DIR/Contents/Resources/AppIcon.icns"
fi
chmod +x "$APP_DIR/Contents/MacOS/safari-rust"

if command -v codesign >/dev/null 2>&1; then
  codesign --force --deep --sign - "$APP_DIR"
fi

echo "Bundled: $APP_DIR"
