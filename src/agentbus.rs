//! Optional agent state from agentbus (https://github.com/bobisme/agentbus).
//!
//! vessel knows each agent's pid; `agentbus sessions --pid N` resolves that
//! pid (or the agent process below it, such as codex behind its node shim) to
//! the session agentbus observes: working/idle/blocked, model, context size,
//! tool calls and the session title. None of that is visible on the screen,
//! and `blocked` (a permission prompt) is indistinguishable from a slow agent
//! to anything that only watches the screen.

use crate::mirror::SharedRef;
use serde::Deserialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Tokens {
    pub context: u64,
    pub output: u64,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Subagent {
    pub state: String,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Session {
    pub session: String,
    pub source: String,
    /// `working`, `idle`, `blocked`, or empty when unknown.
    pub state: String,
    /// Why it is blocked, e.g. `permission`.
    pub detail: String,
    pub title: String,
    pub label: String,
    pub model: String,
    pub effort: String,
    pub tokens: Tokens,
    pub tools: u64,
    pub last_tool: String,
    /// Unix seconds when `state` last changed.
    pub state_since: u64,
    pub subagents: Vec<Subagent>,
}

impl Session {
    pub fn running_subagents(&self) -> usize {
        self.subagents
            .iter()
            .filter(|s| s.state == "working")
            .count()
    }
}

/// The agentbus binary, if installed.
pub fn locate() -> Option<PathBuf> {
    let on_path = std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|d| d.join("agentbus"))
            .find(|p| is_executable(p))
    });
    on_path.or_else(|| {
        let home = std::env::var_os("HOME")?;
        let p = Path::new(&home).join(".local/bin/agentbus");
        is_executable(&p).then_some(p)
    })
}

fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// The session for an agent pid. Several matches (a client that started a
/// second thread) resolve to the most recently changed one.
pub fn query(bin: &Path, pid: u32) -> Option<Session> {
    let out = Command::new(bin)
        .args(["sessions", "--pid", &pid.to_string(), "--json"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    pick(serde_json::from_slice(&out.stdout).ok()?)
}

fn pick(sessions: Vec<Session>) -> Option<Session> {
    sessions.into_iter().max_by_key(|s| s.state_since)
}

/// Poll agentbus for every running pane, forever.
pub fn run(bin: PathBuf, shared: SharedRef, every: Duration, notify: impl Fn()) {
    log::info!("agentbus: {}", bin.display());
    loop {
        let start = Instant::now();
        if poll_once(&bin, &shared) {
            notify();
        }
        std::thread::sleep(every.saturating_sub(start.elapsed()));
    }
}

/// One pass; returns whether anything shown changed.
pub fn poll_once(bin: &Path, shared: &SharedRef) -> bool {
    let pids: Vec<(String, u32)> = {
        let s = shared.lock().unwrap();
        s.panes
            .iter()
            .filter(|(_, p)| p.info.running() && p.info.pid != 0)
            .map(|(id, p)| (id.clone(), p.info.pid))
            .collect()
    };
    // Queries run outside the lock; each is a short-lived process.
    let found: HashMap<String, Option<Session>> = pids
        .into_iter()
        .map(|(id, pid)| (id, query(bin, pid)))
        .collect();
    let mut s = shared.lock().unwrap();
    let mut changed = false;
    for (id, pane) in &mut s.panes {
        let next = found.get(id).cloned().flatten();
        if pane.bus != next {
            pane.bus = next;
            changed = true;
        }
    }
    // State durations tick on screen even when nothing else changed.
    if changed || s.panes.values().any(|p| p.bus.is_some()) {
        s.version += 1;
        return true;
    }
    false
}

/// `45s`, `12m`, `3h05m`, `2d`.
pub fn ago(since: u64, now: u64) -> String {
    let secs = now.saturating_sub(since);
    match secs {
        0..60 => format!("{secs}s"),
        60..3600 => format!("{}m", secs / 60),
        3600..86_400 => format!("{}h{:02}m", secs / 3600, secs % 3600 / 60),
        _ => format!("{}d", secs / 86_400),
    }
}

/// `950`, `12k`, `1.2M`.
pub fn count(n: u64) -> String {
    match n {
        0..1000 => n.to_string(),
        1000..1_000_000 => format!("{}k", (n + 500) / 1000),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_agentbus_session_json() {
        let json = r#"[{"cwd":"/w","detail":"","effort":"xhigh","label":"","last_activity":"2026-12-15T01:11:18.543Z",
            "last_tool":"exec","location":{"mux":"","pane":"","session":""},"model":"gpt-6-sol","pid":3276272,
            "session":"01a2773d","source":"codex","state":"working","state_since":1797296870,"subagents":[],
            "title":"","tokens":{"context":226776,"output":10158},"tools":20,"transcript":"/t.jsonl"}]"#;
        let s = pick(serde_json::from_str(json).unwrap()).unwrap();
        assert_eq!(s.state, "working");
        assert_eq!(s.model, "gpt-6-sol");
        assert_eq!(s.tokens.context, 226_776);
        assert_eq!(s.tools, 20);
        assert!(pick(Vec::new()).is_none());
    }

    #[test]
    fn newest_of_several_matches_wins() {
        let a = Session {
            session: "old".into(),
            state_since: 5,
            ..Session::default()
        };
        let b = Session {
            session: "new".into(),
            state_since: 9,
            ..Session::default()
        };
        assert_eq!(pick(vec![a, b]).unwrap().session, "new");
    }

    #[test]
    fn humanized_numbers() {
        assert_eq!(ago(100, 145), "45s");
        assert_eq!(ago(0, 3 * 3600 + 5 * 60), "3h05m");
        assert_eq!(count(226_776), "227k");
        assert_eq!(count(999), "999");
        assert_eq!(count(1_250_000), "1.2M");
    }
}
