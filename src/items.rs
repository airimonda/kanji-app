//! Study items: reading, adding, reviewing and editing them.

use crate::components;
use crate::dict::{self, Entry};
use crate::kana::{
    align_ruby, has_kanji, is_all_kana, is_kanji, is_katakana, norm_reading, RubyPart,
};
use crate::{course, idiom, koohii, llm, scene, srs};
use anyhow::{bail, Context, Result};
use rusqlite::functions::FunctionFlags;
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize)]
pub struct Item {
    pub id: i64,
    pub kind: String,
    pub characters: String,
    pub reading: String,
    pub meanings: Vec<String>,
    pub readings: Vec<String>,
    pub mnemonic: String,
    pub note: String,
    pub context: String,
    pub level: Option<i64>,
    pub stage: i64,
    pub available_at: Option<i64>,
    pub started_at: Option<i64>,
    pub passed_at: Option<i64>,
    pub burned_at: Option<i64>,
    pub meaning_correct: i64,
    pub meaning_incorrect: i64,
    pub reading_correct: i64,
    pub reading_incorrect: i64,
    pub wk_subject_id: Option<i64>,
    pub source: String,
}

impl Item {
    fn from_row(r: &Row) -> rusqlite::Result<Item> {
        let list = |name: &str| -> rusqlite::Result<Vec<String>> {
            Ok(serde_json::from_str(&r.get::<_, String>(name)?).unwrap_or_default())
        };
        Ok(Item {
            id: r.get("id")?,
            kind: r.get("kind")?,
            characters: r.get("characters")?,
            reading: r.get("reading")?,
            meanings: list("meanings")?,
            readings: list("readings")?,
            mnemonic: r.get("mnemonic")?,
            note: r.get("note")?,
            context: r.get("context")?,
            level: r.get("level")?,
            stage: r.get("stage")?,
            available_at: r.get("available_at")?,
            started_at: r.get("started_at")?,
            passed_at: r.get("passed_at")?,
            burned_at: r.get("burned_at")?,
            meaning_correct: r.get("meaning_correct")?,
            meaning_incorrect: r.get("meaning_incorrect")?,
            reading_correct: r.get("reading_correct")?,
            reading_incorrect: r.get("reading_incorrect")?,
            wk_subject_id: r.get("wk_subject_id")?,
            source: r.get("source")?,
        })
    }

    /// Only words ask for a reading: they practise the on'yomi and kun'yomi of
    /// their kanji in use, so a kanji card asks its meaning only. Typing the
    /// reading of a word already written in kana would be pointless.
    pub fn asks_reading(&self) -> bool {
        self.kind == "vocab" && !is_all_kana(&self.characters)
    }

    /// What a review asks. A part without accepted answers is self-graded.
    pub fn parts(&self) -> Vec<Part> {
        let mut out = vec![Part {
            part: "meaning",
            self_graded: self.meanings.is_empty(),
        }];
        if self.asks_reading() {
            out.push(Part {
                part: "reading",
                self_graded: self.readings.is_empty(),
            });
        }
        out
    }
}

#[derive(Debug, Serialize)]
pub struct Part {
    pub part: &'static str,
    pub self_graded: bool,
}

#[derive(Debug, Serialize)]
pub struct Related {
    pub characters: String,
    pub meanings: Vec<String>,
}

/// A kanji inside a word, with how its own parts make it.
#[derive(Debug, Serialize)]
pub struct Inside {
    pub characters: String,
    pub mnemonic: String,
    pub scene: Option<serde_json::Value>,
}

