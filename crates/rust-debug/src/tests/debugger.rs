use serde_json::{Value, json};
use trcode_plugin_api::{DebugBuildStep, DebugConfig, DebugTarget, FromPlugin, Plugin, ToPlugin};

use crate::RustDebug;

fn target(kind: &str) -> DebugTarget {
    let mut target = DebugTarget::new(kind, "app", "app-pkg", "/p/crates/app/Cargo.toml");
    target.directory = "/p/target".to_owned();
    target
}

fn config(kind: &str) -> DebugConfig {
    let mut config = DebugConfig::new("app");
    config.target = Some(target(kind));
    config.cwd = "/p".to_owned();
    config
}

fn prepare(config: Option<DebugConfig>, platform: &str) -> FromPlugin {
    let mut answers = RustDebug.handle(ToPlugin::DebugPrepare {
        request: 3,
        file: "src/main.rs".to_owned(),
        root: "/p".to_owned(),
        platform: platform.to_owned(),
        config: config.map(Box::new),
    });
    assert_eq!(answers.len(), 1);
    answers.remove(0)
}

fn built(answer: FromPlugin) -> (DebugBuildStep, Value) {
    let FromPlugin::DebugBuild {
        request,
        build: Some(build),
        state,
    } = answer
    else {
        panic!("not a build: {answer:?}");
    };
    assert_eq!(request, 3);
    (build, serde_json::from_str(&state).unwrap())
}

fn failure(answer: FromPlugin) -> String {
    match answer {
        FromPlugin::DebugFailed { request, message } => {
            assert_eq!(request, 3);
            message
        }
        other => panic!("not a failure: {other:?}"),
    }
}

#[test]
fn a_binary_is_built_with_cargo_by_the_manifest_of_its_package() {
    let (build, _) = built(prepare(Some(config("bin")), "linux-x86_64"));

    assert_eq!(build.program, "cargo");
    assert_eq!(
        build.args,
        [
            "build",
            "--color",
            "always",
            "--manifest-path",
            "/p/crates/app/Cargo.toml",
            "--bin",
            "app"
        ]
    );
    assert_eq!(build.cwd, "");
}

#[test]
fn an_example_release_and_features_are_in_the_build() {
    let mut chosen = config("example");
    chosen.release = true;
    chosen.target.as_mut().unwrap().features = vec!["cli".to_owned(), "extra".to_owned()];

    let (build, _) = built(prepare(Some(chosen), "linux-x86_64"));

    assert_eq!(
        build.args[5..],
        ["--example", "app", "--release", "--features", "cli,extra"]
    );
}

#[test]
fn the_program_is_where_cargo_puts_it() {
    let program = |kind, release, platform| {
        let mut chosen = config(kind);
        chosen.release = release;
        built(prepare(Some(chosen), platform)).1["program"]
            .as_str()
            .unwrap()
            .to_owned()
    };

    assert_eq!(program("bin", false, "linux-x86_64"), "/p/target/debug/app");
    assert_eq!(
        program("bin", true, "macos-aarch64"),
        "/p/target/release/app"
    );
    assert_eq!(
        program("example", false, "linux-x86_64"),
        "/p/target/debug/examples/app"
    );
}

#[test]
fn on_windows_the_program_has_an_exe_and_backslashes() {
    let mut chosen = config("example");
    chosen.target.as_mut().unwrap().directory = "C:\\p\\target".to_owned();

    let (_, state) = built(prepare(Some(chosen), "windows-x86_64"));

    assert_eq!(state["program"], "C:\\p\\target\\debug\\examples\\app.exe");
}

#[test]
fn a_target_directory_with_a_slash_at_its_end_is_not_doubled() {
    let mut chosen = config("bin");
    chosen.target.as_mut().unwrap().directory = "/p/target/".to_owned();

    let (_, state) = built(prepare(Some(chosen), "linux-x86_64"));

    assert_eq!(state["program"], "/p/target/debug/app");
}

#[test]
fn the_program_gets_what_cargo_run_gives_it_then_the_users_variables_and_arguments() {
    let mut chosen = config("bin");
    chosen.env = vec!["A=1".to_owned(), "B=two words".to_owned()];
    chosen.args = vec!["--x".to_owned(), "y z".to_owned()];

    let (_, state) = built(prepare(Some(chosen), "linux-x86_64"));

    assert_eq!(
        state["env"],
        json!([
            "CARGO_MANIFEST_DIR=/p/crates/app",
            "CARGO_PKG_NAME=app-pkg",
            "A=1",
            "B=two words"
        ])
    );
    assert_eq!(state["args"], json!(["--x", "y z"]));
}

#[test]
fn the_program_runs_in_the_folder_of_the_configuration_or_else_the_project() {
    let (_, state) = built(prepare(Some(config("bin")), "linux-x86_64"));
    assert_eq!(state["cwd"], "/p");

    let mut chosen = config("bin");
    chosen.cwd = String::new();
    let (_, state) = built(prepare(Some(chosen), "linux-x86_64"));
    assert_eq!(state["cwd"], "/p", "the root the editor told");
}

