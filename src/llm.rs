//! Text written by Claude: a mnemonic and three example sentences for each
//! item. It runs the owner's own `claude` command, so this app never sees a
//! key. Without that command everything else still works.

use crate::items::Item;
use crate::kana::{is_all_kana, is_kanji, norm_reading, RubyPart};
use crate::{anchors, components, dict, items};
use anyhow::{bail, ensure, Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

/// Model and effort.
const WRITER_MODEL: (&str, &str) = ("sonnet", "medium");

const BLOCKED: [&str; 12] = [
    "jew", "jews", "jap", "japs", "chink", "nazi", "coon", "sexy", "tit", "tits", "whore",
    "wanikani",
];

const WRITER: &str = r#"You write study notes for an adult learner of Japanese around JLPT N3.
You get a JSON list of cards. Reply with JSON only: a list with one object per card, same "id":
{"id": 1, "sound": "...", "reading": "...", "meaning": "...", "looks": "...", "story": "...", "sentences": [{"ja": "...", "en": "..."}]}

write_mnemonic false: leave out sound, reading, meaning, looks and story. sentences: exactly as many as the card's "sentences_wanted", which may be 0.

The mnemonic has one job: hearing or seeing the card must bring back the meaning, at once, a week later. It is funny because the picture is absurd, not because the text is clever.

meaning: the main English meaning, 1 to 3 words, exactly as it appears in the story.

sound (kanji and vocab; empty for a component): 1 to 3 ordinary English words that sound like the reading.
- "anchors" lists the fixed picture for a sound, such as しゅう = shoe. These are the same on every card, so use exactly those words for those sounds, joined in order when there are several (しゅう + まつ: shoe mats).
- Skip the anchors only if one everyday English word or phrase matches the whole reading clearly better, or if the Japanese word itself is known in English.
- Never nonsense syllables. A partial match of the first part is better than a forced full one.
reading (kanji and vocab): the hiragana that sound stands for: the whole reading of a word, or the most useful reading of a kanji, without okurigana.

looks (kanji and component): at most 14 words, saying how the shape shows the meaning, using only the one to three parts that are easiest to see. Plain and visual. Example for 休: "A person leans on a tree to rest."

story: ONE sentence, at most 22 words (for a component: at most 16).
- One picture only. The sound thing must DO, CAUSE or BECOME the meaning. Example for 週末 (shoe mats, weekend): "All weekend you lie face down on the shoe mats, because that is as far as you got."
- Prefer "you" or "your": things that happen to you are remembered. Concrete, physical, silly, big or embarrassing.
- Nothing that isn't needed: no extra characters, names, places, numbers or side jokes. If a detail can go, drop it.
- It must contain the exact words of sound and meaning (sound words may be split up). For a component: the exact meaning.
- Test it: with the story in mind, does the sound alone give you the meaning? If the meaning could be swapped for another word, write a different one.
- Kind humour only: no pun on a nationality, ethnic group, religion or body, nothing crude or cruel. Be original: do not repeat or imitate WaniKani, Heisig or any other course, and don't use their names for parts.

ja: a natural everyday sentence of 6 to 20 words that uses the card. Prefer easy words around it. The sentences of one card, and the ones listed in "already", must show different situations and grammar. For a kanji, use a different common word containing it each time, with its different readings if they are common.
- Mark the reading of every kanji like {毎日|まいにち}{魚|さかな}を{食|た}べる。 Each kanji must be inside such braces, with hiragana after the bar. Keep okurigana outside.
- For vocab, use exactly the given written form and reading. Ordinary conjugation is fine.
en: a natural English translation."#;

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
pub struct Draft {
    id: usize,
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
        have: if fresh {
            Stored::default()
        } else {
            let mut have = stored(conn, item)?.unwrap_or_default();
            if !have.mnemonic.contains(MARK) {
                have.mnemonic.clear();
            }
            have
        },
    })
}

/// Items without text yet, the ones being studied first.
pub fn missing(conn: &Connection, limit: i64) -> Result<Vec<Brief>> {
    let ids = conn
        .prepare(&format!(
            "SELECT id FROM item WHERE characters <> '' AND {}
                AND NOT EXISTS (SELECT 1 FROM study_text s WHERE s.kind = item.kind
                    AND s.characters = item.characters AND s.reading = item.reading
                    AND instr(s.mnemonic, '{MARK}') > 0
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
            let draft = draft.context("left out of the answer")?;
            check(b, draft)?;
            Ok(draft.clone())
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
    match b.kind.as_str() {
        "component" => format!("{looks}{MARK}{meaning}**\n{story}"),
        "kanji" => format!(
            "**{sound}** ({}){MARK}{meaning}**\n{looks}\n{story}",
            d.reading
        ),
        _ => format!("**{sound}** ({}){MARK}{meaning}**\n{story}", d.reading),
    }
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
        (4..=26).contains(&count(&d.story)),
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
            (3..=18).contains(&count(&d.looks)),
            "looks has {} words",
            count(&d.looks)
        );
    }
    if !component {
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
    // Sound puns go wrong with some words, whatever the prompt says.
    let lower = text.to_lowercase();
    let word = lower
        .split(|c: char| !c.is_ascii_alphabetic())
        .find(|w| BLOCKED.contains(w));
    if let Some(word) = word {
        bail!("mnemonic uses \"{word}\"");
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
        let draft = |sound: &str, reading: &str, story: &str| Draft {
            id: 0,
            sound: sound.into(),
            reading: reading.into(),
            meaning: "weekend".into(),
            looks: String::new(),
            story: story.into(),
            sentences: Vec::new(),
        };
        let story = "Your shoe mats won't let you leave all weekend.";
        let good = draft("shoe mats", "しゅうまつ", story);
        assert!(check_mnemonic(&weekend, &good).is_ok());
        assert_eq!(
            mnemonic(&weekend, &good),
            format!("**shoe mats** (しゅうまつ) = **weekend**\n{story}")
        );
        for bad in [
            draft("shoe mats", "せんしゅう", story), // other reading
            draft("coat", "しゅう", story),          // sound not in the story
            draft("shoe", "しゅう", "Your shoe is on the mat."), // meaning not in the story
        ] {
            assert!(check_mnemonic(&weekend, &bad).is_err());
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
