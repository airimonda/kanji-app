//! Text written by Claude: a mnemonic and three example sentences for each
//! item. It runs the owner's own `claude` command, so this app never sees a
//! key. Without that command everything else still works.

use crate::items::Item;
use crate::kana::{is_all_kana, is_kanji, norm_reading, RubyPart};
use crate::{anchors, components, dict, items, koohii};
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

parts (kanji): "pieces" lists the shapes in it, each with its fixed names. Pick two to four of them that you can really see side by side, on top of or inside each other, and that together make up the whole kanji. Prefer big pieces with a clear meaning (時: 日 sun + 寺 temple, not 日 + 土 + 寸). Give them in writing order: "en" is one of the listed names, exactly, "kana" is the shape. If "pieces" is empty, or no honest choice exists, parts is [].

There are two kinds of hook for a word.
1. parts: for every word of two or more kanji, because the learner remembers best when the kanji themselves turn into the meaning. Give the pieces in order: "en" is the plain meaning of the piece, 1 to 3 words, "kana" how the piece is read in this word. All kana together must be exactly the reading. 週末: [{"en": "week", "kana": "しゅう"}, {"en": "end", "kana": "まつ"}]. A kanji keeps its okurigana: 手作り: hand て, make づくり. Then leave sound, reading and looks empty. If the kanji explain the word only loosely, find the scene in which they do. The story links the pieces to the meaning in one vivid everyday scene and has no sound words in it. Example for 手作り: "You made this bowl with your own hands, so it is proudly homemade."
   For these stories, clear beats funny. At most 18 words. Use the words of every "en" and the meaning, and make them the only things worth remembering: the pieces must CAUSE or EXPLAIN the meaning. No other striking object, person, animal or punchline, because the learner then remembers that instead. Bad, 言い方 (say + way = wording): "The way you say 'nice haircut' sounds so wrong that your wording gets you chased with scissors." Haircut and scissors have nothing to do with it. Good: "The way you say sorry matters, so choose your wording with care."
   Only if the reading can't be divided over the kanji (大人 おとな, 今日 きょう): "kana" is the kanji itself, [{"en": "big", "kana": "大"}, {"en": "person", "kana": "人"}]; looks is ONE sentence of 6 to 20 words in which these pieces turn into the meaning, with the words of every "en" and the meaning in it; and sound, reading and story are the sound hook of 2.
2. sound: for kanji cards and for words with one kanji or none. Then parts is [] for a word.

sound (kanji and vocab; empty for a component or a word divided into parts): 1 to 3 ordinary words that sound like the reading: English, or Tagalog that every Filipino knows (kanin, walis, bangus), or a mix.
- Compare the sounds, not the spelling: the first syllable must have the same consonant and the same vowel as the reading. "cake" fits けい; "carrot" doesn't fit か.
- Write only the word here. In the story, give the meaning of a Tagalog word in brackets the first time: "a bangus (milkfish)".
- "anchors" lists the fixed picture for a sound, such as しゅう = shoe, or まん = mangga (mango) with the meaning of a Tagalog word in brackets. These are the same on every card, so use exactly those words for those sounds, joined in order when there are several (しゅう + まつ: shoe mats).
- Skip the anchors only if one everyday word or phrase matches the whole reading clearly better, or if the Japanese word itself is known in English.
- Never nonsense syllables. A partial match of the first part is better than a forced full one.
reading (kanji and vocab): the hiragana that sound stands for: the whole reading of a word, or the most useful reading of a kanji, without okurigana.

looks (kanji with parts): ONE sentence, 6 to 20 words, in which the parts come together and turn into the meaning, so that seeing the parts gives the meaning. It must contain the name of every part and the meaning. It is a small logical scene, not a list: 休 (person + tree = rest): "A person leans against a tree and finally gets some rest." 男 (field + power = man): "All the power in the rice field comes from one sweating man."
"keep", if present, is the sound hook that stays: take its meaning, and leave sound, reading and story empty.

