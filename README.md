# kanji-app

A personal kanji and vocabulary review app. It runs on your Mac, opens in a
browser, and can be used from a phone on the same Wi-Fi.

## How it works

- **Levels.** All 2,136 jōyō kanji in 72 levels, grouped into N5 to N1, each
  with common words that use its kanji. Every level is a constellation and every
  kanji is a star in it. Stars get brighter with each stage, and a line lights up
  when both its kanji glow. Each level groups kanji by meaning, such
  as nature, travel or money, with the most common ones first. The grouping is
  this project's own, on top of the classes and frequencies in KANJIDIC2.
  The N5 to N1 labels are rough: no official list exists.
- **Stages.** Items climb from spark through glow, bright and brilliant to
  gold, with longer waits each time. When a kanji reaches glow, words made only
  of kanji you know move into your lessons. A level is passed when 90% of its
  kanji reach glow.
- **Rounds.** Reviews come in short rounds, shakiest items first, and at most 50
  a day (change it in settings). The rest wait. An item at glow or higher that you
  still know after a long delay skips the waits it has already sat out.
- **Readings in words.** A kanji card asks only its meaning. Its on'yomi and
  kun'yomi are practised in the words that use it.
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

   Or skip the folder: paste the token in the app under Settings > Import from WaniKani.

   Importing again is safe: it makes no duplicates, and items you have already
   reviewed in this app keep their progress here.

## Kanji Koohii stories (optional)

A kanji card can show the most liked story that members of [Kanji Koohii](https://kanji.koohii.com) shared, with
its author, in a closed list below the card's own mnemonic. The stories are
licensed CC BY-NC-SA, so they aren't in this repository or in any build, and are for non-commercial use only. `kanji import-koohii FILE` reads a CSV with one kanji per line that ends in
stories shaped like `;1) [[author](link)] 9-8-2006(135): text`. All other fields are ignored. The iPhone app
gets the stories with the next sync. `kanji import-koohii --remove` takes them out again.

## Use

| Command | What it does |
| --- | --- |
| `kanji serve` | Web app at http://127.0.0.1:7878, this Mac only |
| `kanji serve --lan` | Also reachable from your phone; open the printed address |
| `kanji serve --lan --new-key` | New key, signs out every device |
| `kanji add 食べる` | Add a word to lessons |
| `kanji add-kanji 食飲 --components` | Add kanji and their components |
| `kanji import-koohii FILE` | Show Kanji Koohii stories on kanji cards |
| `kanji write` | Have Claude write missing mnemonics and example sentences |
| `kanji write --level` | Replace example sentences that are harder than the JLPT level of their card |
| `kanji idioms` | Have Claude pick a common idiom from the dictionary for kanji that have one |
| `kanji draw` | Have Claude draw a 3-second scene for every kanji mnemonic that has none |
| `kanji backup FILE` | Copy the database to a new file |

The first time you use `--lan`, macOS may ask whether `kanji` can accept
incoming connections. Choose Allow, or the phone can't connect. It may ask again
after a rebuild.

`--lan` uses plain HTTP, so use it only on a network you trust.

The database is `~/Library/Application Support/kanji-app/kanji.db`. Use `--db FILE`
for another one. To restore a backup, stop the app, delete `kanji.db-wal` and
`kanji.db-shm` if they exist, and copy the backup over `kanji.db`.

## Natural speech (optional)

By default the device's own voice reads aloud. For a more natural one, `voice/setup.sh` installs
[Kokoro](https://huggingface.co/hexgrad/Kokoro-82M) (Apache 2.0, about 700 MB to download, needs
`brew install uv`). Then `kanji voice` makes a clip for every word, reading and example sentence, on
your Mac and offline. The iPhone app gets the clips with the next sync. Pitch accent isn't always right.

## Mac and iPhone apps

Two native apps with the same screens, which sync directly with each other on the same Wi-Fi. No
cloud and no account. Needs Xcode, `brew install xcodegen rustup` and an Apple ID in Xcode (free is enough).

1. Import the dictionaries (see Setup).
2. `rustup toolchain install stable --target aarch64-apple-ios --target aarch64-apple-ios-sim`
3. Put `DEVELOPMENT_TEAM = YOURTEAMID` in `native/Config/Local.xcconfig` (git ignores it). If Xcode
   says the app identifiers are taken, change `io.github.airimonda.kanjisky` in `native/project.yml`
   and `native/install.sh`.
4. `native/install.sh`, or only `native/install.sh mac` or `native/install.sh iphone`.
5. On the Mac choose Kanji Sky > Pair iPhone…, scan the code with the iPhone's Camera and tap the
   link. Allow local network access on both, and incoming connections if the Mac's firewall asks.

Reviews work offline on both. They merge when both apps are open on the same Wi-Fi: every review is
kept, and for the same item the latest result counts. The Mac app keeps syncing with its window closed,
until you quit it. With a free Apple account, run `native/install.sh iphone` again within 7 days;
your progress stays on the phone. Or run `native/renew.sh on` once: your Mac then renews it by
itself when the iPhone is near (`off` stops that).

## Android app

The same screens in one APK, for Android 8 and later. It holds its own database and doesn't sync with
the Mac. WaniKani progress comes in under Settings > Import from WaniKani, without a computer.
Words are read by the phone's own Japanese voice.

1. Import the dictionaries (see Setup).
2. `brew install rustup openjdk@21` and `brew install --cask android-commandlinetools`, then
   `rustup target add aarch64-linux-android armv7-linux-androideabi`.
3. With `sdkmanager --sdk_root="$HOME/Library/Android/sdk"` install `platform-tools`,
   `build-tools;36.0.0`, `platforms;android-36` and `ndk;28.2.13676358`.
4. `native/Android/build.sh` writes `native/build/KanjiSky.apk`. Open it on the phone and allow
   installing from that source, or run `native/Android/build.sh install` with the phone on USB.

The first build makes a signing key in `~/Library/Application Support/kanji-app/android`. Keep a copy:
only an APK signed with the same key installs over an older one, and uninstalling deletes your progress.

## Claude (optional)

If the [`claude` command](https://claude.com/claude-code) is installed and signed in, `kanji write`
writes a mnemonic for every item and three example sentences for every kanji and word. New items get
theirs during the lesson. This sends only the card to Anthropic, never your answers or progress, and
counts toward your own Claude plan. The
text is machine-written: a program checks that each sentence contains the item with the right
reading, but nobody has proofread it. Your own mnemonics and notes are kept separately.

## Development

```sh
cargo fmt && cargo clippy --all-targets -- -D warnings && cargo test
node --test tests/*.mjs
```

## Credits

This app uses the JMdict, KANJIDIC2 and KRADFILE dictionary files. These files
are the property of the Electronic Dictionary Research and Development Group,
and are used in conformance with the
[Group's licence](https://www.edrdg.org/edrdg/licence.html) (CC BY-SA 4.0).

The course levels are derived from KANJIDIC2 and JMdict. This project is not
affiliated with or endorsed by WaniKani or Tofugu, and contains none of their content.

The code is under the [MIT licence](LICENSE). The dictionary files are not included.
