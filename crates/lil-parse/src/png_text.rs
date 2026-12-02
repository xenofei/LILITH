//! PNG text chunks (CORE-179, ARCH-060; Appendix H "ComfyUI inbox"): the `tEXt` and the
//! uncompressed `iTXt` chunks of a PNG, as ComfyUI stores its `prompt` and `workflow`, read as
//! untrusted, size-limited input.
//!
//! Only these two are read: a `zTXt` chunk and a compressed `iTXt` are skipped, so nothing is
//! ever inflated. Every chunk length is checked before anything it announces is read, and no
//! buffer is sized from an announced length. Other chunks are skipped by their length (a seek),
//! never read. The walk ends at `IEND`, or refuses the read after [`MAX_WALK`] chunks of any
//! type ([`PngTextError::TooLarge`]); bytes after `IEND` are ignored.
//!
//! - [`read_text_chunks`] reads every text chunk: one over [`PngTextLimits::max_chunk`], or more
//!   than [`PngTextLimits::max_chunks`] of them, refuses the whole read, and so does a damaged
//!   one (its CRC-32 is checked).
//! - [`read_text_chunk_from`] reads the one chunk with a given keyword (the inbox's `prompt`):
//!   only that chunk's size counts, so a large or damaged chunk with another keyword is
//!   skipped by its length without being read (only its keyword's first bytes are).
//!
//! A `tEXt` keyword and text are Latin-1 (each byte one character); an `iTXt` keyword is
//! Latin-1 and its text UTF-8 (PNG 1.2 §11.3.4).

use std::io::{self, Read, Seek, SeekFrom};

/// The eight bytes every PNG starts with.
const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];
/// The largest chunk length PNG allows (2^31 - 1).
const MAX_CHUNK_LEN: u32 = 0x7fff_ffff;
/// The most chunks of any type a read walks before it refuses ([`PngTextError::TooLarge`]).
pub const MAX_WALK: usize = 4096;
/// The longest keyword PNG allows (79 bytes) and its NUL.
const KEYWORD_AND_NUL: usize = 80;

/// How much text a read takes: each text chunk's data at most `max_chunk` bytes, and at most
/// `max_chunks` text chunks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PngTextLimits {
    pub max_chunk: usize,
    pub max_chunks: usize,
}

impl Default for PngTextLimits {
    /// Appendix H's: 1 MiB, 64 chunks.
    fn default() -> PngTextLimits {
        PngTextLimits {
            max_chunk: 1024 * 1024,
            max_chunks: 64,
        }
    }
}

/// Why a PNG's text wasn't read.
#[derive(Debug)]
pub enum PngTextError {
    /// It doesn't start with the PNG signature.
    NotPng,
    /// A text chunk over the size limit, more text chunks than the limit, or more than
    /// [`MAX_WALK`] chunks of any type.
    TooLarge,
    /// The chunks are damaged: cut short, a length over 2^31 - 1, a bad CRC, a keyword that
    /// isn't 1–79 bytes, an `iTXt` that isn't laid out as PNG says or whose text isn't UTF-8.
    Malformed(&'static str),
    /// The bytes couldn't be read.
    Io(io::Error),
}

impl std::fmt::Display for PngTextError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PngTextError::NotPng => f.write_str("not a PNG"),
            PngTextError::TooLarge => f.write_str("a text chunk, or the text chunks, too large"),
            PngTextError::Malformed(why) => write!(f, "damaged PNG chunks: {why}"),
            PngTextError::Io(e) => write!(f, "the PNG can't be read: {e}"),
        }
    }
}

impl std::error::Error for PngTextError {}

/// The `(keyword, text)` of every `tEXt` and uncompressed `iTXt` chunk of the PNG `bytes`, in
/// file order (module docs).
///
/// # Errors
/// [`PngTextError`]: not a PNG, over the limits, or damaged.
pub fn read_text_chunks(
    bytes: &[u8],
    lim: &PngTextLimits,
) -> Result<Vec<(String, String)>, PngTextError> {
    read_text_chunks_from(&mut io::Cursor::new(bytes), lim)
}

