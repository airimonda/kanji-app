//! An idiom for some kanji, at the level of that kanji. The idioms come from
//! JMdict, so none is made up; Claude picks the ones people really use and
//! adds what it says word for word and an example.

use crate::items::Item;
use crate::kana::{align_ruby, is_kanji, norm_reading, RubyPart};
use crate::llm::{self, Llm};
use crate::{course, db, dict, items, lore};
use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

/// Which idioms a device has; empty for none.
const VERSION: &str = "idiom_version";
const EDITOR: (&str, &str) = ("sonnet", "medium");
const BATCH: usize = 12;
/// How many idioms Claude may choose from for one kanji.
const CHOICE: usize = 14;

const SYSTEM: &str = r#"You choose idioms for a learner of Japanese. Reply with JSON only.
You get cards {id, kanji, level, idioms: [{n, form, reading, means}]}. The idioms come from a dictionary.
For each card pick the ONE idiom that Japanese people really use in daily life or the news, that is worth knowing at that JLPT level, and whose meaning is more than its words say (気が合う, 顔が広い, 一石二鳥). Pick nothing if none is common: n is null. A learner gains nothing from a rare, dated, vulgar or literary one, nor from a plain phrase or a compound that means just what it says. It may be at most one level harder than the card's level, so 手玉に取る (N1) is not for an N4 card: prefer an easier one, such as 気がつく or 顔が広い, or pick none. About half of the cards get none.
Answer {"picks": [{"id": 0, "n": 3, "jlpt": "N4", "literal": "...", "meaning": "...", "ja": "...", "en": "...", "lore": "...", "history": false}]}
jlpt: the level at which a learner can be expected to understand this idiom, N5 to N1.
literal: word for word in English, at most 8 words: "one's face is wide".
meaning: plain English, at most 8 words: "to know a lot of people".
ja: one natural sentence of 5 to 14 words that uses the idiom, so that its meaning is clear from the sentence. All other words and the grammar at the card's level or easier. Conjugation is fine. Mark the reading of every kanji like {毎日|まいにち}{魚|さかな}を{食|た}べる。 Okurigana stays outside the braces.
en: a natural translation.
lore: what makes it stick, at most 40 words in simple English, one or two sentences. If the origin is well documented (a Chinese classic, a sutra, a game such as shogi, a translated Western saying, an old custom), tell that story and set history true. If you are not certain, never invent or guess an origin: give a small vivid picture that leads from the words to the meaning, claim nothing about the past, and set history false."#;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Idiom {
    pub form: String,
    pub reading: String,
    pub jlpt: String,
    pub literal: String,
    pub meaning: String,
    /// Marked like the sentences in `llm`.
    pub ja: String,
    pub en: String,
    /// The story behind it, and whether that is its history or only a picture.
    #[serde(default)]
    pub lore: String,
    #[serde(default)]
    pub history: bool,
}

#[derive(Debug, Serialize)]
pub struct IdiomView {
    pub ruby: Vec<RubyPart>,
    pub reading: String,
    pub jlpt: String,
    pub literal: String,
    pub meaning: String,
    pub ja: Vec<RubyPart>,
    pub en: String,
    pub lore: String,
    pub history: bool,
}

/// Kanji and idiom as JSON; an empty text means Claude found none.
pub type Row = (String, String);

#[derive(Debug, Clone)]
struct Found {
    form: String,
    reading: String,
    means: String,
    prio: i64,
}

#[derive(Deserialize)]
struct Pick {
    id: usize,
    n: Option<usize>,
    #[serde(default)]
    jlpt: String,
    #[serde(default)]
    literal: String,
    #[serde(default)]
    meaning: String,
    #[serde(default)]
    ja: String,
    #[serde(default)]
    en: String,
    #[serde(default)]
    lore: String,
    #[serde(default)]
    history: bool,
}

/// The idioms of the dictionary by each kanji in them.
fn dictionary(conn: &Connection) -> Result<HashMap<char, Vec<Found>>> {
    let mut st = conn.prepare(
        r#"SELECT prio, json FROM jm_entry WHERE json LIKE '%"id"%' OR json LIKE '%"yoji"%'
            OR json LIKE '%"proverb"%' OR (prio > 0 AND json LIKE '%"exp"%')"#,
    )?;
    let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
    let mut out: HashMap<char, Vec<Found>> = HashMap::new();
    for row in rows {
        let (prio, json) = row?;
        let Ok(e) = serde_json::from_str::<dict::Entry>(&json) else {
            continue;
        };
        let (Some(form), Some(reading), Some(sense)) = (e.k.first(), e.r.first(), e.s.first())
        else {
            continue;
        };
        let has = |tag: &str| sense.misc.iter().any(|m| m == tag);
        let idiom = has("id") || has("yoji") || has("proverb");
        let old = ["arch", "obs", "rare", "vulg", "derog", "dated"];
        if old.iter().any(|t| has(t)) || !(idiom || sense.pos.iter().any(|p| p == "exp")) {
            continue;
        }
        let kanji: HashSet<char> = form.chars().filter(|c| is_kanji(*c)).collect();
        for c in kanji {
            out.entry(c).or_default().push(Found {
                form: form.clone(),
                reading: reading.t.clone(),
                means: sense
                    .gloss
                    .iter()
                    .take(2)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("; "),
                prio,
            });
        }
    }
    for list in out.values_mut() {
        list.sort_by_key(|f| (-f.prio, f.form.chars().count()));
    }
    Ok(out)
}

