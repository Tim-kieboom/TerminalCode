//! How the text of an editor is dressed: which spaces and tabs get a mark, what the line
//! numbers count, and where the column guides are. The settings `render_whitespace`,
//! `line_numbers` and `rulers`.

use std::sync::Arc;

use serde::Deserialize;

/// Which spaces and tabs are drawn with a mark.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum RenderWhitespace {
    #[default]
    None,
    /// Every tab.
    Tabs,
    /// The spaces and tabs at the end of a line.
    Trailing,
    /// Every space and tab.
    All,
}

/// What the numbers left of the text say.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum LineNumbers {
    #[default]
    On,
    /// The cursor's line has its number, the others how far they are from it.
    Relative,
    /// No numbers: only the column of the marks is left.
    Off,
}

/// What an editor view is told to draw besides the text.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct DisplayOptions {
    pub(crate) whitespace: RenderWhitespace,
    pub(crate) line_numbers: LineNumbers,
    /// Display columns (counted from 1) after which a faint line is drawn.
    pub(crate) rulers: Arc<[u16]>,
}
