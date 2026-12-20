//! The excerpt tab, as far as the app takes part in it: making the lists of snippets.

use std::path::PathBuf;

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

    /// Makes the list of the excerpt tab in front again.
    pub(super) fn refresh_excerpt(&mut self) {
        let items = match self.state.workspace().excerpt_source() {
            Some(ExcerptSource::Demo) => self.demo_items(),
            Some(ExcerptSource::Errors) => self.error_items(),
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
            })
            .collect()
    }

    fn error_items(&self) -> Vec<ExcerptItem> {
        let workspace = self.state.workspace();
        let problems = self
            .state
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
            .collect();
        excerpt_items(problems)
    }
}
