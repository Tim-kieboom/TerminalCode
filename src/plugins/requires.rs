//! What a debugger needs on the machine, checked before a session starts: a program (a runtime
//! such as `python3`) that is there, runs, and is recent enough. The adapter itself may be
//! downloaded and checked by hash, but a runtime is the user's: "missing" and "present but too
//! old" are told apart here, because an old interpreter does start the adapter, which then dies
//! with a traceback nobody reads.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::manifest::expected_version;
use crate::plugin_api::Requirement;

/// How long a program may take to say its version.
const PATIENCE: Duration = Duration::from_secs(5);
/// The most of its output that is looked at.
const MAX_OUTPUT: u64 = 64 * 1024;

/// Why a requirement is not met.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Problem {
    /// There is no such program on the `PATH`, or it cannot be started.
    Missing { command: String, why: String },
    /// It started and did not end well: an error, or it did not end in time.
    Failed { command: String, how: String },
    /// It ran and did not say a version that can be read, where one was expected.
    NoVersion { command: String },
    /// Its version is older than the one expected.
    TooOld {
        command: String,
        found: String,
        wanted: String,
    },
}

impl Problem {
    /// What to tell the user, with the plugin's own words (`message` of the requirement) when
    /// it gave some.
    pub(crate) fn describe(&self, message: &str) -> String {
        let what = match self {
            Self::Missing { command, why } => format!("`{command}` could not be started ({why})"),
            Self::Failed { command, how } => format!("`{command}` {how}"),
            Self::NoVersion { command } => {
                format!("the version of `{command}` could not be read")
            }
            Self::TooOld {
                command,
                found,
                wanted,
            } => format!("`{command}` is {found}, and {wanted} is needed"),
        };
        match message.trim().is_empty() {
            true => what,
            false => format!("{what}: {}", message.trim()),
        }
    }
}

/// Runs the requirement's program and judges what it says.
pub(crate) fn check(requirement: &Requirement) -> Result<(), Problem> {
    check_within(requirement, PATIENCE)
}

/// [`check`], with `patience` as the time the program has to answer.
fn check_within(requirement: &Requirement, patience: Duration) -> Result<(), Problem> {
    let command = requirement.command.clone();
    let output = run(&command, &requirement.args, patience)?;
    let Some(expect) = &requirement.expect else {
        return Ok(());
    };
    // A manifest that was judged has an expectation that reads; one that does not is no problem
    // of the user's, so it is not held against the program.
    let Ok(wanted) = expected_version(expect) else {
        return Ok(());
    };
    let Some(found) = version_in(&output) else {
        return Err(Problem::NoVersion { command });
    };
    match found >= wanted {
        true => Ok(()),
        false => Err(Problem::TooOld {
            command,
            found: show(found),
            wanted: show(wanted),
        }),
    }
}

/// [`check`] with its own patience, for the test of a program that does not answer.
#[cfg(test)]
pub(crate) fn check_within_for_test(
    requirement: &Requirement,
    patience: Duration,
) -> Result<(), Problem> {
    check_within(requirement, patience)
}

/// The first requirement that is not met, with what to tell the user.
pub(crate) fn check_all(requirements: &[Requirement]) -> Result<(), String> {
    for requirement in requirements {
        check(requirement).map_err(|problem| problem.describe(&requirement.message))?;
    }
    Ok(())
}

/// The first version in `text`: digits with dots between them, with at least one dot, so that
/// `Python 3.8.10`, `go version go1.21.3 linux/amd64` and `v20.11.0` all read, and a year does
/// not. The parts that are left out are zero.
pub(crate) fn version_in(text: &str) -> Option<[u64; 3]> {
    let bytes = text.as_bytes();
    let mut start = 0;
    while start < bytes.len() {
        if !bytes[start].is_ascii_digit() {
            start += 1;
            continue;
        }
        let end = bytes[start..]
            .iter()
            .position(|byte| !byte.is_ascii_digit() && *byte != b'.')
            .map_or(bytes.len(), |length| start + length);
        let run = text[start..end].trim_end_matches('.');
        if run.contains('.') {
            let mut parts = [0u64; 3];
            for (slot, part) in parts.iter_mut().zip(run.split('.')) {
                *slot = part.parse().ok()?;
            }
            return Some(parts);
        }
        start = end;
    }
    None
}

fn show(version: [u64; 3]) -> String {
    format!("{}.{}.{}", version[0], version[1], version[2])
}

/// Runs `command` with `args` and returns what it printed, both streams (some programs print
/// their version on the error one). Not run through a shell.
fn run(command: &str, args: &[String], patience: Duration) -> Result<String, Problem> {
    let mut child = Command::new(command)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| Problem::Missing {
            command: command.to_owned(),
            why: error.to_string(),
        })?;
    let readers: Vec<_> = [
        child.stdout.take().map(read_some),
        child.stderr.take().map(read_some),
    ]
    .into_iter()
    .flatten()
    .collect();
    let until = Instant::now() + patience;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Problem::Failed {
                    command: command.to_owned(),
                    how: format!("did not answer in {} seconds", patience.as_secs().max(1)),
                });
            }
        }
    };
    let output: String = readers
        .into_iter()
        .filter_map(|reader| reader.join().ok())
        .collect::<Vec<_>>()
        .join("\n");
    match status.success() {
        true => Ok(output),
        false => Err(Problem::Failed {
            command: command.to_owned(),
            how: match status.code() {
                Some(code) => format!("ended with code {code}"),
                None => "was stopped".to_owned(),
            },
        }),
    }
}

fn read_some(pipe: impl Read + Send + 'static) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = pipe.take(MAX_OUTPUT).read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    })
}
