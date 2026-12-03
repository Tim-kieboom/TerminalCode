//! A plugin that is the debugger of some files, through the runtime: what it may ask the editor
//! to build, which settings of the adapter reach the app, and what it is told when it may not.

use std::time::{Duration, Instant};

use super::calls::{act, heard};
use super::{Rig, rig};
use crate::plugin_api::{Capability, RunPattern};
use crate::plugins::debugger::Debuggers;
use crate::plugins::fixtures::{Echo, First};
use crate::plugins::runtime::BuildCommand;
use crate::plugins::{Notice, Thread};

const BUILD: &str = r#"{"type":"debug_build","request":7,"build":{"program":"cargo","args":["build","--bin","app"],"cwd":"sub"},"state":"S"}"#;
const NO_BUILD: &str = r#"{"type":"debug_build","request":7,"state":"S"}"#;
const OTHER_BUILD: &str =
    r#"{"type":"debug_build","request":7,"build":{"program":"rm","args":["-rf","x"]}}"#;
const OUT_BUILD: &str = r#"{"type":"debug_build","request":7,"build":{"program":"cargo","args":["build"],"cwd":"../x"}}"#;
const SETTINGS: &str = r#"{"type":"debug_settings","request":8,"settings":"{\"program\":\"/p/app\",\"preRunCommands\":[\"x\"],\"args\":[],\"buildFlags\":\"-x\"}"}"#;
const SETTINGS_ARRAY: &str = r#"{"type":"debug_settings","request":8,"settings":"[1]"}"#;
const SETTINGS_TEXT: &str = r#"{"type":"debug_settings","request":8,"settings":"program"}"#;
const FAILED: &str = r#"{"type":"debug_failed","request":9,"message":"no go.mod above this file"}"#;

const GOT_DENIED: &str =
    r#"{"type":"refused","request":7,"reason":{"type":"denied","capability":"debug.adapter"}}"#;
const GOT_NOT_ALLOWED: &str = r#"{"type":"refused","request":7,"reason":{"type":"not_allowed","detail":"no `run` entry of its manifest allows `rm -rf x`"}}"#;
const GOT_UNTRUSTED: &str = r#"{"type":"refused","request":7,"reason":{"type":"untrusted"}}"#;

/// Loads a plugin that asks `message` when it is sent the action `d`, as the debugger of some
/// files that may give the settings with the keys `keys`, and run what `run` allows.
fn debugger(rig: &Rig, message: &str, keys: &[&str], run: &[&str]) {
    let echo = Echo::new(First::Echo).asks_on_action_named(b'd', message);
    let mut grants = vec![Capability::DebugAdapter];
    if !run.is_empty() {
        grants.push(Capability::ProcessRun);
    }
    let patterns = run
        .iter()
        .map(|text| RunPattern::parse(text).unwrap())
        .collect();
    rig.runtime
        .load_with("tests", echo.build(), grants, Thread::Shared, patterns);
    rig.runtime
        .set_debugger("tests", keys.iter().map(|key| (*key).to_owned()).collect());
    heard(rig, "tests", "");
}

fn project(rig: &Rig, trusted: bool) -> tempfile::TempDir {
    let folder = tempfile::tempdir().unwrap();
    std::fs::create_dir(folder.path().join("sub")).unwrap();
    rig.runtime
        .set_workspace(folder.path().to_path_buf(), trusted);
    folder
}

/// The next notice that `want` takes; the others are passed over.
fn next<T>(rig: &Rig, want: impl Fn(Notice) -> Option<T>) -> T {
    let until = Instant::now() + Duration::from_secs(10);
    while let Some(left) = until.checked_duration_since(Instant::now()) {
        let Ok(notice) = rig.notices.recv_timeout(left) else {
            break;
        };
        if let Some(found) = want(notice) {
            return found;
        }
    }
    panic!("the notice never came");
}

#[test]
fn a_build_the_manifest_allows_reaches_the_app_with_the_folder_whole_and_the_state_kept() {
    let rig = rig();
    let folder = project(&rig, true);
    debugger(&rig, BUILD, &["program"], &["cargo build *"]);

    act(&rig, "tests", "d");

    let (request, build, state) = next(&rig, |notice| match notice {
        Notice::DebugBuild {
            request,
            build,
            state,
            ..
        } => Some((request, build, state)),
        _ => None,
    });
    assert_eq!(request, 7);
    assert_eq!(state, "S");
    assert_eq!(
        build,
        Some(BuildCommand {
            program: "cargo".to_owned(),
            args: vec!["build".to_owned(), "--bin".to_owned(), "app".to_owned()],
            cwd: folder.path().join("sub").canonicalize().unwrap(),
        })
    );
}