/// [`read_text_chunks`] of a PNG read from `r` (a file): other chunks are skipped by seeking,
/// so a large image is never read through.
///
/// # Errors
/// As [`read_text_chunks`]; [`PngTextError::Io`] when `r` fails.
pub fn read_text_chunks_from<R: Read + Seek>(
    r: &mut R,
    lim: &PngTextLimits,
) -> Result<Vec<(String, String)>, PngTextError> {
    let mut signature = [0u8; 8];
    match read_exact(r, &mut signature)? {
        true if signature == SIGNATURE => {}
        _ => return Err(PngTextError::NotPng),
    }
    // The end, once: a skipped chunk must lie inside it.
    let at = r.stream_position().map_err(PngTextError::Io)?;
    let end = r.seek(SeekFrom::End(0)).map_err(PngTextError::Io)?;
    r.seek(SeekFrom::Start(at)).map_err(PngTextError::Io)?;
    let mut found = Vec::new();
    let mut text_chunks = 0usize;
    let mut walked = 0usize;
    loop {
        let (len, kind) = next_header(r, &mut walked)?;
        match &kind {
            b"IEND" => return Ok(found),
            b"tEXt" | b"iTXt" => {
                text_chunks += 1;
                if text_chunks > lim.max_chunks || len as usize > lim.max_chunk {
                    return Err(PngTextError::TooLarge);
                }
                // The buffer grows as bytes arrive, never sized from `len` alone.
                let mut data = Vec::new();
                r.by_ref()
                    .take(u64::from(len))
                    .read_to_end(&mut data)
                    .map_err(PngTextError::Io)?;
                let mut crc = [0u8; 4];
                if data.len() != len as usize || !read_exact(r, &mut crc)? {
                    return Err(PngTextError::Malformed("a text chunk is cut short"));
                }
                let mut covered = kind.to_vec();
                covered.extend_from_slice(&data);
                if crc32(&covered) != u32::from_be_bytes(crc) {
                    return Err(PngTextError::Malformed("a text chunk's CRC doesn't match"));
                }
                let entry = if &kind == b"tEXt" {
                    Some(text(&data)?)
                } else {
                    itxt(&data)?
                };
                found.extend(entry);
            }
            _ => skip(r, u64::from(len) + 4, end)?,
        }
    }
}

/// The text of the first `tEXt` or uncompressed `iTXt` chunk whose keyword is `keyword`, read
/// from the PNG `r` (module docs); `None` when the walk reaches `IEND` without one. A chunk
/// with another keyword is skipped by its length, however large or damaged it is.
///
/// # Errors
/// [`PngTextError::NotPng`]; [`PngTextError::TooLarge`] when that chunk is over
/// [`PngTextLimits::max_chunk`] or the walk passes [`MAX_WALK`] chunks;
/// [`PngTextError::Malformed`] when that chunk is damaged or the chunks can't be walked (cut
/// short, a length over 2^31 - 1); [`PngTextError::Io`] when `r` fails.
pub fn read_text_chunk_from<R: Read + Seek>(
    r: &mut R,
    keyword: &str,
    lim: &PngTextLimits,
) -> Result<Option<String>, PngTextError> {
    let mut signature = [0u8; 8];
    match read_exact(r, &mut signature)? {
        true if signature == SIGNATURE => {}
        _ => return Err(PngTextError::NotPng),
    }
    let at = r.stream_position().map_err(PngTextError::Io)?;
    let end = r.seek(SeekFrom::End(0)).map_err(PngTextError::Io)?;
    r.seek(SeekFrom::Start(at)).map_err(PngTextError::Io)?;
    let wanted = keyword.as_bytes();
    let mut walked = 0usize;
    loop {
        let (len, kind) = next_header(r, &mut walked)?;
        match &kind {
            b"IEND" => return Ok(None),
            b"tEXt" | b"iTXt" => {
                // The keyword's bytes only, at most 80 of them, then the rest skipped unless
                // it is the one wanted.
                let mut head = Vec::new();
                r.by_ref()
                    .take(u64::from(len).min(KEYWORD_AND_NUL as u64))
                    .read_to_end(&mut head)
                    .map_err(PngTextError::Io)?;
                let ours = head.len() > wanted.len()
                    && head.starts_with(wanted)
                    && head[wanted.len()] == 0;
                let rest = u64::from(len) - head.len() as u64;
                if !ours {
                    skip(r, rest + 4, end)?;
                    continue;
                }
                if len as usize > lim.max_chunk {
                    return Err(PngTextError::TooLarge);
                }
                let mut data = head;
                r.by_ref()
                    .take(rest)
                    .read_to_end(&mut data)
                    .map_err(PngTextError::Io)?;
                let mut crc = [0u8; 4];
                if data.len() != len as usize || !read_exact(r, &mut crc)? {
                    return Err(PngTextError::Malformed("a text chunk is cut short"));
                }
                let mut covered = kind.to_vec();
                covered.extend_from_slice(&data);
                if crc32(&covered) != u32::from_be_bytes(crc) {
                    return Err(PngTextError::Malformed("a text chunk's CRC doesn't match"));
                }
                let entry = if &kind == b"tEXt" {
                    Some(text(&data)?)
                } else {
                    itxt(&data)?
                };
                // A compressed iTXt is never inflated: the walk goes on.
                if let Some((_, value)) = entry {
                    return Ok(Some(value));
                }
            }
            _ => skip(r, u64::from(len) + 4, end)?,
        }
    }
}

