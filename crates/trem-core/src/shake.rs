//! 震度速報（`trem.intensity.v1`）的 TREM XML 解析。
//!
//! ```xml
//! <Head><EventID>20260726203641</EventID><InfoType>發表</InfoType>
//!   <Serial>1</Serial>…</Head>
//! <Body>…<Area level="2"><Town code="100"/>…</Area>…</Body>
//! ```
//!
//! `EventID` 是 +08:00 的 `YYYYMMDDHHMMSS`，與 v3 JSON 的 epoch 秒是同一個瞬間。

use quick_xml::events::BytesStart;
use quick_xml::events::Event as XmlEvent;
use quick_xml::Reader;
use std::collections::HashMap;

/// XML 的級數代碼（JMA 風格），索引即 0–9 級。
const LEVEL_CODES: [&str; 10] = ["0", "1", "2", "3", "4", "5-", "5+", "6-", "6+", "7"];

/// 一則震度速報。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShakeReport {
    /// 速報週期的 id：開啟它的事件的 epoch 毫秒。
    pub id: u64,
    /// 報數；新的 serial 代表更新。
    pub serial: u32,
    /// `issued` / `updated` / `final` / `cancel`。
    pub status: String,
    /// `area` 中最高的級數。
    pub max: u8,
    /// 各級震度的鄉鎮代碼；只含 1 級以上。
    pub area: HashMap<u8, Vec<u32>>,
}

/// 解析失敗。
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("XML 解析失敗：{0}")]
    Xml(#[from] quick_xml::Error),
    #[error("XML 屬性無效：{0}")]
    Attribute(#[from] quick_xml::events::attributes::AttrError),
    #[error("缺少 {0}")]
    Missing(&'static str),
    #[error("EventID 格式錯誤：{0}")]
    BadEventId(String),
}

/// 解析一則震度速報。
pub fn parse(xml: &str) -> Result<ShakeReport, Error> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut stack: Vec<Vec<u8>> = Vec::new();
    let mut stamp: Option<String> = None;
    let mut serial: Option<u32> = None;
    let mut info_type = String::new();
    let mut area: HashMap<u8, Vec<u32>> = HashMap::new();
    let mut level: Option<u8> = None;

    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf)? {
            XmlEvent::Start(e) => {
                let name = e.name().as_ref().to_vec();
                if name.as_slice() == b"Area" {
                    // 只收 1 級以上；0 級沒有意義。
                    level = attr(&e, "level")?
                        .and_then(|code| level_code(&code))
                        .filter(|&level| level >= 1);
                } else if name.as_slice() == b"Town" {
                    // 伺服器用 Go 的 encoding/xml 產生 `<Town code="975"></Town>`（非自閉合），
                    // 所以 Start 與 Empty 都要收。
                    push_town(&mut area, level, &e)?;
                }
                stack.push(name);
            }
            XmlEvent::Empty(e) => {
                if e.name().as_ref() == b"Town" {
                    push_town(&mut area, level, &e)?;
                }
            }
            XmlEvent::Text(e) => {
                let in_head = stack.iter().any(|n| n.as_slice() == b"Head");
                // RelatedEewEvents 裡也有 EventID，不能蓋掉 Head 的。
                let in_related = stack.iter().any(|n| n.as_slice() == b"RelatedEewEvents");
                if in_head && !in_related {
                    let text = e.unescape()?.to_string();
                    if let Some(name) = stack.last() {
                        match name.as_slice() {
                            b"EventID" => stamp = Some(text),
                            b"Serial" => serial = text.parse().ok(),
                            b"InfoType" => info_type = text,
                            _ => {}
                        }
                    }
                }
            }
            XmlEvent::End(e) => {
                if e.name().as_ref() == b"Area" {
                    level = None;
                }
                stack.pop();
            }
            XmlEvent::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    let stamp = stamp.ok_or(Error::Missing("EventID"))?;
    let serial = serial.ok_or(Error::Missing("Serial"))?;
    let id = event_id_to_millis(&stamp).ok_or(Error::BadEventId(stamp))?;

    Ok(ShakeReport {
        id,
        serial,
        status: status_of(&info_type).to_string(),
        max: area.keys().copied().max().unwrap_or(0),
        area,
    })
}

/// 解析 v3 重播 archive 的震度速報（JSON 陣列）。
///
/// archive 的 `id` 是 epoch 秒，與 live XML 的 `EventID` 是同一個瞬間；
/// 這裡換算成毫秒，讓兩邊的 [`ShakeReport`] 可以直接比較。
pub fn parse_archive(json: &str) -> Vec<ShakeReport> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    parse_value(&value)
}

