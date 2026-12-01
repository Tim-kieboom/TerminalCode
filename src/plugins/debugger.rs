//! What a plugin that is the debugger of some files may hand the editor: the settings the
//! adapter is started with, kept to the keys its manifest lists (`launch_keys`). The settings of
//! a debug adapter can run programs (`buildFlags`, `preRunCommands`), so a plugin that may not
//! run a command must not be able to do it through them; a key that is not listed is dropped
//! and the user is told which.

use std::collections::HashMap;

use serde_json::{Map, Value};

use crate::plugin_api::Refusal;

/// The settings a plugin gave, kept to what it may give.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Settings {
    /// The keys that were allowed, with their values.
    pub(crate) kept: Map<String, Value>,
    /// The keys that were not, in the order of their names.
    pub(crate) dropped: Vec<String>,
}

#[derive(Debug, Default)]
pub(super) struct Debuggers {
    /// The plugins that are a debugger, with the keys of the settings each may give.
    keys: HashMap<Box<str>, Vec<String>>,
}

impl Debuggers {
    /// `plugin` is a debugger whose settings may have the keys `keys`.
    pub(super) fn allow(&mut self, plugin: &str, keys: Vec<String>) {
        self.keys.insert(plugin.into(), keys);
    }

    /// `plugin` is gone, or is not a debugger any more.
    pub(super) fn forget(&mut self, plugin: &str) {
        self.keys.remove(plugin);
    }

    /// Whether `plugin` is a debugger.
    pub(super) fn is_debugger(&self, plugin: &str) -> bool {
        self.keys.contains_key(plugin)
    }

    /// The settings `text` (a JSON object) as far as `plugin` may give them.
    pub(super) fn keep(&self, plugin: &str, text: &str) -> Result<Settings, Refusal> {
        let allowed = self.keys.get(plugin).map_or(&[][..], Vec::as_slice);
        let Value::Object(given) =
            serde_json::from_str(text).map_err(|error| Refusal::BadArgument {
                detail: format!("the settings are not JSON: {error}"),
            })?
        else {
            return Err(Refusal::BadArgument {
                detail: "the settings are a JSON object".to_owned(),
            });
        };
        let mut kept = Map::new();
        let mut dropped = Vec::new();
        for (key, value) in given {
            match allowed.contains(&key) {
                true => {
                    kept.insert(key, value);
                }
                false => dropped.push(key),
            }
        }
        Ok(Settings { kept, dropped })
    }
}
