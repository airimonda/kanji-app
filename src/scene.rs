//! A drawn scene per kanji, and per word of several pieces, that acts out its mnemonic: Claude puts the part
//! drawings of `static/art.js` in place and draws what else the sentence
//! needs. Only plain shapes are let through, so a scene can't run anything.

use crate::items::Item;
use crate::kana::{is_kanji, is_katakana};
use crate::llm::{self, Llm};
use crate::{components, db, items};
use anyhow::{ensure, Context, Result};
use regex::Regex;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{mpsc, LazyLock, Mutex};
use std::time::Duration;

/// Which scenes a device has; empty for none.
const VERSION: &str = "scene_version";
const ARTIST: (&str, &str) = ("opus", "medium");
const BATCH: usize = 6;

const SYSTEM: &str = r##"You draw tiny scenes that help a learner remember kanji. Each scene acts out one sentence so clearly that the picture alone gives the meaning.

Canvas: 200 wide, 120 high, y grows downwards, dark blue night background (#1c1a47). Flat friendly style: bold simple shapes, no outlines, no text, no letters, no kanji.
Colours: gold #ffd566, rose #ffb7c9, cream #fff3d2, light blue #9fd8ff, green #7fd68f, dark green #3f9b4f, brown #b07a4c, violet #c9b8ff, skin #ffd9b8, orange #ff9d3c, red #ff8f7f, grey #a9b2d8, dark #1c1a47.

You get cards {id, kanji, meaning, sentence, parts: [names]}. "kanji" may also be a word, and its parts the pieces of it. Some sentences are dry jokes: show the people and things in them and make the meaning clear; what is said becomes a speech bubble with a simple sign in it, never text. The learner has just seen drawings of the parts side by side. Now these move into your scene. A part marked "(draw it)" has no drawing: give it size 0 in put and draw it yourself, large and complete, in back or front:
put: one entry per part, in the same order: {"x","y","size","turn"}. x and y are its centre, size its width and height (about 40 to 70 for main things; 0 makes it vanish, only if it can't take part), turn in degrees (a person who leans: about 15).
more: other ready drawings, if they help: {"art","x","y","size","turn"}, art from the list below. At most 3.
back: what you draw behind them, as SVG; "" if nothing.
front: what you draw in front, as SVG: what happens in the sentence, and the meaning. It appears last.

Rules:
- Show the ACTION and the MEANING. Parts touch or act on each other as the sentence says; never just a row of things. The meaning must be the clearest thing.
- Nothing that isn't in the sentence. No decoration, no stars, no scenery for its own sake.
- Everything stays inside 6..194 by 6..114. Things that stand share one ground line. Don't cover faces.
- SVG: only path, circle, ellipse, rect, line, polygon, g, with the attributes d, cx, cy, r, x, y, x1, y1, x2, y2, width, height, rx, ry, points, fill, stroke, stroke-width, stroke-linecap, stroke-linejoin, opacity, transform. Attributes in double quotes. Close every element. At most 26 elements in back and front together.
- One clear moment, large. Two or three things that touch beat six that float. A person in the action has a whole body with a face, arms that start at the shoulders and end in hands, and legs that reach the ground: draw such a person yourself.
- No loose body parts: no hand, arm, leg, mouth or head floating alone, unless the meaning is that body part. A hand belongs to an arm that enters from a person or from the edge.
- A ready drawing that would only hang in the air, lie over something else or look odd in the action gets size 0; draw that thing yourself, where it belongs.
- Don't show a number as a cloud of dots; show that many of the real things.
- Plan where each thing is before you answer, and check that a body, a hand or a tool really meets what it acts on.
- Kind and harmless: no blood, no nudity, nothing sexual.

Ready drawings (each fills its square; people stand upright, facing you):
"##;

const ANSWER: &str = r##"

Answer with JSON only: {"scenes":[{"id":0,"put":[{"x":60,"y":60,"size":60,"turn":0}],"more":[],"back":"","front":"<circle cx=\"9\" cy=\"9\" r=\"4\" fill=\"#ffd566\"/>"}]}"##;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Place {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub art: String,
    pub x: f64,
    pub y: f64,
    pub size: f64,
    #[serde(default)]
    pub turn: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Scene {
    pub put: Vec<Place>,
    #[serde(default)]
    pub more: Vec<Place>,
    #[serde(default)]
    pub back: String,
    #[serde(default)]
    pub front: String,
}

/// A row as it is stored and synced: kanji, sentence, scene.
pub type Row = (String, String, String);

#[derive(Debug, Clone)]
struct Card {
    kanji: String,
    meaning: String,
    looks: String,
    parts: Vec<String>,
    /// The shape of each part, which finds its drawing.
    shapes: Vec<String>,
}

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a fixed pattern")
}

static KEY: LazyLock<Regex> = LazyLock::new(|| regex(r"[\s{']([^\x00-\x7f]+)'?: "));
static TAG: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r#"^<(?:/(g|path|circle|ellipse|rect|line|polygon)|(g|path|circle|ellipse|rect|line|polygon)((?: (?:d|cx|cy|r|x|y|x1|y1|x2|y2|width|height|rx|ry|points|fill|stroke|stroke-width|stroke-linecap|stroke-linejoin|opacity|transform)="[A-Za-z0-9#., ()-]*")*) ?(/?))>"#,
    )
});

