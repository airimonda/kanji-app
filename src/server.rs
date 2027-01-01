//! Local web server: embedded UI plus the JSON API.

use crate::course::{self, Course, Progress, TIERS};
use crate::items::{self, Edit, Filter, SHOWN};
use crate::llm::{self, Llm};
use crate::{components, db, dict, game, meaning, srs, voice, wanikani, wanikani_api};
use anyhow::{Context, Result};
use axum::extract::{Path, Query, Request, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{Local, TimeZone};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

pub struct App {
    conn: Mutex<Connection>,
    /// Set in `--lan` mode: every request must carry this key.
    key: Option<String>,
    /// Built on first use; it only depends on the dictionaries.
    course: OnceLock<Course>,
    /// The `claude` command, if it is installed.
    llm: Option<Llm>,
    /// Where WaniKani progress is read from; tests use their own.
    wanikani: String,
    import: Mutex<ImportState>,
}

/// The import from a WaniKani account, which runs in the background.
#[derive(Clone, Default, Serialize)]
struct ImportState {
    running: bool,
    /// What is being read now.
    step: String,
    error: Option<String>,
    done: Option<Value>,
}

type Shared = State<Arc<App>>;

impl App {
    pub fn new(conn: Connection, key: Option<String>, llm: Option<Llm>) -> Arc<App> {
        App::with_wanikani(conn, key, llm, wanikani_api::API)
    }

    pub fn with_wanikani(
        conn: Connection,
        key: Option<String>,
        llm: Option<Llm>,
        wanikani: &str,
    ) -> Arc<App> {
        Arc::new(App {
            llm,
            wanikani: wanikani.into(),
            import: Mutex::default(),
            conn: Mutex::new(conn),
            key,
            course: OnceLock::new(),
        })
    }

    pub(crate) fn db(&self) -> MutexGuard<'_, Connection> {
        // Changes are made in transactions, so the data is fine after a panic.
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn import(&self) -> MutexGuard<'_, ImportState> {
        self.import.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn course(&self, conn: &Connection) -> Result<&Course> {
        if self.course.get().is_none() {
            let course = Course::build(conn)?;
            if course.levels.is_empty() {
                anyhow::bail!("no dictionaries yet; run `kanji import-dict` first");
            }
            let _ = self.course.set(course);
        }
        self.course.get().context("course is missing")
    }
}

pub struct ApiError(StatusCode, String);

impl<E: Into<anyhow::Error>> From<E> for ApiError {
    fn from(e: E) -> Self {
        let e = e.into();
        let internal = e
            .chain()
            .any(|c| c.is::<rusqlite::Error>() || c.is::<serde_json::Error>());
        let status = if internal {
            StatusCode::INTERNAL_SERVER_ERROR
        } else {
            StatusCode::BAD_REQUEST
        };
        ApiError(status, format!("{e:#}"))
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

type Api = Result<Json<Value>, ApiError>;

fn not_found() -> ApiError {
    ApiError(StatusCode::NOT_FOUND, "no such item".into())
}

pub fn router(app: Arc<App>) -> Router {
    let file = |mime: &'static str, body: &'static str| {
        get(move || async move { ([(header::CONTENT_TYPE, mime)], body) })
    };
    Router::new()
        .route(
            "/",
            file(
                "text/html; charset=utf-8",
                include_str!("../static/index.html"),
            ),
        )
        .route(
            "/style.css",
            file(
                "text/css; charset=utf-8",
                include_str!("../static/style.css"),
            ),
        )
        .route(
            "/app.js",
            file(
                "text/javascript; charset=utf-8",
                include_str!("../static/app.js"),
            ),
        )
        .route(
            "/romaji.js",
            file(
                "text/javascript; charset=utf-8",
                include_str!("../static/romaji.js"),
            ),
        )
        .route(
            "/art.js",
            file(
                "text/javascript; charset=utf-8",
                include_str!("../static/art.js"),
            ),
        )
        .route(
            "/stars.js",
            file(
                "text/javascript; charset=utf-8",
                include_str!("../static/stars.js"),
            ),
        )
        .route("/api/summary", get(summary))
        .route("/api/reviews", get(reviews))
        .route("/api/answer", post(answer))
        .route("/api/grade", post(grade))
        .route("/api/undo", post(undo))
        .route("/api/lessons", get(lessons))
        .route("/api/lessons/waiting", get(waiting_lessons))
        .route("/api/lessons/finish", post(finish_lessons))
        .route("/api/items", get(list_items))
        .route("/api/kanji/{kanji}", get(preview_kanji))
        .route(
            "/api/items/{id}",
            get(get_item).patch(edit_item).delete(delete_item),
        )
        .route("/api/items/{id}/synonym", post(add_synonym))
        .route("/api/items/{id}/write", post(write_text))
        .route("/api/clip", get(clip))
        .route("/api/dict/search", get(search))
        .route("/api/add", post(add))
        .route("/api/add-kanji", post(add_kanji))
        .route("/api/levels", get(levels))
        .route("/api/levels/{level}", get(level_detail))
        .route("/api/levels/{level}/open", post(open_level))
        .route("/api/levels/{level}/switch", post(switch_level))
        .route("/api/progress", get(progress))
        .route("/api/settings", get(get_settings).put(put_settings))
        .route(
            "/api/import-wanikani",
            get(import_state).post(import_wanikani),
        )
        .layer(middleware::from_fn_with_state(app.clone(), guard))
        .with_state(app)
}

fn query_key(req: &Request) -> Option<&str> {
    req.uri()
        .query()?
        .split('&')
        .find_map(|p| p.strip_prefix("key="))
}

fn cookie_key(req: &Request) -> Option<&str> {
    req.headers()
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|c| c.trim().strip_prefix("kanji_key="))
}

/// With a key: let in requests that carry it (first in the URL, then as a
/// cookie). Without one: only answer to localhost names, so a web page can't
/// reach the API through a rebound DNS name.
async fn guard(State(app): Shared, req: Request, next: Next) -> Response {
    if let Some(key) = &app.key {
        if query_key(&req) == Some(key) {
            // Drop the key from the address bar once the cookie is set.
            let cookie =
                format!("kanji_key={key}; Path=/; HttpOnly; SameSite=Lax; Max-Age=31536000");
            return (
                StatusCode::SEE_OTHER,
                [
                    (header::LOCATION, "/".to_string()),
                    (header::SET_COOKIE, cookie),
                ],
            )
                .into_response();
        }
        if cookie_key(&req) != Some(key) {
            let msg = "open the full address printed by `kanji serve --lan`, including ?key=";
            return ApiError(StatusCode::UNAUTHORIZED, msg.into()).into_response();
        }
    } else {
        let host = req
            .headers()
            .get(header::HOST)
            .and_then(|h| h.to_str().ok())
            .unwrap_or("");
        let name = host.rsplit_once(':').map_or(host, |(n, _)| n);
        if !matches!(name, "localhost" | "127.0.0.1") {
            return ApiError(
                StatusCode::FORBIDDEN,
                "this server only answers to localhost".into(),
            )
            .into_response();
        }
    }
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'self'; frame-ancestors 'none'"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    res
}

// ---------------------------------------------------------------- settings

/// Name, default, smallest and largest value.
const SETTINGS: [(&str, i64, i64, i64); 5] = [
    ("lesson_batch", 5, 1, 50),
    ("daily_lesson_limit", 20, 0, 1000),
    ("daily_review_limit", 50, 0, 1000),
    ("session_size", 20, 0, 1000),
    ("daily_goal", 150, 10, 5000),
];

fn setting(conn: &Connection, name: &str) -> Result<i64> {
    let default = SETTINGS.iter().find(|s| s.0 == name).map_or(0, |s| s.1);
    Ok(db::get_meta(conn, name)?
        .and_then(|v| v.parse().ok())
        .unwrap_or(default))
}

/// The start of today in local time.
fn midnight(now: i64) -> i64 {
    Local
        .timestamp_opt(now, 0)
        .single()
        .and_then(|t| t.date_naive().and_hms_opt(0, 0, 0))
        .and_then(|t| Local.from_local_datetime(&t).earliest())
        .map_or(now - now.rem_euclid(86400), |t| t.timestamp())
}

/// How many of the due reviews are for today. The rest wait for later days, so
/// a backlog never lands all at once.
///
/// The kanji that complete the constellation of now are few, and always count.
fn reviews_left(conn: &Connection, now: i64, due: i64, first: &[String]) -> Result<i64> {
    let limit = setting(conn, "daily_review_limit")?;
    if limit == 0 {
        return Ok(due);
    }
    let done = items::count(
        conn,
        "SELECT count(*) FROM review_log WHERE at >= ?1",
        [midnight(now)],
    )?;
    let first = items::due_first(conn, now, first)?;
    Ok((limit - done).clamp(0, due).max(first))
}

/// Lessons still allowed today (local time); None means no limit.
fn lessons_left(conn: &Connection, now: i64) -> Result<Option<i64>> {
    let limit = setting(conn, "daily_lesson_limit")?;
    if limit == 0 {
        return Ok(None);
    }
    let done = items::count(
        conn,
        "SELECT count(*) FROM item WHERE started_at >= ?1",
        [midnight(now)],
    )?;
    Ok(Some((limit - done).max(0)))
}

fn settings_json(conn: &Connection) -> Result<Value> {
    let mut out = json!({});
    for (name, ..) in SETTINGS {
        out[name] = json!(setting(conn, name)?);
    }
    Ok(out)
}

async fn get_settings(State(app): Shared) -> Api {
    Ok(Json(settings_json(&app.db())?))
}

async fn put_settings(State(app): Shared, Json(new): Json<HashMap<String, i64>>) -> Api {
    let conn = app.db();
    for (name, value) in &new {
        let known = SETTINGS.iter().find(|s| s.0 == name);
        let (_, _, min, max) = known.with_context(|| format!("unknown setting: {name}"))?;
        if !(min..=max).contains(&value) {
            return Err(anyhow::anyhow!("{name} must be from {min} to {max}").into());
        }
    }
    for (name, value) in &new {
        db::set_meta(&conn, name, &value.to_string())?;
    }
    Ok(Json(settings_json(&conn)?))
}

// ---------------------------------------------------------------- WaniKani

#[derive(Deserialize)]
struct Token {
    token: String,
}

/// Starts the import and answers at once; the page then asks how it goes.
async fn import_wanikani(State(app): Shared, Json(t): Json<Token>) -> Api {
    {
        let mut state = app.import();
        if state.running {
            return Err(anyhow::anyhow!("an import is already running").into());
        }
        *state = ImportState {
            running: true,
            ..Default::default()
        };
    }
    std::thread::spawn(move || {
        let work = || -> Result<Value> {
            let export = wanikani_api::download(&app.wanikani, &t.token, |step| {
                app.import().step = step.into();
            })?;
            let level = export.level;
            let sum = wanikani::save(&mut app.db(), export, db::now())?;
            Ok(json!({
                "level": level,
                "items": sum.created + sum.updated,
                "kept": sum.kept_local,
                "due": sum.due,
            }))
        };
        // A panic must not leave the import "running" for ever.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
            .unwrap_or_else(|_| Err(anyhow::anyhow!("the import stopped unexpectedly")));
        let mut state = app.import();
        *state = ImportState::default();
        match result {
            Ok(done) => state.done = Some(done),
            Err(e) => state.error = Some(format!("{e:#}")),
        }
    });
    Ok(Json(json!({ "running": true })))
}

async fn import_state(State(app): Shared) -> Api {
    Ok(Json(serde_json::to_value(&*app.import())?))
}

// ---------------------------------------------------------------- home

async fn summary(State(app): Shared) -> Api {
    let conn = app.db();
    let now = db::now();
    let mut stages = json!({"lesson":0,"spark":0,"glow":0,"bright":0,"brilliant":0,"gold":0});
    let mut kinds = json!({"component":0,"kanji":0,"vocab":0});
    let mut st = conn.prepare(&format!(
        "SELECT stage, kind, count(*) FROM item WHERE {SHOWN} GROUP BY stage, kind"
    ))?;
    let rows = st.query_map([], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
        ))
    })?;
    for row in rows {
        let (stage, kind, n) = row?;
        for v in [
            &mut stages[srs::stage_name(stage)],
            &mut kinds[kind.as_str()],
        ] {
            *v = json!(v.as_i64().unwrap_or(0) + n);
        }
    }
    let due = items::due_count(&conn, now)?;
    let first = now - now.rem_euclid(3600) + 3600;
    let mut counts = [0i64; 24];
    let mut st = conn.prepare(
        &format!("SELECT available_at FROM item WHERE stage BETWEEN 1 AND 8 AND available_at > ?1 AND available_at <= ?2 AND {SHOWN}"),
    )?;
    for t in st.query_map([now, first + 23 * 3600], |r| r.get::<_, i64>(0))? {
        // Bucket i holds the reviews that arrive up to first + i hours.
        let i = (t? - first + 3599).div_euclid(3600).max(0) as usize;
        counts[i.min(23)] += 1;
    }
    let mut total = due;
    let forecast: Vec<Value> = counts
        .iter()
        .enumerate()
        .map(|(i, n)| {
            total += n;
            json!({"at": first + i as i64 * 3600, "count": n, "total": total})
        })
        .collect();
    let next: Option<i64> = conn.query_row(
        &format!("SELECT min(available_at) FROM item WHERE stage BETWEEN 1 AND 8 AND available_at > ?1 AND {SHOWN}"),
        [now],
        |r| r.get(0),
    )?;
    let (words, kanji, components) = dict::has_dictionaries(&conn)?;
    let lessons = stages["lesson"].as_i64().unwrap_or(0);
    let left = lessons_left(&conn, now)?.map_or(lessons, |l| l.min(lessons));
    let game = game::load(&conn, now)?;
    let (level, first) = match app.course(&conn) {
        Ok(course) => {
            let progress = Progress::load(&conn)?;
            (level_json(course, &progress), progress.wanted(course))
        }
        Err(_) => (Value::Null, Vec::new()),
    };
    Ok(Json(json!({
        "level": level,
        "xp_today": game.xp_today,
        "daily_goal": setting(&conn, "daily_goal")?,
        "streak": game.streak,
        "session_size": setting(&conn, "session_size")?,
        "now": now,
        "due": due,
        "due_today": reviews_left(&conn, now, due, &first)?,
        "lessons": lessons,
        "lessons_left_today": left,
        "next_review_at": next,
        "forecast": forecast,
        "stages": stages,
        "kinds": kinds,
        "wk_level": db::get_meta(&conn, "wk_level")?.and_then(|l| l.parse::<i64>().ok()),
        "dictionaries": {"words": words, "kanji": kanji, "components": components},
    })))
}

