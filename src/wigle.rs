use crate::gps::Fix;
use crate::scan::{RawAp, channel};
use crate::timefmt::utc_stamp;

#[derive(Debug, Clone, Default)]
pub struct DeviceInfo {
    pub model: String,
    pub release: String,
    pub device: String,
    pub display: String,
    pub board: String,
    pub brand: String,
}

fn clean(s: &str) -> String {
    s.chars().map(|c| if c == ',' || c.is_control() { ' ' } else { c }).collect()
}

/// The two WiGLE header lines, each ending in a newline.
pub fn header(info: &DeviceInfo) -> String {
    format!(
        "WigleWifi-1.6,appRelease={},model={},release={},device={},display={},board={},\
         brand={},star=Sol,body=3,subBody=0\n\
         MAC,SSID,AuthMode,FirstSeen,Channel,Frequency,RSSI,CurrentLatitude,CurrentLongitude,\
         AltitudeMeters,AccuracyMeters,RCOIs,MfgrId,Type\n",
        env!("CARGO_PKG_VERSION"),
        clean(&info.model),
        clean(&info.release),
        clean(&info.device),
        clean(&info.display),
        clean(&info.board),
        clean(&info.brand),
    )
}

/// Quote a CSV field if it contains a comma, quote or line break.
pub fn escape(field: &str) -> String {
    if field.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
}

/// One WiGLE record, ending in a newline.
pub fn row(ap: &RawAp, unix: i64, fix: &Fix) -> String {
    format!(
        "{},{},{},{},{},{},{},{:.6},{:.6},{:.1},{:.1},,,WIFI\n",
        escape(&ap.bssid),
        escape(&ap.ssid),
        escape(&ap.capabilities),
        utc_stamp(unix),
        channel(ap.frequency_mhz),
        ap.frequency_mhz,
        ap.rssi,
        fix.lat,
        fix.lon,
        fix.alt,
        fix.accuracy,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gps::Fix;
    use crate::scan::RawAp;
    fn ap(ssid: &str) -> RawAp {
        RawAp {
            bssid: "aa:bb:cc:dd:ee:ff".into(),
            ssid: ssid.into(),
            rssi: -48,
            frequency_mhz: 2437,
            timestamp_us: 1,
            capabilities: "[WPA2-PSK-CCMP][ESS]".into(),
        }
    }
    const FIX: Fix = Fix { lat: 48.20831, lon: 16.3725, alt: 170.0, accuracy: 4.0, age_ms: 0 };
    #[test]
    fn header_lines() {
        let h = header(&DeviceInfo {
            model: "Pixel 7, Pro".into(),
            release: "16".into(),
            device: "panther".into(),
            display: "".into(),
            board: "".into(),
            brand: "google".into(),
        });
        let mut l = h.lines();
        assert_eq!(
            l.next().unwrap(),
            format!(
                "WigleWifi-1.6,appRelease={},model=Pixel 7  Pro,release=16,device=panther,\
                 display=,board=,brand=google,star=Sol,body=3,subBody=0",
                env!("CARGO_PKG_VERSION")
            )
        );
        assert_eq!(
            l.next().unwrap(),
            "MAC,SSID,AuthMode,FirstSeen,Channel,Frequency,RSSI,CurrentLatitude,\
             CurrentLongitude,AltitudeMeters,AccuracyMeters,RCOIs,MfgrId,Type"
        );
        assert!(h.ends_with('\n') && l.next().is_none());
    }
    #[test]
    fn plain_row() {
        assert_eq!(
            row(&ap("Home"), 1_700_000_000, &FIX),
            "aa:bb:cc:dd:ee:ff,Home,[WPA2-PSK-CCMP][ESS],2023-11-14 22:13:20,6,2437,-48,\
             48.208310,16.372500,170.0,4.0,,,WIFI\n"
        );
    }
    #[test]
    fn escape_hostile_fields() {
        assert_eq!(escape("plain"), "plain");
        assert_eq!(escape("a,b"), "\"a,b\"");
        assert_eq!(escape("say \"hi\""), "\"say \"\"hi\"\"\"");
        assert_eq!(escape("two\nlines"), "\"two\nlines\"");
        let r = row(&ap("x,\"y\"\n\x1b[2J"), 0, &FIX);
        assert!(r.starts_with("aa:bb:cc:dd:ee:ff,\"x,\"\"y\"\"\n\x1b[2J\",[WPA2"));
        assert!(r.ends_with(",,,WIFI\n"));
    }
}
