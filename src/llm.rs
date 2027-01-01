//! Text written by Claude: a mnemonic and three example sentences for each
//! item. It runs the owner's own `claude` command, so this app never sees a
//! key. Without that command everything else still works.

use crate::items::Item;
use crate::kana::{is_all_kana, is_kanji, norm_reading, RubyPart};
use crate::{anchors, components, course, dict, items};
use anyhow::{anyhow, bail, ensure, Context, Result};
use rusqlite::functions::FunctionFlags;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

/// Model and effort.
const WRITER_MODEL: (&str, &str) = ("sonnet", "medium");

/// Rates sentences: short questions, so little effort.
const RATER_MODEL: (&str, &str) = ("sonnet", "low");

const RATER: &str = r#"You check example sentences for learners of Japanese against a JLPT level. Reply with JSON only.
You get a list of {id, level, card, ja}. The word or kanji in "card" is what is being learned: ignore how hard that word itself is.
A sentence is too hard if any other word or any grammar in it is clearly above the level, or if it is much longer than suits it (N5: one short clause; N4: at most two easy clauses). Names of well-known places, and loanwords that are the same in English, are fine at every level. When in doubt it is fine.
Answer with the ids of the sentences that are too hard: {"hard": [3, 8]}"#;

const BLOCKED: [&str; 24] = [
    "jew", "jews", "jap", "japs", "chink", "nazi", "coon", "sexy", "tit", "tits", "whore",
    "wanikani", "puke", "titi", "tite", "pekpek", "puta", "gago", "bobo", "kantot", "libog",
    "suso", "utong", "pwet",
];

const WRITER: &str = r#"You write study notes for an adult learner of Japanese around JLPT N3.
You get a JSON list of cards. Reply with JSON only: a list with one object per card, same "id":
{"id": 1, "parts": [{"en": "...", "kana": "..."}], "sound": "...", "reading": "...", "meaning": "...", "looks": "...", "story": "...", "sentences": [{"ja": "...", "en": "..."}]}

write_mnemonic false: leave out parts, sound, reading, meaning, looks and story. sentences: exactly as many as the card's "sentences_wanted", which may be 0.

The mnemonic has one job: hearing or seeing the card must bring back the meaning, at once, a week later. It is funny because the picture is absurd, not because the text is clever.
It must never feel forced. Before you answer, silently think of at least four sound words, in English and in Tagalog, and take the one that sounds closest and leads to the meaning by itself.
The learner speaks English and Tagalog. Tagalog vowels are the same as Japanese ones, so a Tagalog word is often the closer match.
"rejected", if present, is an earlier text for this card and what was wrong with it: take a different idea.

meaning: the main English meaning, 1 to 3 words, exactly as it appears in the story.

parts (kanji): "pieces" lists the shapes in it, each with its fixed names. Pick two to four of them that you can really see side by side, on top of or inside each other, and that together make up the whole kanji. Prefer big pieces with a clear meaning (時: 日 sun + 寺 temple, not 日 + 土 + 寸). Give them in writing order. A single stroke, dot or katakana is a part only if there is nothing better. Together they must have about as many strokes as the kanji. Pieces overlap, so leave out those that repeat another (新: 立 stand + 木 tree + 斤 axe, not 辛 as well): "en" is one of the listed names, exactly, "kana" is the shape. If "pieces" is empty, or no honest choice exists, parts is [].

There are two kinds of hook for a word.
1. parts: for every word of two or more kanji, or of a kanji with a number or a katakana word (１０万: ten じゅう + ten thousand まん; アメリカ人: America あめりか + person じん), because the learner remembers best when the kanji themselves turn into the meaning. Give the pieces in order: "en" is the plain meaning of the piece, 1 to 3 words, "kana" how the piece is read in this word. All kana together must be exactly the reading. 週末: [{"en": "week", "kana": "しゅう"}, {"en": "end", "kana": "まつ"}]. A kanji keeps its okurigana: 手作り: hand て, make づくり. Then leave sound, reading and looks empty. If the kanji explain the word only loosely, find the scene in which they do. The story links the pieces to the meaning in one vivid everyday scene and has no sound words in it. Example for 手作り: "You made this bowl with your own hands, so it is proudly homemade."
   For these stories, a light, dry joke that the pieces themselves make: everyday Filipino life (titas, Filipino time, videoke, the ice cream tub full of fish) or Japanese life (konbini, silent trains, endless bowing). Never try hard: no shouting, no explosions, no joke tacked on. If none comes naturally, be plain and clear. At most 20 words. Use the words of every "en" and the meaning, and make them the only things worth remembering: the pieces must CAUSE or EXPLAIN the meaning. No other striking object, person, animal or punchline, because the learner then remembers that instead. Bad, 言い方 (say + way = wording): "The way you say 'nice haircut' sounds so wrong that your wording gets you chased with scissors." Haircut and scissors have nothing to do with it. Good: "The way you say sorry matters, so choose your wording with care."
   Only if the reading can't be divided over the kanji (大人 おとな, 今日 きょう): "kana" is the kanji itself, [{"en": "big", "kana": "大"}, {"en": "person", "kana": "人"}]; looks is ONE sentence of 6 to 20 words in which these pieces turn into the meaning, with the words of every "en" and the meaning in it; and sound, reading and story are the sound hook of 2.
2. sound: for kanji cards and for words with one kanji or none. Then parts is [] for a word.

sound (kanji and vocab; empty for a component or a word divided into parts): 1 to 3 ordinary words that sound like the reading: English, or Tagalog that every Filipino knows (kanin, walis, bangus), or a mix.
- Compare the sounds, not the spelling: the first syllable must have the same consonant and the same vowel as the reading. "cake" fits けい; "carrot" doesn't fit か.
- Write only the word here. In the story, give the meaning of a Tagalog word in brackets the first time: "a bangus (milkfish)".
- "anchors" lists the fixed picture for a sound, such as しゅう = shoe, or まん = mangga (mango) with the meaning of a Tagalog word in brackets. These are the same on every card, so use exactly those words for those sounds, joined in order when there are several (しゅう + まつ: shoe mats).
- Skip the anchors only if one everyday word or phrase matches the whole reading clearly better, or if the Japanese word itself is known in English.
- If the meaning itself, in English or Tagalog, already sounds like the reading, that word is the sound, before any anchor: 買 ばい is "buy", not "bye-bye". The story then only says so: "ばい sounds just like the English word buy."
- Never nonsense syllables. A partial match of the first part is better than a forced full one.
reading (kanji and vocab): the hiragana that sound stands for: the whole reading of a word, or the most useful reading of a kanji, without okurigana.

looks (kanji with parts): the main memory hook. ONE sentence, 5 to 16 words, in which the parts come together and CAUSE or EXPLAIN the meaning, so that seeing the parts gives the meaning. Nothing else in it may stand out: no other striking object, person, animal, name or joke, because the learner would remember that instead. Make it funny, but let the joke come from the parts and the meaning themselves (物, cow + not = thing: "It is not a cow. That is all anyone can say about this thing."). If no joke fits, be clear. Never explain with strokes such as a slash or a dot if the part can be something real. It must contain the name of every part and the meaning. It is a small logical scene, not a list: 休 (person + tree = rest): "A person leans against a tree and finally gets some rest." 男 (field + power = man): "All the power in the rice field comes from one sweating man."
"keep", if present, is the sound hook that stays: take its meaning, and leave sound, reading and story empty.

looks (component, and kanji without parts): at most 14 words, saying how the shape shows the meaning, using only the one to three parts that are easiest to see. Plain and visual.
looks (vocab): empty, except for a reading that can't be divided.

