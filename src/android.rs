//! What the Android app calls (`native/Android/src/.../Core.java`).

use crate::ffi::{self, Core};
use anyhow::{Context, Result};
use jni::objects::{JByteArray, JClass, JObject, JString, JValue};
use jni::sys::{jlong, jobject};
use jni::JNIEnv;
use std::path::Path;

/// Open the database at `path`. It is never closed: the app keeps it until
/// its process ends. Throws an IOException if it can't be opened.
#[no_mangle]
pub extern "system" fn Java_io_github_airimonda_kanjisky_Core_open(
    mut env: JNIEnv,
    _: JClass,
    path: JString,
) -> jlong {
    let core = env
        .get_string(&path)
        .context("bad path")
        .and_then(|p| ffi::open(Path::new(&String::from(p)), Path::new("")));
    match core {
        Ok(core) => Box::into_raw(Box::new(core)) as jlong,
        Err(e) => {
            let _ = env.throw_new("java/io/IOException", format!("{e:#}"));
            0
        }
    }
}

fn request<'a>(
    env: &mut JNIEnv<'a>,
    core: &Core,
    method: &JString,
    path: &JString,
    body: &JByteArray,
) -> Result<JObject<'a>> {
    let method: String = env.get_string(method)?.into();
    let path: String = env.get_string(path)?.into();
    let body = env.convert_byte_array(body)?;
    let (status, mime, data) = core.request(&method, &path, body);
    let mime = env.new_string(mime.as_deref().unwrap_or("application/octet-stream"))?;
    let data = env.byte_array_from_slice(&data)?;
    Ok(env.new_object(
        "io/github/airimonda/kanjisky/Core$Reply",
        "(ILjava/lang/String;[B)V",
        &[
            JValue::Int(status.into()),
            JValue::Object(&mime),
            JValue::Object(&data),
        ],
    )?)
}

/// One request, such as GET "/api/summary". Several may run at once.
///
/// # Safety
/// `core` comes from `open`.
#[no_mangle]
pub unsafe extern "system" fn Java_io_github_airimonda_kanjisky_Core_request(
    mut env: JNIEnv,
    _: JClass,
    core: jlong,
    method: JString,
    path: JString,
    body: JByteArray,
) -> jobject {
    let core = &*(core as *const Core);
    match request(&mut env, core, &method, &path, &body) {
        Ok(reply) => reply.into_raw(),
        Err(e) => {
            // Does nothing if Java already has an exception waiting.
            let _ = env.throw_new("java/lang/IllegalStateException", format!("{e:#}"));
            std::ptr::null_mut()
        }
    }
}
