//! The built-in course: every jōyō kanji in 72 levels, grouped into six
//! difficulty tiers, each level with common words that use its kanji.
//!
//! The order is this project's own. It is worked out from KANJIDIC2 (old JLPT
//! class, newspaper frequency, stroke count) and JMdict priority tags.

use crate::dict::{self, Entry};
use crate::kana::is_kanji;
use crate::{db, items};
use anyhow::{Context, Result};
use rusqlite::Connection;
use serde::Serialize;
use std::collections::{HashMap, HashSet};

pub struct Tier {
    pub name: &'static str,
    pub difficulty: &'static str,
    pub about: &'static str,
    levels: usize,
}

const fn tier(
    name: &'static str,
    difficulty: &'static str,
    about: &'static str,
    levels: usize,
) -> Tier {
    Tier {
        name,
        difficulty,
        about,
        levels,
    }
}

pub const TIERS: [Tier; 6] = [
    tier("Seed", "Starter", "roughly N5", 4),
    tier("Sprout", "Easy", "roughly N4", 6),
    tier("Leaf", "Medium", "roughly N3", 12),
    tier("Blossom", "Challenging", "roughly N2", 12),
    tier("Tree", "Hard", "roughly N1, more common half", 19),
    tier("Forest", "Expert", "roughly N1, rarer half", 19),
];

/// Words picked per kanji, and the stage a kanji needs before its words open.
const WORDS_PER_KANJI: usize = 2;
const KNOWN: i64 = 5;

#[derive(Debug, Clone)]
pub struct Word {
    pub seq: i64,
    pub word: String,
    pub reading: String,
    pub meaning: String,
}

pub struct Level {
    pub tier: usize,
    pub kanji: Vec<String>,
    pub words: Vec<Word>,
}

pub struct Course {
    /// Level 1 is `levels[0]`.
    pub levels: Vec<Level>,
    by_kanji: HashMap<String, usize>,
}

/// Split `list` into `n` parts whose sizes differ by at most one.
fn split(list: &[String], n: usize) -> Vec<Vec<String>> {
    (0..n)
        .map(|i| list[list.len() * i / n..list.len() * (i + 1) / n].to_vec())
        .collect()
}

impl Course {
    pub fn build(conn: &Connection) -> Result<Course> {
        let mut st = conn.prepare(
            "SELECT literal, jlpt FROM kanji_dict WHERE grade BETWEEN 1 AND 8
             ORDER BY freq IS NULL, freq, strokes, literal",
        )?;
        let rows = st
            .query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let pick = |f: fn(Option<i64>) -> bool| -> Vec<String> {
            rows.iter()
                .filter(|(_, j)| f(*j))
                .map(|(k, _)| k.clone())
                .collect()
        };
        let mut middle = pick(|j| j == Some(2));
        let mut hard = pick(|j| !matches!(j, Some(2..=4)));
        let upper = middle.split_off(middle.len().div_ceil(2));
        let expert = hard.split_off(hard.len().div_ceil(2));
        let groups = [
            pick(|j| j == Some(4)),
            pick(|j| j == Some(3)),
            middle,
            upper,
            hard,
            expert,
        ];

        let mut levels = Vec::new();
        for (tier, group) in groups.iter().enumerate() {
            for kanji in split(group, TIERS[tier].levels) {
                if !kanji.is_empty() {
                    levels.push(Level {
                        tier,
                        kanji,
                        words: Vec::new(),
                    });
                }
            }
        }
        let by_kanji = levels
            .iter()
            .enumerate()
            .flat_map(|(i, l)| l.kanji.iter().map(move |k| (k.clone(), i)))
            .collect();
        let mut course = Course { levels, by_kanji };
        course.pick_words(conn)?;
        Ok(course)
    }

    /// Give each kanji its most common words. A word belongs to the level of
    /// its latest kanji, so it never needs a kanji that comes later.
    fn pick_words(&mut self, conn: &Connection) -> Result<()> {
        let mut st = conn.prepare("SELECT seq, prio, json FROM jm_entry WHERE prio >= 3")?;
        let rows = st.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        let mut candidates: Vec<(i64, usize, Word, usize)> = Vec::new();
        for row in rows {
            let (seq, prio, json) = row?;
            let entry: Entry = serde_json::from_str(&json)?;
            let (Some(word), Some(sense)) = (entry.k.first(), entry.s.first()) else {
                continue;
            };
            let len = word.chars().count();
            let odd = ["arch", "obs", "vulg", "derog", "X", "rare", "dated"];
            if len > 5 || sense.misc.iter().any(|m| odd.contains(&m.as_str())) {
                continue;
            }
            let kanji: Vec<String> = word
                .chars()
                .filter(|c| is_kanji(*c))
                .map(String::from)
                .collect();
            let levels: Option<Vec<usize>> = kanji.iter().map(|k| self.level_of(k)).collect();
            let Some(level) = levels.and_then(|l| l.into_iter().max()) else {
                continue;
            };
            let Some(reading) = entry.readings_for(word).first().cloned() else {
                continue;
            };
            // Words normally written in kana are poor practice for their kanji.
            let usually_kana = sense.misc.iter().any(|m| m == "uk");
            let score = prio - if usually_kana { 12 } else { 0 };
            let meaning = sense
                .gloss
                .iter()
                .take(2)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            candidates.push((
                -score,
                len,
                Word {
                    seq,
                    word: word.clone(),
                    reading,
                    meaning,
                },
                level,
            ));
        }
        candidates.sort_by_key(|c| (c.0, c.1, c.2.seq));
        let mut have: HashMap<char, usize> = HashMap::new();
        let mut seen: HashSet<String> = HashSet::new();
        for (_, _, word, level) in candidates {
            let own: Vec<char> = word
                .word
                .chars()
                .filter(|c| self.level_of(c.encode_utf8(&mut [0; 4])) == Some(level))
                .collect();
            let wanted = own
                .iter()
                .any(|c| have.get(c).copied().unwrap_or(0) < WORDS_PER_KANJI);
            if wanted && seen.insert(word.word.clone()) {
                for c in own {
                    *have.entry(c).or_default() += 1;
                }
                self.levels[level].words.push(word);
            }
        }
        Ok(())
    }

