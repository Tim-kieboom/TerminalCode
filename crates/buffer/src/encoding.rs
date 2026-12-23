use std::borrow::Cow;

/// How a file's bytes stand for its text. The buffer always holds text; this is
/// what it is turned into on the way to disk and back, and it is kept so a file
/// is written as it was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Encoding {
    #[default]
    Utf8,
    /// UTF-8 with the byte order mark at the start, which is not part of the text.
    Utf8Bom,
    /// UTF-16 with a byte order mark (little endian).
    Utf16Le,
    /// UTF-16 with a byte order mark (big endian).
    Utf16Be,
    /// A legacy single or multi byte encoding that is only used when asked for.
    Other(&'static encoding_rs::Encoding),
}

/// The encodings the "reopen" and "save" lists offer, besides the four above.
const LEGACY: [&encoding_rs::Encoding; 14] = [
    encoding_rs::WINDOWS_1252,
    encoding_rs::ISO_8859_2,
    encoding_rs::ISO_8859_15,
    encoding_rs::WINDOWS_1250,
    encoding_rs::WINDOWS_1251,
    encoding_rs::KOI8_R,
    encoding_rs::WINDOWS_1253,
    encoding_rs::WINDOWS_1254,
    encoding_rs::SHIFT_JIS,
    encoding_rs::EUC_JP,
    encoding_rs::GBK,
    encoding_rs::BIG5,
    encoding_rs::EUC_KR,
    encoding_rs::WINDOWS_874,
];

const UTF8_BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];
const UTF16_LE_BOM: [u8; 2] = [0xFF, 0xFE];
const UTF16_BE_BOM: [u8; 2] = [0xFE, 0xFF];

/// A character the chosen encoding cannot hold, found while writing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unmappable {
    pub character: char,
    /// Byte offset of the character in the text.
    pub offset: usize,
}

impl Encoding {
    /// Windows-1252, what most files that are not UTF-8 are in (what Latin-1 means in practice).
    pub const WINDOWS_1252: Self = Self::Other(encoding_rs::WINDOWS_1252);

    /// Every encoding the lists offer, the Unicode ones first.
    pub fn all() -> Vec<Self> {
        let unicode = [Self::Utf8, Self::Utf8Bom, Self::Utf16Le, Self::Utf16Be];
        let legacy = LEGACY.iter().map(|encoding| Self::Other(encoding));
        unicode.into_iter().chain(legacy).collect()
    }

