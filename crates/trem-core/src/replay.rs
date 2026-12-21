//! 地震報告重播 —— 對齊 TREM-Lite `replay.ts` 與 `dataHttp.ts` 的 HTTP 重播。
//!
//! 重播不開 SSE，而是依重播時鐘每秒輪詢 archive：
//! - `GET /api/v3/trem/rts/{unix_s}`
//! - `GET /api/v2/eq/eew/{unix_s}`
//! - 每 5 次多抓 `GET /api/v3/trem/intensity/{unix_s}`
//!
//! 最長跑 [`REPLAY_MAX_MS`]（600 秒）就自動結束 —— 最長壽的震度速報
//! 在發震後 600 秒也結束了。

use crate::model::{Eew, RtsFrame};

/// 一場重播最長跑多久（毫秒）。
pub const REPLAY_MAX_MS: u64 = 600_000;

/// 重播從報告時間往前推多久開始（毫秒）—— 舊版 `replayReport` 的 `time - 5000`。
pub const REPLAY_LEAD_MS: u64 = 5_000;

/// 每幾次輪詢抓一次震度速報。
pub const INTENSITY_EVERY: u64 = 5;

/// 報告發震時間（毫秒）→ 重播起點（毫秒）。
pub fn start_time(report_time_ms: u64) -> u64 {
    report_time_ms.saturating_sub(REPLAY_LEAD_MS)
}

/// 重播時鐘：從 `start_ms` 起，依真實經過的時間前進。
///
/// 重播中所有生命週期判斷（預警 240 秒過期、取消後 60 秒結束）都要用這個
/// 時鐘，而不是本機時鐘 —— archive 的時間都在過去，用本機時間會立刻過期。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReplayClock {
    start_ms: u64,
    local_ms: u64,
}

impl ReplayClock {
    /// `local_ms` 是進入重播當下的本機時間（毫秒）。
    pub fn new(start_ms: u64, local_ms: u64) -> Self {
        Self { start_ms, local_ms }
    }

    /// 重播起點（毫秒）。
    pub fn start_ms(&self) -> u64 {
        self.start_ms
    }

    /// 重播時鐘走到哪了（毫秒）。
    pub fn now(&self, local_ms: u64) -> u64 {
        self.start_ms
            .saturating_add(local_ms.saturating_sub(self.local_ms))
    }

    /// 重播已經跑了多久（毫秒）。
    pub fn elapsed(&self, local_ms: u64) -> u64 {
        local_ms.saturating_sub(self.local_ms)
    }

    /// 是否已滿 [`REPLAY_MAX_MS`]。
    pub fn expired(&self, local_ms: u64) -> bool {
        self.elapsed(local_ms) > REPLAY_MAX_MS
    }
}

/// 某一次輪詢要多抓哪些資料（RTS 與 EEW 每次都抓）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PollPlan {
    /// 這次要不要抓震度速報。
    pub intensity: bool,
}

/// 第 `count` 次輪詢（從 1 起算）的抓取計畫。
pub fn poll_plan(count: u64) -> PollPlan {
    PollPlan {
        intensity: count.is_multiple_of(INTENSITY_EVERY),
    }
}

/// 解析 archive 的 RTS 回應。
///
/// `null` 或沒有任何測站都算「這一秒沒有資料」。
pub fn parse_rts(text: &str) -> Result<Option<RtsFrame>, serde_json::Error> {
    let frame: Option<RtsFrame> = serde_json::from_str(text)?;
    Ok(frame.filter(|frame| !frame.stations.is_empty()))
}

/// 解析 archive 的 EEW 回應（JSON 陣列）。
///
/// 逐筆解析：一筆格式不對不該讓整批預警消失。
pub fn parse_eew(text: &str) -> Result<Vec<Eew>, serde_json::Error> {
    let value: serde_json::Value = serde_json::from_str(text)?;
    let Some(items) = value.as_array() else {
        return Ok(Vec::new());
    };
    Ok(items
        .iter()
        .filter_map(|item| serde_json::from_value::<Eew>(item.clone()).ok())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_starts_five_seconds_before_report() {
        assert_eq!(start_time(1_797_756_261_000), 1_797_756_256_000);
        assert_eq!(start_time(3_000), 0, "不會下溢到 0 以下");
    }

    #[test]
    fn clock_follows_real_elapsed_time() {
        let clock = ReplayClock::new(1_797_756_256_000, 10_000);
        assert_eq!(clock.start_ms(), 1_797_756_256_000);
        assert_eq!(clock.now(10_000), 1_797_756_256_000);
        assert_eq!(clock.now(12_500), 1_797_756_258_500);
        assert_eq!(clock.elapsed(12_500), 2_500);
        assert!(
            !clock.expired(10_000 + REPLAY_MAX_MS),
            "剛好 600 秒還沒到期"
        );
        assert!(
            clock.expired(10_000 + REPLAY_MAX_MS + 1),
            "超過 600 秒即到期"
        );
    }

    #[test]
    fn intensity_is_polled_every_fifth_time() {
        let flags: Vec<bool> = (1..=15).map(|n| poll_plan(n).intensity).collect();
        assert_eq!(
            flags,
            vec![
                false, false, false, false, true, false, false, false, false, true, false, false,
                false, false, true
            ]
        );
    }

    #[test]
    fn parses_rts_archive() {
        let raw = r#"{"source":"core-tyo1","ts":1797756260000,
            "stations":{"117825C":{"i":-0.1,"pga":0.52}}}"#;
        let frame = parse_rts(raw).unwrap().unwrap();
        assert_eq!(frame.ts, 1_797_756_260_000);
        assert_eq!(frame.stations.len(), 1);
        assert!(!frame.stations["117825C"].is_alert());

        assert!(parse_rts("null").unwrap().is_none());
        assert!(parse_rts(r#"{"ts":1,"stations":{}}"#).unwrap().is_none());
        assert!(parse_rts("not json").is_err());
    }

    #[test]
    fn parses_eew_archive() {
        let raw = r#"[
            {"id":"1790487300","author":"cwa","serial":2,"status":1,"final":0,
             "time":1790487320000,
             "eq":{"lat":23.9,"lon":121.6,"depth":10.0,"mag":5.2,"max":4,
                   "loc":"花蓮縣萬榮鄉","time":1790487300000,"area":{"4":[962]}}},
            {"id":"壞掉的一筆"}
        ]"#;
        let list = parse_eew(raw).unwrap();
        assert_eq!(list.len(), 1, "壞的一筆略過，好的保留");
        assert_eq!(list[0].serial, 2);

        assert!(parse_eew("[]").unwrap().is_empty());
        assert!(parse_eew("null").unwrap().is_empty());
    }
}
