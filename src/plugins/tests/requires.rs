//! A runtime a debugger needs: present, running, and recent enough.

use std::time::Duration;

use crate::plugin_api::Requirement;
use crate::plugins::requires::{Problem, check, check_all, version_in};

fn requirement(command: &str, args: &[&str], expect: Option<&str>, message: &str) -> Requirement {
    let text = format!(
        "command = {command:?}\nargs = {args:?}\n{}message = {message:?}\n",
        expect.map_or(String::new(), |expect| format!("expect = {expect:?}\n"))
    );
    toml::from_str(&text).unwrap()
}

/// A requirement whose program is a shell that prints `output` on `stream` (1 or 2) and ends
/// with `code`.
#[cfg(unix)]
fn prints(output: &str, stream: u8, code: i32, expect: Option<&str>) -> Requirement {
    let script = format!("echo '{output}' >&{stream}; exit {code}");
    requirement("sh", &["-c", &script], expect, "")
}

#[test]
fn a_version_is_the_first_digits_with_a_dot_among_them() {
    for (text, version) in [
        ("Python 3.8.10", [3, 8, 10]),
        ("go version go1.21.3 linux/amd64", [1, 21, 3]),
        ("v20.11.0", [20, 11, 0]),
        ("openjdk version \"17.0.9\" 2023-10-17", [17, 0, 9]),
        ("tool 2.5", [2, 5, 0]),
        ("built in 2024, version 1.2.", [1, 2, 0]),
    ] {
        assert_eq!(version_in(text), Some(version), "{text}");
    }
}

#[test]
fn a_text_with_no_version_in_it_has_none() {
    for text in ["", "no digits", "year 2024 only", "a.b.c", "7", "..."] {
        assert_eq!(version_in(text), None, "{text:?}");
    }
}

#[test]
fn a_number_too_big_for_a_version_is_none_not_a_panic() {
    assert_eq!(version_in("v99999999999999999999999.1"), None);
}

#[cfg(unix)]
#[test]
fn a_program_that_runs_with_nothing_expected_is_enough() {
    assert_eq!(check(&prints("anything", 1, 0, None)), Ok(()));
}

#[test]
fn a_program_that_is_not_there_is_missing_and_the_plugin_says_what_to_do() {
    let missing = requirement(
        "trcode-no-such-runtime",
        &["--version"],
        Some(">=3.8"),
        "Install Python 3.8 or later",
    );

    let problem = check(&missing).unwrap_err();

    assert!(
        matches!(&problem, Problem::Missing { command, .. } if command == "trcode-no-such-runtime"),
        "{problem:?}"
    );
    let told = problem.describe(&missing.message);
    assert!(
        told.starts_with("`trcode-no-such-runtime` could not be started ("),
        "{told}"
    );
    assert!(told.ends_with("): Install Python 3.8 or later"), "{told}");
}

#[cfg(unix)]
#[test]
fn a_version_older_than_expected_is_too_old_and_says_both() {
    let old = prints("Python 3.6.9", 1, 0, Some(">=3.8"));

    let problem = check(&old).unwrap_err();

    assert_eq!(
        problem,
        Problem::TooOld {
            command: "sh".to_owned(),
            found: "3.6.9".to_owned(),
            wanted: "3.8.0".to_owned(),
        }
    );
    assert_eq!(problem.describe(""), "`sh` is 3.6.9, and 3.8.0 is needed");
}

#[cfg(unix)]
#[test]
fn the_version_expected_itself_and_later_ones_are_enough() {
    for printed in ["Python 3.8.0", "Python 3.8", "Python 3.12.1", "Python 4.0"] {
        assert_eq!(
            check(&prints(printed, 1, 0, Some(">=3.8"))),
            Ok(()),
            "{printed}"
        );
    }
}

#[cfg(unix)]
#[test]
fn a_version_printed_on_the_error_stream_is_read_too() {
    assert_eq!(check(&prints("Python 2.7.18", 2, 0, Some(">=2.7"))), Ok(()));
    assert!(check(&prints("Python 2.7.18", 2, 0, Some(">=3.0"))).is_err());
}

#[cfg(unix)]
#[test]
fn a_program_that_ends_badly_failed_even_when_its_version_would_do() {
    let problem = check(&prints("Python 3.12.0", 1, 3, Some(">=3.8"))).unwrap_err();

    assert_eq!(
        problem,
        Problem::Failed {
            command: "sh".to_owned(),
            how: "ended with code 3".to_owned(),
        }
    );
}

#[cfg(unix)]
#[test]
fn a_program_that_says_no_version_when_one_is_expected_is_told_so() {
    let problem = check(&prints("hello", 1, 0, Some(">=3.8"))).unwrap_err();

    assert_eq!(
        problem,
        Problem::NoVersion {
            command: "sh".to_owned()
        }
    );
    assert_eq!(
        problem.describe("Needs 3.8"),
        "the version of `sh` could not be read: Needs 3.8"
    );
}

#[cfg(unix)]
#[test]
fn a_program_that_does_not_answer_in_time_is_stopped_and_failed() {
    let slow = requirement("sh", &["-c", "sleep 30"], Some(">=1.0"), "");
    let started = std::time::Instant::now();

    let problem = super::super::requires::check_within_for_test(&slow, Duration::from_millis(200))
        .unwrap_err();

    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(
        matches!(&problem, Problem::Failed { how, .. } if how.starts_with("did not answer")),
        "{problem:?}"
    );
}

#[cfg(unix)]
#[test]
fn the_first_requirement_that_is_not_met_is_the_one_told() {
    let met = prints("ok 1.0", 1, 0, Some(">=1.0"));
    let mut old = prints("ok 1.0", 1, 0, Some(">=2.0"));
    old.message = "Need 2".to_owned();
    let also_bad = requirement("trcode-no-such-runtime", &[], None, "never reached");

    let told = check_all(&[met, old, also_bad]).unwrap_err();

    assert_eq!(told, "`sh` is 1.0.0, and 2.0.0 is needed: Need 2");
}

#[test]
fn no_requirements_are_met() {
    assert_eq!(check_all(&[]), Ok(()));
}

#[test]
fn an_expectation_that_does_not_read_is_not_held_against_the_program() {
    // The manifest would have been refused for it; the program is not what is wrong.
    #[cfg(unix)]
    assert_eq!(check(&prints("x", 1, 0, Some("3.8"))), Ok(()));
}
