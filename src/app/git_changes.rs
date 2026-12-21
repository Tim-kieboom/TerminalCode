//! The changes view: every file changed against `HEAD`, as snippets of an excerpt tab. The
//! comparison runs in the background (it asks git for the old text of each file); the answer
//! comes as `Event::GitChanges`. See "The excerpt tab" in `docs/design.md`.

use super::App;
use super::plugins::refused;
use crate::components::workspace::{ExcerptSource, change_items};
use crate::event::Event;
use crate::files::paths::without_verbatim_prefix;
use crate::git::changes::{ChangedFile, compare};
use crate::plugin_api::{Refusal, ToPlugin};

impl App {
    /// "Git: Open Changes", and the refresh of that tab: starts the comparison.
    pub(super) fn ask_changes(&mut self) {
        let Some(status) = self.state.git_status() else {
            self.state
                .notify("there is no git repository here to compare with");
            return;
        };
        let Some(events) = self.background.sender() else {
            return;
        };
        let root = without_verbatim_prefix(&status.root);
        let entries = status.entries.clone();
        let open = self.state.workspace().unsaved_texts();
        let (git, _) = self.git_tool();
        std::thread::spawn(move || {
            let files = compare(&git, &root, &entries, &open);
            let _ = events.blocking_send(Event::GitChanges { files });
        });
    }

    /// A plugin asked for the changes view: it is answered once the comparison has started,
    /// not when the tab is there (the comparison runs in the background).
    pub(super) fn plugin_open_changes(&mut self, plugin: &str, request: u64) {
        if self.state.git_status().is_none() {
            self.send_to_plugin(plugin, refused(request, Refusal::NoRepository));
            return;
        }
        self.ask_changes();
        self.send_to_plugin(plugin, ToPlugin::Done { request });
    }

    /// The comparison is done: opens the changes tab, or makes the list of the one there is again.
    pub(super) fn git_changes_answer(&mut self, files: Vec<ChangedFile>) {
        let list = change_items(&files);
        if list.skipped > 0 {
            self.state.notify(format!(
                "{} changed files are left out: they are not text or too large to compare",
                list.skipped
            ));
        }
        if list.items.is_empty() {
            if list.skipped == 0 {
                self.state.notify("no changes against HEAD");
            }
            return;
        }
        let items = list.items;
        let outcome = match self
            .state
            .workspace_mut()
            .refresh_excerpt_of(ExcerptSource::Changes, items.clone())
        {
            Some(result) => result,
            // A new tab shows the old text on the left, as a diff tab does.
            None => self
                .state
                .workspace_mut()
                .open_excerpt(ExcerptSource::Changes, items)
                .inspect(|()| {
                    self.state.workspace_mut().set_excerpt_split(true);
                }),
        };
        if let Err(reason) = outcome {
            self.state.notify(reason);
        }
        self.needs_redraw = true;
    }

    /// "Excerpt: Toggle Split View": the old text next to the new one, or above it.
    pub(super) fn toggle_excerpt_split(&mut self) {
        match self.state.workspace().excerpt_is_split() {
            Some(split) => {
                self.state.workspace_mut().set_excerpt_split(!split);
            }
            None => self.state.notify("this is not an excerpt tab"),
        }
    }

    /// "Excerpt: Revert Hunk": puts back the old lines, and makes the list again.
    pub(super) fn revert_excerpt_hunk(&mut self) {
        match self.state.workspace_mut().revert_hunk() {
            Ok(()) => self.ask_changes(),
            Err(reason) => self.state.notify(reason),
        }
    }
}
