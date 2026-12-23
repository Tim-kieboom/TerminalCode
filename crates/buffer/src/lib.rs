use std::borrow::Cow;
use std::path::{Path, PathBuf};

use ropey::Rope;
use unicode_segmentation::UnicodeSegmentation;

pub use encoding::{Encoding, Unmappable};
pub use error::BufferError;
pub use file::DiskChange;
pub use file::FileError;
pub use file::StagedWrite;

use edit::AppliedEdit;
pub use edit::Edit;
pub use edit::EditInfo;
use file::Disk;
use history::History;
pub use line_ending::LineEnding;
pub use position::Point;
pub use position::Position;
pub use selection::{Selection, Selections};

mod edit;
mod encoding;
mod error;
mod file;
mod history;
mod line_ending;
mod position;
mod selection;
#[cfg(test)]
mod tests;

/// Text of one file. Lines end with `\n` or `\r\n`.
///
/// All changes go through [`Buffer::apply`], which bumps `version` (loading from
/// disk with [`Buffer::reload`] replaces everything and bumps it too); anything
/// computed from the text (highlighting, plugin snapshots) carries the
/// version it saw so stale results can be discarded.
#[derive(Debug, Default)]
pub struct Buffer {
    rope: Rope,
    version: u64,
    saved_version: u64,
    line_ending: LineEnding,
    /// How the file's bytes were read, and are written back.
    encoding: Encoding,
    path: Option<PathBuf>,
    history: History,
    edit_log: Vec<EditInfo>,
    /// What the file held when this buffer last read or wrote it.
    disk: Disk,
    /// Whether edits are locked (the file is read-only). Undo and redo still work.
    read_only: bool,
    /// Locked by the app, not by the file: a file opened read-only on purpose (the
    /// source of the standard library), which stays locked whatever the file system says.
    locked: bool,
    /// The user asked to edit a file that is read-only to them (to save it as
    /// root): the file permissions do not lock the text again.
    unlocked: bool,
    /// What a buffer with no file is called, when it is not just `[no name]`.
    title: Option<String>,
}

impl Buffer {
    pub fn from_text(text: &str) -> Self {
        Self {
            rope: Rope::from_str(text),
            version: 0,
            saved_version: 0,
            line_ending: LineEnding::detect(text),
            encoding: Encoding::Utf8,
            path: None,
            history: History::default(),
            edit_log: Vec::new(),
            disk: Disk::Unknown,
            read_only: false,
            locked: false,
            unlocked: false,
            title: None,
        }
    }

    /// A locked copy of text that has no file (the defaults of a config file whose
    /// folder is not writable). It can be read and copied from, not edited or saved.
    pub fn defaults_copy(text: &str, title: impl Into<String>) -> Self {
        let mut buffer = Self::from_text(text);
        buffer.read_only = true;
        buffer.title = Some(title.into());
        buffer
    }

    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// Names a buffer that has no file.
    pub fn set_title(&mut self, title: impl Into<String>) {
        self.title = Some(title.into());
    }

    /// Locks the text against edits, or unlocks it. Undo and redo are not edits
    /// in this sense: they only take back or bring back what was typed.
    pub fn set_read_only(&mut self, read_only: bool) {
        self.read_only = read_only;
    }

    /// Makes the lock follow the file's permissions, and says whether it is on.
    /// A buffer with no file keeps the lock it has.
    pub fn sync_read_only(&mut self) -> bool {
        if self.path.is_some() {
            self.read_only = (self.file_is_read_only() && !self.unlocked) || self.locked;
        }
        self.read_only
    }

    /// Locks the text for good, whatever the file's permissions say.
    pub fn lock(&mut self) {
        self.locked = true;
        self.read_only = true;
    }

    /// Lets the text of a file that is read-only to the user be edited, which
    /// saving then needs root for. A buffer the app locked stays locked. Whether
    /// the text can be edited now.
    pub fn unlock_for_root(&mut self) -> bool {
        if self.locked {
            return false;
        }
        self.unlocked = true;
        self.read_only = false;
        true
    }

    /// The text was written to the file by someone else on the buffer's behalf
    /// (a save as root): the file holds `text` now, and the buffer is saved when
    /// nothing changed since `version`.
    pub fn wrote_elsewhere(&mut self, text: &str, version: u64) {
        self.disk = Disk::Content(file::fingerprint(text.as_bytes()));
        if self.version == version {
            self.saved_version = self.version;
        }
    }

