//! 強震即時警報的生命週期。
//!
//! 行為對齊 TREM-Lite 的 `features/data/data.ts`（`processEEWData`）：
//!
//! - 只收 CWA（`author == "cwa"`）的預警；
//! - 同一場地震的 `serial` 必須遞增才算更新；
//! - 發震後 240 秒過期；
//! - 取消（`status == 3`）後再過 60 秒結束；
//! - 本機已結束的預警又收到更新的 `serial` 時重新顯示。
//!
//! 這個模組不碰 UI：它把快照變成 [`Signal`]，音效、通知與地圖各自解讀。

use crate::estimate::{expected_intensity, ExpectedIntensity};
use crate::geo::RegionTown;
use crate::ml::MlModel;
use std::collections::HashMap;
use trem_core::model::Eew;

/// 只顯示這個單位的預警。
pub const EEW_AUTHOR: &str = "cwa";
/// 發震後多久過期（毫秒）。
pub const EXPIRY_MS: u64 = 240_000;
/// 取消後多久結束（毫秒）。
pub const CANCEL_EXPIRY_MS: u64 = 60_000;
/// 已結束的預警 serial 記憶多久（毫秒）。
const MEMORY_MS: u64 = 600_000;

/// 預警的狀態。
///
/// 現行資料用 `0 = 發布、1 = 警報、3 = 取消` ——
/// 與 Tauri 舊版 API 的 `2 = 取消` 不同。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Warn,
    Alert,
    Cancel,
}

impl Status {
    pub fn from_code(code: u8) -> Self {
        match code {
            1 => Self::Alert,
            3 => Self::Cancel,
            _ => Self::Warn,
        }
    }
}

/// 一場生效中的預警。
#[derive(Debug, Clone)]
pub struct ActiveEew {
    pub id: String,
    pub serial: u32,
    pub status: Status,
    pub is_final: bool,
    /// 震央緯度。
    pub lat: f64,
    /// 震央經度。
    pub lon: f64,
    /// 深度（公里）。
    pub depth: f64,
    /// 規模。
    pub mag: f64,
    /// 預估最大震度。
    pub max: u8,
    /// 位置描述。
    pub loc: String,
    /// 發震時間（毫秒）。
    pub origin_ms: u64,
    /// 收到取消的時間（毫秒）。
    pub cancelled_at: Option<u64>,
    /// 本地算的各鄉鎮預估震度。
    pub expected: ExpectedIntensity,
    /// CWA 公布的預警區域（鄉鎮代碼 → 級數），覆蓋在本地預估之上。
    pub area: HashMap<u32, u8>,
}

impl ActiveEew {
    fn new(
        eew: &Eew,
        status: Status,
        now: u64,
        towns: &[RegionTown],
        ml: Option<&MlModel>,
    ) -> Self {
        Self {
            id: eew.id.clone(),
            serial: eew.serial,
            status,
            is_final: is_final(eew),
            lat: eew.eq.lat,
            lon: eew.eq.lon,
            depth: eew.eq.depth,
            mag: eew.eq.mag,
            max: eew.eq.max,
            loc: eew.eq.loc.clone(),
            origin_ms: eew.eq.time,
            cancelled_at: (status == Status::Cancel).then_some(now),
            expected: compute_expected(eew, towns, ml),
            area: parse_area(&eew.eq.area),
        }
    }

    fn update(
        &mut self,
        eew: &Eew,
        status: Status,
        now: u64,
        towns: &[RegionTown],
        ml: Option<&MlModel>,
    ) {
        self.serial = eew.serial;
        self.status = status;
        self.is_final = is_final(eew);
        self.lat = eew.eq.lat;
        self.lon = eew.eq.lon;
        self.depth = eew.eq.depth;
        self.mag = eew.eq.mag;
        self.max = eew.eq.max;
        self.loc = eew.eq.loc.clone();
        self.origin_ms = eew.eq.time;
        if status == Status::Cancel {
            self.cancelled_at = Some(now);
        }
        self.expected = compute_expected(eew, towns, ml);
        self.area = parse_area(&eew.eq.area);
    }

    /// 某個鄉鎮的預估震度 —— CWA 公布的區域優先，其次才是本地計算。
    pub fn level_of(&self, code: u32) -> u8 {
        self.area
            .get(&code)
            .copied()
            .or_else(|| self.expected.by_code.get(&code).copied())
            .unwrap_or(0)
    }
}