story: ONE sentence, at most 16 words. With a sound: only the sound thing and the meaning are worth remembering in it; nothing else may stand out.
- It must make sense as a tiny scene: a reader who knows nothing about the card sees why the sound thing leads to the meaning. No "somehow", no missing step.
- One picture only. The sound thing must DO, CAUSE or BECOME the meaning. Example for 週末 (shoe mats, weekend): "All weekend you lie face down on the shoe mats, because that is as far as you got."
- Prefer "you" or "your": things that happen to you are remembered. Concrete and physical. A little silly is fine if the sound thing itself is what is silly.
- Nothing that isn't needed: no extra characters, names, places, numbers or side jokes. If a detail can go, drop it.
- It must contain the exact words of the meaning, and of sound if there is one (sound words may be split up). For a component: the exact meaning.
- Test it: with the story in mind, does the sound alone give you the meaning? If the meaning could be swapped for another word, write a different one.
- Kind humour only: no pun on a nationality, ethnic group, religion or body, nothing crude or cruel. Be original: do not repeat or imitate WaniKani, Heisig or any other course, and don't use their names for parts.

ja: a natural everyday sentence that uses the card, at the card's "level" (JLPT). The words around the card and the grammar are of that level or easier, never harder:
- N5: 4 to 8 words, one clause; です/ます, て-form, たい, から; the first 800 words.
- N4: 5 to 11 words; plain forms, たら, と思う, てしまう, ながら, passive; the first 1,500 words.
- N3: 7 to 15 words; ように, はず, わけ, ために, ばかり; everyday life, work, news in simple words.
- N2: 8 to 18 words; に対して, とは限らない, ものの; articles and opinions.
- N1: up to 20 words; formal and written language is fine.
Kanji more than one level harder are refused: choose another word, or write a common word in kana if people often do.
 The sentences of one card, and the ones listed in "already", must show different situations and grammar. For a kanji, use a different common word containing it each time, with its different readings if they are common.
- Mark the reading of every kanji like {毎日|まいにち}{魚|さかな}を{食|た}べる。 Each kanji must be inside such braces, with hiragana after the bar. Keep okurigana outside.
- For vocab, use exactly the given written form and reading. Ordinary conjugation is fine.
en: a natural English translation."#;

/// Says which mnemonics are forced. Strict, because the writer isn't.
const JUDGE: &str = r#"You check memory hooks for Japanese cards. The learner is an adult who speaks English and Tagalog.
You get a JSON list of cards. Reply with JSON only: a list with one object per card, same "id":
{"id": 1, "sound": 1-5, "link": 1-5, "build": 1-5, "focus": 1-5, "why": "at most 15 words: the main weakness, or empty"}
A word of two or more kanji must start with its pieces; a sound text without them gets a "link" of at most 3. Say so in "why".

There are two kinds of text. Most start with **sound words** (the reading they stand for) = **meaning**, then maybe a line on the shape, then a story. Others start with the pieces of a word: week (しゅう) + end (まつ) = **weekend**, then a story; for those, "sound" is 5, and "link" says whether the pieces honestly give the meaning and the story fits.

sound: how close the sound words, said aloud in English or Tagalog, are to that reading. 5: nearly the same. 4: first syllable right, the rest close. 3: only roughly alike, or a wrong vowel at the start. 2: a stretch. 1: no.
"anchors" are fixed pictures for sounds. A text that uses a different word for one of these sounds gets at most 3, unless its own word is at least as close.
link: does the story lead from the sound thing to the meaning by itself? 5: obvious and vivid, the meaning can't be swapped. 4: clear. 3: works, but arbitrary: another meaning would fit as well. 2: forced or confusing. 1: no link.
build: only for a text that starts with its parts, such as person (亻) + tree (木) = **rest**, and a sentence on them; otherwise 5. Do these parts really make up this kanji, and does the sentence turn them into the meaning in a way that makes sense? 5: once read, the parts give you the meaning. 4: clear and logical. 3: the parts are named, but the meaning is just added. 2: forced. 1: wrong parts. "sound" and "link" are about the sound hook below it.
focus: is every striking thing in the text a part or piece, the sound thing, or the meaning? Judge the line on the parts and the story apart; the worse one counts. 5: nothing else to remember. 4: a plain everyday setting that helps. 3: one extra object, person or joke that draws attention. 2: the extra thing is what you remember, such as scissors in a story for "wording". 1: the pieces are lost in it. Also at most 3 if a line is longer than 18 words, or if a piece is missing from its line, or is used in a sense that doesn't help the meaning.
Judge honestly and use the whole scale. Being funny doesn't make up for being forced."#;

/// The `claude` command, if there is one.
#[derive(Clone, Debug)]
pub struct Llm {
    program: PathBuf,
}

impl Llm {
    pub fn new(program: impl Into<PathBuf>) -> Llm {
        Llm {
            program: program.into(),
        }
    }

    pub fn find() -> Option<Llm> {
        if cfg!(target_os = "ios") {
            return None;
        }
        // An app that isn't started from a terminal has a short PATH.
        let paths = std::env::var_os("PATH").unwrap_or_default();
        let usual = dirs::home_dir().map(|h| h.join(".local/bin"));
        std::env::split_paths(&paths)
            .chain(usual)
            .chain(["/opt/homebrew/bin".into(), "/usr/local/bin".into()])
            .map(|dir| dir.join("claude"))
            .find(|p| p.is_file())
            .map(Llm::new)
    }

    /// One question, one answer: no tools, no saved session, and an empty
    /// folder so no project files are read.
    pub(crate) fn ask(
        &self,
        (model, effort): (&str, &str),
        system: &str,
        input: &Value,
        limit: Duration,
    ) -> Result<Value> {
        let folder = std::env::temp_dir().join("kanji-app-llm");
        std::fs::create_dir_all(&folder)?;
        let mut child = Command::new(&self.program)
            .args(["-p", "--model", model, "--system-prompt", system])
            .args(["--effort", effort])
            .args(["--tools", "", "--setting-sources", ""])
            .args(["--strict-mcp-config", "--no-session-persistence"])
            .args(["--output-format", "json"])
            .current_dir(folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("can't run {}", self.program.display()))?;
        if let Some(mut stdin) = child.stdin.take() {
            // A failed write shows up as a bad answer below.
            let _ = stdin.write_all(input.to_string().as_bytes());
        }
        let mut stdout = child.stdout.take().context("claude has no output")?;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut text = String::new();
            let read = stdout.read_to_string(&mut text).map(|_| text);
            let _ = tx.send(read);
        });
        let text = rx.recv_timeout(limit);
        if text.is_err() {
            let _ = child.kill();
        }
        let _ = child.wait();
        let text = text.context("Claude took too long")??;
        let reply: Value = serde_json::from_str(&text).context("claude gave no answer")?;
        let result = reply["result"].as_str().unwrap_or_default();
        ensure!(reply["is_error"] != true, "claude: {result}");
        let start = result.find(['{', '[']).context("no JSON in the answer")?;
        let end = result.rfind(['}', ']']).context("no JSON in the answer")?;
        serde_json::from_str(result.get(start..=end).unwrap_or_default())
            .context("the answer isn't valid JSON")
    }
}