// ---------------------------------------------------------------- reviews and lessons

fn views(conn: &Connection, list: Vec<items::Item>) -> Result<Vec<items::ItemView>> {
    list.into_iter().map(|i| items::view(conn, i)).collect()
}

#[derive(Deserialize)]
struct ReviewQuery {
    /// Go on after today's share is done.
    #[serde(default)]
    more: bool,
}

async fn reviews(State(app): Shared, Query(q): Query<ReviewQuery>) -> Api {
    let conn = app.db();
    let now = db::now();
    let size = setting(&conn, "session_size")?;
    let total = items::due_count(&conn, now)?;
    let first = match app.course(&conn) {
        Ok(course) => Progress::load(&conn)?.wanted(course),
        Err(_) => Vec::new(),
    };
    let open = if q.more {
        total
    } else {
        reviews_left(&conn, now, total, &first)?
    };
    let round = if size > 0 { size.min(open) } else { open };
    let list = views(&conn, items::due(&conn, now, Some(round), &first)?)?;
    Ok(Json(json!({ "total": total, "items": list })))
}

#[derive(Deserialize)]
struct Answer {
    id: i64,
    part: String,
    answer: String,
}

async fn answer(State(app): Shared, Json(a): Json<Answer>) -> Api {
    let conn = app.db();
    let item = items::get(&conn, a.id)?.ok_or_else(not_found)?;
    let (verdict, accepted) = match a.part.as_str() {
        "meaning" => (meaning::check(&conn, &item, &a.answer)?, item.meanings),
        "reading" => (srs::check_reading(&a.answer, &item.readings), item.readings),
        _ => return Err(anyhow::anyhow!("part must be meaning or reading").into()),
    };
    Ok(Json(json!({ "verdict": verdict, "accepted": accepted })))
}

