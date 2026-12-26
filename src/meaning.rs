//! Checking a typed English meaning, on the generous side: word forms, small
//! typos, longer wordings, every sense in the dictionary, and synonyms found
//! by looking at which words JMdict uses side by side.

use crate::dict::{self, Entry, Sense};
use crate::items::Item;
use crate::kana::levenshtein;
use crate::srs::{strip_brackets, Verdict};
use anyhow::Result;
use rusqlite::Connection;
use std::collections::HashSet;

/// Two words count as synonyms when this many dictionary senses list both,
/// and those are at least one in ten of all senses that list the answer.
const SIDE_BY_SIDE: usize = 2;
const ONE_IN: usize = 10;
/// Stems that share many dictionary entries but are different things.
const OTHER_THINGS: [(&str, &str); 1] = [("eat", "drink")];
const SMALL: [&str; 15] = [
    "to",
    "a",
    "an",
    "the",
    "be",
    "is",
    "of",
    "s",
    "one",
    "ones",
    "something",
    "someone",
    "sth",
    "sb",
    "very",
];
/// Extra words that change the meaning.
const CHANGES: [&str; 8] = [
    "not", "no", "non", "un", "without", "opposite", "anti", "former",
];

fn split(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(String::from)
        .collect()
}

/// The words that matter; all of them if only small words are left.
fn words(s: &str) -> Vec<String> {
    let all = split(s);
    let main: Vec<String> = all
        .iter()
        .filter(|w| !SMALL.contains(&w.as_str()))
        .cloned()
        .collect();
    if main.is_empty() {
        all
    } else {
        main
    }
}

/// "brightness", "taking", "studies" become "bright", "tak", "studi".
/// Only for comparing two words that went through the same steps.
fn stem(word: &str) -> String {
    let mut w = word.to_string();
    for ending in ["ness", "ing", "ed", "ly", "es", "s"] {
        let Some(rest) = w.strip_suffix(ending) else {
            continue;
        };
        let vowel = rest.contains(['a', 'e', 'i', 'o', 'u', 'y']);
        let part_of_word = ending == "s" && rest.ends_with(['s', 'u', 'i']);
        if rest.len() >= 3 && vowel && !part_of_word && word.len() > 4 {
            w = rest.to_string();
            let mut end = w.chars().rev();
            let (last, before) = (end.next(), end.next());
            if last == before && !matches!(last, Some('l' | 's' | 'e' | 'o')) {
                w.pop(); // running, run
            }
            break;
        }
    }
    if w.len() > 3 && w.ends_with('e') {
        w.pop();
    }
    if w.len() > 2 && w.ends_with('y') {
        w.pop();
        w.push('i');
    }
    w
}

fn stems(words: &[String]) -> Vec<String> {
    words.iter().map(|w| stem(w)).collect()
}

fn key(s: &str) -> String {
    stems(&words(s)).concat()
}

/// A gloss with and without its bracketed notes.
fn forms(gloss: &str) -> Vec<Vec<String>> {
    let mut out = vec![words(gloss)];
    let short = words(&strip_brackets(gloss));
    if !short.is_empty() && !out.contains(&short) {
        out.push(short);
    }
    out
}