// ---------------------------------------------------------------- mnemonics and sentences

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StudyText {
    pub mnemonic: String,
    pub sentences: Vec<Example>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Example {
    pub ja: Vec<RubyPart>,
    pub en: String,
}

/// Ends the first line of a mnemonic: "**shoe mats** (しゅうまつ) = **weekend**".
/// Text without it is from an earlier version and is written again.
const MARK: &str = " = **";

/// How many example sentences a word or kanji gets.
pub const SENTENCES: usize = 3;

/// What the writer needs to know about an item.
#[derive(Debug, Clone)]
pub struct Brief {
    pub kind: String,
    pub characters: String,
    pub reading: String,
    about: Value,
    readings: Vec<String>,
    /// What is there already; writing adds to it.
    have: Stored,
    /// Shapes in a kanji with their names; the parts are chosen from these.
    pieces: Vec<Shape>,
    /// Of a kanji.
    strokes: Option<i64>,
    /// A sound hook that stays while the rest is written again.
    keep: Option<Kept>,
}

#[derive(Debug, Clone, Serialize)]
struct Shape {
    shape: String,
    names: Vec<String>,
    /// The smallest components it is made of.
    #[serde(skip)]
    made_of: Vec<String>,
    #[serde(skip)]
    strokes: Option<i64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
struct Kept {
    sound: String,
    reading: String,
    meaning: String,
    story: String,
}

/// The sound hook of a kanji text: its last hook line and the last line.
fn kept(text: &str) -> Option<Kept> {
    let hook = text.lines().rfind(|l| l.starts_with("**"))?;
    let (sound, rest) = hook.strip_prefix("**")?.split_once("** (")?;
    let (reading, meaning) = rest.split_once(&format!("){MARK}"))?;
    Some(Kept {
        sound: sound.into(),
        reading: reading.into(),
        meaning: meaning.trim_end_matches('*').into(),
        story: text.lines().last()?.into(),
    })
}

/// Shapes that fit into this kanji: its components, and bigger ones made of
/// nothing else, such as 寺 in 時.
fn pieces(conn: &Connection, kanji: &str) -> Result<Vec<Shape>> {
    let small = dict::components(conn, kanji)?;
    if small.is_empty() {
        return Ok(Vec::new());
    }
    let mut shapes: Vec<(String, Vec<String>)> = Vec::new();
    for c in &small {
        // 舌 in 活 also stands for the 口 and 十 inside it.
        let mut made_of = dict::components(conn, c)?;
        made_of.push(c.clone());
        shapes.push((c.clone(), made_of));
    }
    let shapes_in = |list: &[String]| list.iter().filter(|c| !is_stroke(c)).count();
    // Common kanji and the shapes that have a card.
    let all = conn
        .prepare_cached(
            "SELECT literal FROM kanji_dict WHERE grade <= 8 OR literal IN
                (SELECT characters FROM item WHERE kind = 'component')",
        )?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for k in all {
        let made_of = dict::components(conn, &k)?;
        let inside = made_of.iter().any(|c| !is_stroke(c))
            && made_of.iter().all(|c| is_stroke(c) || small.contains(c));
        // The same set of components means another whole kanji, not a part.
        if k != kanji && inside && shapes_in(&made_of) < shapes_in(&small) && !small.contains(&k) {
            shapes.push((k, made_of));
        }
    }
    let mut out = Vec::new();
    for (shape, made_of) in shapes {
        let mut names: Vec<String> = Vec::new();
        names.extend(components::own_name(&shape).map(String::from));
        for kind in ["component", "kanji"] {
            if let Some(i) = items::find(conn, kind, &shape, "")? {
                names.extend(i.meanings);
            }
        }
        names.extend(components::names(conn, &shape)?);
        let mut seen = HashSet::new();
        names.retain(|n| seen.insert(n.to_lowercase()));
        names.truncate(3);
        if !names.is_empty() {
            out.push(Shape {
                shape: printed(&shape).into(),
                names,
                made_of,
                strokes: strokes(conn, &shape)?,
            });
        }
    }
    Ok(if out.len() < 2 { Vec::new() } else { out })
}

/// Strokes of a kanji or of a shape inside one.
fn strokes(conn: &Connection, shape: &str) -> Result<Option<i64>> {
    let small = match printed(shape) {
        "亻" | "𠂉" | "𠆢" | "刂" | "冫" | "卩" | "ナ" | "メ" | "丷" | "マ" | "ユ" => {
            2
        }
        "氵" | "扌" | "忄" | "犭" | "艹" | "⺌" | "⻌" | "阝" | "ヨ" => 3,
        "攵" | "灬" | "礻" | "耂" | "ホ" => 4,
        "衤" | "罒" => 5,
        _ => 0,
    };
    if small > 0 {
        return Ok(Some(small));
    }
    let query = "SELECT strokes FROM kanji_dict WHERE literal = ?1";
    let found = conn.query_row(query, [shape], |r| r.get::<_, Option<i64>>(0));
    Ok(found.optional()?.flatten())
}

/// Shapes as they look in print; the cards use look-alike katakana.
fn printed(shape: &str) -> &str {
    match shape {
        "ｲ" => "亻",
        "ネ" => "礻",
        "ム" => "厶",
        other => other,
    }
}

/// Text as it is kept in the database.
#[derive(Debug, Clone, Default)]
struct Stored {
    mnemonic: String,
    sentences: Vec<Sentence>,
}

impl Brief {
    fn wanted(&self) -> usize {
        match self.kind.as_str() {
            "component" => 0,
            _ => SENTENCES.saturating_sub(self.have.sentences.len()),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Sentence {
    pub ja: String,
    pub en: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Piece {
    pub en: String,
    pub kana: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Draft {
    id: usize,
    /// The pieces of a word, instead of a sound.
    #[serde(default)]
    pub parts: Vec<Piece>,
    #[serde(default)]
    pub sound: String,
    #[serde(default)]
    pub reading: String,
    #[serde(default)]
    pub meaning: String,
    #[serde(default)]
    pub looks: String,
    #[serde(default)]
    pub story: String,
    #[serde(default)]
    pub sentences: Vec<Sentence>,
}

/// Fixed pictures for the on'yomi that are heard in `reading` (all of them
/// for a single kanji).
fn anchors_for(conn: &Connection, characters: &str, reading: &str) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let mut from = 0;
    let heard = norm_reading(reading);
    for k in items::kanji_in(characters) {
        let on = dict::kanji_info(conn, &k)?
            .map(|i| i.on)
            .unwrap_or_default();
        let mut on: Vec<String> = on.iter().map(|r| norm_reading(r)).collect();
        on.sort_by_key(|r| std::cmp::Reverse(r.len()));
        for r in on {
            let at = heard[from..].find(&r);
            if let (Some(word), true) = (anchors::anchor(&r), reading.is_empty() || at.is_some()) {
                out.push(format!("{r} = {word}"));
                if let Some(at) = at.filter(|_| !reading.is_empty()) {
                    from += at + r.len();
                    break;
                }
            }
        }
    }
    Ok(out)
}

/// With `fresh`, everything is written anew; otherwise only what is missing.
pub fn brief(conn: &Connection, item: &Item, fresh: bool) -> Result<Brief> {
    let mut about = json!({
        "kind": item.kind, "characters": item.characters,
        "meanings": item.meanings.iter().take(4).collect::<Vec<_>>(),
    });
    if item.kind != "component" {
        about["level"] = json!(course::JLPT[course::jlpt(&item.characters)]);
    }
    let mut shapes = Vec::new();
    match item.kind.as_str() {
        "kanji" => {
            if let Some(info) = dict::kanji_info(conn, &item.characters)? {
                about["onyomi"] = json!(info.on);
                about["kunyomi"] = json!(info.kun);
            }
            let mut parts = Vec::new();
            for c in dict::components(conn, &item.characters)? {
                let names = components::names(conn, &c)?;
                parts.push(json!({ "part": c, "name": names.first() }));
            }
            about["components"] = json!(parts);
            shapes = pieces(conn, &item.characters)?;
            about["pieces"] = json!(shapes);
        }
        "vocab" => {
            about["reading"] = json!(item.reading);
            let mut parts = Vec::new();
            for k in items::kanji_in(&item.characters) {
                let meanings = dict::kanji_info(conn, &k)?.map(|i| i.meanings);
                parts.push(
                    json!({ "kanji": k, "meaning": meanings.and_then(|m| m.into_iter().next()) }),
                );
            }
            about["kanji"] = json!(parts);
        }
        _ => {}
    }
    if item.kind != "component" {
        about["anchors"] = json!(anchors_for(conn, &item.characters, &item.reading)?);
    }
    Ok(Brief {
        readings: item.readings.iter().map(|r| norm_reading(r)).collect(),
        kind: item.kind.clone(),
        characters: item.characters.clone(),
        reading: item.reading.clone(),
        about,
        pieces: shapes,
        strokes: strokes(conn, &item.characters)?,
        keep: None,
        have: if fresh {
            Stored::default()
        } else {
            let mut have = stored(conn, item)?.unwrap_or_default();
            if !have.mnemonic.contains(MARK)
                || unbuilt(&item.kind, &item.characters, &have.mnemonic)
            {
                have.mnemonic.clear();
            }
            have
        },
    })
}

/// A word of several pieces whose mnemonic doesn't start from them.
fn unbuilt(kind: &str, characters: &str, mnemonic: &str) -> bool {
    kind == "vocab"
        && items::compound(characters)
        && !mnemonic.lines().next().unwrap_or("").contains(" + ")
}

/// Items without text yet, the ones being studied first.
pub fn missing(conn: &Connection, limit: i64) -> Result<Vec<Brief>> {
    conn.create_scalar_function(
        "unbuilt",
        3,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |c| {
            let text = |i| c.get::<String>(i);
            Ok(unbuilt(&text(0)?, &text(1)?, &text(2)?))
        },
    )?;
    let ids = conn
        .prepare(&format!(
            "SELECT id FROM item WHERE characters <> '' AND {}
                AND NOT EXISTS (SELECT 1 FROM study_text s WHERE s.kind = item.kind
                    AND s.characters = item.characters AND s.reading = item.reading
                    AND instr(s.mnemonic, '{MARK}') > 0
                    AND NOT unbuilt(s.kind, s.characters, s.mnemonic)
                    AND (s.kind = 'component' OR length(s.sentence)
                        - length(replace(s.sentence, char(10), '')) >= {}))
             ORDER BY stage = 9, stage, id LIMIT ?1",
            items::SHOWN,
            SENTENCES - 1
        ))?
        .query_map([limit], |r| r.get::<_, i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut out = Vec::new();
    for id in ids {
        if let Some(item) = items::get(conn, id)? {
            out.push(brief(conn, &item, false)?);
        }
    }
    Ok(out)
}

/// Write text for a batch. Each draft is checked; bad ones are returned as
/// errors so the caller can try those again. Slow: don't hold the database.
pub fn write(llm: &Llm, briefs: &[Brief]) -> Result<Vec<Result<Draft>>> {
    let cards: Vec<Value> = briefs
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let mut card = b.about.clone();
            card["id"] = json!(i);
            card["write_mnemonic"] = json!(b.have.mnemonic.is_empty());
            card["sentences_wanted"] = json!(b.wanted());
            let already: Vec<&str> = b.have.sentences.iter().map(|s| s.ja.as_str()).collect();
            card["already"] = json!(already);
            if let Some(keep) = &b.keep {
                card["keep"] = json!(keep);
            }
            card
        })
        .collect();
    let limit = Duration::from_secs(60 + 15 * briefs.len() as u64);
    let reply = llm.ask(WRITER_MODEL, WRITER, &json!(cards), limit)?;
    let list = match reply {
        Value::Array(list) => list,
        one => vec![one],
    };
    let drafts: Vec<Draft> = list
        .into_iter()
        .filter_map(|d| serde_json::from_value(d).ok())
        .collect();
    Ok(briefs
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let draft = drafts.iter().find(|d| d.id == i);
            let mut draft = draft.context("left out of the answer")?.clone();
            if let Some(keep) = b.keep.clone() {
                draft.sound = keep.sound;
                draft.reading = keep.reading;
                draft.meaning = keep.meaning;
                draft.story = keep.story;
            }
            check(b, &draft)?;
            Ok(draft)
        })
        .collect())
}

/// Split "{食|た}べる" into text with its reading.
pub fn parse_ruby(marked: &str) -> Result<Vec<RubyPart>> {
    let mut out = Vec::new();
    let mut rest = marked;
    let plain = |text: &str| -> Result<Option<RubyPart>> {
        ensure!(
            !text.contains(['{', '}', '|']),
            "broken reading marks in {marked}"
        );
        ensure!(
            !text.chars().any(is_kanji),
            "a kanji has no reading in {marked}"
        );
        Ok((!text.is_empty()).then(|| RubyPart {
            text: text.into(),
            ruby: None,
        }))
    };
    while let Some((before, after)) = rest.split_once('{') {
        out.extend(plain(before)?);
        let (group, tail) = after.split_once('}').context("unclosed {")?;
        let (text, ruby) = group.split_once('|').context("no reading in { }")?;
        ensure!(
            !text.is_empty() && !ruby.is_empty() && is_all_kana(ruby),
            "bad reading in {{{group}}}"
        );
        out.push(RubyPart {
            text: text.into(),
            // Kana needs no reading above it.
            ruby: (!is_all_kana(text)).then(|| ruby.into()),
        });
        rest = tail;
    }
    out.extend(plain(rest)?);
    Ok(out)
}

/// A draft must have everything that was asked for.
fn check(b: &Brief, d: &Draft) -> Result<()> {
    if b.have.mnemonic.is_empty() {
        check_mnemonic(b, d)?;
    }
    let (got, wanted) = (d.sentences.len(), b.wanted());
    ensure!(got >= wanted, "{got} sentences instead of {wanted}");
    for s in d.sentences.iter().take(wanted) {
        check_sentence(b, s)?;
    }
    Ok(())
}

/// Three short lines: the hook, how it looks, and the story.
fn mnemonic(b: &Brief, d: &Draft) -> String {
    let (sound, meaning) = (d.sound.trim(), d.meaning.trim());
    let (looks, story) = (d.looks.trim().trim_end_matches('.'), d.story.trim());
    let stop = if looks.ends_with(['!', '?']) { "" } else { "." };
    let parts: Vec<String> = d
        .parts
        .iter()
        .map(|p| format!("{} ({})", p.en.trim(), p.kana.trim()))
        .collect();
    match b.kind.as_str() {
        "component" => format!("{looks}{MARK}{meaning}**\n{story}"),
        _ if !parts.is_empty() && !divided(b, d) => format!(
            "{}{MARK}{meaning}**\n{looks}{stop}\n**{sound}** ({}){MARK}{meaning}**\n{story}",
            parts.join(" + "),
            d.reading
        ),
        "kanji" => format!(
            "**{sound}** ({}){MARK}{meaning}**\n{looks}\n{story}",
            d.reading
        ),
        _ if !parts.is_empty() => format!("{}{MARK}{meaning}**\n{story}", parts.join(" + ")),
        _ => format!("**{sound}** ({}){MARK}{meaning}**\n{story}", d.reading),
    }
}

/// Whether the pieces of a word share out its reading. Those of a kanji, and
/// of a word such as 大人, are shapes; the sound comes after them.
fn divided(b: &Brief, d: &Draft) -> bool {
    let kana: String = d.parts.iter().map(|p| p.kana.trim()).collect();
    b.kind == "vocab" && !d.parts.is_empty() && !kana.chars().any(is_kanji)
}

fn check_mnemonic(b: &Brief, d: &Draft) -> Result<()> {
    let count = |s: &str| s.split_whitespace().count();
    let has = |text: &str, part: &str| {
        let text = text.to_lowercase();
        let mut words = part
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty());
        words.all(|w| text.contains(&w.to_lowercase()))
    };
    let component = b.kind == "component";
    ensure!(
        (1..=4).contains(&count(&d.meaning)),
        "meaning is {:?}",
        d.meaning
    );
    ensure!(
        (4..=20).contains(&count(&d.story)),
        "story has {} words",
        count(&d.story)
    );
    ensure!(
        has(&d.story, &d.meaning),
        "{} isn't in: {}",
        d.meaning,
        d.story
    );
    if b.kind != "vocab" {
        ensure!(
            (3..=20).contains(&count(&d.looks)),
            "looks has {} words",
            count(&d.looks)
        );
    }
    let several = b.kind == "vocab" && items::compound(&b.characters);
    ensure!(
        !several || !d.parts.is_empty(),
        "a word of several pieces needs parts"
    );
    if component || d.parts.is_empty() || divided(b, d) {
        // Nothing to compare the shapes with.
    } else {
        if b.kind == "kanji" {
            check_parts(b, d)?;
        } else {
            let shapes: String = d.parts.iter().map(|p| p.kana.trim()).collect();
            let kanji: String = b.characters.chars().filter(|c| is_kanji(*c)).collect();
            ensure!(
                d.parts.len() > 1 && shapes == kanji,
                "{shapes} isn't {kanji}"
            );
        }
        ensure!(
            has(&d.looks, &d.meaning),
            "no {} in: {}",
            d.meaning,
            d.looks
        );
        for p in &d.parts {
            ensure!(has(&d.looks, &p.en), "no {} in: {}", p.en, d.looks);
        }
    }
    if divided(b, d) {
        ensure!(d.parts.len() > 1, "pieces don't fit");
        let kana: String = d.parts.iter().map(|p| p.kana.as_str()).collect();
        ensure!(
            norm_reading(&kana) == norm_reading(&b.reading),
            "the pieces give {kana}, not {}",
            b.reading
        );
        ensure!(
            d.parts.iter().all(|p| (1..=4).contains(&count(&p.en))),
            "a piece has no short meaning"
        );
        for p in &d.parts {
            ensure!(has(&d.story, &p.en), "no {} in: {}", p.en, d.story);
        }
    } else if !component {
        ensure!((1..=5).contains(&count(&d.sound)), "sound is {:?}", d.sound);
        ensure!(has(&d.story, &d.sound), "{} isn't in: {}", d.sound, d.story);
        let r = norm_reading(&d.reading);
        let fits = |x: &String| !r.is_empty() && x.starts_with(&r);
        let whole = norm_reading(&b.characters);
        ensure!(
            b.readings.iter().any(fits) || whole.starts_with(&r) && is_all_kana(&whole),
            "{} isn't read {r}",
            b.characters
        );
    }
    check_words(&mnemonic(b, d))
}

/// Sound puns go wrong with some words, whatever the prompt says.
fn check_words(text: &str) -> Result<()> {
    let lower = text.to_lowercase();
    let word = lower
        .split(|c: char| !c.is_ascii_alphabetic())
        .find(|w| BLOCKED.contains(w));
    if let Some(word) = word {
        bail!("mnemonic uses \"{word}\"");
    }
    Ok(())
}

/// Single strokes, which KRADFILE lists for one kanji and not for the next.
fn is_stroke(component: &str) -> bool {
    matches!(
        component,
        "丨" | "丿" | "一" | "丶" | "亅" | "乚" | "乙" | "𠂉" | "ハ" | "丷" | "亠"
    )
}

/// The parts must be in the kanji, have their fixed names and leave out
/// nothing that can be seen.
fn check_parts(b: &Brief, d: &Draft) -> Result<()> {
    ensure!((2..=4).contains(&d.parts.len()), "{} parts", d.parts.len());
    let mut covered: Vec<&String> = Vec::new();
    let mut drawn = Some(0);
    for p in &d.parts {
        let shape = b.pieces.iter().find(|s| s.shape == p.kana.trim());
        let shape = shape.with_context(|| format!("{} isn't in {}", p.kana, b.characters))?;
        let same = |n: &String| n.eq_ignore_ascii_case(p.en.trim());
        ensure!(shape.names.iter().any(same), "{} isn't {}", p.kana, p.en);
        covered.extend(&shape.made_of);
        drawn = drawn.zip(shape.strokes).map(|(a, b)| a + b);
    }
    // The components overlap (辛 and 立 in 新), so the right number of strokes
    // is as good as naming them all.
    if let Some((drawn, all)) = drawn.zip(b.strokes) {
        if (drawn - all).abs() <= 1 {
            return Ok(());
        }
    }
    let all: HashSet<&String> = b.pieces.iter().flat_map(|s| &s.made_of).collect();
    // The list of components often has a stray stroke or two.
    if let Some(left) = all.iter().find(|c| !is_stroke(c) && !covered.contains(c)) {
        bail!("{left} is left out of {}", b.characters);
    }
    Ok(())
}

/// No kanji more than one level harder than the card, apart from its own.
/// One is fine: 私 and 便利 are easy words with an N4 or N3 kanji.
pub fn check_level(text: &str, level: usize, own: &str) -> Result<()> {
    let hard =
        |c: &char| is_kanji(*c) && !own.contains(*c) && course::jlpt(&c.to_string()) > level + 1;
    if let Some(c) = text.chars().find(hard) {
        bail!("{c} is too hard for {}: {text}", course::JLPT[level]);
    }
    Ok(())
}

/// A sentence must really contain the item, read the right way.
fn check_sentence(b: &Brief, d: &Sentence) -> Result<()> {
    ensure!(!d.en.trim().is_empty(), "no translation");
    ensure!(
        !d.ja.contains('\n') && !d.en.contains('\n'),
        "more than one line"
    );
    let parts = parse_ruby(&d.ja)?;
    let text: String = parts.iter().map(|p| p.text.as_str()).collect();
    check_level(&text, course::jlpt(&b.characters), &b.characters)?;
    if b.kind == "kanji" {
        ensure!(
            text.contains(&b.characters),
            "{} isn't in: {text}",
            b.characters
        );
        return Ok(());
    }
    // The end of a verb or adjective changes, so compare what comes before it.
    let word = b.characters.trim_matches(['〜', '～']);
    let ending = if word.chars().any(is_kanji) {
        let kana = word
            .chars()
            .rev()
            .take_while(|c| is_all_kana(&c.to_string()));
        kana.count()
    } else {
        usize::from(word.chars().count() > 2)
    };
    let stem = |s: &str| -> String {
        let n = s.chars().count().saturating_sub(ending);
        s.chars().take(n).collect()
    };
    let reading = if b.reading.is_empty() {
        word
    } else {
        b.reading.as_str()
    };
    let (stem_text, stem_kana) = (stem(word), norm_reading(&stem(reading)));
    // する and 来る also change before the ending: します, 来(き)ます.
    if word == "する" {
        ensure!(
            ["し", "す", "さ"].iter().any(|k| text.contains(k)),
            "no する in: {text}"
        );
        return Ok(());
    }
    let stems = match stem_kana.strip_suffix('く') {
        Some(start) if word.ends_with("来る") => {
            ["く", "き", "こ"].map(|k| format!("{start}{k}")).to_vec()
        }
        _ => vec![stem_kana],
    };
    let mut found = false;
    for (start, _) in text.match_indices(&stem_text) {
        found = true;
        // The reading of the pieces that this occurrence touches.
        let mut at = 0;
        let mut kana = String::new();
        for p in &parts {
            let piece = at..at + p.text.len();
            at = piece.end;
            if piece.start < start + stem_text.len() && start < piece.end {
                kana.push_str(p.ruby.as_deref().unwrap_or(&p.text));
            }
        }
        let kana = norm_reading(&kana);
        if stems.iter().any(|s| kana.contains(s.as_str())) {
            return Ok(());
        }
    }
    if found {
        bail!("{word} isn't read {reading} in: {text}");
    }
    bail!("{word} isn't in: {text}")
}

/// Save a checked draft, after what was there already.
pub fn save(conn: &Connection, b: &Brief, d: &Draft) -> Result<()> {
    let text = match b.have.mnemonic.as_str() {
        "" => mnemonic(b, d),
        old => old.to_string(),
    };
    let new = d.sentences.iter().take(b.wanted());
    let all: Vec<&Sentence> = b.have.sentences.iter().chain(new).collect();
    let ja: Vec<&str> = all.iter().map(|s| s.ja.trim()).collect();
    let en: Vec<&str> = all.iter().map(|s| s.en.trim()).collect();
    conn.execute(
        "INSERT OR REPLACE INTO study_text(kind, characters, reading, mnemonic, sentence, english)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            b.kind,
            b.characters,
            b.reading,
            text,
            ja.join("\n"),
            en.join("\n")
        ],
    )?;
    Ok(())
}

fn stored(conn: &Connection, item: &Item) -> Result<Option<Stored>> {
    Ok(conn
        .prepare_cached(
            "SELECT mnemonic, sentence, english FROM study_text
             WHERE kind = ?1 AND characters = ?2 AND reading = ?3",
        )?
        .query_row(params![item.kind, item.characters, item.reading], |r| {
            let (ja, en): (String, String) = (r.get(1)?, r.get(2)?);
            let pairs = ja.lines().zip(en.lines());
            Ok(Stored {
                mnemonic: r.get(0)?,
                sentences: pairs
                    .map(|(ja, en)| Sentence {
                        ja: ja.into(),
                        en: en.into(),
                    })
                    .collect(),
            })
        })
        .optional()?)
}

pub fn text(conn: &Connection, item: &Item) -> Result<Option<StudyText>> {
    let Some(stored) = stored(conn, item)? else {
        return Ok(None);
    };
    let mut sentences = Vec::new();
    for s in stored.sentences {
        sentences.push(Example {
            ja: parse_ruby(&s.ja)?,
            en: s.en,
        });
    }
    Ok(Some(StudyText {
        mnemonic: stored.mnemonic,
        sentences,
    }))
}

/// Fill in everything that is missing, several batches at a time.
/// Finished batches are saved at once, so a stopped run can be continued.
pub fn write_all(conn: &Connection, llm: &Llm, limit: i64, jobs: usize) -> Result<(usize, usize)> {
    let mut todo = missing(conn, limit)?;
    let total = todo.len();
    let mut done = 0;
    for _ in 0..3 {
        if todo.is_empty() {
            break;
        }
        let queue = std::sync::Mutex::new(todo.chunks(10));
        let mut failed: Vec<Brief> = Vec::new();
        let (tx, rx) = mpsc::channel();
        std::thread::scope(|scope| -> Result<()> {
            for _ in 0..jobs.max(1) {
                let (tx, queue) = (tx.clone(), &queue);
                scope.spawn(move || loop {
                    let batch = queue.lock().unwrap_or_else(|e| e.into_inner()).next();
                    let Some(batch) = batch else { break };
                    if tx.send((batch, write(llm, batch))).is_err() {
                        break;
                    }
                });
            }
            drop(tx);
            for (batch, result) in rx {
                match result {
                    Ok(drafts) => {
                        for (b, d) in batch.iter().zip(drafts) {
                            match d {
                                Ok(d) => {
                                    save(conn, b, &d)?;
                                    done += 1;
                                }
                                Err(e) => {
                                    println!("  again: {} ({e:#})", b.characters);
                                    failed.push(b.clone());
                                }
                            }
                        }
                    }
                    Err(e) => {
                        println!("  batch failed: {e:#}");
                        failed.extend_from_slice(batch);
                    }
                }
                println!("{done} of {total}");
            }
            Ok(())
        })?;
        todo = failed;
    }
    Ok((done, total))
}

/// How good a mnemonic is, 1 to 5; the worse of its two sides counts.
#[derive(Debug, Clone, Deserialize)]
struct Verdict {
    id: usize,
    sound: i64,
    link: i64,
    #[serde(default = "best")]
    build: i64,
    #[serde(default = "best")]
    focus: i64,
    #[serde(default)]
    why: String,
}

fn best() -> i64 {
    5
}

impl Verdict {
    fn score(&self) -> i64 {
        self.sound.min(self.link).min(self.build).min(self.focus)
    }
}

/// From this score on, a mnemonic is kept.
const GOOD: i64 = 4;

fn judge(llm: &Llm, cards: &[(&Brief, &str)]) -> Result<Vec<Option<Verdict>>> {
    let list: Vec<Value> = cards
        .iter()
        .enumerate()
        .map(|(i, (b, text))| {
            json!({ "id": i, "card": b.characters, "reading": b.reading,
                "meanings": b.about["meanings"], "anchors": b.about["anchors"], "pieces": b.about["pieces"], "text": text })
        })
        .collect();
    let limit = Duration::from_secs(120 + 5 * cards.len() as u64);
    let reply = llm.ask(WRITER_MODEL, JUDGE, &json!(list), limit)?;
    let verdicts: Vec<Verdict> = serde_json::from_value(reply)?;
    Ok((0..cards.len())
        .map(|i| verdicts.iter().find(|v| v.id == i).cloned())
        .collect())
}

/// Work through `list` in pieces, `jobs` at a time, keeping the order.
pub(crate) fn in_pieces<T: Sync, R: Send>(
    list: &[T],
    size: usize,
    jobs: usize,
    work: impl Fn(&[T]) -> Vec<R> + Sync,
) -> Vec<R> {
    let queue = std::sync::Mutex::new(list.chunks(size).enumerate());
    let done = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..jobs.max(1) {
            scope.spawn(|| loop {
                let next = queue.lock().unwrap_or_else(|e| e.into_inner()).next();
                let Some((n, piece)) = next else { break };
                let result = work(piece);
                let mut done = done.lock().unwrap_or_else(|e| e.into_inner());
                done.push((n, result));
                println!("  {} of {}", done.len(), list.len().div_ceil(size));
            });
        }
    });
    let mut done = done.into_inner().unwrap_or_else(|e| e.into_inner());
    done.sort_by_key(|(n, _)| *n);
    done.into_iter().flat_map(|(_, r)| r).collect()
}