fn claude(app: &App) -> Result<Llm, ApiError> {
    app.llm.clone().ok_or_else(|| {
        let text = "your Mac writes this with Claude; it arrives with the next sync";
        ApiError(StatusCode::NOT_IMPLEMENTED, text.into())
    })
}

/// Claude's trouble is not the caller's fault.
fn upstream(e: anyhow::Error) -> ApiError {
    ApiError(StatusCode::BAD_GATEWAY, format!("{e:#}"))
}

#[derive(Deserialize)]
struct Say {
    say: String,
}

async fn clip(State(app): Shared, Query(q): Query<Say>) -> Result<Response, ApiError> {
    match voice::clip(&app.db(), &q.say)? {
        Some(audio) => Ok(([(header::CONTENT_TYPE, "audio/aac")], audio).into_response()),
        None => Err(ApiError(StatusCode::NOT_FOUND, "no clip".into())),
    }
}

async fn write_text(State(app): Shared, Path(id): Path<i64>) -> Api {
    let llm = claude(&app)?;
    let brief = {
        let conn = app.db();
        llm::brief(&conn, &items::get(&conn, id)?.ok_or_else(not_found)?, true)?
    };
    let job = move || -> Result<_> {
        let mut last = anyhow::anyhow!("no text");
        for _ in 0..2 {
            match llm::write(&llm, std::slice::from_ref(&brief))?.pop() {
                Some(Ok(draft)) => return Ok((brief, draft)),
                Some(Err(e)) => last = e,
                None => {}
            }
        }
        Err(last)
    };
    let (brief, draft) = tokio::task::spawn_blocking(job).await?.map_err(upstream)?;
    let conn = app.db();
    llm::save(&conn, &brief, &draft)?;
    item_json(&conn, items::get(&conn, id)?)
}