struct Card {
    kanji: String,
    level: usize,
    choice: Vec<Found>,
}

/// The idiom behind a pick, if it holds.
fn check(card: &Card, pick: &Pick) -> Result<Option<Idiom>> {
    let Some(n) = pick.n else { return Ok(None) };
    let found = card.choice.get(n).context("no such idiom")?;
    ensure!(
        course::JLPT.contains(&pick.jlpt.as_str()),
        "no level: {}",
        pick.jlpt
    );
    for text in [&pick.literal, &pick.meaning, &pick.en, &pick.lore] {
        ensure!(!text.trim().is_empty(), "something is empty");
    }
    let parts = llm::parse_ruby(&pick.ja)?;
    let text: String = parts.iter().map(|p| p.text.as_str()).collect();
    let kana: String = parts
        .iter()
        .map(|p| p.ruby.as_deref().unwrap_or(&p.text))
        .collect();
    // The last sounds may change, so compare the first half.
    let start = |s: &str| -> String { s.chars().take(s.chars().count().div_ceil(2)).collect() };
    ensure!(
        text.contains(&start(&found.form)),
        "{} isn't in: {text}",
        found.form
    );
    ensure!(
        norm_reading(&kana).contains(&norm_reading(&start(&found.reading))),
        "{} is read another way in: {text}",
        found.form
    );
    llm::check_level(&text, card.level, &found.form)?;
    // Never easier than its kanji.
    let named = course::JLPT.iter().position(|l| *l == pick.jlpt);
    let level = named.unwrap_or(0).max(course::jlpt(&found.form));
    if level > card.level + 1 {
        return Ok(None);
    }
    Ok(Some(Idiom {
        form: found.form.clone(),
        reading: found.reading.clone(),
        jlpt: course::JLPT[level].to_string(),
        literal: pick.literal.trim().to_string(),
        meaning: pick.meaning.trim().to_string(),
        ja: pick.ja.trim().to_string(),
        en: pick.en.trim().to_string(),
        lore: pick.lore.trim().to_string(),
        history: pick.history,
    }))
}

fn ask(llm: &Llm, cards: &[Card]) -> Result<Vec<Pick>> {
    let list: Vec<Value> = cards
        .iter()
        .enumerate()
        .map(|(id, c)| {
            let idioms = c.choice.iter().enumerate();
            let idioms: Vec<Value> = idioms
                .map(|(n, f)| json!({ "n": n, "form": f.form, "reading": f.reading, "means": f.means }))
                .collect();
            json!({ "id": id, "kanji": c.kanji, "level": course::JLPT[c.level], "idioms": idioms })
        })
        .collect();
    let reply = llm.ask(EDITOR, SYSTEM, &json!(list), Duration::from_secs(400))?;
    let picks = reply["picks"].as_array().context("no picks")?;
    Ok(picks
        .iter()
        .filter_map(|p| Pick::deserialize(p).ok())
        .collect())
}

