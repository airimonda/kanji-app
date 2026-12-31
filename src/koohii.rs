//! Stories shared by the members of Kanji Koohii (https://kanji.koohii.com),
//! licensed CC BY-NC-SA. They are never part of this repository or of an app
//! build: the owner imports a file into their own database, and every story
//! is shown with its author.
//!
//! The file is the CSV with one kanji per line that ends in up to five
//! stories: `;1) [[author](link)] 9-8-2006(135): text`. The fields before
//! them come from a printed book and are never stored.

use anyhow::{bail, Context, Result};
use regex::Regex;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::LazyLock;

/// Which stories a device has; empty for none.
const VERSION: &str = "koohii_version";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Story {
    pub kanji: String,
    pub author: String,
    pub votes: i64,
    pub text: String,
}

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a fixed pattern")
}

static HEAD: LazyLock<Regex> =
    LazyLock::new(|| regex(r";\s*\d\) \[\[([^\]]+)\]\([^)]*\)\] \d{1,2}-\d{1,2}-\d{4}\((\d*)\):"));
static LINK: LazyLock<Regex> = LazyLock::new(|| regex(r"\[([^\]]*)\]\([^)]*\)"));
static FRAME: LazyLock<Regex> = LazyLock::new(|| regex(r"\(#\d+ ([^)]*)\)"));
static URL: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?i)</?em>|\(?<https?://[^>]*>\)?|\(?https?://\S+"));
static ITALIC: LazyLock<Regex> = LazyLock::new(|| regex(r"\b_|_\b|_"));
static ESCAPE: LazyLock<Regex> = LazyLock::new(|| regex(r"\\([^\w\s])"));
static PLURAL: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)(\w)\*\* (s|ed|ing|'s|th)\b"));
static BRACKET: LazyLock<Regex> = LazyLock::new(|| regex(r"\( ?([^()]*?) ?\)"));
static BEFORE_MARK: LazyLock<Regex> = LazyLock::new(|| regex(r"\s+([,.!?:;])(\s|$)"));

/// Plain text; only **bold** stays, which the app can show.
fn clean(raw: &str) -> String {
    let text = LINK.replace_all(raw, "$1");
    let text = FRAME.replace_all(&text, "($1)");
    let text = URL.replace_all(&text, "");
    let text = ITALIC.replace_all(&text, "");
    let text = ESCAPE.replace_all(&text, "$1");
    // The file has a comma for every semicolon, also in ;)
    let text = text.replace(",).", ";)").replace(",)", ";)");
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    // Words in bold were cut off from their endings and brackets.
    let text = PLURAL.replace_all(&text, "$1**$2");
    let text = BRACKET.replace_all(&text, "($1)");
    BEFORE_MARK.replace_all(&text, "$1$2").trim().to_string()
}

pub fn parse(file: &str) -> Vec<Story> {
    let mut out = Vec::new();
    let mut kanji = String::new();
    for line in file.trim_start_matches('\u{feff}').lines() {
        let first = line.split(';').next().unwrap_or("");
        let mut chars = first.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            if crate::kana::is_kanji(c) {
                kanji = c.to_string();
            }
        }
        if kanji.is_empty() {
            continue;
        }
        let heads: Vec<_> = HEAD.captures_iter(line).collect();
        for (i, head) in heads.iter().enumerate() {
            let from = head.get(0).map_or(0, |m| m.end());
            let to = heads
                .get(i + 1)
                .and_then(|h| h.get(0))
                .map_or(line.len(), |m| m.start());
            let text = clean(&line[from..to]);
            // Some were only a link.
            if text.chars().filter(|c| c.is_alphanumeric()).count() > 3 {
                out.push(Story {
                    kanji: kanji.clone(),
                    author: head[1].to_string(),
                    votes: head[2].parse().unwrap_or(0),
                    text,
                });
            }
        }
    }
    out
}

/// Replace all stories. An empty list removes them.
pub fn store(conn: &mut Connection, stories: &[Story], version: &str) -> Result<()> {
    let tx = conn.transaction()?;
    tx.execute("DELETE FROM koohii", [])?;
    for s in stories {
        tx.execute(
            "INSERT INTO koohii(kanji, author, votes, text) VALUES (?1, ?2, ?3, ?4)",
            params![s.kanji, s.author, s.votes, s.text],
        )?;
    }
    crate::db::set_meta(&tx, VERSION, version)?;
    tx.commit()?;
    Ok(())
}

/// Import the file. Returns the number of stories and of kanji with one.
pub fn import(conn: &mut Connection, file: &Path) -> Result<(usize, usize)> {
    let text =
        std::fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
    let stories = parse(&text);
    if stories.is_empty() {
        bail!("no Kanji Koohii stories in {}", file.display());
    }
    store(conn, &stories, &crate::db::now().to_string())?;
    let kanji: BTreeSet<&str> = stories.iter().map(|s| s.kanji.as_str()).collect();
    Ok((stories.len(), kanji.len()))
}

pub fn version(conn: &Connection) -> Result<String> {
    Ok(crate::db::get_meta(conn, VERSION)?.unwrap_or_default())
}

/// The most liked story of a kanji. More than one was too much to read.
pub fn best(conn: &Connection, kanji: &str) -> Result<Option<Story>> {
    Ok(select(conn, "WHERE kanji = ?1", [kanji])?
        .into_iter()
        .next())
}

pub fn all(conn: &Connection) -> Result<Vec<Story>> {
    select(conn, "", [])
}

fn select(conn: &Connection, filter: &str, args: impl rusqlite::Params) -> Result<Vec<Story>> {
    let mut st = conn.prepare_cached(&format!(
        "SELECT kanji, author, votes, text FROM koohii {filter}
         ORDER BY kanji, votes DESC, id"
    ))?;
    let rows = st.query_map(args, |r| {
        Ok(Story {
            kanji: r.get(0)?,
            author: r.get(1)?,
            votes: r.get(2)?,
            text: r.get(3)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_stories_and_leaves_the_book_out() {
        // Made-up stories in the shape of the file.
        let file = "休;rest;BOOK _text_ , here.;* BOOK note;\
            1) [[ann](http://kanji.koohii.com/profile/ann)] 9-8-2006(135): A _person_ , by ( **tree** ) s and **tree** s . ,).;\
            2) [[b_o](http://kanji.koohii.com/profile/b_o)] 2-3-2007(): See [king](../v4/255.html) (#255 王) \\- twice <http://x.y/a_b>\n\
            木;tree;BOOK;;\n";
        let s = parse(file);
        assert_eq!(s.len(), 2);
        assert_eq!((s[0].author.as_str(), s[0].votes), ("ann", 135));
        assert_eq!(s[0].text, "A person, by (**tree**) s and **tree**s. ;)");
        assert_eq!(s[1].author, "b_o");
        assert_eq!(s[1].text, "See king (王) - twice");
        assert!(s
            .iter()
            .all(|s| s.kanji == "休" && !s.text.contains("BOOK")));
    }
}
