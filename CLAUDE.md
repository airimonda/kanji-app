# kanji-app: personal kanji and vocabulary SRS (Rust)

This is a handover for Claude Code. Read all of this file before changing code.

## Goal

A personal-use review app for kanji and vocabulary, written in Rust. It is for
one person (me), and runs as a native app on my Mac and my iPhone, which sync with each
other over the same Wi-Fi. It also still runs in a browser (`kanji serve`). I'm leaving WaniKani, so the app has to import my
WaniKani progress so every item keeps its stage and next review time. I'm
studying for JLPT N3, and vocabulary is my weak spot.

## Hard limits (do not break these)

- This is an original app, not a WaniKani clone. Never copy WaniKani's own
  content: no meanings lists, mnemonics, hints, radical names, lesson text,
  images, UI or branding. Never scrape wanikani.com.
- Meanings and readings come from the EDRDG dictionaries (KANJIDIC2, JMdict,
  KRADFILE). Component names come from KANJIDIC2 and our own list in
  `src/components.rs`, never from WaniKani. Mnemonics and example sentences are written by Claude
  (`src/llm.rs`, table `study_text`) with a prompt that forbids copying any course; my own
  mnemonics, notes and synonyms are typed in the app and are never overwritten.
- Exception, asked for by the owner (2026-12-31): Kanji Koohii member stories (`src/koohii.rs`, table
  `koohii`), CC BY-NC-SA. Always show the author. Never commit them or put them in the APK or seed. Never
  import the Heisig book text that such files also hold.
- Credit EDRDG in the README and the app footer: "This app uses the JMdict,
  KANJIDIC2 and KRADFILE dictionary files. These files are the property of the
  Electronic Dictionary Research and Development Group, and are used in
  conformance with the Group's licence (CC BY-SA 4.0)." Link
  https://www.edrdg.org/edrdg/licence.html
- The WaniKani API token is never stored in the repo, the database or logs.
- No subtitle/video reader. That idea was dropped.

## State (2026-12-26)

Milestones 1-7 are done, checked against the real dictionaries (219,569 words,
13,108 kanji) and the real export (1,113 items). From milestone 8,
`kanji backup` and the activity calendar exist; the Rust exporter is not started.
Levels, XP and badges were added after the milestones. The owner plans to open-source
this: never use WaniKani's level lists, colours or names for kinds of items.

UI design: a level is a constellation, a kanji is a star that gets brighter with its stage,
and a line is lit when both its kanji are at glow. JLPT levels are skies (a rough match, say so).
Every level has a meaning theme (`THEMES` in `src/course.rs`), sorted by hand.
Kanji on the sky stay hidden until tapped, so it never gets crowded. Dark only; rose = next step,
gold = learned for good; no emoji. Check phone width. Figures: names in `src/course.rs`, drawings in
`static/stars.js`, checked by `tests/stars.test.mjs`.

Imported words and kanji without a dictionary meaning are left out of study (`SHOWN` in
`src/items.rs`), never deleted; library search finds them, and adding a meaning brings them back.

| Path | Contents |
| --- | --- |
| `export/export_wanikani.py` | Python stdlib exporter for WaniKani progress. |
| `src/llm.rs` | Runs the owner's `claude` command to write mnemonics and sentences. |
| `src/koohii.rs` | Kanji Koohii stories: import, lookup; synced one way, with the clips. |
| `src/scene.rs`, `static/art.js` | Drawn scenes for kanji mnemonics: asking Claude, checking, storing; the part drawings. |
| `src/anchors.rs` | One fixed picture word per on'yomi, for mnemonics. |
| `src/voice.rs`, `voice/` | Speech clips by Kokoro: what is missing, storing, sending; the Python part. |
| `src/meaning.rs` | Checks typed meanings, generously and offline. |
| `src/main.rs` | CLI: import-dict, import-wanikani, add, add-kanji, serve, write, backup. |
| `src/db.rs` | SQLite schema, `open()`, meta helpers. |
| `src/dict.rs` | EDRDG importers, lookups and word search. |
| `src/items.rs` | Study items: due, grade, undo, lessons, add, list, edit. |
| `src/components.rs` | English names for components; fills in unnamed ones when the app starts. |
| `src/course.rs` | 72-level course built from the dictionaries; opening levels, unlocking words. |
| `src/game.rs` | XP, streak, badges, activity; derived from the review log, never stored. |
| `src/wanikani.rs` | Export import. Progress made in this app wins over a re-import. |
| `src/wanikani_api.rs` | The same import straight from the account, for Settings in the app. |
| `src/android.rs`, `native/Android/` | JNI functions, one Java activity and `build.sh` (no Gradle) for the APK. |
| `src/server.rs` | axum routes, access guard, settings, LAN key. |
| `src/sync.rs` | Change times (triggers), merging and messages for syncing two devices. |
| `src/ffi.rs` | C functions the Mac and iPhone apps call. |
| `native/` | Swift shells for both apps (XcodeGen), `install.sh`, `make-seed.sh`. |
| `src/srs.rs`, `src/kana.rs` | Stages, grading, answer checks; kana helpers, furigana. |
| `static/` | Browser UI, embedded in the binary (rebuild after editing). |
| `tests/` | `app.rs` (import + API), `dict_import.rs`, `romaji.test.mjs` and `stars.test.mjs` (node), `sync.rs` (two devices). |

