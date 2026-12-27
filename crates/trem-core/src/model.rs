//! API payload 的資料型別。
//!
//! 欄位名稱與 ExpTech API 的實際回應一致（2026-12 實測）。

use serde::Deserialize;
use std::collections::{BTreeMap, HashMap};

/// `trem.rts.v1` 的原始 frame。
///
/// 舊版 v2 feed 由伺服器算好的 `box` 與 `int` 已移除，改由客戶端從
/// 觸發中的測站推算。
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RtsFrame {
    /// 發送節點，如 `core-tnn1`。
    #[serde(default)]
    pub source: Option<String>,
    /// 伺服器時間（毫秒）。
    #[serde(default)]
    pub ts: u64,
    /// 各測站的即時讀數，鍵為 7 碼十六進位裝置 ID。
    #[serde(default)]
    pub stations: HashMap<String, RtsStationRaw>,
    /// 伺服器追蹤中的地震 `[lat, lon, depth_km, origin_unix_s]`，
    /// 每場在發震後 240 秒內。
    #[serde(default)]
    pub eq: Vec<[f64; 4]>,
}

/// 一個測站的即時讀數。
#[derive(Debug, Clone, Deserialize)]
pub struct RtsStationRaw {
    /// 連續震度值，以 [`crate::intensity::level_from_float`] 轉級數。
    pub i: f32,
    /// 尖峰 PGA (gal)；測站首次測量前會省略。
    #[serde(default)]
    pub pga: f32,
    /// 觸發旗標。伺服器寫 `1`，其他客戶端對 `"1"` 與 `true` 也寬容。
    #[serde(default)]
    pub alert: serde_json::Value,
}

impl RtsStationRaw {
    /// 測站是否處於觸發狀態 —— 伺服器只對參與追蹤中地震的測站設定。
    pub fn is_alert(&self) -> bool {
        match &self.alert {
            serde_json::Value::Number(n) => n.as_i64() == Some(1),
            serde_json::Value::String(s) => s == "1",
            serde_json::Value::Bool(b) => *b,
            _ => false,
        }
    }
}

/// `eq.eew.v1` 的一筆強震即時警報。
///
/// 此 topic 送的是**完整快照** —— 每次收到的陣列取代前一份清單。
#[derive(Debug, Clone, Deserialize)]
pub struct Eew {
    pub id: String,
    /// 發布單位。TREM-Go 只顯示 CWA 的（`cwa`）。
    pub author: String,
    /// 報數。
    pub serial: u32,
    /// 0 = 發布、1 = 警報、3 = 取消。
    pub status: u8,
    /// 最終報標記。
    #[serde(default, rename = "final")]
    pub is_final: Option<u8>,
    pub eq: EewEq,
    /// 發布時間（毫秒）。
    #[serde(default)]
    pub time: Option<u64>,
}

/// 預警的震源參數。
#[derive(Debug, Clone, Deserialize)]
pub struct EewEq {
    pub lat: f64,
    pub lon: f64,
    /// 深度（公里）。
    pub depth: f64,
    /// 規模。
    pub mag: f64,
    /// 最大震度。
    #[serde(default)]
    pub max: u8,
    /// 位置描述。
    #[serde(default)]
    pub loc: String,
    /// 發震時間（毫秒）。
    #[serde(default)]
    pub time: u64,
    /// 各級震度的鄉鎮代碼：`{ "2": [970], "1": [972, 973] }`。
    #[serde(default)]
    pub area: HashMap<String, Vec<u32>>,
}

/// 報告清單的一筆（`GET /api/v2/eq/report`）。
#[derive(Debug, Clone, Deserialize)]
pub struct ReportListItem {
    pub id: String,
    pub lat: f64,
    pub lon: f64,
    pub depth: f64,
    pub loc: String,
    pub mag: f64,
    /// 發震時間（毫秒）。
    pub time: u64,
    /// CWA 最大震度。
    #[serde(default)]
    pub int: Option<u8>,
    /// TREM 最大震度。
    #[serde(default)]
    pub trem: Option<u8>,
    /// 內容指紋，用來偵測新報告。
    #[serde(default)]
    pub md5: Option<String>,
}