static DRAWN: LazyLock<BTreeSet<String>> = LazyLock::new(drawings);

/// Every shape `static/art.js` has a drawing for.
fn drawings() -> BTreeSet<String> {
    let file = include_str!("../static/art.js");
    KEY.captures_iter(file).map(|c| c[1].to_string()).collect()
}

/// What a word shows for each of its `n` pieces: a kanji each, a number or a
/// katakana word. None if they don't come out even, as in 仕方がない.
fn pieces(word: &str, n: usize) -> Option<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    let mut run = false;
    for c in word.chars() {
        let joins = is_katakana(c) || c.is_ascii_digit() || ('０'..='９').contains(&c);
        match c {
            '々' => out.push(out.last()?.clone()),
            _ if joins && run => out.last_mut()?.push(c),
            _ if joins || is_kanji(c) => out.push(c.to_string()),
            _ => {}
        }
        run = joins;
    }
    (out.len() == n).then_some(out)
}

/// Whether this is a word whose mnemonic is built from its pieces.
fn built(characters: &str, mnemonic: &str) -> bool {
    let first = mnemonic.lines().next().unwrap_or("");
    characters.chars().count() > 1 && first.contains(" + ")
}

/// A word of several pieces: they are on the first line, the sentence on the second.
fn word_card(word: &str, mnemonic: &str) -> Option<Card> {
    let mut lines = mnemonic.lines();
    let (parts, meaning) = lines.next()?.split_once(" = **")?;
    let split = |p: &str| {
        let (name, kana) = p.rsplit_once(" (")?;
        Some((name.to_string(), kana.trim_end_matches(')').to_string()))
    };
    let parts: Option<Vec<(String, String)>> = parts.split(" + ").map(split).collect();
    let (names, kana): (Vec<_>, Vec<_>) = parts?.into_iter().unzip();
    if names.len() < 2 {
        return None;
    }
    Some(Card {
        kanji: word.to_string(),
        meaning: meaning.trim_end_matches("**").to_string(),
        looks: lines.next()?.to_string(),
        shapes: pieces(word, names.len()).unwrap_or(kana),
        parts: names,
    })
}

