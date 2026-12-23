use std::fs;
use std::hash::Hasher;
use std::io;
use std::path::{Path, PathBuf};

use ropey::Rope;
use thiserror::Error;

use super::encoding::Unmappable;
use super::{Buffer, BufferError, Edit, Encoding, History, LineEnding, Selections};

#[derive(Debug, Error)]
pub enum FileError {
    #[error("{}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
    #[error("{}: file is not valid UTF-8", path.display())]
    NotUtf8 { path: PathBuf },
    #[error("{}: bytes that are not {}", path.display(), encoding.label())]
    NotEncoding { path: PathBuf, encoding: Encoding },
    #[error(
        "{}: {:?} cannot be written as {}; the file was not changed",
        path.display(), character, encoding.label()
    )]
    Unmappable {
        path: PathBuf,
        encoding: Encoding,
        character: char,
        offset: usize,
    },
    #[error("{}: the folder is gone; saving does not make folders", folder.display())]
    FolderGone { folder: PathBuf },
    #[error("{}: the file is read-only; saving never overwrites it", path.display())]
    ReadOnly { path: PathBuf },
    #[error(
        "{name} is a copy of the defaults, shown because the config folder could not be written; it cannot be saved"
    )]
    DefaultsCopy { name: String },
    #[error("buffer has no file path; use save as")]
    NoPath,
}

/// What the file on disk held when the buffer last read or wrote it, so a later
/// look can tell the buffer's own saves from changes made by someone else.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Disk {
    /// The buffer has not been tied to a file.
    #[default]
    Unknown,
    /// The file did not exist.
    Missing,
    /// The file existed, with contents that hash to this.
    Content(u64),
}

/// How the file on disk now differs from what the buffer last read or wrote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskChange {
    /// Someone else changed the contents (the hash identifies this state, so
    /// the same change is recognized again).
    Modified(u64),
    Deleted,
}

pub(super) fn fingerprint(bytes: &[u8]) -> u64 {
    let mut hasher = std::hash::DefaultHasher::new();
    hasher.write(bytes);
    hasher.finish()
}

impl FileError {
    fn io(path: &Path, source: io::Error) -> Self {
        Self::Io {
            path: path.to_path_buf(),
            source,
        }
    }
}

impl Buffer {
    /// Reads a file into a clean buffer. A byte order mark says which encoding it
    /// is (UTF-8, UTF-16); without one it must be UTF-8, or this is
    /// [`FileError::NotUtf8`] and [`Buffer::open_as`] can read it as another.
    pub fn open(path: impl Into<PathBuf>) -> Result<Self, FileError> {
        let path = path.into();
        let bytes = fs::read(&path).map_err(|source| FileError::io(&path, source))?;
        let Some((encoding, text)) = Encoding::detect(&bytes) else {
            return Err(FileError::NotUtf8 { path });
        };
        Ok(Self::from_file(path, &bytes, encoding, &text))
    }

    /// Reads a file as `encoding`, whatever it looks like. Bytes that do not
    /// belong to it are [`FileError::NotEncoding`]: nothing is replaced.
    pub fn open_as(path: impl Into<PathBuf>, encoding: Encoding) -> Result<Self, FileError> {
        let path = path.into();
        let bytes = fs::read(&path).map_err(|source| FileError::io(&path, source))?;
        let Some(text) = encoding.decode_file(&bytes) else {
            return Err(FileError::NotEncoding { path, encoding });
        };
        Ok(Self::from_file(path, &bytes, encoding, &text))
    }

    fn from_file(path: PathBuf, bytes: &[u8], encoding: Encoding, text: &str) -> Self {
        let mut buffer = Self::from_text(text);
        buffer.path = Some(path);
        buffer.disk = Disk::Content(fingerprint(bytes));
        buffer.encoding = encoding;
        buffer
    }

