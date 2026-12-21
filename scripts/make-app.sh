#!/bin/zsh
# Build Kerang.app + Kerang-<version>-<arch>.dmg for macOS.
#
#   scripts/make-app.sh
#
# Produces (in app/dist):
#   Kerang.app                      self-contained bundle
#   Kerang-0.1.0-arm64.dmg          installer image (drag to /Applications)
#
# What's inside Kerang.app/Contents:
#   MacOS/kerang                        release binary (UI embedded via include_dir)
#   Resources/llama/bin/llama-server    bundled inference server
#   Resources/llama/lib/*.dylib         its private dylibs (llama.cpp, ggml,
#                                       openssl, libomp) with rewritten @rpath
#   Resources/AppIcon.icns
#   Info.plist
#
# The model (~/Library/Application Support/Kerang/models) is NOT bundled; the
# app's download manager fetches + sha256-verifies it on first run.
set -euo pipefail
cd "$(dirname "$0")/.."

APP_NAME="Kerang"
VERSION="0.1.0"
ARCH="$(uname -m)"
DIST="dist"
APP="$DIST/$APP_NAME.app"
CONTENTS="$APP/Contents"
LLAMA_DST="$CONTENTS/Resources/llama"
LLAMA_BIN_SRC="${KERANG_LLAMA_SERVER_SRC:-/opt/homebrew/bin/llama-server}"
LLAMA_REAL="$(readlink -f "$LLAMA_BIN_SRC" 2>/dev/null || echo "$LLAMA_BIN_SRC")"
LLAMA_PREFIX="$(cd "$(dirname "$LLAMA_REAL")/.." && pwd)"   # …/Cellar/llama.cpp/<ver>
BREW_OPT="/opt/homebrew/opt"

export PATH="$HOME/.cargo/bin:$PATH"

echo "==> cargo build --release"
cargo build --release

echo "==> staging $APP"
rm -rf "$APP"
mkdir -p "$CONTENTS/MacOS" "$CONTENTS/Resources" "$LLAMA_DST/bin" "$LLAMA_DST/lib"
cp target/release/kerang "$CONTENTS/MacOS/kerang"
chmod +x "$CONTENTS/MacOS/kerang"

echo "==> icon"
ICONSET_TMP="$(mktemp -d)"
python3 scripts/make-icon.py "$CONTENTS/Resources/AppIcon.icns" >/dev/null

echo "==> bundling llama-server + dylibs"
cp "$LLAMA_REAL" "$LLAMA_DST/bin/llama-server"
chmod +x "$LLAMA_DST/bin/llama-server"

copy_lib() { # src dstname
  cp -L "$1" "$LLAMA_DST/lib/$2"
}
copy_lib "$LLAMA_PREFIX/lib/libllama-server-impl.dylib" libllama-server-impl.dylib
copy_lib "$LLAMA_PREFIX/lib/libllama-common.0.dylib"    libllama-common.0.dylib
copy_lib "$LLAMA_PREFIX/lib/libmtmd.0.dylib"            libmtmd.0.dylib
copy_lib "$LLAMA_PREFIX/lib/libllama.0.dylib"           libllama.0.dylib
copy_lib "$BREW_OPT/ggml/lib/libggml.0.dylib"           libggml.0.dylib
copy_lib "$BREW_OPT/ggml/lib/libggml-base.0.dylib"      libggml-base.0.dylib
copy_lib "$BREW_OPT/openssl@4/lib/libssl.4.dylib"       libssl.4.dylib
copy_lib "$BREW_OPT/openssl@4/lib/libcrypto.4.dylib"    libcrypto.4.dylib
copy_lib "$BREW_OPT/libomp/lib/libomp.dylib"            libomp.dylib

# chmod so install_name_tool can rewrite the read-only Homebrew copies
chmod u+w "$LLAMA_DST/bin/llama-server" "$LLAMA_DST/lib/"*.dylib

retarget() { # mach-o file: rewrite Homebrew deps to @rpath, set dylib id
  local f="$1" is_dylib="$2"
  if [[ "$is_dylib" == 1 ]]; then
    install_name_tool -id "@rpath/$(basename "$f")" "$f" 2>/dev/null || true
  fi
  otool -L "$f" | tail -n +2 | awk '{print $1}' | while read -r dep; do
    case "$dep" in
      /opt/homebrew/*|/usr/local/*)
        install_name_tool -change "$dep" "@rpath/$(basename "$dep")" "$f" 2>/dev/null || true ;;
    esac
  done
  # every Mach-O gets the private lib dir on its rpath
  install_name_tool -add_rpath "@loader_path/../lib" "$f" 2>/dev/null || true
  # ad-hoc signature (required on arm64; install_name_tool invalidates the old one)
  codesign --force --sign - --timestamp=none "$f"
}
retarget "$LLAMA_DST/bin/llama-server" 0
for f in "$LLAMA_DST/lib/"*.dylib; do retarget "$f" 1; done

echo "==> Info.plist"
cat > "$CONTENTS/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>$APP_NAME</string>
  <key>CFBundleDisplayName</key><string>$APP_NAME</string>
  <key>CFBundleIdentifier</key><string>dev.ukung.kerang</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleExecutable</key><string>kerang</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSPrincipalClass</key><string>NSApplication</string>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
</dict>
</plist>
PLIST
printf 'APPL????' > "$CONTENTS/PkgInfo"

echo "==> codesign app bundle (ad-hoc)"
codesign --force --sign - --timestamp=none "$CONTENTS/MacOS/kerang"
codesign --force --sign - --timestamp=none --deep "$APP"
codesign --verify --deep --strict --verbose=1 "$APP"

echo "==> dmg"
DMG="$DIST/$APP_NAME-$VERSION-$ARCH.dmg"
STAGE="$(mktemp -d)"
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
rm -f "$DMG"
hdiutil create -volname "$APP_NAME $VERSION" -srcfolder "$STAGE" -ov -format UDZO -quiet "$DMG"
rm -rf "$STAGE"

echo
echo "built:"
ls -lh "$APP/Contents/MacOS/kerang" "$DMG" | awk '{print "  " $5 "\t" $9}'
echo "  bundle: $(du -sh "$APP" | cut -f1)  ($APP)"
echo
echo "install: open \"$DMG\"   (drag Kerang to Applications)"
