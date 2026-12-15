//! Minimal synchronous client for the vessel server's JSON-lines protocol.
//!
//! Only the requests a read-only viewer needs are modeled. The viewer never
//! attaches: an attach would take PTY output away from `vessel view` panes
//! and silence the server's output events while it is open.

use anyhow::{Context, Result, bail};
use base64::Engine;
use serde::Deserialize;
use serde_json::json;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Resolve the socket path the same way the vessel CLI does.
pub fn default_socket_path() -> PathBuf {
    if let Some(path) = std::env::var_os("VESSEL_SOCKET") {
        return PathBuf::from(path);
    }
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        let dir = PathBuf::from(dir);
        if dir.is_absolute() {
            return dir.join("vessel.sock");
        }
    }
    let uid = std::fs::metadata("/proc/self")
        .map(|m| m.uid())
        .unwrap_or(0);
    let run = PathBuf::from(format!("/run/user/{uid}"));
    if run.is_dir() {
        run.join("vessel.sock")
    } else {
        PathBuf::from(format!("/tmp/vessel-{uid}.sock"))
    }
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct AgentInfo {
    pub id: String,
    #[serde(default)]
    pub pid: u32,
    pub state: String,
    #[serde(default)]
    pub command: Vec<String>,
    #[serde(default)]
    pub labels: Vec<String>,
    /// (rows, cols)
    pub size: (u16, u16),
    #[serde(default)]
    pub started_at: u64,
    #[serde(default)]
    pub exit_code: Option<i32>,
}

impl AgentInfo {
    pub fn running(&self) -> bool {
        self.state == "running"
    }
}

#[derive(Debug, Clone)]
pub struct Snapshot {
    pub content: String,
    /// (row, col)
    pub cursor: (u16, u16),
    /// (rows, cols)
    pub size: (u16, u16),
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub timestamp: u64,
    pub data: Vec<u8>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Response {
    Agents {
        agents: Vec<AgentInfo>,
    },
    Snapshot {
        content: String,
        cursor: (u16, u16),
        size: (u16, u16),
    },
    Transcript {
        entries: Vec<RawEntry>,
    },
    Error {
        message: String,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct RawEntry {
    timestamp: u64,
    data: String,
}

pub struct Conn {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
    line: String,
}

impl Conn {
    pub fn connect(path: &Path) -> Result<Self> {
        let stream =
            UnixStream::connect(path).with_context(|| format!("connect to {}", path.display()))?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;
        let writer = stream.try_clone()?;
        Ok(Self {
            reader: BufReader::new(stream),
            writer,
            line: String::new(),
        })
    }

    fn request(&mut self, req: &serde_json::Value) -> Result<Response> {
        let mut bytes = serde_json::to_vec(req)?;
        bytes.push(b'\n');
        self.writer.write_all(&bytes)?;
        self.line.clear();
        if self.reader.read_line(&mut self.line)? == 0 {
            bail!("vessel server closed the connection");
        }
        let resp: Response = serde_json::from_str(&self.line).context("decode response")?;
        if let Response::Error { message } = resp {
            bail!("vessel: {message}");
        }
        Ok(resp)
    }

    pub fn list(&mut self, labels: &[String]) -> Result<Vec<AgentInfo>> {
        match self.request(&json!({"type": "list", "labels": labels}))? {
            Response::Agents { agents } => Ok(agents),
            _ => bail!("unexpected response to list"),
        }
    }

    /// `strip_colors = true` gives the server's normalized plain-text screen;
    /// `false` gives its SGR-colored text (which drops background color on
    /// blank cells and trailing spaces).
    pub fn snapshot(&mut self, id: &str, strip_colors: bool) -> Result<Snapshot> {
        match self.request(&json!({"type": "snapshot", "id": id, "strip_colors": strip_colors}))? {
            Response::Snapshot {
                content,
                cursor,
                size,
            } => Ok(Snapshot {
                content,
                cursor,
                size,
            }),
            _ => bail!("unexpected response to snapshot"),
        }
    }

    /// Transcript chunks with `timestamp >= since` (all of them when `None`).
    pub fn dump(&mut self, id: &str, since: Option<u64>) -> Result<Vec<Entry>> {
        let req = json!({"type": "dump", "id": id, "since": since, "format": "jsonl"});
        match self.request(&req)? {
            Response::Transcript { entries } => entries
                .into_iter()
                .map(|e| {
                    Ok(Entry {
                        timestamp: e.timestamp,
                        data: base64::engine::general_purpose::STANDARD
                            .decode(e.data)
                            .context("decode transcript chunk")?,
                    })
                })
                .collect(),
            _ => bail!("unexpected response to dump"),
        }
    }
}