/// 優先用 ML 預估；模型失敗時退回舊版衰減式，不讓警報因為 ML 而出不來。
fn compute_expected(eew: &Eew, towns: &[RegionTown], ml: Option<&MlModel>) -> ExpectedIntensity {
    if let Some(ml) = ml {
        match ml.expected_intensity(eew.eq.lat, eew.eq.lon, eew.eq.mag, eew.eq.depth, towns) {
            Ok(expected) => return expected,
            Err(error) => log::warn!("ML 預估失敗，改用舊版衰減式：{error}"),
        }
    }
    expected_intensity(eew.eq.lat, eew.eq.lon, eew.eq.mag, eew.eq.depth, towns)
}

fn is_final(eew: &Eew) -> bool {
    eew.is_final.is_some_and(|value| value != 0)
}

/// `{"4": [970], "2": [100]}` → `{970: 4, 100: 2}`。
fn parse_area(area: &HashMap<String, Vec<u32>>) -> HashMap<u32, u8> {
    let mut map = HashMap::new();
    for (level, codes) in area {
        let Ok(level) = level.parse::<u8>() else {
            continue;
        };
        for code in codes {
            map.insert(*code, level.min(9));
        }
    }
    map
}

/// 預警生命週期發出的訊號。
///
/// 音效對齊 Tauri 舊版：新預警播 `cwa.wav`、更新播 `update.wav`、
/// 取消播 `cancel.wav`，所以更新只需要知道新的狀態。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Signal {
    /// 第一次看到這場預警。
    Release { id: String, status: Status },
    /// 同一場的新報數（含轉為警報或取消）；`escalated` 表示這次從注意報升成警報。
    Update {
        id: String,
        status: Status,
        escalated: bool,
    },
    /// 這場預警結束了（過期、取消後超時）。
    End,
}

/// 已結束的預警記住的 serial。
#[derive(Debug)]
struct Seen {
    serial: u32,
    at: u64,
    status: Status,
}

/// 所有生效中的預警。
#[derive(Debug, Default)]
pub struct EewBoard {
    active: Vec<ActiveEew>,
    seen: HashMap<String, Seen>,
}

impl EewBoard {
    /// 生效中的預警（依第一次收到的順序）。
    pub fn active(&self) -> &[ActiveEew] {
        &self.active
    }

    /// 目前輪播顯示的是 `active` 裡第幾場 —— 多場時每 2 秒輪播（`now` 是毫秒）。
    pub fn current_index(&self, now: u64) -> Option<usize> {
        if self.active.is_empty() {
            return None;
        }
        Some((now / 2_000) as usize % self.active.len())
    }

    /// 目前要顯示的預警 —— 多場時每 2 秒輪播（`now` 是毫秒）。
    pub fn current(&self, now: u64) -> Option<&ActiveEew> {
        self.current_index(now)
            .and_then(|index| self.active.get(index))
    }

    /// 把一份警報快照套進來，回傳該處理的訊號（僅供測試用）。
    #[cfg(test)]
    pub fn apply(&mut self, snapshot: &[Eew], now: u64, towns: &[RegionTown]) -> Vec<Signal> {
        self.apply_with_ml(snapshot, now, towns, None)
    }

    /// 同 [`Self::apply`]，但用 ML 模型預估各鄉鎮震度。
    pub fn apply_with_ml(
        &mut self,
        snapshot: &[Eew],
        now: u64,
        towns: &[RegionTown],
        ml: Option<&MlModel>,
    ) -> Vec<Signal> {
        let mut signals = self.expire(now);

        for eew in snapshot {
            if eew.author != EEW_AUTHOR || eew.eq.time == 0 {
                continue;
            }
            // 本機時鐘說這則已經超過 240 秒 —— 時鐘不準時整批都會被丟掉，
            // 跟 TREM-Lite 一樣先略過。
            if now.saturating_sub(eew.eq.time) > EXPIRY_MS {
                continue;
            }

            let status = Status::from_code(eew.status);
            let last_serial = self.seen.get(&eew.id).map(|seen| seen.serial);

            match last_serial {
                None => {
                    self.seen.insert(
                        eew.id.clone(),
                        Seen {
                            serial: eew.serial,
                            at: now,
                            status,
                        },
                    );
                    self.active
                        .push(ActiveEew::new(eew, status, now, towns, ml));
                    signals.push(Signal::Release {
                        id: eew.id.clone(),
                        status,
                    });
                }
                Some(serial) if serial < eew.serial => {
                    let previous = self
                        .active
                        .iter()
                        .find(|active| active.id == eew.id)
                        .map(|active| active.status)
                        .or_else(|| self.seen.get(&eew.id).map(|seen| seen.status));
                    let escalated = previous
                        .is_some_and(|prev| prev != Status::Alert && status == Status::Alert);
                    if let Some(seen) = self.seen.get_mut(&eew.id) {
                        seen.serial = eew.serial;
                        seen.at = now;
                        seen.status = status;
                    }
                    match self.active.iter_mut().find(|active| active.id == eew.id) {
                        Some(active) => active.update(eew, status, now, towns, ml),
                        None => self
                            .active
                            .push(ActiveEew::new(eew, status, now, towns, ml)),
                    }
                    signals.push(Signal::Update {
                        id: eew.id.clone(),
                        status,
                        escalated,
                    });
                }
                Some(_) => {}
            }
        }

        self.prune(now);
        signals
    }

