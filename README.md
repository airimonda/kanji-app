# kanji-app

A personal kanji and vocabulary review app. It runs on your Mac, opens in a
browser, and can be used from a phone on the same Wi-Fi.

## How it works

- **Levels.** All 2,136 jōyō kanji in 72 levels and six tiers, from Seed
  (starter) to Forest (expert), each with common words that use its kanji.
  The order is worked out from KANJIDIC2 and JMdict, so it is this project's own.
  The N5 to N1 labels are rough: no official list exists.
- **Stages.** Items climb from apprentice through guru, master and enlightened to
  burned, with longer waits each time. When a kanji reaches guru, words made only
  of kanji you know move into your lessons. A level is passed when 90% of its
  kanji reach guru.
- **Rounds.** Reviews come in short rounds, shakiest items first.
- **Rewards.** XP, a daily goal, a streak that forgives one missed day, badges and
  an activity calendar.
- **Trouble spots.** Practise the items you miss most without changing their schedule.
- **Sound.** Words are read aloud with your device's own Japanese voice.

## Setup

1. Install Rust (`brew install rust`), then build:

   ```sh
   cargo build --release
   ```

   The program is `target/release/kanji`.

2. Download the dictionaries into `data/edrdg/` (ignored by git):

   ```sh
   mkdir -p data/edrdg && cd data/edrdg
   curl -fLO http://ftp.edrdg.org/pub/Nihongo/JMdict_e.gz
   curl -fLO http://www.edrdg.org/kanjidic/kanjidic2.xml.gz
   curl -fLO http://ftp.edrdg.org/pub/Nihongo/kradzip.zip
   unzip kradzip.zip -d krad
   cd ../..
   ```

3. Load them:

   ```sh
   target/release/kanji import-dict \
     --jmdict data/edrdg/JMdict_e.gz \
     --kanjidic data/edrdg/kanjidic2.xml.gz \
     --krad data/edrdg/krad/kradfile --krad data/edrdg/krad/kradfile2
   ```

4. Bring over WaniKani progress. The token is asked for with hidden input and
   is never saved:

   ```sh
   python3 export/export_wanikani.py
   target/release/kanji import-wanikani wanikani-export-YYYYMMDD
   ```

   Importing again is safe: it makes no duplicates, and items you have already
   reviewed in this app keep their progress here.

## Use

| Command | What it does |
| --- | --- |
| `kanji serve` | Web app at http://127.0.0.1:7878, this Mac only |
| `kanji serve --lan` | Also reachable from your phone; open the printed address |
| `kanji serve --lan --new-key` | New key, signs out every device |
| `kanji add 食べる` | Add a word to lessons |
| `kanji add-kanji 食飲 --components` | Add kanji and their components |
| `kanji backup FILE` | Copy the database to a new file |

The first time you use `--lan`, macOS may ask whether `kanji` can accept
incoming connections. Choose Allow, or the phone can't connect. It may ask again
after a rebuild.

`--lan` uses plain HTTP, so use it only on a network you trust.

The database is `~/Library/Application Support/kanji-app/kanji.db`. Use `--db FILE`
for another one. To restore a backup, stop the app, delete `kanji.db-wal` and
`kanji.db-shm` if they exist, and copy the backup over `kanji.db`.

## Development

```sh
cargo fmt && cargo clippy --all-targets -- -D warnings && cargo test
node --test tests/romaji.test.mjs
```

## Credits

This app uses the JMdict, KANJIDIC2 and KRADFILE dictionary files. These files
are the property of the Electronic Dictionary Research and Development Group,
and are used in conformance with the
[Group's licence](https://www.edrdg.org/edrdg/licence.html) (CC BY-SA 4.0).

The course levels are derived from KANJIDIC2 and JMdict. This project is not
affiliated with or endorsed by WaniKani or Tofugu, and contains none of their content.

The code is under the [MIT licence](LICENSE). The dictionary files are not included.
