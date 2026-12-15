//! Keeps a local copy of every agent's virtual screen.
//!
//! The vessel server exposes two views of a screen without attaching:
//!
//! * `snapshot` text, which is either plain or loses background colors on
//!   blank cells, and
//! * the transcript ring (`dump`), the raw bytes the server fed its parser.
//!
//! Replaying the transcript through the same vt100 version the server uses
//! reproduces the server's screen with every attribute intact. The mirror does
//! that, follows new bytes with `dump --since`, and checks itself against the
//! plain `snapshot`. When it cannot match (the ring evicted bytes the screen
//! still depends on, or the stream was resized mid-way), it falls back to the
//! colored snapshot until a later replay matches again.

use crate::vessel::{AgentInfo, Conn, Entry, Snapshot};
use anyhow::Result;
use std::collections::HashMap;
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fidelity {
    /// Not synced yet.
    Pending,
    /// Byte-exact replay of the server's screen.
    Exact,
    /// Built from the server's colored snapshot text.
    Approx,
}

pub struct Pane {
    pub info: AgentInfo,
    pub parser: vt100::Parser,
    pub fidelity: Fidelity,
    /// When the agent last printed something (not counting resyncs).
    pub last_output: Option<Instant>,
    /// Agent state from agentbus, when installed and the pid resolves.
    pub bus: Option<crate::agentbus::Session>,
}

#[derive(Default)]
pub struct Shared {
    pub socket: PathBuf,
    pub connected: bool,
    pub error: Option<String>,
    /// Ordered by start time.
    pub order: Vec<String>,
    pub panes: HashMap<String, Pane>,
    /// Bumped on every visible change.
    pub version: u64,
}

pub type SharedRef = Arc<Mutex<Shared>>;

#[derive(Debug, Clone)]
pub struct Options {
    pub socket: PathBuf,
    pub labels: Vec<String>,
    pub include_exited: bool,
    pub poll_interval: Duration,
}

/// Position in the transcript: the newest chunk timestamp applied and how many
/// chunks carrying that same millisecond timestamp were applied.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Cursor {
    pub ts: u64,
    pub at_ts: usize,
}

impl Cursor {
    /// Filter a `dump --since cursor.ts` answer down to chunks not yet applied
    /// and advance the cursor past them.
    pub fn take_new(&mut self, entries: Vec<Entry>) -> Vec<Vec<u8>> {
        let mut skip = self.at_ts;
        let mut out = Vec::new();
        for e in entries {
            if e.timestamp < self.ts {
                continue;
            }
            if e.timestamp == self.ts && skip > 0 {
                skip -= 1;
                continue;
            }
            if e.timestamp == self.ts {
                self.at_ts += 1;
            } else {
                self.ts = e.timestamp;
                self.at_ts = 1;
            }
            out.push(e.data);
        }
        out
    }
}

