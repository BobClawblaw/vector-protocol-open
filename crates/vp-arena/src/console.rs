//! Per-seat agent consoles: a live log of everything that passes between the
//! arena and an external seat — the observation it was shown, an LLM's
//! reasoning and reply as they stream in, the orders parsed from it, what the
//! sim rejected, and what the decision cost. Watching an agent think is part
//! of the benchmark, so every external seat gets one.
//!
//! Each seat writes `<dir>/p<seat>.log` (ANSI colours, flushed as it goes);
//! follow it with `tail -F`, which keeps following across matches.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;

const RESET: &str = "\x1b[0m";
const BOLD: &str = "\x1b[1m";
const THINK: &str = "\x1b[33m";
const REPLY: &str = "\x1b[97m";
const OK: &str = "\x1b[32m";
const BAD: &str = "\x1b[31m";
const COST: &str = "\x1b[36m";

pub struct Console {
    file: File,
    /// Which stream the last `stream` call wrote, so a heading is printed once
    /// per run of reasoning or reply text.
    streaming: Option<Stream>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Stream {
    Thinking,
    Reply,
}

impl Console {
    /// Opens (and empties) `<dir>/p<seat>.log`.
    pub fn open(dir: &Path, seat: usize) -> Result<Console, String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        let path = dir.join(format!("p{seat}.log"));
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&path)
            .map_err(|e| format!("open {}: {e}", path.display()))?;
        Ok(Console {
            file,
            streaming: None,
        })
    }

    fn put(&mut self, text: &str) {
        // A console is for watching; a failed write must never stop a match.
        let _ = self.file.write_all(text.as_bytes());
        let _ = self.file.flush();
    }

    fn end_stream(&mut self) {
        if self.streaming.take().is_some() {
            self.put(&format!("{RESET}\n"));
        }
    }

    pub fn banner(&mut self, text: &str) {
        self.end_stream();
        self.put(&format!("\n{BOLD}════ {text} ════{RESET}\n"));
    }

    pub fn window(&mut self, n: u32, clock: &str, observation: &str) {
        self.end_stream();
        self.put(&format!(
            "\n{BOLD}━━ window {n} · {clock} ━━{RESET}\n{BOLD}what it knows{RESET}\n{observation}"
        ));
    }

    /// Appends streamed model text as it arrives.
    pub fn stream(&mut self, kind: Stream, text: &str) {
        if text.is_empty() {
            return;
        }
        if self.streaming != Some(kind) {
            self.end_stream();
            let head = match kind {
                Stream::Thinking => format!("{THINK}{BOLD}thinking{RESET}{THINK}\n"),
                Stream::Reply => format!("{REPLY}{BOLD}reply{RESET}{REPLY}\n"),
            };
            self.put(&head);
            self.streaming = Some(kind);
        }
        self.put(text);
    }

    pub fn orders(&mut self, intent: &str, commands: &[String]) {
        self.end_stream();
        self.put(&format!("{OK}{BOLD}orders{RESET}{OK}: {intent}\n"));
        for c in commands {
            self.put(&format!("  {c}\n"));
        }
        self.put(RESET);
    }

    pub fn problem(&mut self, text: &str) {
        self.end_stream();
        self.put(&format!("{BAD}{text}{RESET}\n"));
    }

    pub fn cost(&mut self, text: &str) {
        self.end_stream();
        self.put(&format!("{COST}{text}{RESET}\n"));
    }
}