    /// Like [`Buffer::open`], but a missing file gives an empty buffer that
    /// will create the file when saved.
    pub fn open_or_new(path: impl Into<PathBuf>) -> Result<Self, FileError> {
        let path = path.into();
        match Self::open(&path) {
            Err(FileError::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => {
                Ok(Self {
                    path: Some(path),
                    disk: Disk::Missing,
                    ..Self::default()
                })
            }
            other => other,
        }
    }

    /// The hash of the file as this buffer last read or wrote it, to tell later whether
    /// someone changed the file since. `None` for a file that did not exist and for a
    /// buffer never tied to a file.
    pub fn disk_fingerprint(&self) -> Option<u64> {
        match self.disk {
            Disk::Content(hash) => Some(hash),
            Disk::Missing | Disk::Unknown => None,
        }
    }

    /// Replaces the whole text as one edit that can be undone, so the buffer is modified
    /// afterwards (for text that was saved somewhere else and is put back).
    pub fn replace_all(&mut self, text: &str) -> Result<(), BufferError> {
        let whole = 0..self.len_bytes();
        let mut transaction = self.begin_transaction(Selections::default());
        transaction.apply(&Edit::new(whole, text))?;
        transaction.commit(Selections::default());
        self.line_ending = LineEnding::detect(text);
        Ok(())
    }

    /// Whether the file exists and is read-only, as the file system says now.
    pub fn file_is_read_only(&self) -> bool {
        self.path.as_deref().and_then(read_only).is_some()
    }

    /// The error saving would give because the file is read-only.
    pub fn read_only_error(&self) -> Option<FileError> {
        let path = self.path.as_deref()?;
        match self.locked {
            true => Some(FileError::ReadOnly {
                path: path.to_path_buf(),
            }),
            false => read_only(path),
        }
    }

    /// The error saving would give because the folder of the file is gone.
    pub fn folder_gone(&self) -> Option<FileError> {
        folder_gone(self.path.as_deref()?)
    }

    /// Whether someone else changed the file since the buffer last read or
    /// wrote it. A buffer with no file, or one never tied to a file, has
    /// nothing to compare with.
    pub fn disk_change(&self) -> Result<Option<DiskChange>, FileError> {
        let Some(path) = &self.path else {
            return Ok(None);
        };
        if self.disk == Disk::Unknown {
            return Ok(None);
        }
        match fs::read(path) {
            Ok(bytes) => {
                let now = fingerprint(&bytes);
                match self.disk == Disk::Content(now) {
                    true => Ok(None),
                    false => Ok(Some(DiskChange::Modified(now))),
                }
            }
            Err(source) if source.kind() == io::ErrorKind::NotFound => match self.disk {
                Disk::Content(_) => Ok(Some(DiskChange::Deleted)),
                Disk::Missing | Disk::Unknown => Ok(None),
            },
            Err(source) => Err(FileError::io(path, source)),
        }
    }

    /// Replaces the text with what is on disk and forgets the undo history,
    /// which no longer describes the text. The buffer is clean afterwards.
    /// Positions into the old text are the caller's to fix up.
    pub fn reload(&mut self) -> Result<(), FileError> {
        let Some(path) = self.path.clone() else {
            return Err(FileError::NoPath);
        };
        let bytes = fs::read(&path).map_err(|source| FileError::io(&path, source))?;
        let (encoding, text) = match (Encoding::detect(&bytes), self.encoding) {
            (Some(found), _) => found,
            // A file that was read as a legacy encoding on request stays one.
            (None, Encoding::Other(chosen)) => {
                let encoding = Encoding::Other(chosen);
                match encoding.decode_file(&bytes) {
                    Some(text) => (encoding, text),
                    None => return Err(FileError::NotEncoding { path, encoding }),
                }
            }
            (None, _) => return Err(FileError::NotUtf8 { path }),
        };
        self.load(&text, encoding, Disk::Content(fingerprint(&bytes)));
        Ok(())
    }

    /// Reads the file again as `encoding` (the user said how it is encoded) and
    /// forgets the undo history, as [`Buffer::reload`] does.
    pub fn reload_as(&mut self, encoding: Encoding) -> Result<(), FileError> {
        let Some(path) = self.path.clone() else {
            return Err(FileError::NoPath);
        };
        let bytes = fs::read(&path).map_err(|source| FileError::io(&path, source))?;
        let Some(text) = encoding.decode_file(&bytes) else {
            return Err(FileError::NotEncoding { path, encoding });
        };
        self.load(&text, encoding, Disk::Content(fingerprint(&bytes)));
        Ok(())
    }

    fn load(&mut self, text: &str, encoding: Encoding, disk: Disk) {
        self.rope = Rope::from_str(text);
        self.line_ending = LineEnding::detect(text);
        self.encoding = encoding;
        self.version += 1;
        self.saved_version = self.version;
        self.history = History::default();
        self.edit_log.clear();
        self.disk = disk;
    }

    /// Makes `path` the file this buffer belongs to, because the file was moved
    /// there. The text and what the buffer knows of the disk stay as they are.
    pub fn set_path(&mut self, path: PathBuf) {
        self.path = Some(path);
    }

    /// Writes the buffer to its own path.
    pub fn save(&mut self) -> Result<(), FileError> {
        let Some(path) = self.path.clone() else {
            return Err(FileError::NoPath);
        };
        self.save_as(path)
    }

    /// Writes the buffer to `path` and makes that its path. The write goes to
    /// a temporary file that replaces the target, so a failure never leaves a
    /// half-written file.
    pub fn save_as(&mut self, path: impl Into<PathBuf>) -> Result<(), FileError> {
        let path = path.into();
        let bytes = self.encoded(&path)?;
        StagedWrite::stage_bytes(&path, &bytes)?.commit()?;
        self.disk = Disk::Content(fingerprint(&bytes));
        self.path = Some(path);
        self.saved_version = self.version;
        Ok(())
    }

    /// The bytes saving to `path` would write: the text in the buffer's encoding.
    /// A character that encoding cannot hold is an error, and nothing is written.
    pub fn encoded(&self, path: &Path) -> Result<Vec<u8>, FileError> {
        let text = self.text();
        self.encoding
            .encode(&text)
            .map_err(|Unmappable { character, offset }| FileError::Unmappable {
                path: path.to_path_buf(),
                encoding: self.encoding,
                character,
                offset,
            })
    }
}

/// A file written to a temporary file beside its target, and not yet put in
/// its place: [`StagedWrite::commit`] does that, and nothing else touches the
/// target. Dropping it without that removes the temporary file. Staging every
/// file of a change first means a failure to write one leaves all of them as
/// they were.
#[derive(Debug)]
pub struct StagedWrite {
    path: PathBuf,
    temp: PathBuf,
    target: PathBuf,
}

impl StagedWrite {
    /// Writes `text` for `path`, which is written through when it is a symlink.
    /// Fails when the folder is gone or the file is read-only (see
    /// [`FileError`]), as saving does.
    pub fn stage(path: &Path, text: &str) -> Result<Self, FileError> {
        Self::stage_bytes(path, text.as_bytes())
    }

