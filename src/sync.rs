//! Keeping two devices the same without a server.
//!
//! Triggers note when a row last changed. A sync sends everything one way,
//! merges, and sends the result back. Merging is per item: progress and
//! edits are separate, and the newer one wins. Every finished review is kept.
//! Merging twice, or being cut off halfway, does no harm.

use anyhow::{ensure, Context, Result};
use rusqlite::types::Value as Sql;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

const VERSION: i64 = 1;

/// Never changes after an item is made.
const FIXED: &[&str] = &["kind", "reading", "wk_subject_id", "source", "created_at"];
const EDITS: &[&str] = &[
    "characters",
    "meanings",
    "readings",
    "mnemonic",
    "note",
    "context",
    "level",
];
const PROGRESS: &[&str] = &[
    "stage",
    "available_at",
    "unlocked_at",
    "started_at",
    "passed_at",
    "burned_at",
    "meaning_correct",
    "meaning_incorrect",
    "reading_correct",
    "reading_incorrect",
];
const LOG: &[&str] = &[
    "at",
    "meaning_wrong",
    "reading_wrong",
    "from_stage",
    "to_stage",
    "prev",
];
const TEXT: &[&str] = &[
    "kind",
    "characters",
    "reading",
    "mnemonic",
    "sentence",
    "english",
];
/// Other keys, such as the key for `--lan`, stay on their device.
const META: &str =
    "'lesson_batch','daily_lesson_limit','daily_review_limit','session_size','daily_goal',
    'wk_level','wk_exported_at','wk_level_progressions','open_levels','study_level'";

const NOW: &str = "CAST(unixepoch('subsec') * 1000 AS INTEGER)";
/// The same item gets the same name on every device.
const UID: &str = "CASE WHEN i.characters = '' THEN 'wk|' || coalesce(i.wk_subject_id, i.id)
    ELSE i.kind || '|' || i.characters || '|' || i.reading END";