#[derive(Deserialize)]
struct Grade {
    id: i64,
    meaning_wrong: i64,
    reading_wrong: i64,
}

async fn grade(State(app): Shared, Json(g): Json<Grade>) -> Api {
    let mut conn = app.db();
    let now = db::now();
    // Only a kanji reaching glow can pass a level or open new words.
    let course = app.course(&conn).ok();
    let kanji = items::get(&conn, g.id)?.filter(|i| i.kind == "kanji");
    let level = course
        .zip(kanji)
        .and_then(|(c, i)| c.level_of(&i.characters));
    let passed = |conn: &Connection| -> Result<bool> {
        Ok(match course.zip(level) {
            Some((c, l)) => Progress::load(conn)?.status(c, l).passed,
            None => false,
        })
    };
    let before = passed(&conn)?;
    let Some(done) = items::grade(&mut conn, g.id, g.meaning_wrong, g.reading_wrong, now)? else {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "this item isn't due for review".into(),
        ));
    };
    let mut out = serde_json::to_value(&done)?;
    let clean = done.to_stage > done.from_stage;
    out["xp"] = json!(if clean {
        game::XP_CLEAN
    } else {
        game::XP_MISSED
    });
    out["unlocked"] = json!([]);
    out["level_passed"] = Value::Null;
    if let (Some(course), Some(level), true) =
        (course, level, done.from_stage < 5 && done.to_stage >= 5)
    {
        out["unlocked"] = json!(course::unlock_words(&mut conn, course, now)?);
        if !before && passed(&conn)? {
            out["level_passed"] = json!({ "level": level + 1, "name": course.figure(level).0 });
        }
    }
    Ok(Json(out))
}