/// `eq.report.v1` 的一則訊息。`data` 是一筆報告，欄位未逐一驗證。
#[derive(Debug, Clone, Deserialize)]
pub struct ReportMessage {
    #[serde(default)]
    pub reason: i32,
    pub data: serde_json::Value,
}

/// 一筆完整的地震報告（`GET /api/v2/eq/report/{id}`）。
#[derive(Debug, Clone, Deserialize)]
pub struct Report {
    pub id: String,
    pub lat: f64,
    pub lon: f64,
    pub depth: f64,
    pub loc: String,
    pub mag: f64,
    /// 發震時間（毫秒）。
    pub time: u64,
    /// TREM 最大震度。
    #[serde(default)]
    pub trem: Option<u8>,
    /// 各縣市的最大震度與鄉鎮明細。
    #[serde(default)]
    pub list: BTreeMap<String, CityIntensity>,
}

/// 一個縣市的最大震度。
#[derive(Debug, Clone, Deserialize)]
pub struct CityIntensity {
    pub int: u8,
    #[serde(default)]
    pub town: BTreeMap<String, TownIntensity>,
}

/// 一個鄉鎮的震度與位置。
#[derive(Debug, Clone, Deserialize)]
pub struct TownIntensity {
    pub lat: f64,
    pub lon: f64,
    pub int: u8,
}

/// `static.core.exptech.dev/resource/station` 的一列。
///
/// 此端點的 `Content-Type` 標為 JSON，內容其實是 CSV。
#[derive(Debug, Clone, Deserialize)]
pub struct StationRecord {
    /// 位置代碼；部分測站沒有。
    #[serde(default)]
    pub loc_code: Option<u32>,
    /// 7 碼十六進位裝置 ID。
    pub id: String,
    pub lat: f64,
    pub lon: f64,
    #[serde(default)]
    pub floor: i32,
    /// 鄉鎮代碼。
    pub code: u32,
    #[serde(default)]
    pub net: u32,
    #[serde(default)]
    pub time: String,
    /// 1 = 運作中。
    #[serde(default)]
    pub work: u8,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rts_frame() {
        let raw = r#"{"source":"core-tnn1","ts":1790487323000,
            "stations":{"117825C":{"i":-0.3,"pga":0.47,"alert":1},
                        "125313C":{"i":2.4,"alert":0}},
            "eq":[[23.9,121.6,10.0,1790487300]]}"#;
        let frame: RtsFrame = serde_json::from_str(raw).unwrap();
        assert_eq!(frame.source.as_deref(), Some("core-tnn1"));
        assert_eq!(frame.ts, 1_790_487_323_000);
        assert_eq!(frame.stations.len(), 2);

        let alerting = &frame.stations["117825C"];
        assert_eq!(alerting.i, -0.3);
        assert_eq!(alerting.pga, 0.47);
        assert!(alerting.is_alert());

        let quiet = &frame.stations["125313C"];
        assert_eq!(quiet.pga, 0.0, "省略的 pga 補 0");
        assert!(!quiet.is_alert());

