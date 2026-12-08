use serde::{Deserialize, Serialize};
use serde_json::json;
use trcode_plugin_api::{DebugBuildStep, DebugConfig, DebugTarget, FromPlugin, Plugin, ToPlugin};

/// What the plugin keeps from the first call for the second: it is handed back by the editor.
#[derive(Debug, Serialize, Deserialize)]
struct State {
    /// The program cargo makes, as a whole path.
    program: String,
    args: Vec<String>,
    /// The folder the program runs in, as a whole path.
    cwd: String,
    /// Variables as `NAME=value`.
    env: Vec<String>,
}

#[derive(Debug, Default)]
pub struct RustDebug;

impl Plugin for RustDebug {
    fn handle(&mut self, message: ToPlugin) -> Vec<FromPlugin> {
        match message {
            ToPlugin::DebugPrepare {
                request,
                root,
                platform,
                config,
                ..
            } => vec![prepare(request, &root, &platform, config)],
            ToPlugin::DebugLaunch { request, state } => vec![launch(request, &state)],
            _ => Vec::new(),
        }
    }
}

fn failed(request: u64, message: impl Into<String>) -> FromPlugin {
    FromPlugin::DebugFailed {
        request,
        message: message.into(),
    }
}

/// The first call: the build of the chosen target, and the state for the second.
fn prepare(
    request: u64,
    root: &str,
    platform: &str,
    config: Option<Box<DebugConfig>>,
) -> FromPlugin {
    let Some(config) = config else {
        return failed(
            request,
            "no program to debug: the editor could not tell which binary or example of cargo to debug (the Run picker has none chosen, and the file in front is not in a package that has just one); choose one with the Run picker (ctrl+k r). They are worked out when the editor starts and when Cargo.toml changes",
        );
    };
    if let Some(program) = &config.program {
        // A program that is built already (the Debug message of a plugin that ran a test).
        let state = State {
            program: program.clone(),
            args: config.args.clone(),
            cwd: match config.cwd.is_empty() {
                true => root.to_owned(),
                false => config.cwd.clone(),
            },
            env: config.env.clone(),
        };
        return FromPlugin::DebugBuild {
            request,
            build: None,
            state: json!(state).to_string(),
        };
    }
    let Some(target) = &config.target else {
        return failed(
            request,
            format!(
                "`{}` is not a binary or an example of cargo: only those can be debugged",
                config.name
            ),
        );
    };
    if target.directory.is_empty() {
        return failed(
            request,
            "cargo did not say where it builds, so the program cannot be found",
        );
    }
    let state = State {
        program: program_path(target, config.release, platform),
        args: config.args.clone(),
        cwd: match config.cwd.is_empty() {
            true => root.to_owned(),
            false => config.cwd.clone(),
        },
        env: variables(target, &config.env),
    };
    FromPlugin::DebugBuild {
        request,
        build: Some(build_step(target, config.release)),
        state: json!(state).to_string(),
    }
}

/// The second call: the settings `lldb-dap` is started with.
fn launch(request: u64, state: &str) -> FromPlugin {
    let Ok(state) = serde_json::from_str::<State>(state) else {
        return failed(
            request,
            "the editor handed back what the plugin did not give it",
        );
    };
    let settings = json!({
        "program": state.program,
        "args": state.args,
        "cwd": state.cwd,
        "env": state.env,
        "stopOnEntry": false,
        // The editor starts the program in its terminal tab, so it can be typed to.
        "runInTerminal": true,
    });
    FromPlugin::DebugSettings {
        request,
        settings: settings.to_string(),
    }
}

/// `cargo build` for the target, in the project's folder. The package's `Cargo.toml` names the
/// package, so two packages with a binary of one name are told apart.
fn build_step(target: &DebugTarget, release: bool) -> DebugBuildStep {
    let mut args = vec![
        "build".to_owned(),
        "--color".to_owned(),
        "always".to_owned(),
        "--manifest-path".to_owned(),
        target.manifest.clone(),
        format!("--{}", target.kind),
        target.name.clone(),
    ];
    if release {
        args.push("--release".to_owned());
    }
    if !target.features.is_empty() {
        args.push("--features".to_owned());
        args.push(target.features.join(","));
    }
    DebugBuildStep::new("cargo", args, "")
}

/// Where cargo puts the program: `<target>/<debug|release>/[examples/]<name>`, with `.exe` on
/// Windows.
fn program_path(target: &DebugTarget, release: bool, platform: &str) -> String {
    let separator = match platform.starts_with("windows") {
        true => '\\',
        false => '/',
    };
    let mut path = target.directory.clone();
    let mut push = |part: &str| {
        if !path.ends_with(['/', '\\']) {
            path.push(separator);
        }
        path.push_str(part);
    };
    push(if release { "release" } else { "debug" });
    if target.kind == "example" {
        push("examples");
    }
    push(&match platform.starts_with("windows") {
        true => format!("{}.exe", target.name),
        false => target.name.clone(),
    });
    path
}

/// What `cargo run` tells the program (where its package is, and its name), then the
/// variables the user gave.
fn variables(target: &DebugTarget, given: &[String]) -> Vec<String> {
    let mut env = Vec::new();
    if let Some(folder) = target
        .manifest
        .rsplit_once(['/', '\\'])
        .map(|(folder, _)| folder)
    {
        env.push(format!("CARGO_MANIFEST_DIR={folder}"));
    }
    env.push(format!("CARGO_PKG_NAME={}", target.package));
    env.extend(given.iter().cloned());
    env
}
