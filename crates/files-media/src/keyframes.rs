//! An MP4's index (DESIGN FR-16, "frame scrubbing over an index of keyframes"), read
//! from its boxes without decoding anything: when each picture shows, its size as
//! stored, which are key frames, and whether pictures are stored out of the order they
//! show (B-frames).

use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::MediaError;

/// The most pictures an index is read for: 46 hours at 60 frames a second. A file
/// claiming more is taken as damaged rather than filling memory.
const MOST_PICTURES: u64 = 10_000_000;
/// The biggest `moov` box read: the index of the longest recording is a few MB.
const LARGEST_MOOV: u64 = 256 * 1024 * 1024;
/// The most pictures an index of one stored size may claim: such a table holds no size
/// per picture, so a few bytes could claim millions. Real video (H.264) never has one;
/// raw video this long would be hundreds of GB.
const MOST_FIXED_SIZE_PICTURES: u64 = 100_000;

/// A key frame: a picture a lossless trim can start at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Keyframe {
    pub ts_ms: u64,
}

/// One picture as the index has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexedPicture {
    /// When it shows, from the start.
    pub ts_ms: u64,
    /// Its size as stored.
    pub bytes: u32,
    pub key: bool,
}

/// The picture track's index.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Mp4Index {
    /// Each picture, in the order stored.
    pub pictures: Vec<IndexedPicture>,
    pub duration_ms: u64,
    /// Pictures are stored out of the order they show, so a stored copy can't be cut
    /// exactly.
    pub reorders: bool,
}

fn be32(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

fn be64(data: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(data.get(at..at + 8)?.try_into().ok()?))
}

/// The boxes laid end to end in `data`: each one's type and payload. A box that runs
/// past the end stops the list.
fn children(data: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut found = Vec::new();
    let mut at = 0usize;
    while let (Some(size), Some(kind)) = (be32(data, at), data.get(at + 4..at + 8)) {
        let (header, size) = match size {
            1 => match be64(data, at + 8) {
                Some(large) => (16, large),
                None => break,
            },
            0 => (8, (data.len() - at) as u64),
            small => (8, u64::from(small)),
        };
        let Some(end) = usize::try_from(size).ok().and_then(|s| at.checked_add(s)) else {
            break;
        };
        if size < header || end > data.len() {
            break;
        }
        let mut name = [0u8; 4];
        name.copy_from_slice(kind);
        found.push((name, &data[at + header as usize..end]));
        at = end;
    }
    found
}

fn child<'a>(data: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    children(data)
        .into_iter()
        .find(|(name, _)| name == kind)
        .map(|(_, payload)| payload)
}

/// The `moov` box's payload, found by stepping over the boxes before it (the media
/// itself is never read).
fn read_moov(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    let mut file = File::open(path)?;
    let length = file.metadata()?.len();
    let mut at = 0u64;
    while at + 8 <= length {
        file.seek(SeekFrom::Start(at))?;
        let mut header = [0u8; 16];
        file.read_exact(&mut header[..8])?;
        let (head, size) = match be32(&header, 0).unwrap_or(0) {
            1 => {
                file.read_exact(&mut header[8..])?;
                (16, be64(&header, 8).unwrap_or(0))
            }
            0 => (8, length - at),
            small => (8, u64::from(small)),
        };
        // A size that runs past the end, or wraps the offset back round, ends the walk:
        // every step moves forward by at least a header, so it always ends.
        let Some(end) = at.checked_add(size) else {
            return Ok(None);
        };
        if size < head || end > length {
            return Ok(None);
        }
        if &header[4..8] == b"moov" {
            if size - head > LARGEST_MOOV {
                return Ok(None);
            }
            let mut moov = vec![0u8; (size - head) as usize];
            file.read_exact(&mut moov)?;
            return Ok(Some(moov));
        }
        at = end;
    }
    Ok(None)
}

/// The (count, value) runs of a table box (stts, ctts) after its version and count.
fn runs(table: &[u8]) -> Vec<(u32, u32)> {
    let entries = be32(table, 4).unwrap_or(0) as usize;
    (0..entries)
        .map_while(|i| Some((be32(table, 8 + i * 8)?, be32(table, 12 + i * 8)?)))
        .collect()
}