/// That nothing of the debugger reaches the app in the next half second: a refusal told to the
/// plugin must not also run the build or start the session.
fn never_reached_the_app(rig: &Rig) {
    let until = Instant::now() + Duration::from_millis(500);
    while let Some(left) = until.checked_duration_since(Instant::now()) {
        let Ok(notice) = rig.notices.recv_timeout(left) else {
            return;
        };
        assert!(
            !matches!(
                notice,
                Notice::Debug { .. }
                    | Notice::DebugBuild { .. }
                    | Notice::DebugSettings { .. }
                    | Notice::DebugFailed { .. }
            ),
            "{notice:?}"
        );
    }
}

#[test]
fn a_debugger_that_needs_no_build_says_so_and_needs_no_command_of_its_own() {
    let rig = rig();
    let _folder = project(&rig, true);
    debugger(&rig, NO_BUILD, &["program"], &[]);

    act(&rig, "tests", "d");

    let build = next(&rig, |notice| match notice {
        Notice::DebugBuild { build, state, .. } => Some((build, state)),
        _ => None,
    });
    assert_eq!(build, (None, "S".to_owned()));
}

#[test]
fn a_build_no_entry_of_the_manifest_allows_is_refused_and_not_run() {
    let rig = rig();
    let _folder = project(&rig, true);
    debugger(&rig, OTHER_BUILD, &["program"], &["cargo build *"]);

    act(&rig, "tests", "d");

    heard(&rig, "tests", GOT_NOT_ALLOWED);
    never_reached_the_app(&rig);
}

#[test]
fn a_build_in_a_folder_outside_the_project_is_refused() {
    let rig = rig();
    let _folder = project(&rig, true);
    debugger(&rig, OUT_BUILD, &["program"], &["cargo build"]);

    act(&rig, "tests", "d");

    heard(
        &rig,
        "tests",
        r#"{"type":"refused","request":7,"reason":{"type":"bad_argument","detail":"`../x` is not a folder inside the project"}}"#,
    );
    never_reached_the_app(&rig);
}

#[test]
fn a_build_in_a_folder_that_is_not_trusted_asks_the_user_and_refuses() {
    let rig = rig();
    let _folder = project(&rig, false);
    debugger(&rig, BUILD, &["program"], &["cargo build *"]);

    act(&rig, "tests", "d");

    next(&rig, |notice| {
        matches!(notice, Notice::NeedsTrust { .. }).then_some(())
    });
    heard(&rig, "tests", GOT_UNTRUSTED);
    never_reached_the_app(&rig);
}

#[test]
fn a_plugin_that_is_not_a_debugger_is_refused_every_one_of_the_three_messages() {
    for (message, request) in [(BUILD, 7), (SETTINGS, 8), (FAILED, 9)] {
        let rig = rig();
        let _folder = project(&rig, true);
        let echo = Echo::new(First::Echo).asks_on_action_named(b'd', message);
        // The capability is not enough: nothing told the runtime that it is one.
        rig.runtime.load_with(
            "tests",
            echo.build(),
            [Capability::DebugAdapter, Capability::ProcessRun],
            Thread::Shared,
            vec![RunPattern::parse("cargo build *").unwrap()],
        );
        heard(&rig, "tests", "");

        act(&rig, "tests", "d");

        heard(
            &rig,
            "tests",
            &format!(
                r#"{{"type":"refused","request":{request},"reason":{{"type":"denied","capability":"debug.adapter"}}}}"#
            ),
        );
        never_reached_the_app(&rig);
    }
}

#[test]
fn a_plugin_without_the_capability_is_refused_even_when_it_was_set_as_a_debugger() {
    let rig = rig();
    let _folder = project(&rig, true);
    let echo = Echo::new(First::Echo).asks_on_action_named(b'd', NO_BUILD);
    rig.runtime
        .load_with("tests", echo.build(), [], Thread::Shared, Vec::new());
    rig.runtime
        .set_debugger("tests", vec!["program".to_owned()]);
    heard(&rig, "tests", "");

    act(&rig, "tests", "d");

    heard(&rig, "tests", GOT_DENIED);
    never_reached_the_app(&rig);
}

