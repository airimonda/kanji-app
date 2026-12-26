#!/bin/sh
# native/build/seed.db: only the dictionaries from your own database, so a new
# phone doesn't have to import them. Nothing about you is copied.
set -e
cd "$(dirname "$0")/.."
from="${1:-$HOME/Library/Application Support/kanji-app/kanji.db}"
mkdir -p native/build
rm -f native/build/seed.db native/build/seed.part*
sqlite3 -readonly "$from" .schema | grep -v sqlite_sequence | \
  python3 -c 'import sys,re; s=sys.stdin.read(); print("\n".join(re.findall(r"CREATE (?:TABLE|INDEX)[^;]*?\b(?:jm_entry|jm_form|jm_form_idx|kanji_dict|krad)\b.*?;", s, re.S)))' | \
  sqlite3 native/build/seed.part
sqlite3 native/build/seed.part "ATTACH 'file:$from?mode=ro' AS d;
  INSERT INTO jm_entry SELECT * FROM d.jm_entry; INSERT INTO jm_form SELECT * FROM d.jm_form;
  INSERT INTO kanji_dict SELECT * FROM d.kanji_dict; INSERT INTO krad SELECT * FROM d.krad;" "VACUUM;"
mv native/build/seed.part native/build/seed.db
sqlite3 native/build/seed.db "SELECT name FROM sqlite_schema"
ls -lh native/build/seed.db