/// Find an idiom for up to `limit` kanji that weren't looked at yet. Returns
/// how many got one, and how many were looked at.
pub fn fill(conn: &Connection, llm: &Llm, limit: usize, jobs: usize) -> Result<(usize, usize)> {
    let mut st = conn.prepare(&format!(
        "SELECT characters FROM item WHERE kind = 'kanji' AND {}
            AND characters NOT IN (SELECT kanji FROM idiom)
         ORDER BY stage = 9, stage = 0, stage, id LIMIT ?1",
        items::SHOWN
    ))?;
    let todo = st
        .query_map([limit as i64], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if todo.is_empty() {
        return Ok((0, 0));
    }
    let dictionary = dictionary(conn)?;
    let mut taken: HashSet<String> = all(conn)?
        .iter()
        .filter_map(|(_, data)| serde_json::from_str::<Idiom>(data).ok())
        .map(|i| i.form)
        .collect();
    let (mut cards, mut looked, mut done) = (Vec::new(), 0, 0);
    for kanji in todo {
        let level = course::jlpt(&kanji);
        let list = kanji.chars().next().and_then(|c| dictionary.get(&c));
        let choice: Vec<Found> = list
            .into_iter()
            .flatten()
            .filter(|f| course::jlpt(&f.form) <= level && !taken.contains(&f.form))
            .take(CHOICE)
            .cloned()
            .collect();
        if choice.is_empty() {
            save(conn, &kanji, "")?;
            looked += 1;
        } else {
            cards.push(Card {
                kanji,
                level,
                choice,
            });
        }
    }
    let total = cards.len() + looked;
    let answers = llm::in_pieces(&cards, BATCH, jobs, |piece| {
        let picks = ask(llm, piece).unwrap_or_else(|e| {
            println!("  batch failed: {e:#}");
            Vec::new()
        });
        piece
            .iter()
            .enumerate()
            .map(|(id, card)| {
                let pick = picks.iter().find(|p| p.id == id).context("left out");
                pick.and_then(|p| check(card, p))
            })
            .collect()
    });
    for (card, answer) in cards.iter().zip(answers) {
        match answer {
            Ok(Some(idiom)) if taken.insert(idiom.form.clone()) => {
                save(conn, &card.kanji, &serde_json::to_string(&idiom)?)?;
                done += 1;
            }
            Ok(_) => save(conn, &card.kanji, "")?,
            // Not saved, so it is asked again next time.
            Err(e) => {
                println!("  not now: {} ({e:#})", card.kanji);
                continue;
            }
        }
        looked += 1;
    }
    if looked > 0 {
        db::set_meta(conn, VERSION, &db::now().to_string())?;
    }
    println!("{looked} of {total} kanji looked at");
    Ok((done, looked))
}

fn save(conn: &Connection, kanji: &str, data: &str) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO idiom(kanji, data) VALUES (?1, ?2)",
        params![kanji, data],
    )?;
    Ok(())
}

pub fn of(conn: &Connection, item: &Item) -> Result<Option<Idiom>> {
    if item.kind != "kanji" {
        return Ok(None);
    }
    let data: Option<String> = conn
        .query_row(
            "SELECT data FROM idiom WHERE kanji = ?1",
            [&item.characters],
            |r| r.get(0),
        )
        .optional()?;
    Ok(data.and_then(|d| serde_json::from_str(&d).ok()))
}

pub fn view(conn: &Connection, item: &Item) -> Result<Option<IdiomView>> {
    let Some(i) = of(conn, item)? else {
        return Ok(None);
    };
    let whole = || {
        vec![RubyPart {
            text: i.form.clone(),
            ruby: Some(i.reading.clone()),
        }]
    };
    // Lore written by hand goes before Claude's.
    let (history, lore) = lore::of(&i.form).map_or((i.history, i.lore), |(history, text)| {
        (history, text.into())
    });
    Ok(Some(IdiomView {
        ruby: align_ruby(&i.form, &i.reading).unwrap_or_else(whole),
        ja: llm::parse_ruby(&i.ja)?,
        reading: i.reading,
        jlpt: i.jlpt,
        literal: i.literal,
        meaning: i.meaning,
        en: i.en,
        lore,
        history,
    }))
}

pub fn version(conn: &Connection) -> Result<String> {
    Ok(db::get_meta(conn, VERSION)?.unwrap_or_default())
}

pub fn all(conn: &Connection) -> Result<Vec<Row>> {
    let mut st = conn.prepare("SELECT kanji, data FROM idiom ORDER BY kanji")?;
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Take over the idioms of another device.
pub fn store(conn: &mut Connection, rows: &[Row], version: &str) -> Result<()> {
    let tx = conn.transaction()?;
    tx.execute("DELETE FROM idiom", [])?;
    for (kanji, data) in rows {
        save(&tx, kanji, data)?;
    }
    db::set_meta(&tx, VERSION, version)?;
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pick_must_come_from_the_dictionary_and_fit_the_level() {
        let card = Card {
            kanji: "気".into(),
            level: course::jlpt("気"),
            choice: vec![Found {
                form: "気に入る".into(),
                reading: "きにいる".into(),
                means: "to like".into(),
                prio: 1,
            }],
        };
        let pick = |n, ja: &str| Pick {
            id: 0,
            n,
            jlpt: "N4".into(),
            literal: "to enter one's spirit".into(),
            meaning: "to like".into(),
            ja: ja.into(),
            en: "I like it.".into(),
            lore: "It walks into your spirit and stays.".into(),
            history: false,
        };
        let good = "この{本|ほん}が{気|き}に{入|い}りました。";
        let idiom = check(&card, &pick(Some(0), good)).unwrap().unwrap();
        assert_eq!(
            (idiom.form.as_str(), idiom.jlpt.as_str()),
            ("気に入る", "N4")
        );
        assert!(check(&card, &pick(None, "")).unwrap().is_none());
        assert!(check(&card, &pick(Some(1), good)).is_err());
        assert!(check(&card, &pick(Some(0), "{本|ほん}です。")).is_err());
        let hard = "この{憂鬱|ゆううつ}が{気|き}に{入|い}りました。";
        assert!(check(&card, &pick(Some(0), hard)).is_err());
    }
}
