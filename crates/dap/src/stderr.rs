//! What an adapter wrote to its standard error, the last lines of it: when an adapter dies
//! before it says anything (an old interpreter, a missing library), this is the only place
//! the reason is, and the user should not have to find the log to read it.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How many lines are kept.
pub const MAX_LINES: usize = 20;
/// How many characters of a line are kept; the rest of a longer line is dropped.
pub const MAX_LINE: usize = 300;
/// How long [`StderrTail::lines`] waits for the end of the output.
const SETTLE: Duration = Duration::from_millis(250);

#[derive(Debug, Default)]
struct Shared {
    lines: Mutex<VecDeque<String>>,
    /// The adapter closed its standard error: nothing more will be said.
    ended: AtomicBool,
}

/// The last lines an adapter wrote to its standard error, read on a thread of its own.
#[derive(Debug, Clone)]
pub struct StderrTail {
    shared: Arc<Shared>,
}

impl StderrTail {
    /// Reads `source` until it ends, keeping the last [`MAX_LINES`] lines (each cut to
    /// [`MAX_LINE`] characters), and copying what it reads to `log` when there is one.
    pub fn start(
        source: impl Read + Send + 'static,
        log: Option<impl Write + Send + 'static>,
    ) -> Self {
        let shared = Arc::new(Shared::default());
        let reading = Arc::clone(&shared);
        std::thread::spawn(move || {
            read_lines(source, log, &reading);
            reading.ended.store(true, Ordering::SeqCst);
        });
        Self { shared }
    }

    /// Whether the adapter closed its standard error, which is what it does when it ends.
    pub fn has_ended(&self) -> bool {
        self.shared.ended.load(Ordering::SeqCst)
    }

    /// The last lines, oldest first. When the adapter is gone its output is read a moment later
    /// than its end is seen, so this waits a short while for the end of it.
    pub fn lines(&self) -> Vec<String> {
        let until = Instant::now() + SETTLE;
        while !self.shared.ended.load(Ordering::SeqCst) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        self.shared
            .lines
            .lock()
            .map(|lines| lines.iter().cloned().collect())
            .unwrap_or_default()
    }
}

fn read_lines(mut source: impl Read, mut log: Option<impl Write>, shared: &Shared) {
    let mut line: Vec<u8> = Vec::new();
    // Past this many bytes a line is not kept any longer: it is a stream with no end of line.
    let kept = MAX_LINE * 4;
    let mut chunk = [0u8; 4096];
    loop {
        let read = match source.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(read) => read,
        };
        if let Some(log) = &mut log {
            let _ = log.write_all(&chunk[..read]);
        }
        for byte in &chunk[..read] {
            match byte {
                b'\n' => {
                    push_line(shared, &line);
                    line.clear();
                }
                _ if line.len() < kept => line.push(*byte),
                _ => {}
            }
        }
    }
    if !line.is_empty() {
        push_line(shared, &line);
    }
}

fn push_line(shared: &Shared, bytes: &[u8]) {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim_end_matches(['\r', ' ', '\t']);
    if text.is_empty() {
        return;
    }
    let line: String = text.chars().take(MAX_LINE).collect();
    let Ok(mut lines) = shared.lines.lock() else {
        return;
    };
    if lines.len() == MAX_LINES {
        lines.pop_front();
    }
    lines.push_back(line);
}
