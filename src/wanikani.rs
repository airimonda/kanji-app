//! Import WaniKani progress: from the folder written by
//! `export/export_wanikani.py`, which is read-only input, or straight from
//! the account (`src/wanikani_api.rs`). Only the user's own progress, notes and synonyms are used;
//! meanings come from the EDRDG dictionaries.

use crate::kana::{is_all_kana, norm_meaning, norm_reading};
use crate::{components, db, dict, items, srs};
use anyhow::{bail, Context, Result};
use rusqlite::{params, Connection};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::Path;

#[derive(Deserialize)]
struct Manifest {
    format: String,
    version: i64,
    exported_at: String,
    wanikani_level: Option<i64>,
}

/// WaniKani wraps every record in an object with a `data` field.
#[derive(Deserialize)]
pub(crate) struct Wrapped<T> {
    pub data: T,
}

/// Everything an import needs, wherever it came from.
pub(crate) struct Export {
    pub exported_at: String,
    pub level: Option<i64>,
    pub assignments: Vec<Wrapped<Assignment>>,
    pub stats: Vec<Wrapped<Stats>>,
    pub materials: Vec<Wrapped<Material>>,
    pub subjects: Vec<Subject>,
    pub levels: serde_json::Value,
}

#[derive(Deserialize)]
pub(crate) struct Assignment {
    subject_id: i64,
    srs_stage: i64,
    available_at: Option<String>,
    unlocked_at: Option<String>,
    started_at: Option<String>,
    passed_at: Option<String>,
    burned_at: Option<String>,
    #[serde(default)]
    hidden: bool,
}

#[derive(Deserialize, Default)]
pub(crate) struct Stats {
    subject_id: i64,
    meaning_correct: i64,
    meaning_incorrect: i64,
    reading_correct: i64,
    reading_incorrect: i64,
}

#[derive(Deserialize)]
pub(crate) struct Material {
    subject_id: i64,
    meaning_note: Option<String>,
    reading_note: Option<String>,
    #[serde(default)]
    meaning_synonyms: Vec<String>,
}

#[derive(Deserialize)]
pub(crate) struct Subject {
    pub id: i64,
    pub object: String,
    pub level: Option<i64>,
    pub characters: Option<String>,
    #[serde(default)]
    pub readings: Vec<SubjectReading>,
}

#[derive(Deserialize)]
pub(crate) struct SubjectReading {
    pub reading: Option<String>,
    pub primary: Option<bool>,
    /// Called `accepted_answer` by the API.
    #[serde(alias = "accepted_answer")]
    pub accepted: Option<bool>,
}

#[derive(Debug, Default)]
pub struct Summary {
    pub created: usize,
    pub updated: usize,
    /// Items whose progress in this app was kept instead of the export's.
    pub kept_local: usize,
    pub hidden: usize,
    pub no_subject: usize,
    pub kinds: BTreeMap<String, usize>,
    pub stages: BTreeMap<i64, usize>,
    pub due: i64,
    pub unmatched: Vec<String>,
    pub image_only: usize,
}

impl fmt::Display for Summary {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        writeln!(f, "{} new items, {} updated", self.created, self.updated)?;
        if self.kept_local > 0 {
            writeln!(f, "{} kept the progress made in this app", self.kept_local)?;
        }
        if self.hidden + self.no_subject > 0 {
            writeln!(
                f,
                "skipped: {} hidden, {} without a subject",
                self.hidden, self.no_subject
            )?;
        }
        let kinds: Vec<String> = self.kinds.iter().map(|(k, n)| format!("{k} {n}")).collect();
        writeln!(f, "by kind:  {}", kinds.join(", "))?;
        let mut groups: Vec<(&str, usize)> = Vec::new();
        for (stage, n) in &self.stages {
            let name = srs::stage_name(*stage);
            match groups.last_mut() {
                Some((g, total)) if *g == name => *total += n,
                _ => groups.push((name, *n)),
            }
        }
        let groups: Vec<String> = groups.iter().map(|(g, n)| format!("{g} {n}")).collect();
        writeln!(f, "by stage: {}", groups.join(", "))?;
        writeln!(f, "reviews due now: {}", self.due)?;
        if self.image_only > 0 {
            writeln!(f, "components without a text form: {}", self.image_only)?;
        }
        if self.unmatched.is_empty() {
            write!(f, "every kanji and word was found in the dictionaries")
        } else {
            write!(
                f,
                "not found in the dictionaries ({}), left out until you add meanings: {}",
                self.unmatched.len(),
                self.unmatched.join(" ")
            )
        }
    }
}