## Suggested architecture

- One crate, library + binary `kanji` with `clap` subcommands:
  - `kanji import-dict --jmdict JMdict_e.gz --kanjidic kanjidic2.xml.gz --krad kradfile --krad kradfile2`
  - `kanji import-wanikani <export-folder>`
  - `kanji add <word>` (vocab from JMdict) and `kanji add-kanji <chars>`
  - `kanji serve [--port 7878] [--lan]`
  - optional later: `kanji export-wanikani` in Rust (ureq), same output as the Python script
- Web UI: `axum` + `tokio`, plain HTML/CSS/JS embedded with `include_str!`, JSON API.
  No Tauri, no JS build step; the native apps show the same pages in a web view. One `Mutex<rusqlite::Connection>` in app state is fine
  for a single user.
- `--lan` binds 0.0.0.0, prints `http://<lan-ip>:7878/?key=<random>`, and requires that
  key (query once, then a cookie). Without `--lan`, bind 127.0.0.1 only.
- Times are unix seconds (i64) in the database; the UI shows local time (Asia/Tokyo).

## Dictionary files (I download these; check edrdg.org for current links)

- JMdict, English only: `JMdict_e.gz` from https://www.edrdg.org/jmdict/edict_doc.html
- KANJIDIC2: `kanjidic2.xml.gz` from https://www.edrdg.org/wiki/index.php/KANJIDIC_Project
- KRADFILE: `kradzip.zip` from https://www.edrdg.org/krad/kradinf.html (unzip; `kradfile` and
  `kradfile2` are EUC-JP, which `dict.rs` already decodes)

Don't commit these files. Add them to `.gitignore`.

## Data model (already in `src/db.rs`)

- `jm_entry(seq, prio, json)`, `jm_form(form, seq, kana)`: JMdict. `prio` is a score from
  ke_pri/re_pri tags (news1/ichi1/spec1 = 3, gai1 = 2, *2 tags = 1).
- `kanji_dict(literal, grade, jlpt, freq, strokes, json)`: KANJIDIC2, json `{on, kun, nanori, meanings}`.
  Note: KANJIDIC2's `jlpt` is the old 1-4 scale, not N1-N5.
- `krad(kanji, components)`: space-separated components.
- `item`: my study items. `kind` is `component | kanji | vocab`. `meanings` and `readings`
  are JSON arrays of accepted answers. `mnemonic`, `note`, `context` are mine.
  `stage`, `available_at`, `unlocked_at`, `started_at`, `passed_at`, `burned_at`,
  right/wrong counters, `wk_subject_id` (unique), `source` (`wanikani | manual`).
  Unique on `(kind, characters, reading)` when characters isn't empty (image-only
  radicals have no characters, so they rely on `wk_subject_id`).
- `review_log`: one row per finished review (wrong counts, from/to stage).
- `meta`: key/value, for the WaniKani level at export time and level history JSON.

## SRS rules (already in `src/srs.rs`)

- Stages 0-9, same numbers as WaniKani so imports line up: 0 lesson, 1-4 spark,
  5-6 glow, 7 bright, 8 brilliant, 9 gold.
- Intervals after reaching a stage: 1: 4h, 2: 8h, 3: 1d, 4: 2d, 5: 1w, 6: 2w, 7: 30d, 8: 120d.
  Round the next review down to the hour.
- Grading: no wrong answers moves up one stage. Otherwise drop `ceil(wrong/2)` stages,
  doubled at stage 5 and above, never below 1. From stage 5, a clean late review also skips every
  wait already gone by, up to stage 8 (`grade_late`).