    /// The name shown in the status bar and the lists.
    pub fn label(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf8Bom => "UTF-8 BOM",
            Self::Utf16Le => "UTF-16 LE",
            Self::Utf16Be => "UTF-16 BE",
            Self::Other(encoding) => encoding.name(),
        }
    }

    /// What `.editorconfig` calls it in `charset` (`None` for one it has no name for).
    pub fn editorconfig_name(self) -> Option<&'static str> {
        match self {
            Self::Utf8 => Some("utf-8"),
            Self::Utf8Bom => Some("utf-8-bom"),
            Self::Utf16Le => Some("utf-16le"),
            Self::Utf16Be => Some("utf-16be"),
            Self::Other(_) => None,
        }
    }

    /// The encoding a name from `.editorconfig` (`charset`) or a label asks for.
    pub fn from_name(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "utf-8" | "utf8" => Some(Self::Utf8),
            "utf-8-bom" | "utf-8 bom" => Some(Self::Utf8Bom),
            "utf-16le" | "utf-16 le" => Some(Self::Utf16Le),
            "utf-16be" | "utf-16 be" => Some(Self::Utf16Be),
            "latin1" => Some(Self::Other(encoding_rs::WINDOWS_1252)),
            other => encoding_rs::Encoding::for_label(other.as_bytes()).map(Self::Other),
        }
    }

    /// Reads `bytes` as the encoding they announce: a byte order mark, or else
    /// UTF-8. Nothing is guessed beyond that; bytes that are neither give `None`.
    pub fn detect(bytes: &[u8]) -> Option<(Self, String)> {
        if let Some(rest) = bytes.strip_prefix(&UTF8_BOM) {
            return Self::Utf8Bom.decode(rest).map(|text| (Self::Utf8Bom, text));
        }
        if let Some(rest) = bytes.strip_prefix(&UTF16_LE_BOM) {
            return Self::Utf16Le.decode(rest).map(|text| (Self::Utf16Le, text));
        }
        if let Some(rest) = bytes.strip_prefix(&UTF16_BE_BOM) {
            return Self::Utf16Be.decode(rest).map(|text| (Self::Utf16Be, text));
        }
        let text = String::from_utf8(bytes.to_vec()).ok()?;
        Some((Self::Utf8, text))
    }

    /// Reads `bytes` as this encoding, with the byte order mark (if it has one)
    /// still in front. `None` when a byte does not belong to it: nothing is
    /// replaced silently.
    pub fn decode_file(self, bytes: &[u8]) -> Option<String> {
        let rest = match self {
            Self::Utf8Bom => bytes.strip_prefix(&UTF8_BOM).unwrap_or(bytes),
            Self::Utf16Le => bytes.strip_prefix(&UTF16_LE_BOM).unwrap_or(bytes),
            Self::Utf16Be => bytes.strip_prefix(&UTF16_BE_BOM).unwrap_or(bytes),
            Self::Utf8 | Self::Other(_) => bytes,
        };
        self.decode(rest)
    }

    fn decode(self, bytes: &[u8]) -> Option<String> {
        match self {
            Self::Utf8 | Self::Utf8Bom => String::from_utf8(bytes.to_vec()).ok(),
            Self::Utf16Le => decode_utf16(bytes, u16::from_le_bytes),
            Self::Utf16Be => decode_utf16(bytes, u16::from_be_bytes),
            Self::Other(encoding) => encoding
                .decode_without_bom_handling_and_without_replacement(bytes)
                .map(Cow::into_owned),
        }
    }

    /// The bytes of `text` in this encoding, with the byte order mark if it has
    /// one. A character the encoding cannot hold is an error, never replaced.
    pub fn encode(self, text: &str) -> Result<Vec<u8>, Unmappable> {
        match self {
            Self::Utf8 => Ok(text.as_bytes().to_vec()),
            Self::Utf8Bom => Ok([&UTF8_BOM[..], text.as_bytes()].concat()),
            Self::Utf16Le => Ok(encode_utf16(text, &UTF16_LE_BOM, u16::to_le_bytes)),
            Self::Utf16Be => Ok(encode_utf16(text, &UTF16_BE_BOM, u16::to_be_bytes)),
            Self::Other(encoding) => encode_legacy(encoding, text),
        }
    }
}

fn decode_utf16(bytes: &[u8], read: fn([u8; 2]) -> u16) -> Option<String> {
    let (pairs, rest) = bytes.as_chunks::<2>();
    if !rest.is_empty() {
        return None;
    }
    let units = pairs.iter().map(|pair| read(*pair));
    char::decode_utf16(units)
        .collect::<Result<String, _>>()
        .ok()
}

fn encode_utf16(text: &str, mark: &[u8], write: fn(u16) -> [u8; 2]) -> Vec<u8> {
    let mut bytes = mark.to_vec();
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&write(unit));
    }
    bytes
}

fn encode_legacy(
    encoding: &'static encoding_rs::Encoding,
    text: &str,
) -> Result<Vec<u8>, Unmappable> {
    let (bytes, _, had_errors) = encoding.encode(text);
    if !had_errors {
        return Ok(bytes.into_owned());
    }
    // Find which character it was, for the message.
    let mut buffer = [0u8; 4];
    for (offset, character) in text.char_indices() {
        let (_, _, failed) = encoding.encode(character.encode_utf8(&mut buffer));
        if failed {
            return Err(Unmappable { character, offset });
        }
    }
    // Every character alone is fine yet the whole is not (cannot happen for the
    // encodings in the lists); report the first character rather than write it wrong.
    let character = text.chars().next().unwrap_or(' ');
    Err(Unmappable {
        character,
        offset: 0,
    })
}