fn load<T: DeserializeOwned>(dir: &Path, name: &str) -> Result<T> {
    let path = dir.join(name);
    let text =
        std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))
}

fn time(s: &Option<String>) -> Result<Option<i64>> {
    s.as_deref()
        .map(|s| {
            chrono::DateTime::parse_from_rfc3339(s)
                .map(|t| t.timestamp())
                .with_context(|| format!("bad time in export: {s}"))
        })
        .transpose()
}

fn push_new(list: &mut Vec<String>, s: &str, norm: fn(&str) -> String) {
    let s = s.trim();
    if !s.is_empty() && !list.iter().any(|x| norm(x) == norm(s)) {
        list.push(s.to_string());
    }
}

pub fn import(conn: &mut Connection, dir: &Path, now: i64) -> Result<Summary> {
    let manifest: Manifest = load(dir, "manifest.json")?;
    if manifest.format != "kanji-app-wanikani-export" || manifest.version != 1 {
        bail!(
            "{} is not a version 1 kanji-app WaniKani export",
            dir.display()
        );
    }
    let export = Export {
        exported_at: manifest.exported_at,
        level: manifest.wanikani_level,
        assignments: load(dir, "assignments.json")?,
        stats: load(dir, "review_statistics.json")?,
        materials: load(dir, "study_materials.json")?,
        subjects: load(dir, "subjects.json")?,
        levels: load(dir, "level_progressions.json")?,
    };
    save(conn, export, now)
}