looks (component, and kanji without parts): at most 14 words, saying how the shape shows the meaning, using only the one to three parts that are easiest to see. Plain and visual.
looks (vocab): empty, except for a reading that can't be divided.

story: ONE sentence, at most 24 words (for a component: at most 16).
- It must make sense as a tiny scene: a reader who knows nothing about the card sees why the sound thing leads to the meaning. No "somehow", no missing step.
- One picture only. The sound thing must DO, CAUSE or BECOME the meaning. Example for 週末 (shoe mats, weekend): "All weekend you lie face down on the shoe mats, because that is as far as you got."
- Prefer "you" or "your": things that happen to you are remembered. Concrete, physical, silly, big or embarrassing.
- Nothing that isn't needed: no extra characters, names, places, numbers or side jokes. If a detail can go, drop it.
- It must contain the exact words of the meaning, and of sound if there is one (sound words may be split up). For a component: the exact meaning.
- Test it: with the story in mind, does the sound alone give you the meaning? If the meaning could be swapped for another word, write a different one.
- No cigarettes, tobacco or smoking, unless the card itself means that.
- Kind humour only: no pun on a nationality, ethnic group, religion or body, nothing crude or cruel. Be original: do not repeat or imitate WaniKani, Heisig or any other course, and don't use their names for parts.

ja: a natural everyday sentence of 6 to 20 words that uses the card. Prefer easy words around it. The sentences of one card, and the ones listed in "already", must show different situations and grammar. For a kanji, use a different common word containing it each time, with its different readings if they are common.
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
focus: only for a word that starts with its pieces; otherwise 5. Is every striking thing in the story a piece or the meaning? 5: nothing else to remember. 4: a plain everyday setting that helps. 3: one extra object, person or joke that draws attention. 2: the extra thing is what you remember, such as scissors in a story for "wording". 1: the pieces are lost in it. Also at most 3 if a piece is missing from the story, or is used in a sense that doesn't help the meaning.
Judge honestly and use the whole scale. Being funny doesn't make up for being forced."#;

/// Chooses the main mnemonic of a kanji.
const PICKER: &str = r#"You choose the main memory story for kanji cards. The learner is an adult who speaks English and Tagalog, and remembers a kanji when its parts come together in a small scene and turn into the meaning.
You get a JSON list of cards. Reply with JSON only: a list with one object per card, same "id":
{"id": 1, "pick": 2, "story": ""}

"pieces" and "components" are the parts the learner knows, with their names. "stories" are numbered stories by other learners. "ours" is our own line. "rejected", if present, is one the learner didn't want: take a different idea.

pick: the number of the best story. The learner likes these stories and wants one of them whenever one is usable, even if you could write a better one. Best is a story in which the parts, or what the shape looks like, lead to a meaning on the card.
- Other plain words for a part are fine (person: man, samurai; water: drop, river), and so are puns on the shape, dry humour, small mistakes and loose English.
- Skip a story that mentions cigarettes, tobacco, drugs or smoking; don't write one either.
- Skip a story that is crude, sexual, cruel, or about race, religion, nationality or anyone's body.
- Skip a story that needs something the learner can't know: a character standing for a part (Mr. T or Spiderman for person or thread), another story or kanji, a book, web page or method. Remarks about learning are not stories.
- Skip a story that says nothing about the parts or the shape, or that never gets to a meaning on the card.
Only if every story is skipped, pick is 0.

