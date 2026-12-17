//! Kubernetes quantities and ages, ported from `kubescope.sdk.models`
//! (`parse_cpu`, `parse_memory`, `format_age`).
//!
//! A quantity that cannot be read counts as 0 here, where the Python raises.

const DAY: u64 = 86_400;
const YEAR: u64 = 365 * DAY;

/// An age with its two biggest units, seconds only while it is under a minute,
/// and days and years only when it is that old: "45s", "22m", "4h4m", "5h",
/// "3d4h", "1a45d".
pub fn format_age(seconds: f64) -> String {
    let total = if seconds.is_finite() {
        seconds.max(0.0) as u64
    } else {
        0
    };
    if total < 60 {
        return format!("{total}s");
    }
    for (size, big, unit, small) in [
        (YEAR, 'a', DAY, 'd'),
        (DAY, 'd', 3600, 'h'),
        (3600, 'h', 60, 'm'),
    ] {
        if total >= size {
            let (first, rest) = (total / size, total % size);
            let second = rest / unit;
            return if second > 0 {
                format!("{first}{big}{second}{small}")
            } else {
                format!("{first}{big}")
            };
        }
    }
    format!("{}m", total / 60)
}

/// Inverse of `format_age`: "1h5m" in seconds; an age that is not one, such as
/// "unknown", sorts last.
pub fn age_seconds(age: &str) -> f64 {
    let mut total = 0u64;
    let mut seen = false;
    let mut digits = String::new();
    let mut last_rank = 0;
    for c in age.trim().chars() {
        if c.is_ascii_digit() {
            digits.push(c);
            continue;
        }
        let (rank, size) = match c {
            'a' => (1, YEAR),
            'd' => (2, DAY),
            'h' => (3, 3600),
            'm' => (4, 60),
            's' => (5, 1),
            _ => return f64::INFINITY,
        };
        // the units come once each, from the biggest to the smallest
        if digits.is_empty() || rank <= last_rank {
            return f64::INFINITY;
        }
        let Ok(number) = digits.parse::<u64>() else {
            return f64::INFINITY;
        };
        total += number * size;
        (seen, last_rank) = (true, rank);
        digits.clear();
    }
    if !digits.is_empty() || !seen {
        f64::INFINITY
    } else {
        total as f64
    }
}

fn split_quantity(value: &str) -> Option<(f64, &str)> {
    let text = value.trim();
    let mut index = text.len();
    while index > 0 {
        let c = text.as_bytes()[index - 1] as char;
        if c.is_ascii_alphabetic() && c != 'e' && c != 'E' {
            index -= 1;
        } else {
            break;
        }
    }
    text[..index]
        .parse::<f64>()
        .ok()
        .map(|n| (n, &text[index..]))
}

/// A Kubernetes CPU quantity ("250m", "2") in cores.
pub fn parse_cpu(value: Option<&str>) -> f64 {
    let Some((number, unit)) = value.filter(|v| !v.is_empty()).and_then(split_quantity) else {
        return 0.0;
    };
    number
        * match unit {
            "n" => 1e-9,
            "u" => 1e-6,
            "m" => 1e-3,
            _ => 1.0,
        }
}

/// A Kubernetes memory quantity ("512Mi", "2G") in bytes.
pub fn parse_memory(value: Option<&str>) -> f64 {
    let Some((number, unit)) = value.filter(|v| !v.is_empty()).and_then(split_quantity) else {
        return 0.0;
    };
    match unit {
        "Ki" => number * 1024f64,
        "Mi" => number * 1024f64.powi(2),
        "Gi" => number * 1024f64.powi(3),
        "Ti" => number * 1024f64.powi(4),
        "Pi" => number * 1024f64.powi(5),
        "k" | "K" => number * 1e3,
        "M" => number * 1e6,
        "G" => number * 1e9,
        "T" => number * 1e12,
        "P" => number * 1e15,
        "m" => number / 1000.0,
        _ => number,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ages_use_the_two_biggest_units() {
        for (seconds, text) in [
            (0.0, "0s"),
            (45.0, "45s"),
            (22.0 * 60.0, "22m"),
            (4.0 * 3600.0 + 4.0 * 60.0, "4h4m"),
            (5.0 * 3600.0, "5h"),
            (3.0 * 86400.0 + 4.0 * 3600.0, "3d4h"),
            (365.0 * 86400.0 + 45.0 * 86400.0, "1a45d"),
            (-5.0, "0s"),
        ] {
            assert_eq!(format_age(seconds), text);
        }
    }

    #[test]
    fn an_age_reads_back_and_unknown_sorts_last() {
        for seconds in [
            45.0,
            22.0 * 60.0,
            4.0 * 3600.0 + 240.0,
            3.0 * 86400.0 + 14400.0,
            410.0 * 86400.0,
        ] {
            assert_eq!(age_seconds(&format_age(seconds)), seconds);
        }
        for text in ["unknown", "", "5", "5x", "1m1h", "h", "1h1h"] {
            assert_eq!(age_seconds(text), f64::INFINITY, "{text}");
        }
    }

    #[test]
    fn cpu_is_in_cores() {
        assert_eq!(parse_cpu(Some("250m")), 0.25);
        assert_eq!(parse_cpu(Some("2")), 2.0);
        assert_eq!(parse_cpu(Some("1500000n")), 0.0015);
        assert_eq!(parse_cpu(None), 0.0);
        assert_eq!(parse_cpu(Some("")), 0.0);
        assert_eq!(parse_cpu(Some("lots")), 0.0);
    }

    #[test]
    fn memory_is_in_bytes() {
        assert_eq!(parse_memory(Some("512Mi")), 512.0 * 1048576.0);
        assert_eq!(parse_memory(Some("2G")), 2e9);
        assert_eq!(parse_memory(Some("1Ki")), 1024.0);
        assert_eq!(parse_memory(Some("1000m")), 1.0);
        assert_eq!(parse_memory(Some("128974848")), 128974848.0);
        assert_eq!(parse_memory(Some("1e3")), 1000.0);
    }
}
