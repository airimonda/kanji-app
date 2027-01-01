//! WaniKani import and the HTTP API, end to end on small made-up data.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use kanji_app::{components, db, dict, items, llm, meaning, server, srs, wanikani};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::path::PathBuf;
use tower::ServiceExt;

const JMDICT: &str = r#"<JMdict>
<entry><ent_seq>1</ent_seq><k_ele><keb>食べる</keb><ke_pri>ichi1</ke_pri></k_ele>
<k_ele><keb>喰べる</keb><ke_inf>&sK;</ke_inf></k_ele>
<r_ele><reb>たべる</reb></r_ele><sense><pos>&v1;</pos><gloss>to eat</gloss></sense></entry>
<entry><ent_seq>2</ent_seq><k_ele><keb>日本</keb></k_ele>
<r_ele><reb>にほん</reb></r_ele><r_ele><reb>にっぽん</reb></r_ele><sense><gloss>Japan</gloss></sense></entry>
<entry><ent_seq>3</ent_seq><k_ele><keb>要る</keb><ke_pri>ichi1</ke_pri></k_ele>
<r_ele><reb>いる</reb></r_ele><sense><gloss>to be needed</gloss></sense></entry>
<entry><ent_seq>4</ent_seq><k_ele><keb>居る</keb></k_ele>
<r_ele><reb>いる</reb></r_ele><sense><misc>&uk;</misc><gloss>to be (of animate objects)</gloss></sense></entry>
<entry><ent_seq>5</ent_seq><k_ele><keb>彼方</keb><ke_pri>ichi1</ke_pri></k_ele>
<r_ele><reb>かなた</reb></r_ele><r_ele><reb>あなた</reb></r_ele><sense><misc>&uk;</misc><gloss>beyond</gloss></sense></entry>
<entry><ent_seq>6</ent_seq><k_ele><keb>貴方</keb></k_ele>
<r_ele><reb>あなた</reb></r_ele><sense><misc>&uk;</misc><gloss>you</gloss></sense></entry>
<entry><ent_seq>7</ent_seq><k_ele><keb>台</keb></k_ele><r_ele><reb>だい</reb></r_ele>
<sense><pos>&n;</pos><gloss>stand</gloss></sense><sense><pos>&ctr;</pos><gloss>counter for machines</gloss></sense></entry>
</JMdict>"#;

const KANJIDIC: &str = r#"<kanjidic2><character><literal>食</literal><misc><grade>2</grade><jlpt>4</jlpt></misc><reading_meaning><rmgroup>
<reading r_type="ja_on">ショク</reading><reading r_type="ja_kun">た.べる</reading>
<meaning>eat</meaning></rmgroup></reading_meaning></character></kanjidic2>"#;