/// An item with everything the UI shows next to it.
#[derive(Debug, Serialize)]
pub struct ItemView {
    #[serde(flatten)]
    pub item: Item,
    pub stage_name: &'static str,
    pub ruby: Vec<RubyPart>,
    pub parts: Vec<Part>,
    pub components: Vec<Related>,
    pub kanji: Vec<Related>,
    /// The kanji of a word of several pieces that are made of parts themselves.
    pub inside: Vec<Inside>,
    /// Your words that use this kanji.
    pub words: Vec<Related>,
    /// KANJIDIC2 readings of a kanji: on'yomi in katakana, kun'yomi in hiragana.
    pub on: Vec<String>,
    pub kun: Vec<String>,
    /// Mnemonic and example sentence written by Claude.
    pub written: Option<llm::StudyText>,
    /// Mnemonic of the kanji in a word of one kanji.
    pub kanji_mnemonic: Option<String>,
    /// The most liked Kanji Koohii story of a kanji.
    pub koohii: Option<koohii::Story>,
    /// Its drawn scene, also in a word of one kanji.
    pub scene: Option<serde_json::Value>,
    pub idiom: Option<idiom::IdiomView>,
    /// The level its sentences are written for, such as N4.
    pub jlpt: &'static str,
}

/// Furigana for a word, or an empty list if it needs none or doesn't align.
pub fn ruby(word: &str, reading: &str) -> Vec<RubyPart> {
    if reading.is_empty() || !has_kanji(word) {
        return Vec::new();
    }
    align_ruby(word, reading).unwrap_or_default()
}

pub fn view(conn: &Connection, item: Item) -> Result<ItemView> {
    let mut parts_of = Vec::new();
    let mut kanji = Vec::new();
    let mut words = Vec::new();
    let (mut on, mut kun) = (Vec::new(), Vec::new());
    if item.kind == "kanji" {
        if let Some(info) = dict::kanji_info(conn, &item.characters)? {
            (on, kun) = (info.on, info.kun);
        }
        let mut st = conn.prepare_cached(
            "SELECT * FROM item WHERE kind = 'vocab' AND instr(characters, ?1) > 0
             ORDER BY stage = 0, length(characters), id LIMIT 5",
        )?;
        for i in st.query_map([&item.characters], Item::from_row)? {
            let i = i?;
            let characters = match i.reading.as_str() {
                "" => i.characters,
                reading => format!("{}（{reading}）", i.characters),
            };
            let meanings = i.meanings.into_iter().take(2).collect();
            words.push(Related {
                characters,
                meanings,
            });
        }
        for c in dict::components(conn, &item.characters)? {
            let mut meanings = match find(conn, "component", &c, "")? {
                Some(i) if !i.meanings.is_empty() => i.meanings,
                _ => components::names(conn, &c)?,
            };
            meanings.truncate(2);
            parts_of.push(Related {
                characters: c,
                meanings,
            });
        }
    }
    if item.kind == "vocab" {
        for c in kanji_in(&item.characters) {
            let meanings = match find(conn, "kanji", &c, "")? {
                Some(i) if !i.meanings.is_empty() => i.meanings,
                _ => dict::kanji_info(conn, &c)?
                    .map(|k| k.meanings)
                    .unwrap_or_default(),
            };
            kanji.push(Related {
                characters: c,
                meanings,
            });
        }
    }
    let kanji_mnemonic = match (item.kind.as_str(), kanji.as_slice()) {
        ("vocab", [k]) if !compound(&item.characters) => {
            match find(conn, "kanji", &k.characters, "")? {
                Some(k) => llm::text(conn, &k)?.map(|t| t.mnemonic),
                None => None,
            }
        }
        _ => None,
    };
    let mut inside = Vec::new();
    if item.kind == "vocab" && kanji_mnemonic.is_none() {
        for c in kanji_in(&item.characters) {
            let Some(k) = find(conn, "kanji", &c, "")? else {
                continue;
            };
            let Some(text) = llm::text(conn, &k)? else {
                continue;
            };
            if text.mnemonic.lines().next().unwrap_or("").contains(" + ") {
                inside.push(Inside {
                    scene: scene::for_item(conn, &k, None)?,
                    characters: c,
                    mnemonic: text.mnemonic,
                });
            }
        }
    }
    let koohii = if item.kind == "kanji" {
        koohii::best(conn, &item.characters)?
    } else {
        None
    };
    let scene = scene::for_item(conn, &item, kanji_mnemonic.as_deref())?;
    let ruby = if item.kind == "vocab" {
        ruby(&item.characters, &item.reading)
    } else {
        Vec::new()
    };
    Ok(ItemView {
        stage_name: srs::stage_name(item.stage),
        ruby,
        parts: item.parts(),
        components: parts_of,
        kanji,
        words,
        on,
        kun,
        written: llm::text(conn, &item)?,
        inside,
        kanji_mnemonic,
        koohii,
        scene,
        idiom: idiom::view(conn, &item)?,
        jlpt: course::JLPT[course::jlpt(&item.characters)],
        item,
    })
}

