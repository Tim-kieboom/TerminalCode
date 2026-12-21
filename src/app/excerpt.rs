//! The excerpt tab, as far as the app takes part in it: making the lists of snippets.

use std::path::PathBuf;
use std::time::Instant;

use super::App;
use crate::components::errors::{ErrorTarget, Problem, excerpt_items};
use crate::components::workspace::{ExcerptItem, ExcerptSource};

/// How many lines of each file the demo list takes.
const DEMO_LINES: usize = 6;

/// What the error view tells about itself when it opens.
const ERRORS_NOTE: &str = "Errors: what the language servers published; some check only open files. Refresh to make the list again";

impl App {
    /// Opens an excerpt tab with the first lines of every open file. A list made by hand: the
    /// tab is tried out before the diff and the error views make real ones.
    pub(super) fn open_excerpt_demo(&mut self) {
        let items = self.demo_items();
        if items.len() < 2 {
            self.state
                .notify("the demo needs two or more open files: open some first");
            return;
        }
        self.open_excerpt_of(ExcerptSource::Demo, items);
    }

    /// Opens an excerpt tab with the lines around every problem the language servers have
    /// published.
    pub(super) fn open_excerpt_errors(&mut self) {
        let items = self.error_items();
        if items.is_empty() {
            self.state.notify(
                "no problems published (servers such as pylsp only check the files that are open)",
            );
            return;
        }
        if self.open_excerpt_of(ExcerptSource::Errors, items) {
            self.state.notify(ERRORS_NOTE);
        }
    }

    /// Shows the whole file of the snippet the cursor is in, in an ordinary tab.
    pub(super) fn open_excerpt_file(&mut self) {
        self.mark_jump();
        if !self.state.workspace_mut().open_snippet_file() {
            self.state.notify("this is not an excerpt tab");
        }
    }

    /// Makes the list of the excerpt tab in front again.
    pub(super) fn refresh_excerpt(&mut self) {
        let items = match self.state.workspace().excerpt_source() {
            Some(ExcerptSource::Demo) => self.demo_items(),
            Some(ExcerptSource::Errors) => self.error_items(),
            Some(ExcerptSource::Changes) => {
                self.ask_changes();
                return;
            }
            Some(ExcerptSource::Commit) => {
                self.state
                    .notify("a commit does not change: nothing to refresh");
                return;
            }
            None => {
                self.state.notify("this is not an excerpt tab");
                return;
            }
        };
        if let Err(reason) = self.state.workspace_mut().refresh_excerpt(items) {
            self.state.notify(reason);
        }
    }

    fn open_excerpt_of(&mut self, source: ExcerptSource, items: Vec<ExcerptItem>) -> bool {
        match self.state.workspace_mut().open_excerpt(source, items) {
            Ok(()) => true,
            Err(reason) => {
                self.state.notify(reason);
                false
            }
        }
    }

    fn demo_items(&self) -> Vec<ExcerptItem> {
        let mut paths = self.state.workspace().open_paths();
        paths.sort();
        paths
            .into_iter()
            .map(|path| ExcerptItem {
                path,
                first_line: 0,
                lines: DEMO_LINES,
                note: None,
                ..ExcerptItem::default()
            })
            .collect()
    }

    /// After a save: drops the snippets of the error view whose problems are gone, once the
    /// servers are done checking (a checker clears its problems when it starts, so a list
    /// looked at then would look fixed).
    pub(super) fn drop_fixed_excerpts(&mut self) {
        if !self.state.workspace_mut().fixed_check_due(Instant::now()) || self.lsp_is_busy() {
            return;
        }
        let problems: Vec<(PathBuf, usize)> = self
            .error_problems()
            .into_iter()
            .map(|problem| (problem.path, problem.line))
            .collect();
        let dropped = self.state.workspace_mut().drop_fixed_snippets(&problems);
        if dropped.snippets > 0 {
            self.needs_redraw = true;
        }
        if dropped.closed_tabs > 0 {
            self.state.notify("the problems in the list are all fixed");
        }
    }

    /// Whether a language server says it is working on something (the status bar's text has
    /// the job after the name of the server).
    fn lsp_is_busy(&self) -> bool {
        self.state
            .lsp_status()
            .is_some_and(|status| status.contains(": "))
    }

    fn error_items(&self) -> Vec<ExcerptItem> {
        excerpt_items(self.error_problems())
    }

    fn error_problems(&self) -> Vec<Problem> {
        let workspace = self.state.workspace();
        self.state
            .error_rows()
            .into_iter()
            .filter_map(|row| {
                let path = match &row.target {
                    ErrorTarget::File(path) => path.clone(),
                    ErrorTarget::Document(document) => {
                        let (path, _, _) = workspace.document_info(*document)?;
                        PathBuf::from(path?)
                    }
                };
                Some(Problem {
                    path,
                    line: row.position.line,
                    severity: row.severity,
                    message: row.message,
                })
            })
            .collect()
    }
}