story: empty if pick is not 0. Otherwise write one yourself in the same spirit, one that makes sense at once: ONE sentence, 6 to 24 words, a concrete, slightly absurd scene in which the parts turn into the meaning. Use two to four parts that together make up the whole kanji, by exactly the names given; if there are no useful parts, describe what the whole shape looks like. Never mention single strokes, lines, dots, hooks, lids or katakana unless the kanji has nothing else. Put the main meaning in it, in **bold**. If "ours" already does this well, you may improve it only a little. Be original: do not copy any of the stories, WaniKani, Heisig or any other course.
Example, 休 (person + tree = rest): "A person leans against a tree and finally gets some **rest**.""#;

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
    fn ask(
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
            });
        }
    }
    Ok(if out.len() < 2 { Vec::new() } else { out })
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

/// A word of several kanji whose mnemonic doesn't start from them.
fn unbuilt(kind: &str, characters: &str, mnemonic: &str) -> bool {
    kind == "vocab"
        && items::kanji_in(characters).len() > 1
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
        (4..=30).contains(&count(&d.story)),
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
            (3..=24).contains(&count(&d.looks)),
            "looks has {} words",
            count(&d.looks)
        );
    }
    let several = b.kind == "vocab" && items::kanji_in(&b.characters).len() > 1;
    ensure!(
        !several || !d.parts.is_empty(),
        "a word of several kanji needs parts"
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
        ensure!(count(&d.story) <= 20, "story has {} words", count(&d.story));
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
    let text = mnemonic(b, d);
    ensure!(
        !koohii::about_smoking(&text) || koohii::about_smoking(&b.about["meanings"].to_string()),
        "it is about smoking"
    );
    check_words(&text)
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
    for p in &d.parts {
        let shape = b.pieces.iter().find(|s| s.shape == p.kana.trim());
        let shape = shape.with_context(|| format!("{} isn't in {}", p.kana, b.characters))?;
        let same = |n: &String| n.eq_ignore_ascii_case(p.en.trim());
        ensure!(shape.names.iter().any(same), "{} isn't {}", p.kana, p.en);
        covered.extend(&shape.made_of);
    }
    let all: HashSet<&String> = b.pieces.iter().flat_map(|s| &s.made_of).collect();
    // The list of components often has a stray stroke or two.
    if let Some(left) = all.iter().find(|c| !is_stroke(c) && !covered.contains(c)) {
        bail!("{left} is left out of {}", b.characters);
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

/// Kanji being studied without a chosen story, the first lessons first.
pub fn unpicked(conn: &Connection, limit: i64) -> Result<Vec<Item>> {
    let ids = conn
        .prepare(&format!(
            "SELECT id FROM item WHERE kind = 'kanji' AND characters <> '' AND {}
                AND NOT EXISTS (SELECT 1 FROM koohii k WHERE k.kanji = item.characters AND k.pick)
             ORDER BY stage = 9, stage, id LIMIT ?1",
            items::SHOWN
        ))?
        .query_map([limit], |r| r.get::<_, i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let list = ids.into_iter().map(|id| items::get(conn, id));
    Ok(list
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .collect())
}

/// What is needed to choose the main story of one kanji.
pub struct Choice {
    kanji: String,
    card: Value,
    stories: Vec<koohii::Story>,
}

/// With `again`, the main story of now is out.
pub fn choice(conn: &Connection, item: &Item, again: bool) -> Result<Choice> {
    let b = brief(conn, item, false)?;
    let mut card = b.about;
    let mut stories = koohii::of(conn, &item.characters)?;
    if again && stories.first().is_some_and(|s| s.pick) {
        card["rejected"] = json!(stories.remove(0).text);
    }
    stories.retain(|s| !s.author.is_empty() && check_words(&s.text).is_ok());
    let numbered = stories.iter().enumerate();
    card["stories"] = numbered
        .map(|(i, s)| json!({ "number": i + 1, "text": s.text }))
        .collect();
    if !again {
        card["ours"] = json!(b.have.mnemonic.lines().nth(1));
    }
    Ok(Choice {
        kanji: item.characters.clone(),
        card,
        stories,
    })
}

#[derive(Debug, Deserialize)]
struct Picked {
    id: usize,
    pick: usize,
    #[serde(default)]
    story: String,
}

/// The main story of each kanji. Slow: don't hold the database.
pub fn pick(llm: &Llm, list: &[Choice]) -> Result<Vec<Result<koohii::Story>>> {
    let cards: Vec<Value> = list
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let mut card = c.card.clone();
            card["id"] = json!(i);
            card
        })
        .collect();
    let limit = Duration::from_secs(120 + 15 * list.len() as u64);
    let reply = llm.ask(WRITER_MODEL, PICKER, &json!(cards), limit)?;
    let picked: Vec<Picked> = serde_json::from_value(reply)?;
    let one = |(i, c): (usize, &Choice)| -> Result<koohii::Story> {
        let p = picked.iter().find(|p| p.id == i);
        let p = p.context("left out of the answer")?;
        if p.pick > 0 {
            let story = c.stories.get(p.pick - 1);
            return story.cloned().context("picked a story that isn't there");
        }
        let words = p.story.split_whitespace().count();
        ensure!((5..=30).contains(&words), "story has {words} words");
        ensure!(p.story.contains("**"), "no meaning in: {}", p.story);
        check_words(&p.story)?;
        ensure!(!koohii::about_smoking(&p.story), "it is about smoking");
        Ok(koohii::Story {
            kanji: c.kanji.clone(),
            author: String::new(),
            votes: 0,
            text: p.story.trim().into(),
            pick: true,
        })
    };
    Ok(list.iter().enumerate().map(one).collect())
}

/// Choose the main story of every kanji that has none yet.
pub fn pick_all(conn: &Connection, llm: &Llm, limit: i64, jobs: usize) -> Result<(usize, usize)> {
    koohii::prune(conn)?;
    let (mut done, mut total) = (0, 0);
    for turn in 0..3 {
        let mut todo = Vec::new();
        for item in unpicked(conn, limit - done as i64)? {
            todo.push(choice(conn, &item, false)?);
        }
        if turn == 0 {
            total = todo.len();
        }
        let results = in_pieces(&todo, 10, jobs, |piece| {
            pick(llm, piece).unwrap_or_else(|e| {
                println!("  batch failed: {e:#}");
                piece.iter().map(|_| Err(anyhow!("no answer"))).collect()
            })
        });
        for (c, result) in todo.iter().zip(results) {
            match result {
                Ok(story) => {
                    koohii::choose(conn, &story)?;
                    done += 1;
                }
                Err(e) => println!("  again: {} ({e:#})", c.kanji),
            }
        }
        if done == total {
            break;
        }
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
fn in_pieces<T: Sync, R: Send>(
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
/// `kind` is kanji, vocab, compound (words built from their kanji) or %.
/// The best version of each card stays. Returns (rated, weak, improved).
pub fn improve(
    conn: &Connection,
    llm: &Llm,
    limit: i64,
    kind: &str,
    jobs: usize,
) -> Result<(usize, usize, usize)> {
    let compound = kind == "compound";
    let kind = if compound { "vocab" } else { kind };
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
            if !text.is_empty() && (!compound || built(text)) {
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
                if b.kind == "kanji" && v.sound.min(v.link) >= GOOD {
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
            keep: None,
        }
    }

    #[test]
    fn a_kanji_is_built_from_all_its_parts() {
        let shape = |shape: &str, name: &str, made_of: &[&str]| Shape {
            shape: shape.into(),
            names: vec![name.into()],
            made_of: made_of.iter().map(|c| c.to_string()).collect(),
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
        assert!(check_sentence(&vocab("する", ""), &sentence("{掃除|そうじ}をします。")).is_ok());
        assert!(check_sentence(&vocab("テレビ", ""), &sentence("テレビを{見|み}る。")).is_ok());
        assert!(check_sentence(
            &vocab("〜歳", "さい"),
            &sentence("{二十歳|にじゅっさい}です。")
        )
        .is_ok());
    }
}
