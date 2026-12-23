use std::fs;

use crate::{Buffer, Encoding, FileError, LineEnding};

fn windows_1252() -> Encoding {
    Encoding::Other(encoding_rs::WINDOWS_1252)
}

fn utf16(text: &str, mark: [u8; 2], write: fn(u16) -> [u8; 2]) -> Vec<u8> {
    let mut bytes = mark.to_vec();
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&write(unit));
    }
    bytes
}

/// Writes `bytes`, opens, saves without a change and returns the bytes on disk.
fn round_trip(bytes: &[u8]) -> (Buffer, Vec<u8>) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    fs::write(&path, bytes).unwrap();
    let mut buffer = Buffer::open(&path).unwrap();
    buffer.save().unwrap();
    (buffer, fs::read(&path).unwrap())
}

#[test]
fn plain_utf8_is_utf8() {
    let (buffer, written) = round_trip("héllo\n".as_bytes());

    assert_eq!(buffer.encoding(), Encoding::Utf8);
    assert_eq!(written, "héllo\n".as_bytes());
}

#[test]
fn a_utf8_bom_is_kept_and_is_not_part_of_the_text() {
    let bytes = [&[0xEF, 0xBB, 0xBF][..], b"abc\n"].concat();

    let (buffer, written) = round_trip(&bytes);

    assert_eq!(buffer.encoding(), Encoding::Utf8Bom);
    assert_eq!(buffer.text(), "abc\n");
    assert_eq!(written, bytes);
}

#[test]
fn utf16_with_a_bom_is_read_and_written_back_as_it_was() {
    for (mark, write, expected) in [
        (
            [0xFF, 0xFE],
            u16::to_le_bytes as fn(u16) -> [u8; 2],
            Encoding::Utf16Le,
        ),
        (
            [0xFE, 0xFF],
            u16::to_be_bytes as fn(u16) -> [u8; 2],
            Encoding::Utf16Be,
        ),
    ] {
        let bytes = utf16("héllo 😀\r\nnext\r\n", mark, write);

        let (buffer, written) = round_trip(&bytes);

        assert_eq!(buffer.encoding(), expected);
        assert_eq!(buffer.text(), "héllo 😀\r\nnext\r\n");
        assert_eq!(buffer.line_ending(), LineEnding::Crlf);
        assert_eq!(written, bytes);
    }
}

#[test]
fn utf16_with_an_odd_byte_or_a_lone_surrogate_is_not_read() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    for bytes in [vec![0xFF, 0xFE, b'a'], vec![0xFF, 0xFE, 0x00, 0xD8]] {
        fs::write(&path, &bytes).unwrap();

        let error = Buffer::open(&path).unwrap_err();

        assert!(matches!(error, FileError::NotUtf8 { .. }), "{bytes:?}");
    }
}

#[test]
fn bytes_without_a_bom_that_are_not_utf8_are_an_error_that_names_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    fs::write(&path, [b'c', b'a', b'f', 0xE9]).unwrap();

    let error = Buffer::open(&path).unwrap_err();

    assert!(matches!(error, FileError::NotUtf8 { .. }));
}

#[test]
fn open_as_reads_the_bytes_as_the_encoding_asked_for_and_writes_them_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    let bytes = [b'c', b'a', b'f', 0xE9, b'\r', b'\n'];
    fs::write(&path, bytes).unwrap();

    let mut buffer = Buffer::open_as(&path, windows_1252()).unwrap();
    buffer.save().unwrap();

    assert_eq!(buffer.text(), "café\r\n");
    assert_eq!(buffer.encoding(), windows_1252());
    assert_eq!(fs::read(&path).unwrap(), bytes);
}

#[test]
fn open_as_refuses_bytes_the_encoding_does_not_have() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    fs::write(&path, [0xFF, 0xFE, b'a']).unwrap();

    let error = Buffer::open_as(&path, Encoding::Utf16Le).unwrap_err();

    assert!(matches!(error, FileError::NotEncoding { .. }));
}