/// The video track's index from its `trak` and `mdia` boxes; None when a box it needs is
/// missing or damaged.
fn track_index(trak: &[u8], mdia: &[u8]) -> Option<Mp4Index> {
    let mdhd = child(mdia, b"mdhd")?;
    let (timescale, duration) = match mdhd.first()? {
        1 => (be32(mdhd, 20)?, be64(mdhd, 24)?),
        _ => (be32(mdhd, 12)?, u64::from(be32(mdhd, 16)?)),
    };
    if timescale == 0 {
        return None;
    }
    let stbl = child(child(mdia, b"minf")?, b"stbl")?;
    let stsz = child(stbl, b"stsz")?;
    let (fixed, count) = (be32(stsz, 4)?, u64::from(be32(stsz, 8)?));
    if count > MOST_PICTURES || (fixed != 0 && count > MOST_FIXED_SIZE_PICTURES) {
        return None;
    }
    let count = count as usize;
    let sizes: Vec<u32> = if fixed != 0 {
        vec![fixed; count]
    } else {
        (0..count).map_while(|i| be32(stsz, 12 + i * 4)).collect()
    };
    let mut decode = Vec::with_capacity(sizes.len());
    let mut clock = 0u64;
    'runs: for (repeat, delta) in runs(child(stbl, b"stts")?) {
        for _ in 0..repeat {
            if decode.len() == sizes.len() {
                break 'runs;
            }
            decode.push(clock);
            clock += u64::from(delta);
        }
    }
    // Composition offsets (B-frames): version 0 counts them unsigned, version 1 signed.
    let mut offsets: Vec<i64> = Vec::with_capacity(decode.len());
    if let Some(ctts) = child(stbl, b"ctts") {
        let signed = ctts.first() == Some(&1);
        'offsets: for (repeat, value) in runs(ctts) {
            let offset = if signed {
                i64::from(value as i32)
            } else {
                i64::from(value)
            };
            for _ in 0..repeat {
                if offsets.len() == decode.len() {
                    break 'offsets;
                }
                offsets.push(offset);
            }
        }
    }
    offsets.resize(decode.len(), 0);
    // No sync-sample table means every picture is a key frame.
    let keys: Option<HashSet<u32>> = child(stbl, b"stss").map(|stss| {
        let entries = be32(stss, 4).unwrap_or(0) as usize;
        (0..entries).map_while(|i| be32(stss, 8 + i * 4)).collect()
    });
    // An edit list's first entry may skip the start of the media (the B-frame delay).
    let skipped = child(trak, b"edts")
        .and_then(|edts| child(edts, b"elst"))
        .and_then(|elst| match elst.first()? {
            1 => be64(elst, 16).map(|t| t as i64),
            _ => be32(elst, 12).map(|t| i64::from(t as i32)),
        })
        .filter(|t| *t >= 0)
        .unwrap_or(0);
    let scale = u128::from(timescale);
    // In 128 bits, so a damaged time can't overflow; one that doesn't fit 64 bits of
    // milliseconds makes the index damaged.
    let ms = |units: u64| u64::try_from((u128::from(units) * 1000 + scale / 2) / scale).ok();
    let pictures: Vec<IndexedPicture> = decode
        .iter()
        .zip(&offsets)
        .zip(&sizes)
        .enumerate()
        .map(|(i, ((at, offset), bytes))| {
            Some(IndexedPicture {
                ts_ms: ms((*at as i64 + offset - skipped).max(0) as u64)?,
                bytes: *bytes,
                key: keys.as_ref().is_none_or(|k| k.contains(&(i as u32 + 1))),
            })
        })
        .collect::<Option<_>>()?;
    let reorders = pictures.windows(2).any(|w| w[1].ts_ms < w[0].ts_ms);
    Some(Mp4Index {
        pictures,
        duration_ms: ms(duration)?,
        reorders,
    })
}

