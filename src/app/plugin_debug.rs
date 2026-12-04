//! What a plugin may ask of the editor that shows something or starts something: a popup of
//! text, and a program under the debugger (plugin API 1.11).

use std::path::PathBuf;

use super::App;
use super::debug_plugin::Asked;
use super::state::Popup;
use crate::components::popups::plugin_readme::Readme;
use crate::plugin_api::{DebugConfig, Refusal, ToPlugin};

impl App {
    /// A plugin has text to show. It is not shown over another popup (a plugin does not take
    /// the screen from what the user is doing).
    pub(super) fn plugin_text_popup(&mut self, plugin: &str, title: String, text: String) {
        if !matches!(self.state.popup(), Popup::None) {
            return;
        }
        let title = match title.trim() {
            "" => plugin.to_owned(),
            title => title.to_owned(),
        };
        self.state.open_plugin_readme(Readme::plain(title, text));
    }

    /// A plugin with the capability asks to debug a program it built, in a folder that is trusted:
    /// the debugger plugin of its language starts the session, as for the Debug key (with nothing
    /// to build), in the tab of the debugger. The plugin that asked is told whether the session
    /// started. What the session does is the Debug pane's, as for the project's own.
    pub(super) fn plugin_debug(
        &mut self,
        plugin: &str,
        request: u64,
        (program, language, args, env): (String, String, Vec<String>, Vec<String>),
        cwd: PathBuf,
    ) {
        if self.debug_active() || self.debug_starting() {
            self.send_to_plugin(
                plugin,
                ToPlugin::Refused {
                    request,
                    reason: Refusal::Busy,
                },
            );
            return;
        }
        let language = match language.trim().trim_start_matches('.') {
            "" => "rs".to_owned(),
            language => language.to_owned(),
        };
        let debugger = match self.debugger_for_extension(&language) {
            Ok(Some(debugger)) => debugger,
            Ok(None) => {
                let why = format!(
                    "no debugger turned on for .{language} files: install or turn one on in Plugins: Manage"
                );
                self.plugin_debug_failed(plugin, request, &why);
                return;
            }
            Err(why) => {
                self.plugin_debug_failed(plugin, request, &why);
                return;
            }
        };
        let mut config = DebugConfig::new(format!("{plugin}: debug"));
        config.program = Some(program);
        config.args = args;
        config.env = env;
        config.cwd = cwd.display().to_string();
        let asked = Asked {
            plugin: plugin.into(),
            request,
            config,
        };
        self.start_asked_session(&debugger, asked);
    }

    fn plugin_debug_failed(&self, plugin: &str, request: u64, detail: &str) {
        self.send_to_plugin(
            plugin,
            ToPlugin::Refused {
                request,
                reason: Refusal::Failed {
                    detail: detail.to_owned(),
                },
            },
        );
    }
}
