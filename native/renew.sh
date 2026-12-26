#!/bin/bash
# Keeps the iPhone app alive with a free Apple account, whose installs stop
# opening after 7 days.
#   native/renew.sh on      check every hour from now on
#   native/renew.sh off     stop checking
#   native/renew.sh now     renew at once
#   native/renew.sh         one check; what launchd runs
# It builds only what is committed on `main`, in its own folder, and does so
# only when 3 days or less are left and the iPhone can be reached.
set -u
export PATH="/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin"
label=io.github.airimonda.kanjisky.renew
app=io.github.airimonda.kanjisky
dir="$HOME/Library/Application Support/KanjiSky-renew"
plist="$HOME/Library/LaunchAgents/$label.plist"
built="$dir/src/native/build/dd/Build/Products/Release-iphoneos/Kanji Sky.app"

expiry() { # seconds since 1970, or 0
  local at
  at=$(security cms -D -i "$1" 2>/dev/null | plutil -extract ExpirationDate raw - 2>/dev/null)
  date -j -u -f '%Y-%m-%dT%H:%M:%SZ' "$at" +%s 2>/dev/null || echo 0
}
notify() { osascript -e "display notification \"$1\" with title \"Kanji Sky on your iPhone\""; }

case "${1:-check}" in
  on)
    repo="$(cd "$(dirname "$0")/.." && pwd)"
    mkdir -p "$dir" "$HOME/Library/LaunchAgents"
    cp "$0" "$dir/renew.sh"
    echo "$repo" > "$dir/repo"
    # The app installed by hand counts as the last renewal.
    expiry "$repo/native/build/dd/Build/Products/Release-iphoneos/Kanji Sky.app/embedded.mobileprovision" > "$dir/expires"
    rm -f "$plist"
    plutil -create xml1 "$plist"
    plutil -insert Label -string "$label" "$plist"
    plutil -insert ProgramArguments -json '["/bin/bash"]' "$plist"
    plutil -insert ProgramArguments.1 -string "$dir/renew.sh" "$plist"
    plutil -insert ProcessType -string Background "$plist"
    plutil -insert RunAtLoad -bool true "$plist"
    plutil -insert StartInterval -integer 3600 "$plist"
    launchctl bootout "gui/$(id -u)/$label" 2>/dev/null
    launchctl bootstrap "gui/$(id -u)" "$plist" && echo "On. Log: $dir/renew.log"
    exit ;;
  off)
    launchctl bootout "gui/$(id -u)/$label" 2>/dev/null
    rm -f "$plist"
    echo "Off."
    exit ;;
  check | now) ;;
  *) echo "usage: renew.sh [on|off|now]"; exit 1 ;;
esac

[ -f "$dir/repo" ] || { echo "First run: native/renew.sh on"; exit 1; }
repo=$(cat "$dir/repo")
exec >> "$dir/renew.log" 2>&1
echo "=== $(date '+%F %T')"
lock="$dir/lock"
# A lock older than an hour is from a run that crashed.
[ -n "$(find "$lock" -maxdepth 0 -mmin +60 2>/dev/null)" ] && rmdir "$lock"
mkdir "$lock" 2>/dev/null || { echo "another run is busy"; exit 0; }
trap 'rmdir "$lock"' EXIT

left=$(( ($(cat "$dir/expires" 2>/dev/null || echo 0) - $(date +%s)) / 3600 ))
if [ "$left" -gt 72 ] && [ "${1:-}" != now ]; then
  echo "$left hours left, nothing to do"
  exit 0
fi

echo "$left hours left, renewing"
if ! xcrun devicectl list devices 2>/dev/null | grep physical | grep iPhone | grep -qE "available \(paired\)|connected"; then
  echo "iPhone not reachable"
  # Once a day in the last two days, not every hour.
  if [ "$left" -le 48 ] && [ "$(cat "$dir/told" 2>/dev/null)" != "$(date +%F)" ]; then
    date +%F > "$dir/told"
    notify "The app expires soon. Put your iPhone on the same Wi-Fi or plug it in."
  fi
  exit 0
fi

# Xcode reuses a profile until it expires, so drop this app's old ones.
for f in "$HOME/Library/Developer/Xcode/UserData/Provisioning Profiles"/*.mobileprovision; do
  [ -f "$f" ] || continue
  id=$(security cms -D -i "$f" 2>/dev/null | plutil -extract Entitlements.application-identifier raw - 2>/dev/null)
  [ "${id#*.}" = "$app" ] || continue
  [ $(( $(expiry "$f") - $(date +%s) )) -lt 518400 ] && rm -f "$f"
done

[ -d "$dir/src/.git" ] || git clone -q "$repo" "$dir/src" || exit 1
cd "$dir/src" && git fetch -q origin main && git checkout -q -f -B main origin/main || { echo "git failed"; exit 1; }
mkdir -p native/build
cp "$repo/native/Config/Local.xcconfig" native/Config/ && cp "$repo/native/build/seed.db" native/build/ || exit 1
if native/install.sh iphone; then
  expiry "$built/embedded.mobileprovision" > "$dir/expires"
  echo "installed $(git rev-parse --short HEAD), $(( ($(cat "$dir/expires") - $(date +%s)) / 3600 )) hours left"
elif [ "$left" -le 48 ] && [ "$(cat "$dir/told" 2>/dev/null)" != "$(date +%F)" ]; then
  date +%F > "$dir/told"
  notify "Renewing failed. Unlock your iPhone; details are in renew.log."
fi
