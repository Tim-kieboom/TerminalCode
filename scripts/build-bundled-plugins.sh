#!/usr/bin/env bash
# Builds the plugins that ship with the editor to WebAssembly and puts the modules where the
# editor embeds them (`crates/<plugin>/bundled/`). Run it after changing a bundled plugin, or the
# plugin API it is built on, and commit the result: the editor's own build has no wasm toolchain,
# and a test (`plugins::bundled`) fails when a module is older than its source.
#
#   nix develop -c scripts/build-bundled-plugins.sh      # or any shell with the wasm32 target
set -euo pipefail
cd "$(dirname "$0")/.."

cargo build -p trcode-rust-debug --target wasm32-unknown-unknown --release
mkdir -p crates/rust-debug/bundled
cp target/wasm32-unknown-unknown/release/trcode_rust_debug.wasm crates/rust-debug/bundled/rust_debug.wasm

# What the module was built from, so that the test can tell when it is old: the plugin and the
# plugin API it uses, without their tests, with the carriage returns left out (a checkout on Windows
# may have them in the text files; they do not change what is built). The test makes the same list
# (src/plugins/tests/bundled.rs).
LC_ALL=C find \
  crates/rust-debug/src crates/rust-debug/Cargo.toml crates/rust-debug/manifest.toml \
  crates/plugin-api/src crates/plugin-api/Cargo.toml \
  -type f -not -path '*/tests/*' -not -name tests.rs \
  | LC_ALL=C sort | xargs cat | tr -d '\r' | sha256sum | cut -d' ' -f1 > crates/rust-debug/bundled/SOURCES.sha256
echo "built crates/rust-debug/bundled/rust_debug.wasm ($(wc -c < crates/rust-debug/bundled/rust_debug.wasm) bytes)"
