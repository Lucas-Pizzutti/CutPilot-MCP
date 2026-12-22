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
    fn roundtrip_tc() {
        assert_eq!(seconds_to_tc(0.0), "00:00:00.000");
        assert_eq!(seconds_to_tc(65.25), "00:01:05.250");
        assert_eq!(seconds_to_tc(3661.007), "01:01:01.007");
        assert!((parse_time_str("00:01:05.250", 30.0) - 65.25).abs() < 1e-6);
        assert!((parse_time_str("01:05,5", 30.0) - 65.5).abs() < 1e-6);
        assert!((parse_time_str("90f", 30.0) - 3.0).abs() < 1e-6);
        assert_eq!(seconds_to_frames(2.5, 30.0), 75);
    }
}
