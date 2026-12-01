//! The last lines an adapter says on its standard error.

use std::io::Cursor;
use std::sync::{Arc, Mutex};

use crate::stderr::{MAX_LINE, MAX_LINES, StderrTail};

/// A log that can be read after the thread that wrote to it is done.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn tail(bytes: &[u8]) -> Vec<String> {
    StderrTail::start(Cursor::new(bytes.to_vec()), None::<Log>).lines()
}

#[test]
fn what_an_adapter_said_is_kept_in_order() {
    assert_eq!(tail(b"one\ntwo\nthree\n"), ["one", "two", "three"]);
}

#[test]
fn only_the_last_lines_are_kept_and_the_first_are_dropped() {
    let text: String = (1..=30).map(|number| format!("line {number}\n")).collect();

    let lines = tail(text.as_bytes());

    assert_eq!(lines.len(), MAX_LINES);
    assert_eq!(lines.first().unwrap(), "line 11");
    assert_eq!(lines.last().unwrap(), "line 30");
}

#[test]
fn a_last_line_with_no_end_is_kept_and_empty_lines_and_carriage_returns_are_not() {
    assert_eq!(tail(b"a\r\n\r\n\n  \nb"), ["a", "b"]);
}

#[test]
fn a_long_line_is_cut_and_never_in_the_middle_of_a_character() {
    let text = format!("{}\n", "é".repeat(MAX_LINE * 3));

    let lines = tail(text.as_bytes());

    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].chars().count(), MAX_LINE);
    assert!(lines[0].chars().all(|c| c == 'é'));
}

#[test]
fn a_stream_with_no_end_of_line_does_not_grow_without_bound() {
    let lines = tail(&vec![b'x'; 5 * 1024 * 1024]);

    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].len(), MAX_LINE);
}

#[test]
fn bytes_that_are_not_text_are_replaced_and_do_not_stop_the_reading() {
    let lines = tail(b"bad \xff\xfe bytes\nnext\n");

    assert_eq!(lines.len(), 2);
    assert!(lines[0].starts_with("bad \u{fffd}"), "{:?}", lines[0]);
    assert_eq!(lines[1], "next");
}

#[test]
fn everything_is_copied_to_the_log_not_only_the_last_lines() {
    let log = Log::default();
    let text: String = (1..=30).map(|number| format!("line {number}\n")).collect();
    let tail = StderrTail::start(Cursor::new(text.clone().into_bytes()), Some(log.clone()));

    let _ = tail.lines();

    assert_eq!(
        String::from_utf8(log.0.lock().unwrap().clone()).unwrap(),
        text
    );
}

#[test]
fn an_adapter_that_says_nothing_has_no_lines() {
    assert!(tail(b"").is_empty());
}

#[cfg(unix)]
#[test]
fn what_an_adapter_program_says_before_it_dies_is_there_when_the_session_closes() {
    use crate::test_support::PATIENCE;
    use crate::{Client, Update};

    let script = "echo 'python 3.6 is too old' >&2; echo 'need 3.8' >&2; exit 3";
    let client = Client::spawn("sh", &["-c".to_owned(), script.to_owned()], || {}).unwrap();

    let update = client.wait_update(PATIENCE);

    assert!(matches!(update, Some(Update::Closed(_))), "{update:?}");
    assert_eq!(client.stderr_tail(), ["python 3.6 is too old", "need 3.8"]);
}

#[test]
fn a_client_that_was_not_started_as_a_program_has_no_lines() {
    let client = crate::Client::new(std::io::empty(), std::io::sink(), || {});

    assert!(client.stderr_tail().is_empty());
}