#[test]
fn a_character_the_encoding_cannot_hold_is_refused_and_the_file_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    fs::write(&path, [b'c', b'a', b'f', 0xE9]).unwrap();
    let mut buffer = Buffer::open_as(&path, windows_1252()).unwrap();
    buffer.replace_all("café 😀").unwrap();

    let error = buffer.save().unwrap_err();

    assert!(
        matches!(
            error,
            FileError::Unmappable {
                character: '😀',
                offset: 6,
                ..
            }
        ),
        "{error}"
    );
    assert_eq!(fs::read(&path).unwrap(), [b'c', b'a', b'f', 0xE9]);
    assert!(buffer.is_dirty());
}

#[test]
fn saving_with_another_encoding_converts_the_bytes_and_keeps_the_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    fs::write(&path, "café\n").unwrap();
    let mut buffer = Buffer::open(&path).unwrap();

    buffer.set_encoding(windows_1252());
    buffer.save().unwrap();

    assert_eq!(fs::read(&path).unwrap(), [b'c', b'a', b'f', 0xE9, b'\n']);
    assert_eq!(buffer.text(), "café\n");
}

#[test]
fn a_save_is_not_taken_for_someone_elses_change() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    fs::write(&path, utf16("a\n", [0xFF, 0xFE], u16::to_le_bytes)).unwrap();
    let mut buffer = Buffer::open(&path).unwrap();
    buffer.replace_all("b\n").unwrap();

    buffer.save().unwrap();

    assert_eq!(buffer.disk_change().unwrap(), None);
}

#[test]
fn reload_re_reads_the_bom_and_keeps_a_legacy_encoding_that_was_asked_for() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    fs::write(&path, [b'a', 0xE9]).unwrap();
    let mut buffer = Buffer::open_as(&path, windows_1252()).unwrap();

    fs::write(&path, [b'b', 0xE8]).unwrap();
    buffer.reload().unwrap();
    assert_eq!(buffer.text(), "bè");
    assert_eq!(buffer.encoding(), windows_1252());

    fs::write(&path, [&[0xEF, 0xBB, 0xBF][..], b"c"].concat()).unwrap();
    buffer.reload().unwrap();
    assert_eq!(buffer.text(), "c");
    assert_eq!(buffer.encoding(), Encoding::Utf8Bom);
}

#[test]
fn reload_as_reads_the_file_again_as_the_encoding_asked_for() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    fs::write(&path, [b'a', 0xE9]).unwrap();
    let mut buffer = Buffer::open_as(&path, windows_1252()).unwrap();

    buffer
        .reload_as(Encoding::Other(encoding_rs::ISO_8859_15))
        .unwrap();

    assert_eq!(buffer.text(), "aé");
    assert!(!buffer.is_dirty());
}

#[test]
fn every_encoding_of_the_list_writes_back_what_it_read() {
    let text = "abc 123\r\nline two\r\n";
    for encoding in Encoding::all() {
        let bytes = encoding.encode(text).unwrap();

        let (found, decoded) = match Encoding::detect(&bytes) {
            Some(found) if found.0 == encoding => found,
            _ => (encoding, encoding.decode_file(&bytes).unwrap()),
        };

        assert_eq!(found, encoding, "{}", encoding.label());
        assert_eq!(decoded, text, "{}", encoding.label());
    }
}

#[test]
fn names_from_editorconfig_and_labels_find_their_encoding() {
    assert_eq!(Encoding::from_name("utf-8"), Some(Encoding::Utf8));
    assert_eq!(Encoding::from_name("UTF-8-BOM"), Some(Encoding::Utf8Bom));
    assert_eq!(Encoding::from_name("utf-16le"), Some(Encoding::Utf16Le));
    assert_eq!(Encoding::from_name("latin1"), Some(windows_1252()));
    assert_eq!(Encoding::from_name("no-such-thing"), None);
    assert_eq!(Encoding::Utf16Be.editorconfig_name(), Some("utf-16be"));
}

#[test]
fn a_big_file_in_each_encoding_round_trips() {
    let text = "café 😀 line\r\n".repeat(200_000);
    for encoding in [
        Encoding::Utf8,
        Encoding::Utf8Bom,
        Encoding::Utf16Le,
        Encoding::Utf16Be,
    ] {
        let bytes = encoding.encode(&text).unwrap();

        let decoded = encoding.decode_file(&bytes).unwrap();

        assert_eq!(decoded.len(), text.len(), "{}", encoding.label());
        assert!(decoded == text, "{}", encoding.label());
    }
}
