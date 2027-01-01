//! What `dk notify` said, kept until the people it is for have dismissed it (docs/specs/gui.md, "Needs you").

use crate::people;
use crate::{events, paths};
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

/// The oldest go first.
const MOST: usize = 200;

#[derive(Serialize, Deserialize, Clone)]
struct Notice {
    id: String,
    /// The `notify` event, as handlers get it.
    event: Value,
    /// The people who dismissed it.
    #[serde(default)]
    read_by: Vec<String>,
}

impl Notice {
    /// Whether it is settled: its person has dismissed it or, when it is for everyone, everybody has.
    fn is_read(&self) -> bool {
        match self.event["for"].as_str().filter(|p| people::known(p)) {
            Some(p) => self.read_by.iter().any(|r| r == p),
            None => people::everybody().iter().all(|p| self.read_by.contains(p)),
        }
    }
}

static LIST: Mutex<Option<Vec<Notice>>> = Mutex::new(None);

fn file() -> PathBuf {
    paths::state_dir().join("notices.json")
}

fn list() -> MutexGuard<'static, Option<Vec<Notice>>> {
    let mut l = LIST.lock().unwrap_or_else(|e| e.into_inner());
    l.get_or_insert_with(|| {
        std::fs::read_to_string(file())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    });
    l
}

fn save(all: &[Notice]) {
    let text = serde_json::to_string(all).unwrap_or_default();
    if let Err(e) = paths::write_atomic(&file(), &text) {
        paths::log(&format!("writing {}: {e:#}", file().display()));
    }
}

/// Keep a `notify` event.
pub fn keep(event: &Value) {
    let mut l = list();
    let all = l.get_or_insert_default();
    all.push(Notice {
        id: crate::names::new_id(),
        event: event.clone(),
        read_by: Vec::new(),
    });
    let over = all.len().saturating_sub(MOST);
    all.drain(..over);
    save(all);
}

/// What a person has not dismissed, also what is for others, the newest first.
pub fn unread(person: &str) -> Vec<Value> {
    let l = list();
    let all = l.iter().flatten().rev();
    all.filter(|n| !n.read_by.iter().any(|r| r == person))
        .map(|n| json!({"id": n.id, "event": n.event}))
        .collect()
}

/// `notice_dismiss`: for that person only, as far as it is for others too.
pub fn dismiss(id: &str, person: &str) -> Result<()> {
    {
        let mut l = list();
        let all = l.get_or_insert_default();
        let Some(n) = all.iter_mut().find(|n| n.id == id) else {
            bail!("no notice {id}");
        };
        if !n.read_by.iter().any(|r| r == person) {
            n.read_by.push(person.to_string());
        }
        all.retain(|n| !n.is_read());
        save(all);
    }
    events::changed();
    Ok(())
}