#[test]
fn the_settings_are_what_the_state_says_and_the_program_starts_in_the_tab() {
    let mut chosen = config("bin");
    chosen.args = vec!["a".to_owned()];
    let (_, state) = built(prepare(Some(chosen), "linux-x86_64"));

    let answers = RustDebug.handle(ToPlugin::DebugLaunch {
        request: 4,
        state: state.to_string(),
    });

    let [FromPlugin::DebugSettings { request, settings }] = answers.as_slice() else {
        panic!("{answers:?}");
    };
    assert_eq!(*request, 4);
    let settings: Value = serde_json::from_str(settings).unwrap();
    assert_eq!(settings["program"], "/p/target/debug/app");
    assert_eq!(settings["args"], json!(["a"]));
    assert_eq!(settings["cwd"], "/p");
    assert_eq!(settings["stopOnEntry"], false);
    assert_eq!(settings["runInTerminal"], true);
    assert_eq!(settings.as_object().unwrap().len(), 6);
}

#[test]
fn every_key_of_the_settings_is_one_the_manifest_lists() {
    let manifest: toml::Table = include_str!("../../manifest.toml").parse().unwrap();
    let keys: Vec<&str> = manifest["debugger"]["launch_keys"]
        .as_array()
        .unwrap()
        .iter()
        .map(|key| key.as_str().unwrap())
        .collect();
    let (_, state) = built(prepare(Some(config("bin")), "linux-x86_64"));
    let answers = RustDebug.handle(ToPlugin::DebugLaunch {
        request: 4,
        state: state.to_string(),
    });
    let [FromPlugin::DebugSettings { settings, .. }] = answers.as_slice() else {
        panic!("{answers:?}");
    };
    let settings: Value = serde_json::from_str(settings).unwrap();

    for key in settings.as_object().unwrap().keys() {
        assert!(keys.contains(&key.as_str()), "{key} is not in launch_keys");
    }
}

#[test]
fn with_no_configuration_the_plugin_says_what_to_do() {
    let said = failure(prepare(None, "linux-x86_64"));

    assert!(said.contains("choose one with the Run picker"), "{said}");
    // It does not say they are unknown: when there are none, the editor has said so itself.
    assert!(!said.contains("are not known"), "{said}");
}

#[test]
fn a_configuration_that_is_no_cargo_target_cannot_be_debugged() {
    let mut command = DebugConfig::new("make docs");
    command.cwd = "/p".to_owned();

    let said = failure(prepare(Some(command), "linux-x86_64"));

    assert_eq!(
        said,
        "`make docs` is not a binary or an example of cargo: only those can be debugged"
    );
}

#[test]
fn a_target_with_no_known_directory_cannot_be_found_after_the_build() {
    let mut chosen = config("bin");
    chosen.target.as_mut().unwrap().directory = String::new();

    let said = failure(prepare(Some(chosen), "linux-x86_64"));

    assert!(said.contains("did not say where it builds"), "{said}");
}

#[test]
fn a_state_that_is_not_what_the_plugin_gave_is_told_not_a_panic() {
    for state in ["", "{}", "not json", r#"{"program":1}"#] {
        let answers = RustDebug.handle(ToPlugin::DebugLaunch {
            request: 4,
            state: state.to_owned(),
        });
        assert!(
            matches!(
                answers.as_slice(),
                [FromPlugin::DebugFailed { request: 4, .. }]
            ),
            "{state:?}: {answers:?}"
        );
    }
}

#[test]
fn what_the_plugin_is_not_asked_it_does_not_answer() {
    assert!(RustDebug.handle(ToPlugin::Start).is_empty());
    assert!(RustDebug.handle(ToPlugin::Refresh).is_empty());
}

#[test]
fn a_program_that_is_built_already_is_not_built_again() {
    let mut asked = DebugConfig::new("tests: debug");
    asked.program = Some("/p/target/debug/deps/fx-1".to_owned());
    asked.args = vec!["--exact".to_owned(), "a::b".to_owned()];
    asked.env = vec!["K=v".to_owned()];
    asked.cwd = "/p/crates/fx".to_owned();

    let FromPlugin::DebugBuild {
        build: None, state, ..
    } = prepare(Some(asked), "linux-x86_64")
    else {
        panic!("it should need no build");
    };
    let answers = RustDebug.handle(ToPlugin::DebugLaunch { request: 4, state });

    let [FromPlugin::DebugSettings { settings, .. }] = answers.as_slice() else {
        panic!("{answers:?}");
    };
    let settings: Value = serde_json::from_str(settings).unwrap();
    assert_eq!(settings["program"], "/p/target/debug/deps/fx-1");
    assert_eq!(settings["args"], json!(["--exact", "a::b"]));
    assert_eq!(settings["env"], json!(["K=v"]));
    assert_eq!(settings["cwd"], "/p/crates/fx");
}
