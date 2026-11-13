use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub struct RawAp {
    pub bssid: String,
    pub ssid: String,
    pub rssi: i32,
    pub frequency_mhz: u32,
    pub timestamp_us: u64,
    pub capabilities: String,
}

/// Parse `termux-wifi-scaninfo` output.
pub fn parse_scan(json: &str) -> Result<Vec<RawAp>, String> {
    if json.trim().is_empty() {
        return Err("empty output".into());
    }
    let v: Value = serde_json::from_str(json).map_err(|e| format!("unparsable output: {e}"))?;
    // Termux:API reports a missing permission under "error", not "API_ERROR".
    if let Some(msg) = v.get("API_ERROR").or_else(|| v.get("error")) {
        return Err(msg.as_str().map_or_else(|| msg.to_string(), str::to_string));
    }
    let Some(arr) = v.as_array() else {
        return Err("unparsable output: expected a JSON array".into());
    };
    let text = |e: &Value, k: &str| e.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    Ok(arr
        .iter()
        .filter_map(|e| {
            let bssid = e.get("bssid")?.as_str()?.to_string();
            let timestamp_us = e.get("timestamp")?.as_u64()?;
            Some(RawAp {
                bssid,
                ssid: text(e, "ssid"),
                rssi: e.get("rssi").and_then(Value::as_i64).map_or(-100, |r| r as i32),
                frequency_mhz: e.get("frequency_mhz").and_then(Value::as_u64).map_or(0, |f| f as u32),
                timestamp_us,
                capabilities: text(e, "capabilities"),
            })
        })
        .collect())
}

/// Wi-Fi channel number for a frequency; 0 = unknown.
pub fn channel(f: u32) -> u32 {
    match f {
        2412..=2472 => (f - 2407) / 5,
        2484 => 14,
        5000..=5895 => (f - 5000) / 5,
        5955..=7115 => (f - 5950) / 5,
        _ => 0,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Security {
    Open,
    Wep,
    Wpa,
    Wpa2,
    Wpa3,
    Eap,
}

impl Security {
    pub fn label(self) -> &'static str {
        match self {
            Security::Open => "OPEN",
            Security::Wep => "WEP",
            Security::Wpa => "WPA",
            Security::Wpa2 => "WPA2",
            Security::Wpa3 => "WPA3",
            Security::Eap => "EAP",
        }
    }

    pub fn is_open(self) -> bool {
        self == Security::Open
    }
}

pub fn security(caps: &str) -> Security {
    let has = |s: &str| caps.contains(s);
    if has("EAP") {
        Security::Eap
    } else if has("SAE") {
        Security::Wpa3
    } else if has("OWE") {
        Security::Open
    } else if has("WPA2") || has("RSN") {
        Security::Wpa2
    } else if has("WPA") {
        Security::Wpa
    } else if has("WEP") {
        Security::Wep
    } else {
        Security::Open
    }
}

/// SSID safe to print to a terminal.
pub fn display_ssid(ssid: &str) -> String {
    if ssid.is_empty() {
        return "<hidden>".into();
    }
    ssid.chars().map(|c| if c.is_control() { '?' } else { c }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    const SAMPLE: &str = r#"[{"bssid":"aa:bb:cc:dd:ee:ff","frequency_mhz":2437,"rssi":-48,"ssid":"Home",
 "timestamp":123456789,"channel_bandwidth_mhz":"20","capabilities":"[WPA2-PSK-CCMP][ESS]"},
 {"frequency_mhz":5180,"rssi":-70,"ssid":"nobssid","timestamp":1},
 {"bssid":"11:22:33:44:55:66","timestamp":5}]"#;
    #[test]
    fn parses_sample() {
        let v = parse_scan(SAMPLE).unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!(
            v[0],
            RawAp {
                bssid: "aa:bb:cc:dd:ee:ff".into(),
                ssid: "Home".into(),
                rssi: -48,
                frequency_mhz: 2437,
                timestamp_us: 123456789,
                capabilities: "[WPA2-PSK-CCMP][ESS]".into()
            }
        );
        assert_eq!((v[1].ssid.as_str(), v[1].rssi, v[1].frequency_mhz), ("", -100, 0));
    }
    #[test]
    fn scan_errors() {
        assert_eq!(
            parse_scan(r#"{"API_ERROR":"Location needs to be enabled on the device"}"#),
            Err("Location needs to be enabled on the device".into())
        );
        assert_eq!(parse_scan(r#"{"error":"Please grant permission"}"#), Err("Please grant permission".into()));
        assert_eq!(parse_scan("  \n"), Err("empty output".into()));
        assert!(parse_scan("not json").unwrap_err().starts_with("unparsable output"));
        assert_eq!(parse_scan("[]"), Ok(vec![]));
    }
    #[test]
    fn channels() {
        for (f, c) in [(2412, 1), (2437, 6), (2472, 13), (2484, 14), (5180, 36), (5825, 165), (5955, 1), (6115, 33), (900, 0), (0, 0)] {
            assert_eq!(channel(f), c, "{f}");
        }
    }
    #[test]
    fn securities() {
        for (caps, s) in [
            ("[WPA2-PSK-CCMP][RSN-PSK-CCMP][ESS][WPS]", Security::Wpa2),
            ("[RSN-SAE-CCMP][ESS]", Security::Wpa3),
            ("[RSN-PSK+SAE-CCMP][ESS]", Security::Wpa3),
            ("[WPA-PSK-TKIP][ESS]", Security::Wpa),
            ("[WPA2-EAP-CCMP][ESS]", Security::Eap),
            ("[WEP][ESS]", Security::Wep),
            ("[RSN-OWE-CCMP][ESS]", Security::Open),
            ("[ESS]", Security::Open),
            ("", Security::Open),
        ] {
            assert_eq!(security(caps), s, "{caps}");
        }
        assert!(Security::Open.is_open() && !Security::Wpa2.is_open());
        assert_eq!(Security::Wpa3.label(), "WPA3");
    }
    #[test]
    fn display_ssid_hides_control_chars() {
        assert_eq!(display_ssid(""), "<hidden>");
        assert_eq!(display_ssid("a\x1b[2Jb\nc"), "a?[2Jb?c");
        assert_eq!(display_ssid("Café 📶"), "Café 📶");
    }
}
