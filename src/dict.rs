//! Import and look up the EDRDG dictionaries: JMdict (words), KANJIDIC2
//! (kanji) and KRADFILE (kanji components). These files are the property of
//! the Electronic Dictionary Research and Development Group and are used
//! under its licence (CC BY-SA 4.0). See https://www.edrdg.org/edrdg/licence.html

use crate::kana::{is_all_kana, is_japanese, norm_meaning, norm_reading, to_hiragana};
use anyhow::{Context, Result};
use quick_xml::events::Event;
use quick_xml::Reader;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::Path;

/// Read a file, un-gzipping it if needed.
fn read_bytes(path: &Path) -> Result<Vec<u8>> {
    let raw = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    if raw.starts_with(&[0x1f, 0x8b]) {
        let mut out = Vec::new();
        flate2::read::GzDecoder::new(&raw[..]).read_to_end(&mut out)?;
        Ok(out)
    } else {
        Ok(raw)
    }
}

fn read_text(path: &Path) -> Result<String> {
    let bytes = read_bytes(path)?;
    match String::from_utf8(bytes) {
        Ok(s) => Ok(s),
        Err(e) => {
            // KRADFILE ships as EUC-JP.
            let (s, _, _) = encoding_rs::EUC_JP.decode(e.as_bytes());
            Ok(s.into_owned())
        }
    }
}

/// JMdict uses DTD entities like &n; or &v5k; for part of speech. Replace
/// them with their bare names so the XML parser doesn't need the DTD.
fn flatten_entities(xml: &str) -> String {
    let re = regex::Regex::new(r"&([A-Za-z][A-Za-z0-9_.\-]*);").unwrap();
    re.replace_all(xml, |c: &regex::Captures| match &c[1] {
        "amp" | "lt" | "gt" | "quot" | "apos" => c[0].to_string(),
        name => name.to_string(),
    })
    .into_owned()
}

#[derive(Debug, Default, Serialize, Deserialize, Clone)]
pub struct Reb {
    pub t: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub restr: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub nokanji: bool,
}

#[derive(Debug, Default, Serialize, Deserialize, Clone)]
pub struct Sense {
    pub pos: Vec<String>,
    pub gloss: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub misc: Vec<String>,
}

#[derive(Debug, Default, Serialize, Deserialize, Clone)]
pub struct Entry {
    #[serde(default)]
    pub seq: i64,
    pub k: Vec<String>,
    pub r: Vec<Reb>,
    pub s: Vec<Sense>,
}

impl Entry {
    /// Readings that go with written form `k` (all readings if `k` is kana).
    pub fn readings_for(&self, k: &str) -> Vec<String> {
        if !self.k.iter().any(|x| x == k) {
            return self.r.iter().map(|r| r.t.clone()).collect();
        }
        self.r
            .iter()
            .filter(|r| !r.nokanji && (r.restr.is_empty() || r.restr.iter().any(|x| x == k)))
            .map(|r| r.t.clone())
            .collect()
    }

    pub fn meanings(&self, max_senses: usize) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for s in self.s.iter().take(max_senses) {
            for g in &s.gloss {
                if !out.contains(g) {
                    out.push(g.clone());
                }
            }
        }
        out
    }
}

impl Entry {
    /// Meanings for a word written with 〜: counter and affix senses first.
    pub fn affix_meanings(&self, max_senses: usize) -> Vec<String> {
        let mut e = self.clone();
        let is_affix = |s: &Sense| {
            s.pos
                .iter()
                .any(|p| matches!(p.as_str(), "ctr" | "suf" | "pref"))
        };
        e.s.sort_by_key(|s| !is_affix(s));
        e.meanings(max_senses)
    }
}

const PRI: &[(&str, i64)] = &[
    ("news1", 3),
    ("ichi1", 3),
    ("spec1", 3),
    ("gai1", 2),
    ("news2", 1),
    ("ichi2", 1),
    ("spec2", 1),
    ("gai2", 1),
];