/// A word of more than one piece: several kanji, or a kanji with a number or a
/// katakana word (１０万, アメリカ人). The picture of its one kanji is not its own.
pub fn compound(word: &str) -> bool {
    let kanji = kanji_in(word).len();
    kanji > 1
        || kanji == 1
            && word
                .chars()
                .any(|c| c.is_numeric() && !is_kanji(c) || is_katakana(c) && c != 'ヶ')
}

/// The distinct kanji of a word, in order. 々 and friends are left out.
pub fn kanji_in(word: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in word
        .chars()
        .filter(|c| is_kanji(*c) && !matches!(c, '々' | '〆' | 'ヶ'))
    {
        let c = c.to_string();
        if !out.contains(&c) {
            out.push(c);
        }
    }
    out
}

pub fn get(conn: &Connection, id: i64) -> Result<Option<Item>> {
    Ok(conn
        .query_row("SELECT * FROM item WHERE id = ?1", [id], Item::from_row)
        .optional()?)
}

/// A kanji of the course that isn't an item yet, as its card will look. It has
/// no id, and nothing is stored.
pub fn preview(conn: &Connection, kanji: &str) -> Result<Option<ItemView>> {
    let Some(info) = dict::kanji_info(conn, kanji)? else {
        return Ok(None);
    };
    let item = Item {
        kind: "kanji".into(),
        characters: kanji.into(),
        readings: info.accepted_readings(),
        meanings: info.meanings,
        ..Item::default()
    };
    view(conn, item).map(Some)
}

pub fn by_wk_id(conn: &Connection, wk: i64) -> Result<Option<Item>> {
    Ok(conn
        .query_row(
            "SELECT * FROM item WHERE wk_subject_id = ?1",
            [wk],
            Item::from_row,
        )
        .optional()?)
}