/// Tables and triggers. Rows from before get the oldest possible time.
pub fn prepare(conn: &Connection) -> Result<()> {
    let (edits, progress) = (EDITS.join(","), PROGRESS.join(","));
    let on = "WHEN (SELECT applying FROM sync_state) = 0";
    // Not OR REPLACE: inside a trigger the outer statement's rule wins.
    let stamp = |key: &str| {
        format!(
            "DELETE FROM sync_key WHERE key = {key};
             INSERT INTO sync_key(key, at) VALUES ({key}, {NOW});"
        )
    };
    let text_key = "'text|' || NEW.kind || '|' || NEW.characters || '|' || NEW.reading";
    let meta_key = "'meta|' || NEW.key";
    conn.execute_batch(&format!(
        "BEGIN IMMEDIATE;
        CREATE TABLE IF NOT EXISTS sync_state (applying INTEGER NOT NULL);
        INSERT INTO sync_state SELECT 0 WHERE NOT EXISTS (SELECT 1 FROM sync_state);
        UPDATE sync_state SET applying = 0;
        CREATE TABLE IF NOT EXISTS sync_item (
            item_id INTEGER PRIMARY KEY REFERENCES item(id) ON DELETE CASCADE,
            uid     TEXT NOT NULL UNIQUE,
            edit_at INTEGER NOT NULL,
            prog_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS sync_key (key TEXT PRIMARY KEY, at INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS sync_gone (uid TEXT PRIMARY KEY, at INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS sync_peer (device TEXT PRIMARY KEY);

        CREATE TRIGGER IF NOT EXISTS sync_item_new AFTER INSERT ON item {on} BEGIN
            INSERT INTO sync_item(item_id, uid, edit_at, prog_at)
            SELECT i.id, CASE WHEN EXISTS (SELECT 1 FROM sync_item WHERE uid = {UID})
                THEN {UID} || '|' || hex(randomblob(4)) ELSE {UID} END, {NOW}, {NOW}
            FROM item i WHERE i.id = NEW.id;
        END;
        CREATE TRIGGER IF NOT EXISTS sync_item_edit AFTER UPDATE OF {edits} ON item {on} BEGIN
            UPDATE sync_item SET edit_at = {NOW} WHERE item_id = NEW.id;
        END;
        CREATE TRIGGER IF NOT EXISTS sync_item_prog AFTER UPDATE OF {progress} ON item {on} BEGIN
            UPDATE sync_item SET prog_at = {NOW} WHERE item_id = NEW.id;
        END;
        CREATE TRIGGER IF NOT EXISTS sync_item_gone BEFORE DELETE ON item {on} BEGIN
            DELETE FROM sync_gone WHERE uid = (SELECT uid FROM sync_item WHERE item_id = OLD.id);
            INSERT INTO sync_gone(uid, at)
            SELECT uid, {NOW} FROM sync_item WHERE item_id = OLD.id;
        END;
        CREATE TRIGGER IF NOT EXISTS sync_log_gone BEFORE DELETE ON review_log {on} BEGIN
            DELETE FROM sync_gone WHERE uid = (SELECT 'log|' || uid || '|' || OLD.at
                FROM sync_item WHERE item_id = OLD.item_id);
            INSERT INTO sync_gone(uid, at)
            SELECT 'log|' || uid || '|' || OLD.at, {NOW} FROM sync_item
            WHERE item_id = OLD.item_id;
        END;
        CREATE TRIGGER IF NOT EXISTS sync_text_new AFTER INSERT ON study_text {on} BEGIN
            {text}
        END;
        CREATE TRIGGER IF NOT EXISTS sync_text_edit AFTER UPDATE ON study_text {on} BEGIN
            {text}
        END;
        CREATE TRIGGER IF NOT EXISTS sync_meta_new AFTER INSERT ON meta {on} BEGIN
            {meta}
        END;
        CREATE TRIGGER IF NOT EXISTS sync_meta_edit AFTER UPDATE ON meta {on} BEGIN
            {meta}
        END;

        INSERT OR IGNORE INTO sync_item(item_id, uid, edit_at, prog_at)
            SELECT i.id, {UID}, 1, 1 FROM item i
            WHERE i.id NOT IN (SELECT item_id FROM sync_item);
        COMMIT;",
        text = stamp(text_key),
        meta = stamp(meta_key),
    ))?;
    Ok(())
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct State {
    /// By item name.
    items: BTreeMap<String, Row>,
    /// By "item name|time".
    logs: BTreeMap<String, LogRow>,
    texts: BTreeMap<String, Stamped>,
    meta: BTreeMap<String, Stamped>,
    gone: BTreeMap<String, i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Row {
    edit_at: i64,
    prog_at: i64,
    fixed: Vec<Value>,
    edits: Vec<Value>,
    progress: Vec<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct LogRow {
    item: String,
    row: Vec<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Stamped {
    at: i64,
    row: Vec<Value>,
}

fn from_sql(v: Sql) -> Value {
    match v {
        Sql::Integer(i) => json!(i),
        Sql::Real(f) => json!(f),
        Sql::Text(t) => json!(t),
        Sql::Null | Sql::Blob(_) => Value::Null,
    }
}

fn to_sql(v: &Value) -> Sql {
    match v {
        Value::String(s) => Sql::Text(s.clone()),
        Value::Number(n) => n.as_i64().map_or(Sql::Null, Sql::Integer),
        _ => Sql::Null,
    }
}

fn values(r: &rusqlite::Row, from: usize, n: usize) -> rusqlite::Result<Vec<Value>> {
    (from..from + n).map(|i| r.get(i).map(from_sql)).collect()
}

fn read(conn: &Connection) -> Result<State> {
    let mut state = State::default();
    let columns: Vec<String> = [FIXED, EDITS, PROGRESS]
        .concat()
        .iter()
        .map(|c| format!("i.{c}"))
        .collect();
    let mut st = conn.prepare(&format!(
        "SELECT s.uid, s.edit_at, s.prog_at, {} FROM item i JOIN sync_item s ON s.item_id = i.id",
        columns.join(",")
    ))?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        let row = Row {
            edit_at: r.get(1)?,
            prog_at: r.get(2)?,
            fixed: values(r, 3, FIXED.len())?,
            edits: values(r, 3 + FIXED.len(), EDITS.len())?,
            progress: values(r, 3 + FIXED.len() + EDITS.len(), PROGRESS.len())?,
        };
        state.items.insert(r.get(0)?, row);
    }
    let mut st = conn.prepare(&format!(
        "SELECT s.uid, {} FROM review_log l JOIN sync_item s USING(item_id)",
        LOG.join(",")
    ))?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        let (item, at): (String, i64) = (r.get(0)?, r.get(1)?);
        let row = values(r, 1, LOG.len())?;
        state
            .logs
            .insert(format!("{item}|{at}"), LogRow { item, row });
    }
    let mut stamped = |sql: String, n: usize, meta: bool| -> Result<()> {
        let mut st = conn.prepare(&sql)?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            let one = Stamped {
                at: r.get(1)?,
                row: values(r, 2, n)?,
            };
            let list = if meta {
                &mut state.meta
            } else {
                &mut state.texts
            };
            list.insert(r.get(0)?, one);
        }
        Ok(())
    };
    stamped(
        format!(
            "SELECT kind || '|' || characters || '|' || reading, coalesce((SELECT at FROM sync_key
                WHERE key = 'text|' || kind || '|' || characters || '|' || reading), 1), {}
             FROM study_text",
            TEXT.join(",")
        ),
        TEXT.len(),
        false,
    )?;
    stamped(
        format!(
            "SELECT m.key, coalesce((SELECT at FROM sync_key WHERE key = 'meta|' || m.key), 1),
                m.value FROM meta m WHERE m.key IN ({META})"
        ),
        1,
        true,
    )?;
    let mut st = conn.prepare("SELECT uid, at FROM sync_gone")?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        state.gone.insert(r.get(0)?, r.get(1)?);
    }
    Ok(state)
}

/// Newer wins; for the same moment both devices must pick the same one.
fn newer(theirs: (i64, &[Value]), ours: (i64, &[Value])) -> bool {
    let text = |v: &[Value]| serde_json::to_string(v).unwrap_or_default();
    theirs.0 > ours.0 || (theirs.0 == ours.0 && text(theirs.1) > text(ours.1))
}

fn assign(columns: &[&str], first: usize) -> String {
    let list: Vec<String> = columns
        .iter()
        .enumerate()
        .map(|(i, c)| format!("{c} = ?{}", i + first))
        .collect();
    list.join(",")
}

fn holes(n: usize) -> String {
    vec!["?"; n].join(",")
}

/// Everything for one row: its id or stamps first, then its values.
fn args(first: &[Sql], rest: &[&[Value]]) -> Vec<Sql> {
    let mut out = first.to_vec();
    out.extend(rest.iter().flat_map(|r| r.iter()).map(to_sql));
    out
}

struct Merge<'a> {
    conn: &'a Connection,
    /// The first time two devices meet, both may have studied: keep the
    /// higher stage, so a fresh phone can't undo years of reviews.
    first: bool,
}

