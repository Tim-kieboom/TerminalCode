//! The excerpt tab, as far as the app takes part in it.

use super::App;
use crate::components::workspace::ExcerptItem;

/// How many lines of each file the demo list takes.
const DEMO_LINES: usize = 6;

impl App {
    /// Opens an excerpt tab with the first lines of every open file. A list made by hand: the
    /// tab is tried out before the diff and the error views make real ones.
    pub(super) fn open_excerpt_demo(&mut self) {
        let mut paths = self.state.workspace().open_paths();
        paths.sort();
        if paths.len() < 2 {
            self.state
                .notify("the demo needs two or more open files: open some first");
            return;
        }
        let items = paths
            .into_iter()
            .map(|path| ExcerptItem {
                path,
                first_line: 0,
                lines: DEMO_LINES,
            })
            .collect();
        if let Err(reason) = self.state.workspace_mut().open_excerpt(items) {
            self.state.notify(reason);
        }
    }
}