/// The line with the parts and the sentence, from a stored mnemonic.
fn card(kanji: &str, mnemonic: &str) -> Option<Card> {
    if built(kanji, mnemonic) {
        return word_card(kanji, mnemonic);
    }
    let lines: Vec<&str> = mnemonic.lines().collect();
    let hook = lines.iter().position(|l| l.starts_with("**"))?;
    let meaning = lines[hook].split("** = **").nth(1).or_else(|| {
        let at = lines[hook].rfind("= **")?;
        Some(&lines[hook][at + 4..])
    })?;
    let meaning = meaning.trim_end_matches("**").to_string();
    let shapes: Vec<String>;
    let (parts, looks) = if hook == 0 {
        shapes = vec![kanji.to_string()];
        (vec![meaning.clone()], lines.get(1)?.to_string())
    } else {
        let names = lines[0].split(" = **").next()?.split(" + ");
        let shape = |p: &str| Some(p.rsplit_once(" (")?.1.trim_end_matches(')').to_string());
        shapes = names.clone().filter_map(shape).collect();
        let names = names.map(|p| p.rsplit_once(" (").map_or(p, |x| x.0).to_string());
        (names.collect(), lines[1..hook].join(" "))
    };
    Some(Card {
        kanji: kanji.to_string(),
        meaning,
        looks,
        parts,
        shapes,
    })
}

/// Only known elements and attributes, all closed.
fn check_svg(svg: &str) -> Result<usize> {
    let mut rest = svg.trim();
    let mut open: Vec<String> = Vec::new();
    let mut count = 0;
    while !rest.is_empty() {
        let tag = TAG.captures(rest);
        let tag = tag.with_context(|| {
            let start: String = rest.chars().take(60).collect();
            format!("not a plain shape: {start}")
        })?;
        if let Some(name) = tag.get(1) {
            ensure!(
                open.pop().as_deref() == Some(name.as_str()),
                "a tag isn't closed"
            );
        } else {
            count += 1;
            if tag[4].is_empty() {
                open.push(tag[2].to_string());
            }
        }
        rest = rest[tag[0].len()..].trim_start();
    }
    ensure!(open.is_empty(), "a tag isn't closed");
    Ok(count)
}

fn check(card: &Card, scene: &Scene, known: &BTreeSet<String>) -> Result<()> {
    ensure!(
        scene.put.len() == card.parts.len(),
        "{} places for {} parts",
        scene.put.len(),
        card.parts.len()
    );
    ensure!(scene.more.len() <= 4, "too many drawings");
    for p in scene.put.iter().chain(&scene.more) {
        let inside = (0.0..=200.0).contains(&p.x) && (0.0..=120.0).contains(&p.y);
        ensure!(inside, "a drawing is outside the canvas");
        ensure!((0.0..=130.0).contains(&p.size), "a drawing has a bad size");
    }
    for p in &scene.more {
        ensure!(known.contains(&p.art), "no drawing of {}", p.art);
    }
    let shapes = check_svg(&scene.back)? + check_svg(&scene.front)?;
    ensure!(shapes <= 30, "{shapes} shapes are too many");
    let seen = scene.put.iter().zip(&card.shapes);
    let seen = seen
        .filter(|(p, shape)| p.size > 0.0 && known.contains(*shape))
        .count();
    ensure!(shapes + seen + scene.more.len() > 0, "nothing to see");
    Ok(())
}

/// The scene of a kanji, if it still belongs to its sentence.
pub fn of(conn: &Connection, kanji: &str, mnemonic: &str) -> Result<Option<Value>> {
    let Some(card) = card(kanji, mnemonic) else {
        return Ok(None);
    };
    let found: Option<String> = conn
        .query_row(
            "SELECT data FROM scene WHERE kanji = ?1 AND looks = ?2",
            [kanji, &card.looks],
            |r| r.get(0),
        )
        .optional()?;
    let scene: Option<Value> = found.and_then(|s| serde_json::from_str(&s).ok());
    scene
        .map(|mut scene| {
            if built(kanji, mnemonic) {
                scene["shapes"] = json!(card.shapes);
            }
            scene["cards"] = json!(cards(conn, kanji, &card.shapes)?);
            Ok(scene)
        })
        .transpose()
}