/// The server's `Screen::snapshot()` normalization, applied to a local screen.
pub fn normalized_text(screen: &vt100::Screen) -> String {
    let contents = screen.contents();
    let mut lines: Vec<&str> = contents.lines().collect();
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    lines
        .iter()
        .map(|l| l.trim_end())
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn matches(screen: &vt100::Screen, snap: &Snapshot) -> bool {
    screen.size() == snap.size
        && screen.cursor_position() == snap.cursor
        && normalized_text(screen) == snap.content
}

/// Rebuild a screen from the server's colored snapshot text.
pub fn approx_parser(snap: &Snapshot) -> vt100::Parser {
    let (rows, cols) = snap.size;
    let mut parser = vt100::Parser::new(rows.max(1), cols.max(1), 0);
    let mut buf = Vec::with_capacity(snap.content.len() + 64);
    // Rows keep the SGR state of the previous row, as in the source text, so
    // only the cursor is moved between them.
    for (i, line) in snap.content.split('\n').enumerate().take(rows as usize) {
        let _ = write!(buf, "\x1b[{};1H", i + 1);
        buf.extend_from_slice(line.as_bytes());
    }
    let _ = write!(
        buf,
        "\x1b[0m\x1b[{};{}H",
        snap.cursor.0 + 1,
        snap.cursor.1 + 1
    );
    parser.process(&buf);
    parser
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Bootstrap,
    Exact,
    Approx,
}

/// Colored snapshot text, cursor and size last used to build an approx screen.
type ApproxKey = (String, (u16, u16), (u16, u16));

struct Track {
    mode: Mode,
    cursor: Cursor,
    last_check: Instant,
    retry_at: Instant,
    backoff: Duration,
    last_approx: Option<ApproxKey>,
    /// Set once an exited agent's final screen is synced.
    finished: bool,
}

impl Track {
    fn new() -> Self {
        let now = Instant::now();
        Self {
            mode: Mode::Bootstrap,
            cursor: Cursor::default(),
            last_check: now,
            retry_at: now,
            backoff: Duration::from_secs(2),
            last_approx: None,
            finished: false,
        }
    }
}

const CHECK_EVERY: Duration = Duration::from_secs(1);
const MAX_BACKOFF: Duration = Duration::from_secs(30);

pub struct Poller {
    opts: Options,
    shared: SharedRef,
    conn: Option<Conn>,
    tracks: HashMap<String, Track>,
    last_list: Option<Instant>,
}

impl Poller {
    pub fn new(opts: Options, shared: SharedRef) -> Self {
        shared.lock().unwrap().socket = opts.socket.clone();
        Self {
            opts,
            shared,
            conn: None,
            tracks: HashMap::new(),
            last_list: None,
        }
    }

    /// Run forever, calling `notify` whenever the shared state changed.
    pub fn run(mut self, notify: impl Fn()) {
        loop {
            let start = Instant::now();
            if self.tick() {
                notify();
            }
            let wait = if self.conn.is_some() {
                self.opts.poll_interval
            } else {
                Duration::from_millis(500)
            };
            std::thread::sleep(wait.saturating_sub(start.elapsed()));
        }
    }

    /// One polling pass. Returns whether anything visible changed.
    pub fn tick(&mut self) -> bool {
        if self.conn.is_none() {
            match Conn::connect(&self.opts.socket) {
                Ok(c) => {
                    self.conn = Some(c);
                    self.last_list = None;
                    let mut s = self.shared.lock().unwrap();
                    s.connected = true;
                    s.error = None;
                    s.version += 1;
                }
                Err(e) => {
                    let mut s = self.shared.lock().unwrap();
                    // The screen already shows the socket path, so keep
                    // only the reason ("No such file or directory").
                    let msg = e.root_cause().to_string();
                    let changed = s.connected || s.error.as_deref() != Some(&msg);
                    s.connected = false;
                    s.error = Some(msg);
                    if changed {
                        s.version += 1;
                    }
                    return changed;
                }
            }
        }
        match self.sync_all() {
            Ok(changed) => changed,
            Err(e) => {
                log::warn!("vessel connection lost: {e:#}");
                self.conn = None;
                let mut s = self.shared.lock().unwrap();
                s.connected = false;
                s.error = Some(format!("{e:#}"));
                s.version += 1;
                true
            }
        }
    }

    fn sync_all(&mut self) -> Result<bool> {
        let mut changed = false;
        if self
            .last_list
            .is_none_or(|t| t.elapsed() >= Duration::from_millis(500))
        {
            changed |= self.refresh_list()?;
            self.last_list = Some(Instant::now());
        }
        let ids: Vec<(String, bool)> = {
            let s = self.shared.lock().unwrap();
            s.order
                .iter()
                .filter_map(|id| s.panes.get(id).map(|p| (id.clone(), p.info.running())))
                .collect()
        };
        for (id, running) in ids {
            let track = self.tracks.entry(id.clone()).or_insert_with(Track::new);
            if track.finished {
                continue;
            }
            let conn = self.conn.as_mut().expect("connected");
            match step(conn, &self.shared, &id, track) {
                Ok(c) => changed |= c,
                // The agent may have been removed between list and step.
                Err(e) if e.to_string().contains("not found") => continue,
                Err(e) => return Err(e),
            }
            if !running && track.mode != Mode::Bootstrap {
                track.finished = true;
            }
        }
        Ok(changed)
    }

    fn refresh_list(&mut self) -> Result<bool> {
        let conn = self.conn.as_mut().expect("connected");
        let mut agents = conn.list(&self.opts.labels)?;
        if !self.opts.include_exited {
            agents.retain(AgentInfo::running);
        }
        agents.sort_by(|a, b| a.started_at.cmp(&b.started_at).then(a.id.cmp(&b.id)));

        let mut s = self.shared.lock().unwrap();
        let mut changed = false;
        let order: Vec<String> = agents.iter().map(|a| a.id.clone()).collect();
        if order != s.order {
            changed = true;
        }
        s.panes.retain(|id, _| order.contains(id));
        self.tracks.retain(|id, _| order.contains(id));
        for info in agents {
            match s.panes.get_mut(&info.id) {
                Some(p) => {
                    if p.info != info {
                        // A restarted agent with a reused name starts over.
                        if p.info.pid != info.pid {
                            self.tracks.remove(&info.id);
                        }
                        p.info = info;
                        changed = true;
                    }
                }
                None => {
                    let (rows, cols) = info.size;
                    s.panes.insert(
                        info.id.clone(),
                        Pane {
                            parser: vt100::Parser::new(rows.max(1), cols.max(1), 0),
                            info,
                            fidelity: Fidelity::Pending,
                            last_output: None,
                            bus: None,
                        },
                    );
                    changed = true;
                }
            }
        }
        s.order = order;
        if changed {
            s.version += 1;
        }
        Ok(changed)
    }
}

fn step(conn: &mut Conn, shared: &SharedRef, id: &str, t: &mut Track) -> Result<bool> {
    match t.mode {
        Mode::Bootstrap => bootstrap(conn, shared, id, t),
        Mode::Exact => follow(conn, shared, id, t),
        Mode::Approx => {
            if Instant::now() >= t.retry_at {
                t.mode = Mode::Bootstrap;
                return bootstrap(conn, shared, id, t);
            }
            approx(conn, shared, id, t)
        }
    }
}

/// Replay the whole transcript into a fresh parser and check it.
fn bootstrap(conn: &mut Conn, shared: &SharedRef, id: &str, t: &mut Track) -> Result<bool> {
    let first = conn.snapshot(id, true)?;
    let entries = conn.dump(id, None)?;
    let (rows, cols) = first.size;
    let mut parser = vt100::Parser::new(rows.max(1), cols.max(1), 0);
    let mut cursor = Cursor::default();
    for chunk in cursor.take_new(entries) {
        parser.process(&chunk);
    }

    // Output can land between the two requests, so only a mismatch seen while
    // the transcript stood still counts.
    let mut verdict = None;
    for _ in 0..4 {
        let snap = conn.snapshot(id, true)?;
        if parser.screen().size() != snap.size {
            parser.screen_mut().set_size(snap.size.0, snap.size.1);
        }
        if matches(parser.screen(), &snap) {
            verdict = Some(true);
            break;
        }
        let fresh = cursor.take_new(conn.dump(id, Some(cursor.ts))?);
        if fresh.is_empty() {
            verdict = Some(false);
            break;
        }
        for chunk in fresh {
            parser.process(&chunk);
        }
    }

    let now = Instant::now();
    t.last_check = now;
    if verdict == Some(false) {
        log::info!("{id}: transcript replay does not match the screen; using snapshot text");
        t.mode = Mode::Approx;
        t.retry_at = now + t.backoff;
        t.backoff = (t.backoff * 2).min(MAX_BACKOFF);
        t.last_approx = None;
        return approx(conn, shared, id, t);
    }

    // A match, or an agent too busy to judge: follow the stream and keep
    // checking.
    t.mode = Mode::Exact;
    t.cursor = cursor;
    t.backoff = Duration::from_secs(2);
    let mut s = shared.lock().unwrap();
    if let Some(p) = s.panes.get_mut(id) {
        p.parser = parser;
        p.fidelity = Fidelity::Exact;
    }
    s.version += 1;
    Ok(true)
}

/// Apply new transcript bytes; periodically confirm the mirror still matches.
fn follow(conn: &mut Conn, shared: &SharedRef, id: &str, t: &mut Track) -> Result<bool> {
    let fresh = t.cursor.take_new(conn.dump(id, Some(t.cursor.ts))?);
    let mut changed = !fresh.is_empty();
    if changed {
        let mut s = shared.lock().unwrap();
        if let Some(p) = s.panes.get_mut(id) {
            for chunk in &fresh {
                p.parser.process(chunk);
            }
            p.last_output = Some(Instant::now());
        }
    }

    if !changed && t.last_check.elapsed() < CHECK_EVERY {
        return Ok(false);
    }
    t.last_check = Instant::now();

    let snap = conn.snapshot(id, true)?;
    let ok = {
        let mut s = shared.lock().unwrap();
        let Some(p) = s.panes.get_mut(id) else {
            return Ok(changed);
        };
        if p.parser.screen().size() != snap.size {
            p.parser.screen_mut().set_size(snap.size.0, snap.size.1);
            changed = true;
        }
        matches(p.parser.screen(), &snap)
    };
    if !ok {
        let more = t.cursor.take_new(conn.dump(id, Some(t.cursor.ts))?);
        if more.is_empty() {
            log::info!("{id}: mirror diverged from the server screen; replaying");
            t.mode = Mode::Bootstrap;
            return Ok(bootstrap(conn, shared, id, t)? || changed);
        }
        let mut s = shared.lock().unwrap();
        if let Some(p) = s.panes.get_mut(id) {
            for chunk in &more {
                p.parser.process(chunk);
            }
        }
        changed = true;
    }
    if changed {
        shared.lock().unwrap().version += 1;
    }
    Ok(changed)
}

fn approx(conn: &mut Conn, shared: &SharedRef, id: &str, t: &mut Track) -> Result<bool> {
    let snap = conn.snapshot(id, false)?;
    let key = (snap.content.clone(), snap.cursor, snap.size);
    if t.last_approx.as_ref() == Some(&key) {
        return Ok(false);
    }
    let first = t.last_approx.is_none();
    t.last_approx = Some(key);
    let parser = approx_parser(&snap);
    let mut s = shared.lock().unwrap();
    if let Some(p) = s.panes.get_mut(id) {
        p.parser = parser;
        p.fidelity = Fidelity::Approx;
        if !first {
            p.last_output = Some(Instant::now());
        }
    }
    s.version += 1;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(ts: u64, s: &str) -> Entry {
        Entry {
            timestamp: ts,
            data: s.as_bytes().to_vec(),
        }
    }

    fn strs(v: Vec<Vec<u8>>) -> Vec<String> {
        v.into_iter()
            .map(|b| String::from_utf8(b).unwrap())
            .collect()
    }

    #[test]
    fn cursor_skips_chunks_already_applied_in_the_same_millisecond() {
        let mut c = Cursor::default();
        assert_eq!(
            strs(c.take_new(vec![e(5, "a"), e(7, "b"), e(7, "c")])),
            ["a", "b", "c"]
        );
        assert_eq!(c, Cursor { ts: 7, at_ts: 2 });
        // `dump --since 7` repeats both ts=7 chunks before the new ones.
        assert_eq!(
            strs(c.take_new(vec![e(7, "b"), e(7, "c"), e(7, "d"), e(9, "e")])),
            ["d", "e"]
        );
        assert_eq!(c, Cursor { ts: 9, at_ts: 1 });
        assert!(c.take_new(vec![e(9, "e")]).is_empty());
    }

    #[test]
    fn normalization_matches_server_snapshot_rules() {
        let mut p = vt100::Parser::new(5, 20, 0);
        p.process(b"hi   \r\n\x1b[31mred\x1b[0m  \r\n\r\n");
        assert_eq!(normalized_text(p.screen()), "hi\nred");
    }

    #[test]
    fn approx_parser_restores_text_colors_and_cursor() {
        let snap = Snapshot {
            content: "\x1b[0;31mred\n\x1b[0;32mgreen\x1b[0m".into(),
            cursor: (1, 5),
            size: (4, 10),
        };
        let p = approx_parser(&snap);
        let s = p.screen();
        assert_eq!(normalized_text(s), "red\ngreen");
        assert_eq!(s.cell(0, 0).unwrap().fgcolor(), vt100::Color::Idx(1));
        assert_eq!(s.cell(1, 0).unwrap().fgcolor(), vt100::Color::Idx(2));
        assert_eq!(s.cursor_position(), (1, 5));
    }
}
