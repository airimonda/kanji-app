//! Personal kanji and vocabulary SRS. See CLAUDE.md for the plan.
pub mod anchors;
#[cfg(target_os = "android")]
mod android;
pub mod components;
pub mod course;
pub mod db;
pub mod dict;
pub mod ffi;
pub mod game;
pub mod idiom;
pub mod items;
pub mod kana;
pub mod koohii;
pub mod llm;
pub mod lore;
pub mod meaning;
pub mod scene;
pub mod server;
pub mod srs;
pub mod sync;
pub mod voice;
pub mod wanikani;
pub mod wanikani_api;