/// The own scenes of the pieces that have no drawing, so none starts out blank.
fn cards(conn: &Connection, whole: &str, shapes: &[String]) -> Result<BTreeMap<String, Value>> {
    let mut st = conn.prepare_cached(
        "SELECT s.mnemonic, c.looks, c.data FROM scene c JOIN study_text s
            ON s.kind = 'kanji' AND s.characters = c.kanji WHERE c.kanji = ?1",
    )?;
    let mut out = BTreeMap::new();
    for shape in shapes {
        if shape == whole || DRAWN.contains(shape) {
            continue;
        }
        let rows = st.query_map([shape], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        for row in rows {
            let (mnemonic, looks, data) = row?;
            let Some(own) = card(shape, &mnemonic).filter(|c| c.looks == looks) else {
                continue;
            };
            let mut scene: Value = serde_json::from_str(&data)?;
            scene["parts"] = json!(own.parts.iter().zip(&own.shapes).collect::<Vec<_>>());
            out.insert(shape.clone(), scene);
        }
    }
    Ok(out)
}

pub fn version(conn: &Connection) -> Result<String> {
    Ok(db::get_meta(conn, VERSION)?.unwrap_or_default())
}

pub fn all(conn: &Connection) -> Result<Vec<Row>> {
    let mut st = conn.prepare("SELECT kanji, looks, data FROM scene ORDER BY kanji")?;
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Take over the scenes of another device.
pub fn store(conn: &mut Connection, rows: &[Row], version: &str) -> Result<()> {
    let tx = conn.transaction()?;
    tx.execute("DELETE FROM scene", [])?;
    for (kanji, looks, data) in rows {
        save(&tx, kanji, looks, data)?;
    }
    db::set_meta(&tx, VERSION, version)?;
    tx.commit()?;
    Ok(())
}

fn save(conn: &Connection, kanji: &str, looks: &str, data: &str) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO scene(kanji, looks, data) VALUES (?1, ?2, ?3)",
        params![kanji, looks, data],
    )?;
    Ok(())
}

