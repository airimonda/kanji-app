//! Read the user's own progress from their WaniKani account (API v2), the
//! same data as `export/export_wanikani.py`. Of the subjects only the id, type,
//! level, characters and readings are kept. The token is used for these
//! requests and never saved or logged.

use crate::wanikani::{Export, Subject, SubjectReading};
use anyhow::{bail, Context, Result};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use std::time::Duration;
use ureq::Agent;

pub const API: &str = "https://api.wanikani.com/v2/";

/// A page of subjects is a few MB.
const MAX_PAGE: u64 = 64 << 20;
const TRIES: u64 = 6;

#[derive(Deserialize)]
struct Page<T> {
    data: Vec<T>,
    pages: Pages,
}

#[derive(Deserialize)]
struct Pages {
    next_url: Option<String>,
}

#[derive(Deserialize)]
struct User {
    data: UserData,
}

#[derive(Deserialize)]
struct UserData {
    level: Option<i64>,
}

#[derive(Deserialize)]
struct ApiSubject {
    id: i64,
    object: String,
    data: ApiSubjectData,
}

#[derive(Deserialize)]
struct ApiSubjectData {
    level: Option<i64>,
    characters: Option<String>,
    #[serde(default)]
    readings: Vec<SubjectReading>,
}

struct Client<'a> {
    agent: Agent,
    base: &'a str,
    token: &'a str,
}

impl Client<'_> {
    fn get<T: DeserializeOwned>(&self, url: &str) -> Result<T> {
        // The token must never go anywhere else.
        if !url.starts_with(self.base) {
            bail!("WaniKani sent an unexpected address");
        }
        for attempt in 1..=TRIES {
            let sent = self
                .agent
                .get(url)
                .header("Authorization", format!("Bearer {}", self.token))
                .header("Wanikani-Revision", "20170710")
                .header("User-Agent", "kanji-app-export/1.0")
                .call();
            let mut res = match sent {
                Ok(res) => res,
                Err(_) if attempt < TRIES => {
                    std::thread::sleep(Duration::from_secs(attempt));
                    continue;
                }
                Err(e) => return Err(e).context("can't reach WaniKani; check your connection"),
            };
            match res.status().as_u16() {
                200 => {
                    let body = res.body_mut().with_config().limit(MAX_PAGE);
                    return body.read_json().context("WaniKani's reply was cut off");
                }
                401 => bail!("WaniKani doesn't accept this token. Copy it again and retry."),
                // 60 requests a minute; the header says when the next minute starts.
                429 => {
                    let reset = res
                        .headers()
                        .get("RateLimit-Reset")
                        .and_then(|v| v.to_str().ok()?.parse::<i64>().ok());
                    let wait = reset.map_or(10, |t| t - crate::db::now() + 1);
                    std::thread::sleep(Duration::from_secs(wait.clamp(1, 65) as u64));
                }
                500.. => std::thread::sleep(Duration::from_secs(attempt)),
                status => bail!("WaniKani refused the request (HTTP {status})"),
            }
        }
        bail!("WaniKani is busy; try again in a few minutes")
    }

    fn all<T: DeserializeOwned>(&self, name: &str) -> Result<Vec<T>> {
        let mut list = Vec::new();
        let mut next = Some(format!("{}{name}", self.base));
        while let Some(url) = next {
            let page: Page<T> = self.get(&url).with_context(|| format!("reading {name}"))?;
            list.extend(page.data);
            next = page.pages.next_url;
        }
        Ok(list)
    }
}

/// Download everything; `step` is told what is being read. Takes up to a few
/// minutes, so don't hold the database lock.
pub(crate) fn download(base: &str, token: &str, step: impl Fn(&str)) -> Result<Export> {
    let token = token.trim();
    if token.is_empty() || !token.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        bail!("That doesn't look like a WaniKani API token.");
    }
    let agent = Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(90)))
        .build()
        .into();
    let client = Client { agent, base, token };
    step("your account");
    let user: User = client.get(&format!("{base}user"))?;
    step("your reviews");
    let assignments = client.all("assignments")?;
    step("your scores");
    let stats = client.all("review_statistics")?;
    step("your notes");
    let materials = client.all("study_materials")?;
    let levels: Vec<serde_json::Value> = client.all("level_progressions")?;
    step("the list of items");
    let subjects = client.all::<ApiSubject>("subjects")?;
    Ok(Export {
        exported_at: chrono::Utc::now().to_rfc3339(),
        level: user.data.level,
        assignments,
        stats,
        materials,
        subjects: subjects
            .into_iter()
            .map(|s| Subject {
                id: s.id,
                object: s.object,
                level: s.data.level,
                characters: s.data.characters,
                readings: s.data.readings,
            })
            .collect(),
        levels: levels.into(),
    })
}