pub fn import_jmdict(conn: &mut Connection, path: &Path) -> Result<usize> {
    let xml = flatten_entities(&read_text(path)?);
    let mut reader = Reader::from_str(&xml);
    reader.config_mut().trim_text(true);

    let tx = conn.transaction()?;
    tx.execute("DELETE FROM jm_form", [])?;
    tx.execute("DELETE FROM jm_entry", [])?;
    let mut count = 0;
    {
        let mut ins_e =
            tx.prepare("INSERT OR REPLACE INTO jm_entry(seq, prio, json) VALUES (?1, ?2, ?3)")?;
        let mut ins_f = tx.prepare("INSERT INTO jm_form(form, seq, kana) VALUES (?1, ?2, ?3)")?;

        let mut entry = Entry::default();
        let mut prio = 0i64;
        let mut cur_reb: Option<Reb> = None;
        let mut cur_sense: Option<Sense> = None;
        // Search-only forms (sK/sk) are indexed but never shown or accepted.
        let mut cur_keb = String::new();
        let mut hidden = false;
        let mut hidden_forms: Vec<(String, i64)> = Vec::new();
        let mut last_pos: Vec<String> = Vec::new();
        let mut tag = String::new();

        loop {
            match reader.read_event()? {
                Event::Start(e) => {
                    tag = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                    match tag.as_str() {
                        "entry" => {
                            entry = Entry::default();
                            prio = 0;
                            last_pos.clear();
                            hidden_forms.clear();
                        }
                        "k_ele" => {
                            cur_keb.clear();
                            hidden = false;
                        }
                        "r_ele" => {
                            cur_reb = Some(Reb::default());
                            hidden = false;
                        }
                        "sense" => cur_sense = Some(Sense::default()),
                        "gloss" => {
                            // keep English only (JMdict_e has only English anyway)
                            let lang = e
                                .attributes()
                                .flatten()
                                .find(|a| a.key.as_ref() == b"xml:lang")
                                .map(|a| String::from_utf8_lossy(&a.value).into_owned());
                            if lang.map(|l| l != "eng").unwrap_or(false) {
                                tag = "gloss_other".into();
                            }
                        }
                        _ => {}
                    }
                }
                Event::Empty(e) => {
                    if e.name().as_ref() == b"re_nokanji" {
                        if let Some(r) = cur_reb.as_mut() {
                            r.nokanji = true;
                        }
                    }
                }
                Event::Text(t) => {
                    let text = t.unescape()?.into_owned();
                    match tag.as_str() {
                        "ent_seq" => entry.seq = text.parse().unwrap_or(0),
                        "keb" => cur_keb = text,
                        "ke_inf" | "re_inf" => hidden |= matches!(text.as_str(), "sK" | "sk"),
                        "reb" => {
                            if let Some(r) = cur_reb.as_mut() {
                                r.t = text
                            }
                        }
                        "re_restr" => {
                            if let Some(r) = cur_reb.as_mut() {
                                r.restr.push(text)
                            }
                        }
                        "ke_pri" | "re_pri" => {
                            if let Some((_, w)) = PRI.iter().find(|(p, _)| *p == text) {
                                prio += w;
                            } else if let Some(nf) =
                                text.strip_prefix("nf").and_then(|n| n.parse::<i64>().ok())
                            {
                                // nf01 = the 500 most frequent words in newspapers, up to nf48
                                prio += (49 - nf).max(0) / 4;
                            }
                        }
                        "pos" => {
                            if let Some(s) = cur_sense.as_mut() {
                                s.pos.push(text)
                            }
                        }
                        "misc" => {
                            if let Some(s) = cur_sense.as_mut() {
                                s.misc.push(text)
                            }
                        }
                        "gloss" => {
                            if let Some(s) = cur_sense.as_mut() {
                                s.gloss.push(text)
                            }
                        }
                        _ => {}
                    }
                }
                Event::End(e) => {
                    match e.name().as_ref() {
                        b"k_ele" => {
                            let k = std::mem::take(&mut cur_keb);
                            if hidden {
                                hidden_forms.push((k, 0))
                            } else {
                                entry.k.push(k)
                            }
                        }
                        b"r_ele" => {
                            if let Some(r) = cur_reb.take() {
                                if hidden {
                                    hidden_forms.push((r.t, 1))
                                } else {
                                    entry.r.push(r)
                                }
                            }
                        }
                        b"sense" => {
                            if let Some(mut s) = cur_sense.take() {
                                // part of speech carries over to later senses
                                if s.pos.is_empty() {
                                    s.pos = last_pos.clone();
                                } else {
                                    last_pos = s.pos.clone();
                                }
                                if !s.gloss.is_empty() {
                                    entry.s.push(s);
                                }
                            }
                        }
                        b"entry" => {
                            let json = serde_json::to_string(&entry)?;
                            ins_e.execute(params![entry.seq, prio, json])?;
                            for k in &entry.k {
                                ins_f.execute(params![k, entry.seq, 0])?;
                            }
                            for r in &entry.r {
                                ins_f.execute(params![r.t, entry.seq, 1])?;
                            }
                            for (f, kana) in &hidden_forms {
                                ins_f.execute(params![f, entry.seq, kana])?;
                            }
                            count += 1;
                        }
                        _ => {}
                    }
                    tag.clear();
                }
                Event::Eof => break,
                _ => {}
            }
        }
    }
    tx.commit()?;
    Ok(count)
}