impl Merge<'_> {
    fn items(&self, theirs: &BTreeMap<String, Row>, gone: &BTreeMap<String, i64>) -> Result<()> {
        for (uid, t) in theirs {
            ensure!(
                t.fixed.len() == FIXED.len()
                    && t.edits.len() == EDITS.len()
                    && t.progress.len() == PROGRESS.len(),
                "the other device sent an unknown kind of item"
            );
            if gone
                .get(uid)
                .is_some_and(|at| *at >= t.edit_at.max(t.prog_at))
            {
                continue;
            }
            match self.find(uid, t)? {
                None => self.add(uid, t)?,
                Some((id, ours)) => self.update(id, t, &ours)?,
            }
        }
        Ok(())
    }

    /// By name, or else the item with the same characters.
    fn find(&self, uid: &str, t: &Row) -> Result<Option<(i64, Row)>> {
        let columns = [EDITS, PROGRESS].concat().join(",");
        let get = |filter: &str, args: Vec<Sql>| -> Result<Option<(i64, String, Row)>> {
            let sql = format!(
                "SELECT id, uid, edit_at, prog_at, {columns} FROM item
                 JOIN sync_item ON item_id = id WHERE {filter}"
            );
            let mut st = self.conn.prepare_cached(&sql)?;
            Ok(st
                .query_row(params_from_iter(args), |r| {
                    let row = Row {
                        edit_at: r.get(2)?,
                        prog_at: r.get(3)?,
                        fixed: Vec::new(),
                        edits: values(r, 4, EDITS.len())?,
                        progress: values(r, 4 + EDITS.len(), PROGRESS.len())?,
                    };
                    Ok((r.get(0)?, r.get(1)?, row))
                })
                .optional()?)
        };
        if let Some((id, _, row)) = get("uid = ?1", vec![Sql::Text(uid.into())])? {
            return Ok(Some((id, row)));
        }
        let same = "kind = ?1 AND characters = ?2 AND reading = ?3 AND characters <> ''";
        let natural = [&t.fixed[0], &t.edits[0], &t.fixed[1]].map(to_sql).to_vec();
        let Some((id, ours, row)) = get(same, natural)? else {
            return Ok(None);
        };
        // One item, two names: both devices settle on the first in order.
        if uid < ours.as_str() {
            self.conn.execute(
                "UPDATE sync_item SET uid = ?2 WHERE item_id = ?1",
                params![id, uid],
            )?;
        }
        Ok(Some((id, row)))
    }

    fn add(&self, uid: &str, t: &Row) -> Result<()> {
        let columns = [FIXED, EDITS, PROGRESS].concat();
        self.conn.execute(
            &format!(
                "INSERT INTO item({}) VALUES ({})",
                columns.join(","),
                holes(columns.len())
            ),
            params_from_iter(args(&[], &[&t.fixed, &t.edits, &t.progress])),
        )?;
        self.conn.execute(
            "INSERT INTO sync_item(item_id, uid, edit_at, prog_at) VALUES (?1, ?2, ?3, ?4)",
            params![self.conn.last_insert_rowid(), uid, t.edit_at, t.prog_at],
        )?;
        Ok(())
    }

    fn update(&self, id: i64, t: &Row, ours: &Row) -> Result<()> {
        if newer((t.edit_at, &t.edits), (ours.edit_at, &ours.edits)) {
            let taken: bool = self.conn.query_row(
                "SELECT EXISTS (SELECT 1 FROM item o JOIN item i ON i.id = ?1
                    WHERE o.id <> i.id AND o.kind = i.kind AND o.reading = i.reading
                      AND o.characters = ?2 AND o.characters <> '')",
                params_from_iter([Sql::Integer(id), to_sql(&t.edits[0])]),
                |r| r.get(0),
            )?;
            if !taken {
                self.conn.execute(
                    &format!("UPDATE item SET {} WHERE id = ?1", assign(EDITS, 2)),
                    params_from_iter(args(&[Sql::Integer(id)], &[&t.edits])),
                )?;
                self.stamp(id, "edit_at", t.edit_at)?;
            }
        }
        let stage = |r: &Row| r.progress[0].as_i64().unwrap_or(0);
        let theirs = if self.first && stage(t) != stage(ours) {
            stage(t) > stage(ours)
        } else {
            newer((t.prog_at, &t.progress), (ours.prog_at, &ours.progress))
        };
        if theirs {
            self.conn.execute(
                &format!("UPDATE item SET {} WHERE id = ?1", assign(PROGRESS, 2)),
                params_from_iter(args(&[Sql::Integer(id)], &[&t.progress])),
            )?;
            self.stamp(id, "prog_at", t.prog_at.max(ours.prog_at))?;
        }
        if self.first && t.prog_at != ours.prog_at && stage(t) != stage(ours) {
            // Make the choice stick on the other device too.
            self.stamp(id, "prog_at", t.prog_at.max(ours.prog_at) + 1)?;
        }
        Ok(())
    }

    fn stamp(&self, id: i64, column: &str, at: i64) -> Result<()> {
        self.conn.execute(
            &format!("UPDATE sync_item SET {column} = ?2 WHERE item_id = ?1"),
            params![id, at],
        )?;
        Ok(())
    }

    fn logs(&self, theirs: &BTreeMap<String, LogRow>, gone: &BTreeMap<String, i64>) -> Result<()> {
        let sql = format!(
            "INSERT INTO review_log(item_id, {}) SELECT item_id, {} FROM sync_item s
             WHERE uid = ?1 AND NOT EXISTS
                (SELECT 1 FROM review_log l WHERE l.item_id = s.item_id AND l.at = ?2)",
            LOG.join(","),
            (2..LOG.len() + 2)
                .map(|i| format!("?{i}"))
                .collect::<Vec<_>>()
                .join(",")
        );
        let mut st = self.conn.prepare(&sql)?;
        for (uid, log) in theirs {
            ensure!(
                log.row.len() == LOG.len(),
                "the other device sent an unknown review"
            );
            if !gone.contains_key(&format!("log|{uid}")) {
                st.execute(params_from_iter(args(
                    &[Sql::Text(log.item.clone())],
                    &[&log.row],
                )))?;
            }
        }
        Ok(())
    }

    fn texts(
        &self,
        theirs: &BTreeMap<String, Stamped>,
        ours: &BTreeMap<String, Stamped>,
    ) -> Result<()> {
        for (key, t) in theirs {
            ensure!(
                t.row.len() == TEXT.len(),
                "the other device sent an unknown text"
            );
            if ours
                .get(key)
                .is_some_and(|o| !newer((t.at, &t.row), (o.at, &o.row)))
            {
                continue;
            }
            self.conn.execute(
                &format!(
                    "INSERT OR REPLACE INTO study_text({}) VALUES ({})",
                    TEXT.join(","),
                    holes(TEXT.len())
                ),
                params_from_iter(args(&[], &[&t.row])),
            )?;
            self.stamp_key("text", key, t.at)?;
        }
        Ok(())
    }

    fn meta(
        &self,
        theirs: &BTreeMap<String, Stamped>,
        ours: &BTreeMap<String, Stamped>,
    ) -> Result<()> {
        for (key, t) in theirs {
            let Some(mut value) = t.row.first().and_then(|v| v.as_str()).map(String::from) else {
                continue;
            };
            if !META.contains(&format!("'{key}'")) {
                continue;
            }
            let mut at = t.at;
            if let Some(o) = ours.get(key) {
                if o.row == t.row {
                    at = at.max(o.at);
                } else if key == "open_levels" {
                    // A level opened on either device is open.
                    let list = |r: &[Value]| -> Vec<i64> {
                        let text = r.first().and_then(|v| v.as_str()).unwrap_or("[]");
                        serde_json::from_str(text).unwrap_or_default()
                    };
                    let mut all = [list(&t.row), list(&o.row)].concat();
                    all.sort_unstable();
                    all.dedup();
                    let grown = all.len() > list(&t.row).len();
                    value = serde_json::to_string(&all)?;
                    at = at.max(o.at) + i64::from(grown);
                } else if !newer((t.at, &t.row), (o.at, &o.row)) {
                    continue;
                }
            }
            crate::db::set_meta(self.conn, key, &value)?;
            self.stamp_key("meta", key, at)?;
        }
        Ok(())
    }

    fn stamp_key(&self, table: &str, key: &str, at: i64) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO sync_key(key, at) VALUES (?1, ?2)",
            params![format!("{table}|{key}"), at],
        )?;
        Ok(())
    }

    fn gone(&self, theirs: &BTreeMap<String, i64>) -> Result<()> {
        for (uid, at) in theirs {
            self.conn.execute(
                "INSERT INTO sync_gone(uid, at) VALUES (?1, ?2)
                 ON CONFLICT(uid) DO UPDATE SET at = max(at, excluded.at)",
                params![uid, at],
            )?;
        }
        // Changed after it was deleted elsewhere: it stays.
        self.conn.execute_batch(
            "DELETE FROM item WHERE id IN (SELECT s.item_id FROM sync_item s
                JOIN sync_gone g USING(uid) WHERE g.at >= max(s.edit_at, s.prog_at));
             DELETE FROM review_log WHERE id IN (SELECT l.id FROM review_log l
                JOIN sync_item s USING(item_id)
                JOIN sync_gone g ON g.uid = 'log|' || s.uid || '|' || l.at);",
        )?;
        Ok(())
    }
}

