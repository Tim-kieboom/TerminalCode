//! The C and C++ debugger plugin (<https://github.com/Tim-kieboom/trcode-plugin-c-debug>) as the
//! editor runs it, with the real `cc`, `c++` and `lldb-dap`. Ignored unless asked for, since it needs
//! a checkout of the plugin with the module built:
//!
//! ```text
//! (in the plugin's repository) cargo build --target wasm32-unknown-unknown --release
//! TRCODE_PLUGIN_C_DEBUG_DIR=/path/to/trcode-plugin-c-debug \
//!   cargo test -p terminal_code real_c_debug -- --ignored
//! ```
//!
//! It also needs `lldb-dap` (LLVM) and a C and C++ compiler (`cc`, `c++`) on the `PATH`.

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

const PROGRAM: &str = "#include <stdio.h>\n\nint main(void) {\n    int total = 0;\n    for (int i = 1; i <= 3; i++) {\n        total += i;\n    }\n    printf(\"total = %d\\n\", total);\n    return 0;\n}\n";
/// The line of `total += i`, from 0.
const BREAKPOINT: usize = 5;

fn plugin_dir() -> PathBuf {
    std::env::var_os("TRCODE_PLUGIN_C_DEBUG_DIR")
        .map(PathBuf::from)
        .expect("set TRCODE_PLUGIN_C_DEBUG_DIR to a checkout of trcode-plugin-c-debug with the module built")
}

/// A project with `main.c`, the plugin installed from its checkout and turned on, and the folder
/// trusted.
fn project() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    fs::write(root.join("main.c"), PROGRAM).unwrap();
    let config = tempfile::tempdir().unwrap();
    let folder = config.path().join("plugins/c-debug");
    fs::create_dir_all(&folder).unwrap();
    let source = plugin_dir();
    fs::copy(source.join("manifest.toml"), folder.join("manifest.toml")).unwrap();
    let module = source.join("target/wasm32-unknown-unknown/release/trcode_plugin_c_debug.wasm");
    fs::copy(&module, folder.join("c_debug.wasm"))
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
        "c-debug",
        PluginRecord {
            enabled: true,
            capabilities: vec!["debug.adapter".to_owned(), "process.run".to_owned()],
            run,
            adapter: "lldb-dap".to_owned(),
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
    rig.wait_for("the plugin", |rig| rig.app.plugin_is_running("c-debug"));
    rig.open("main.c");
    rig
}

impl Rig {
    fn open(&mut self, name: &str) {
        let path = self.root.join(name);
        self.app
            .state_mut()
            .workspace_mut()
            .open_path(&path)
            .unwrap();
        self.draw();
    }

    /// Lets the program go on to its end.
    fn run_to_the_end(&mut self) {
        for _ in 0..10 {
            if matches!(self.status(), Status::Ended(_)) {
                break;
            }
            if matches!(self.status(), Status::Stopped { .. }) {
                self.app.run_action(Action::DebugContinue);
            }
            self.wait_for("the next stop or the end", |rig| {
                matches!(
                    rig.app.state().debug().status,
                    Status::Stopped { .. } | Status::Ended(_)
                )
            });
        }
    }
}

#[test]
#[ignore = "needs the plugin's module (TRCODE_PLUGIN_C_DEBUG_DIR), cc and lldb-dap"]
fn the_editor_builds_and_debugs_a_real_c_file_with_the_real_lldb_dap() {
    let mut rig = project();
    rig.breakpoint_on(BREAKPOINT);

    rig.app.run_action(Action::Debug);
    rig.wait_for_status("the first stop", |status| {
        matches!(status, Status::Stopped { .. })
    });

    rig.wait_for("the stack and the variables", |rig| {
        let data = rig.app.state().debug();
        !data.frames.is_empty()
            && data
                .tree
                .rows()
                .iter()
                .any(|row| row.name == "total" || row.name == "Locals")
    });
    let data = rig.app.state().debug();
    let top = &data.frames[0];
    assert_eq!(top.line, BREAKPOINT, "{top:?}");
    assert!(top.path.as_ref().unwrap().ends_with("main.c"), "{top:?}");
    assert_eq!(rig.app.state().debug().debugger, "c-debug: lldb-dap");
    assert!(rig.root.join("__debug_bin_main").is_file());
    rig.run_to_the_end();
    rig.wait_for("the program's output", |rig| {
        rig.tab_text().contains("total = 6")
    });
}