/// 解析 JSON 值中的震度速報陣列。
///
/// 檔案重播的影格存的是 TREM-Lite 內部格式，`id` 已經換算成毫秒；
/// archive 則是 epoch 秒。以 `1e12` 為界，兩種都收。
pub fn parse_value(value: &serde_json::Value) -> Vec<ShakeReport> {
    #[derive(serde::Deserialize)]
    struct Item {
        #[serde(default)]
        id: f64,
        #[serde(default)]
        serial: u32,
        #[serde(default)]
        status: String,
        #[serde(default)]
        area: HashMap<String, Vec<u32>>,
    }

    let Some(items) = value.as_array() else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|value| {
            let item: Item = serde_json::from_value(value.clone()).ok()?;
            if !item.id.is_finite() || item.id <= 0.0 {
                return None;
            }
            let id = if item.id >= 1_000_000_000_000.0 {
                item.id
            } else {
                item.id * 1_000.0
            };
            let mut area = HashMap::new();
            for (level, codes) in item.area {
                let Ok(level) = level.parse::<u8>() else {
                    continue;
                };
                if (1..=9).contains(&level) {
                    area.insert(level, codes);
                }
            }
            let max = area.keys().copied().max().unwrap_or(0);
            Some(ShakeReport {
                id: id as u64,
                serial: item.serial,
                status: item.status,
                max,
                area,
            })
        })
        .collect()
}

fn push_town(
    area: &mut HashMap<u8, Vec<u32>>,
    level: Option<u8>,
    e: &BytesStart<'_>,
) -> Result<(), Error> {
    if let (Some(level), Some(code)) = (level, attr(e, "code")?.and_then(|c| c.parse().ok())) {
        area.entry(level).or_default().push(code);
    }
    Ok(())
}

fn attr(e: &BytesStart<'_>, key: &str) -> Result<Option<String>, Error> {
    for attribute in e.attributes() {
        let attribute = attribute?;
        if attribute.key.as_ref() == key.as_bytes() {
            return Ok(Some(attribute.unescape_value()?.to_string()));
        }
    }
    Ok(None)
}

fn level_code(code: &str) -> Option<u8> {
    LEVEL_CODES.iter().position(|c| *c == code).map(|i| i as u8)
}

fn status_of(info_type: &str) -> &str {
    match info_type {
        "發表" => "issued",
        "更新" => "updated",
        "最終" => "final",
        "取消" => "cancel",
        other => other,
    }
}