/// Take in the other device's data. Returns whether anything changed here.
fn merge(conn: &mut Connection, theirs: &State, first: bool) -> Result<bool> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let ours = read(&tx)?;
    let before = digest(&ours)?;
    tx.execute("UPDATE sync_state SET applying = 1", [])?;
    let m = Merge { conn: &tx, first };
    m.gone(&theirs.gone)?;
    let mut gone = ours.gone.clone();
    for (uid, at) in &theirs.gone {
        let seen = gone.entry(uid.clone()).or_insert(*at);
        *seen = (*seen).max(*at);
    }
    m.items(&theirs.items, &gone)?;
    m.logs(&theirs.logs, &gone)?;
    m.texts(&theirs.texts, &ours.texts)?;
    m.meta(&theirs.meta, &ours.meta)?;
    tx.execute("UPDATE sync_state SET applying = 0", [])?;
    let changed = digest(&read(&tx)?)? != before;
    tx.commit()?;
    Ok(changed)
}

/// A short fingerprint, to see that two devices are already the same.
fn digest(state: &State) -> Result<String> {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in serde_json::to_vec(state)? {
        hash = (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    Ok(format!("{hash:016x}"))
}

fn device(conn: &Connection) -> Result<String> {
    if let Some(id) = crate::db::get_meta(conn, "device_id")? {
        return Ok(id);
    }
    let id: String = conn.query_row("SELECT lower(hex(randomblob(8)))", [], |r| r.get(0))?;
    crate::db::set_meta(conn, "device_id", &id)?;
    Ok(id)
}

// The talk: hello, "same" or "send"; if different, state both ways.

/// The first message, from the device that starts.
pub fn hello(conn: &Connection) -> Result<String> {
    let digest = digest(&read(conn)?)?;
    Ok(json!({ "v": VERSION, "device": device(conn)?, "digest": digest }).to_string())
}

/// The second message, when the devices differ.
pub fn state(conn: &Connection) -> Result<String> {
    Ok(json!({ "v": VERSION, "device": device(conn)?, "state": read(conn)? }).to_string())
}

fn open(message: &str) -> Result<Map<String, Value>> {
    let v: Value = serde_json::from_str(message).context("unreadable message")?;
    if let Some(e) = v["error"].as_str() {
        anyhow::bail!("{e}");
    }
    ensure!(
        v["v"] == VERSION,
        "the two apps have different versions; update both"
    );
    v.as_object().cloned().context("unreadable message")
}

/// Answer either message. Also returns whether anything changed here.
pub fn answer(conn: &mut Connection, message: &str) -> Result<(String, bool)> {
    let mut m = open(message)?;
    let peer = m["device"].as_str().context("no device name")?.to_string();
    if let Some(from) = m.get("clips_after").and_then(|v| v.as_i64()) {
        let (clips, last) = crate::voice::export(conn, from)?;
        let mut reply =
            json!({ "v": VERSION, "device": device(conn)?, "clips": clips, "last": last });
        // Kanji Koohii stories go the same way as clips, only when they differ.
        let version = crate::koohii::version(conn)?;
        if m.get("koohii").is_some_and(|v| *v != version) {
            reply["koohii"] = json!(crate::koohii::all(conn)?);
            reply["koohii_version"] = json!(version);
        }
        let version = crate::scene::version(conn)?;
        if m.get("scenes").is_some_and(|v| *v != version) {
            reply["scenes"] = json!(crate::scene::all(conn)?);
            reply["scene_version"] = json!(version);
        }
        let version = crate::idiom::version(conn)?;
        if m.get("idioms").is_some_and(|v| *v != version) {
            reply["idioms"] = json!(crate::idiom::all(conn)?);
            reply["idiom_version"] = json!(version);
        }
        return Ok((reply.to_string(), false));
    }
    let Some(theirs) = m.remove("state") else {
        let same = m["digest"] == json!(digest(&read(conn)?)?);
        return Ok((json!({ "v": VERSION, "same": same }).to_string(), false));
    };
    let theirs: State = serde_json::from_value(theirs)?;
    let known: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sync_peer WHERE device = ?1)",
        [&peer],
        |r| r.get(0),
    )?;
    let changed = merge(conn, &theirs, !known)?;
    let reply = state(conn)?;
    conn.execute(
        "INSERT OR IGNORE INTO sync_peer(device) VALUES (?1)",
        [peer],
    )?;
    Ok((reply, changed))
}