/// The index of the MP4 at `path`.
pub fn read_index(path: &Path) -> Result<Mp4Index, MediaError> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let no_index = || MediaError::Failed(format!("{name} has no MP4 index."));
    let moov = read_moov(path)
        .map_err(|e| MediaError::Failed(format!("{name} couldn't be read: {e}")))?
        .ok_or_else(no_index)?;
    for (kind, trak) in children(&moov) {
        if &kind != b"trak" {
            continue;
        }
        let Some(mdia) = child(trak, b"mdia") else {
            continue;
        };
        let is_video = child(mdia, b"hdlr").and_then(|hdlr| hdlr.get(8..12)) == Some(b"vide");
        if is_video {
            return track_index(trak, mdia).ok_or_else(no_index);
        }
    }
    Err(no_index())
}

/// The key frames of the MP4 at `path`, in the order they show.
pub fn keyframes(path: &Path) -> Result<Vec<Keyframe>, MediaError> {
    let mut times: Vec<u64> = read_index(path)?
        .pictures
        .iter()
        .filter(|p| p.key)
        .map(|p| p.ts_ms)
        .collect();
    times.sort_unstable();
    times.dedup();
    Ok(times.into_iter().map(|ts_ms| Keyframe { ts_ms }).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_media::{encoder_here, recording};

    #[test]
    fn keyframes_are_read_from_the_index() {
        if !encoder_here() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = recording(dir.path(), "clip.mp4", 4, true);
        let index = read_index(&path).unwrap();
        assert_eq!(index.pictures.len(), 40);
        assert!(!index.reorders, "recordings keep no B-frames");
        assert!(
            index.duration_ms.abs_diff(4_000) <= 100,
            "{}",
            index.duration_ms
        );
        assert_eq!(
            keyframes(&path).unwrap(),
            [0, 1_000, 2_000, 3_000].map(|ts_ms| Keyframe { ts_ms })
        );
        assert_eq!(index.pictures[12].ts_ms, 1_200);
        assert!(index.pictures.iter().all(|p| p.bytes > 0));
    }

    /// A box: its size, its type, then `payload`.
    fn boxed(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = ((payload.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(payload);
        out
    }

    /// A full box's payload: version, no flags, then the u32s given.
    fn full(version: u8, words: &[u32]) -> Vec<u8> {
        let mut out = vec![version, 0, 0, 0];
        for w in words {
            out.extend_from_slice(&w.to_be_bytes());
        }
        out
    }

    #[test]
    fn the_boxes_are_read_as_laid_out() {
        // Four pictures, 100 units apart at 1000 a second; the second shows last (a
        // B-frame layout: ctts offsets), an edit list skips the first 100 units, and
        // only pictures 1 and 3 are key frames.
        let mdhd = boxed(b"mdhd", &full(0, &[0, 0, 1_000, 400]));
        let hdlr = boxed(
            b"hdlr",
            &[full(0, &[0]), b"vide".to_vec(), vec![0; 13]].concat(),
        );
        let stts = boxed(b"stts", &full(0, &[1, 4, 100]));
        let ctts = boxed(b"ctts", &full(0, &[4, 1, 100, 1, 300, 1, 0, 1, 100]));
        let stss = boxed(b"stss", &full(0, &[2, 1, 3]));
        let stsz = boxed(b"stsz", &full(0, &[0, 4, 10, 20, 30, 40]));
        let stbl = boxed(b"stbl", &[stts, ctts, stss, stsz].concat());
        let minf = boxed(b"minf", &stbl);
        let mdia = boxed(b"mdia", &[mdhd, hdlr, minf].concat());
        let elst = boxed(b"elst", &full(0, &[1, 400, 100, 0x0001_0000]));
        let edts = boxed(b"edts", &elst);
        let trak = boxed(b"trak", &[edts, mdia].concat());
        let moov = boxed(b"moov", &trak);
        let file = [
            boxed(b"ftyp", b"isom\0\0\0\0"),
            boxed(b"mdat", &[7; 100]),
            moov,
        ]
        .concat();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("made.mp4");
        std::fs::write(&path, file).unwrap();
        let index = read_index(&path).unwrap();
        let shows: Vec<(u64, u32, bool)> = index
            .pictures
            .iter()
            .map(|p| (p.ts_ms, p.bytes, p.key))
            .collect();
        // Decode times 0, 100, 200, 300 plus offsets 100, 300, 0, 100, less the edit's 100.
        assert_eq!(
            shows,
            [
                (0, 10, true),
                (300, 20, false),
                (100, 30, true),
                (300, 40, false)
            ]
        );
        assert!(index.reorders);
        assert_eq!(index.duration_ms, 400);
        assert_eq!(
            keyframes(&path).unwrap(),
            [Keyframe { ts_ms: 0 }, Keyframe { ts_ms: 100 }]
        );
    }

    /// A file of one video track with `mdhd`, `stts` and `stsz` as given, every picture a
    /// key frame (no stss).
    fn one_track(mdhd: Vec<u8>, stts: Vec<u8>, stsz: Vec<u8>) -> Vec<u8> {
        let hdlr = boxed(
            b"hdlr",
            &[full(0, &[0]), b"vide".to_vec(), vec![0; 13]].concat(),
        );
        let stbl = boxed(b"stbl", &[stts, stsz].concat());
        let minf = boxed(b"minf", &stbl);
        let mdia = boxed(b"mdia", &[mdhd, hdlr, minf].concat());
        let trak = boxed(b"trak", &mdia);
        [boxed(b"ftyp", b"isom\0\0\0\0"), boxed(b"moov", &trak)].concat()
    }

    /// `file` written as `name` in a new folder, and what read_index makes of it.
    fn index_of(name: &str, file: &[u8]) -> Result<Mp4Index, MediaError> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        std::fs::write(&path, file).unwrap();
        read_index(&path)
    }

    #[test]
    fn a_box_size_that_wraps_ends_the_walk() {
        // A box, then one claiming a 64-bit size that wraps the offset back round: the
        // walk ends there instead of going round for ever (A-8).
        let mut file = boxed(b"free", &[0; 8]);
        file.extend_from_slice(&1u32.to_be_bytes());
        file.extend_from_slice(b"free");
        file.extend_from_slice(&0xFFFF_FFFF_FFFF_FFF0u64.to_be_bytes());
        let err = index_of("wraps.mp4", &file).unwrap_err();
        assert_eq!(err.to_string(), "wraps.mp4 has no MP4 index.");
    }

    #[test]
    fn a_tiny_index_cant_claim_millions_of_pictures() {
        // A couple of hundred bytes saying 2,000,000 pictures of one stored size: taken as
        // damaged, not built into hundreds of MB of tables (A-M7).
        let file = one_track(
            boxed(b"mdhd", &full(0, &[0, 0, 1_000, 2_000_000])),
            boxed(b"stts", &full(0, &[1, 2_000_000, 1])),
            boxed(b"stsz", &full(0, &[100, 2_000_000])),
        );
        assert!(file.len() < 300, "{}", file.len());
        let err = index_of("claims.mp4", &file).unwrap_err();
        assert_eq!(err.to_string(), "claims.mp4 has no MP4 index.");
    }

    #[test]
    fn a_duration_too_long_to_count_is_damage_not_a_crash() {
        // mdhd version 1: a 64-bit duration at one unit a second, which in milliseconds
        // doesn't fit 64 bits (A-M7).
        let mdhd = boxed(
            b"mdhd",
            &[
                vec![1, 0, 0, 0],
                vec![0; 16],
                1u32.to_be_bytes().to_vec(),
                u64::MAX.to_be_bytes().to_vec(),
            ]
            .concat(),
        );
        let file = one_track(
            mdhd,
            boxed(b"stts", &full(0, &[1, 2, 1])),
            boxed(b"stsz", &full(0, &[0, 2, 10, 10])),
        );
        let err = index_of("long.mp4", &file).unwrap_err();
        assert_eq!(err.to_string(), "long.mp4 has no MP4 index.");
        // Late but countable times still read, in milliseconds.
        let late = one_track(
            boxed(b"mdhd", &full(0, &[0, 0, 1, 10])),
            boxed(b"stts", &full(0, &[1, 2, u32::MAX])),
            boxed(b"stsz", &full(0, &[0, 2, 10, 10])),
        );
        let index = index_of("late.mp4", &late).unwrap();
        assert_eq!(index.pictures[1].ts_ms, u64::from(u32::MAX) * 1_000);
    }

    #[test]
    fn a_file_without_an_index_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("not.mp4");
        std::fs::write(&path, b"plain text, no boxes at all").unwrap();
        let err = read_index(&path).unwrap_err();
        assert_eq!(err.to_string(), "not.mp4 has no MP4 index.");
    }
}
