//! The snippets of the error view: the lines around each problem the servers published.

use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::components::workspace::ExcerptItem;
use crate::lsp::Severity;

/// How many lines are shown above and below a problem.
const CONTEXT_LINES: usize = 3;

/// One problem, as far as a snippet needs to know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Problem {
    pub(crate) path: PathBuf,
    /// The line it is on, from 0.
    pub(crate) line: usize,
    pub(crate) severity: Severity,
    pub(crate) message: String,
}

/// The snippets for `problems`: each with some lines around it, the files in order, and
/// problems whose lines overlap or touch in one snippet. The note of a snippet is its worst
/// problem, and how many more there are.
pub(crate) fn excerpt_items(problems: Vec<Problem>) -> Vec<ExcerptItem> {
    let mut by_file: BTreeMap<PathBuf, Vec<Problem>> = BTreeMap::new();
    for problem in problems {
        by_file
            .entry(problem.path.clone())
            .or_default()
            .push(problem);
    }

    let mut items = Vec::new();
    for (path, mut problems) in by_file {
        problems.sort_by_key(|problem| problem.line);
        let mut current: Option<Group> = None;
        for problem in problems {
            let first = problem.line.saturating_sub(CONTEXT_LINES);
            let last = problem.line + CONTEXT_LINES;
            match current.as_mut() {
                Some(group) if first <= group.last + 1 => {
                    group.last = group.last.max(last);
                    group.problems.push(problem);
                }
                _ => {
                    items.extend(current.take().map(|group| group.into_item(&path)));
                    current = Some(Group {
                        first,
                        last,
                        problems: vec![problem],
                    });
                }
            }
        }
        items.extend(current.map(|group| group.into_item(&path)));
    }
    items
}

/// The problems that share one snippet.
struct Group {
    first: usize,
    last: usize,
    problems: Vec<Problem>,
}

impl Group {
    fn into_item(self, path: &std::path::Path) -> ExcerptItem {
        ExcerptItem {
            path: path.to_path_buf(),
            first_line: self.first,
            lines: self.last - self.first + 1,
            note: Some(note_of(&self.problems)),
            ..ExcerptItem::default()
        }
    }
}

/// `error: message`, with `(+2 more)` when the snippet has more problems.
fn note_of(problems: &[Problem]) -> String {
    let Some(worst) = problems.iter().min_by_key(|problem| problem.severity) else {
        return String::new();
    };
    let message = worst.message.lines().next().unwrap_or_default();
    let more = match problems.len() {
        1 => String::new(),
        count => format!(" (+{} more)", count - 1),
    };
    format!("{}: {message}{more}", label(worst.severity))
}

fn label(severity: Severity) -> &'static str {
    match severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Information => "info",
        Severity::Hint => "hint",
    }
}