    /// Index of the level that teaches this kanji.
    pub fn level_of(&self, kanji: &str) -> Option<usize> {
        self.by_kanji.get(kanji).copied()
    }

    /// "Seed 1", "Leaf 3" and so on.
    pub fn name(&self, index: usize) -> String {
        let tier = self.levels[index].tier;
        let first = self.levels.iter().position(|l| l.tier == tier).unwrap_or(0);
        format!("{} {}", TIERS[tier].name, index - first + 1)
    }
}

// ---------------------------------------------------------------- progress

#[derive(Debug, Clone, Copy)]
pub struct Known {
    pub id: i64,
    pub stage: i64,
    /// Reached guru at least once.
    pub passed: bool,
}

/// The user's kanji and words, by characters.
pub struct Progress {
    kanji: HashMap<String, Known>,
    vocab: HashMap<String, Known>,
    opened: Vec<usize>,
}

impl Progress {
    pub fn load(conn: &Connection) -> Result<Progress> {
        let mut p = Progress {
            kanji: HashMap::new(),
            vocab: HashMap::new(),
            opened: opened(conn)?,
        };
        let mut st = conn.prepare(
            "SELECT kind, characters, id, stage, passed_at IS NOT NULL OR stage >= ?1
             FROM item WHERE kind IN ('kanji', 'vocab') ORDER BY stage",
        )?;
        let rows = st.query_map([KNOWN], |r| {
            let known = Known {
                id: r.get(2)?,
                stage: r.get(3)?,
                passed: r.get(4)?,
            };
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, known))
        })?;
        for row in rows {
            let (kind, chars, known) = row?;
            if kind == "kanji" {
                &mut p.kanji
            } else {
                &mut p.vocab
            }
            .insert(chars, known);
        }
        Ok(p)
    }

    pub fn kanji(&self, k: &str) -> Option<Known> {
        self.kanji.get(k).copied()
    }

    pub fn word(&self, w: &str) -> Option<Known> {
        self.vocab.get(w).copied()
    }

    /// A word opens once all of its kanji are known.
    pub fn word_ready(&self, w: &str) -> bool {
        items::kanji_in(w)
            .iter()
            .all(|k| self.kanji(k).is_some_and(|k| k.stage >= KNOWN))
    }

    pub fn status(&self, course: &Course, index: usize) -> Status {
        let kanji = &course.levels[index].kanji;
        let known = kanji
            .iter()
            .filter(|k| self.kanji(k).is_some_and(|k| k.passed))
            .count();
        let started = kanji.iter().filter(|k| self.kanji(k).is_some()).count();
        Status {
            level: index + 1,
            name: course.name(index),
            total: kanji.len(),
            known,
            started,
            needed: (kanji.len() * 9).div_ceil(10),
            passed: known * 10 >= kanji.len() * 9,
            open: self.opened.contains(&index),
        }
    }

    /// The first level that isn't passed yet.
    pub fn current(&self, course: &Course) -> Option<Status> {
        (0..course.levels.len())
            .map(|i| self.status(course, i))
            .find(|s| !s.passed)
    }
}

/// A level is passed when 90% of its kanji have reached guru.
#[derive(Debug, Serialize)]
pub struct Status {
    pub level: usize,
    pub name: String,
    pub total: usize,
    pub known: usize,
    pub started: usize,
    pub needed: usize,
    pub passed: bool,
    pub open: bool,
}

fn opened(conn: &Connection) -> Result<Vec<usize>> {
    Ok(db::get_meta(conn, "open_levels")?
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default())
}

/// Put a level's kanji into lessons, plus the words that are ready.
/// Returns how many kanji and words were added.
pub fn open(
    conn: &mut Connection,
    course: &Course,
    index: usize,
    now: i64,
) -> Result<(usize, usize)> {
    let level = course.levels.get(index).context("no such level")?;
    let added = items::add_kanji(conn, &level.kanji, false, now)?
        .iter()
        .filter(|(_, new)| *new)
        .count();
    let mut open = opened(conn)?;
    if !open.contains(&index) {
        open.push(index);
        db::set_meta(conn, "open_levels", &serde_json::to_string(&open)?)?;
    }
    let words = unlock_words(conn, course, now)?.len();
    Ok((added, words))
}

/// Add the words of opened levels whose kanji are all known by now.
pub fn unlock_words(conn: &mut Connection, course: &Course, now: i64) -> Result<Vec<String>> {
    let progress = Progress::load(conn)?;
    let tx = conn.transaction()?;
    let mut out = Vec::new();
    for level in progress.opened.iter().filter_map(|i| course.levels.get(*i)) {
        for w in &level.words {
            if progress.word(&w.word).is_some() || !progress.word_ready(&w.word) {
                continue;
            }
            let entry = dict::entry(&tx, w.seq)?.context("dictionary entry is gone")?;
            if items::add_vocab(&tx, &entry, &w.word, &w.reading, "", now)?.1 {
                out.push(w.word.clone());
            }
        }
    }
    tx.commit()?;
    Ok(out)
}