- One constellation after another (owner's wish, 2026-12-31): lessons and reviews put the kanji of the first
  level that isn't passed first, with any left dark in earlier levels (`wanted`, `sort_lessons` in
  `src/course.rs`). Those reviews come even after the daily cap. Words of these levels follow, then the next level.
  "Study this one now" on a level (`course::switch`, meta `study_level`, synced) makes it the one of now until it is passed.
- Lessons start with a picker (`lessonPicker`, `/api/lessons/waiting`): the next batch is picked already, other
  constellations are folded, and "All" or "Kanji" picks a whole one. The daily lesson limit is only a goal
  there: the owner wants to learn more on good days (2026-12-31). Picked lessons come in rounds of `lesson_batch`.
- `daily_review_limit` (default 50) caps reviews per day; the rest wait, shakiest first.
- Meaning check (generous): word forms, longer wordings, typos that aren't real words, every
  dictionary sense, and synonyms (glosses JMdict lists side by side) are all correct. A typo that
  is another real word ("night" for "light") is "close": shake the box, don't mark wrong.
  Reading check: exact in hiragana (katakana normalised).
- Vocab asks meaning and reading; kanji and components ask meaning only (the owner found kanji
  readings inefficient: words practise them). An item with no
  accepted answers (for example an imported radical I haven't named yet) is self-graded:
  show it, reveal, then I press "knew it" or "didn't".

## Claude (`src/llm.rs`)

- Optional: without `claude` in PATH everything else works. No API key in this app.
- Claude never checks answers (tried and dropped, the owner prefers a local check). See
  `src/meaning.rs`.
- A mnemonic is a hook line and one silly sentence. Two kinds of hook: the pieces of a compound with
  their readings, `week (しゅう) + end (まつ) = **weekend**` (the kana must add up, checked by code), or
  a sound, `**tuyo** (つよい) = **strong**`, in English or Tagalog (the owner speaks both), plus how the
  shape looks for a kanji. Sound jokes for long compounds felt forced, so those use the pieces.
  The owner found longer jokes hard to remember. `src/anchors.rs` fixes one word per on'yomi, the
  same on every card. Text without a hook line is from before that and is rewritten by `kanji write`.
- A kanji starts with its parts, because that is what helps the owner most:
  `person (亻) + tree (木) = **rest**`, a sentence in which the parts turn into the meaning, and then
  the sound hook. Code checks that the parts are in the kanji, cover all of it and have the same names
  as the component cards (`pieces`, `check_parts`). KRADFILE's stand-ins (化 for 亻) are replaced in `dict.rs`.
- The main mnemonic is ours: the parts and one line in which they turn into the meaning ("See it"), then the
  sound hook ("Hear it"). Only the most liked Kanji Koohii story is shown, in a closed drop-down: as main
  mnemonic or as a list they were too much (owner, 2026-12-31). Both lines are short and hold nothing striking
  except the parts, the sound thing and the meaning (`focus`). A word of one kanji shows that kanji's parts and
  line. A word of several kanji must be built from them (`unbuilt`); if its reading can't be divided (大人), it
  gets the pieces and a sound hook. Words in kana have only the sound.
- "See it" is a 3-second drawn scene (`scene` in app.js): the parts appear, become the kanji and act out the
  line. `static/art.js` has one drawing per part; Claude places them and draws the rest (`src/scene.rs`,
  `kanji draw`, table `scene`). Code lets only plain shapes through. A scene belongs to one sentence, so new
  text gets a new scene. Scenes sync like the Koohii stories, with a version in `meta`.
- KRADFILE's components overlap, so parts are also right when their strokes add up (`check_parts`).
- `kanji write --improve` rates every mnemonic (sound and link, 1 to 5) and rewrites those below 4.
  `--kind compound` does only words built from their kanji. Their stories hold nothing striking except the
  pieces and the meaning: the owner was confused by scissors in a story for 言い方 (`focus` in `JUDGE`).
- A word with a number or katakana beside its kanji (１０万, アメリカ人) is a compound (`items::compound`): it is
  built from its pieces and never shows the scene of its one kanji, which means something else.
- Words of several pieces have their own scene too (owner's wish, 2027-01-01), stored under the word. Below it,
  each kanji made of simpler ones (`inside`) opens to its own scene: the owner gets most out of those.
- The library also lists course kanji that aren't items yet, in grey after the items (`unopened` in `src/server.rs`);
  `#/kanji/可` shows such a card without storing anything.
- `export/export_scenes.mjs` writes all scenes as animated SVGs, for the public dataset airimonda/kanjisky-animations.
- No scene starts blank: a piece without a drawing in `static/art.js` shows its own scene as a little card (`cards`
  in `scene::of`). Judge new scenes strictly: whole people, no loose hands or heads, a few large things that touch.
  With neither, the piece itself is shown as text. After writing many kanji, look for such pieces and draw them.
- Each piece has its name under its picture. A name can choose another picture for the same shape (`OPEN` and
  `NAMED` in `static/art.js`: 阝 is a hill or a village), so picture and name agree. Pieces of words in kana are in
  there too, with their kana as the key.
- Example sentences keep to the JLPT level of their card (`course::jlpt`, by its hardest kanji): the prompt
  gives the grammar, code refuses kanji more than one level harder (`check_level`), and `kanji write --level` has existing ones
  rated and replaced. `leveled` remembers those found fine.
- Some kanji have an idiom at their level (`src/idiom.rs`, `kanji idioms`), folded on the card. They come from
  JMdict's id, yoji, proverb and exp entries, so none is invented; Claude picks common ones and writes the example.
  Each has lore (owner's wish): "Lore" only for a documented origin, else "Picture it". `src/lore.rs` holds the
  hand-checked ones, which go before Claude's.
- Three example sentences per kanji and word (`SENTENCES`); components only get a mnemonic.
- `kanji write` fills in missing text in batches; a lesson asks for its own if it is missing.
- Every draft is checked by code before it is saved: the item is in the sentence, read the right
  way, and every kanji has furigana. Bad drafts are tried again.
- Never hold the database lock while Claude is working. Tests use a fake `claude` script.

## Speech (`voice/`, `src/voice.rs`)

- Kokoro (open model, Apache 2.0) runs on the Mac and makes clips ahead of time; table `clip`, by text
  in hiragana (`voice::key`, and the same in `speak` in app.js). Clips sync to the iPhone, never back.
- The voice is `jf_alpha` (owner's choice, 2026-12-31; `VOICE` in `src/voice.rs`). A change of it makes every
  clip again.
- `voice/setup.sh` once, then `kanji voice`; the Mac app makes missing clips by itself. Without a clip
  the device's own voice reads.
- Kokoro garbles single words, so they are spoken in a carrier sentence and cut out. Readings are
  given, never guessed. Kokoro has no control of pitch accent: don't promise it is right.

## Native apps and sync (`native/`, `src/sync.rs`)

- Each app holds its own full database. The page talks to Rust through the `kanji://` scheme
  (`ffi.rs` calls the axum router directly); nothing listens on a port for that.
- The Mac app uses the same database as the `kanji` command. The iPhone starts from
  `native/build/seed.db`, which has only the dictionaries.
- Sync: the Mac listens (Bonjour `_kanjisky._tcp`), the iPhone dials. TLS with a secret shared by
  pairing (QR code), kept in both keychains. No cloud, no account, no cost: the owner chose this.
- Merge: per item, progress and edits apart, the newer one wins; every review is kept; deletes and
  undos travel. The first time two devices meet, the higher stage wins. New columns on `item` must be
  added to the lists at the top of `sync.rs`, and a changed message needs a new `VERSION`.
- Claude only runs on the Mac; the texts reach the iPhone with the next sync.
- Building for the iPhone needs the Rust from `rustup`; Homebrew's Rust can't. The Apple team is
  in the untracked `native/Config/Local.xcconfig`. Never commit it.
- A free Apple account's installs expire after 7 days: run `native/install.sh iphone` again.
  `native/renew.sh on` does it hourly by launchd when 3 days or less are left; it builds committed `main`.
- Debug builds take `KANJI_DB`, `KANJI_TEST_CODE` and `KANJI_TEST_PORT` for tests on copies.

## Android app (`native/Android/`)

- A web view asks for `https://localhost/…`; `shouldInterceptRequest` answers from the core. It gets no
  request bodies, so `api()` in app.js hands them over first (`KanjiAndroid.hold`, header `X-Kanji-Body`).
- Android's web view has no `speechSynthesis`: `KanjiAndroid.speak` uses the phone's voice.
- No sync, no Claude, no Kokoro clips there. The APK holds only the dictionaries (`make-seed.sh`), never
  the owner's items, texts or progress.
- The signing key lives outside the repo. Losing it means nobody can update without uninstalling.
- `build.sh debug` makes a separate app that `chrome://inspect` can open.
- The import in Settings (`/api/import-wanikani`) runs in the background; the page polls it. The token
  goes only to api.wanikani.com and is never stored. It works in every version of the app.

## WaniKani export format (from `export/export_wanikani.py`)

One folder with:
- `manifest.json`: `{format: "kanji-app-wanikani-export", version: 1, exported_at, wanikani_level, counts}`
- `user.json`: `{level, started_at, current_vacation_started_at, subscription}`
- `assignments.json`: raw API objects. Use `data.subject_id, subject_type, srs_stage,
  available_at, unlocked_at, started_at, passed_at, burned_at, hidden`. `subject_type` can be
  `radical, kanji, vocabulary, kana_vocabulary`.
- `review_statistics.json`: raw. `data.subject_id, meaning_correct, meaning_incorrect,
  reading_correct, reading_incorrect`.
- `study_materials.json`: raw, my own data. `data.subject_id, meaning_note, reading_note, meaning_synonyms`.
- `level_progressions.json`, `resets.json`, `spaced_repetition_systems.json`: raw, keep for history.
- `subjects.json`: slim list `{id, object, level, characters, hidden_at, readings?, component_subject_ids?, image_only?}`.
  `readings` items are `{reading, type, primary, accepted}`. No meanings or mnemonics on purpose.

## Import mapping (`kanji import-wanikani`)

For each assignment that isn't hidden:
1. Look up the subject by id. `radical` -> `component`, `kanji` -> `kanji`,
   `vocabulary` / `kana_vocabulary` -> `vocab`.
2. `characters` from the subject (empty for image-only radicals). `reading` for vocab is the
   primary reading.
3. Accepted readings: the subject's accepted readings plus, for kanji,
   `KanjiInfo::accepted_readings()`. Accepted meanings: KANJIDIC2 meanings (kanji) or
   `Entry::meanings(3)` from `best_entry(characters, primary reading)` (vocab), plus my
   `meaning_synonyms`. Components get only my synonyms.
4. `note` = my meaning_note and reading_note.
5. Stage and times copied as they are. Not started (`started_at` null) -> stage 0, in lessons.
   Burned -> stage 9, `available_at` null.
6. Upsert by `wk_subject_id`; if an item with the same `(kind, characters, reading)` exists,
   merge into it. Running the import twice must not create duplicates.
7. Copy review_statistics counters. Store level_progressions and the WaniKani level in `meta`.
8. Print a summary: items per kind, per stage group, reviews due now, anything unmatched
   in the dictionaries.

## Screens

- Home: reviews due now, lessons waiting, a 24-hour forecast of upcoming reviews, counts
  per stage group, WaniKani level at import.
- Lessons: batches of 5, show item, meanings, readings (vocab with furigana via `align_ruby`),
  components from KRADFILE, my mnemonic and note (editable), then a short quiz; finishing
  moves items to stage 1.
- Reviews: random order, meaning and reading asked separately, romaji typed in the reading box
  turns into hiragana as I type (write a small converter: n/nn, double consonants, ya/yu/yo
  combinations, `-` -> ー). Show right/close/wrong, let me add a synonym on a wrong answer, undo
  the last answer. Grade when both parts of an item are done.
- Items: search by characters, reading or meaning; filter by kind and stage; edit meanings,
  mnemonic, note; delete.
- Add: search JMdict for a word, pick the entry, add it as vocab with an optional example
  sentence; offer to add its kanji (and their components) as lessons too.
- Settings: lesson batch size, daily lesson limit.

## Milestones (do them in order, with tests at each step)

1. CLI skeleton with clap; `import-dict` on the real files. Check counts (about 200k JMdict
   entries, 13k kanji) and that 食べる, 日本語 and 一 look right.
2. `import-wanikani` against my real export folder; idempotent; summary printed.
3. Review API (`/api/summary`, `/api/reviews`, `/api/answer`, `/api/grade`) with tests for
   grading and stage times.
4. Web UI for home and reviews, with the romaji converter.
5. Lessons and the items screen.
6. Add-a-word from JMdict, plus kanji/components as lessons.
7. `--lan` mode with the key, then README with setup and the EDRDG credit.
8. Optional: Rust exporter, backup/restore of the database, review heatmap.

## Conventions

- `cargo fmt`, `cargo clippy -- -D warnings`, `cargo test` before each commit.
- Errors: `anyhow` in the binary, clear messages for missing dictionary files.
- Keep the database the single source of truth; the export folder is read-only input.