#[test]
fn a_plugin_loaded_again_is_a_debugger_no_more_until_it_is_told_so() {
    let rig = rig();
    let _folder = project(&rig, true);
    debugger(&rig, NO_BUILD, &["program"], &[]);
    let again = Echo::new(First::Echo).asks_on_action_named(b'd', NO_BUILD);
    rig.runtime.load_with(
        "tests",
        again.build(),
        [Capability::DebugAdapter],
        Thread::Shared,
        Vec::new(),
    );
    heard(&rig, "tests", "");

    act(&rig, "tests", "d");

    heard(&rig, "tests", GOT_DENIED);
    never_reached_the_app(&rig);
}

#[test]
fn the_settings_that_reach_the_app_are_the_listed_keys_and_the_others_are_named() {
    let rig = rig();
    let _folder = project(&rig, true);
    debugger(&rig, SETTINGS, &["program", "args"], &[]);

    act(&rig, "tests", "d");

    let settings = next(&rig, |notice| match notice {
        Notice::DebugSettings {
            request, settings, ..
        } => Some((request, settings)),
        _ => None,
    });
    assert_eq!(settings.0, 8);
    let kept: Vec<&str> = settings.1.kept.keys().map(String::as_str).collect();
    assert_eq!(kept, ["args", "program"]);
    assert_eq!(settings.1.kept["program"], "/p/app");
    assert_eq!(settings.1.dropped, ["buildFlags", "preRunCommands"]);
}

#[test]
fn settings_that_are_not_a_json_object_are_refused() {
    for (message, detail) in [
        (SETTINGS_ARRAY, "the settings are a JSON object"),
        (SETTINGS_TEXT, "the settings are not JSON"),
    ] {
        let rig = rig();
        let _folder = project(&rig, true);
        debugger(&rig, message, &["program"], &[]);

        act(&rig, "tests", "d");

        let until = Instant::now() + Duration::from_secs(10);
        let mut heard_it = false;
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            let Ok(notice) = rig.notices.recv_timeout(left) else {
                break;
            };
            if let Some((_, text)) = super::calls::text_of(&notice)
                && text.contains("bad_argument")
                && text.contains(detail)
            {
                heard_it = true;
                break;
            }
        }
        assert!(heard_it, "{detail}");
    }
}

#[test]
fn what_a_debugger_says_it_cannot_do_reaches_the_app() {
    let rig = rig();
    let _folder = project(&rig, true);
    debugger(&rig, FAILED, &["program"], &[]);

    act(&rig, "tests", "d");

    let failed = next(&rig, |notice| match notice {
        Notice::DebugFailed {
            request, message, ..
        } => Some((request, message)),
        _ => None,
    });
    assert_eq!(failed, (9, "no go.mod above this file".to_owned()));
}

// --- the keys alone ---

fn debuggers(keys: &[&str]) -> Debuggers {
    let mut debuggers = Debuggers::default();
    debuggers.allow("go", keys.iter().map(|key| (*key).to_owned()).collect());
    debuggers
}

#[test]
fn nothing_is_kept_of_settings_with_none_of_the_keys_and_all_are_named() {
    let settings = debuggers(&["program"])
        .keep("go", r#"{"a":1,"b":2}"#)
        .unwrap();
    assert!(settings.kept.is_empty());
    assert_eq!(settings.dropped, ["a", "b"]);
}

#[test]
fn a_key_is_kept_with_its_value_whatever_the_value_is() {
    let settings = debuggers(&["env", "args"])
        .keep("go", r#"{"env":{"A":"1"},"args":["--x",2,null]}"#)
        .unwrap();
    assert!(settings.dropped.is_empty());
    assert_eq!(settings.kept["env"]["A"], "1");
    assert_eq!(settings.kept["args"][2], serde_json::Value::Null);
}

#[test]
fn a_key_is_matched_exactly_not_by_case_or_prefix() {
    let settings = debuggers(&["program"])
        .keep(
            "go",
            r#"{"Program":1,"programArgs":2,"program ":3,"program":4}"#,
        )
        .unwrap();
    assert_eq!(settings.kept.len(), 1);
    assert_eq!(settings.kept["program"], 4);
    assert_eq!(settings.dropped.len(), 3);
}

#[test]
fn a_plugin_that_was_never_allowed_anything_keeps_nothing() {
    let settings = Debuggers::default().keep("go", r#"{"program":1}"#).unwrap();
    assert!(settings.kept.is_empty());
    assert_eq!(settings.dropped, ["program"]);
}

#[test]
fn a_debugger_forgotten_is_not_one() {
    let mut debuggers = debuggers(&["program"]);
    assert!(debuggers.is_debugger("go"));
    debuggers.forget("go");
    assert!(!debuggers.is_debugger("go"));
    assert!(!debuggers.is_debugger("other"));
}
