//! The debugger of Rust, a plugin that ships with the editor (see "Debuggers from plugins" in
//! `docs/design.md`). The editor tells it which run configuration the user chose (a binary or an
//! example of a cargo package, with its arguments, variables and folder); it answers with the
//! `cargo build` that makes the program, and then with the settings `lldb-dap` is started with.
//! The editor runs the build in its terminal tab, starts `lldb-dap` and keeps the session: this
//! only knows cargo.
//!
//! The logic is in [`RustDebug`], which answers messages with messages and knows nothing of
//! WebAssembly; the last line makes it the module.

pub use debugger::RustDebug;

mod debugger;
#[cfg(test)]
mod tests;

trcode_plugin_api::export_plugin!(RustDebug);
