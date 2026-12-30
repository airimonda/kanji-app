//! Spaced repetition: stages, intervals, grading and answer checking.
//!
//! Stages use the same 0-9 numbering as a WaniKani export so imported items
//! keep their place:
//!   0 = waiting in lessons, 1-4 = apprentice, 5-6 = guru, 7 = master,
//!   8 = enlightened, 9 = burned (no more reviews).

use crate::kana::norm_reading;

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

/// Like `grade`, for a review done `late` seconds after it was due. From guru
/// up, a clean answer also skips every wait that has already gone by:
/// remembering a word after three months proves more than its next two-week
/// wait would. A skip never burns an item.
pub fn grade_late(stage: i64, meaning_wrong: i64, reading_wrong: i64, late: i64) -> i64 {
    let mut to = grade(stage, meaning_wrong, reading_wrong);
    if stage >= 5 && to > stage {
        let waited = interval_hours(stage).unwrap_or(0) * 3600 + late;
        while to < BURNED - 1 && interval_hours(to).is_some_and(|h| waited >= h * 3600) {
            to += 1;
        }
    }
    to
}

#[derive(Debug, serde::Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Correct,
    Close,
    Wrong,
}

/// "to live on (e.g. a salary)" without the note.
pub fn strip_brackets(s: &str) -> String {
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
    fn late_reviews_skip_waits_already_served() {
        let day = 86400;
        assert_eq!(grade_late(5, 0, 0, 0), 6);
        assert_eq!(grade_late(5, 0, 0, 7 * day), 7); // waited 14 days
        assert_eq!(grade_late(5, 0, 0, 80 * day), 8);
        assert_eq!(grade_late(7, 0, 0, 400 * day), 8); // never skips to burned
        assert_eq!(grade_late(8, 0, 0, 0), 9);
        assert_eq!(grade_late(3, 0, 0, 80 * day), 4); // apprentice climbs as usual
        assert_eq!(grade_late(6, 1, 0, 80 * day), 4);
    }
    #[test]
    fn next_review_rounds_down_to_the_hour() {
        assert_eq!(next_review(3600 * 10 + 1799, 1), Some(3600 * 14));
        assert_eq!(next_review(3600 * 10, 8), Some(3600 * (10 + 24 * 120)));
        assert_eq!(next_review(0, 9), None);
    }
    #[test]
    fn checking() {
        let r = vec!["タベル".to_string()];
        assert_eq!(check_reading("たべる", &r), Verdict::Correct);
    }
}
