use serde_json::Value;

/// Format seconds (>= 0) as MLT timecode `HH:MM:SS.mmm` using `.` decimal separator.
pub fn seconds_to_tc(seconds: f64) -> String {
    let clamped = if seconds.is_finite() && seconds > 0.0 { seconds } else { 0.0 };
    let total_ms = (clamped * 1000.0).round() as u64;
    let ms = total_ms % 1000;
    let total_s = total_ms / 1000;
    let s = total_s % 60;
    let total_m = total_s / 60;
    let m = total_m % 60;
    let h = total_m / 60;
    format!("{h:02}:{m:02}:{s:02}.{ms:03}")
}

/// Format seconds as `HH:MM:SS.mmm` (or seconds float) to frames at `fps`.
pub fn seconds_to_frames(seconds: f64, fps: f64) -> u64 {
    let clamped = if seconds.is_finite() && seconds > 0.0 { seconds } else { 0.0 };
    let f = if fps.is_finite() && fps > 0.0 { fps } else { 30.0 };
    (clamped * f).round() as u64
}

/// Convert integer frame count to seconds at `fps`.
pub fn frames_to_seconds(frames: u64, fps: f64) -> f64 {
    let f = if fps.is_finite() && fps > 0.0 { fps } else { 30.0 };
    frames as f64 / f
}

/// True when `raw` is a non-empty MLT integer frame string (e.g. `"0"`, `"299"`).
pub fn is_int_frame_str(raw: &str) -> bool {
    let s = raw.trim();
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// Parse an MLT XML `in`/`out`/`length` attribute directly into integer frames without float drift
/// when the attribute is already stored as integer frames.
pub fn parse_xml_frame(raw: &str, fps: f64) -> u64 {
    let s = raw.trim();
    if is_int_frame_str(s) {
        if let Ok(frames) = s.parse::<u64>() {
            return frames;
        }
    }
    seconds_to_frames(parse_time_str(s, fps), fps)
}

/// Parse an MLT XML `out` attribute into an **exclusive** end frame count (`out_inclusive + 1` when
/// stored as integer frames, or `round(seconds * fps)` when stored as timecode).
#[allow(dead_code)]
pub fn parse_xml_out_exclusive_frames(raw: &str, fps: f64) -> u64 {
    let s = raw.trim();
    if is_int_frame_str(s) {
        if let Ok(frames) = s.parse::<u64>() {
            return frames.saturating_add(1);
        }
    }
    seconds_to_frames(parse_time_str(s, fps), fps)
}

/// Parse an MLT XML `out` attribute into an **exclusive** end timestamp in seconds.
pub fn parse_xml_out_exclusive_s(raw: &str, fps: f64) -> f64 {
    let s = raw.trim();
    if is_int_frame_str(s) {
        if let Ok(frames) = s.parse::<u64>() {
            return frames_to_seconds(frames.saturating_add(1), fps);
        }
    }
    parse_time_str(s, fps)
}

/// Convert a linear amplitude gain (`0.0` = silence, `1.0` = 0 dB unity, `0.5` = -6.02 dB, `2.0` = +6.02 dB)
/// into decibels (`dB`) as expected by MLT's `volume` filter `level` property.
pub fn linear_to_db(gain: f64) -> f64 {
    if !gain.is_finite() || gain <= 0.000316227766 {
        -70.0
    } else {
        (20.0 * gain.log10()).clamp(-70.0, 24.0)
    }
}

/// Convert an exclusive end time (in seconds) into an inclusive MLT `out` frame (`>= in_frame`).
pub fn exclusive_end_to_inclusive_out(in_frame: u64, end_s: f64, fps: f64) -> u64 {
    seconds_to_frames(end_s, fps).saturating_sub(1).max(in_frame)
}

/// Parse a JSON timecode value (`number`, `"120f"`, `"MM:SS.mmm"`, `"HH:MM:SS.mmm"`, `"HH:MM:SS,mmm"`, or `"12.5"`) into seconds.
pub fn parse_time_value(value: Option<&Value>, fps: f64) -> f64 {
    let Some(v) = value else { return 0.0; };
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0).max(0.0),
        Value::String(s) => parse_time_str(s, fps),
        _ => 0.0,
    }
}

pub fn parse_time_str(raw: &str, fps: f64) -> f64 {
    let s = raw.trim();
    if s.is_empty() {
        return 0.0;
    }
    if let Some(frames_str) = s.strip_suffix('f').or_else(|| s.strip_suffix('F')) {
        if let Ok(frames) = frames_str.trim().parse::<f64>() {
            let safe_fps = if fps.is_finite() && fps > 0.0 { fps } else { 30.0 };
            return (frames / safe_fps).max(0.0);
        }
    }
    let normalized = s.replace(',', ".");
    if normalized.contains(':') {
        let parts: Vec<f64> = normalized
            .split(':')
            .filter_map(|p| p.trim().parse::<f64>().ok())
            .collect();
        return match parts.len() {
            3 => (parts[0] * 3600.0 + parts[1] * 60.0 + parts[2]).max(0.0),
            2 => (parts[0] * 60.0 + parts[1]).max(0.0),
            _ => 0.0,
        };
    }
    normalized.parse::<f64>().unwrap_or(0.0).max(0.0)
}