#[test]
#[ignore = "needs the plugin's module (TRCODE_PLUGIN_C_DEBUG_DIR), cc and lldb-dap"]
fn a_cpp_file_is_built_with_c_plus_plus_and_stops_at_its_breakpoint() {
    let mut rig = project();
    fs::write(
        rig.root.join("main.cpp"),
        "#include <iostream>\n#include <vector>\n\nint main() {\n    std::vector<int> v{1, 2, 3};\n    int total = 0;\n    for (int x : v) {\n        total += x;\n    }\n    std::cout << \"total = \" << total << std::endl;\n}\n",
    )
    .unwrap();
    rig.open("main.cpp");
    // The line of `total += x`, from 0.
    rig.breakpoint_on(7);

    rig.app.run_action(Action::Debug);
    rig.wait_for_status("the first stop", |status| {
        matches!(status, Status::Stopped { .. })
    });

    rig.wait_for("the stack", |rig| {
        !rig.app.state().debug().frames.is_empty()
    });
    let top = &rig.app.state().debug().frames[0];
    assert_eq!(top.line, 7, "{top:?}");
    assert!(top.path.as_ref().unwrap().ends_with("main.cpp"), "{top:?}");
    rig.run_to_the_end();
    rig.wait_for("the program's output", |rig| {
        rig.tab_text().contains("total = 6")
    });
}

#[test]
#[ignore = "needs the plugin's module (TRCODE_PLUGIN_C_DEBUG_DIR), cc and lldb-dap"]
fn a_real_compile_error_is_in_the_tab_and_the_session_ends_before_the_debugger_starts() {
    let mut rig = project();
    fs::write(
        rig.root.join("main.c"),
        "int main(void) {\n    int x = undefined_name;\n    return x;\n}\n",
    )
    .unwrap();
    rig.open("main.c");

    rig.app.run_action(Action::Debug);

    rig.wait_for("the compiler's words", |rig| {
        rig.tab_text().contains("undefined_name")
    });
    rig.wait_for("the failed build", |rig| {
        rig.tab_text().contains("the build failed")
    });
    assert!(!rig.app.state().debug().status.is_active());
    assert!(!rig.root.join("__debug_bin_main").exists());
}

#[test]
#[ignore = "needs the plugin's module (TRCODE_PLUGIN_C_DEBUG_DIR), cc and lldb-dap"]
fn a_debug_entry_of_the_launch_file_gives_the_program_its_arguments_and_variables() {
    let mut rig = project();
    fs::write(
        rig.root.join("main.c"),
        "#include <stdio.h>\n#include <stdlib.h>\n\nint main(int argc, char **argv) {\n    const char *mode = getenv(\"MODE\");\n    printf(\"argc = %d first = %s mode = %s\\n\", argc, argc > 1 ? argv[1] : \"-\", mode ? mode : \"-\");\n    return 0;\n}\n",
    )
    .unwrap();
    fs::create_dir_all(rig.root.join(".trcode")).unwrap();
    fs::write(
        rig.root.join(".trcode/launch.toml"),
        "[[debug]]\nfile = \"*.c\"\nargs = [\"--hello\", \"two words\"]\nenv = { MODE = \"from-launch-toml\" }\n",
    )
    .unwrap();
    rig.open("main.c");

    rig.app.run_action(Action::Debug);

    rig.wait_for("the program's output", |rig| {
        rig.tab_text()
            .contains("argc = 3 first = --hello mode = from-launch-toml")
    });
}
