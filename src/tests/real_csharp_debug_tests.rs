//! The C# debugger plugin (<https://github.com/Tim-kieboom/trcode-plugin-csharp-debug>) as the
//! editor runs it, with the real .NET SDK (`dotnet`) and `netcoredbg`. Ignored unless asked for,
//! since it needs a checkout of the plugin with the module built:
//!
//! ```text
//! (in the plugin's repository) cargo build --target wasm32-unknown-unknown --release
//! TRCODE_PLUGIN_CSHARP_DEBUG_DIR=/path/to/trcode-plugin-csharp-debug \
//!   cargo test -p terminal_code real_csharp_debug -- --ignored
//! ```
//!
//! It also needs `dotnet` (the SDK, 8.0 or later) and `netcoredbg` on the `PATH`. A project that
//! makes a console program needs no package from the internet (the SDK has what it builds with).

#![cfg(unix)]

use std::fs;
use std::path::PathBuf;

use tokio::sync::mpsc;

use super::run_tests::Rig;
use crate::app::App;
use crate::app::state::AppState;
use crate::components::debug::model::Status;
use crate::event::action::Action;
use crate::persist::saved_state::{PluginRecord, SavedState};

const CSPROJ: &str = "<Project Sdk=\"Microsoft.NET.Sdk\">\n  <PropertyGroup>\n    <OutputType>Exe</OutputType>\n    <TargetFramework>net8.0</TargetFramework>\n    <ImplicitUsings>enable</ImplicitUsings>\n    <Nullable>enable</Nullable>\n  </PropertyGroup>\n</Project>\n";
const PROGRAM: &str = "var total = 0;\nfor (var i = 1; i <= 3; i++)\n{\n    total += i;\n}\nConsole.WriteLine($\"total = {total}\");\n";
/// The line of `total += i`, from 0.
const BREAKPOINT: usize = 3;

fn plugin_dir() -> PathBuf {
    std::env::var_os("TRCODE_PLUGIN_CSHARP_DEBUG_DIR")
        .map(PathBuf::from)
        .expect("set TRCODE_PLUGIN_CSHARP_DEBUG_DIR to a checkout of trcode-plugin-csharp-debug with the module built")
}

/// A project: `folder` (from the root of the project, empty for the root) has `App.csproj` and
/// `file` has the program. The plugin is installed from its checkout and turned on, and the folder
/// is trusted.
fn project(folder: &str, file: &str) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let app = root.join(folder);
    fs::create_dir_all(app.join(file).parent().unwrap()).unwrap();
    fs::write(app.join("App.csproj"), CSPROJ).unwrap();
    fs::write(app.join(file), PROGRAM).unwrap();
    let config = tempfile::tempdir().unwrap();
    let plugin = config.path().join("plugins/csharp-debug");
    fs::create_dir_all(&plugin).unwrap();
    let source = plugin_dir();
    fs::copy(source.join("manifest.toml"), plugin.join("manifest.toml")).unwrap();
    let module =
        source.join("target/wasm32-unknown-unknown/release/trcode_plugin_csharp_debug.wasm");
    fs::copy(&module, plugin.join("csharp_debug.wasm"))
        .unwrap_or_else(|error| panic!("{}: {error}", module.display()));
    let manifest: toml::Table = fs::read_to_string(source.join("manifest.toml"))
        .unwrap()
        .parse()
        .unwrap();
    let run: Vec<String> = manifest["run"]
        .as_array()
        .unwrap()
        .iter()
        .map(|pattern| pattern.as_str().unwrap().to_owned())
        .collect();
    let mut saved = SavedState::default();
    saved.trust(&root.to_string_lossy());
    // What the user was shown and said yes to: what the manifest asks and nothing else.
    saved.set_plugin(
        "csharp-debug",
        PluginRecord {
            enabled: true,
            capabilities: vec!["debug.adapter".to_owned(), "process.run".to_owned()],
            run,
            adapter: "netcoredbg --interpreter=vscode".to_owned(),
            ..PluginRecord::default()
        },
    );
    let mut state = AppState::default();
    state.open_project(&root).unwrap();
    let (tx, events) = mpsc::channel(1024);
    let app = App::new(state)
        .with_config_dir(Some(config.path().to_path_buf()))
        .with_saved_state(saved)
        .with_events(tx);
    let mut rig = Rig {
        app,
        events,
        terminal: ratatui::Terminal::new(ratatui::backend::TestBackend::new(200, 30)).unwrap(),
        _dir: dir,
        config,
        root,
    };
    rig.wait_for("the plugin", |rig| {
        rig.app.plugin_is_running("csharp-debug")
    });
    let path = rig.root.join(folder).join(file);
    rig.app
        .state_mut()
        .workspace_mut()
        .open_path(&path)
        .unwrap();
    rig.draw();
    rig
}

/// Lets the program go on to its end.
fn run_to_the_end(rig: &mut Rig) {
    for _ in 0..10 {
        if matches!(rig.status(), Status::Ended(_)) {
            break;
        }
        if matches!(rig.status(), Status::Stopped { .. }) {
            rig.app.run_action(Action::DebugContinue);
        }
        rig.wait_for("the next stop or the end", |rig| {
            matches!(
                rig.app.state().debug().status,
                Status::Stopped { .. } | Status::Ended(_)
            )
        });
    }
}