/// Ask for speech clips made since the last time, and for other stories and
/// scenes than the ones here.
pub fn clips(conn: &Connection) -> Result<String> {
    let from = crate::db::get_meta(conn, "clips_after")?;
    let from: i64 = from.and_then(|v| v.parse().ok()).unwrap_or(0);
    let stories = crate::koohii::version(conn)?;
    Ok(
        json!({ "v": VERSION, "device": device(conn)?, "clips_after": from, "koohii": stories,
                "scenes": crate::scene::version(conn)?, "idioms": crate::idiom::version(conn)? })
        .to_string(),
    )
}

/// Read a reply: None if there is more to ask for, else whether anything
/// changed here.
pub fn finish(conn: &mut Connection, reply: &str) -> Result<Option<bool>> {
    let mut m = open(reply)?;
    if let Some(clips) = m.remove("clips") {
        let clips: Vec<(String, String)> = serde_json::from_value(clips)?;
        crate::voice::import(conn, &clips)?;
        if let Some(last) = m["last"].as_i64() {
            crate::db::set_meta(conn, "clips_after", &last.to_string())?;
        }
        let stories = m.remove("koohii");
        if let Some(stories) = &stories {
            let version = m["koohii_version"].as_str().context("no story version")?;
            crate::koohii::store(conn, &Vec::deserialize(stories)?, version)?;
        }
        let scenes = m.remove("scenes");
        if let Some(scenes) = &scenes {
            let version = m["scene_version"].as_str().context("no scene version")?;
            crate::scene::store(conn, &Vec::deserialize(scenes)?, version)?;
        }
        let idioms = m.remove("idioms");
        if let Some(idioms) = &idioms {
            let version = m["idiom_version"].as_str().context("no idiom version")?;
            crate::idiom::store(conn, &Vec::deserialize(idioms)?, version)?;
        }
        return Ok(clips
            .is_empty()
            .then_some(stories.is_some() || scenes.is_some() || idioms.is_some()));
    }
    match m.remove("state") {
        Some(theirs) => {
            let changed = merge(conn, &serde_json::from_value(theirs)?, false)?;
            Ok(Some(changed))
        }
        None => Ok((m["same"] == true).then_some(false)),
    }
}