/// The next chunk's length and type, counting it against [`MAX_WALK`].
fn next_header<R: Read>(r: &mut R, walked: &mut usize) -> Result<(u32, [u8; 4]), PngTextError> {
    *walked += 1;
    if *walked > MAX_WALK {
        return Err(PngTextError::TooLarge);
    }
    let mut header = [0u8; 8];
    if !read_exact(r, &mut header)? {
        return Err(PngTextError::Malformed("the chunks end before IEND"));
    }
    let len = u32::from_be_bytes([header[0], header[1], header[2], header[3]]);
    if len > MAX_CHUNK_LEN {
        return Err(PngTextError::Malformed("a chunk length over 2^31 - 1"));
    }
    Ok((len, [header[4], header[5], header[6], header[7]]))
}

/// Seeks past `n` bytes, checking that they are there (before `end`).
fn skip<R: Seek>(r: &mut R, n: u64, end: u64) -> Result<(), PngTextError> {
    let at = r.stream_position().map_err(PngTextError::Io)?;
    if end.saturating_sub(at) < n {
        return Err(PngTextError::Malformed("a chunk is cut short"));
    }
    r.seek(SeekFrom::Start(at + n)).map_err(PngTextError::Io)?;
    Ok(())
}

/// Fills `buf`; `false` when the bytes ended first.
fn read_exact<R: Read>(r: &mut R, buf: &mut [u8]) -> Result<bool, PngTextError> {
    match r.read_exact(buf) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(false),
        Err(e) => Err(PngTextError::Io(e)),
    }
}

/// Latin-1 bytes as text: each byte one character.
fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| char::from(b)).collect()
}

/// The keyword at the start of `data`, up to its NUL, and what follows the NUL.
fn keyword(data: &[u8]) -> Result<(String, &[u8]), PngTextError> {
    let nul = data
        .iter()
        .position(|&b| b == 0)
        .ok_or(PngTextError::Malformed("a text chunk without a keyword"))?;
    if !(1..=79).contains(&nul) {
        return Err(PngTextError::Malformed("a keyword that isn't 1-79 bytes"));
    }
    Ok((latin1(&data[..nul]), &data[nul + 1..]))
}

/// A `tEXt` chunk: keyword, NUL, Latin-1 text.
fn text(data: &[u8]) -> Result<(String, String), PngTextError> {
    let (key, rest) = keyword(data)?;
    Ok((key, latin1(rest)))
}

/// An `iTXt` chunk: keyword, NUL, compression flag, method, language tag, NUL, translated
/// keyword, NUL, UTF-8 text. A compressed one is `None` (skipped).
fn itxt(data: &[u8]) -> Result<Option<(String, String)>, PngTextError> {
    let (key, rest) = keyword(data)?;
    let [flag, method, rest @ ..] = rest else {
        return Err(PngTextError::Malformed("an iTXt without its flags"));
    };
    if *flag != 0 {
        return Ok(None);
    }
    if *method != 0 {
        return Err(PngTextError::Malformed("an iTXt with an unknown method"));
    }
    let skip_field = |bytes: &'_ [u8]| -> Result<usize, PngTextError> {
        bytes
            .iter()
            .position(|&b| b == 0)
            .ok_or(PngTextError::Malformed("an iTXt field without its NUL"))
    };
    let language = skip_field(rest)?;
    let rest = &rest[language + 1..];
    let translated = skip_field(rest)?;
    let body = &rest[translated + 1..];
    let value = std::str::from_utf8(body)
        .map_err(|_| PngTextError::Malformed("an iTXt text that isn't UTF-8"))?;
    Ok(Some((key, value.to_string())))
}

