//! The commit view: what one commit changed, as read-only snippets of an excerpt tab. Git is
//! asked on a thread (a commit has up to 200 files, each read from git's objects); the answer
//! comes as `Event::GitCommit`. See "Changes button and commit history" in `docs/design.md`.

use super::App;
use super::plugins::refused;
use super::state::Focus;
use crate::components::popups::name_prompt::NamePrompt;
use crate::components::workspace::commit_items;
use crate::event::Event;
use crate::files::paths::without_verbatim_prefix;
use crate::git::commit::{CommitDiff, LogEntry};
use crate::plugin_api::{GitCommit, Refusal, ToPlugin};

impl App {
    /// "Git: Open Commit...": asks which commit.
    pub(super) fn ask_for_commit(&mut self) {
        if self.state.git_status().is_none() {
            self.state
                .notify("there is no git repository here to look in");
            return;
        }
        self.state.open_name_prompt(NamePrompt::open_commit());
    }

    /// Shows what the commit `rev` changed (a hash, a branch, `HEAD~2`) in the commit tab.
    pub(crate) fn open_commit(&mut self, rev: &str, take_keyboard: bool) {
        let Some(status) = self.state.git_status() else {
            self.state
                .notify("there is no git repository here to look in");
            return;
        };
        let Some(events) = self.background.sender() else {
            return;
        };
        let root = without_verbatim_prefix(&status.root);
        let rev = rev.to_owned();
        let (git, _) = self.git_tool();
        std::thread::spawn(move || {
            let result = git
                .commit_diff(&root, &rev)
                .map_err(|error| error.to_string());
            let _ = events.blocking_send(Event::GitCommit {
                result,
                take_keyboard,
            });
        });
    }

    /// Git answered: the commit tab shows the commit, or the user is told why not.
    pub(super) fn git_commit_answer(
        &mut self,
        result: Result<CommitDiff, String>,
        take_keyboard: bool,
    ) {
        let diff = match result {
            Ok(diff) => diff,
            Err(reason) => {
                self.state.notify_error(reason);
                return;
            }
        };
        let list = commit_items(&diff.files);
        if list.items.is_empty() {
            self.state.notify(format!(
                "{} {}: no file to show in it",
                diff.short(),
                diff.subject
            ));
            return;
        }
        let mut notes = Vec::new();
        if diff.more > 0 {
            notes.push(format!("{} more files not shown", diff.more));
        }
        if list.skipped > 0 {
            notes.push(format!(
                "{} left out: not text or too large to compare",
                list.skipped
            ));
        }
        let title = match notes.is_empty() {
            true => format!("{} {}", diff.short(), diff.subject),
            false => format!("{} {} ({})", diff.short(), diff.subject, notes.join(", ")),
        };
        match self.state.workspace_mut().show_commit(title, list.items) {
            Ok(()) => {
                // A tab the user asked for takes the keyboard; one a plugin's list asked for
                // leaves it there, so that the list goes on to the next commit.
                if take_keyboard {
                    self.state.set_focus(Focus::Editor);
                }
                if !notes.is_empty() {
                    self.state.notify(notes.join(", "));
                }
            }
            Err(reason) => self.state.notify_error(reason),
        }
        self.needs_redraw = true;
    }

    /// A plugin asked for a page of the log: git is asked on a thread, and the plugin is told
    /// when it has answered.
    pub(super) fn plugin_git_log(
        &mut self,
        plugin: &str,
        request: u64,
        offset: usize,
        limit: usize,
    ) {
        let Some(status) = self.state.git_status() else {
            self.send_to_plugin(plugin, refused(request, Refusal::NoRepository));
            return;
        };
        let Some(events) = self.background.sender() else {
            return;
        };
        let root = without_verbatim_prefix(&status.root);
        let plugin: Box<str> = plugin.into();
        let (git, _) = self.git_tool();
        std::thread::spawn(move || {
            let result = git
                .log(&root, offset, limit)
                .map_err(|error| error.to_string());
            let _ = events.blocking_send(Event::GitLog {
                plugin,
                request,
                result,
            });
        });
    }

    /// Git gave the page of the log a plugin asked for.
    pub(super) fn git_log_answer(
        &mut self,
        plugin: &str,
        request: u64,
        result: Result<(Vec<LogEntry>, bool), String>,
    ) {
        let message = match result {
            Ok((entries, more)) => ToPlugin::GitLog {
                request,
                commits: entries
                    .into_iter()
                    .map(|entry| {
                        GitCommit::new(entry.hash, entry.subject, entry.author, entry.date)
                    })
                    .collect(),
                more,
            },
            Err(detail) => refused(request, Refusal::Failed { detail }),
        };
        self.send_to_plugin(plugin, message);
    }

    /// A plugin asked to show what a commit changed: the commit view is made, and the plugin
    /// told that it is being made (git answers on a thread; "not a commit" is said to the
    /// user).
    pub(super) fn plugin_open_commit(&mut self, plugin: &str, request: u64, hash: &str) {
        if self.state.git_status().is_none() {
            self.send_to_plugin(plugin, refused(request, Refusal::NoRepository));
            return;
        }
        self.open_commit(hash, false);
        self.send_to_plugin(plugin, ToPlugin::Done { request });
    }
}
