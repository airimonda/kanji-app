#!/bin/bash
# Builds native/build/KanjiSky.apk: the Rust core, one Java activity and the
# dictionaries. No Gradle. Needs the Android SDK with an NDK, a JDK and the
# Rust from rustup; see README.md.
#   native/Android/build.sh             the APK
#   native/Android/build.sh install     and put it on the connected phone
#   native/Android/build.sh debug       a separate, inspectable test app
set -euo pipefail
cd "$(dirname "$0")/../.."
sdk="${ANDROID_HOME:-$HOME/Library/Android/sdk}"
export JAVA_HOME="${JAVA_HOME:-/opt/homebrew/opt/openjdk@21}"
export PATH="/opt/homebrew/opt/rustup/bin:$JAVA_HOME/bin:$PATH"
tools="$sdk/build-tools/36.0.0"
platform="$sdk/platforms/android-36/android.jar"
ndk=$(ls -d "$sdk"/ndk/* | sort -V | tail -1)
min=26
debug=()
name=KanjiSky
if [ "${1:-}" = debug ]; then
  debug=(--debug-mode --rename-manifest-package io.github.airimonda.kanjisky.debug)
  name=KanjiSky-debug
fi

seed="${KANJI_SEED:-native/build/seed.db}"
[ -f "$seed" ] || native/make-seed.sh

work=native/build/android
rm -rf "$work"
mkdir -p "$work/apk/lib" "$work/apk/assets" "$work/classes" "$work/res/drawable-nodpi"

# The core, for every phone since 2017.
bin="$ndk/toolchains/llvm/prebuilt/darwin-x86_64/bin"
build() { # Rust target, NDK compiler, folder in the APK
  local env=${1//-/_}
  local upper
  upper=$(echo "$env" | tr '[:lower:]' '[:upper:]')
  env "CC_$env=$bin/$2$min-clang" "AR_$env=$bin/llvm-ar" "CARGO_TARGET_${upper}_LINKER=$bin/$2$min-clang" \
    cargo rustc --release --lib --crate-type cdylib --target "$1"
  mkdir -p "$work/apk/lib/$3"
  "$bin/llvm-strip" -o "$work/apk/lib/$3/libkanji_app.so" "target/$1/release/libkanji_app.so"
}
build aarch64-linux-android aarch64-linux-android arm64-v8a
build armv7-linux-androideabi armv7a-linux-androideabi armeabi-v7a

cp "$seed" "$work/apk/assets/seed.db"
sips -Z 432 native/Assets.xcassets/AppIcon.appiconset/1024.png --out "$work/res/drawable-nodpi/icon_art.png" >/dev/null

# Every build gets a higher number, so it installs over the one before.
"$tools/aapt2" compile --dir native/Android/res -o "$work/res.zip"
"$tools/aapt2" compile --dir "$work/res" -o "$work/art.zip"
"$tools/aapt2" link -o "$work/base.apk" -I "$platform" --manifest native/Android/AndroidManifest.xml \
  --java "$work/gen" --min-sdk-version $min --target-sdk-version 36 \
  --version-code "$(($(date +%s) / 60))" --version-name 0.2 \
  ${debug[@]+"${debug[@]}"} "$work/res.zip" "$work/art.zip"
javac -nowarn --release 11 -classpath "$platform" -d "$work/classes" \
  $(find native/Android/src "$work/gen" -name '*.java')
"$tools/d8" --release --min-api $min --lib "$platform" --output "$work/apk" $(find "$work/classes" -name '*.class')

(cd "$work/apk" && zip -q -r ../base.apk classes.dex assets && zip -q -0 -r ../base.apk lib)
"$tools/zipalign" -P 16 -f 4 "$work/base.apk" "$work/aligned.apk"

# Android only updates an app signed with the same key, so keep this one safe.
# It stays out of the repository.
keys="$HOME/Library/Application Support/kanji-app/android"
if [ ! -f "$keys/release.keystore" ]; then
  mkdir -p "$keys"
  chmod 700 "$keys"
  (umask 077; openssl rand -hex 24 > "$keys/password")
  keytool -genkeypair -keystore "$keys/release.keystore" -storepass:file "$keys/password" \
    -alias kanjisky -keyalg RSA -keysize 3072 -validity 20000 -dname "CN=Kanji Sky" 2>/dev/null
  chmod 600 "$keys/release.keystore"
fi
apk="native/build/$name.apk"
"$tools/apksigner" sign --ks "$keys/release.keystore" --ks-pass "file:$keys/password" \
  --v4-signing-enabled false --out "$apk" "$work/aligned.apk"
"$tools/apksigner" verify "$apk"
ls -lh "$apk"
if [ "${1:-}" = install ]; then "$sdk/platform-tools/adb" install -r "$apk"; fi
