//! Spaced repetition: stages, intervals, grading and answer checking.
//!
//! Stages use the same 0-9 numbering as a WaniKani export so imported items
//! keep their place:
//!   0 = waiting in lessons, 1-4 = apprentice, 5-6 = guru, 7 = master,
//!   8 = enlightened, 9 = burned (no more reviews).

use crate::kana::{levenshtein, norm_meaning, norm_reading};

pub const BURNED: i64 = 9;

/// Hours until the next review after reaching `stage`.
pub fn interval_hours(stage: i64) -> Option<i64> {
    match stage {
        1 => Some(4),
        2 => Some(8),
        3 => Some(24),
        4 => Some(48),
        5 => Some(24 * 7),
        6 => Some(24 * 14),
        7 => Some(24 * 30),
        8 => Some(24 * 120),
        _ => None,
    }
}

/// Review times are rounded down to the hour so reviews arrive in batches.
pub fn next_review(now: i64, stage: i64) -> Option<i64> {
    interval_hours(stage).map(|h| (now + h * 3600) / 3600 * 3600)
}

pub fn stage_name(stage: i64) -> &'static str {
    match stage {
        0 => "lesson",
        1..=4 => "apprentice",
        5 | 6 => "guru",
        7 => "master",
        8 => "enlightened",
        _ => "burned",
    }
}

/// New stage after a review. A clean answer moves up one stage. Each pair of
/// wrong answers moves down one stage, twice as far once past apprentice.
pub fn grade(stage: i64, meaning_wrong: i64, reading_wrong: i64) -> i64 {
    let wrong = meaning_wrong + reading_wrong;
    if wrong == 0 {
        return (stage + 1).min(BURNED);
    }
    let steps = (wrong + 1) / 2;
    let penalty = if stage >= 5 { 2 } else { 1 };
    (stage - steps * penalty).max(1)
}

#[derive(Debug, serde::Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Correct,
    Close,
    Wrong,
}

pub fn check_meaning(answer: &str, accepted: &[String]) -> Verdict {
    let a = norm_meaning(answer);
    if a.is_empty() {
        return Verdict::Wrong;
    }
    let mut close = false;
    // Dictionary glosses often carry notes, as in "to live on (e.g. a salary)".
    // Accept the gloss with or without the bracketed part.
    let forms = accepted
        .iter()
        .flat_map(|m| [norm_meaning(m), norm_meaning(&strip_brackets(m))])
        .filter(|m| !m.is_empty());
    for m in forms {
        if m == a {
            return Verdict::Correct;
        }
        let n = m.chars().count();
        let allowed = if n >= 8 {
            2
        } else if n >= 4 {
            1
        } else {
            0
        };
        if allowed > 0 && levenshtein(&a, &m) <= allowed {
            close = true;
        }
    }
    if close {
        Verdict::Close
    } else {
        Verdict::Wrong
    }
}

fn strip_brackets(s: &str) -> String {
    let mut depth = 0;
    s.chars()
        .filter(|c| match c {
            '(' => {
                depth += 1;
                false
            }
            ')' => {
                depth = (depth - 1).max(0);
                false
            }
            _ => depth == 0,
        })
        .collect()
}

pub fn check_reading(answer: &str, accepted: &[String]) -> Verdict {
    let a = norm_reading(answer);
    if a.is_empty() {
        return Verdict::Wrong;
    }
    if accepted.iter().any(|r| norm_reading(r) == a) {
        Verdict::Correct
    } else {
        Verdict::Wrong
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grading() {
        assert_eq!(grade(1, 0, 0), 2);
        assert_eq!(grade(8, 0, 0), 9);
        assert_eq!(grade(4, 1, 0), 3);
        assert_eq!(grade(6, 1, 0), 4);
        assert_eq!(grade(6, 2, 1), 2);
        assert_eq!(grade(2, 3, 3), 1);
    }
    #[test]
    fn next_review_rounds_down_to_the_hour() {
        assert_eq!(next_review(3600 * 10 + 1799, 1), Some(3600 * 14));
        assert_eq!(next_review(3600 * 10, 8), Some(3600 * (10 + 24 * 120)));
        assert_eq!(next_review(0, 9), None);
    }
    #[test]
    fn checking() {
        let m = vec!["to eat".to_string(), "food".to_string()];
        assert_eq!(check_meaning("Eat", &m), Verdict::Correct);
        let m = vec!["mountain".to_string()];
        assert_eq!(check_meaning("montain", &m), Verdict::Close);
        let m = vec!["to live on (e.g. a salary)".to_string()];
        assert_eq!(check_meaning("live on", &m), Verdict::Correct);
        assert_eq!(check_meaning("", &["(note)".to_string()]), Verdict::Wrong);
        assert_eq!(check_meaning("x", &["(note)".to_string()]), Verdict::Wrong);
        let r = vec!["タベル".to_string()];
        assert_eq!(check_reading("たべる", &r), Verdict::Correct);
    }
}