#[derive(Deserialize)]
struct Undo {
    log_id: i64,
}

async fn undo(State(app): Shared, Json(u): Json<Undo>) -> Api {
    let mut conn = app.db();
    match items::undo(&mut conn, u.log_id)? {
        Some(item) => Ok(Json(json!({ "item": items::view(&conn, item)? }))),
        None => Err(ApiError(
            StatusCode::CONFLICT,
            "this review can't be undone any more".into(),
        )),
    }
}

#[derive(Deserialize)]
struct LessonQuery {
    /// Picked by hand, with commas between them; empty for the next batch.
    #[serde(default)]
    ids: String,
}

/// Everything that waits, in the order it is taught.
fn lesson_queue(app: &App, conn: &Connection) -> Result<Vec<items::Item>> {
    let mut list = items::lessons(conn, -1)?;
    if let Ok(course) = app.course(conn) {
        Progress::load(conn)?.sort_lessons(course, &mut list);
    }
    Ok(list)
}

/// The picker: waiting items by constellation, the one of now first.
async fn waiting_lessons(State(app): Shared) -> Api {
    let conn = app.db();
    let list = lesson_queue(&app, &conn)?;
    let left = lessons_left(&conn, db::now())?.map_or(list.len(), |l| list.len().min(l as usize));
    let batch = setting(&conn, "lesson_batch")? as usize;
    let next: Vec<i64> = list.iter().take(batch.min(left)).map(|i| i.id).collect();
    let course = app.course(&conn).ok();
    let now = match course {
        Some(c) => Progress::load(&conn)?.current(c).map(|s| s.level - 1),
        None => None,
    };
    let mut groups: BTreeMap<_, Vec<Value>> = BTreeMap::new();
    for i in &list {
        let level = course.and_then(|c| c.level_of_item(i));
        // Then the levels in order, and last what belongs to none.
        let key = (level.is_none(), level != now, level);
        groups.entry(key).or_default().push(json!({
            "id": i.id, "kind": i.kind, "characters": i.characters,
            "reading": i.reading, "meaning": i.meanings.first(),
        }));
    }
    let groups: Vec<Value> = groups
        .into_iter()
        .map(|((_, _, level), items)| {
            let name = level.zip(course).map(|(l, c)| c.figure(l));
            json!({
                "level": level.map(|l| l + 1), "name": name.map(|n| n.0),
                "name_ja": name.map(|n| n.1), "current": level.is_some() && level == now,
                "items": items,
            })
        })
        .collect();
    Ok(Json(
        json!({ "groups": groups, "next": next, "waiting": list.len(), "left_today": left,
                "batch_size": batch }),
    ))
}

async fn lessons(State(app): Shared, Query(q): Query<LessonQuery>) -> Api {
    let conn = app.db();
    let waiting = items::count(
        &conn,
        &format!("SELECT count(*) FROM item WHERE stage = 0 AND {SHOWN}"),
        [],
    )?;
    let left = lessons_left(&conn, db::now())?.map_or(waiting, |l| l.min(waiting));
    let batch = setting(&conn, "lesson_batch")?;
    let mut list = lesson_queue(&app, &conn)?;
    let picked: Vec<i64> = q.ids.split(',').filter_map(|i| i.parse().ok()).collect();
    let size = if picked.is_empty() {
        batch.min(left)
    } else {
        // The daily limit is a goal, not a lock: a pick by hand may go past it.
        list.retain(|i| picked.contains(&i.id));
        picked.len() as i64
    };
    list.truncate(size.max(0) as usize);
    let list = views(&conn, list)?;
    Ok(Json(
        json!({ "items": list, "waiting": waiting, "left_today": left, "batch_size": batch }),
    ))
}

#[derive(Deserialize)]
struct Ids {
    ids: Vec<i64>,
}

async fn finish_lessons(State(app): Shared, Json(b): Json<Ids>) -> Api {
    let n = items::finish_lessons(&mut app.db(), &b.ids, db::now())?;
    Ok(Json(json!({ "finished": n })))
}

// ---------------------------------------------------------------- levels and progress