/// Parse SRT timestamp (`HH:MM:SS,mmm`) into seconds.
pub fn parse_srt_tc(raw: &str) -> Option<f64> {
    let norm = raw.trim().replace(',', ".");
    let parts: Vec<&str> = norm.split(':').collect();
    if parts.len() != 3 {
        return None;
    }
    let h: f64 = parts[0].trim().parse().ok()?;
    let m: f64 = parts[1].trim().parse().ok()?;
    let s: f64 = parts[2].trim().parse().ok()?;
    Some((h * 3600.0 + m * 60.0 + s).max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fractional_rate_roundtrip_preserves_frame_numbers() {
        for fps in [24000.0 / 1001.0, 30000.0 / 1001.0, 60000.0 / 1001.0] {
            for frame in [0, 1, 29, 30, 1800, 107892, 1234567] {
                let tc = seconds_to_tc(frames_to_seconds(frame, fps));
                assert_eq!(parse_xml_frame(&tc, fps), frame);
                assert_eq!(parse_xml_out_exclusive_frames(&tc, fps), frame);
            }
        }
    }

    #[test]
    fn inclusive_out_saturates_and_never_precedes_start() {
        assert_eq!(parse_xml_out_exclusive_frames(" 0 ", 25.0), 1);
        assert_eq!(parse_xml_out_exclusive_frames(&u64::MAX.to_string(), 25.0), u64::MAX);
        assert_eq!(exclusive_end_to_inclusive_out(90, 0.1, 25.0), 90);
        assert_eq!(parse_xml_frame("9007199254740993", 25.0), 9_007_199_254_740_993);
    }

    #[test]
    fn invalid_rates_and_nonfinite_seconds_use_defaults() {
        for invalid in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(seconds_to_tc(invalid), "00:00:00.000");
            assert_eq!(seconds_to_frames(2.0, invalid), 60);
            assert_eq!(frames_to_seconds(60, invalid), 2.0);
            assert_eq!(parse_time_str(" 60F ", invalid), 2.0);
        }
    }

    #[test]
    fn json_seconds_and_srt_boundaries() {
        assert_eq!(parse_time_value(None, 25.0), 0.0);
        assert_eq!(parse_time_value(Some(&Value::from(-5)), 25.0), 0.0);
        assert_eq!(parse_time_value(Some(&Value::from("50f")), 25.0), 2.0);
        assert_eq!(parse_time_value(Some(&Value::from("50")), 25.0), 50.0);
        assert_eq!(seconds_to_tc(3599.9999), "01:00:00.000");
        assert_eq!(parse_srt_tc(" 01:02:03,125 "), Some(3723.125));
        assert_eq!(parse_srt_tc("01:02"), None);
        assert_eq!(parse_srt_tc("00:x:01"), None);
    }

    #[test]
    fn roundtrip_tc() {
        assert_eq!(seconds_to_tc(0.0), "00:00:00.000");
        assert_eq!(seconds_to_tc(65.25), "00:01:05.250");
        assert_eq!(seconds_to_tc(3661.007), "01:01:01.007");
        assert!((parse_time_str("00:01:05.250", 30.0) - 65.25).abs() < 1e-6);
        assert!((parse_time_str("01:05,5", 30.0) - 65.5).abs() < 1e-6);
        assert!((parse_time_str("90f", 30.0) - 3.0).abs() < 1e-6);
        assert_eq!(seconds_to_frames(2.5, 30.0), 75);
    }

    #[test]
    fn inclusive_and_exclusive_frame_helpers() {
        assert!(is_int_frame_str("0"));
        assert!(is_int_frame_str("299"));
        assert!(!is_int_frame_str("00:00:10.000"));
        assert_eq!(parse_xml_frame("299", 30.0), 299);
        assert_eq!(parse_xml_out_exclusive_frames("299", 30.0), 300);
        assert!((parse_xml_out_exclusive_s("299", 30.0) - 10.0).abs() < 1e-6);
        assert_eq!(exclusive_end_to_inclusive_out(0, 10.0, 30.0), 299);
        assert_eq!(exclusive_end_to_inclusive_out(60, 10.0, 30.0), 299);
        assert!((frames_to_seconds(300, 30.0) - 10.0).abs() < 1e-6);
    }

    #[test]
    fn linear_to_db_matches_mlt_volume_scale() {
        assert!((linear_to_db(1.0) - 0.0).abs() < 1e-6);
        assert!((linear_to_db(0.5) - (-6.0205999)).abs() < 1e-3);
        assert!((linear_to_db(0.25) - (-12.0411998)).abs() < 1e-3);
        assert!((linear_to_db(2.0) - 6.0205999).abs() < 1e-3);
        assert_eq!(linear_to_db(0.0), -70.0);
        assert_eq!(linear_to_db(-1.0), -70.0);
    }
}
