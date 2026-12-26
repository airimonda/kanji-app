#!/bin/sh
# Called by Xcode: builds the Rust core for the device being built for.
set -e
case "$PLATFORM_NAME" in
  macosx) target=aarch64-apple-darwin ;;
  iphoneos) target=aarch64-apple-ios ;;
  iphonesimulator) target=aarch64-apple-ios-sim ;;
  *) echo "error: no Rust target for $PLATFORM_NAME"; exit 1 ;;
esac
rustup="/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin"
# Not Xcode's PATH: its bare clang finds no system headers.
system=/usr/bin:/bin:/usr/sbin:/sbin
# Any Rust can build for this Mac; the iPhone needs one from rustup.
if [ "$PLATFORM_NAME" = macosx ]; then
  export PATH="/opt/homebrew/bin:$rustup:$system"
else
  export PATH="$rustup:/opt/homebrew/bin:$system"
fi
if ! rustc --print target-libdir --target "$target" 2>/dev/null | xargs test -d; then
  echo "error: Rust can't build for $target yet. Run: rustup target add $target"
  exit 1
fi
cd "$SRCROOT/.."
# Xcode's variables point C builds at the wrong SDK for build scripts.
env -i HOME="$HOME" PATH="$PATH" \
  MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-14.0}" \
  IPHONEOS_DEPLOYMENT_TARGET="${IPHONEOS_DEPLOYMENT_TARGET:-17.0}" \
  cargo build --release --lib --target "$target"
mkdir -p "$BUILT_PRODUCTS_DIR"
cp "target/$target/release/libkanji_app.a" "$BUILT_PRODUCTS_DIR/"