#[derive(Debug, Default, Serialize, Deserialize, Clone)]
pub struct KanjiInfo {
    pub on: Vec<String>,
    pub kun: Vec<String>,
    pub nanori: Vec<String>,
    pub meanings: Vec<String>,
}

impl KanjiInfo {
    /// Readings accepted in reviews, in hiragana. 食: しょく, じき, く, た ...
    pub fn accepted_readings(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for r in self.on.iter().chain(self.kun.iter()) {
            let r = to_hiragana(r).replace('-', "");
            let stem = r.split('.').next().unwrap_or("").to_string();
            for v in [stem, r.replace('.', "")] {
                if !v.is_empty() && !out.contains(&v) {
                    out.push(v);
                }
            }
        }
        out
    }
}

pub fn import_kanjidic(conn: &mut Connection, path: &Path) -> Result<usize> {
    let xml = read_text(path)?;
    let mut reader = Reader::from_str(&xml);
    reader.config_mut().trim_text(true);
    let tx = conn.transaction()?;
    tx.execute("DELETE FROM kanji_dict", [])?;
    let mut count = 0;
    {
        let mut ins = tx.prepare(
            "INSERT OR REPLACE INTO kanji_dict(literal, grade, jlpt, freq, strokes, json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        let mut tag = String::new();
        let mut r_type = String::new();
        let mut m_lang_other = false;
        let mut literal = String::new();
        let (mut grade, mut jlpt, mut freq, mut strokes): (
            Option<i64>,
            Option<i64>,
            Option<i64>,
            Option<i64>,
        ) = (None, None, None, None);
        let mut info = KanjiInfo::default();
        loop {
            match reader.read_event()? {
                Event::Start(e) => {
                    tag = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                    match tag.as_str() {
                        "character" => {
                            literal.clear();
                            info = KanjiInfo::default();
                            grade = None;
                            jlpt = None;
                            freq = None;
                            strokes = None;
                        }
                        "reading" => {
                            r_type = e
                                .attributes()
                                .flatten()
                                .find(|a| a.key.as_ref() == b"r_type")
                                .map(|a| String::from_utf8_lossy(&a.value).into_owned())
                                .unwrap_or_default();
                        }
                        "meaning" => {
                            m_lang_other = e
                                .attributes()
                                .flatten()
                                .any(|a| a.key.as_ref() == b"m_lang");
                        }
                        _ => {}
                    }
                }
                Event::Text(t) => {
                    let text = t.unescape()?.into_owned();
                    match tag.as_str() {
                        "literal" => literal = text,
                        "grade" => grade = text.parse().ok(),
                        "jlpt" => jlpt = text.parse().ok(),
                        "freq" => freq = text.parse().ok(),
                        "stroke_count" => {
                            if strokes.is_none() {
                                strokes = text.parse().ok()
                            }
                        }
                        "reading" if r_type == "ja_on" => info.on.push(text),
                        "reading" if r_type == "ja_kun" => info.kun.push(text),
                        "nanori" => info.nanori.push(text),
                        "meaning" if !m_lang_other => info.meanings.push(text),
                        _ => {}
                    }
                }
                Event::End(e) => {
                    if e.name().as_ref() == b"character" && !literal.is_empty() {
                        ins.execute(params![
                            literal,
                            grade,
                            jlpt,
                            freq,
                            strokes,
                            serde_json::to_string(&info)?
                        ])?;
                        count += 1;
                    }
                    tag.clear();
                }
                Event::Eof => break,
                _ => {}
            }
        }
    }
    tx.commit()?;
    Ok(count)
}

/// KRADFILE lines look like `亜 : ｜ 一 口`. Several files can be given
/// (kradfile and kradfile2); later files add kanji the earlier ones lack.
pub fn import_kradfile(conn: &mut Connection, paths: &[&Path]) -> Result<usize> {
    let tx = conn.transaction()?;
    tx.execute("DELETE FROM krad", [])?;
    let mut count = 0;
    {
        let mut ins =
            tx.prepare("INSERT OR IGNORE INTO krad(kanji, components) VALUES (?1, ?2)")?;
        for p in paths {
            for line in read_text(p)?.lines() {
                if line.starts_with('#') {
                    continue;
                }
                if let Some((k, comps)) = line.split_once(" : ") {
                    let comps: Vec<&str> = comps.split_whitespace().collect();
                    count += ins.execute(params![k.trim(), comps.join(" ")])?;
                }
            }
        }
    }
    tx.commit()?;
    Ok(count)
}

pub fn kanji_info(conn: &Connection, literal: &str) -> Result<Option<KanjiInfo>> {
    let json: Option<String> = conn
        .query_row(
            "SELECT json FROM kanji_dict WHERE literal = ?1",
            [literal],
            |r| r.get(0),
        )
        .optional()?;
    Ok(json.and_then(|j| serde_json::from_str(&j).ok()))
}

/// KRADFILE writes some shapes as a whole kanji that has them, because its
/// character set lacks them: 化 stands for the person on its left side.
fn real_shape(component: &str) -> &str {
    match component {
        "化" => "ｲ",
        "个" => "𠆢",
        "并" => "丷",
        "刈" => "刂",
        "込" => "⻌",
        "尚" => "⺌",
        "忙" => "忄",
        "扎" => "扌",
        "汁" => "氵",
        "犯" => "犭",
        "艾" => "艹",
        "邦" | "阡" => "阝",
        "老" => "耂",
        "杰" => "灬",
        "礼" => "ネ",
        "疔" => "疒",
        "禹" => "禸",
        "初" => "衤",
        "買" => "罒",
        "乞" => "𠂉",
        "滴" => "啇",
        "｜" => "丨",
        "ノ" => "丿",
        "厶" => "ム",
        "卜" => "ト",
        other => other,
    }
}

/// The components of a kanji, in the shapes they have there.
pub fn components(conn: &Connection, kanji: &str) -> Result<Vec<String>> {
    let c: Option<String> = conn
        .query_row(
            "SELECT components FROM krad WHERE kanji = ?1",
            [kanji],
            |r| r.get(0),
        )
        .optional()?;
    Ok(c.map(|c| {
        let mut out: Vec<String> = Vec::new();
        for x in c.split_whitespace().filter(|x| *x != kanji) {
            let x = real_shape(x);
            if x != kanji && !out.iter().any(|o| o == x) {
                out.push(x.into());
            }
        }
        out
    })
    .unwrap_or_default())
}

/// Entries whose written or kana form is exactly `form`, most common first.
pub fn entries_for(conn: &Connection, form: &str) -> Result<Vec<Entry>> {
    let mut st = conn.prepare(
        "SELECT e.seq, e.json FROM jm_form f JOIN jm_entry e ON e.seq = f.seq
         WHERE f.form = ?1 GROUP BY e.seq ORDER BY e.prio DESC, e.seq LIMIT 20",
    )?;
    let rows = st.query_map([form], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (seq, json) = row?;
        if let Ok(mut e) = serde_json::from_str::<Entry>(&json) {
            e.seq = seq;
            out.push(e);
        }
    }
    Ok(out)
}

/// Best entry for a word, preferring one whose readings include `reading`.
pub fn best_entry(conn: &Connection, word: &str, reading: Option<&str>) -> Result<Option<Entry>> {
    let entries = entries_for(conn, word)?;
    if let Some(r) = reading.filter(|r| !r.is_empty()) {
        let r = norm_reading(r);
        if let Some(e) = entries
            .iter()
            .find(|e| e.readings_for(word).iter().any(|x| norm_reading(x) == r))
        {
            return Ok(Some(e.clone()));
        }
    }
    if is_all_kana(word) {
        // これ or いる: prefer words that are normally written in kana, and
        // whose main reading this is (あなた is 貴方, not a rare 彼方).
        let usually_kana = |e: &&Entry| {
            e.k.is_empty()
                || e.s
                    .first()
                    .is_some_and(|s| s.misc.iter().any(|m| m == "uk"))
        };
        let main_reading = |e: &&Entry| e.r.first().is_some_and(|r| r.t == word);
        let found = entries
            .iter()
            .find(|e| usually_kana(e) && main_reading(e))
            .or_else(|| entries.iter().find(usually_kana));
        if let Some(e) = found {
            return Ok(Some(e.clone()));
        }
    }
    Ok(entries.into_iter().next())
}

pub fn entry(conn: &Connection, seq: i64) -> Result<Option<Entry>> {
    let json: Option<String> = conn
        .query_row("SELECT json FROM jm_entry WHERE seq = ?1", [seq], |r| {
            r.get(0)
        })
        .optional()?;
    Ok(json.and_then(|j| serde_json::from_str(&j).ok()))
}

/// A search hit. `common` means JMdict marks the word with a priority tag.
pub struct Hit {
    pub entry: Entry,
    pub common: bool,
}

/// Search words by Japanese form (exact matches, then prefix) or, for
/// anything without Japanese characters, by English meaning.
pub fn search(conn: &Connection, q: &str, limit: usize) -> Result<Vec<Hit>> {
    let q = q.trim();
    if q.is_empty() {
        return Ok(Vec::new());
    }
    type Row = (i64, i64, String);
    let read =
        |r: &rusqlite::Row| -> rusqlite::Result<Row> { Ok((r.get(0)?, r.get(1)?, r.get(2)?)) };
    let to_hit = |(seq, prio, json): Row| -> Option<Hit> {
        let mut entry: Entry = serde_json::from_str(&json).ok()?;
        entry.seq = seq;
        Some(Hit {
            entry,
            common: prio > 0,
        })
    };
    if q.chars().any(is_japanese) {
        let mut st = conn.prepare(
            "SELECT e.seq, e.prio, e.json FROM jm_form f JOIN jm_entry e ON e.seq = f.seq
             WHERE f.form >= ?1 AND f.form < ?2
             GROUP BY e.seq ORDER BY max(f.form = ?1) DESC, e.prio DESC, e.seq LIMIT ?3",
        )?;
        let rows = st
            .query_map(params![q, format!("{q}\u{10FFFF}"), limit as i64], read)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        return Ok(rows.into_iter().filter_map(to_hit).collect());
    }
    let want = norm_meaning(q);
    if want.is_empty() {
        return Ok(Vec::new());
    }
    let mut st = conn.prepare(
        "SELECT seq, prio, json FROM jm_entry WHERE json LIKE ?1 ESCAPE '\\'
         ORDER BY prio DESC, seq LIMIT 3000",
    )?;
    let longest = want.split(' ').max_by_key(|w| w.len()).unwrap_or(&want);
    let rows = st
        .query_map([format!("%{}%", like_escape(longest))], read)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut hits: Vec<(usize, i64, Hit)> = Vec::new();
    for row in rows {
        let prio = row.1;
        let Some(hit) = to_hit(row) else { continue };
        // Rank: exact gloss in an early sense first, then whole-word matches.
        let rank = hit
            .entry
            .s
            .iter()
            .enumerate()
            .flat_map(|(i, s)| {
                // Earlier senses, then earlier glosses, are the more central ones.
                let glosses = s.gloss.iter().enumerate();
                glosses.map(move |(j, g)| (i.min(5) * 4 + j.min(3), norm_meaning(g)))
            })
            .filter_map(|(place, g)| {
                if g == want {
                    Some(place)
                } else if format!(" {g} ").contains(&format!(" {want} ")) {
                    Some(100 + place)
                } else {
                    None
                }
            })
            .min();
        if let Some(rank) = rank {
            hits.push((rank, -prio, hit));
        }
    }
    hits.sort_by_key(|(rank, prio, h)| (*rank, *prio, h.entry.seq));
    Ok(hits.into_iter().take(limit).map(|(_, _, h)| h).collect())
}

/// Escape `%`, `_` and `\` for `LIKE ... ESCAPE '\'`.
pub fn like_escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

pub fn has_dictionaries(conn: &Connection) -> Result<(i64, i64, i64)> {
    let jm: i64 = conn.query_row("SELECT count(*) FROM jm_entry", [], |r| r.get(0))?;
    let kd: i64 = conn.query_row("SELECT count(*) FROM kanji_dict", [], |r| r.get(0))?;
    let kr: i64 = conn.query_row("SELECT count(*) FROM krad", [], |r| r.get(0))?;
    Ok((jm, kd, kr))
}
