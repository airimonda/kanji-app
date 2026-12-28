#!/bin/sh
# Builds Kanji Sky and installs it: on this Mac, on your iPhone, or both.
#   native/install.sh [mac|iphone]
# With a free Apple account the iPhone app stops opening after 7 days. Run this
# again before then; your progress stays on the phone.
set -e
cd "$(dirname "$0")"
what="${1:-both}"
[ -f Config/Local.xcconfig ] || { echo "First put DEVELOPMENT_TEAM = YOURTEAMID in native/Config/Local.xcconfig"; exit 1; }
[ -f build/seed.db ] || ./make-seed.sh
xcodegen generate --quiet
build() {
  xcodebuild -project KanjiSky.xcodeproj -scheme "$1" -configuration Release \
    -destination "$2" -allowProvisioningUpdates -derivedDataPath build/dd build \
    > "build/$1.log" 2>&1 || { grep -E "error:" "build/$1.log" | sort -u; echo "Full log: native/build/$1.log"; exit 1; }
}
if [ "$what" != iphone ]; then
  build KanjiMac 'generic/platform=macOS'
  if pgrep -qf "/Applications/Kanji Sky.app/"; then
    osascript -e 'quit app id "io.github.airimonda.kanjisky.mac"'; sleep 1
  fi
  ditto "build/dd/Build/Products/Release/Kanji Sky.app" "/Applications/Kanji Sky.app"
  # Xcode adds the build copy to the Mac's app list, where it shows up as a
  # second Kanji Sky. Take it off the list. That can take the installed app off
  # too, as both have the same bundle id, so add that one again.
  lsregister=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
  "$lsregister" -u "$(cd build/dd/Build/Products/Release && pwd -P)/Kanji Sky.app" > /dev/null 2>&1 || true
  "$lsregister" -f "/Applications/Kanji Sky.app" || true
  echo "Installed in /Applications."
fi
if [ "$what" != mac ]; then
  build KanjiPhone 'generic/platform=iOS'
  xcrun devicectl list devices --json-output build/devices.json > /dev/null
  phone=$(python3 -c '
import json
for d in json.load(open("build/devices.json"))["result"]["devices"]:
    h = d["hardwareProperties"]
    if h.get("deviceType") == "iPhone" and h.get("reality") == "physical" and d["connectionProperties"].get("pairingState") == "paired":
        print(d["identifier"]); break')
  [ -n "$phone" ] || { echo "No paired iPhone found. Connect it by cable and unlock it."; exit 1; }
  xcrun devicectl device install app --device "$phone" "build/dd/Build/Products/Release-iphoneos/Kanji Sky.app" > build/install.log 2>&1 \
    || { tail -5 build/install.log; exit 1; }
  echo "Installed on your iPhone."
fi
