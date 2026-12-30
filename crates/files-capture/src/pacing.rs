//! A recording's clock (DESIGN D-34): constant frame rate, so each frame time gets a
//! frame (the last one again when nothing changed), and pausing leaves no gap in the
//! file. Ticks written late are counted, for NFR-9's dropped frames.

use std::time::{Duration, Instant};

/// Frame times for a recording at `fps`, in recording time (pauses left out).
#[derive(Debug, Clone)]
pub struct Pacer {
    fps: u32,
    started: Instant,
    paused_for: Duration,
    paused_at: Option<Instant>,
    /// The next frame number to write.
    next: u64,
    late: u64,
}

impl Pacer {
    pub fn new(fps: u32, started: Instant) -> Pacer {
        Pacer {
            fps: fps.max(1),
            started,
            paused_for: Duration::ZERO,
            paused_at: None,
            next: 0,
            late: 0,
        }
    }

    /// The frames due by `now` and not yet written, in order; none while paused.
    pub fn due(&mut self, now: Instant) -> std::ops::Range<u64> {
        let first = self.next;
        if self.paused_at.is_some() {
            return first..first;
        }
        let elapsed = self.recording_time(now);
        // Frame n is due once n / fps seconds of recording have passed.
        let count = (elapsed.as_nanos() * u128::from(self.fps) / 1_000_000_000) as u64 + 1;
        let end = count.max(first);
        let frame = self.frame();
        for n in first..end {
            if elapsed.saturating_sub(self.time_of(n)) > frame {
                self.late += 1;
            }
        }
        self.next = end;
        first..end
    }

    /// When frame `n` shows, in 100-nanosecond units from the start of the file.
    pub fn timestamp(&self, n: u64) -> i64 {
        let fps = u64::from(self.fps);
        i64::try_from((n * 10_000_000 + fps / 2) / fps).unwrap_or(i64::MAX)
    }

    pub fn pause(&mut self, now: Instant) {
        if self.paused_at.is_none() {
            self.paused_at = Some(now);
        }
    }

    pub fn resume(&mut self, now: Instant) {
        if let Some(at) = self.paused_at.take() {
            self.paused_for += now.saturating_duration_since(at);
        }
    }

    pub fn is_paused(&self) -> bool {
        self.paused_at.is_some()
    }

    /// How long the pauses that ended took, together.
    pub fn paused_for(&self) -> Duration {
        self.paused_for
    }

    /// How long until the next frame is due, from `now`.
    pub fn wait(&self, now: Instant) -> Duration {
        if self.paused_at.is_some() {
            return self.frame();
        }
        self.time_of(self.next)
            .saturating_sub(self.recording_time(now))
    }

    /// Recording time at `now`: since the start, pauses left out.
    fn recording_time(&self, now: Instant) -> Duration {
        let until = self.paused_at.unwrap_or(now);
        until
            .saturating_duration_since(self.started)
            .saturating_sub(self.paused_for)
    }

    /// When frame `n` is due, in recording time.
    fn time_of(&self, n: u64) -> Duration {
        Duration::from_nanos(n.saturating_mul(1_000_000_000) / u64::from(self.fps))
    }

    /// Frames written more than one frame's time late.
    pub fn late(&self) -> u64 {
        self.late
    }

    /// Frames written so far.
    pub fn written(&self) -> u64 {
        self.next
    }

    fn frame(&self) -> Duration {
        Duration::from_nanos(1_000_000_000 / u64::from(self.fps))
    }
}

/// `paths` as the clipboard's CF_HDROP: a DROPFILES header, then each path in UTF-16
/// with its NUL, and one more NUL.
pub fn drop_files(paths: &[std::path::PathBuf]) -> Vec<u8> {
    use std::os::windows::ffi::OsStrExt;
    let mut list = Vec::new();
    // DROPFILES: where the paths start, a point and "non-client" (unused), wide text.
    for field in [20u32, 0, 0, 0, 1] {
        list.extend_from_slice(&field.to_le_bytes());
    }
    for path in paths {
        for unit in path.as_os_str().encode_wide().chain(std::iter::once(0)) {
            list.extend_from_slice(&unit.to_le_bytes());
        }
    }
    list.extend_from_slice(&0u16.to_le_bytes());
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn frames_come_at_the_frame_rate() {
        let start = Instant::now();
        let mut pacer = Pacer::new(60, start);
        assert_eq!(pacer.due(start), 0..1, "the first frame at once");
        assert_eq!(
            pacer.due(start + ms(10)),
            1..1,
            "nothing new before 16.7 ms"
        );
        assert_eq!(pacer.due(start + ms(17)), 1..2);
        // A slow loop catches up: every frame time gets its frame (constant frame rate).
        assert_eq!(pacer.due(start + ms(100)), 2..7);
        assert_eq!(pacer.timestamp(0), 0);
        assert_eq!(pacer.timestamp(1), 166_667);
        assert_eq!(pacer.timestamp(60), 10_000_000, "60 frames are one second");
    }

    #[test]
    fn pausing_leaves_no_gap() {
        let start = Instant::now();
        let mut pacer = Pacer::new(10, start);
        assert_eq!(pacer.due(start + ms(250)), 0..3);
        pacer.pause(start + ms(250));
        assert!(pacer.is_paused());
        assert_eq!(pacer.due(start + ms(5_000)), 3..3, "nothing while paused");
        pacer.resume(start + ms(5_250));
        // Recording time picks up at 250 ms: frame 3 is due at 300 ms of it.
        assert_eq!(pacer.due(start + ms(5_290)), 3..3);
        assert_eq!(pacer.due(start + ms(5_300)), 3..4);
        assert_eq!(
            pacer.timestamp(3),
            3_000_000,
            "frame 3 shows at 0.3 s of the file"
        );
        assert_eq!(pacer.written(), 4);
    }

    #[test]
    fn the_wait_is_until_the_next_frame() {
        let start = Instant::now();
        let mut pacer = Pacer::new(50, start);
        pacer.due(start);
        assert_eq!(pacer.wait(start + ms(5)), ms(15));
        pacer.pause(start + ms(5));
        assert_eq!(pacer.wait(start + ms(6)), ms(20), "paused: a frame's time");
    }

    #[test]
    fn frames_written_late_are_counted() {
        let start = Instant::now();
        let mut pacer = Pacer::new(10, start);
        pacer.due(start);
        // Frames 1 to 4 written at 450 ms: frames 1, 2 and 3 are more than 100 ms late.
        assert_eq!(pacer.due(start + ms(450)), 1..5);
        assert_eq!(pacer.late(), 3);
    }

    #[test]
    fn a_file_goes_to_the_clipboard_as_a_drop_list() {
        let list = drop_files(&[std::path::PathBuf::from(r"C:\a.mp4")]);
        let field = |at: usize| u32::from_le_bytes(list[at..at + 4].try_into().unwrap());
        assert_eq!(field(0), 20, "the paths start after the header");
        assert_eq!(field(16), 1, "wide characters");
        let text: Vec<u16> = list[20..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_le_bytes(*b))
            .collect();
        let mut wanted: Vec<u16> = r"C:\a.mp4".encode_utf16().collect();
        wanted.extend([0, 0]);
        assert_eq!(text, wanted);
    }
}
