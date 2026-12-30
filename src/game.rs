//! Points, streaks, badges and the activity calendar. Everything is worked
//! out from the review log and items, so undo and imports always stay in step.

use crate::course::{Course, Progress};
use crate::items;
use anyhow::Result;
use chrono::{Datelike, Local, TimeZone};
use rusqlite::Connection;
use serde::Serialize;
use std::collections::BTreeMap;

pub const XP_CLEAN: i64 = 10;
pub const XP_MISSED: i64 = 5;
pub const XP_LESSON: i64 = 5;

#[derive(Default, Clone, Copy)]
struct Day {
    reviews: i64,
    lessons: i64,
    xp: i64,
}

#[derive(Serialize)]
pub struct Badge {
    icon: &'static str,
    name: &'static str,
    about: String,
    have: i64,
    goal: i64,
}

#[derive(Serialize)]
pub struct Game {
    pub xp_total: i64,
    pub xp_today: i64,
    pub streak: i64,
    pub best_streak: i64,
    pub reviews: i64,
    /// Reviews and lessons per day, oldest first, ending today.
    pub days: Vec<i64>,
    /// Weekday of the first entry in `days`, Monday = 0.
    pub first_weekday: u32,
}

/// Days since the common era, in local time.
fn day_of(t: i64) -> i32 {
    Local
        .timestamp_opt(t, 0)
        .single()
        .map_or(0, |d| d.date_naive().num_days_from_ce())
}

fn days(conn: &Connection) -> Result<BTreeMap<i32, Day>> {
    let mut out: BTreeMap<i32, Day> = BTreeMap::new();
    let mut st = conn.prepare("SELECT at, meaning_wrong + reading_wrong FROM review_log")?;
    for row in st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))? {
        let (at, wrong) = row?;
        let d = out.entry(day_of(at)).or_default();
        d.reviews += 1;
        d.xp += if wrong == 0 { XP_CLEAN } else { XP_MISSED };
    }
    let mut st = conn.prepare("SELECT started_at FROM item WHERE started_at IS NOT NULL")?;
    for t in st.query_map([], |r| r.get::<_, i64>(0))? {
        let d = out.entry(day_of(t?)).or_default();
        d.lessons += 1;
        d.xp += XP_LESSON;
    }
    Ok(out)
}

/// Active days in a row, (current, best). One missed day is forgiven; two in
/// a row end the streak. Today only counts once something is done.
fn streaks(active: impl Iterator<Item = i32>, today: i32) -> (i64, i64) {
    let (mut run, mut best, mut last) = (0, 0, i32::MIN / 2);
    for d in active.filter(|d| *d <= today) {
        run = if d - last <= 2 { run + 1 } else { 1 };
        best = best.max(run);
        last = d;
    }
    (if today - last <= 2 { run } else { 0 }, best)
}

pub fn load(conn: &Connection, now: i64) -> Result<Game> {
    const SHOWN: i32 = 84;
    let days = days(conn)?;
    let today = day_of(now);
    let (streak, best_streak) = streaks(days.keys().copied(), today);
    let first = today - SHOWN + 1;
    let first_weekday = chrono::NaiveDate::from_num_days_from_ce_opt(first)
        .map_or(0, |d| d.weekday().num_days_from_monday());
    Ok(Game {
        xp_total: days.values().map(|d| d.xp).sum(),
        xp_today: days.get(&today).map_or(0, |d| d.xp),
        streak,
        best_streak,
        reviews: days.values().map(|d| d.reviews).sum(),
        days: (first..=today)
            .map(|d| days.get(&d).map_or(0, |d| d.reviews + d.lessons))
            .collect(),
        first_weekday,
    })
}

pub fn badges(
    conn: &Connection,
    course: &Course,
    progress: &Progress,
    game: &Game,
) -> Result<Vec<Badge>> {
    let count =
        |cond: &str| items::count(conn, &format!("SELECT count(*) FROM item WHERE {cond}"), []);
    let burned = count("stage = 9")?;
    let words = count("kind = 'vocab' AND stage >= 5")?;
    let kanji = count("kind = 'kanji' AND stage >= 5")?;
    let notes = count("mnemonic <> ''")?;
    let levels = (0..course.levels.len())
        .filter(|i| progress.status(course, *i).passed)
        .count() as i64;
    let b = |icon, name, about: &str, have: i64, goal: i64| Badge {
        icon,
        name,
        about: about.to_string(),
        have: have.min(goal),
        goal,
    };
    Ok(vec![
        b("歩", "First step", "Finish a review here", game.reviews, 1),
        b(
            "百",
            "Hundred",
            "Finish 100 reviews here",
            game.reviews,
            100,
        ),
        b(
            "千",
            "Thousand",
            "Finish 1,000 reviews here",
            game.reviews,
            1000,
        ),
        b("温", "Warm", "3-day streak", game.best_streak, 3),
        b("熱", "On fire", "7-day streak", game.best_streak, 7),
        b("陽", "Unstoppable", "30-day streak", game.best_streak, 30),
        b(
            "語",
            "Word finder",
            "100 words glowing or brighter",
            words,
            100,
        ),
        b(
            "本",
            "Word hoarder",
            "1,000 words glowing or brighter",
            words,
            1000,
        ),
        b("読", "Reader", "250 kanji glowing or brighter", kanji, 250),
        b(
            "学",
            "Scholar",
            "1,000 kanji glowing or brighter",
            kanji,
            1000,
        ),
        b("星", "Stargazer", "Complete 4 constellations", levels, 4),
        b("空", "Astronomer", "Complete 34 constellations", levels, 34),
        b("金", "Gold dust", "Turn 100 stars gold", burned, 100),
        b("宝", "Treasure", "Turn 1,000 stars gold", burned, 1000),
        b("話", "Storyteller", "Write 25 mnemonics", notes, 25),
    ])
}

#[cfg(test)]
mod tests {
    use super::streaks;
    #[test]
    fn a_single_missed_day_is_forgiven() {
        assert_eq!(streaks([].into_iter(), 10), (0, 0));
        assert_eq!(streaks([8, 9, 10].into_iter(), 10), (3, 3));
        assert_eq!(streaks([8, 9].into_iter(), 10), (2, 2)); // nothing done yet today
        assert_eq!(streaks([6, 8, 10].into_iter(), 10), (3, 3));
        assert_eq!(streaks([1, 2, 3, 6, 7].into_iter(), 10), (0, 3));
    }
}