/// A folder that is removed when the test ends.
struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Temp {
        let dir = std::env::temp_dir().join(format!("kanji-app-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
    fn write(&self, name: &str, text: &str) -> PathBuf {
        let p = self.0.join(name);
        std::fs::write(&p, text).unwrap();
        p
    }
    fn db(&self) -> Connection {
        let mut conn = db::open(&self.0.join("t.db")).unwrap();
        dict::import_jmdict(&mut conn, &self.write("jm.xml", JMDICT)).unwrap();
        dict::import_kanjidic(&mut conn, &self.write("kd.xml", KANJIDIC)).unwrap();
        dict::import_kradfile(&mut conn, &[&self.write("krad", "食 : 人 良\n")]).unwrap();
        conn
    }
    fn export(&self) {
        let a = |id: i64, stage: i64, avail: Value, started: Value| {
            json!({"data": {"subject_id": id, "srs_stage": stage, "available_at": avail, "hidden": id == 99,
                "unlocked_at": "2026-01-01T00:00:00.000000Z", "started_at": started, "passed_at": null, "burned_at": null}})
        };
        let t = json!("2026-01-02T00:00:00.000000Z");
        let files = [
            (
                "manifest.json",
                json!({"format": "kanji-app-wanikani-export", "version": 1,
                "exported_at": "2026-01-03T00:00:00Z", "wanikani_level": 7}),
            ),
            (
                "assignments.json",
                json!([
                    a(1, 5, t.clone(), t.clone()),
                    a(2, 9, Value::Null, t.clone()),
                    a(3, 3, t.clone(), t.clone()),
                    a(4, 0, Value::Null, Value::Null),
                    a(5, 2, t.clone(), t.clone()),
                    a(99, 1, t.clone(), t.clone())
                ]),
            ),
            (
                "review_statistics.json",
                json!([{"data": {"subject_id": 3, "meaning_correct": 7,
                "meaning_incorrect": 1, "reading_correct": 6, "reading_incorrect": 2}}]),
            ),
            (
                "study_materials.json",
                json!([{"data": {"subject_id": 3, "meaning_note": "my note",
                "reading_note": null, "meaning_synonyms": ["dine"]}}]),
            ),
            ("level_progressions.json", json!([{"data": {"level": 1}}])),
            (
                "subjects.json",
                json!([
                {"id": 1, "object": "radical", "level": 1, "characters": null, "image_only": true},
                {"id": 2, "object": "kanji", "level": 1, "characters": "食",
                 "readings": [{"reading": "じき", "type": "onyomi", "primary": false, "accepted": false},
                              {"reading": "しょく", "type": "onyomi", "primary": true, "accepted": true}]},
                {"id": 3, "object": "vocabulary", "level": 2, "characters": "食べる",
                 "readings": [{"reading": "たべる", "primary": true, "accepted": true}]},
                {"id": 4, "object": "vocabulary", "level": 2, "characters": "謎語",
                 "readings": [{"reading": "なぞご", "primary": true, "accepted": true}]},
                {"id": 5, "object": "kana_vocabulary", "level": 2, "characters": "いる", "readings": []},
                {"id": 99, "object": "radical", "level": 1, "characters": "一"}]),
            ),
        ];
        for (name, v) in files {
            self.write(name, &v.to_string());
        }
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn send(app: &Router, req: Request<Body>) -> (StatusCode, Value) {
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

async fn call(app: &Router, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", "127.0.0.1:7878");
    let req = if body.is_null() {
        req.body(Body::empty())
    } else {
        req.header("content-type", "application/json")
            .body(Body::from(body.to_string()))
    };
    send(app, req.unwrap()).await
}

#[test]
fn imported_words_without_a_meaning_are_left_out() {
    let t = Temp::new("leftout");
    let mut conn = t.db();
    t.export();
    let now = db::now();
    wanikani::import(&mut conn, &t.0, now).unwrap();
    let id = items::by_wk_id(&conn, 4).unwrap().unwrap().id;
    let has = |list: &[items::Item]| list.iter().any(|i| i.id == id);
    let find = |q| {
        let f = items::Filter {
            q,
            kind: "",
            stage: "",
            limit: 50,
            jlpt: "",
            offset: 0,
        };
        items::list(&conn, &f).unwrap().0
    };
    assert!(!has(&items::lessons(&conn, 50).unwrap()));
    assert!(!has(&find("")));
    assert!(has(&find("謎語")));

    let set = |sql: &str| conn.execute(sql, [id]).unwrap();
    set("UPDATE item SET stage = 3, available_at = 1 WHERE id = ?1");
    let due = items::due_count(&conn, now).unwrap();
    assert!(!has(&items::due(&conn, now, None, &[]).unwrap()));

    // A meaning brings it back.
    set("UPDATE item SET meanings = '[\"riddle\"]' WHERE id = ?1");
    assert_eq!(items::due_count(&conn, now).unwrap(), due + 1);
    assert!(has(&items::due(&conn, now, None, &[]).unwrap()));
    assert!(has(&find("")));
}

/// A stand-in for the `claude` command that always gives the same answer.
fn fake_claude(t: &Temp, result: &str) -> llm::Llm {
    use std::os::unix::fs::PermissionsExt;
    let reply = json!({"is_error": false, "result": result}).to_string();
    let file = t.write("reply.json", &reply);
    let script = format!("#!/bin/sh\ncat >/dev/null\ncat '{}'\n", file.display());
    let program = t.write("claude", &script);
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    llm::Llm::new(program)
}

#[test]
fn meanings_are_checked_generously() {
    let t = Temp::new("meaning");
    let mut conn = t.db();
    t.export();
    wanikani::import(&mut conn, &t.0, db::now()).unwrap();
    let eat = items::by_wk_id(&conn, 3).unwrap().unwrap(); // to eat, dine
    let check = |answer: &str| meaning::check(&conn, &eat, answer).unwrap();
    for ok in ["Eat", "eating", "dinning", "dines"] {
        assert_eq!(check(ok), srs::Verdict::Correct, "{ok}");
    }
    for bad in ["", "drink", "not eat"] {
        assert_eq!(check(bad), srs::Verdict::Wrong, "{bad}");
    }
}

#[tokio::test]
async fn claude_writes_study_text() {
    let t = Temp::new("write");
    let mut conn = t.db();
    t.export();
    wanikani::import(&mut conn, &t.0, db::now()).unwrap();
    let id = items::by_wk_id(&conn, 3).unwrap().unwrap().id;
    let claude = fake_claude(
        &t,
        r#"[{"id": 0, "sound": "tab", "reading": "たべ", "meaning": "eat", "story": "You eat the tab and then the tin.", "sentences": [
            {"ja": "{魚|さかな}を{食|た}べる。", "en": "I eat fish."},
            {"ja": "もう{食|た}べた？", "en": "Did you eat?"},
            {"ja": "{食|た}べたい。", "en": "I want to eat."}]}]"#,
    );
    let app = server::router(server::App::new(conn, None, Some(claude)));
    let path = format!("/api/items/{id}/write");
    let (status, i) = call(&app, "POST", &path, json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(i["written"]["sentences"][0]["en"], "I eat fish.");
    assert_eq!(
        i["written"]["sentences"][0]["ja"][0],
        json!({"text": "魚", "ruby": "さかな"})
    );
    assert_eq!(i["mnemonic"], "");
}

#[test]
fn unnamed_components_get_a_name_to_type() {
    let t = Temp::new("names");
    let conn = t.db();
    conn.execute_batch(
        "INSERT INTO item(kind, characters, source, created_at) VALUES ('component', '亠', 'wanikani', 1);
         INSERT INTO item(kind, characters, meanings, created_at) VALUES ('component', '宀', '[\"mine\"]', 1);",
    )
    .unwrap();
    assert_eq!(components::fill_missing(&conn).unwrap(), 1);
    assert_eq!(components::fill_missing(&conn).unwrap(), 0);
    let get = |c| items::find(&conn, "component", c, "").unwrap().unwrap();
    assert_eq!(get("亠").meanings, vec!["lid"]);
    assert!(!get("亠").parts()[0].self_graded);
    assert_eq!(get("宀").meanings, vec!["mine"]);
}

#[test]
fn import_maps_and_is_idempotent() {
    let t = Temp::new("import");
    let mut conn = t.db();
    t.export();
    let now = db::now();
    // A word added by hand before the import is merged, not duplicated.
    let e = dict::entry(&conn, 1).unwrap().unwrap();
    items::add_vocab(&conn, &e, "食べる", "たべる", "毎日食べる。", now).unwrap();

    let s = wanikani::import(&mut conn, &t.0, now).unwrap();
    assert_eq!((s.created, s.updated, s.hidden, s.due), (4, 1, 1, 2));
    assert_eq!(s.unmatched, vec!["謎語"]);

    let eat = items::by_wk_id(&conn, 3).unwrap().unwrap();
    assert_eq!((eat.stage, eat.available_at), (3, Some(1767312000)));
    assert_eq!(eat.meanings, vec!["to eat", "dine"]);
    assert_eq!(
        (eat.note.as_str(), eat.context.as_str()),
        ("my note", "毎日食べる。")
    );
    assert_eq!((eat.meaning_correct, eat.reading_incorrect), (7, 2));
    let kanji = items::by_wk_id(&conn, 2).unwrap().unwrap();
    assert_eq!((kanji.stage, kanji.available_at), (9, None));
    assert_eq!(kanji.readings, vec!["しょく", "た", "たべる"]);
    let lesson = items::by_wk_id(&conn, 4).unwrap().unwrap();
    assert_eq!((lesson.stage, lesson.available_at), (0, None));
    // いる means 居る (usually kana), not the more frequent 要る.
    let iru = items::by_wk_id(&conn, 5).unwrap().unwrap();
    assert_eq!(iru.meanings, vec!["to be (of animate objects)"]);
    assert_eq!(iru.parts().len(), 1);
    // A component that was only a picture can't be shown, so it stays out.
    let picture = items::by_wk_id(&conn, 1).unwrap().unwrap();
    assert!(picture.meanings.is_empty());
    assert!(!items::due(&conn, now, None, &[])
        .unwrap()
        .iter()
        .any(|i| i.id == picture.id));

    // Second run: same items, and progress made here since is kept.
    items::grade(&mut conn, eat.id, 0, 0, now).unwrap().unwrap();
    items::finish_lessons(&mut conn, &[lesson.id], now).unwrap();
    let s = wanikani::import(&mut conn, &t.0, now).unwrap();
    assert_eq!((s.created, s.updated, s.kept_local), (0, 5, 2));
    assert_eq!(
        items::count(&conn, "SELECT count(*) FROM item", []).unwrap(),
        5
    );
    assert_eq!(items::get(&conn, eat.id).unwrap().unwrap().stage, 4);
    assert_eq!(items::get(&conn, lesson.id).unwrap().unwrap().stage, 1);
}

#[test]
fn picks_the_likely_dictionary_sense() {
    let t = Temp::new("senses");
    let conn = t.db();
    let you = dict::best_entry(&conn, "あなた", None).unwrap().unwrap();
    assert_eq!(you.meanings(3), vec!["you"]);
    let dai = dict::best_entry(&conn, "台", Some("だい"))
        .unwrap()
        .unwrap();
    assert_eq!(dai.meanings(1), vec!["stand"]);
    assert_eq!(dai.affix_meanings(1), vec!["counter for machines"]);
}

#[tokio::test]
async fn review_flow() {
    let t = Temp::new("review");
    let mut conn = t.db();
    t.export();
    wanikani::import(&mut conn, &t.0, db::now()).unwrap();
    let id = items::by_wk_id(&conn, 3).unwrap().unwrap().id;
    let app = server::router(server::App::new(conn, None, None));

    let (_, s) = call(&app, "GET", "/api/summary", Value::Null).await;
    assert_eq!(
        (&s["due"], &s["lessons"], &s["wk_level"]),
        (&json!(2), &json!(0), &json!(7))
    );
    assert_eq!(s["forecast"].as_array().unwrap().len(), 24);
    let (_, r) = call(&app, "GET", "/api/reviews", Value::Null).await;
    assert_eq!(r["total"], 2);
    let item = r["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == id)
        .unwrap();
    assert_eq!(
        item["ruby"],
        json!([{"text": "食", "ruby": "た"}, {"text": "べる"}])
    );

    let ask = |part: &str, answer: &str| json!({"id": id, "part": part, "answer": answer});
    let (_, v) = call(&app, "POST", "/api/answer", ask("meaning", "Eat")).await;
    assert_eq!(v["verdict"], "correct");
    let (_, v) = call(&app, "POST", "/api/answer", ask("reading", "のむ")).await;
    assert_eq!(
        (&v["verdict"], &v["accepted"]),
        (&json!("wrong"), &json!(["たべる"]))
    );

    let body = json!({"id": id, "meaning_wrong": 0, "reading_wrong": 1});
    let before = db::now();
    let (st, g) = call(&app, "POST", "/api/grade", body.clone()).await;
    assert_eq!(
        (st, &g["from_stage"], &g["to_stage"]),
        (StatusCode::OK, &json!(3), &json!(2))
    );
    let at = g["available_at"].as_i64().unwrap();
    assert!(at % 3600 == 0 && at > before + 7 * 3600 && at <= db::now() + 8 * 3600);
    // The same review can't be counted twice.
    assert_eq!(
        call(&app, "POST", "/api/grade", body).await.0,
        StatusCode::CONFLICT
    );

    let undo = json!({"log_id": g["log_id"]});
    let (st, u) = call(&app, "POST", "/api/undo", undo.clone()).await;
    assert_eq!(
        (st, &u["item"]["stage"], &u["item"]["reading_incorrect"]),
        (StatusCode::OK, &json!(3), &json!(2))
    );
    assert_eq!(u["item"]["available_at"], 1767312000);
    assert_eq!(
        call(&app, "POST", "/api/undo", undo).await.0,
        StatusCode::CONFLICT
    );
}

#[tokio::test]
async fn add_learn_edit_delete() {
    let t = Temp::new("add");
    let app = server::router(server::App::new(t.db(), None, None));

    let (_, r) = call(&app, "GET", "/api/dict/search?q=eat", Value::Null).await;
    assert_eq!(
        (&r["entries"][0]["word"], &r["entries"][0]["item_id"]),
        (&json!("食べる"), &Value::Null)
    );
    // Search-only spellings are found but not offered as a form.
    let (_, r) = call(
        &app,
        "GET",
        "/api/dict/search?q=%E5%96%B0%E3%81%B9%E3%82%8B",
        Value::Null,
    )
    .await;
    assert_eq!(r["entries"][0]["forms"], json!(["食べる", "たべる"]));

    let word = json!({"seq": 2, "word": "日本", "reading": "にっぽん"});
    let (_, a) = call(&app, "POST", "/api/add", word.clone()).await;
    assert_eq!(
        (&a["created"], &a["item"]["readings"]),
        (&json!(true), &json!(["にっぽん", "にほん"]))
    );
    assert_eq!(
        call(&app, "POST", "/api/add", word).await.1["created"],
        false
    );
    let bad = json!({"seq": 2, "word": "日本", "reading": "たべる"});
    assert_eq!(
        call(&app, "POST", "/api/add", bad).await.0,
        StatusCode::BAD_REQUEST
    );

    // A kanji of the course shows in the library before it is an item.
    let waiting = "/api/items?q=eat&stage=unopened";
    let (_, u) = call(&app, "GET", waiting, Value::Null).await;
    assert_eq!((&u["total"], &u["unopened_total"]), (&json!(0), &json!(1)));
    assert_eq!(u["unopened"][0]["characters"], "食");
    for none in [
        "q=eat&jlpt=N1",
        "q=eat&kind=vocab",
        "q=eat&stage=glow",
        "q=eat&offset=1",
    ] {
        let (_, u) = call(&app, "GET", &format!("/api/items?{none}"), Value::Null).await;
        assert_eq!(u["unopened"], json!([]), "{none}");
    }
    let preview = "/api/kanji/%E9%A3%9F";
    let (_, p) = call(&app, "GET", preview, Value::Null).await;
    assert_eq!(
        (&p["id"], &p["item"]["meanings"]),
        (&Value::Null, &json!(["eat"]))
    );
    let (code, _) = call(&app, "GET", "/api/kanji/x", Value::Null).await;
    assert_eq!(code, StatusCode::NOT_FOUND);

    let (_, k) = call(
        &app,
        "POST",
        "/api/add-kanji",
        json!({"kanji": ["食"], "components": true}),
    )
    .await;
    assert_eq!(
        (&k["created"], &k["items"][0]["kind"]),
        (&json!(3), &json!("component"))
    );
    let (_, u) = call(&app, "GET", waiting, Value::Null).await;
    assert_eq!(u["unopened_total"], 0);
    let (_, p) = call(&app, "GET", preview, Value::Null).await;
    assert!(p["id"].is_i64());

    let settings = json!({"lesson_batch": 2, "daily_lesson_limit": 3});
    assert_eq!(
        call(&app, "PUT", "/api/settings", settings).await.0,
        StatusCode::OK
    );
    let (_, l) = call(&app, "GET", "/api/lessons", Value::Null).await;
    assert_eq!(
        (l["items"].as_array().unwrap().len(), &l["waiting"]),
        (2, &json!(4))
    );
    // Picked by hand: any of them, also past today's limit.
    let (_, w) = call(&app, "GET", "/api/lessons/waiting", Value::Null).await;
    assert_eq!(
        (w["next"].as_array().unwrap().len(), &w["left_today"]),
        (2, &json!(3))
    );
    let groups = w["groups"].as_array().unwrap();
    let all: Vec<String> = groups
        .iter()
        .flat_map(|g| g["items"].as_array().unwrap())
        .map(|i| i["id"].to_string())
        .collect();
    assert_eq!(all.len(), 4);
    let get = |ids: String| format!("/api/lessons?ids={ids}");
    let (_, one) = call(&app, "GET", &get(all[3].clone()), Value::Null).await;
    assert_eq!(one["items"].as_array().unwrap().len(), 1);
    assert_eq!(one["items"][0]["id"].to_string(), all[3]);
    let (_, most) = call(&app, "GET", &get(all.join(",")), Value::Null).await;
    assert_eq!(most["items"].as_array().unwrap().len(), 4);
    let ids: Vec<i64> = l["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_i64().unwrap())
        .collect();
    let (_, f) = call(&app, "POST", "/api/lessons/finish", json!({"ids": ids})).await;
    assert_eq!(f["finished"], 2);
    let (_, l) = call(&app, "GET", "/api/lessons", Value::Null).await;
    assert_eq!(
        (l["items"].as_array().unwrap().len(), &l["left_today"]),
        (1, &json!(1))
    );

    let path = format!("/api/items/{}", ids[0]);
    let (_, i) = call(
        &app,
        "PATCH",
        &path,
        json!({"meanings": [" person ", "person", ""]}),
    )
    .await;
    assert_eq!(
        (&i["meanings"], &i["parts"][0]["self_graded"]),
        (&json!(["person"]), &json!(false))
    );
    let (_, i) = call(
        &app,
        "POST",
        &format!("{path}/synonym"),
        json!({"meaning": "human"}),
    )
    .await;
    assert_eq!(i["meanings"], json!(["person", "human"]));
    let (_, i) = call(&app, "GET", "/api/items?q=human&stage=spark", Value::Null).await;
    assert_eq!(i["total"], 1);
    // Every kanji and word has one level; components have none.
    let mut totals = Vec::new();
    for filter in [
        "",
        "kind=component",
        "jlpt=N5",
        "jlpt=N4",
        "jlpt=N3",
        "jlpt=N2",
        "jlpt=N1",
    ] {
        let (_, i) = call(&app, "GET", &format!("/api/items?{filter}"), Value::Null).await;
        if filter.starts_with("jlpt") {
            for item in i["items"].as_array().unwrap() {
                assert_eq!(item["jlpt"], filter[5..], "{}", item["characters"]);
            }
        }
        totals.push(i["total"].as_i64().unwrap());
    }
    assert!(totals[1] > 0 && totals[2] > 0);
    assert_eq!(totals[0], totals[1..].iter().sum::<i64>());
    let (code, _) = call(&app, "GET", "/api/items?jlpt=N9", Value::Null).await;
    assert_eq!(code, StatusCode::BAD_REQUEST);
    assert_eq!(
        call(&app, "DELETE", &path, Value::Null).await.0,
        StatusCode::OK
    );
    assert_eq!(
        call(&app, "GET", &path, Value::Null).await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn passing_a_level_unlocks_its_words() {
    let t = Temp::new("levels");
    let app = server::router(server::App::new(t.db(), None, None));
    let (_, l) = call(&app, "GET", "/api/levels/1", Value::Null).await;
    assert_eq!(
        (&l["status"]["name"], &l["of"]),
        (&json!("Moon"), &json!(1))
    );
    assert_eq!(
        (&l["kanji"][0]["stage"], &l["words"][0]["characters"]),
        (&Value::Null, &json!("食べる"))
    );

    // Opening adds the kanji; the word waits until the kanji is known.
    let open = "/api/levels/1/open";
    let (_, o) = call(&app, "POST", open, json!({})).await;
    assert_eq!(o, json!({"kanji": 1, "words": 0}));
    assert_eq!(
        call(&app, "POST", open, json!({})).await.1,
        json!({"kanji": 0, "words": 0})
    );
    assert_eq!(
        call(&app, "POST", "/api/levels/0/open", json!({})).await.0,
        StatusCode::BAD_REQUEST
    );

    let switch = |n| format!("/api/levels/{n}/switch");
    let (code, _) = call(&app, "POST", &switch(1), json!({})).await;
    assert_eq!(code, StatusCode::OK);
    let (code, _) = call(&app, "POST", &switch(9), json!({})).await;
    assert_eq!(code, StatusCode::BAD_REQUEST);
    let (_, l) = call(&app, "GET", "/api/levels/1", Value::Null).await;
    assert_eq!(l["current"], json!(true));

    let other = db::open(&t.0.join("t.db")).unwrap();
    other
        .execute(
            "UPDATE item SET stage = 4, started_at = 1, available_at = 1",
            [],
        )
        .unwrap();
    let id = items::find(&other, "kanji", "食", "").unwrap().unwrap().id;
    let body = json!({"id": id, "meaning_wrong": 0, "reading_wrong": 0});
    let (_, g) = call(&app, "POST", "/api/grade", body).await;
    assert_eq!((&g["xp"], &g["unlocked"]), (&json!(10), &json!(["食べる"])));
    assert_eq!(g["level_passed"], json!({"level": 1, "name": "Moon"}));

    let (_, s) = call(&app, "GET", "/api/summary", Value::Null).await;
    assert_eq!(
        (&s["level"], &s["xp_today"], &s["lessons"]),
        (&Value::Null, &json!(10), &json!(1))
    );
    let (_, p) = call(&app, "GET", "/api/progress", Value::Null).await;
    assert_eq!(
        (
            p["game"]["days"].as_array().unwrap().len(),
            &p["game"]["reviews"]
        ),
        (84, &json!(1))
    );
}

#[tokio::test]
async fn access_rules() {
    let t = Temp::new("access");
    let get = |uri: &str, name: &str, value: &str| {
        Request::builder()
            .uri(uri)
            .header(name, value)
            .body(Body::empty())
            .unwrap()
    };
    let local = server::router(server::App::new(t.db(), None, None));
    assert_eq!(
        send(&local, get("/api/summary", "host", "evil.example"))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(&local, get("/", "host", "localhost:7878")).await.0,
        StatusCode::OK
    );

    let lan = server::router(server::App::new(t.db(), Some("secret".into()), None));
    assert_eq!(
        send(&lan, get("/", "host", "x")).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        send(&lan, get("/api/summary?key=nope", "host", "x"))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let res = lan
        .clone()
        .oneshot(get("/?key=secret", "host", "x"))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    let cookie = res.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    assert_eq!(
        send(&lan, get("/api/summary", "cookie", &cookie)).await.0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn a_backlog_is_spread_over_days() {
    let t = Temp::new("backlog");
    let mut conn = t.db();
    t.export();
    wanikani::import(&mut conn, &t.0, db::now()).unwrap();
    let kanji = items::by_wk_id(&conn, 2).unwrap().unwrap();
    assert_eq!(kanji.parts().len(), 1); // the words ask the readings
    let app = server::router(server::App::new(conn, None, None));
    let limit = json!({"daily_review_limit": 1});
    call(&app, "PUT", "/api/settings", limit).await;

    let (_, s) = call(&app, "GET", "/api/summary", Value::Null).await;
    assert_eq!((&s["due"], &s["due_today"]), (&json!(2), &json!(1)));
    let (_, r) = call(&app, "GET", "/api/reviews", Value::Null).await;
    assert_eq!(r["items"].as_array().unwrap().len(), 1);
    let body = json!({"id": r["items"][0]["id"], "meaning_wrong": 0, "reading_wrong": 0});
    let (st, _) = call(&app, "POST", "/api/grade", body).await;
    assert_eq!(st, StatusCode::OK);

    let (_, s) = call(&app, "GET", "/api/summary", Value::Null).await;
    assert_eq!((&s["due"], &s["due_today"]), (&json!(1), &json!(0)));
    let count = |v: &Value| v["items"].as_array().unwrap().len();
    let (_, r) = call(&app, "GET", "/api/reviews", Value::Null).await;
    assert_eq!((count(&r), &r["total"]), (0, &json!(1)));
    let (_, r) = call(&app, "GET", "/api/reviews?more=true", Value::Null).await;
    assert_eq!(count(&r), 1);
}

/// Answers like the WaniKani API: `routes` by path, for requests with the
/// right token.
fn fake_wanikani(routes: impl Fn(&str, &str) -> Option<Value> + Send + 'static) -> String {
    use std::io::{BufRead, BufReader, Write};
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/v2/", server.local_addr().unwrap());
    let own = base.clone();
    std::thread::spawn(move || {
        for stream in server.incoming() {
            let mut stream = stream.unwrap();
            let head: Vec<String> = BufReader::new(&stream)
                .lines()
                .map(|l| l.unwrap())
                .take_while(|l| !l.is_empty())
                .collect();
            let signed = head
                .iter()
                .any(|l| l.eq_ignore_ascii_case("authorization: bearer good-token"));
            let path = head[0].split(' ').nth(1).unwrap();
            let (status, body) = match (signed, routes(&own, path)) {
                (false, _) => ("401 Unauthorized", json!({})),
                (true, Some(v)) => ("200 OK", v),
                (true, None) => ("404 Not Found", json!({})),
            };
            let body = body.to_string();
            let len = body.len();
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n{body}"
            )
            .unwrap();
        }
    });
    base
}

async fn import_with(app: &Router, token: &str) -> Value {
    let path = "/api/import-wanikani";
    let (status, _) = call(app, "POST", path, json!({ "token": token })).await;
    assert_eq!(status, StatusCode::OK);
    for _ in 0..500 {
        let (_, state) = call(app, "GET", path, Value::Null).await;
        if state["running"] == false {
            return state;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("the import never ended");
}

#[tokio::test]
async fn progress_is_imported_from_the_account() {
    let time = "2026-01-02T00:00:00.000000Z";
    let base = fake_wanikani(move |base, path| {
        let page = |data: Value, next: Option<String>| json!({"object": "collection", "pages": {"next_url": next}, "data": data});
        let started = |id: i64, stage: i64| {
            json!({"id": id + 1000, "object": "assignment", "data": {"subject_id": id, "srs_stage": stage,
                "available_at": time, "unlocked_at": time, "started_at": time, "passed_at": null, "burned_at": null, "hidden": false}})
        };
        Some(match path {
            "/v2/user" => json!({"object": "user", "data": {"level": 7, "username": "x"}}),
            "/v2/assignments" => page(
                json!([started(2, 5)]),
                Some(format!("{base}assignments?page_after_id=1002")),
            ),
            "/v2/assignments?page_after_id=1002" => page(json!([started(3, 2)]), None),
            "/v2/review_statistics" => page(
                json!([{"data": {"subject_id": 3, "meaning_correct": 7, "meaning_incorrect": 1,
                    "reading_correct": 6, "reading_incorrect": 2}}]),
                None,
            ),
            "/v2/study_materials" => page(
                json!([{"data": {"subject_id": 3, "meaning_note": "my note", "reading_note": null,
                    "meaning_synonyms": ["dine"]}}]),
                None,
            ),
            "/v2/level_progressions" => page(json!([{"data": {"level": 1}}]), None),
            "/v2/subjects" => page(
                json!([
                    {"id": 2, "object": "kanji", "data": {"level": 1, "characters": "食",
                        "meanings": [{"meaning": "THEIRS"}], "meaning_mnemonic": "THEIRS",
                        "readings": [{"reading": "しょく", "type": "onyomi", "primary": true, "accepted_answer": true}]}},
                    {"id": 3, "object": "vocabulary", "data": {"level": 2, "characters": "食べる",
                        "meanings": [{"meaning": "THEIRS"}],
                        "readings": [{"reading": "たべる", "primary": true, "accepted_answer": true}]}}
                ]),
                None,
            ),
            _ => return None,
        })
    });
    let t = Temp::new("account");
    let app = server::router(server::App::with_wanikani(t.db(), None, None, &base));

    let refused = import_with(&app, "bad-token").await;
    assert!(refused["error"].as_str().unwrap().contains("token"));
    let odd = import_with(&app, "a\r\nb").await;
    assert!(odd["error"].as_str().unwrap().contains("look like"));

    let state = import_with(&app, " good-token ").await;
    assert_eq!(
        state["done"],
        json!({"level": 7, "items": 2, "kept": 0, "due": 2}),
        "{state}"
    );
    // Again: no duplicates.
    assert_eq!(import_with(&app, "good-token").await["done"]["items"], 2);

    let conn = db::open(&t.0.join("t.db")).unwrap();
    let kanji = items::by_wk_id(&conn, 2).unwrap().unwrap();
    assert_eq!((kanji.stage, kanji.meanings), (5, vec!["eat".to_string()]));
    let word = items::by_wk_id(&conn, 3).unwrap().unwrap();
    assert_eq!((word.stage, word.note.as_str()), (2, "my note"));
    assert_eq!(word.meanings, ["to eat", "dine"]);
    assert_eq!(word.readings, ["たべる"]);
    let all: i64 = conn
        .query_row(
            "SELECT count(*) FROM item WHERE source = 'wanikani'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(all, 2);
    let saved: i64 = conn
        .query_row(
            "SELECT count(*) FROM meta WHERE value LIKE '%good-token%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(saved, 0);
}