/// `YYYYMMDDHHMMSS`（+08:00）轉 epoch 毫秒。
fn event_id_to_millis(stamp: &str) -> Option<u64> {
    if stamp.len() != 14 || !stamp.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n = |range: std::ops::Range<usize>| stamp[range].parse::<i64>().ok();
    let (year, month, day) = (n(0..4)?, n(4..6)?, n(6..8)?);
    let (hour, minute, second) = (n(8..10)?, n(10..12)?, n(12..14)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let days = days_from_civil(year, month as u32, day as u32);
    let seconds = days * 86_400 + hour * 3_600 + minute * 60 + second - 8 * 3_600;
    u64::try_from(seconds * 1_000).ok()
}

/// 西元日期轉自 1970-01-01 起的天數（Howard Hinnant 的演算法）。
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month_shift = if month > 2 {
        month as i64 - 3
    } else {
        month as i64 + 9
    };
    let day_of_year = (153 * month_shift + 2) / 5 + day as i64 - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<trem>
  <Head>
    <EventID>20260726203641</EventID>
    <InfoType>發表</InfoType>
    <Serial>1</Serial>
    <RelatedEewEvents><EventID>20260726203600</EventID></RelatedEewEvents>
  </Head>
  <Body>
    <Area level="2"><Town code="100"/><Town code="101"/></Area>
    <Area level="1"><Town code="972"/></Area>
    <Area level="0"><Town code="999"/></Area>
  </Body>
</trem>"#;

    #[test]
    fn parses_report() {
        let report = parse(SAMPLE).unwrap();
        assert_eq!(report.id, 1_785_069_401_000);
        assert_eq!(report.serial, 1);
        assert_eq!(report.status, "issued");
        assert_eq!(report.max, 2);
        assert_eq!(report.area[&2], vec![100, 101]);
        assert_eq!(report.area[&1], vec![972]);
        assert!(!report.area.contains_key(&0), "0 級不列入");
    }

    #[test]
    fn parses_non_self_closing_towns() {
        // 實際 SSE 的 XML 由 Go encoding/xml 產生，Town 是 `<Town code="975"></Town>`。
        let xml = r#"<Report><Head><EventID>20261227215616</EventID><InfoType>最終</InfoType>
            <Serial>2</Serial></Head><Body><Area level="1"><Town code="975"></Town></Area>
            <Area level="0"><Town code="100"></Town></Area></Body></Report>"#;
        let report = parse(xml).unwrap();
        assert_eq!(report.max, 1);
        assert_eq!(report.area[&1], vec![975]);
        assert!(!report.area.contains_key(&0));
    }

    #[test]
    fn related_eew_event_id_does_not_override_head() {
        // RelatedEewEvents 內的 EventID 較早，Head 的必須保留。
        assert_eq!(parse(SAMPLE).unwrap().id, 1_785_069_401_000);
    }

    #[test]
    fn maps_info_type_to_status() {
        assert_eq!(status_of("發表"), "issued");
        assert_eq!(status_of("更新"), "updated");
        assert_eq!(status_of("最終"), "final");
        assert_eq!(status_of("取消"), "cancel");
        assert_eq!(status_of("未知"), "未知");
    }

    #[test]
    fn maps_level_codes() {
        assert_eq!(level_code("0"), Some(0));
        assert_eq!(level_code("5-"), Some(5));
        assert_eq!(level_code("5+"), Some(6));
        assert_eq!(level_code("6-"), Some(7));
        assert_eq!(level_code("6+"), Some(8));
        assert_eq!(level_code("7"), Some(9));
        assert_eq!(level_code("8"), None);
    }

    #[test]
    fn converts_known_timestamps() {
        assert_eq!(
            event_id_to_millis("20260726203641"),
            Some(1_785_069_401_000)
        );
        assert_eq!(
            event_id_to_millis("20240403001126"),
            Some(1_712_074_286_000)
        );
        // 1970-01-01 00:00:00 +08:00 在 epoch 之前，u64 表達不了。
        assert_eq!(event_id_to_millis("19700101000000"), None);
    }

    #[test]
    fn rejects_malformed_timestamps() {
        assert_eq!(event_id_to_millis("2026072620364"), None);
        assert_eq!(event_id_to_millis("20261326203641"), None);
        assert_eq!(event_id_to_millis("2026072620364a"), None);
    }

    #[test]
    fn missing_fields_are_errors() {
        assert!(matches!(
            parse("<trem></trem>"),
            Err(Error::Missing("EventID"))
        ));
    }

    #[test]
    fn parses_archive_json() {
        let json = r#"[{"source":"core-tnn1","id":1790494393,"serial":2,"status":"final",
            "ts":1790494463840,"eq":[1790494393],
            "area":{"2":[970],"1":[972,973],"0":[999]}}]"#;
        let reports = parse_archive(json);
        assert_eq!(reports.len(), 1);
        let report = &reports[0];
        assert_eq!(report.id, 1_790_494_393_000, "epoch 秒換算成毫秒");
        assert_eq!(report.serial, 2);
        assert_eq!(report.status, "final");
        assert_eq!(report.max, 2);
        assert_eq!(report.area[&2], vec![970]);
        assert_eq!(report.area[&1], vec![972, 973]);
        assert!(!report.area.contains_key(&0), "0 級不列入");

        assert!(parse_archive("[]").is_empty());
        assert!(parse_archive("not json").is_empty());
        assert!(parse_archive(r#"[{"id":0,"serial":1}]"#).is_empty());
    }

    #[test]
    fn accepts_millisecond_ids_from_replay_frames() {
        let json = r#"[{"id":1790494393000,"serial":2,"status":"updated",
            "area":{"3":[100]}}]"#;
        let reports = parse_archive(json);
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].id, 1_790_494_393_000, "已經是毫秒就不重複乘");
        assert_eq!(reports[0].max, 3);
    }
}
