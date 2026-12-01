//! The Python debugger as its own repository builds it (<https://github.com/Tim-kieboom/trcode-plugin-python-debug>),
//! its real module through the runtime: ignored unless asked for, since it needs a checkout of the
//! plugin with the module built (no `debugpy` is needed here: the adapter is not started).
//!
//! ```text
//! (in the plugin's repository) cargo build --target wasm32-unknown-unknown --release
//! TRCODE_PLUGIN_PYTHON_DEBUG_DIR=/path/to/trcode-plugin-python-debug \
//!   cargo test -p terminal_code real_python_debug -- --ignored
//! ```

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::{Rig, rig};
use crate::plugin_api::{Capability, Manifest, ToPlugin};
use crate::plugins::{Notice, Thread};

fn checkout() -> PathBuf {
    std::env::var_os("TRCODE_PLUGIN_PYTHON_DEBUG_DIR")
        .map(PathBuf::from)
        .expect("set TRCODE_PLUGIN_PYTHON_DEBUG_DIR to a checkout of trcode-plugin-python-debug with the module built")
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
#[ignore = "needs a checkout of the plugin with its module built: TRCODE_PLUGIN_PYTHON_DEBUG_DIR"]
fn the_real_module_asks_for_no_build_and_gives_debugpy_the_file_and_the_folder() {
    let checkout = checkout();
    let manifest: Manifest =
        toml::from_str(&fs::read_to_string(checkout.join("manifest.toml")).unwrap()).unwrap();
    let module = fs::read(
        checkout.join("target/wasm32-unknown-unknown/release/trcode_plugin_python_debug.wasm"),
    )
    .expect("the module is built");
    let rig = rig();
    let project = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    rig.runtime.set_workspace(root.clone(), true);
    rig.runtime.load_with(
        "python-debug",
        module,
        [Capability::DebugAdapter],
        Thread::Shared,
        Vec::new(),
    );
    rig.runtime
        .set_debugger("python-debug", manifest.debugger.unwrap().launch_keys);

    rig.runtime.send(
        "python-debug",
        ToPlugin::DebugPrepare {
            request: 1,
            file: "tools/run.py".to_owned(),
            root: root.display().to_string(),
            platform: "linux-x86_64".to_owned(),
            config: None,
        },
    );
    let (build, state) = next(&rig, |notice| match notice {
        Notice::DebugBuild { build, state, .. } => Some((build, state)),
        _ => None,
    });
    assert_eq!(build, None, "Python is not built");

    rig.runtime
        .send("python-debug", ToPlugin::DebugLaunch { request: 2, state });
    let settings = next(&rig, |notice| match notice {
        Notice::DebugSettings { settings, .. } => Some(settings),
        _ => None,
    });
    assert!(
        settings.dropped.is_empty(),
        "every key it gives is one its manifest lists: {:?}",
        settings.dropped
    );
    assert_eq!(
        settings.kept["program"],
        format!("{}/tools/run.py", root.display())
    );
    assert_eq!(settings.kept["console"], "integratedTerminal");
}
