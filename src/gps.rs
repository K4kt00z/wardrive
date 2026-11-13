use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fix {
    pub lat: f64,
    pub lon: f64,
    pub alt: f64,
    pub accuracy: f64,
    pub age_ms: u64, // how old the fix was when read (`elapsedMs`)
}

/// A last-known fix older than this is no fix: nothing has heard from GPS lately.
pub const MAX_AGE_MS: u64 = 10_000;

/// Parse `termux-location` output; empty output or a stale fix means no fix yet.
pub fn parse_fix(out: &str) -> Result<Option<Fix>, String> {
    if out.trim().is_empty() {
        return Ok(None);
    }
    let v: Value = serde_json::from_str(out).map_err(|e| format!("unparsable output: {e}"))?;
    // Termux:API reports a missing permission under "error", not "API_ERROR".
    if let Some(msg) = v.get("API_ERROR").or_else(|| v.get("error")) {
        return Err(msg.as_str().map_or_else(|| msg.to_string(), str::to_string));
    }
    let num = |k: &str| v.get(k).and_then(Value::as_f64);
    let age_ms = v.get("elapsedMs").and_then(Value::as_u64).unwrap_or(0);
    match (num("latitude"), num("longitude")) {
        (Some(_), Some(_)) if age_ms > MAX_AGE_MS => Ok(None),
        (Some(lat), Some(lon)) => Ok(Some(Fix {
            lat,
            lon,
            alt: num("altitude").unwrap_or(0.0),
            accuracy: num("accuracy").unwrap_or(0.0),
            age_ms,
        })),
        _ => Err("unparsable output: missing latitude/longitude".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixes() {
        let f = parse_fix(r#"{"latitude":48.20831,"longitude":16.3725,"altitude":170.0,"accuracy":4.0,
        "bearing":0.0,"speed":0.0,"elapsedMs":12,"provider":"gps"}"#).unwrap().unwrap();
        assert_eq!(f, Fix { lat: 48.20831, lon: 16.3725, alt: 170.0, accuracy: 4.0, age_ms: 12 });
        assert_eq!(parse_fix(""), Ok(None));
        assert_eq!(parse_fix(" \n"), Ok(None));
        assert_eq!(parse_fix(r#"{"API_ERROR":"Failed to get location"}"#), Err("Failed to get location".into()));
        assert_eq!(parse_fix(r#"{"error":"Please grant permission"}"#), Err("Please grant permission".into()));
        let old = r#"{"latitude":1.0,"longitude":2.0,"elapsedMs":42311389}"#;
        assert_eq!(parse_fix(old), Ok(None));
        let fresh = r#"{"latitude":1.0,"longitude":2.0,"elapsedMs":2374}"#;
        assert_eq!(parse_fix(fresh).unwrap().unwrap().age_ms, 2374);
        assert!(parse_fix("{}").is_err());
        assert!(parse_fix("garbage").is_err());
    }
}
