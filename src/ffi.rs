//! What the Mac and iPhone apps call. The apps hand every page and API
//! request straight to the router, so nothing listens on a port.
//!
//! Pointers come from Swift: strings are UTF-8 with a zero at the end, and
//! every `Reply` must go back to `kanji_free`.

use crate::server::{self, App};
use crate::{db, idiom, llm, scene, sync, voice};
use anyhow::{Context, Result};
use axum::body::{to_bytes, Body};
use axum::http::{header, Request};
use axum::Router;
use std::ffi::{c_char, CStr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tower::ServiceExt;

pub struct Core {
    app: Arc<App>,
    router: Router,
    runtime: tokio::runtime::Runtime,
    path: PathBuf,
    writing: AtomicBool,
}

#[repr(C)]
pub struct Reply {
    /// HTTP status for a request; 200 or 500 for the other calls.
    status: u16,
    /// Sync: something changed on this device.
    changed: bool,
    data: *mut u8,
    len: usize,
    /// Content type, zero-terminated, or null.
    mime: *mut c_char,
}

fn reply(status: u16, changed: bool, body: Vec<u8>, mime: Option<String>) -> Reply {
    let body = Box::leak(body.into_boxed_slice());
    let mime = mime.and_then(|m| std::ffi::CString::new(m).ok());
    Reply {
        status,
        changed,
        data: body.as_mut_ptr(),
        len: body.len(),
        mime: mime.map_or(std::ptr::null_mut(), |m| m.into_raw()),
    }
}

fn answer(result: Result<(String, bool)>) -> Reply {
    match result {
        Ok((text, changed)) => reply(200, changed, text.into_bytes(), None),
        Err(e) => reply(500, false, format!("{e:#}").into_bytes(), None),
    }
}

unsafe fn text<'a>(p: *const c_char) -> &'a str {
    if p.is_null() {
        return "";
    }
    CStr::from_ptr(p).to_str().unwrap_or("")
}

unsafe fn bytes<'a>(data: *const u8, len: usize) -> &'a [u8] {
    if data.is_null() || len == 0 {
        return &[];
    }
    std::slice::from_raw_parts(data, len)
}

impl Core {
    /// Status, content type and body of the answer to one request.
    pub(crate) fn request(
        &self,
        method: &str,
        path: &str,
        body: Vec<u8>,
    ) -> (u16, Option<String>, Vec<u8>) {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, "localhost")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body));
        let Ok(request) = request else {
            return (400, None, b"bad request".to_vec());
        };
        self.runtime.block_on(async {
            let response = match self.router.clone().oneshot(request).await {
                Ok(r) => r,
                Err(never) => match never {},
            };
            let status = response.status().as_u16();
            let mime = response
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .map(String::from);
            match to_bytes(response.into_body(), usize::MAX).await {
                Ok(b) => (status, mime, b.to_vec()),
                Err(_) => (500, None, Vec::new()),
            }
        })
    }
}

pub(crate) fn open(path: &Path, seed: &Path) -> Result<Core> {
    if !path.exists() && seed.is_file() {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // Copy under another name first, so a cut-off copy is never opened.
        let part = path.with_extension("part");
        std::fs::copy(seed, &part).context("copying the dictionaries")?;
        std::fs::rename(&part, path)?;
    }
    let conn = db::open(path)?;
    crate::components::fill_missing(&conn)?;
    let app = App::new(conn, None, llm::Llm::find());
    Ok(Core {
        router: server::router(app.clone()),
        app,
        runtime: tokio::runtime::Runtime::new()?,
        path: path.into(),
        writing: AtomicBool::new(false),
    })
}

/// Open the database at `path`, starting from `seed` (dictionaries only) if
/// there is none. Returns null and fills `error` if that fails.
///
/// # Safety
/// `path` and `seed` are zero-terminated strings; `error` is a valid pointer.
#[no_mangle]
pub unsafe extern "C" fn kanji_open(
    path: *const c_char,
    seed: *const c_char,
    error: *mut Reply,
) -> *mut Core {
    match open(Path::new(text(path)), Path::new(text(seed))) {
        Ok(core) => Box::into_raw(Box::new(core)),
        Err(e) => {
            error.write(answer(Err(e)));
            std::ptr::null_mut()
        }
    }
}

/// One request, such as GET "/api/summary". Waits for the answer, so call it
/// from a background thread. Several may run at once.
///
/// # Safety
/// `core` comes from `kanji_open`; `body` points to `len` bytes.
#[no_mangle]
pub unsafe extern "C" fn kanji_request(
    core: *const Core,
    method: *const c_char,
    path: *const c_char,
    body: *const u8,
    len: usize,
) -> Reply {
    let (status, mime, data) = (*core).request(text(method), text(path), bytes(body, len).to_vec());
    reply(status, false, data, mime)
}

/// Sync, step by step. 0: write hello. 1: write our state. 2: answer the
/// message. 3: take in a reply; the text is "more" if step 1 must follow, or
/// step 4 again. 4: ask for speech clips.
///
/// # Safety
/// `core` comes from `kanji_open`; `message` points to `len` bytes.
#[no_mangle]
pub unsafe extern "C" fn kanji_sync(
    core: *const Core,
    step: i32,
    message: *const u8,
    len: usize,
) -> Reply {
    let core = &*core;
    let message = std::str::from_utf8(bytes(message, len)).unwrap_or("");
    let mut conn = core.app.db();
    answer(match step {
        0 => sync::hello(&conn).map(|t| (t, false)),
        1 => sync::state(&conn).map(|t| (t, false)),
        4 => sync::clips(&conn).map(|t| (t, false)),
        2 => sync::answer(&mut conn, message),
        _ => sync::finish(&mut conn, message).map(|r| match r {
            Some(changed) => (String::new(), changed),
            None => ("more".into(), false),
        }),
    })
}

/// Have Claude write text for up to `limit` items that have none, then make
/// missing speech clips. Waits, so call it from a background thread. Returns
/// how many texts were written: 0 without the `claude` command, or while
/// another call is busy.
///
/// # Safety
/// `core` comes from `kanji_open`.
#[no_mangle]
pub unsafe extern "C" fn kanji_write_missing(core: *const Core, limit: i64) -> usize {
    let core = &*core;
    if core.writing.swap(true, Ordering::SeqCst) {
        return 0;
    }
    // Its own connection, so the app stays quick meanwhile.
    let done = db::open(&core.path).and_then(|conn| {
        let texts = llm::Llm::find().map(|llm| llm::write_all(&conn, &llm, limit, 2));
        if let Some(llm) = llm::Llm::find() {
            // No scene is no reason to skip the speech.
            let _ = scene::draw(&conn, &llm, limit.max(0) as usize, 2, "", false);
            let _ = idiom::fill(&conn, &llm, limit.max(0) as usize, 2);
        }
        voice::fill(&conn, 500, 1, |_| ())?;
        texts.transpose()
    });
    core.writing.store(false, Ordering::SeqCst);
    done.ok().flatten().map_or(0, |(n, _)| n)
}

/// # Safety
/// `r` comes from one of the calls above and is freed once.
#[no_mangle]
pub unsafe extern "C" fn kanji_free(r: Reply) {
    if !r.data.is_null() {
        drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(
            r.data, r.len,
        )));
    }
    if !r.mime.is_null() {
        drop(std::ffi::CString::from_raw(r.mime));
    }
}