    /// Whether the app locked it (see [`Buffer::lock`]).
    pub fn is_locked(&self) -> bool {
        self.locked
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// Increases on every change, so cached results can tell they are stale.
    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn line_ending(&self) -> LineEnding {
        self.line_ending
    }

    /// Makes new lines, and the lines the editor adds, end this way. The text is
    /// not touched: converting it is an edit the caller makes.
    pub fn set_line_ending(&mut self, line_ending: LineEnding) {
        self.line_ending = line_ending;
    }

    pub fn encoding(&self) -> Encoding {
        self.encoding
    }

    /// Makes the next save write this encoding. The text does not change, so this
    /// is not an edit; whether the text fits is found when saving.
    pub fn set_encoding(&mut self, encoding: Encoding) {
        self.encoding = encoding;
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Whether the text differs from what was last opened or saved. Undoing
    /// back to the saved text still counts as modified.
    pub fn is_dirty(&self) -> bool {
        self.version != self.saved_version
    }

    /// The text in the byte range `range`.
    pub fn text_in(&self, range: std::ops::Range<usize>) -> Result<String, BufferError> {
        self.check_range(range.start, range.end)?;
        let start = self.rope.byte_to_char(range.start);
        let end = self.rope.byte_to_char(range.end);
        Ok(self.rope.slice(start..end).to_string())
    }

    /// `position` moved to the nearest place that exists in the text.
    pub fn clamp_position(&self, position: Position) -> Position {
        let line = position.line.min(self.len_lines() - 1);
        let column = position.column.min(self.line_len(line).unwrap_or(0));
        Position::new(line, column)
    }

    /// Number of grapheme columns in `line`, not counting its line break.
    pub fn line_len(&self, line: usize) -> Result<usize, BufferError> {
        if let Some(len) = self.ascii_line_len(line) {
            return Ok(len);
        }
        Ok(self.line_content(line)?.graphemes(true).count())
    }

    /// The length of `line` without its line break when it is all ASCII, where
    /// a grapheme is a byte, so columns and byte offsets need no walk along the
    /// line (a line of a megabyte would take milliseconds to walk).
    fn ascii_line_len(&self, line: usize) -> Option<usize> {
        let slice = self.rope.get_line(line)?;
        if !slice.chunks().all(str::is_ascii) {
            return None;
        }
        let len = slice.len_bytes();
        let ends_with = |at: usize, byte: u8| len > at && slice.byte(len - 1 - at) == byte;
        let line_break = match (ends_with(0, b'\n'), ends_with(1, b'\r')) {
            (true, true) => 2,
            (true, false) => 1,
            _ => 0,
        };
        Some(len - line_break)
    }

    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    /// Number of lines. An empty buffer has one empty line, and a trailing
    /// line break starts a new empty line.
    pub fn len_lines(&self) -> usize {
        self.rope.len_lines()
    }

    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    /// The text as it is now, for work on another thread. Cheap: ropes share
    /// their contents, so later edits do not show in the copy.
    pub fn snapshot(&self) -> Rope {
        self.rope.clone()
    }

    /// Byte offset where `line` starts; the end of the text for a line past
    /// the last.
    pub fn line_start_byte(&self, line: usize) -> usize {
        self.rope.line_to_byte(line.min(self.rope.len_lines()))
    }

    /// Applies `edit` and returns its inverse, bypassing history. Editing
    /// code goes through [`Buffer::begin_transaction`]. On error the buffer
    /// is unchanged.
    fn apply(&mut self, edit: &Edit) -> Result<AppliedEdit, BufferError> {
        let range = edit.range();
        self.check_range(range.start, range.end)?;

        let start_char = self.rope.byte_to_char(range.start);
        let end_char = self.rope.byte_to_char(range.end);
        let removed = self.rope.slice(start_char..end_char).to_string();
        let start_point = self.point_at(range.start);
        let old_end_point = self.point_at(range.end);

        self.rope.remove(start_char..end_char);
        self.rope.insert(start_char, edit.text());
        self.version += 1;

        let new_end_byte = range.start + edit.text().len();
        let info = EditInfo {
            start_byte: range.start,
            old_end_byte: range.end,
            new_end_byte,
            start_point,
            old_end_point,
            new_end_point: self.point_at(new_end_byte),
        };
        self.edit_log.push(info);
        Ok(AppliedEdit {
            inverse: Edit::new(range.start..new_end_byte, removed),
            info,
        })
    }

    /// The changes applied since the last call, oldest first, each described
    /// against the text left by the one before. Undo and redo are included.
    /// Whoever keeps positions into this buffer (other views) replays them to
    /// keep those positions pointing at the same text.
    pub fn take_edit_log(&mut self) -> Vec<EditInfo> {
        std::mem::take(&mut self.edit_log)
    }

    /// Byte offset of `position`. A column equal to the line's grapheme count
    /// is valid and points just before the line break.
    pub fn position_to_byte(&self, position: Position) -> Result<usize, BufferError> {
        let line_start = self.line_start(position.line)?;
        if let Some(columns) = self.ascii_line_len(position.line) {
            if position.column > columns {
                return Err(BufferError::ColumnOutOfBounds {
                    line: position.line,
                    column: position.column,
                    columns,
                });
            }
            return Ok(line_start + position.column);
        }
        let content = self.line_content(position.line)?;

        let mut graphemes = content.grapheme_indices(true);
        if let Some((offset, _)) = graphemes.nth(position.column) {
            return Ok(line_start + offset);
        }

        let columns = content.graphemes(true).count();
        if position.column != columns {
            return Err(BufferError::ColumnOutOfBounds {
                line: position.line,
                column: position.column,
                columns,
            });
        }
        Ok(line_start + content.len())
    }

    /// Position of `byte`. A byte inside a grapheme cluster maps to the start
    /// of that cluster, and a byte inside a line break maps to the end of
    /// its line.
    pub fn byte_to_position(&self, byte: usize) -> Result<Position, BufferError> {
        self.check_boundary(byte)?;

        let line = self.rope.byte_to_line(byte);
        let offset = byte - self.line_start(line)?;
        if let Some(columns) = self.ascii_line_len(line) {
            return Ok(Position::new(line, offset.min(columns)));
        }
        let content = self.line_content(line)?;

        let column = content
            .grapheme_indices(true)
            .take_while(|(start, grapheme)| start + grapheme.len() <= offset)
            .count();
        Ok(Position::new(line, column))
    }

    fn check_range(&self, start: usize, end: usize) -> Result<(), BufferError> {
        if start > end {
            return Err(BufferError::InvertedRange { start, end });
        }
        self.check_boundary(start)?;
        self.check_boundary(end)
    }

    fn check_boundary(&self, byte: usize) -> Result<(), BufferError> {
        let len = self.rope.len_bytes();
        if byte > len {
            return Err(BufferError::ByteOutOfBounds { offset: byte, len });
        }
        let char_index = self.rope.byte_to_char(byte);
        if self.rope.char_to_byte(char_index) != byte {
            return Err(BufferError::NotCharBoundary(byte));
        }
        Ok(())
    }

    fn point_at(&self, byte: usize) -> Point {
        let row = self.rope.byte_to_line(byte);
        Point {
            row,
            column: byte - self.rope.line_to_byte(row),
        }
    }

    fn line_start(&self, line: usize) -> Result<usize, BufferError> {
        let lines = self.rope.len_lines();
        if line >= lines {
            return Err(BufferError::LineOutOfBounds { line, lines });
        }
        Ok(self.rope.line_to_byte(line))
    }

    /// Text of `line` without its line break.
    pub fn line_content(&self, line: usize) -> Result<Cow<'_, str>, BufferError> {
        let lines = self.rope.len_lines();
        let Some(slice) = self.rope.get_line(line) else {
            return Err(BufferError::LineOutOfBounds { line, lines });
        };
        let text = Cow::from(slice);
        let content_len = strip_line_break(&text).len();
        Ok(match text {
            Cow::Borrowed(text) => Cow::Borrowed(&text[..content_len]),
            Cow::Owned(mut text) => {
                text.truncate(content_len);
                Cow::Owned(text)
            }
        })
    }
}

fn strip_line_break(line: &str) -> &str {
    let Some(line) = line.strip_suffix('\n') else {
        return line;
    };
    line.strip_suffix('\r').unwrap_or(line)
}