    /// Like [`StagedWrite::stage`], for bytes that are not necessarily UTF-8.
    pub fn stage_bytes(path: &Path, bytes: &[u8]) -> Result<Self, FileError> {
        if let Some(error) = folder_gone(path) {
            return Err(error);
        }
        if let Some(error) = read_only(path) {
            return Err(error);
        }
        // Write through symlinks instead of replacing them.
        let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let temp = temp_path_for(&target).ok_or_else(|| {
            FileError::io(
                path,
                io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"),
            )
        })?;
        let staged = Self {
            path: path.to_path_buf(),
            temp,
            target,
        };
        staged.write_temp(bytes)?;
        Ok(staged)
    }

    fn write_temp(&self, bytes: &[u8]) -> Result<(), FileError> {
        let result = fs::write(&self.temp, bytes).and_then(|()| match fs::metadata(&self.target) {
            Ok(metadata) => fs::set_permissions(&self.temp, metadata.permissions()),
            Err(_) => Ok(()),
        });
        result.map_err(|source| FileError::io(&self.path, source))
    }

    /// The file this will replace.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Puts the written file in the place of the target.
    pub fn commit(self) -> Result<(), FileError> {
        fs::rename(&self.temp, &self.target).map_err(|source| FileError::io(&self.path, source))
    }
}

impl Drop for StagedWrite {
    fn drop(&mut self) {
        // Best effort: nothing is left after a commit, and a leftover file after
        // a failure matters less than the failure.
        let _ = fs::remove_file(&self.temp);
    }
}

fn temp_path_for(target: &Path) -> Option<PathBuf> {
    let name = target.file_name()?.to_string_lossy();
    let temp_name = format!(".{name}.{}.tmp", std::process::id());
    Some(target.with_file_name(temp_name))
}

/// The error for a file whose folder does not exist: saving never makes folders,
/// since a folder removed on purpose, or a drive not mounted, would come back
/// as an empty one.
fn folder_gone(path: &Path) -> Option<FileError> {
    let folder = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())?;
    match folder.try_exists() {
        Ok(false) => Some(FileError::FolderGone {
            folder: folder.to_path_buf(),
        }),
        _ => None,
    }
}

/// The error for a file that exists and is read-only. Saving never replaces
/// one: the write goes to a new file that is renamed over the target, which
/// would ignore the flag on Unix and fail with a raw error on Windows.
fn read_only(path: &Path) -> Option<FileError> {
    let readonly = fs::metadata(path).is_ok_and(|metadata| metadata.permissions().readonly());
    readonly.then(|| FileError::ReadOnly {
        path: path.to_path_buf(),
    })
}
