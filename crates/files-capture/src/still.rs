//! Still captures (DESIGN FR-16, Part II "Capture hotkeys"): where each lands, as
//! `Captures\YYYY-MM\YYYY-MM-DD HH-MM-SS.png`, and how a frame becomes the file and the
//! clipboard's picture.

use std::path::{Path, PathBuf};

use files_media::Frame;
use files_win::LocalTime;

use crate::overlay::Rect;

/// The part `region` of the screens, put together from each monitor's frame (`screens`:
/// where each monitor is, and its frame). Where no monitor is (between monitors of
/// different heights) the picture is transparent.
pub fn compose(screens: &[(Rect, &Frame)], region: Rect) -> Frame {
    let width = usize::try_from(region.width).unwrap_or(0);
    let height = usize::try_from(region.height).unwrap_or(0);
    let mut pixels = vec![0u8; width * height * 4];
    for (screen, frame) in screens {
        // The monitor as its frame covers it: a frame a pixel short is clipped, not read
        // past.
        let covered = Rect {
            width: screen
                .width
                .min(i32::try_from(frame.width).unwrap_or(i32::MAX)),
            height: screen
                .height
                .min(i32::try_from(frame.height).unwrap_or(i32::MAX)),
            ..*screen
        };
        let Some(both) = covered.intersect(region) else {
            continue;
        };
        let row = both.width as usize * 4;
        for y in both.y..both.y + both.height {
            let from =
                ((y - screen.y) as usize * frame.width as usize + (both.x - screen.x) as usize) * 4;
            let to = ((y - region.y) as usize * width + (both.x - region.x) as usize) * 4;
            pixels[to..to + row].copy_from_slice(&frame.pixels[from..from + row]);
        }
    }
    Frame {
        width: width as u32,
        height: height as u32,
        pixels,
    }
}

/// How many names a save tries when another capture takes each first.
const NAME_TRIES: usize = 50;

/// Saves `frame` as a PNG under `folder` (its month's folder, made when missing), named
/// by `now`: the file and its size. A file already there is never written over.
pub fn save_still(frame: &Frame, folder: &Path, now: LocalTime) -> Result<(PathBuf, u64), String> {
    let png = files_media::encode_png(frame).map_err(|e| e.to_string())?;
    save_png(&png, folder, now)
}

/// Saves `png` under `folder` as `save_still` does.
pub fn save_png(png: &[u8], folder: &Path, now: LocalTime) -> Result<(PathBuf, u64), String> {
    save_png_with(png, folder, now, &|file, png| {
        use std::io::Write;
        file.write_all(png).and_then(|()| file.sync_all())
    })
}

/// `save_png`, writing through `write`: the PNG goes to a partial of its own first and is
/// moved to its name once written, never over a file, so a failed write (a full disk)
/// leaves nothing under the capture's name, nor anything at all (A-M1).
pub(crate) fn save_png_with(
    png: &[u8],
    folder: &Path,
    now: LocalTime,
    write: &dyn Fn(&mut std::fs::File, &[u8]) -> std::io::Result<()>,
) -> Result<(PathBuf, u64), String> {
    let first = capture_path(folder, now, "png", &|p| p.exists());
    if let Some(month) = first.parent() {
        std::fs::create_dir_all(month)
            .map_err(|e| format!("{} couldn't be made: {e}", month.display()))?;
    }
    let saved = |e: std::io::Error| format!("{} couldn't be saved: {e}", first.display());
    let mut partial = None;
    for n in 0..NAME_TRIES {
        let candidate = if n == 0 {
            first.with_extension("png.files-partial")
        } else {
            first.with_extension(format!("png.{n}.files-partial"))
        };
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => {
                partial = Some((candidate, file));
                break;
            }
            // Another capture's partial: the next name.
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(saved(e)),
        }
    }
    let Some((partial, mut file)) = partial else {
        return Err("No free name was found for the capture.".into());
    };
    if let Err(e) = write(&mut file, png) {
        drop(file);
        let _ = std::fs::remove_file(&partial);
        return Err(saved(e));
    }
    drop(file);
    for _ in 0..NAME_TRIES {
        let path = capture_path(folder, now, "png", &|p| p.exists());
        match files_win::move_path(&partial, &path) {
            Ok(()) => return Ok((path, png.len() as u64)),
            // Another capture took the name since it was looked at: the next one.
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => {
                let _ = std::fs::remove_file(&partial);
                return Err(saved(e));
            }
        }
    }
    let _ = std::fs::remove_file(&partial);
    Err("No free name was found for the capture.".into())
}