    /// 把過期的預警移除，回傳 [`Signal::End`]。
    pub fn expire(&mut self, now: u64) -> Vec<Signal> {
        let mut ended = Vec::new();
        let mut keep = Vec::with_capacity(self.active.len());
        for eew in self.active.drain(..) {
            let expired = now.saturating_sub(eew.origin_ms) > EXPIRY_MS;
            let cancelled = eew.status == Status::Cancel
                && eew
                    .cancelled_at
                    .is_some_and(|at| now.saturating_sub(at) > CANCEL_EXPIRY_MS);
            if expired || cancelled {
                ended.push(Signal::End);
            } else {
                keep.push(eew);
            }
        }
        self.active = keep;
        ended
    }

    /// 清掉太久以前的 serial 記憶。
    fn prune(&mut self, now: u64) {
        self.seen
            .retain(|_, seen| now.saturating_sub(seen.at) <= MEMORY_MS);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use trem_core::model::EewEq;

    const ORIGIN: u64 = 1_700_000_000_000;

    fn eew(id: &str, serial: u32, status: u8) -> Eew {
        Eew {
            id: id.to_string(),
            author: "cwa".to_string(),
            serial,
            status,
            is_final: Some(0),
            time: Some(ORIGIN + 1_000),
            eq: EewEq {
                lat: 23.9,
                lon: 121.6,
                depth: 10.0,
                mag: 5.2,
                max: 4,
                loc: "花蓮縣近海".to_string(),
                time: ORIGIN,
                area: HashMap::from([("4".to_string(), vec![970])]),
            },
        }
    }

    fn release(id: &str, status: Status) -> Signal {
        Signal::Release {
            id: id.to_string(),
            status,
        }
    }

    fn update(id: &str, status: Status, escalated: bool) -> Signal {
        Signal::Update {
            id: id.to_string(),
            status,
            escalated,
        }
    }

    #[test]
    fn ignores_other_authors() {
        let mut board = EewBoard::default();
        let mut other = eew("a", 1, 0);
        other.author = "trem".to_string();
        let signals = board.apply(&[other], ORIGIN + 5_000, &[]);
        assert!(signals.is_empty(), "只收 CWA 的預警");
        assert!(board.active().is_empty());
    }

    #[test]
    fn releases_then_updates_on_newer_serial() {
        let mut board = EewBoard::default();
        let now = ORIGIN + 5_000;

        let signals = board.apply(&[eew("a", 1, 0)], now, &[]);
        assert_eq!(signals, vec![release("a", Status::Warn)]);
        assert_eq!(board.active().len(), 1);
        assert_eq!(board.active()[0].serial, 1);

        // 同一個 serial 再送一次不算更新。
        let signals = board.apply(&[eew("a", 1, 0)], now + 1_000, &[]);
        assert!(signals.is_empty());

        // serial 2 → Update。
        let signals = board.apply(&[eew("a", 2, 0)], now + 2_000, &[]);
        assert_eq!(signals, vec![update("a", Status::Warn, false)]);
        assert_eq!(board.active()[0].serial, 2);
    }

    #[test]
    fn warns_then_alerts_then_cancels() {
        let mut board = EewBoard::default();
        let now = ORIGIN + 5_000;

        board.apply(&[eew("a", 1, 0)], now, &[]);

        // 0 → 1：Update（狀態轉為警報）。
        let signals = board.apply(&[eew("a", 2, 1)], now + 1_000, &[]);
        assert_eq!(signals, vec![update("a", Status::Alert, true)]);

        // 1 → 3：Update（狀態轉為取消）。
        let signals = board.apply(&[eew("a", 3, 3)], now + 2_000, &[]);
        assert_eq!(signals, vec![update("a", Status::Cancel, false)]);
        assert_eq!(board.active()[0].status, Status::Cancel);
        assert_eq!(board.active()[0].cancelled_at, Some(now + 2_000));
    }

    #[test]
    fn first_sighting_as_alert_is_released_as_alert() {
        let mut board = EewBoard::default();
        let signals = board.apply(&[eew("a", 1, 1)], ORIGIN + 5_000, &[]);
        assert_eq!(
            signals,
            vec![release("a", Status::Alert)],
            "第一次看到就是警報，直接以警報狀態 Release"
        );
    }

    #[test]
    fn expires_240_seconds_after_the_origin() {
        let mut board = EewBoard::default();
        let now = ORIGIN + 5_000;
        board.apply(&[eew("a", 1, 0)], now, &[]);

        // 剛好 240 秒還沒過期。
        assert!(board.expire(ORIGIN + EXPIRY_MS).is_empty());
        assert_eq!(board.active().len(), 1);

        // 240 秒 + 1 毫秒 → End。
        let signals = board.expire(ORIGIN + EXPIRY_MS + 1);
        assert_eq!(signals, vec![Signal::End]);
        assert!(board.active().is_empty());
    }

    #[test]
    fn cancelled_eew_ends_after_sixty_seconds() {
        let mut board = EewBoard::default();
        let now = ORIGIN + 5_000;
        board.apply(&[eew("a", 1, 0)], now, &[]);
        board.apply(&[eew("a", 2, 3)], now + 1_000, &[]);

        // 取消後 60 秒。
        assert!(board.expire(now + 1_000 + CANCEL_EXPIRY_MS).is_empty());
        let signals = board.expire(now + 1_000 + CANCEL_EXPIRY_MS + 1);
        assert_eq!(signals, vec![Signal::End]);
        assert!(board.active().is_empty());
    }

    #[test]
    fn ignores_snapshot_entries_older_than_the_expiry() {
        let mut board = EewBoard::default();
        let signals = board.apply(&[eew("a", 1, 0)], ORIGIN + EXPIRY_MS + 1, &[]);
        assert!(signals.is_empty(), "發震超過 240 秒的預警要略過");
        assert!(board.active().is_empty());
    }

    #[test]
    fn revived_eew_after_local_end() {
        let mut board = EewBoard::default();
        let now = ORIGIN + 5_000;
        board.apply(&[eew("a", 1, 0)], now, &[]);
        // 本機先過期（例如時鐘跳動），之後又收到更新的 serial。
        board.expire(ORIGIN + EXPIRY_MS + 1);
        assert!(board.active().is_empty());

        let signals = board.apply(&[eew("a", 2, 1)], ORIGIN + 100_000, &[]);
        assert!(signals.contains(&update("a", Status::Alert, true)));
        assert_eq!(board.active().len(), 1);
        assert_eq!(board.active()[0].serial, 2);
    }

    #[test]
    fn rotates_the_displayed_eew_every_two_seconds() {
        let mut board = EewBoard::default();
        let now = ORIGIN + 5_000;
        board.apply(&[eew("a", 1, 0), eew("b", 1, 0)], now, &[]);
        assert_eq!(board.active().len(), 2);
        let first = board.current(0).map(|eew| eew.id.clone());
        let second = board.current(2_000).map(|eew| eew.id.clone());
        assert_ne!(first, second, "兩場預警要輪播");
        assert_eq!(board.current(4_000).map(|eew| eew.id.clone()), first);
    }

    #[test]
    fn precomputes_expected_intensity_for_every_town() {
        let regions = crate::geo::load_regions().expect("region.json 應該能載入");
        let towns = crate::geo::region_towns(&regions);
        let mut board = EewBoard::default();
        board.apply(&[eew("a", 1, 0)], ORIGIN + 5_000, &towns);
        let active = &board.active()[0];
        assert_eq!(active.expected.by_code.len(), 367);
        assert_eq!(active.expected.by_code.values().copied().max(), Some(4));
        // CWA 公布的區域覆蓋本地預估：970（花蓮市）是 4 級。
        assert_eq!(active.level_of(970), 4);
        // 沒公布的地方用本地預估：100（中正區）是 2 級。
        assert_eq!(active.level_of(100), 2);
        assert_eq!(active.area.get(&970), Some(&4));
        assert!(!active.area.contains_key(&100));
    }

    #[test]
    fn uses_ml_expected_intensity_when_available() {
        let regions = crate::geo::load_regions().expect("region.json 應該能載入");
        let towns = crate::geo::region_towns(&regions);
        let ml = MlModel::new(towns.len()).expect("ML 模型應該能載入");
        let mut board = EewBoard::default();
        board.apply_with_ml(&[eew("a", 1, 0)], ORIGIN + 5_000, &towns, Some(&ml));
        let active = &board.active()[0];

        assert_eq!(active.expected.by_code.len(), 367);
        // 同一場地震，ML 給中正區 1 級、萬榮鄉 3 級、長濱鄉 2 級，
        // 與舊版衰減式的 2 / 3 / 3 不同，足以證明真的用了模型。
        assert_eq!(active.level_of(100), 1);
        assert_eq!(active.level_of(979), 3);
        assert_eq!(active.level_of(962), 2);
        // CWA 公布的區域仍然優先。
        assert_eq!(active.level_of(970), 4);
    }
}
