//! The bundles of the published index (<https://github.com/Tim-kieboom/trcode-plugins>), read and
//! installed for real: ignored unless asked for, since it downloads the plugins of the bundle from
//! GitHub into a folder of its own (nothing of the user's is touched).
//!
//! ```text
//! cargo test -p terminal_code real_bundles -- --ignored
//! ```

use std::sync::atomic::AtomicBool;

use crate::plugins::index::{Availability, INDEX_URL};
use crate::plugins::install::{self, Policy};
use crate::plugins::manifest::Host;

#[test]
#[ignore = "downloads the plugins of the Go bundle from GitHub"]
fn the_go_bundle_of_the_published_index_installs_member_by_member() {
    let cancel = AtomicBool::new(false);
    let index = install::fetch_index(INDEX_URL, Policy::GITHUB, None, &cancel).unwrap();

    let ids: Vec<&str> = index
        .bundles
        .iter()
        .map(|bundle| bundle.id.as_str())
        .collect();
    assert!(
        ["go", "python", "rust"].iter().all(|id| ids.contains(id)),
        "{ids:?}"
    );
    let go = index
        .bundles
        .iter()
        .find(|bundle| bundle.id == "go")
        .unwrap();
    assert_eq!(
        go.members,
        ["go-syntax", "go-adapter", "go-debug", "test-ui"]
    );

    let folder = tempfile::tempdir().unwrap();
    for id in &go.members {
        let entry = index.entry(id).unwrap();
        assert_eq!(
            entry.availability(Host::THIS),
            Availability::Ready,
            "{id} {} needs more than this editor",
            entry.version
        );
        let installed = install::install(
            entry,
            folder.path(),
            Host::THIS,
            Policy::GITHUB,
            &cancel,
            |_| {},
        )
        .unwrap_or_else(|error| panic!("{id}: {error}"));
        assert_eq!(installed.id(), id.as_str());
        eprintln!("{id} {} installed", installed.manifest.version);
    }

    // A debugger and an adapter that says which languages it is for are what they should be.
    let debug = std::fs::read_to_string(folder.path().join("go-debug/manifest.toml")).unwrap();
    assert!(
        debug.contains("[debugger]") && debug.contains("\"go\""),
        "{debug}"
    );
    for id in &go.members {
        assert!(
            folder.path().join(id).join("installed.json").is_file(),
            "{id}"
        );
    }
}