/// CRC-32 as PNG uses it (ISO 3309: polynomial `0xEDB88320` reflected, initial and final XOR
/// `0xFFFFFFFF`).
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffff_u32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = u32::try_from(data.len()).unwrap().to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let mut covered = kind.to_vec();
        covered.extend_from_slice(data);
        out.extend_from_slice(&crc32(&covered).to_be_bytes());
        out
    }

    fn png(chunks: &[Vec<u8>]) -> Vec<u8> {
        let mut out = SIGNATURE.to_vec();
        out.extend(chunk(b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0]));
        for c in chunks {
            out.extend_from_slice(c);
        }
        out.extend(chunk(b"IDAT", &[0x78, 0x01, 0, 0, 0, 0xff, 0xff]));
        out.extend(chunk(b"IEND", &[]));
        out
    }

    fn itxt_data(key: &str, compressed: bool, value: &[u8]) -> Vec<u8> {
        let mut d = key.as_bytes().to_vec();
        d.extend_from_slice(&[0, u8::from(compressed), 0]);
        d.extend_from_slice(b"en\0Prompt\0");
        d.extend_from_slice(value);
        d
    }

    #[test] // spec: CORE-179, ARCH-060
    fn reads_text_and_uncompressed_itxt_and_skips_ztxt() {
        let bytes = png(&[
            chunk(b"tEXt", b"prompt\0{\"a\": 1}"),
            chunk(b"zTXt", b"workflow\0\0\x78\x9c\x03\x00\x00\x00\x00\x01"),
            chunk(
                b"iTXt",
                &itxt_data("comment", false, "caf\u{e9} \u{1f600}".as_bytes()),
            ),
            chunk(b"iTXt", &itxt_data("packed", true, b"\x78\x9c\x03\x00")),
            chunk(b"tEXt", b"Author\0Andr\xe9"),
        ]);
        let found = read_text_chunks(&bytes, &PngTextLimits::default()).unwrap();
        assert_eq!(
            found,
            [
                ("prompt".to_string(), "{\"a\": 1}".to_string()),
                ("comment".to_string(), "caf\u{e9} \u{1f600}".to_string()),
                ("Author".to_string(), "Andr\u{e9}".to_string()),
            ]
        );
        // From a reader too, and nothing after IEND counts.
        let mut trailing = bytes.clone();
        trailing.extend_from_slice(b"garbage after the end");
        let from =
            read_text_chunks_from(&mut io::Cursor::new(&trailing), &PngTextLimits::default())
                .unwrap();
        assert_eq!(from, found);
        assert!(matches!(
            read_text_chunks(b"GIF89a....", &PngTextLimits::default()),
            Err(PngTextError::NotPng)
        ));
    }

    #[test] // spec: CORE-179, ARCH-060
    fn oversized_and_damaged_text_is_refused() {
        let lim = PngTextLimits {
            max_chunk: 16,
            max_chunks: 2,
        };
        let big = png(&[chunk(b"tEXt", b"prompt\0this text is longer than sixteen")]);
        assert!(matches!(
            read_text_chunks(&big, &lim),
            Err(PngTextError::TooLarge)
        ));
        let many = png(&[
            chunk(b"tEXt", b"a\x001"),
            chunk(b"tEXt", b"b\x002"),
            chunk(b"tEXt", b"c\x003"),
        ]);
        assert!(matches!(
            read_text_chunks(&many, &lim),
            Err(PngTextError::TooLarge)
        ));
        // A length that claims more than there is: refused, nothing allocated from it.
        let mut claims = SIGNATURE.to_vec();
        claims.extend_from_slice(&0x7fff_fff0u32.to_be_bytes());
        claims.extend_from_slice(b"IDAT");
        assert!(matches!(
            read_text_chunks(&claims, &lim),
            Err(PngTextError::Malformed(_))
        ));
        let mut bad_crc = png(&[chunk(b"tEXt", b"a\0b")]);
        let at = SIGNATURE.len() + 25 + 8 + 3;
        bad_crc[at] ^= 0xff;
        assert!(matches!(
            read_text_chunks(&bad_crc, &PngTextLimits::default()),
            Err(PngTextError::Malformed(_))
        ));
        let no_end = &png(&[])[..SIGNATURE.len() + 25];
        assert!(matches!(
            read_text_chunks(no_end, &PngTextLimits::default()),
            Err(PngTextError::Malformed(_))
        ));
        let bad_utf8 = png(&[chunk(b"iTXt", &itxt_data("k", false, b"\xff\xfe"))]);
        assert!(matches!(
            read_text_chunks(&bad_utf8, &PngTextLimits::default()),
            Err(PngTextError::Malformed(_))
        ));
    }

    #[test] // spec: CORE-179, ARCH-060
    fn a_walk_over_many_chunks_stops_at_the_cap() {
        // 10,000 empty chunks of a type nothing reads: the walk stops at the cap.
        let empty: Vec<Vec<u8>> = (0..10_000).map(|_| chunk(b"zzZz", &[])).collect();
        let many = png(&empty);
        assert!(matches!(
            read_text_chunks(&many, &PngTextLimits::default()),
            Err(PngTextError::TooLarge)
        ));
        assert!(matches!(
            read_text_chunk_from(
                &mut io::Cursor::new(&many),
                "prompt",
                &PngTextLimits::default()
            ),
            Err(PngTextError::TooLarge)
        ));
        // Up to the cap, the walk goes on to IEND.
        let fewer: Vec<Vec<u8>> = (0..MAX_WALK - 4).map(|_| chunk(b"zzZz", &[])).collect();
        let mut chunks = fewer;
        chunks.push(chunk(b"tEXt", b"prompt\0{}"));
        let read = read_text_chunk_from(
            &mut io::Cursor::new(png(&chunks)),
            "prompt",
            &PngTextLimits::default(),
        );
        assert_eq!(read.unwrap().as_deref(), Some("{}"));
    }

    #[test] // spec: CORE-179, ARCH-060
    fn only_the_wanted_chunks_size_and_damage_count() {
        let lim = PngTextLimits::default();
        let read = |bytes: &[u8]| read_text_chunk_from(&mut io::Cursor::new(bytes), "prompt", &lim);
        // A 2 MiB workflow chunk before the prompt is skipped, never read.
        let mut workflow = b"workflow\0".to_vec();
        workflow.resize(2 * 1024 * 1024, b'x');
        let big = png(&[
            chunk(b"tEXt", &workflow),
            chunk(b"tEXt", b"prompt\0{\"a\": 1}"),
        ]);
        assert_eq!(read(&big).unwrap().as_deref(), Some("{\"a\": 1}"));
        // A damaged chunk with another keyword: a bad CRC, a keyword too long, a bad iTXt.
        let mut bad_crc = chunk(b"tEXt", b"comment\0hello");
        let last = bad_crc.len() - 1;
        bad_crc[last] ^= 0xff;
        let long_key = chunk(b"tEXt", &[b'k'; 120]);
        let bad_itxt = chunk(b"iTXt", &itxt_data("comment", false, b"\xff\xfe"));
        let damaged = png(&[bad_crc, long_key, bad_itxt, chunk(b"tEXt", b"prompt\0ok")]);
        assert_eq!(read(&damaged).unwrap().as_deref(), Some("ok"));
        // The prompt itself over the limit, or damaged: refused.
        let mut prompt = b"prompt\0".to_vec();
        prompt.resize(lim.max_chunk + 1, b'x');
        assert!(matches!(
            read(&png(&[chunk(b"tEXt", &prompt)])),
            Err(PngTextError::TooLarge)
        ));
        let mut bad_prompt = chunk(b"tEXt", b"prompt\0ok");
        let last = bad_prompt.len() - 1;
        bad_prompt[last] ^= 0xff;
        assert!(matches!(
            read(&png(&[bad_prompt])),
            Err(PngTextError::Malformed(_))
        ));
        // A keyword that only starts with the wanted one, a compressed iTXt and none at all.
        let other = png(&[
            chunk(b"tEXt", b"prompts\0no"),
            chunk(b"iTXt", &itxt_data("prompt", true, b"\x78\x9c")),
        ]);
        assert_eq!(read(&other).unwrap(), None);
        assert!(matches!(read(b"GIF89a"), Err(PngTextError::NotPng)));
    }

    proptest! {
        /// Any bytes, a PNG prefix or not, are read or refused, never a panic.
        #[test] // spec: CORE-179, ARCH-060
        fn any_bytes_are_parsed_or_refused_without_panic(
            tail in proptest::collection::vec(any::<u8>(), 0..512),
            signed in any::<bool>(),
        ) {
            let mut bytes = if signed { SIGNATURE.to_vec() } else { Vec::new() };
            bytes.extend_from_slice(&tail);
            let _ = read_text_chunks(&bytes, &PngTextLimits::default());
            let _ = read_text_chunks(&bytes, &PngTextLimits { max_chunk: 4, max_chunks: 1 });
        }

        /// A PNG of random text chunks reads back what was written.
        #[test] // spec: CORE-179
        fn text_chunks_read_back(values in proptest::collection::vec("[a-z]{1,8}", 0..6)) {
            let chunks: Vec<Vec<u8>> = values
                .iter()
                .map(|v| chunk(b"tEXt", format!("k\0{v}").as_bytes()))
                .collect();
            let found = read_text_chunks(&png(&chunks), &PngTextLimits::default()).unwrap();
            let texts: Vec<String> = found.into_iter().map(|(_, v)| v).collect();
            prop_assert_eq!(texts, values);
        }
    }
}
