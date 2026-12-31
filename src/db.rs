//! SQLite storage.

use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};
use std::path::{Path, PathBuf};

pub fn default_path() -> PathBuf {
    let base = dirs::data_dir().unwrap_or_else(|| PathBuf::from("."));
    base.join("kanji-app").join("kanji.db")
}

pub fn open(path: &Path) -> Result<Connection> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let conn = Connection::open(path)?;
    conn.execute_batch(
        r#"
        PRAGMA journal_mode = WAL;
        PRAGMA foreign_keys = ON;

        CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);

        -- JMdict (EDRDG). json = {k:[..], r:[{t,restr,nokanji}], s:[{pos,gloss,misc}]}
        CREATE TABLE IF NOT EXISTS jm_entry (
            seq  INTEGER PRIMARY KEY,
            prio INTEGER NOT NULL DEFAULT 0,
            json TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS jm_form (
            form TEXT NOT NULL,
            seq  INTEGER NOT NULL,
            kana INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS jm_form_idx ON jm_form(form);

        -- KANJIDIC2 (EDRDG). json = {on,kun,nanori,meanings}
        CREATE TABLE IF NOT EXISTS kanji_dict (
            literal TEXT PRIMARY KEY,
            grade   INTEGER,
            jlpt    INTEGER,
            freq    INTEGER,
            strokes INTEGER,
            json    TEXT NOT NULL
        );

        -- KRADFILE (EDRDG): kanji -> components, space separated
        CREATE TABLE IF NOT EXISTS krad (
            kanji      TEXT PRIMARY KEY,
            components TEXT NOT NULL
        );

        -- Your study items.
        CREATE TABLE IF NOT EXISTS item (
            id           INTEGER PRIMARY KEY,
            kind         TEXT NOT NULL CHECK (kind IN ('component','kanji','vocab')),
            characters   TEXT NOT NULL DEFAULT '',
            reading      TEXT NOT NULL DEFAULT '',
            meanings     TEXT NOT NULL DEFAULT '[]',
            readings     TEXT NOT NULL DEFAULT '[]',
            mnemonic     TEXT NOT NULL DEFAULT '',
            note         TEXT NOT NULL DEFAULT '',
            context      TEXT NOT NULL DEFAULT '',
            level        INTEGER,
            stage        INTEGER NOT NULL DEFAULT 0,
            available_at INTEGER,
            unlocked_at  INTEGER,
            started_at   INTEGER,
            passed_at    INTEGER,
            burned_at    INTEGER,
            meaning_correct   INTEGER NOT NULL DEFAULT 0,
            meaning_incorrect INTEGER NOT NULL DEFAULT 0,
            reading_correct   INTEGER NOT NULL DEFAULT 0,
            reading_incorrect INTEGER NOT NULL DEFAULT 0,
            wk_subject_id INTEGER UNIQUE,
            source       TEXT NOT NULL DEFAULT 'manual',
            created_at   INTEGER NOT NULL
        );
        CREATE UNIQUE INDEX IF NOT EXISTS item_key
            ON item(kind, characters, reading) WHERE characters <> '';
        CREATE INDEX IF NOT EXISTS item_due ON item(stage, available_at);

        CREATE TABLE IF NOT EXISTS review_log (
            id            INTEGER PRIMARY KEY,
            item_id       INTEGER NOT NULL REFERENCES item(id) ON DELETE CASCADE,
            at            INTEGER NOT NULL,
            meaning_wrong INTEGER NOT NULL,
            reading_wrong INTEGER NOT NULL,
            from_stage    INTEGER NOT NULL,
            to_stage      INTEGER NOT NULL,
            -- JSON snapshot of the item's progress before the review, for undo
            prev          TEXT NOT NULL DEFAULT '{}'
        );
        CREATE INDEX IF NOT EXISTS review_log_item ON review_log(item_id);

        -- Written by Claude (src/llm.rs). Kept apart from item.mnemonic and
        -- item.context, which are the user's own.
        CREATE TABLE IF NOT EXISTS study_text (
            kind       TEXT NOT NULL,
            characters TEXT NOT NULL,
            reading    TEXT NOT NULL,
            mnemonic   TEXT NOT NULL,
            sentence   TEXT NOT NULL, -- one per line, {漢字|かんじ} marks readings
            english    TEXT NOT NULL, -- one line per sentence
            PRIMARY KEY (kind, characters, reading)
        );
        -- Stories by members of Kanji Koohii (src/koohii.rs), CC BY-NC-SA.
        CREATE TABLE IF NOT EXISTS koohii (
            id     INTEGER PRIMARY KEY,
            kanji  TEXT NOT NULL,
            author TEXT NOT NULL,
            votes  INTEGER NOT NULL,
            text   TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS koohii_kanji ON koohii(kanji);
        -- Drawn scenes (src/scene.rs), each for one sentence of a mnemonic.
        CREATE TABLE IF NOT EXISTS scene (
            kanji TEXT PRIMARY KEY,
            looks TEXT NOT NULL,
            data  TEXT NOT NULL
        );
        -- One idiom from JMdict for a kanji, or '' if it has no good one (src/idiom.rs).
        CREATE TABLE IF NOT EXISTS idiom (
            kanji TEXT PRIMARY KEY,
            data  TEXT NOT NULL
        );
        -- Example sentences found easy enough for a JLPT level (`llm::level`).
        CREATE TABLE IF NOT EXISTS leveled (
            ja    TEXT PRIMARY KEY,
            level INTEGER NOT NULL
        );
        -- Speech made by Kokoro (src/voice.rs): AAC, by text in hiragana.
        CREATE TABLE IF NOT EXISTS clip (
            id    INTEGER PRIMARY KEY AUTOINCREMENT,
            say   TEXT NOT NULL UNIQUE,
            audio BLOB NOT NULL,
            voice TEXT NOT NULL DEFAULT ''
        );
        DROP TABLE IF EXISTS judged; -- a cache from an earlier version
        "#,
    )?;
    let voices: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM pragma_table_info('clip') WHERE name = 'voice')",
        [],
        |r| r.get(0),
    )?;
    if !voices {
        conn.execute_batch("ALTER TABLE clip ADD COLUMN voice TEXT NOT NULL DEFAULT ''")?;
    }
    // Claude's own stories, from a version that put them here.
    conn.execute("DELETE FROM koohii WHERE author = ''", [])?;
    crate::sync::prepare(&conn)?;
    Ok(conn)
}

pub fn get_meta(conn: &Connection, key: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
        .optional()?)
}

pub fn set_meta(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO meta(key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}
