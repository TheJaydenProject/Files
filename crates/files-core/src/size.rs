//! Sizes as the window writes them (DESIGN Part II, folders.sizes): three significant
//! figures in the first unit where the value is below 999.5, 1,024 bytes to the KB. The
//! same rules as the UI's formatSize(bytes, 1024), for messages Rust writes.

const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];

pub fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        return if bytes == 1 {
            "1 byte".to_owned()
        } else {
            format!("{bytes} bytes")
        };
    }
    let bytes = bytes as f64;
    let mut divisor = 1024.0;
    let mut unit = 0;
    while bytes / divisor >= 999.5 && unit < UNITS.len() - 1 {
        divisor *= 1024.0;
        unit += 1;
    }
    format!("{} {}", three_figures(bytes, divisor), UNITS[unit])
}

/// Rounds the scaled whole number rather than the fraction, as the UI does; a value that
/// rounds up to the next figure (9.996 to 10.0) takes one decimal fewer.
fn three_figures(bytes: f64, divisor: f64) -> String {
    for decimals in [2, 1] {
        let scale = 10f64.powi(decimals);
        let scaled = (bytes * scale / divisor).round();
        if scaled < 1000.0 {
            return format!("{:.*}", decimals as usize, scaled / scale);
        }
    }
    format!("{}", (bytes / divisor).round())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_as_the_window_shows_them() {
        let cases = [
            (0, "0 bytes"),
            (1, "1 byte"),
            (512, "512 bytes"),
            (4_055, "3.96 KB"),
            (209_920, "205 KB"),
            (1_023_999, "0.98 MB"),
            (1_500_000_000, "1.40 GB"),
        ];
        for (bytes, text) in cases {
            assert_eq!(format_size(bytes), text, "{bytes}");
        }
    }

    #[test]
    fn rounding_up_to_the_next_figure_keeps_three_figures() {
        assert_eq!(format_size(10_236), "10.0 KB");
        assert_eq!(format_size(102_360), "100 KB");
    }
}
