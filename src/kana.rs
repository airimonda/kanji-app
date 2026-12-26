//! Small helpers for Japanese text.

pub fn is_kanji(c: char) -> bool {
    matches!(c as u32,
        0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0xF900..=0xFAFF | 0x20000..=0x2FA1F)
        || c == '々'
        || c == '〆'
        || c == 'ヶ'
}

pub fn is_hiragana(c: char) -> bool {
    ('\u{3041}'..='\u{309F}').contains(&c)
}

pub fn is_katakana(c: char) -> bool {
    ('\u{30A0}'..='\u{30FF}').contains(&c) || ('\u{31F0}'..='\u{31FF}').contains(&c)
}

pub fn is_kana(c: char) -> bool {
    is_hiragana(c) || is_katakana(c)
}

pub fn is_japanese(c: char) -> bool {
    is_kanji(c) || is_kana(c)
}

pub fn has_kanji(s: &str) -> bool {
    s.chars().any(is_kanji)
}

/// True for words written only in kana (ー counts as kana).
pub fn is_all_kana(s: &str) -> bool {
    !s.is_empty() && s.chars().all(is_kana)
}

/// Katakana to hiragana (leaves ー and everything else alone).
pub fn to_hiragana(s: &str) -> String {
    s.chars()
        .map(|c| {
            let u = c as u32;
            if (0x30A1..=0x30F6).contains(&u) {
                char::from_u32(u - 0x60).unwrap_or(c)
            } else {
                c
            }
        })
        .collect()
}

/// Normalise a reading answer or dictionary reading for comparison.
pub fn norm_reading(s: &str) -> String {
    to_hiragana(s.trim())
        .chars()
        .filter(|c| !matches!(c, '.' | '-' | ' ' | '・' | '　'))
        .collect()
}

/// Normalise an English meaning for comparison.
pub fn norm_meaning(s: &str) -> String {
    let lower = s.to_lowercase();
    let cleaned: String = lower
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    let words: Vec<&str> = cleaned
        .split_whitespace()
        .filter(|w| !matches!(*w, "to" | "a" | "an" | "the"))
        .collect();
    words.join(" ")
}

pub fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// One piece of a word with optional furigana.
#[derive(Debug, Clone, serde::Serialize, PartialEq)]
pub struct RubyPart {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ruby: Option<String>,
}

/// Split `word` (kanji + kana) against its kana `reading` so each kanji run
/// gets its own furigana. Returns None if the reading doesn't fit the word.
pub fn align_ruby(word: &str, reading: &str) -> Option<Vec<RubyPart>> {
    // runs of (is_kanji, text)
    let mut runs: Vec<(bool, String)> = Vec::new();
    for c in word.chars() {
        let k = is_kanji(c);
        match runs.last_mut() {
            Some((lk, t)) if *lk == k => t.push(c),
            _ => runs.push((k, c.to_string())),
        }
    }
    let reading: Vec<char> = to_hiragana(reading).chars().collect();
    let mut out = Vec::new();
    if fit(&runs, 0, &reading, 0, &mut out) {
        Some(out)
    } else {
        None
    }
}

fn fit(
    runs: &[(bool, String)],
    ri: usize,
    r: &[char],
    pos: usize,
    out: &mut Vec<RubyPart>,
) -> bool {
    if ri == runs.len() {
        return pos == r.len();
    }
    let (is_k, text) = &runs[ri];
    if !is_k {
        let t: Vec<char> = to_hiragana(text).chars().collect();
        if r.len() >= pos + t.len() && r[pos..pos + t.len()] == t[..] {
            out.push(RubyPart {
                text: text.clone(),
                ruby: None,
            });
            if fit(runs, ri + 1, r, pos + t.len(), out) {
                return true;
            }
            out.pop();
        }
        return false;
    }
    let max = r.len().saturating_sub(pos);
    for len in 1..=max {
        let ruby: String = r[pos..pos + len].iter().collect();
        out.push(RubyPart {
            text: text.clone(),
            ruby: Some(ruby),
        });
        if fit(runs, ri + 1, r, pos + len, out) {
            return true;
        }
        out.pop();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ruby() {
        let r = align_ruby("食べる", "たべる").unwrap();
        assert_eq!(r[0].ruby.as_deref(), Some("た"));
        assert_eq!(r[1].text, "べる");
        let r = align_ruby("お茶", "おちゃ").unwrap();
        assert_eq!(r[1].ruby.as_deref(), Some("ちゃ"));
        let r = align_ruby("日本語", "にほんご").unwrap();
        assert_eq!(r.len(), 1);
        assert!(align_ruby("食べる", "のむ").is_none());
    }
    #[test]
    fn norms() {
        assert_eq!(norm_reading("タベル"), "たべる");
        assert_eq!(norm_meaning("To Eat!"), "eat");
        assert_eq!(levenshtein("kitten", "sitting"), 3);
    }
}