/// The level of now (see `Progress::current`), or null once every level is passed.
fn level_json(course: &Course, progress: &Progress) -> Value {
    let Some(status) = progress.current(course) else {
        return Value::Null;
    };
    let tier = &TIERS[course.levels[status.level - 1].tier];
    json!({ "status": status, "difficulty": tier.difficulty, "of": course.levels.len() })
}

async fn levels(State(app): Shared) -> Api {
    let conn = app.db();
    let course = app.course(&conn)?;
    let progress = Progress::load(&conn)?;
    let mut tiers = Vec::new();
    for (t, tier) in TIERS.iter().enumerate() {
        let levels: Vec<Value> = (0..course.levels.len())
            .filter(|i| course.levels[*i].tier == t)
            .map(|i| {
                let kanji = course.levels[i].kanji.iter();
                let stages: Vec<_> = kanji.map(|k| progress.kanji(k).map(|k| k.stage)).collect();
                json!({ "status": progress.status(course, i), "stages": stages })
            })
            .collect();
        tiers.push(json!({
            "name": tier.name, "difficulty": tier.difficulty,
            "about": tier.about, "levels": levels,
        }));
    }
    Ok(Json(
        json!({ "tiers": tiers, "current": progress.current(course).map(|s| s.level) }),
    ))
}

async fn level_detail(State(app): Shared, Path(level): Path<usize>) -> Api {
    let conn = app.db();
    let course = app.course(&conn)?;
    let index = level.wrapping_sub(1);
    let Some(l) = course.levels.get(index) else {
        return Err(ApiError(StatusCode::NOT_FOUND, "no such level".into()));
    };
    let progress = Progress::load(&conn)?;
    let mut kanji = Vec::new();
    for k in &l.kanji {
        let meanings = dict::kanji_info(&conn, k)?
            .map(|i| i.meanings)
            .unwrap_or_default();
        let known = progress.kanji(k);
        kanji.push(json!({
            "characters": k, "meaning": meanings.first(),
            "id": known.map(|k| k.id), "stage": known.map(|k| k.stage),
        }));
    }
    let mut words = Vec::new();
    for w in &l.words {
        let known = progress.word(&w.word);
        words.push(json!({
            "characters": w.word, "reading": w.reading, "meaning": w.meaning,
            "id": known.map(|k| k.id), "stage": known.map(|k| k.stage),
        }));
    }
    // How much of the whole JLPT group is at glow or higher.
    let group = course.group(index);
    let names = |words: bool| -> Vec<&str> {
        let levels = group.iter().map(|i| &course.levels[*i]);
        if words {
            levels
                .flat_map(|l| l.words.iter().map(|w| w.word.as_str()))
                .collect()
        } else {
            levels
                .flat_map(|l| l.kanji.iter().map(String::as_str))
                .collect()
        }
    };
    let (all_kanji, all_words) = (names(false), names(true));
    let known_kanji = all_kanji
        .iter()
        .filter(|k| progress.kanji(k).is_some_and(|k| k.passed));
    let known_words = all_words
        .iter()
        .filter(|w| progress.word(w).is_some_and(|w| w.passed));
    let tier = &TIERS[l.tier];
    Ok(Json(json!({
        "status": progress.status(course, index), "tier": tier.name, "difficulty": tier.difficulty,
        "of": course.levels.len(), "kanji": kanji, "words": words,
        "current": progress.current(course).is_some_and(|s| s.level == level),
        "place": group.iter().position(|i| *i == index).map(|i| i + 1),
        "group": {
            "levels": group.len(),
            "kanji": [known_kanji.count(), all_kanji.len()],
            "words": [known_words.count(), all_words.len()],
        },
    })))
}

async fn open_level(State(app): Shared, Path(level): Path<usize>) -> Api {
    let mut conn = app.db();
    let course = app.course(&conn)?;
    let (kanji, words) = course::open(&mut conn, course, level.wrapping_sub(1), db::now())?;
    Ok(Json(json!({ "kanji": kanji, "words": words })))
}

async fn switch_level(State(app): Shared, Path(level): Path<usize>) -> Api {
    let mut conn = app.db();
    let course = app.course(&conn)?;
    course::switch(&mut conn, course, level.wrapping_sub(1), db::now())?;
    Ok(Json(json!({ "level": level })))
}

async fn progress(State(app): Shared) -> Api {
    let conn = app.db();
    let course = app.course(&conn)?;
    let game = game::load(&conn, db::now())?;
    let badges = game::badges(&conn, course, &Progress::load(&conn)?, &game)?;
    let trouble = views(&conn, items::trouble(&conn, 10)?)?;
    Ok(Json(json!({
        "badges": badges, "trouble": trouble, "game": game,
        "daily_goal": setting(&conn, "daily_goal")?,
    })))
}

// ---------------------------------------------------------------- items

