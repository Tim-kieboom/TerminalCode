//! Plugins that ship with the editor: their modules are embedded in the binary, built ahead of
//! time (`scripts/build-bundled-plugins.sh`; the editor's own build has no wasm toolchain) and
//! checked in, and they are on from the first start without a question, because they are part of
//! the editor and what they ask to do is what the editor does for the user. They are listed in
//! the plugin manager like any other and can be turned off there. A plugin of the user's with the
//! same id (a folder in the plugins folder) takes the place of the bundled one.

/// A plugin that is part of the editor.
pub(crate) struct Bundled {
    /// Its manifest, as written in the plugin's crate.
    pub manifest: &'static str,
    /// Its module.
    pub module: &'static [u8],
}

/// Every bundled plugin.
pub(crate) const ALL: &[Bundled] = &[Bundled {
    manifest: include_str!("../../crates/rust-debug/manifest.toml"),
    module: include_bytes!("../../crates/rust-debug/bundled/rust_debug.wasm"),
}];
