//! The byte view's Compare with… (Part II): where two files' bytes differ, which F7 and
//! Shift+F7 walk.

use std::io;

use crate::piece_table::PieceTable;

/// How much of each file one comparison step reads.
const STEP: u64 = 64 << 10;

/// The first byte at or after `from` (forward), or the last before `from` (back), where
/// `a` and `b` differ; a byte one file has and the other hasn't counts as different.
pub fn next_difference(
    a: &PieceTable,
    b: &PieceTable,
    from: u64,
    forward: bool,
) -> io::Result<Option<u64>> {
    let (len_a, len_b) = (a.len(), b.len());
    let (shorter, longer) = (len_a.min(len_b), len_a.max(len_b));
    if forward {
        let mut at = from;
        while at < shorter {
            let take = usize::try_from(STEP.min(shorter - at)).unwrap_or(0);
            let (x, y) = (a.read(at, take)?, b.read(at, take)?);
            if let Some(i) = x.iter().zip(&y).position(|(p, q)| p != q) {
                return Ok(Some(at + i as u64));
            }
            at += take as u64;
        }
        // Past the shorter file, every byte differs.
        return Ok((from.max(shorter) < longer).then_some(from.max(shorter)));
    }
    if from == 0 {
        return Ok(None);
    }
    if from > shorter && from - 1 < longer {
        return Ok(Some(from - 1));
    }
    let mut end = from.min(shorter);
    while end > 0 {
        let start = end.saturating_sub(STEP);
        let take = usize::try_from(end - start).unwrap_or(0);
        let (x, y) = (a.read(start, take)?, b.read(start, take)?);
        if let Some(i) = x.iter().zip(&y).rposition(|(p, q)| p != q) {
            return Ok(Some(start + i as u64));
        }
        end = start;
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn next_difference_both_ways() {
        let d = tempfile::tempdir().unwrap();
        let (left, right) = (d.path().join("a.bin"), d.path().join("b.bin"));
        let mut a = vec![7u8; 200_000];
        let mut b = a.clone();
        b[5] = 0;
        b[150_000] = 1;
        a.push(9); // a is longer: its last byte differs from nothing.
        fs::write(&left, &a).unwrap();
        fs::write(&right, &b).unwrap();
        let ta = PieceTable::open(&left, 1 << 30).unwrap();
        let tb = PieceTable::open(&right, 1 << 30).unwrap();
        assert_eq!(next_difference(&ta, &tb, 0, true).unwrap(), Some(5));
        assert_eq!(next_difference(&ta, &tb, 6, true).unwrap(), Some(150_000));
        assert_eq!(
            next_difference(&ta, &tb, 150_001, true).unwrap(),
            Some(200_000)
        );
        assert_eq!(next_difference(&ta, &tb, 200_001, true).unwrap(), None);
        assert_eq!(next_difference(&ta, &tb, 149_999, false).unwrap(), Some(5));
        assert_eq!(next_difference(&ta, &tb, 5, false).unwrap(), None);
    }
}