#[derive(Deserialize)]
#[serde(default)]
struct ListQuery {
    q: String,
    kind: String,
    stage: String,
    jlpt: String,
    offset: i64,
    limit: i64,
}

impl Default for ListQuery {
    fn default() -> Self {
        ListQuery {
            q: String::new(),
            kind: String::new(),
            stage: String::new(),
            jlpt: String::new(),
            offset: 0,
            limit: 50,
        }
    }
}

/// The stage filter for kanji of the course that aren't items yet.
const UNOPENED: &str = "unopened";

/// Those kanji in the order of the course, as far as they match the filter.
fn unopened(conn: &Connection, course: &Course, p: &ListQuery) -> Result<Vec<Value>> {
    let asked =
        matches!(p.stage.as_str(), "" | UNOPENED) && matches!(p.kind.as_str(), "" | "kanji");
    if !asked {
        return Ok(Vec::new());
    }
    let progress = Progress::load(conn)?;
    let q = p.q.trim().to_lowercase();
    let mut out = Vec::new();
    for (index, level) in course.levels.iter().enumerate() {
        for k in &level.kanji {
            let jlpt = course::JLPT[course::jlpt(k)];
            if progress.kanji(k).is_some() || !(p.jlpt.is_empty() || p.jlpt == jlpt) {
                continue;
            }
            let Some(info) = dict::kanji_info(conn, k)? else {
                continue;
            };
            let readings = info.accepted_readings();
            let mut names = info.meanings.iter().map(|m| m.to_lowercase());
            let found = q.contains(k.as_str())
                || names.any(|m| m.contains(&q))
                || readings.iter().any(|r| r.contains(&q));
            if found {
                out.push(json!({
                    "kind": "kanji", "characters": k, "meanings": info.meanings, "jlpt": jlpt,
                    "level": index + 1, "constellation": course.figure(index).0,
                }));
            }
        }
    }
    Ok(out)
}

async fn preview_kanji(State(app): Shared, Path(kanji): Path<String>) -> Api {
    let conn = app.db();
    let course = app.course(&conn)?;
    let level = course.level_of(&kanji).ok_or_else(not_found)?;
    let id = items::find(&conn, "kanji", &kanji, "")?.map(|i| i.id);
    let item = items::preview(&conn, &kanji)?.ok_or_else(not_found)?;
    Ok(Json(json!({
        "item": item, "id": id, "level": level + 1, "constellation": course.figure(level).0,
        "theme": course.levels[level].theme,
    })))
}

async fn list_items(State(app): Shared, Query(p): Query<ListQuery>) -> Api {
    let conn = app.db();
    let filter = Filter {
        q: &p.q,
        kind: &p.kind,
        stage: &p.stage,
        jlpt: &p.jlpt,
        offset: p.offset,
        limit: p.limit,
    };
    let (list, total) = match p.stage.as_str() {
        UNOPENED => (Vec::new(), 0),
        _ => items::list(&conn, &filter)?,
    };
    // They come after the items, on the same pages.
    let rest = unopened(&conn, app.course(&conn)?, &p)?;
    let waiting = rest.len();
    let limit = p.limit.clamp(1, 200) as usize;
    let skip = (p.offset.max(0) - total).max(0) as usize;
    let room = limit - list.len();
    let rest: Vec<Value> = rest.into_iter().skip(skip).take(room).collect();
    Ok(Json(json!({
        "items": views(&conn, list)?, "total": total, "unopened": rest, "unopened_total": waiting,
    })))
}

fn item_json(conn: &Connection, item: Option<items::Item>) -> Api {
    let item = item.ok_or_else(not_found)?;
    Ok(Json(serde_json::to_value(items::view(conn, item)?)?))
}

async fn get_item(State(app): Shared, Path(id): Path<i64>) -> Api {
    let conn = app.db();
    item_json(&conn, items::get(&conn, id)?)
}

async fn edit_item(State(app): Shared, Path(id): Path<i64>, Json(e): Json<Edit>) -> Api {
    let conn = app.db();
    item_json(&conn, items::edit(&conn, id, e)?)
}

async fn delete_item(State(app): Shared, Path(id): Path<i64>) -> Api {
    if !items::delete(&app.db(), id)? {
        return Err(not_found());
    }
    Ok(Json(json!({ "deleted": true })))
}

#[derive(Deserialize)]
struct Synonym {
    meaning: String,
}

async fn add_synonym(State(app): Shared, Path(id): Path<i64>, Json(s): Json<Synonym>) -> Api {
    let conn = app.db();
    let mut meanings = items::get(&conn, id)?.ok_or_else(not_found)?.meanings;
    meanings.push(s.meaning);
    item_json(
        &conn,
        items::edit(
            &conn,
            id,
            Edit {
                meanings: Some(meanings),
                ..Edit::default()
            },
        )?,
    )
}

// ---------------------------------------------------------------- adding

