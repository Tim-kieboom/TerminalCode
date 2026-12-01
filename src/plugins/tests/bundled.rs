//! The plugins that ship with the editor: their modules are the ones their source makes, they
//! are good manifests, and they are what they say.

use std::fs;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::plugin_api::Capability;
use crate::plugins::bundled::ALL;
use crate::plugins::install::hex;
use crate::plugins::manifest::{Host, read_bundled};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Every file under `folder` (relative to the repository) that is not a test, as the build script
/// lists them: sorted by path, bytewise.
fn sources_under(folder: &str, found: &mut Vec<String>) {
    let path = repo().join(folder);
    if path.is_file() {
        found.push(folder.to_owned());
        return;
    }
    for entry in fs::read_dir(&path).unwrap().filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        let child = format!("{folder}/{name}");
        match entry.path().is_dir() {
            true if name == "tests" => {}
            true => sources_under(&child, found),
            false if name == "tests.rs" => {}
            false => found.push(child),
        }
    }
}

/// The hash of what the Rust debugger's module is built from.
fn sources_hash() -> String {
    let mut files = Vec::new();
    for folder in [
        "crates/rust-debug/src",
        "crates/rust-debug/Cargo.toml",
        "crates/rust-debug/manifest.toml",
        "crates/plugin-api/src",
        "crates/plugin-api/Cargo.toml",
    ] {
        sources_under(folder, &mut files);
    }
    files.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
    let mut hash = Sha256::new();
    for file in files {
        // Without the carriage returns a checkout on Windows may have put in (as the script does).
        let text: Vec<u8> = fs::read(repo().join(file))
            .unwrap()
            .into_iter()
            .filter(|byte| *byte != b'\r')
            .collect();
        hash.update(text);
    }
    hex(&hash.finalize())
}

#[test]
fn a_bundled_module_is_built_from_the_source_that_is_in_the_repository() {
    let recorded = fs::read_to_string(repo().join("crates/rust-debug/bundled/SOURCES.sha256"))
        .unwrap()
        .trim()
        .to_owned();

    assert_eq!(
        sources_hash(),
        recorded,
        "the Rust debugger or the plugin API changed since its module was built: run scripts/build-bundled-plugins.sh and commit the result"
    );
}

#[test]
fn a_bundled_module_is_webassembly() {
    for bundled in ALL {
        assert!(bundled.module.starts_with(b"\0asm"), "not a module");
        assert!(
            bundled.module.len() < 2 * 1024 * 1024,
            "a module this big is a mistake"
        );
    }
}

#[test]
fn every_bundled_manifest_is_good_and_has_a_module_that_it_names() {
    for bundled in ALL {
        let installed = read_bundled(
            bundled.manifest,
            bundled.module,
            Path::new("/plugins"),
            Host::THIS,
        )
        .unwrap();

        assert_eq!(installed.module().unwrap(), bundled.module);
        assert!(!installed.manifest.wasm.is_empty());
    }
}

#[test]
fn the_rust_debugger_is_a_debugger_of_rs_files_that_builds_with_cargo_and_starts_lldb_dap() {
    let rust = ALL
        .iter()
        .map(|bundled| {
            read_bundled(
                bundled.manifest,
                bundled.module,
                Path::new("/p"),
                Host::THIS,
            )
            .unwrap()
        })
        .find(|installed| installed.id() == "rust-debug")
        .expect("the Rust debugger is bundled");

    assert_eq!(
        rust.capabilities,
        [Capability::ProcessRun, Capability::DebugAdapter]
    );
    let debugger = rust.manifest.debugger.as_ref().unwrap();
    assert_eq!(debugger.extensions, ["rs"]);
    assert_eq!(debugger.command, ["lldb-dap"]);
    assert!(
        debugger.assets.is_empty(),
        "lldb-dap is the user's, not downloaded"
    );
    assert_eq!(rust.run.len(), 1);
    assert_eq!(rust.run[0].as_str(), "cargo build *");
    assert!(!rust.manifest.view, "it has no pane");
}