/// Entries whose text contains `word`, for a closer look.
fn entries_with(conn: &Connection, word: &str) -> Result<Vec<Entry>> {
    let mut st = conn.prepare_cached("SELECT json FROM jm_entry WHERE json LIKE ?1 ESCAPE '\\'")?;
    let rows = st
        .query_map([format!("%{}%", dict::like_escape(word))], |r| {
            r.get::<_, String>(0)
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows
        .iter()
        .filter_map(|j| serde_json::from_str(j).ok())
        .collect())
}

/// Is this a real word, and so probably not a typo?
fn is_word(conn: &Connection, word: &str) -> Result<bool> {
    let entries = entries_with(conn, word)?;
    let glosses = entries.iter().flat_map(|e| &e.s).flat_map(|s| &s.gloss);
    Ok(glosses
        .into_iter()
        .any(|g| split(g).iter().any(|w| w == word)))
}

enum Match {
    Yes,
    /// Equal except for these typed words, each a letter or two off.
    Typo(Vec<String>),
    No,
}

fn compare(typed: &[String], gloss: &[String], component: bool) -> Match {
    let (a, g) = (stems(typed), stems(gloss));
    if a.concat() == g.concat() || typed.concat() == gloss.concat() {
        return Match::Yes;
    }
    let (a_set, g_set): (HashSet<_>, HashSet<_>) = (a.iter().collect(), g.iter().collect());
    let changes = |x: &HashSet<&String>, y: &HashSet<&String>| {
        x.difference(y).any(|w| CHANGES.contains(&w.as_str()))
    };
    if !changes(&a_set, &g_set) && !changes(&g_set, &a_set) {
        // "clear blue sky" for "blue sky"; for a component also "water drops".
        let enough = g_set.len() >= 2 || component;
        if enough && g_set.is_subset(&a_set) && a_set.len() <= g_set.len() + 2 {
            return Match::Yes;
        }
        // "flat things" for "counter for flat things".
        if a_set.len() >= 2 && a_set.is_subset(&g_set) && a_set.len() * 2 >= g_set.len() {
            return Match::Yes;
        }
    }
    if typed.len() != gloss.len() {
        return Match::No;
    }
    let mut typos = Vec::new();
    for ((t, w), (ts, ws)) in typed.iter().zip(gloss).zip(a.iter().zip(&g)) {
        if ts == ws {
            continue;
        }
        let allowed = match w.chars().count() {
            0..=3 => 0,
            4..=6 => 1,
            _ => 2,
        };
        if levenshtein(t, w) > allowed {
            return Match::No;
        }
        typos.push(t.clone());
    }
    Match::Typo(typos)
}

/// Not every list of glosses is a list of synonyms. 召し上がる is both "to eat"
/// and "to drink", and ね is "hey", "look" and "listen".
fn lists_synonyms(sense: &Sense) -> bool {
    let polite = |m: &String| matches!(m.as_str(), "hon" | "hum" | "pol" | "vulg");
    !sense.misc.iter().any(polite) && !sense.pos.iter().any(|p| p == "int")
}

/// Do several dictionary senses list the answer next to an accepted meaning?
fn is_synonym(conn: &Connection, typed: &[String], accepted: &[String]) -> Result<bool> {
    let Some(longest) = typed.iter().max_by_key(|w| w.len()) else {
        return Ok(false);
    };
    let answer = stems(typed).concat();
    let other = OTHER_THINGS
        .iter()
        .find_map(|(a, b)| match answer.as_str() {
            x if x == *a => Some(*b),
            x if x == *b => Some(*a),
            _ => None,
        });
    let accepted: HashSet<String> = accepted
        .iter()
        .flat_map(|m| [key(m), key(&strip_brackets(m))])
        .filter(|k| !k.is_empty())
        .collect();
    if other.is_some_and(|o| accepted.contains(o)) {
        return Ok(false);
    }
    let (mut seen, mut all) = (0, 0);
    for entry in entries_with(conn, longest)? {
        for sense in entry.s.iter().filter(|s| lists_synonyms(s)) {
            let keys: Vec<String> = sense
                .gloss
                .iter()
                .map(|g| key(&strip_brackets(g)))
                .collect();
            if keys.contains(&answer) {
                all += 1;
                seen += usize::from(keys.iter().any(|k| accepted.contains(k)));
            }
        }
    }
    Ok(seen >= SIDE_BY_SIDE && seen * ONE_IN >= all)
}

pub fn check(conn: &Connection, item: &Item, answer: &str) -> Result<Verdict> {
    let typed = words(answer);
    if typed.is_empty() {
        return Ok(Verdict::Wrong);
    }
    let mut accepted: Vec<Vec<String>> = item.meanings.iter().flat_map(|m| forms(m)).collect();
    // Every sense of the word counts, not only the ones on show. In the rare
    // ones a note matters: 出る is "to enter" only "(a competition)".
    let word = item.characters.trim_matches(['〜', '～']);
    if !word.is_empty() {
        if let Some(e) = dict::best_entry(conn, word, Some(&item.reading))? {
            accepted.extend(e.meanings(3).iter().flat_map(|m| forms(m)));
            accepted.extend(e.meanings(usize::MAX).iter().map(|m| words(m)));
        }
    }
    let component = item.kind == "component";
    let mut typos: Vec<Vec<String>> = Vec::new();
    for gloss in accepted {
        if gloss.is_empty() {
            continue;
        }
        match compare(&typed, &gloss, component) {
            Match::Yes => return Ok(Verdict::Correct),
            Match::Typo(t) => typos.push(t),
            Match::No => {}
        }
    }
    if is_synonym(conn, &typed, &item.meanings)? {
        return Ok(Verdict::Correct);
    }
    // "montain" is a slip. "night" for "light" is another word: ask again.
    for typo in &typos {
        let mut real = false;
        for w in typo {
            real = real || is_word(conn, w)?;
        }
        if !real {
            return Ok(Verdict::Correct);
        }
    }
    Ok(if typos.is_empty() {
        Verdict::Wrong
    } else {
        Verdict::Close
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn yes(typed: &str, gloss: &str) -> bool {
        matches!(compare(&words(typed), &words(gloss), false), Match::Yes)
    }

    #[test]
    fn wording_may_differ() {
        for (typed, gloss) in [
            ("brightness", "bright"),
            ("Running", "to run"),
            ("study", "studies"),
            ("clear blue sky", "blue sky"),
            ("flat things", "counter for flat things"),
            ("take off", "takeoff"),
        ] {
            assert!(yes(typed, gloss), "{typed} / {gloss}");
        }
        for (typed, gloss) in [
            ("teacher", "teach"),
            ("next week", "last week"),
            ("sky", "blue sky"),
            ("not very good", "good"),
            ("not blue sky", "blue sky"),
            ("new", "news"),
        ] {
            assert!(!yes(typed, gloss), "{typed} / {gloss}");
        }
    }
}