#[test]
#[ignore = "needs the plugin's module (TRCODE_PLUGIN_CSHARP_DEBUG_DIR), dotnet and netcoredbg"]
fn the_editor_builds_and_debugs_a_real_csharp_project_with_the_real_netcoredbg() {
    let mut rig = project("", "Program.cs");
    rig.breakpoint_on(BREAKPOINT);

    rig.app.run_action(Action::Debug);
    rig.wait_for_status("the first stop", |status| {
        matches!(status, Status::Stopped { .. })
    });

    rig.wait_for("the stack", |rig| {
        !rig.app.state().debug().frames.is_empty()
    });
    let data = rig.app.state().debug();
    let top = &data.frames[0];
    assert_eq!(top.line, BREAKPOINT, "{top:?}");
    assert!(
        top.path.as_ref().unwrap().ends_with("Program.cs"),
        "{top:?}"
    );
    assert_eq!(rig.app.state().debug().debugger, "csharp-debug: netcoredbg");
    assert!(rig.root.join("bin/Debug/net8.0/App.dll").is_file());
    run_to_the_end(&mut rig);
    // The program's output comes as `output` events, which the tab shows.
    rig.wait_for("the program's output", |rig| {
        rig.tab_text().contains("total = 6")
    });
}

#[test]
#[ignore = "needs the plugin's module (TRCODE_PLUGIN_CSHARP_DEBUG_DIR), dotnet and netcoredbg"]
fn a_file_in_a_folder_of_the_project_finds_the_project_above_it_and_builds_that() {
    let mut rig = project("App", "src/deeper/Program.cs");
    rig.breakpoint_on(BREAKPOINT);

    rig.app.run_action(Action::Debug);
    rig.wait_for_status("the first stop", |status| {
        matches!(status, Status::Stopped { .. })
    });

    rig.wait_for("the stack", |rig| {
        !rig.app.state().debug().frames.is_empty()
    });
    let top = &rig.app.state().debug().frames[0];
    assert_eq!(top.line, BREAKPOINT, "{top:?}");
    assert!(
        top.path
            .as_ref()
            .unwrap()
            .ends_with("src/deeper/Program.cs"),
        "{top:?}"
    );
    assert!(rig.root.join("App/bin/Debug/net8.0/App.dll").is_file());
}

#[test]
#[ignore = "needs the plugin's module (TRCODE_PLUGIN_CSHARP_DEBUG_DIR), dotnet and netcoredbg"]
fn a_real_compile_error_is_in_the_tab_and_the_session_ends_before_the_debugger_starts() {
    let mut rig = project("", "Program.cs");
    fs::write(rig.root.join("Program.cs"), "int x = \"no\";\n").unwrap();
    let path = rig.root.join("Program.cs");
    rig.app
        .state_mut()
        .workspace_mut()
        .open_path(&path)
        .unwrap();

    rig.app.run_action(Action::Debug);

    rig.wait_for("the compiler's words", |rig| {
        rig.tab_text().contains("CS0029")
    });
    rig.wait_for("the failed build", |rig| {
        rig.tab_text().contains("the build failed")
    });
    assert!(!rig.app.state().debug().status.is_active());
}

#[test]
#[ignore = "needs the plugin's module (TRCODE_PLUGIN_CSHARP_DEBUG_DIR), dotnet and netcoredbg"]
fn a_folder_with_no_project_says_so_and_nothing_starts() {
    let mut rig = project("", "Program.cs");
    fs::remove_file(rig.root.join("App.csproj")).unwrap();

    rig.app.run_action(Action::Debug);

    rig.wait_for("the message", |rig| rig.said_has("no C# project"));
    assert!(!rig.app.state().debug().status.is_active());
}

#[test]
#[ignore = "needs the plugin's module (TRCODE_PLUGIN_CSHARP_DEBUG_DIR), dotnet and netcoredbg"]
fn a_debug_entry_of_the_launch_file_gives_the_program_its_arguments_and_variables() {
    let mut rig = project("", "Program.cs");
    fs::write(
        rig.root.join("Program.cs"),
        "Console.WriteLine($\"args = {string.Join(\",\", args)} mode = {Environment.GetEnvironmentVariable(\"MODE\")}\");\n",
    )
    .unwrap();
    fs::create_dir_all(rig.root.join(".trcode")).unwrap();
    fs::write(
        rig.root.join(".trcode/launch.toml"),
        "[[debug]]\nfile = \"*.cs\"\nargs = [\"--hello\", \"two words\"]\nenv = { MODE = \"from-launch-toml\" }\n",
    )
    .unwrap();
    let path = rig.root.join("Program.cs");
    rig.app
        .state_mut()
        .workspace_mut()
        .open_path(&path)
        .unwrap();

    rig.app.run_action(Action::Debug);

    rig.wait_for("the program's output", |rig| {
        rig.tab_text()
            .contains("args = --hello,two words mode = from-launch-toml")
    });
}