/// Find an item by what it is. Readings are compared after normalising, and
/// the reading of an all-kana word is ignored.
pub fn find(
    conn: &Connection,
    kind: &str,
    characters: &str,
    reading: &str,
) -> Result<Option<Item>> {
    if characters.is_empty() {
        return Ok(None);
    }
    let mut st = conn.prepare_cached("SELECT * FROM item WHERE kind = ?1 AND characters = ?2")?;
    let rows = st
        .query_map([kind, characters], Item::from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let any_reading = kind != "vocab" || is_all_kana(characters);
    let want = norm_reading(reading);
    Ok(rows
        .into_iter()
        .find(|i| any_reading || norm_reading(&i.reading) == want))
}

fn query(conn: &Connection, sql: &str, args: impl rusqlite::Params) -> Result<Vec<Item>> {
    let mut st = conn.prepare(sql)?;
    let rows = st
        .query_map(args, Item::from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn count(conn: &Connection, sql: &str, args: impl rusqlite::Params) -> Result<i64> {
    Ok(conn.query_row(sql, args, |r| r.get(0))?)
}

// ---------------------------------------------------------------- reviews

/// Imported items that can't be asked: words and kanji the dictionaries don't
/// have, and unnamed components that were only a picture. They are left out
/// everywhere. Nothing is deleted: adding a meaning brings an item back, and a
/// search in the library still finds the ones with characters.
pub const SHOWN: &str = "NOT (source = 'wanikani' AND meanings = '[]'
    AND (kind <> 'component' OR characters = ''))";

/// Kanji that go before everything else.
const FIRST: &str = "(kind = 'kanji' AND characters IN (SELECT value FROM json_each(?2)))";
const DUE: &str = "stage BETWEEN 1 AND 8 AND available_at <= ?1";

/// Due items in random order. With a limit, the shakiest (lowest stage) come
/// first, so a backlog is worked off where it helps most.
pub fn due(conn: &Connection, now: i64, limit: Option<i64>, first: &[String]) -> Result<Vec<Item>> {
    query(
        conn,
        &format!(
            "SELECT * FROM (SELECT * FROM item WHERE {DUE} AND {SHOWN}
                ORDER BY {FIRST} DESC, stage, random() LIMIT ?3)
             ORDER BY random()"
        ),
        params![now, serde_json::to_string(first)?, limit.unwrap_or(-1)],
    )
}

/// Items that keep going wrong and aren't settled yet.
pub fn trouble(conn: &Connection, limit: i64) -> Result<Vec<Item>> {
    query(
        conn,
        &format!(
            "SELECT * FROM item WHERE stage BETWEEN 1 AND 6 AND {SHOWN}
                AND meaning_incorrect + reading_incorrect >= 3
             ORDER BY 1.0 * (meaning_incorrect + reading_incorrect)
                      / (meaning_correct + reading_correct + 2) DESC, id
             LIMIT ?1"
        ),
        [limit],
    )
}

/// How many of these kanji are due.
pub fn due_first(conn: &Connection, now: i64, first: &[String]) -> Result<i64> {
    count(
        conn,
        &format!("SELECT count(*) FROM item WHERE {DUE} AND {SHOWN} AND {FIRST}"),
        params![now, serde_json::to_string(first)?],
    )
}

pub fn due_count(conn: &Connection, now: i64) -> Result<i64> {
    count(
        conn,
        &format!("SELECT count(*) FROM item WHERE {DUE} AND {SHOWN}"),
        [now],
    )
}

#[derive(Serialize, Deserialize)]
struct Progress {
    stage: i64,
    available_at: Option<i64>,
    passed_at: Option<i64>,
    burned_at: Option<i64>,
    counts: [i64; 4],
}

#[derive(Debug, Serialize)]
pub struct Graded {
    pub log_id: i64,
    pub id: i64,
    pub from_stage: i64,
    pub to_stage: i64,
    pub stage_name: &'static str,
    pub available_at: Option<i64>,
}

/// Record a finished review. Returns None if the item isn't due, which also
/// stops the same review from being counted twice.
pub fn grade(
    conn: &mut Connection,
    id: i64,
    meaning_wrong: i64,
    reading_wrong: i64,
    now: i64,
) -> Result<Option<Graded>> {
    let tx = conn.transaction()?;
    let Some(item) = get(&tx, id)? else {
        return Ok(None);
    };
    if !(1..=8).contains(&item.stage) || item.available_at.is_none_or(|t| t > now) {
        return Ok(None);
    }
    let asks_reading = item.asks_reading();
    let meaning_wrong = meaning_wrong.clamp(0, 1000);
    let reading_wrong = if asks_reading {
        reading_wrong.clamp(0, 1000)
    } else {
        0
    };
    let late = now - item.available_at.unwrap_or(now);
    let to = srs::grade_late(item.stage, meaning_wrong, reading_wrong, late);
    let available_at = srs::next_review(now, to);
    let prev = Progress {
        stage: item.stage,
        available_at: item.available_at,
        passed_at: item.passed_at,
        burned_at: item.burned_at,
        counts: [
            item.meaning_correct,
            item.meaning_incorrect,
            item.reading_correct,
            item.reading_incorrect,
        ],
    };
    tx.execute(
        "UPDATE item SET stage = ?2, available_at = ?3,
            passed_at = CASE WHEN ?2 >= 5 THEN coalesce(passed_at, ?4) ELSE passed_at END,
            burned_at = CASE WHEN ?2 = 9 THEN ?4 ELSE burned_at END,
            meaning_correct = meaning_correct + 1,
            meaning_incorrect = meaning_incorrect + ?5,
            reading_correct = reading_correct + ?6,
            reading_incorrect = reading_incorrect + ?7
         WHERE id = ?1",
        params![
            id,
            to,
            available_at,
            now,
            meaning_wrong,
            asks_reading as i64,
            reading_wrong
        ],
    )?;
    tx.execute(
        "INSERT INTO review_log(item_id, at, meaning_wrong, reading_wrong, from_stage, to_stage, prev)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![id, now, meaning_wrong, reading_wrong, item.stage, to, serde_json::to_string(&prev)?],
    )?;
    let log_id = tx.last_insert_rowid();
    tx.commit()?;
    Ok(Some(Graded {
        log_id,
        id,
        from_stage: item.stage,
        to_stage: to,
        stage_name: srs::stage_name(to),
        available_at,
    }))
}

/// Take back a review. Only an item's latest review can be undone.
pub fn undo(conn: &mut Connection, log_id: i64) -> Result<Option<Item>> {
    let tx = conn.transaction()?;
    let row: Option<(i64, String)> = tx
        .query_row(
            "SELECT item_id, prev FROM review_log l WHERE id = ?1
             AND NOT EXISTS (SELECT 1 FROM review_log n WHERE n.item_id = l.item_id AND n.id > l.id)",
            [log_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((id, prev)) = row else {
        return Ok(None);
    };
    let p: Progress = serde_json::from_str(&prev).context("this review has no undo information")?;
    tx.execute(
        "UPDATE item SET stage = ?2, available_at = ?3, passed_at = ?4, burned_at = ?5,
            meaning_correct = ?6, meaning_incorrect = ?7, reading_correct = ?8, reading_incorrect = ?9
         WHERE id = ?1",
        params![
            id, p.stage, p.available_at, p.passed_at, p.burned_at,
            p.counts[0], p.counts[1], p.counts[2], p.counts[3]
        ],
    )?;
    tx.execute("DELETE FROM review_log WHERE id = ?1", [log_id])?;
    let item = get(&tx, id)?;
    tx.commit()?;
    Ok(item)
}

// ---------------------------------------------------------------- lessons

pub fn lessons(conn: &Connection, limit: i64) -> Result<Vec<Item>> {
    query(
        conn,
        &format!(
            "SELECT * FROM item WHERE stage = 0 AND {SHOWN}
             ORDER BY coalesce(unlocked_at, created_at),
                      CASE kind WHEN 'component' THEN 0 WHEN 'kanji' THEN 1 ELSE 2 END, id
             LIMIT ?1"
        ),
        [limit],
    )
}

pub fn finish_lessons(conn: &mut Connection, ids: &[i64], now: i64) -> Result<usize> {
    let tx = conn.transaction()?;
    let mut n = 0;
    for id in ids {
        n += tx.execute(
            "UPDATE item SET stage = 1, started_at = ?2, available_at = ?3,
                unlocked_at = coalesce(unlocked_at, ?2)
             WHERE id = ?1 AND stage = 0",
            params![id, now, srs::next_review(now, 1)],
        )?;
    }
    tx.commit()?;
    Ok(n)
}

// ---------------------------------------------------------------- adding

fn insert(
    conn: &Connection,
    kind: &str,
    characters: &str,
    reading: &str,
    (meanings, readings): (&[String], &[String]),
    context: &str,
    now: i64,
) -> Result<Item> {
    conn.execute(
        "INSERT INTO item(kind, characters, reading, meanings, readings, context, unlocked_at, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
        params![
            kind,
            characters,
            reading,
            serde_json::to_string(meanings)?,
            serde_json::to_string(readings)?,
            context,
            now
        ],
    )?;
    get(conn, conn.last_insert_rowid())?.context("item vanished after insert")
}

/// Add a JMdict word as a vocab lesson. Returns the item and whether it's new.
pub fn add_vocab(
    conn: &Connection,
    entry: &Entry,
    word: &str,
    reading: &str,
    context: &str,
    now: i64,
) -> Result<(Item, bool)> {
    let is_form = entry.k.iter().any(|k| k == word) || entry.r.iter().any(|r| r.t == word);
    if !is_form {
        bail!("{word} is not a form of this dictionary entry");
    }
    let mut readings = entry.readings_for(word);
    let kana = is_all_kana(word);
    let reading = if kana {
        ""
    } else {
        let Some(i) = readings.iter().position(|r| r == reading) else {
            bail!("{reading} is not a reading of {word} in this dictionary entry");
        };
        // The chosen reading comes first; the others are accepted as well.
        readings[..=i].rotate_right(1);
        reading
    };
    if kana {
        readings = vec![word.to_string()];
    }
    if let Some(item) = find(conn, "vocab", word, reading)? {
        return Ok((item, false));
    }
    let item = insert(
        conn,
        "vocab",
        word,
        reading,
        (&entry.meanings(3), &readings),
        context,
        now,
    )?;
    Ok((item, true))
}

/// Add kanji (and optionally their KRADFILE components) as lessons.
/// Returns the items with a flag for the ones that are new.
pub fn add_kanji(
    conn: &mut Connection,
    kanji: &[String],
    with_components: bool,
    now: i64,
) -> Result<Vec<(Item, bool)>> {
    let tx = conn.transaction()?;
    let mut out: Vec<(Item, bool)> = Vec::new();
    for k in kanji {
        let Some(info) = dict::kanji_info(&tx, k)? else {
            bail!("{k} is not in KANJIDIC2");
        };
        if with_components {
            for c in dict::components(&tx, k)? {
                let pair = match find(&tx, "component", &c, "")? {
                    Some(i) => (i, false),
                    None => {
                        let names = components::names(&tx, &c)?;
                        (
                            insert(&tx, "component", &c, "", (&names, &[]), "", now)?,
                            true,
                        )
                    }
                };
                if !out.iter().any(|(i, _)| i.id == pair.0.id) {
                    out.push(pair);
                }
            }
        }
        let pair = match find(&tx, "kanji", k, "")? {
            Some(i) => (i, false),
            None => (
                insert(
                    &tx,
                    "kanji",
                    k,
                    "",
                    (&info.meanings, &info.accepted_readings()),
                    "",
                    now,
                )?,
                true,
            ),
        };
        if !out.iter().any(|(i, _)| i.id == pair.0.id) {
            out.push(pair);
        }
    }
    tx.commit()?;
    Ok(out)
}

// ---------------------------------------------------------------- browsing and editing

pub struct Filter<'a> {
    pub q: &'a str,
    pub kind: &'a str,
    pub stage: &'a str,
    /// Kanji and words of this level, such as N4; empty for everything.
    pub jlpt: &'a str,
    pub offset: i64,
    pub limit: i64,
}

pub fn stage_range(name: &str) -> Option<(i64, i64)> {
    Some(match name {
        "" => (0, 9),
        "lesson" => (0, 0),
        "spark" => (1, 4),
        "glow" => (5, 6),
        "bright" => (7, 7),
        "brilliant" => (8, 8),
        "gold" => (9, 9),
        _ => return None,
    })
}

pub fn list(conn: &Connection, f: &Filter) -> Result<(Vec<Item>, i64)> {
    let Some((lo, hi)) = stage_range(f.stage) else {
        bail!("unknown stage group: {}", f.stage)
    };
    if !f.jlpt.is_empty() && !course::JLPT.contains(&f.jlpt) {
        bail!("unknown JLPT level: {}", f.jlpt)
    }
    conn.create_scalar_function(
        "jlpt",
        1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |c| Ok(course::JLPT[course::jlpt(&c.get::<String>(0)?)]),
    )?;
    let q = f.q.trim();
    let like = format!("%{}%", dict::like_escape(q));
    let wher = format!(
        "stage BETWEEN ?1 AND ?2 AND (?3 = '' OR kind = ?3)
        AND (?4 <> '' OR {SHOWN})
        AND (?4 = '' OR characters LIKE ?5 ESCAPE '\\' OR reading LIKE ?5 ESCAPE '\\'
             OR readings LIKE ?5 ESCAPE '\\' OR meanings LIKE ?5 ESCAPE '\\')
        AND (?6 = '' OR (kind <> 'component' AND jlpt(characters) = ?6))"
    );
    let total = count(
        conn,
        &format!("SELECT count(*) FROM item WHERE {wher}"),
        params![lo, hi, f.kind, q, like, f.jlpt],
    )?;
    let items = query(
        conn,
        &format!(
            "SELECT * FROM item WHERE {wher}
             ORDER BY characters = ?4 DESC, stage, coalesce(level, 999), id LIMIT ?7 OFFSET ?8"
        ),
        params![
            lo,
            hi,
            f.kind,
            q,
            like,
            f.jlpt,
            f.limit.clamp(1, 200),
            f.offset.max(0)
        ],
    )?;
    Ok((items, total))
}

#[derive(Debug, Default, Deserialize)]
pub struct Edit {
    pub characters: Option<String>,
    pub meanings: Option<Vec<String>>,
    pub readings: Option<Vec<String>>,
    pub mnemonic: Option<String>,
    pub note: Option<String>,
    pub context: Option<String>,
}

fn clean(list: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in list {
        let s = s.trim().to_string();
        if !s.is_empty() && !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

pub fn edit(conn: &Connection, id: i64, e: Edit) -> Result<Option<Item>> {
    let Some(mut i) = get(conn, id)? else {
        return Ok(None);
    };
    if let Some(c) = e.characters {
        let c = c.trim().to_string();
        if c != i.characters {
            if c.is_empty() {
                bail!("characters can't be emptied");
            }
            if find(conn, &i.kind, &c, &i.reading)?.is_some_and(|o| o.id != id) {
                bail!("another {} item already uses {c}", i.kind);
            }
            i.characters = c;
        }
    }
    i.meanings = e.meanings.map(clean).unwrap_or(i.meanings);
    i.readings = e.readings.map(clean).unwrap_or(i.readings);
    i.mnemonic = e.mnemonic.unwrap_or(i.mnemonic);
    i.note = e.note.unwrap_or(i.note);
    i.context = e.context.unwrap_or(i.context);
    conn.execute(
        "UPDATE item SET characters = ?2, meanings = ?3, readings = ?4, mnemonic = ?5, note = ?6,
            context = ?7 WHERE id = ?1",
        params![
            id,
            i.characters,
            serde_json::to_string(&i.meanings)?,
            serde_json::to_string(&i.readings)?,
            i.mnemonic,
            i.note,
            i.context
        ],
    )?;
    get(conn, id)
}

pub fn delete(conn: &Connection, id: i64) -> Result<bool> {
    Ok(conn.execute("DELETE FROM item WHERE id = ?1", [id])? > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_katakana_are_pieces() {
        for word in ["１０万", "10万", "十万", "アメリカ人", "９月"] {
            assert!(compound(word), "{word}");
        }
        for word in ["万", "〜円", "食べる", "テレビ", "一つ"] {
            assert!(!compound(word), "{word}");
        }
    }
}
