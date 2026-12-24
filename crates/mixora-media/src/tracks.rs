use std::fs::{File, OpenOptions};
use std::io::{Error, ErrorKind, Read, Result, Seek, SeekFrom, Write};
use std::path::Path;

type Range = std::ops::Range<u64>;

/// Players play every audio track of an MP4 or MOV at once unless told that they are
/// alternatives. Leaves only the first one on; editors still see them all.
pub fn play_only_the_first(path: &Path) -> Result<()> {
    let mut file = OpenOptions::new().read(true).write(true).open(path)?;
    let whole = 0..file.metadata()?.len();
    let mut first = true;
    for moov in atoms(&mut file, whole, *b"moov")? {
        for track in atoms(&mut file, moov, *b"trak")? {
            if is_sound(&mut file, track.clone())? {
                make_alternative(&mut file, track, first)?;
                first = false;
            }
        }
    }
    Ok(())
}

/// The contents of each `wanted` atom directly inside `range`.
fn atoms(file: &mut File, range: Range, wanted: [u8; 4]) -> Result<Vec<Range>> {
    let mut found = Vec::new();
    let mut at = range.start;
    while at + 8 <= range.end {
        let header: [u8; 8] = read(file, at)?;
        let [a, b, c, d, kind @ ..] = header;
        let (size, header) = match u32::from_be_bytes([a, b, c, d]) {
            0 => (range.end - at, 8),
            1 => (u64::from_be_bytes(read(file, at + 8)?), 16),
            size => (size.into(), 8),
        };
        let end = at.checked_add(size).filter(|end| *end <= range.end);
        let end = end.filter(|_| size >= header);
        let end = end.ok_or_else(|| Error::from(ErrorKind::InvalidData))?;
        if kind == wanted {
            found.push(at + header..end);
        }
        at = end;
    }
    Ok(found)
}

fn is_sound(file: &mut File, track: Range) -> Result<bool> {
    for media in atoms(file, track, *b"mdia")? {
        if let Some(handler) = atoms(file, media, *b"hdlr")?.first() {
            return Ok(&read::<4>(file, handler.start + 8)? == b"soun");
        }
    }
    Ok(false)
}

fn make_alternative(file: &mut File, track: Range, on: bool) -> Result<()> {
    for header in atoms(file, track, *b"tkhd")? {
        let [version, high, middle, flags] = read(file, header.start)?;
        let flags = if on { flags | 1 } else { flags & !1 };
        write(file, header.start, &[version, high, middle, flags])?;
        // Version 1 has longer times before the group.
        let group = if version == 1 { 46 } else { 34 };
        write(file, header.start + group, &1_u16.to_be_bytes())?;
    }
    Ok(())
}

fn read<const N: usize>(file: &mut File, at: u64) -> Result<[u8; N]> {
    let mut bytes = [0; N];
    file.seek(SeekFrom::Start(at))?;
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn write(file: &mut File, at: u64, bytes: &[u8]) -> Result<()> {
    file.seek(SeekFrom::Start(at))?;
    file.write_all(bytes)
}