        assert_eq!(frame.eq.len(), 1);
        assert_eq!(frame.eq[0][3], 1_790_487_300.0);
    }

    #[test]
    fn alert_accepts_string_and_bool() {
        let station = |alert: &str| -> RtsStationRaw {
            serde_json::from_str(&format!(r#"{{"i":1.0,"alert":{alert}}}"#)).unwrap()
        };
        assert!(station("1").is_alert());
        assert!(station(r#""1""#).is_alert());
        assert!(station("true").is_alert());
        assert!(!station("0").is_alert());
        assert!(!station("null").is_alert());
    }

    #[test]
    fn parses_eew() {
        let raw = r#"{"id":"1790487300","author":"cwa","serial":3,"status":1,"final":0,
            "time":1790487320000,
            "eq":{"lat":23.9,"lon":121.6,"depth":10.0,"mag":5.2,"max":4,
                  "loc":"花蓮縣萬榮鄉","time":1790487300000,
                  "area":{"4":[962],"2":[970,972]}}}"#;
        let eew: Eew = serde_json::from_str(raw).unwrap();
        assert_eq!(eew.author, "cwa");
        assert_eq!(eew.serial, 3);
        assert_eq!(eew.status, 1);
        assert_eq!(eew.is_final, Some(0));
        assert_eq!(eew.eq.mag, 5.2);
        assert_eq!(eew.eq.area["4"], vec![962]);
        assert_eq!(eew.eq.area["2"], vec![970, 972]);
    }

    #[test]
    fn parses_report_list_item() {
        let raw = r#"{"id":"115000-2026-1220-164421","lat":24.86,"lon":122.02,
            "depth":10.1,"loc":"宜蘭縣政府東北東方  29.9  公里 (位於臺灣東部海域)",
            "mag":3.7,"time":1797756261000,"int":2,"trem":0,
            "md5":"D06BDF9301AB2734F4E62B7110A3A401"}"#;
        let item: ReportListItem = serde_json::from_str(raw).unwrap();
        assert_eq!(item.mag, 3.7);
        assert_eq!(item.int, Some(2));
        assert_eq!(item.trem, Some(0));
        assert!(item.md5.is_some());
    }

    #[test]
    fn parses_station_record() {
        let raw = r#"{"loc_code":1,"id":"125313C","lat":23.3188,"lon":121.4564,
            "floor":2,"code":962,"net":3,"time":"2026-02-16","work":1}"#;
        let record: StationRecord = serde_json::from_str(raw).unwrap();
        assert_eq!(record.id, "125313C");
        assert_eq!(record.code, 962);
        assert_eq!(record.work, 1);
        assert_eq!(record.loc_code, Some(1));
    }

    #[test]
    fn station_loc_code_may_be_empty() {
        // 實際清單約一成測站的 loc_code 是空的。
        let raw = r#"{"id":"1A3383C","lat":24.7109,"lon":121.6988,
            "floor":2,"code":264,"net":4,"time":"2026-03-18","work":0}"#;
        let record: StationRecord = serde_json::from_str(raw).unwrap();
        assert_eq!(record.loc_code, None);
        assert_eq!(record.id, "1A3383C");
    }

    #[test]
    fn parses_stream_report_without_top_level_int() {
        // eq.report.v1 的 data 是清單列加上鄉鎮明細，沒有頂層 int／md5／trem。
        let raw = r#"{"id":"115000-2026-1227-215610","lat":23.72,"lon":121.4,
            "depth":14.6,"loc":"花蓮縣政府西南方 37.3 公里","mag":3.5,
            "time":1798379770000,
            "list":{"花蓮縣":{"int":3,"town":{"西林":{"lat":23.81,"lon":121.44,"int":3}}}}}"#;
        let report: Report = serde_json::from_str(raw).unwrap();
        assert_eq!(report.id, "115000-2026-1227-215610");
        assert_eq!(report.trem, None);
        assert_eq!(report.list["花蓮縣"].int, 3);
        assert_eq!(report.list["花蓮縣"].town["西林"].int, 3);
    }

    #[test]
    fn parses_full_report() {
        let raw = r#"{"depth":10.1,"id":"115000-2026-1220-164421","lat":24.86,
            "list":{"宜蘭縣":{"int":1,"town":{"頭城":{"lat":24.85,"lon":121.83,"int":1}}},
                    "新北市":{"int":2,"town":{"三貂角":{"lat":25.01,"lon":122.0,"int":2}}}},
            "loc":"宜蘭縣政府東北東方  29.9  公里 (位於臺灣東部海域)",
            "lon":122.02,"mag":3.7,"time":1797756261000,"trem":0}"#;
        let report: Report = serde_json::from_str(raw).unwrap();
        assert_eq!(report.id, "115000-2026-1220-164421");
        assert_eq!(report.mag, 3.7);
        assert_eq!(report.trem, Some(0));
        assert_eq!(report.list.len(), 2);
        assert_eq!(report.list["宜蘭縣"].int, 1);
        let sandiaojiao = &report.list["新北市"].town["三貂角"];
        assert_eq!(sandiaojiao.int, 2);
        assert_eq!(sandiaojiao.lon, 122.0);
    }
}
