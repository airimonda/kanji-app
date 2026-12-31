//! Natural speech, made ahead of time by Kokoro on the Mac (`voice/speak.py`)
//! and kept in the database, so the iPhone has it too, also offline. A text
//! without a clip is read by the device's own voice.

use crate::kana::{align_ruby, norm_reading};
use crate::{dict, idiom, items, llm};
use anyhow::{Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc;

/// The Kokoro voice. After a change `fill` makes every clip again; the old
/// one plays until then.
const VOICE: &str = "jf_alpha";

const SCRIPT: &str = include_str!("../voice/speak.py");

/// What a clip is stored under: the text in hiragana. app.js does the same.
pub fn key(text: &str) -> String {
    norm_reading(text)
        .chars()
        .filter(|c| !matches!(c, '〜' | '～'))
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    pub say: String,
    /// sound (a reading of a kanji), word or sentence.
    how: &'static str,
    parts: Vec<(String, Option<String>)>,
}

/// Every text of the shown items that has no clip in this voice, the ones
/// studied first.
pub fn missing(conn: &Connection, limit: usize) -> Result<Vec<Job>> {
    let mut seen: HashSet<String> = conn
        .prepare("SELECT say FROM clip WHERE voice = ?1")?
        .query_map([VOICE], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let ids = conn
        .prepare(&format!(
            "SELECT id FROM item WHERE kind <> 'component' AND characters <> '' AND {}
             ORDER BY stage = 9, stage, id",
            items::SHOWN
        ))?
        .query_map([], |r| r.get::<_, i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let (mut words, mut sounds, mut sentences) = (Vec::new(), Vec::new(), Vec::new());
    for id in ids {
        let Some(item) = items::get(conn, id)? else {
            continue;
        };
        if item.kind == "vocab" {
            let reading: &str = match item.reading.as_str() {
                "" => &item.characters,
                r => r,
            };
            let parts = align_ruby(&item.characters, reading).map_or_else(
                || vec![(item.characters.clone(), Some(reading.to_string()))],
                |parts| parts.into_iter().map(|p| (p.text, p.ruby)).collect(),
            );
            words.push(Job {
                say: key(reading),
                how: "word",
                parts,
            });
        } else if let Some(info) = dict::kanji_info(conn, &item.characters)? {
            for r in info.on.iter().chain(&info.kun) {
                // The dot is where the okurigana starts: おも.う isn't おもー.
                let parts = r.split('.').map(|p| (p.replace('-', ""), None));
                sounds.push(Job {
                    say: key(r),
                    how: "sound",
                    parts: parts.collect(),
                });
            }
        }
        if let Some(i) = idiom::of(conn, &item)? {
            let parts = align_ruby(&i.form, &i.reading).map_or_else(
                || vec![(i.form.clone(), Some(i.reading.clone()))],
                |parts| parts.into_iter().map(|p| (p.text, p.ruby)).collect(),
            );
            words.push(Job {
                say: key(&i.reading),
                how: "word",
                parts,
            });
            let example = llm::parse_ruby(&i.ja)?;
            let kana: String = example
                .iter()
                .map(|p| p.ruby.as_deref().unwrap_or(&p.text))
                .collect();
            sentences.push(Job {
                say: key(&kana),
                how: "sentence",
                parts: example.into_iter().map(|p| (p.text, p.ruby)).collect(),
            });
        }
        for s in llm::text(conn, &item)?
            .map(|t| t.sentences)
            .unwrap_or_default()
        {
            let kana: Vec<&str> =
                s.ja.iter()
                    .map(|p| p.ruby.as_deref().unwrap_or(&p.text))
                    .collect();
            sentences.push(Job {
                say: key(&kana.concat()),
                how: "sentence",
                parts: s.ja.into_iter().map(|p| (p.text, p.ruby)).collect(),
            });
        }
    }
    let all = words.into_iter().chain(sounds).chain(sentences);
    Ok(all
        .filter(|j| !j.say.is_empty() && seen.insert(j.say.clone()))
        .take(limit)
        .collect())
}

/// Made by voice/setup.sh.
fn python() -> Option<PathBuf> {
    if cfg!(target_os = "ios") {
        return None;
    }
    let path = dirs::data_dir()?.join("kanji-app/voice/venv/bin/python");
    path.is_file().then_some(path)
}

#[derive(Deserialize)]
struct Spoken {
    say: String,
    #[serde(default)]
    audio: String,
    #[serde(default)]
    error: String,
}

/// Make up to `limit` missing clips with `jobs` speakers at a time. Each is
/// saved at once, so a stopped run can be continued. None without Kokoro.
pub fn fill(
    conn: &Connection,
    limit: usize,
    jobs: usize,
    say: impl Fn(&str),
) -> Result<Option<(usize, usize)>> {
    let Some(python) = python() else {
        return Ok(None);
    };
    let todo = missing(conn, limit)?;
    if todo.is_empty() {
        return Ok(Some((0, 0)));
    }
    let mut done = 0;
    let (tx, rx) = mpsc::channel();
    std::thread::scope(|scope| -> Result<()> {
        for n in 0..jobs.max(1) {
            let mut child = Command::new(&python)
                .args(["-c", SCRIPT])
                .env("KANJI_VOICE", VOICE)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .context("can't start the voice")?;
            let stdin = child.stdin.take().context("no input")?;
            let stdout = child.stdout.take().context("no output")?;
            let mine: Vec<Value> = todo
                .iter()
                .skip(n)
                .step_by(jobs.max(1))
                .map(|j| json!({ "say": j.say, "how": j.how, "parts": j.parts }))
                .collect();
            scope.spawn(move || {
                let mut stdin = stdin;
                for job in mine {
                    if writeln!(stdin, "{job}").is_err() {
                        break;
                    }
                }
            });
            let tx = tx.clone();
            scope.spawn(move || {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    if let Ok(spoken) = serde_json::from_str::<Spoken>(&line) {
                        let _ = tx.send(spoken);
                    }
                }
                let _ = child.wait();
            });
        }
        drop(tx);
        for s in rx {
            if s.audio.is_empty() {
                say(&format!("  no clip for {}: {}", s.say, s.error));
                continue;
            }
            save(conn, &s.say, &s.audio)?;
            done += 1;
            if done % 100 == 0 {
                say(&format!("{done} of {}", todo.len()));
            }
        }
        Ok(())
    })?;
    Ok(Some((done, todo.len())))
}

/// `audio` is AAC in hex.
fn save(conn: &Connection, say: &str, audio: &str) -> Result<()> {
    // A new id every time, so a changed clip is sent to the iPhone again.
    conn.prepare_cached("DELETE FROM clip WHERE say = ?1")?
        .execute([say])?;
    conn.prepare_cached("INSERT INTO clip(say, audio, voice) VALUES (?1, unhex(?2), ?3)")?
        .execute(params![say, audio, VOICE])?;
    Ok(())
}

pub fn clip(conn: &Connection, text: &str) -> Result<Option<Vec<u8>>> {
    Ok(conn
        .query_row("SELECT audio FROM clip WHERE say = ?1", [key(text)], |r| {
            r.get(0)
        })
        .optional()?)
}

// Clips only travel from the Mac, which makes them, to the iPhone.

/// How much audio goes in one message.
const MESSAGE: usize = 1_000_000;

/// The next clips after `from`, and the number to continue from.
pub fn export(conn: &Connection, from: i64) -> Result<(Vec<(String, String)>, i64)> {
    let mut st = conn.prepare("SELECT id, say, hex(audio) FROM clip WHERE id > ?1 ORDER BY id")?;
    let mut rows = st.query([from])?;
    let (mut out, mut last, mut size) = (Vec::new(), from, 0);
    while let Some(r) = rows.next()? {
        let (say, audio): (String, String) = (r.get(1)?, r.get(2)?);
        size += audio.len() / 2;
        last = r.get(0)?;
        out.push((say, audio));
        if size >= MESSAGE {
            break;
        }
    }
    Ok((out, last))
}

pub fn import(conn: &mut Connection, clips: &[(String, String)]) -> Result<()> {
    let tx = conn.transaction()?;
    for (say, audio) in clips {
        save(&tx, say, audio)?;
    }
    Ok(tx.commit()?)
}
