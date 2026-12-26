#!/usr/bin/env python3
"""Export your own WaniKani progress (API v2) to JSON files.

Run this on your own computer before your subscription ends:

    python3 export_wanikani.py                  # asks for the token (hidden)
    WANIKANI_TOKEN=... python3 export_wanikani.py --out ~/wanikani-export

Make a read-only token at WaniKani > Settings > API Tokens (leave every
permission box unticked). The token is only read from the prompt or the
WANIKANI_TOKEN environment variable. It is never written to disk.

What gets saved (your own data):
  user.json                  level and subscription info
  assignments.json           SRS stage and next review time for every item
  review_statistics.json     right/wrong counts and streaks
  level_progressions.json    when you started/passed each level
  resets.json                level resets
  study_materials.json       your own notes and synonyms
  spaced_repetition_systems.json   stage interval tables
  subjects.json              slim id map: type, level, characters, readings,
                             component ids. No WaniKani meanings, mnemonics,
                             radical names or lesson text are saved.
  manifest.json              counts and export time

Only the Python standard library is used.
"""
import argparse
import datetime as dt
import getpass
import json
import os
import pathlib
import sys
import time
import urllib.error
import urllib.request

API_BASE = os.environ.get("WK_API_BASE", "https://api.wanikani.com/v2/")
REVISION = "20170710"

COLLECTIONS = [
    "assignments",
    "review_statistics",
    "level_progressions",
    "resets",
    "study_materials",
    "spaced_repetition_systems",
]


def request(url, token):
    req = urllib.request.Request(
        url,
        headers={
            "Authorization": f"Bearer {token}",
            "Wanikani-Revision": REVISION,
            "Accept": "application/json",
            "User-Agent": "kanji-app-export/1.0",
        },
    )
    for attempt in range(8):
        try:
            with urllib.request.urlopen(req, timeout=60) as resp:
                return json.load(resp)
        except urllib.error.HTTPError as e:
            if e.code == 401:
                sys.exit("WaniKani says the token is not valid (401). Check it and try again.")
            if e.code == 429:
                reset = e.headers.get("RateLimit-Reset")
                wait = max(1, int(reset) - int(time.time()) + 1) if reset else 10
                print(f"  rate limited, waiting {wait}s ...", file=sys.stderr)
                time.sleep(min(wait, 65))
                continue
            if e.code >= 500 and attempt < 7:
                time.sleep(2 * (attempt + 1))
                continue
            raise
        except urllib.error.URLError:
            if attempt < 7:
                time.sleep(2 * (attempt + 1))
                continue
            raise
    sys.exit(f"Gave up after repeated errors on {url}")


def collect(path, token, query=""):
    url = API_BASE + path + query
    items = []
    while url:
        page = request(url, token)
        items.extend(page.get("data", []))
        url = (page.get("pages") or {}).get("next_url")
        print(f"  {path}: {len(items)} / {page.get('total_count', '?')}", file=sys.stderr)
    return items


def slim_subject(s):
    d = s.get("data", {})
    out = {
        "id": s["id"],
        "object": s["object"],
        "level": d.get("level"),
        "characters": d.get("characters"),
        "hidden_at": d.get("hidden_at"),
    }
    if s["object"] in ("kanji", "vocabulary", "kana_vocabulary"):
        out["readings"] = [
            {"reading": r.get("reading"), "type": r.get("type"), "primary": r.get("primary"),
             "accepted": r.get("accepted_answer")}
            for r in d.get("readings", [])
        ]
    if s["object"] in ("kanji", "vocabulary"):
        out["component_subject_ids"] = d.get("component_subject_ids", [])
    if s["object"] == "radical" and not d.get("characters"):
        out["image_only"] = True
    return out


def main():
    ap = argparse.ArgumentParser(description="Export your WaniKani progress to JSON.")
    today = dt.date.today().strftime("%Y%m%d")
    ap.add_argument("--out", default=f"wanikani-export-{today}", help="output folder")
    args = ap.parse_args()

    token = os.environ.get("WANIKANI_TOKEN") or getpass.getpass("WaniKani API token (hidden): ")
    token = token.strip()
    if not token:
        sys.exit("No token given.")

    out = pathlib.Path(args.out).expanduser()
    out.mkdir(parents=True, exist_ok=True)

    print("Reading user ...", file=sys.stderr)
    user = request(API_BASE + "user", token).get("data", {})
    sub = user.get("subscription") or {}
    slim_user = {
        "level": user.get("level"),
        "started_at": user.get("started_at"),
        "current_vacation_started_at": user.get("current_vacation_started_at"),
        "subscription": sub,
    }
    (out / "user.json").write_text(json.dumps(slim_user, ensure_ascii=False, indent=1), "utf-8")
    if sub.get("max_level_granted", 60) < 60:
        print("WARNING: your account only has access up to level "
              f"{sub.get('max_level_granted')}. Items above that may be missing.", file=sys.stderr)
    elif sub.get("period_ends_at"):
        print(f"Subscription period ends at {sub['period_ends_at']}.", file=sys.stderr)

    counts = {}
    for name in COLLECTIONS:
        print(f"Reading {name} ...", file=sys.stderr)
        data = collect(name, token)
        counts[name] = len(data)
        (out / f"{name}.json").write_text(json.dumps(data, ensure_ascii=False), "utf-8")

    print("Reading subjects (id map only) ...", file=sys.stderr)
    subjects = [slim_subject(s) for s in collect("subjects", token)]
    counts["subjects"] = len(subjects)
    (out / "subjects.json").write_text(json.dumps(subjects, ensure_ascii=False), "utf-8")

    manifest = {
        "format": "kanji-app-wanikani-export",
        "version": 1,
        "exported_at": dt.datetime.now(dt.timezone.utc).isoformat(),
        "wanikani_level": user.get("level"),
        "counts": counts,
    }
    (out / "manifest.json").write_text(json.dumps(manifest, indent=1), "utf-8")
    started = sum(1 for a in json.loads((out / "assignments.json").read_text("utf-8"))
                  if a.get("data", {}).get("started_at"))
    print(f"\nDone. Saved to {out.resolve()}")
    print(f"Level {user.get('level')}, {counts['assignments']} assignments "
          f"({started} started), {counts['review_statistics']} review stats, "
          f"{counts['study_materials']} notes.")


if __name__ == "__main__":
    main()