pub(crate) fn save(conn: &mut Connection, export: Export, now: i64) -> Result<Summary> {
    let (words, kanji, _) = dict::has_dictionaries(conn)?;
    if words == 0 || kanji == 0 {
        bail!("the dictionaries are empty; run `kanji import-dict` first");
    }
    let Export {
        exported_at,
        level,
        assignments,
        stats,
        materials,
        subjects,
        levels,
    } = export;
    let subjects: HashMap<i64, Subject> = subjects.into_iter().map(|s| (s.id, s)).collect();
    let stats: HashMap<i64, Stats> = stats
        .into_iter()
        .map(|s| (s.data.subject_id, s.data))
        .collect();
    let materials: HashMap<i64, Material> = materials
        .into_iter()
        .map(|m| (m.data.subject_id, m.data))
        .collect();
    let no_stats = Stats::default();

    let mut sum = Summary::default();
    let tx = conn.transaction()?;
    for Wrapped { data: a } in &assignments {
        if a.hidden {
            sum.hidden += 1;
            continue;
        }
        let Some(subject) = subjects.get(&a.subject_id) else {
            sum.no_subject += 1;
            continue;
        };
        let kind = match subject.object.as_str() {
            "radical" => "component",
            "kanji" => "kanji",
            "vocabulary" | "kana_vocabulary" => "vocab",
            other => bail!("unknown subject type in export: {other}"),
        };
        let chars = subject.characters.clone().unwrap_or_default();
        if chars.is_empty() {
            sum.image_only += 1;
        }
        let primary = subject
            .readings
            .iter()
            .find(|r| r.primary == Some(true))
            .and_then(|r| r.reading.clone())
            .unwrap_or_default();
        let reading = if kind == "vocab" && !is_all_kana(&chars) {
            primary.as_str()
        } else {
            ""
        };

        let mut readings: Vec<String> = Vec::new();
        for r in subject.readings.iter().filter(|r| r.accepted == Some(true)) {
            push_new(
                &mut readings,
                r.reading.as_deref().unwrap_or(""),
                norm_reading,
            );
        }
        let mut meanings: Vec<String> = Vec::new();
        match kind {
            "kanji" => {
                if let Some(info) = dict::kanji_info(&tx, &chars)? {
                    for r in info.accepted_readings() {
                        push_new(&mut readings, &r, norm_reading);
                    }
                    meanings = info.meanings;
                }
            }
            "vocab" => {
                // Counters and suffixes are written with a leading 〜.
                let word = chars.trim_matches(|c| matches!(c, '〜' | '～'));
                if is_all_kana(word) && readings.is_empty() {
                    readings.push(word.to_string());
                }
                if let Some(e) = dict::best_entry(&tx, word, Some(reading))? {
                    meanings = if word == chars {
                        e.meanings(3)
                    } else {
                        e.affix_meanings(3)
                    };
                }
            }
            _ => meanings = components::names(&tx, &chars)?,
        }
        if kind != "component" && meanings.is_empty() {
            sum.unmatched.push(chars.clone());
        }
        let material = materials.get(&a.subject_id);
        let synonyms = material
            .map(|m| m.meaning_synonyms.as_slice())
            .unwrap_or_default();
        for s in synonyms {
            push_new(&mut meanings, s, norm_meaning);
        }
        let note = material
            .map(|m| {
                [&m.meaning_note, &m.reading_note]
                    .into_iter()
                    .flatten()
                    .map(|n| n.trim())
                    .filter(|n| !n.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n\n")
            })
            .unwrap_or_default();

        let started = time(&a.started_at)?;
        let stage = if started.is_none() {
            0
        } else {
            a.srs_stage.clamp(0, srs::BURNED)
        };
        let available = match stage {
            0 | srs::BURNED => None,
            // A started item always needs a review time, or it would never come up.
            _ => Some(time(&a.available_at)?.unwrap_or(now)),
        };
        let st = stats.get(&a.subject_id).unwrap_or(&no_stats);

        let existing = match items::by_wk_id(&tx, a.subject_id)? {
            Some(i) => Some(i),
            None => items::find(&tx, kind, &chars, reading)?,
        };
        let id = match existing {
            None => {
                sum.created += 1;
                tx.execute(
                    "INSERT INTO item(kind, characters, reading, meanings, readings, note, level,
                        wk_subject_id, source, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'wanikani', ?9)",
                    params![
                        kind,
                        chars,
                        reading,
                        serde_json::to_string(&meanings)?,
                        serde_json::to_string(&readings)?,
                        note,
                        subject.level,
                        a.subject_id,
                        now
                    ],
                )?;
                Some(tx.last_insert_rowid())
            }
            Some(mut i) => {
                sum.updated += 1;
                // Keep edits made in the app: fill empty lists, otherwise only
                // add the user's own synonyms.
                if i.meanings.is_empty() {
                    i.meanings = meanings;
                } else {
                    for s in synonyms {
                        push_new(&mut i.meanings, s, norm_meaning);
                    }
                }
                if i.readings.is_empty() {
                    i.readings = readings;
                }
                if i.note.is_empty() {
                    i.note = note;
                }
                tx.execute(
                    "UPDATE item SET meanings = ?2, readings = ?3, note = ?4,
                        level = coalesce(level, ?5), wk_subject_id = coalesce(wk_subject_id, ?6)
                     WHERE id = ?1",
                    params![
                        i.id,
                        serde_json::to_string(&i.meanings)?,
                        serde_json::to_string(&i.readings)?,
                        i.note,
                        subject.level,
                        a.subject_id
                    ],
                )?;
                // Never overwrite progress made in this app with an old export.
                let reviewed = items::count(
                    &tx,
                    "SELECT count(*) FROM review_log WHERE item_id = ?1",
                    [i.id],
                )? > 0;
                let studied_here = i.stage > 0 && (stage == 0 || i.source == "manual");
                let other_subject =
                    i.wk_subject_id.is_some_and(|w| w != a.subject_id) && i.stage >= stage;
                if reviewed || studied_here || other_subject {
                    sum.kept_local += 1;
                    None
                } else {
                    Some(i.id)
                }
            }
        };
        if let Some(id) = id {
            tx.execute(
                "UPDATE item SET stage = ?2, available_at = ?3, unlocked_at = ?4, started_at = ?5,
                    passed_at = ?6, burned_at = ?7, meaning_correct = ?8, meaning_incorrect = ?9,
                    reading_correct = ?10, reading_incorrect = ?11
                 WHERE id = ?1",
                params![
                    id,
                    stage,
                    available,
                    time(&a.unlocked_at)?,
                    started,
                    time(&a.passed_at)?,
                    time(&a.burned_at)?,
                    st.meaning_correct,
                    st.meaning_incorrect,
                    st.reading_correct,
                    st.reading_incorrect
                ],
            )?;
        }
        *sum.kinds.entry(kind.to_string()).or_default() += 1;
        *sum.stages.entry(stage).or_default() += 1;
    }
    if let Some(level) = level {
        db::set_meta(&tx, "wk_level", &level.to_string())?;
    }
    db::set_meta(&tx, "wk_exported_at", &exported_at)?;
    db::set_meta(&tx, "wk_level_progressions", &levels.to_string())?;
    sum.due = items::due_count(&tx, now)?;
    tx.commit()?;
    Ok(sum)
}
