//! Two devices, one talk at a time.

use kanji_app::{db, idiom, items, koohii, scene, sync, voice};
use rusqlite::Connection;
use std::path::PathBuf;

struct Pair {
    dir: PathBuf,
    mac: Connection,
    phone: Connection,
}

impl Pair {
    fn new(name: &str) -> Pair {
        let dir = std::env::temp_dir().join(format!("kanji-sync-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Pair {
            mac: db::open(&dir.join("mac.db")).unwrap(),
            phone: db::open(&dir.join("phone.db")).unwrap(),
            dir,
        }
    }

    /// The phone starts, as in the app.
    fn sync(&mut self) {
        let hello = sync::hello(&self.phone).unwrap();
        let (reply, _) = sync::answer(&mut self.mac, &hello).unwrap();
        if sync::finish(&mut self.phone, &reply).unwrap().is_none() {
            let state = sync::state(&self.phone).unwrap();
            let (reply, _) = sync::answer(&mut self.mac, &state).unwrap();
            sync::finish(&mut self.phone, &reply).unwrap();
        }
        let hello = sync::hello(&self.phone).unwrap();
        let (reply, _) = sync::answer(&mut self.mac, &hello).unwrap();
        assert_eq!(sync::finish(&mut self.phone, &reply).unwrap(), Some(false));
    }
}

impl Drop for Pair {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn add(conn: &Connection, characters: &str, stage: i64) {
    conn.execute(
        "INSERT INTO item(kind, characters, meanings, readings, stage, available_at, created_at)
         VALUES ('kanji', ?1, '[\"x\"]', '[\"あ\"]', ?2, 1, 1)",
        rusqlite::params![characters, stage],
    )
    .unwrap();
    // The clock of the stamps counts milliseconds.
    std::thread::sleep(std::time::Duration::from_millis(3));
}

fn item(conn: &Connection, characters: &str) -> Option<items::Item> {
    items::find(conn, "kanji", characters, "").unwrap()
}

fn review(conn: &mut Connection, characters: &str, wrong: i64, now: i64) -> i64 {
    std::thread::sleep(std::time::Duration::from_millis(3));
    let id = item(conn, characters).unwrap().id;
    let done = items::grade(conn, id, wrong, 0, now).unwrap().unwrap();
    done.log_id
}

fn logs(conn: &Connection) -> i64 {
    items::count(conn, "SELECT count(*) FROM review_log", []).unwrap()
}

#[test]
fn reviews_on_both_devices_are_kept() {
    let mut p = Pair::new("both");
    for k in ["一", "二", "三"] {
        add(&p.mac, k, 3);
    }
    p.sync();
    assert_eq!(item(&p.phone, "一").unwrap().stage, 3);

    review(&mut p.mac, "一", 0, 1_000_000);
    review(&mut p.phone, "二", 0, 1_000_000);
    // Both did this one; the later review counts, both stay in the history.
    review(&mut p.mac, "三", 0, 1_000_000);
    review(&mut p.phone, "三", 3, 1_000_100);
    p.sync();
    for c in [&p.mac, &p.phone] {
        let stage = |k| item(c, k).unwrap().stage;
        assert_eq!((stage("一"), stage("二"), stage("三")), (4, 4, 1));
        assert_eq!(logs(c), 4);
    }
}

#[test]
fn a_new_phone_never_lowers_a_stage() {
    let mut p = Pair::new("first");
    add(&p.mac, "一", 9);
    add(&p.mac, "二", 1);
    add(&p.phone, "一", 1); // studied on the phone before the first sync
    add(&p.phone, "二", 2);
    p.sync();
    for c in [&p.mac, &p.phone] {
        assert_eq!(item(c, "一").unwrap().stage, 9);
        assert_eq!(item(c, "二").unwrap().stage, 2);
    }
    // After that the newer one counts, also when it is lower.
    let sql = "UPDATE item SET stage = 7 WHERE characters = '一'";
    std::thread::sleep(std::time::Duration::from_millis(3));
    p.phone.execute(sql, []).unwrap();
    p.sync();
    assert_eq!(item(&p.mac, "一").unwrap().stage, 7);
}

#[test]
fn edits_undo_and_deleting_travel() {
    let mut p = Pair::new("edits");
    add(&p.mac, "一", 3);
    add(&p.mac, "二", 3);
    p.sync();
    // An edit on one side and a review on the other don't fight.
    let id = item(&p.mac, "一").unwrap().id;
    let edit = items::Edit {
        note: Some("mine".into()),
        ..Default::default()
    };
    items::edit(&p.mac, id, edit).unwrap();
    let log = review(&mut p.phone, "一", 0, 1_000_000);
    p.sync();
    for c in [&p.mac, &p.phone] {
        let i = item(c, "一").unwrap();
        assert_eq!((i.note.as_str(), i.stage), ("mine", 4));
    }

    std::thread::sleep(std::time::Duration::from_millis(3));
    items::undo(&mut p.phone, log).unwrap().unwrap();
    let id = item(&p.mac, "二").unwrap().id;
    items::delete(&p.mac, id).unwrap();
    p.sync();
    for c in [&p.mac, &p.phone] {
        assert_eq!((item(c, "一").unwrap().stage, logs(c)), (3, 0));
        assert!(item(c, "二").is_none());
    }
    // Added again later: it comes back everywhere.
    std::thread::sleep(std::time::Duration::from_millis(3));
    add(&p.phone, "二", 1);
    p.sync();
    assert!(item(&p.mac, "二").is_some());
}

#[test]
fn settings_levels_and_texts_travel_but_keys_do_not() {
    let mut p = Pair::new("meta");
    db::set_meta(&p.mac, "open_levels", "[1,3]").unwrap();
    db::set_meta(&p.phone, "open_levels", "[2]").unwrap();
    db::set_meta(&p.mac, "lan_key", "secret").unwrap();
    db::set_meta(&p.phone, "daily_goal", "300").unwrap();
    db::set_meta(&p.phone, "study_level", "5").unwrap();
    let text = "INSERT OR REPLACE INTO study_text VALUES ('kanji', '一', '', ?1, 'a', 'b')";
    p.mac.execute(text, ["old"]).unwrap();
    p.sync();
    std::thread::sleep(std::time::Duration::from_millis(3));
    p.phone.execute(text, ["new"]).unwrap();
    p.sync();
    for c in [&p.mac, &p.phone] {
        let meta = |k| db::get_meta(c, k).unwrap();
        assert_eq!(meta("open_levels").as_deref(), Some("[1,2,3]"));
        assert_eq!(meta("daily_goal").as_deref(), Some("300"));
        assert_eq!(meta("study_level").as_deref(), Some("5"));
        let sql = "SELECT mnemonic FROM study_text";
        let m: String = c.query_row(sql, [], |r| r.get(0)).unwrap();
        assert_eq!(m, "new");
    }
    assert_eq!(db::get_meta(&p.phone, "lan_key").unwrap(), None);
}

#[test]
fn a_cut_off_sync_can_be_repeated() {
    let mut p = Pair::new("cut");
    add(&p.mac, "一", 3);
    add(&p.phone, "二", 3);
    // The Mac takes everything in, but its reply never arrives.
    let state = sync::state(&p.phone).unwrap();
    sync::answer(&mut p.mac, &state).unwrap();
    p.sync();
    for c in [&p.mac, &p.phone] {
        assert!(item(c, "一").is_some() && item(c, "二").is_some());
    }
    assert!(sync::answer(&mut p.mac, "{\"v\": 99}").is_err());
}

#[test]
fn speech_goes_to_the_phone_once() {
    let mut p = Pair::new("clips");
    // Three clips that don't fit into one message together.
    let big = "00".repeat(700_000);
    let clips: Vec<(String, String)> = ["しょく", "かい", "た"]
        .map(|say| (say.into(), big.clone()))
        .to_vec();
    voice::import(&mut p.mac, &clips).unwrap();
    let mut rounds = 0;
    loop {
        let ask = sync::clips(&p.phone).unwrap();
        let (reply, _) = sync::answer(&mut p.mac, &ask).unwrap();
        if sync::finish(&mut p.phone, &reply).unwrap().is_some() {
            break;
        }
        rounds += 1;
    }
    assert_eq!(rounds, 2);
    // Katakana and the okurigana dot find the same clip.
    assert_eq!(
        voice::clip(&p.phone, "ショク").unwrap().unwrap().len(),
        700_000
    );
    assert!(voice::clip(&p.phone, "か.い").unwrap().is_some());
    assert!(voice::clip(&p.phone, "ない").unwrap().is_none());

    // A clip that was made again comes over again, alone.
    voice::import(&mut p.mac, &[("かい".into(), "ff".into())]).unwrap();
    let ask = sync::clips(&p.phone).unwrap();
    let (reply, _) = sync::answer(&mut p.mac, &ask).unwrap();
    sync::finish(&mut p.phone, &reply).unwrap();
    assert_eq!(
        voice::clip(&p.phone, "かい").unwrap().unwrap(),
        vec![0xff_u8]
    );
}

#[test]
fn stories_reach_the_phone_once_and_can_go_again() {
    let mut p = Pair::new("stories");
    let story = koohii::Story {
        kanji: "休".into(),
        author: "ann".into(),
        votes: 3,
        text: "A person by a tree.".into(),
    };
    let ask = |p: &mut Pair| {
        let message = sync::clips(&p.phone).unwrap();
        let (reply, _) = sync::answer(&mut p.mac, &message).unwrap();
        sync::finish(&mut p.phone, &reply).unwrap()
    };
    assert_eq!(ask(&mut p), Some(false));
    koohii::store(&mut p.mac, std::slice::from_ref(&story), "1").unwrap();
    assert_eq!(ask(&mut p), Some(true));
    assert_eq!(koohii::best(&p.phone, "休").unwrap(), Some(story));
    assert_eq!(ask(&mut p), Some(false));
    koohii::store(&mut p.mac, &[], "").unwrap();
    assert_eq!(ask(&mut p), Some(true));
    assert!(koohii::all(&p.phone).unwrap().is_empty());

    let rows = [("休".into(), "A line.".into(), r#"{"put":[]}"#.into())];
    scene::store(&mut p.mac, &rows, "1").unwrap();
    assert_eq!(ask(&mut p), Some(true));
    assert_eq!(scene::all(&p.phone).unwrap(), rows);
    assert_eq!(ask(&mut p), Some(false));

    let rows = [("休".into(), String::new())];
    idiom::store(&mut p.mac, &rows, "1").unwrap();
    assert_eq!(ask(&mut p), Some(true));
    assert_eq!(idiom::all(&p.phone).unwrap(), rows);
    assert_eq!(ask(&mut p), Some(false));
}