#[derive(Deserialize)]
struct SearchQuery {
    #[serde(default)]
    q: String,
}

async fn search(State(app): Shared, Query(p): Query<SearchQuery>) -> Api {
    let conn = app.db();
    let q = p.q.trim();
    let mut entries = Vec::new();
    for hit in dict::search(&conn, q, 30)? {
        let e = hit.entry;
        let mut forms = e.k.clone();
        forms.extend(e.r.iter().map(|r| r.t.clone()));
        let Some(word) = forms.iter().find(|f| *f == q).or(forms.first()).cloned() else {
            continue;
        };
        let readings = e.readings_for(&word);
        let reading = readings.first().cloned().unwrap_or_default();
        let item_id = items::find(&conn, "vocab", &word, &reading)?.map(|i| i.id);
        entries.push(json!({
            "seq": e.seq,
            "ruby": items::ruby(&word, &reading),
            "word": word,
            "reading": reading,
            "forms": forms,
            "readings": readings,
            "senses": e.s,
            "common": hit.common,
            "item_id": item_id,
        }));
    }
    Ok(Json(json!({ "entries": entries })))
}

#[derive(Deserialize)]
struct Add {
    seq: i64,
    word: String,
    reading: String,
    #[serde(default)]
    context: String,
}

async fn add(State(app): Shared, Json(a): Json<Add>) -> Api {
    let conn = app.db();
    let entry = dict::entry(&conn, a.seq)?.context("no such dictionary entry")?;
    let (item, created) = items::add_vocab(
        &conn,
        &entry,
        &a.word,
        &a.reading,
        a.context.trim(),
        db::now(),
    )?;
    let mut kanji = Vec::new();
    for k in items::kanji_in(&item.characters) {
        let Some(info) = dict::kanji_info(&conn, &k)? else {
            continue;
        };
        let mut components = Vec::new();
        for c in dict::components(&conn, &k)? {
            let have = items::find(&conn, "component", &c, "")?.is_some();
            components.push(json!({ "characters": c, "have": have }));
        }
        kanji.push(json!({
            "characters": k,
            "meanings": info.meanings,
            "have": items::find(&conn, "kanji", &k, "")?.is_some(),
            "components": components,
        }));
    }
    Ok(Json(
        json!({ "item": items::view(&conn, item)?, "created": created, "kanji": kanji }),
    ))
}

#[derive(Deserialize)]
struct AddKanji {
    kanji: Vec<String>,
    #[serde(default)]
    components: bool,
}

async fn add_kanji(State(app): Shared, Json(a): Json<AddKanji>) -> Api {
    let mut conn = app.db();
    let added = items::add_kanji(&mut conn, &a.kanji, a.components, db::now())?;
    let created = added.iter().filter(|(_, new)| *new).count();
    let existing = added.len() - created;
    let list = views(&conn, added.into_iter().map(|(i, _)| i).collect())?;
    Ok(Json(
        json!({ "items": list, "created": created, "existing": existing }),
    ))
}

// ---------------------------------------------------------------- running

/// The LAN key is kept in the database so a phone stays signed in.
fn lan_key(conn: &Connection, renew: bool) -> Result<String> {
    if !renew {
        if let Some(k) = db::get_meta(conn, "lan_key")? {
            return Ok(k);
        }
    }
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("no random numbers: {e}"))?;
    let key: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    db::set_meta(conn, "lan_key", &key)?;
    Ok(key)
}

/// This computer's address on the local network. Connecting a UDP socket
/// sends nothing; it only makes the system choose a route.
fn lan_ip() -> Option<IpAddr> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    s.local_addr().ok().map(|a| a.ip())
}

pub async fn serve(conn: Connection, port: u16, lan: bool, new_key: bool) -> Result<()> {
    let named = components::fill_missing(&conn)?;
    if named > 0 {
        println!("named {named} components that had no meaning");
    }
    let key = if lan {
        Some(lan_key(&conn, new_key)?)
    } else {
        None
    };
    let ip = if lan {
        Ipv4Addr::UNSPECIFIED
    } else {
        Ipv4Addr::LOCALHOST
    };
    let listener = tokio::net::TcpListener::bind(SocketAddr::from((ip, port)))
        .await
        .with_context(|| format!("can't listen on port {port} (is the app already running?)"))?;
    let port = listener.local_addr()?.port();
    match &key {
        Some(k) => {
            println!("on this Mac:   http://127.0.0.1:{port}/?key={k}");
            match lan_ip() {
                Some(ip) => println!("on your phone: http://{ip}:{port}/?key={k}"),
                None => println!("no local network found; connect to Wi-Fi and start again"),
            }
        }
        None => println!("open http://127.0.0.1:{port}/"),
    }
    println!("press Ctrl-C to stop");
    axum::serve(listener, router(App::new(conn, key, Llm::find()))).await?;
    Ok(())
}
