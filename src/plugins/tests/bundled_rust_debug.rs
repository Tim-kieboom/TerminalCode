//! The Rust debugger as the editor ships it (its real module), through the runtime: what it asks
//! the editor to build for a target the user chose, and the settings it gives `lldb-dap`, under
//! the rules the runtime puts on a debugger plugin.

use std::time::{Duration, Instant};

use super::{Rig, rig};
use crate::plugin_api::{Capability, DebugConfig, DebugTarget, RunPattern, ToPlugin};
use crate::plugins::bundled::ALL;
use crate::plugins::runtime::BuildCommand;
use crate::plugins::{Notice, Thread};

fn load(rig: &Rig) {
    let module = ALL[0].module.to_vec();
    rig.runtime.load_with(
        "rust-debug",
        module,
        [Capability::DebugAdapter, Capability::ProcessRun],
        Thread::Shared,
        vec![RunPattern::parse("cargo build *").unwrap()],
    );
    rig.runtime.set_debugger(
        "rust-debug",
        [
            "program",
            "args",
            "cwd",
            "env",
            "stopOnEntry",
            "runInTerminal",
        ]
        .map(str::to_owned)
        .to_vec(),
    );
}

fn config(root: &str) -> DebugConfig {
    let mut config = DebugConfig::new("app (bin)");
    let mut target = DebugTarget::new("bin", "app", "app", format!("{root}/Cargo.toml"));
    target.directory = format!("{root}/target");
    config.target = Some(target);
    config.args = vec!["--flag".to_owned()];
    config.cwd = root.to_owned();
    config
}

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
fn the_module_the_editor_ships_builds_the_chosen_target_and_gives_lldb_dap_its_settings() {
    let rig = rig();
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    rig.runtime.set_workspace(root.clone(), true);
    load(&rig);
    let shown = root.display().to_string();

    rig.runtime.send(
        "rust-debug",
        ToPlugin::DebugPrepare {
            request: 9,
            file: "src/main.rs".to_owned(),
            root: shown.clone(),
            platform: "linux-x86_64".to_owned(),
            config: Some(Box::new(config(&shown))),
        },
    );

    let (request, build, state) = next(&rig, |notice| match notice {
        Notice::DebugBuild {
            request,
            build,
            state,
            ..
        } => Some((request, build, state)),
        _ => None,
    });
    assert_eq!(request, 9);
    let build: BuildCommand = build.expect("a program that is built needs a build");
    assert_eq!(build.program, "cargo");
    assert_eq!(build.args[0], "build");
    assert!(build.args.contains(&"--bin".to_owned()));
    assert_eq!(
        build.cwd, root,
        "the build runs in the project's folder, whole"
    );

    rig.runtime
        .send("rust-debug", ToPlugin::DebugLaunch { request: 10, state });

    let (request, settings) = next(&rig, |notice| match notice {
        Notice::DebugSettings {
            request, settings, ..
        } => Some((request, settings)),
        _ => None,
    });
    assert_eq!(request, 10);
    assert!(
        settings.dropped.is_empty(),
        "every key the plugin gives is one its manifest lists: {:?}",
        settings.dropped
    );
    assert_eq!(
        settings.kept["program"],
        format!("{shown}/target/debug/app")
    );
    assert_eq!(settings.kept["args"][0], "--flag");
    assert_eq!(settings.kept["runInTerminal"], true);
}

#[test]
fn a_project_with_nothing_to_debug_is_told_by_the_module_and_nothing_is_built() {
    let rig = rig();
    let folder = tempfile::tempdir().unwrap();
    rig.runtime.set_workspace(folder.path().to_path_buf(), true);
    load(&rig);

    rig.runtime.send(
        "rust-debug",
        ToPlugin::DebugPrepare {
            request: 1,
            file: "a.rs".to_owned(),
            root: folder.path().display().to_string(),
            platform: "linux-x86_64".to_owned(),
            config: None,
        },
    );

    let message = next(&rig, |notice| match notice {
        Notice::DebugFailed { message, .. } => Some(message),
        _ => None,
    });
    assert!(
        message.contains("choose one with the Run picker"),
        "{message}"
    );
}
