//! The disk-usage treemap's layout: squarified rectangles (Bruls, Huizing and van Wijk),
//! each item's area in proportion to its bytes, as near square as the rest allow.

use serde::{Deserialize, Serialize};

/// A rectangle in the view's pixels.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Each item with bytes, its rectangle within `rect`, biggest first; items of no bytes
/// get none.
pub fn squarify<T: Copy>(items: &[(T, u64)], rect: Rect) -> Vec<(T, Rect)> {
    let mut sorted: Vec<(T, u64)> = items.iter().copied().filter(|(_, n)| *n > 0).collect();
    sorted.sort_by_key(|item| std::cmp::Reverse(item.1));
    let total: u64 = sorted.iter().map(|(_, n)| n).sum();
    if total == 0 || rect.w <= 0.0 || rect.h <= 0.0 {
        return Vec::new();
    }
    let scale = rect.w * rect.h / total as f64;
    let mut placed = Vec::with_capacity(sorted.len());
    let mut free = rect;
    let mut row: Vec<(T, f64)> = Vec::new();
    for (item, bytes) in sorted {
        let area = bytes as f64 * scale;
        let side = free.w.min(free.h);
        let with = worst(row.iter().map(|r| r.1).chain([area]), side);
        if row.is_empty() || with <= worst(row.iter().map(|r| r.1), side) {
            row.push((item, area));
        } else {
            lay_row(&row, &mut free, &mut placed);
            row = vec![(item, area)];
        }
    }
    lay_row(&row, &mut free, &mut placed);
    placed
}

/// The worst aspect ratio of a row of these areas along a side of `side`.
fn worst(areas: impl Iterator<Item = f64> + Clone, side: f64) -> f64 {
    let sum: f64 = areas.clone().sum();
    if sum <= 0.0 {
        return f64::INFINITY;
    }
    let side2 = side * side;
    let sum2 = sum * sum;
    areas
        .map(|a| (side2 * a / sum2).max(sum2 / (side2 * a)))
        .fold(0.0, f64::max)
}

/// Lays `row` along the shorter side of `free`, then takes it out of `free`.
fn lay_row<T: Copy>(row: &[(T, f64)], free: &mut Rect, placed: &mut Vec<(T, Rect)>) {
    let sum: f64 = row.iter().map(|r| r.1).sum();
    if row.is_empty() || sum <= 0.0 {
        return;
    }
    if free.w >= free.h {
        // A column at the left, as tall as `free`.
        let width = sum / free.h;
        let mut y = free.y;
        for &(item, area) in row {
            let h = area / width;
            placed.push((
                item,
                Rect {
                    x: free.x,
                    y,
                    w: width,
                    h,
                },
            ));
            y += h;
        }
        free.x += width;
        free.w -= width;
    } else {
        // A row at the top, as wide as `free`.
        let height = sum / free.w;
        let mut x = free.x;
        for &(item, area) in row {
            let w = area / height;
            placed.push((
                item,
                Rect {
                    x,
                    y: free.y,
                    w,
                    h: height,
                },
            ));
            x += w;
        }
        free.y += height;
        free.h -= height;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn overlaps(a: &Rect, b: &Rect) -> bool {
        const EPS: f64 = 1e-6;
        a.x + EPS < b.x + b.w
            && b.x + EPS < a.x + a.w
            && a.y + EPS < b.y + b.h
            && b.y + EPS < a.y + a.h
    }

    #[test]
    fn squarify_fills_the_rect_without_overlap() {
        let items: Vec<(u32, u64)> = vec![
            (1, 600),
            (2, 600),
            (3, 400),
            (4, 300),
            (5, 200),
            (6, 200),
            (7, 100),
            (8, 0),
        ];
        let rect = Rect {
            x: 10.0,
            y: 20.0,
            w: 600.0,
            h: 400.0,
        };
        let tiles = squarify(&items, rect);
        assert_eq!(tiles.len(), 7, "the empty item gets no tile");
        let total: u64 = items.iter().map(|(_, n)| n).sum();
        let area = rect.w * rect.h;
        let mut covered = 0.0;
        for (id, tile) in &tiles {
            let bytes = items.iter().find(|(i, _)| i == id).unwrap().1;
            let share = tile.w * tile.h;
            covered += share;
            // In proportion to its bytes.
            assert!(
                (share - area * bytes as f64 / total as f64).abs() < 1e-6,
                "{id}"
            );
            // Inside the rect.
            assert!(tile.x >= rect.x - 1e-6 && tile.y >= rect.y - 1e-6);
            assert!(tile.x + tile.w <= rect.x + rect.w + 1e-6);
            assert!(tile.y + tile.h <= rect.y + rect.h + 1e-6);
        }
        assert!((covered - area).abs() < 1e-6, "fills it");
        for (i, (_, a)) in tiles.iter().enumerate() {
            for (_, b) in &tiles[i + 1..] {
                assert!(!overlaps(a, b), "{a:?} and {b:?}");
            }
        }
        // Squarified: no sliver thinner than one part in twenty of its length here.
        for (_, tile) in &tiles {
            let ratio = tile.w.max(tile.h) / tile.w.min(tile.h);
            assert!(ratio < 20.0, "{tile:?}");
        }
        assert!(squarify::<u32>(&[], rect).is_empty());
    }
}