/// Kanji and words with a mnemonic but no scene for it, those in study first.
fn missing(conn: &Connection, only: &str, again: bool) -> Result<Vec<Card>> {
    let mut st = conn.prepare(&format!(
        "SELECT characters, (SELECT s.mnemonic FROM study_text s WHERE s.kind = item.kind
            AND s.characters = item.characters AND s.reading = item.reading) AS said, kind FROM item
         WHERE kind IN ('kanji', 'vocab') AND said IS NOT NULL AND {}
         ORDER BY stage = 9, stage = 0, stage, id",
        items::SHOWN
    ))?;
    let rows = st.query_map([], |r| {
        Ok((
            r.get::<_, String>("characters")?,
            r.get::<_, String>("said")?,
            r.get::<_, String>("kind")? == "vocab",
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (kanji, said, word) = row?;
        // A word of one kanji shows the scene of that kanji.
        if word && !built(&kanji, &said) {
            continue;
        }
        let wanted = if word {
            only.split(',').any(|w| w == kanji)
        } else {
            only.contains(&kanji)
        };
        if !only.is_empty() && !wanted {
            continue;
        }
        if again || of(conn, &kanji, &said)?.is_none() {
            out.extend(card(&kanji, &said));
        }
    }
    Ok(out)
}

fn system(conn: &Connection, known: &BTreeSet<String>) -> Result<String> {
    let mut list = Vec::new();
    for shape in known {
        let names = components::names(conn, shape)?;
        list.push(format!(
            "{shape} {}",
            names.first().map_or("", String::as_str)
        ));
    }
    Ok(format!("{SYSTEM}{}{ANSWER}", list.join(", ")))
}

#[derive(Deserialize)]
struct Drawn {
    id: usize,
    #[serde(flatten)]
    scene: Scene,
}

fn ask(llm: &Llm, system: &str, batch: &[Card], known: &BTreeSet<String>) -> Result<Vec<Drawn>> {
    let cards: Vec<Value> = batch
        .iter()
        .enumerate()
        .map(|(id, c)| {
            let parts = c.parts.iter().zip(&c.shapes).map(|(name, shape)| {
                let mark = if known.contains(shape) {
                    ""
                } else {
                    " (draw it)"
                };
                format!("{name}{mark}")
            });
            json!({ "id": id, "kanji": c.kanji, "meaning": c.meaning,
                    "sentence": c.looks, "parts": parts.collect::<Vec<_>>() })
        })
        .collect();
    let answer = llm.ask(ARTIST, system, &json!(cards), Duration::from_secs(420))?;
    let list = answer["scenes"].as_array().context("no scenes")?;
    // One bad scene doesn't spoil the others.
    let good = list.iter().filter_map(|s| Drawn::deserialize(s).ok());
    Ok(good.collect())
}

/// Draw what is missing. `only`: just these kanji, or words with a comma between. Returns done and wanted.
pub fn draw(
    conn: &Connection,
    llm: &Llm,
    limit: usize,
    jobs: usize,
    only: &str,
    again: bool,
) -> Result<(usize, usize)> {
    let mut todo = missing(conn, only, again)?;
    todo.truncate(limit);
    let (total, mut done) = (todo.len(), 0);
    let known = drawings();
    let system = system(conn, &known)?;
    for _ in 0..3 {
        if todo.is_empty() {
            break;
        }
        let queue = Mutex::new(todo.chunks(BATCH));
        let mut failed: Vec<Card> = Vec::new();
        let (tx, rx) = mpsc::channel();
        std::thread::scope(|scope| -> Result<()> {
            for _ in 0..jobs.max(1) {
                let (tx, queue, system, known) = (tx.clone(), &queue, &system, &known);
                scope.spawn(move || loop {
                    let batch = queue.lock().unwrap_or_else(|e| e.into_inner()).next();
                    let Some(batch) = batch else { break };
                    if tx.send((batch, ask(llm, system, batch, known))).is_err() {
                        break;
                    }
                });
            }
            drop(tx);
            for (batch, result) in rx {
                let drawn = result.unwrap_or_else(|e| {
                    println!("  batch failed: {e:#}");
                    Vec::new()
                });
                for (id, card) in batch.iter().enumerate() {
                    let scene = drawn.iter().find(|d| d.id == id).map(|d| &d.scene);
                    let fine = scene
                        .context("no scene")
                        .and_then(|s| check(card, s, &known).map(|()| s));
                    match fine {
                        Ok(scene) => {
                            let data = serde_json::to_string(scene)?;
                            save(conn, &card.kanji, &card.looks, &data)?;
                            done += 1;
                        }
                        Err(e) => {
                            println!("  again: {} ({e:#})", card.kanji);
                            failed.push(card.clone());
                        }
                    }
                }
                println!("{done} of {total}");
            }
            Ok(())
        })?;
        todo = failed;
    }
    if done > 0 {
        db::set_meta(conn, VERSION, &db::now().to_string())?;
    }
    Ok((done, total))
}

/// For a kanji or a word. A word of one kanji has the scene of that kanji.
pub fn for_item(conn: &Connection, item: &Item, kanji_text: Option<&str>) -> Result<Option<Value>> {
    if let Some(t) = llm::text(conn, item)? {
        if item.kind == "kanji" || built(&item.characters, &t.mnemonic) {
            return of(conn, &item.characters, &t.mnemonic);
        }
    }
    match (items::kanji_in(&item.characters).as_slice(), kanji_text) {
        ([k], Some(text)) => of(conn, k, text),
        _ => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REST: &str = "person (亻) + tree (木) = **rest**\nA person leans on a tree.\n**cucumber** (きゅう) = **rest**\nTwo slices.";

    #[test]
    fn reads_the_mnemonic() {
        let c = card("休", REST).unwrap();
        assert_eq!(c.parts, ["person", "tree"]);
        assert_eq!(
            (c.meaning.as_str(), c.looks.as_str()),
            ("rest", "A person leans on a tree.")
        );
        let c = card("木", "**moku** (もく) = **tree**\nA tree.\nStory.").unwrap();
        assert_eq!((c.parts, c.looks), (vec!["tree".into()], "A tree.".into()));
    }

    #[test]
    fn words_show_their_pieces() {
        let text = "bright (あ) + day (した) = **tomorrow**\nThe day looks so bright from here.";
        let c = card("明日", text).unwrap();
        assert_eq!(c.shapes, ["明", "日"]);
        assert_eq!(c.parts, ["bright", "day"]);
        assert_eq!(c.looks, "The day looks so bright from here.");
        assert_eq!(pieces("１０万", 2).unwrap(), ["１０", "万"]);
        assert_eq!(pieces("アメリカ人", 2).unwrap(), ["アメリカ", "人"]);
        assert_eq!(pieces("人々", 2).unwrap(), ["人", "人"]);
        assert_eq!(pieces("仕方がない", 3), None);
    }

    #[test]
    fn only_plain_shapes_pass() {
        assert_eq!(check_svg("").unwrap(), 0);
        let good = r##"<g transform="rotate(5 1 2)"><circle cx="1" cy="2" r="3" fill="#fff"/></g><path d="M1-2Q3 4 5 6"></path>"##;
        assert_eq!(check_svg(good).unwrap(), 3);
        for bad in [
            "<script>alert(1)</script>",
            r#"<circle onload="x()" r="1"/>"#,
            r#"<path d="M0 0" fill="url(http://a.b/c)"/>"#,
            r#"<image href="x"/>"#,
            r#"<g><circle r="1"/>"#,
            "words",
        ] {
            assert!(check_svg(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_scene_belongs_to_its_sentence() {
        let conn = db::open(std::path::Path::new(":memory:")).unwrap();
        let known = drawings();
        assert!(known.contains("木") && known.contains("亻"));
        let at = |x| Place {
            art: String::new(),
            x,
            y: 60.0,
            size: 50.0,
            turn: 0.0,
        };
        let mut scene = Scene {
            put: vec![at(80.0), at(110.0)],
            more: Vec::new(),
            back: String::new(),
            front: String::new(),
        };
        let c = card("休", REST).unwrap();
        check(&c, &scene, &known).unwrap();
        save(
            &conn,
            "休",
            &c.looks,
            &serde_json::to_string(&scene).unwrap(),
        )
        .unwrap();
        assert!(of(&conn, "休", REST).unwrap().is_some());
        let other = REST.replace("leans on", "sleeps under");
        assert!(of(&conn, "休", &other).unwrap().is_none());
        scene.put.pop();
        assert!(check(&c, &scene, &known).is_err());
    }

    #[test]
    fn a_piece_without_a_drawing_brings_its_own_scene() {
        let conn = db::open(std::path::Path::new(":memory:")).unwrap();
        assert!(!DRAWN.contains("休") && DRAWN.contains("日"));
        assert!(DRAWN.contains("爿") && DRAWN.contains("アメリカ") && !DRAWN.contains("カ"));
        let data =
            r#"{"put":[{"x":60,"y":60,"size":50},{"x":90,"y":60,"size":50}],"back":"","front":""}"#;
        conn.execute(
            "INSERT INTO study_text VALUES ('kanji', '休', 'きゅう', ?1, '', '')",
            [REST],
        )
        .unwrap();
        let word = "rest (きゅう) + day (じつ) = **holiday**\nA day to rest.";
        save(&conn, "休日", "A day to rest.", data).unwrap();
        let cards = |conn: &Connection| of(conn, "休日", word).unwrap().unwrap()["cards"].clone();
        assert_eq!(cards(&conn), json!({}));
        save(&conn, "休", "A person leans on a tree.", data).unwrap();
        let found = cards(&conn);
        assert_eq!(
            found["休"]["parts"],
            json!([["person", "亻"], ["tree", "木"]])
        );
        assert!(found.get("日").is_none());
    }
}