/// Where a capture taken at `now` goes under `root`: its month's folder, named by the
/// time to the second; a name already taken that second gets " (2)", " (3)" and on.
pub fn capture_path(
    root: &Path,
    now: LocalTime,
    extension: &str,
    exists: &dyn Fn(&Path) -> bool,
) -> PathBuf {
    let month = root.join(format!("{:04}-{:02}", now.year, now.month));
    let stem = format!(
        "{:04}-{:02}-{:02} {:02}-{:02}-{:02}",
        now.year, now.month, now.day, now.hour, now.minute, now.second
    );
    let first = month.join(format!("{stem}.{extension}"));
    if !exists(&first) {
        return first;
    }
    (2u32..)
        .map(|n| month.join(format!("{stem} ({n}).{extension}")))
        .find(|path| !exists(path))
        .unwrap_or(first)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    fn at(hour: u16, minute: u16, second: u16) -> LocalTime {
        LocalTime {
            year: 2026,
            month: 12,
            day: 23,
            hour,
            minute,
            second,
        }
    }

    /// Every file under `root`, however deep.
    fn files_under(root: &Path) -> Vec<PathBuf> {
        let mut found = Vec::new();
        for entry in std::fs::read_dir(root).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                found.extend(files_under(&path));
            } else {
                found.push(path);
            }
        }
        found
    }

    #[test]
    fn a_still_that_fails_to_write_leaves_nothing_under_its_name() {
        // A full disk mid-write: the half-written PNG never sits under the capture's name;
        // it goes to a partial first, removed when the write fails (A-M1).
        let dir = tempfile::tempdir().unwrap();
        let failed = save_png_with(b"\x89PNG\r\n\x1a\n", dir.path(), at(10, 0, 0), &|_, _| {
            Err(std::io::Error::other("the disk is full"))
        })
        .unwrap_err();
        assert!(failed.contains("the disk is full"), "{failed}");
        assert_eq!(files_under(dir.path()), Vec::<PathBuf>::new());
        // A write that works lands under the capture's name, and nothing else is left.
        let (path, bytes) = save_png_with(
            b"\x89PNG\r\n\x1a\n",
            dir.path(),
            at(10, 0, 0),
            &|file, png| {
                use std::io::Write;
                file.write_all(png)
            },
        )
        .unwrap();
        assert_eq!(bytes, 8);
        assert_eq!(files_under(dir.path()), [path]);
    }

    #[test]
    fn capture_path_uses_month_folder_and_time() {
        let root = Path::new(r"C:\Users\me\OneDrive\Pictures\Captures");
        let path = capture_path(root, at(14, 5, 9), "png", &|_| false);
        assert_eq!(
            path,
            PathBuf::from(
                r"C:\Users\me\OneDrive\Pictures\Captures\2026-12\2026-12-23 14-05-09.png"
            )
        );
        let january = LocalTime {
            month: 1,
            day: 2,
            ..at(0, 0, 0)
        };
        assert_eq!(
            capture_path(Path::new(r"D:\Shots"), january, "mp4", &|_| false),
            PathBuf::from(r"D:\Shots\2026-01\2026-01-02 00-00-00.mp4")
        );
    }

    /// A `width` x `height` frame of one colour (blue, green, red), opaque.
    fn solid(width: u32, height: u32, bgr: [u8; 3]) -> Frame {
        let pixels = (0..width * height)
            .flat_map(|_| [bgr[0], bgr[1], bgr[2], 255])
            .collect();
        Frame::new(width, height, pixels).unwrap()
    }

    fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn a_region_spanning_two_monitors_takes_from_both() {
        let left = solid(4, 2, [0, 0, 255]);
        let right = solid(4, 2, [255, 0, 0]);
        // The right monitor sits left of the primary, at negative x, as Windows allows.
        let screens = [(rect(0, 0, 4, 2), &left), (rect(-4, 0, 4, 2), &right)];
        let region = compose(&screens, rect(-2, 0, 4, 2));
        assert_eq!((region.width, region.height), (4, 2));
        let blues: Vec<u8> = region.pixels.chunks(4).map(|p| p[0]).collect();
        assert_eq!(
            blues,
            [255, 255, 0, 0, 255, 255, 0, 0],
            "right monitor, then left"
        );
        assert!(!region.has_transparency());
    }

    #[test]
    fn where_no_monitor_is_the_region_is_transparent() {
        let tall = solid(2, 4, [9, 9, 9]);
        let short = solid(2, 2, [7, 7, 7]);
        let screens = [(rect(0, 0, 2, 4), &tall), (rect(2, 0, 2, 2), &short)];
        let region = compose(&screens, rect(0, 2, 4, 2));
        let alphas: Vec<u8> = region.pixels.chunks(4).map(|p| p[3]).collect();
        assert_eq!(alphas, [255, 255, 0, 0, 255, 255, 0, 0]);
    }

    #[test]
    fn a_still_is_saved_as_a_png_in_its_month_folder() {
        let dir = tempfile::tempdir().unwrap();
        let frame = solid(3, 2, [10, 20, 30]);
        let (path, bytes) = save_still(&frame, dir.path(), at(9, 8, 7)).unwrap();
        assert_eq!(path, dir.path().join(r"2026-12\2026-12-23 09-08-07.png"));
        let written = std::fs::read(&path).unwrap();
        assert_eq!(&written[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(bytes, written.len() as u64);
        // A second in the same second is kept beside it, never over it.
        let (again, _) = save_still(&frame, dir.path(), at(9, 8, 7)).unwrap();
        assert_eq!(
            again,
            dir.path().join(r"2026-12\2026-12-23 09-08-07 (2).png")
        );
        assert!(path.exists());
    }

    #[test]
    fn same_second_gets_a_suffix() {
        let root = Path::new(r"D:\Shots");
        let taken = RefCell::new(vec![
            PathBuf::from(r"D:\Shots\2026-12\2026-12-23 14-05-09.png"),
            PathBuf::from(r"D:\Shots\2026-12\2026-12-23 14-05-09 (2).png"),
        ]);
        let exists = |path: &Path| taken.borrow().iter().any(|t| t == path);
        assert_eq!(
            capture_path(root, at(14, 5, 9), "png", &exists),
            PathBuf::from(r"D:\Shots\2026-12\2026-12-23 14-05-09 (3).png")
        );
        // Names compare as Windows compares them: case doesn't make a name new.
        taken
            .borrow_mut()
            .push(PathBuf::from(r"D:\SHOTS\2026-12\2026-12-23 14-05-10.PNG"));
        let exists = |path: &Path| {
            taken.borrow().iter().any(|t| {
                t.to_string_lossy()
                    .eq_ignore_ascii_case(&path.to_string_lossy())
            })
        };
        assert_eq!(
            capture_path(root, at(14, 5, 10), "png", &exists),
            PathBuf::from(r"D:\Shots\2026-12\2026-12-23 14-05-10 (2).png")
        );
    }
}