/// Rate every mnemonic and write the forced ones again, up to three times.
/// `kind` is kanji, vocab, compound (words built from their kanji), sound (the
/// other words) or %.
/// The best version of each card stays. Returns (rated, weak, improved).
pub fn improve(
    conn: &Connection,
    llm: &Llm,
    limit: i64,
    kind: &str,
    jobs: usize,
) -> Result<(usize, usize, usize)> {
    let compound = kind == "compound";
    let sound = kind == "sound";
    let kind = if compound || sound { "vocab" } else { kind };
    let built = |text: &str| text.lines().next().unwrap_or("").contains(" + ");
    let ids = conn
        .prepare(&format!(
            "SELECT id FROM item WHERE kind <> 'component' AND kind LIKE ?2 AND characters <> ''
                AND {} ORDER BY stage = 9, stage, id LIMIT ?1",
            items::SHOWN
        ))?
        .query_map(params![limit, kind], |r| r.get::<_, i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut cards = Vec::new();
    for id in ids {
        if let Some(item) = items::get(conn, id)? {
            let b = brief(conn, &item, false)?;
            let text = &b.have.mnemonic;
            if !text.is_empty() && (!compound || built(text)) && (!sound || !built(text)) {
                cards.push(b);
            }
        }
    }
    let rate = |texts: &[(&Brief, &str)]| {
        in_pieces(texts, 25, jobs, |piece| {
            judge(llm, piece).unwrap_or_else(|e| {
                println!("  not rated: {e:#}");
                vec![None; piece.len()]
            })
        })
    };
    let texts: Vec<_> = cards
        .iter()
        .map(|b| (b, b.have.mnemonic.as_str()))
        .collect();
    let mut verdicts = rate(&texts);
    for (b, v) in cards.iter().zip(&mut verdicts) {
        if let (false, false, Some(v)) = (b.pieces.is_empty(), built(&b.have.mnemonic), v) {
            v.build = 1;
            v.why = format!("It isn't built from the parts of the kanji. {}", v.why);
        }
    }
    let rated = verdicts.iter().flatten().count();
    let mut weak: Vec<(Brief, Verdict)> = cards
        .iter()
        .cloned()
        .zip(verdicts)
        .filter_map(|(b, v)| v.filter(|v| v.score() < GOOD).map(|v| (b, v)))
        .collect();
    let (total, mut better) = (weak.len(), HashSet::new());
    println!("{total} of {rated} are forced");
    for _ in 0..3 {
        if weak.is_empty() {
            break;
        }
        let asks: Vec<Brief> = weak
            .iter()
            .map(|(b, v)| {
                let mut ask = b.clone();
                ask.about["rejected"] = json!({ "text": b.have.mnemonic, "why": v.why });
                if b.kind == "kanji" && v.sound.min(v.link).min(v.focus) >= GOOD {
                    ask.keep = kept(&b.have.mnemonic);
                }
                ask.have.mnemonic.clear();
                ask
            })
            .collect();
        let drafts = in_pieces(&asks, 10, jobs, |piece| match write(llm, piece) {
            Ok(drafts) => drafts,
            Err(e) => {
                println!("  batch failed: {e:#}");
                piece.iter().map(|_| Err(anyhow!("no answer"))).collect()
            }
        });
        // Tell the writer next time what was wrong with a draft.
        let drafts: Vec<Option<Draft>> = drafts
            .into_iter()
            .zip(&mut weak)
            .map(|(d, (_, v))| {
                d.map_err(|e| v.why = format!("Your last draft was refused: {e:#}"))
                    .ok()
            })
            .collect();
        let new: Vec<(usize, String)> = drafts
            .iter()
            .enumerate()
            .filter_map(|(i, d)| Some((i, mnemonic(&asks[i], d.as_ref()?))))
            .collect();
        let texts: Vec<_> = new.iter().map(|(i, t)| (&asks[*i], t.as_str())).collect();
        for ((i, _), v) in new.iter().zip(rate(&texts)) {
            let (Some(v), Some(d)) = (v, &drafts[*i]) else {
                continue;
            };
            // A word built from its kanji never goes back to a sound joke.
            if built(&weak[*i].0.have.mnemonic) && !built(&mnemonic(&asks[*i], d)) {
                continue;
            }
            if v.score() > weak[*i].1.score() {
                save(conn, &asks[*i], d)?;
                weak[*i].0.have.mnemonic = mnemonic(&asks[*i], d);
                weak[*i].1 = v;
                better.insert((asks[*i].characters.clone(), asks[*i].reading.clone()));
            }
        }
        weak.retain(|(_, v)| v.score() < GOOD);
        println!("{} left", weak.len());
    }
    Ok((rated, total, better.len()))
}

/// The ids of the sentences that are too hard: (level, card, sentence).
fn too_hard(llm: &Llm, list: &[(usize, String, String)]) -> Result<HashSet<usize>> {
    let ask: Vec<Value> = list
        .iter()
        .enumerate()
        .map(|(id, (level, card, ja))| {
            json!({ "id": id, "level": course::JLPT[*level], "card": card, "ja": ja })
        })
        .collect();
    let reply = llm.ask(RATER_MODEL, RATER, &json!(ask), Duration::from_secs(300))?;
    let hard = reply["hard"].as_array().context("no list")?;
    Ok(hard
        .iter()
        .filter_map(|v| v.as_u64().map(|n| n as usize))
        .collect())
}

/// Replace example sentences that are harder than the JLPT level of their
/// card. Sentences found fine are remembered in `leveled`, so a second run is
/// quick. Returns how many sentences were looked at, too hard, and replaced.
pub fn level(
    conn: &Connection,
    llm: &Llm,
    limit: i64,
    jobs: usize,
) -> Result<(usize, usize, usize)> {
    let ids = conn
        .prepare(&format!(
            "SELECT id FROM item WHERE kind <> 'component' AND characters <> '' AND {}
             ORDER BY stage = 9, stage, id LIMIT ?1",
            items::SHOWN
        ))?
        .query_map([limit], |r| r.get::<_, i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut cards = Vec::new();
    for id in ids {
        if let Some(item) = items::get(conn, id)? {
            let b = brief(conn, &item, false)?;
            // Without text it is the turn of `write_all`.
            if !b.have.mnemonic.is_empty() && !b.have.sentences.is_empty() {
                cards.push(b);
            }
        }
    }
    let fine = |level: usize, ja: &str| -> Result<bool> {
        let query = "SELECT EXISTS (SELECT 1 FROM leveled WHERE ja = ?1 AND level >= ?2)";
        Ok(conn.query_row(query, params![ja, level as i64], |r| r.get(0))?)
    };
    let (mut looked, mut bad, mut replaced) = (0, 0, 0);
    for round in 0..3 {
        // Kanji are checked here, words and grammar by Claude.
        let mut hard: HashSet<String> = HashSet::new();
        let mut unknown = Vec::new();
        for b in &cards {
            let level = course::jlpt(&b.characters);
            for s in &b.have.sentences {
                if check_sentence(b, s).is_err() {
                    hard.insert(s.ja.clone());
                } else if !fine(level, &s.ja)? {
                    unknown.push((level, b.characters.clone(), s.ja.clone()));
                }
            }
        }
        looked += unknown.len();
        let rated = in_pieces(&unknown, 50, jobs, |piece| match too_hard(llm, piece) {
            Ok(ids) => (0..piece.len()).map(|i| Some(ids.contains(&i))).collect(),
            Err(e) => {
                println!("  not rated: {e:#}");
                vec![None; piece.len()]
            }
        });
        for ((level, _, ja), verdict) in unknown.iter().zip(rated) {
            match verdict {
                Some(true) => {
                    hard.insert(ja.clone());
                }
                Some(false) => {
                    let save = "INSERT OR REPLACE INTO leveled(ja, level) VALUES (?1, ?2)";
                    conn.execute(save, params![ja, *level as i64])?;
                }
                None => {}
            }
        }
        if round == 0 {
            bad = hard.len();
        }
        println!("{} sentences are too hard", hard.len());
        let mut asks: Vec<(usize, Brief)> = Vec::new();
        for (i, b) in cards.iter().enumerate() {
            let mut ask = b.clone();
            ask.have.sentences.retain(|s| !hard.contains(&s.ja));
            if ask.have.sentences.len() < b.have.sentences.len() {
                let gone = b.have.sentences.iter().filter(|s| hard.contains(&s.ja));
                ask.about["too_hard"] = json!(gone.map(|s| &s.ja).collect::<Vec<_>>());
                asks.push((i, ask));
            }
        }
        if asks.is_empty() {
            break;
        }
        let drafts = in_pieces(&asks, 12, jobs, |piece| {
            let briefs: Vec<Brief> = piece.iter().map(|(_, b)| b.clone()).collect();
            match write(llm, &briefs) {
                Ok(drafts) => drafts,
                Err(e) => {
                    println!("  batch failed: {e:#}");
                    piece.iter().map(|_| Err(anyhow!("no answer"))).collect()
                }
            }
        });
        for ((i, ask), draft) in asks.iter().zip(drafts) {
            match draft {
                Ok(d) => {
                    // Only the sentences: the mnemonic may be a newer one.
                    save(conn, ask, &d)?;
                    let new = ask.wanted();
                    replaced += new;
                    let card = &mut cards[*i];
                    card.have.sentences = ask.have.sentences.clone();
                    card.have
                        .sentences
                        .extend(d.sentences.iter().take(new).cloned());
                }
                Err(e) => println!("  again: {} ({e:#})", ask.characters),
            }
        }
    }
    Ok((looked, bad, replaced))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sentence(ja: &str) -> Sentence {
        Sentence {
            ja: ja.into(),
            en: "English.".into(),
        }
    }

    #[test]
    fn a_mnemonic_must_hold_together() {
        let weekend = vocab("週末", "しゅうまつ");
        // Only a word without several kanji may live on its sound.
        let heard = vocab("しゅうまつ", "しゅうまつ");
        let draft = |sound: &str, reading: &str, story: &str| Draft {
            id: 0,
            parts: Vec::new(),
            sound: sound.into(),
            reading: reading.into(),
            meaning: "weekend".into(),
            looks: String::new(),
            story: story.into(),
            sentences: Vec::new(),
        };
        let story = "Your shoe mats won't let you leave all weekend.";
        let good = draft("shoe mats", "しゅうまつ", story);
        assert!(check_mnemonic(&heard, &good).is_ok());
        assert_eq!(
            mnemonic(&heard, &good),
            format!("**shoe mats** (しゅうまつ) = **weekend**\n{story}")
        );
        let pieces = |end: &str| Draft {
            parts: [("week", "しゅう"), ("end", end)]
                .map(|(en, kana)| Piece {
                    en: en.into(),
                    kana: kana.into(),
                })
                .to_vec(),
            ..draft("", "", "The week is over: hello, weekend!")
        };
        assert!(check_mnemonic(&weekend, &pieces("まつ")).is_ok());
        assert!(check_mnemonic(&weekend, &pieces("すえ")).is_err());
        assert_eq!(
            mnemonic(&weekend, &pieces("まつ")),
            "week (しゅう) + end (まつ) = **weekend**\nThe week is over: hello, weekend!"
        );
        for bad in [
            draft("shoe mats", "せんしゅう", story), // other reading
            draft("coat", "しゅう", story),          // sound not in the story
            draft("shoe", "しゅう", "Your shoe is on the mat."), // meaning not in the story
        ] {
            assert!(check_mnemonic(&heard, &bad).is_err());
        }
    }

    #[test]
    fn a_word_of_several_kanji_is_built_from_them() {
        let adult = vocab("大人", "おとな");
        let draft = |parts: &[(&str, &str)]| Draft {
            id: 0,
            parts: parts
                .iter()
                .map(|(en, kana)| Piece {
                    en: en.to_string(),
                    kana: kana.to_string(),
                })
                .collect(),
            sound: "auto".into(),
            reading: "おと".into(),
            meaning: "adult".into(),
            looks: "A big person must be an adult, so you pay full price.".into(),
            story: "The auto only starts for an adult.".into(),
            sentences: Vec::new(),
        };
        let good = draft(&[("big", "大"), ("person", "人")]);
        assert!(check_mnemonic(&adult, &good).is_ok());
        let text = mnemonic(&adult, &good);
        assert!(text.starts_with("big (大) + person (人) = **adult**\nA big person"));
        assert!(text.contains("\n**auto** (おと) = **adult**\n"));
        assert!(!unbuilt("vocab", "大人", &text));
        assert!(unbuilt("vocab", "大人", "**auto** (おとな) = **adult**\nx"));
        assert!(!unbuilt("vocab", "休む", "**yah** (や) = **rest**\nx"));
        for bad in [draft(&[]), draft(&[("big", "大"), ("tree", "木")])] {
            assert!(check_mnemonic(&adult, &bad).is_err());
        }
    }

    fn vocab(characters: &str, reading: &str) -> Brief {
        Brief {
            kind: "vocab".into(),
            characters: characters.into(),
            reading: reading.into(),
            about: Value::Null,
            readings: vec![reading.into()],
            have: Stored::default(),
            pieces: Vec::new(),
            strokes: None,
            keep: None,
        }
    }

    #[test]
    fn a_kanji_is_built_from_all_its_parts() {
        let shape = |shape: &str, name: &str, made_of: &[&str]| Shape {
            shape: shape.into(),
            names: vec![name.into()],
            made_of: made_of.iter().map(|c| c.to_string()).collect(),
            strokes: None,
        };
        let time = Brief {
            kind: "kanji".into(),
            readings: vec!["じ".into()],
            pieces: vec![
                shape("日", "sun", &["日"]),
                shape("土", "soil", &["土"]),
                shape("寸", "measurement", &["寸"]),
                shape("寺", "temple", &["土", "寸"]),
            ],
            ..vocab("時", "")
        };
        let draft = |parts: &[(&str, &str)], looks: &str| Draft {
            id: 0,
            parts: parts
                .iter()
                .map(|(en, kana)| Piece {
                    en: en.to_string(),
                    kana: kana.to_string(),
                })
                .collect(),
            sound: "jeep".into(),
            reading: "じ".into(),
            meaning: "time".into(),
            looks: looks.into(),
            story: "Your jeep flattens the clock and time stops.".into(),
            sentences: Vec::new(),
        };
        let looks = "The sun over the temple tells the monks the time.";
        let good = draft(&[("sun", "日"), ("temple", "寺")], looks);
        assert!(check_mnemonic(&time, &good).is_ok());
        let text = mnemonic(&time, &good);
        assert!(text.starts_with("sun (日) + temple (寺) = **time**\nThe sun over"));
        assert_eq!(kept(&text).unwrap().sound, "jeep");
        assert_eq!(kept(&text).unwrap().story, good.story);
        for bad in [
            draft(
                &[("sun", "日"), ("soil", "土")],
                "The sun on the soil shows the time.",
            ), // 寸 left out
            draft(&[("day", "日"), ("temple", "寺")], looks), // not its name
            draft(&[("sun", "日"), ("tree", "木")], looks),   // not in it
            draft(
                &[("sun", "日"), ("temple", "寺")],
                "The sun shows the time.",
            ), // temple unused
        ] {
            assert!(check_mnemonic(&time, &bad).is_err());
        }
    }

    #[test]
    fn overlapping_components_need_not_all_be_named() {
        let shape = |shape: &str, name: &str, strokes: i64| Shape {
            shape: shape.into(),
            names: vec![name.into()],
            made_of: vec![shape.into()],
            strokes: Some(strokes),
        };
        let new = Brief {
            kind: "kanji".into(),
            strokes: Some(13),
            pieces: vec![
                shape("立", "stand", 5),
                shape("木", "tree", 4),
                shape("斤", "axe", 4),
                shape("辛", "spicy", 7),
            ],
            ..vocab("新", "")
        };
        let draft = |parts: &[(&str, &str)]| Draft {
            id: 0,
            parts: parts
                .iter()
                .map(|(en, kana)| Piece {
                    en: en.to_string(),
                    kana: kana.to_string(),
                })
                .collect(),
            sound: String::new(),
            reading: String::new(),
            meaning: "new".into(),
            looks: String::new(),
            story: String::new(),
            sentences: Vec::new(),
        };
        let all = [("stand", "立"), ("tree", "木"), ("axe", "斤")];
        assert!(check_parts(&new, &draft(&all)).is_ok());
        assert!(check_parts(&new, &draft(&all[1..])).is_err());
    }

    #[test]
    fn sentences_are_checked() {
        let eat = vocab("食べる", "たべる");
        assert!(check_sentence(&eat, &sentence("{魚|さかな}を{食|た}べました。")).is_ok());
        for bad in [
            "{魚|さかな}を{食|しょく}べました。", // wrong reading
            "魚を{食|た}べました。",              // no reading for 魚
            "{魚|さかな}を{買|か}いました。",     // other word
            "{魚|さかな}を{食|た}べる}。",        // broken marks
            "",
        ] {
            assert!(check_sentence(&eat, &sentence(bad)).is_err(), "{bad}");
        }
        assert!(check_sentence(&vocab("来る", "くる"), &sentence("バスが{来|き}ません。")).is_ok());
        assert!(
            check_sentence(&vocab("来る", "くる"), &sentence("バスが{来|らい}ません。")).is_err()
        );
        assert!(check_sentence(&vocab("する", ""), &sentence("{料理|りょうり}をします。")).is_ok());
        // Far too hard for an N4 card.
        assert!(check_sentence(&vocab("する", ""), &sentence("{憂鬱|ゆううつ}にする。")).is_err());
        assert!(check_sentence(&vocab("テレビ", ""), &sentence("テレビを{見|み}る。")).is_ok());
        assert!(check_sentence(
            &vocab("〜歳", "さい"),
            &sentence("{二十歳|にじゅっさい}です。")
        )
        .is_ok());
    }
}
