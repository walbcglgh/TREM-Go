//! RTS 測站音效閾值 —— 對齊 TREM-Lite `features/rts/rts.ts` 的 `DataRts`。
//!
//! 觸發中的測站（`alert`）達到門檻就播音效：
//!
//! - PGA > 8 gal → `PGA1`；PGA > 200 gal → `PGA2`
//! - 震度 > 0 級 → `SHINDO0`；> 1 級 → `SHINDO1`；> 3 級 → `SHINDO2`
//!
//! 等級只會往上；要連續 30 幀（PGA）或 15 幀（震度）低於目前等級才會降回去。
//! 沒有任何觸發測站時整組狀態歸零。

use crate::audio::Clip;
use std::collections::HashMap;
use trem_core::intensity::level_from_float;
use trem_core::model::RtsStationRaw;

/// 一個 RTS frame 觸發的音效。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RtsSignal {
    Pga1,
    Pga2,
    Shindo0,
    Shindo1,
    Shindo2,
}

impl RtsSignal {
    /// 對應的播放音效。
    pub fn clip(self) -> Clip {
        match self {
            Self::Pga1 => Clip::Pga1,
            Self::Pga2 => Clip::Pga2,
            Self::Shindo0 => Clip::Shindo0,
            Self::Shindo1 => Clip::Shindo1,
            Self::Shindo2 => Clip::Shindo2,
        }
    }
}

/// RTS 音效狀態機。
#[derive(Debug, Clone)]
pub struct RtsAudio {
    /// 上一次整幀最大 PGA。
    pga: f32,
    /// 上一次最大震度級數。
    shindo: i32,
    /// 目前 PGA 音效等級：0 無、1 `PGA1`、2 `PGA2`。
    pga_status: u8,
    /// 目前震度音效等級：0 無、1 `SHINDO0`、2 `SHINDO1`、3 `SHINDO2`。
    shindo_status: u8,
    pga_1: u32,
    pga_2: u32,
    shindo_1: u32,
    shindo_2: u32,
}

impl Default for RtsAudio {
    fn default() -> Self {
        Self {
            pga: -1.0,
            shindo: -1,
            pga_status: 0,
            shindo_status: 0,
            pga_1: 0,
            pga_2: 0,
            shindo_1: 0,
            shindo_2: 0,
        }
    }
}

impl RtsAudio {
    /// 套用一個 RTS frame，回傳這一幀要播的音效。
    pub fn apply(
        &mut self,
        stations: &HashMap<String, RtsStationRaw>,
        alert: bool,
    ) -> Vec<RtsSignal> {
        // 沒有任何觸發測站 —— TREM-Lite 會把整組音效狀態重設。
        if !alert {
            *self = Self::default();
            return Vec::new();
        }

        // rts.ts 的 `pga` 是整幀最大 PGA（含未觸發測站）。
        let pga = stations
            .values()
            .map(|station| station.pga)
            .fold(0.0f32, f32::max);
        // 觸發測站中的最大 PGA 與最大震度級數。
        let mut rts_max_pga = -1.0f32;
        let mut rts_max_shindo = -1i32;
        for station in stations.values().filter(|station| station.is_alert()) {
            rts_max_pga = rts_max_pga.max(station.pga);
            rts_max_shindo = rts_max_shindo.max(i32::from(level_from_float(station.i)));
        }

        let mut signals = Vec::new();

        if pga > self.pga {
            if pga > 200.0 && self.pga_status != 2 {
                signals.push(RtsSignal::Pga2);
                self.pga_status = 2;
            } else if pga > 8.0 && self.pga_status == 0 {
                signals.push(RtsSignal::Pga1);
                self.pga_status = 1;
            }
            self.pga = pga;
            if pga > 8.0 {
                self.pga_1 = 0;
            }
            if pga > 200.0 {
                self.pga_2 = 0;
            }
        }

        if rts_max_shindo > self.shindo {
            if rts_max_shindo > 3 && self.shindo_status != 3 {
                signals.push(RtsSignal::Shindo2);
                self.shindo_status = 3;
            } else if rts_max_shindo > 1 && self.shindo_status < 2 {
                signals.push(RtsSignal::Shindo1);
                self.shindo_status = 2;
            } else if self.shindo_status == 0 {
                signals.push(RtsSignal::Shindo0);
                self.shindo_status = 1;
            }
            if rts_max_shindo > 3 {
                self.shindo_2 = 0;
            }
            if rts_max_shindo > 1 {
                self.shindo_1 = 0;
            }
            self.shindo = rts_max_shindo;
        }

        // 下降：連續 30 幀（PGA）或 15 幀（震度）低於目前等級才降級。
        if self.pga != 0.0 && rts_max_pga < self.pga {
            if self.pga_status == 2 {
                if rts_max_pga < 200.0 {
                    self.pga_2 += 1;
                    if self.pga_2 >= 30 {
                        self.pga_2 = 0;
                        self.pga_status = 1;
                    }
                } else {
                    self.pga_2 = 0;
                }
            } else if self.pga_status == 1 {
                if rts_max_pga < 8.0 {
                    self.pga_1 += 1;
                    if self.pga_1 >= 30 {
                        self.pga_1 = 0;
                        self.pga_status = 0;
                    }
                } else {
                    self.pga_1 = 0;
                }
            }
            self.pga = rts_max_pga;
        }

        if self.shindo != 0 && rts_max_shindo < self.shindo {
            if self.shindo_status == 3 {
                if rts_max_shindo < 4 {
                    self.shindo_2 += 1;
                    if self.shindo_2 >= 15 {
                        self.shindo_2 = 0;
                        self.shindo_status = 2;
                    }
                } else {
                    self.shindo_2 = 0;
                }
            } else if self.shindo_status == 2 {
                if rts_max_shindo < 2 {
                    self.shindo_1 += 1;
                    if self.shindo_1 >= 15 {
                        self.shindo_1 = 0;
                        self.shindo_status = 1;
                    }
                } else {
                    self.shindo_1 = 0;
                }
            }
            self.shindo = rts_max_shindo;
        }

        signals
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn station(i: f32, pga: f32, alert: bool) -> RtsStationRaw {
        RtsStationRaw {
            i,
            pga,
            alert: if alert {
                Value::from(1)
            } else {
                Value::from(0)
            },
        }
    }

    fn frame(list: &[(&str, f32, f32, bool)]) -> HashMap<String, RtsStationRaw> {
        list.iter()
            .map(|(id, i, pga, alert)| ((*id).to_string(), station(*i, *pga, *alert)))
            .collect()
    }

    #[test]
    fn pga_thresholds_and_escalation() {
        let mut audio = RtsAudio::default();
        // PGA 10 → PGA1；震度 2 級 → SHINDO1。
        let signals = audio.apply(&frame(&[("a", 2.0, 10.0, true)]), true);
        assert_eq!(signals, vec![RtsSignal::Pga1, RtsSignal::Shindo1]);
        // 再升高到 250 → PGA2；震度 4 級 → SHINDO2。
        let signals = audio.apply(&frame(&[("a", 4.0, 250.0, true)]), true);
        assert_eq!(signals, vec![RtsSignal::Pga2, RtsSignal::Shindo2]);
    }

    #[test]
    fn shindo_thresholds() {
        let mut audio = RtsAudio::default();
        assert_eq!(
            audio.apply(&frame(&[("a", 1.0, 1.0, true)]), true),
            vec![RtsSignal::Shindo0]
        );
        assert_eq!(
            audio.apply(&frame(&[("a", 2.0, 1.0, true)]), true),
            vec![RtsSignal::Shindo1]
        );
        assert_eq!(
            audio.apply(&frame(&[("a", 4.0, 1.0, true)]), true),
            vec![RtsSignal::Shindo2]
        );
        // 同一等級不會重播。
        assert!(audio
            .apply(&frame(&[("a", 4.2, 1.0, true)]), true)
            .is_empty());
    }

    #[test]
    fn non_alert_station_shindo_does_not_trigger() {
        let mut audio = RtsAudio::default();
        // 幀裡有觸發測站（低震度），另一顆未觸發測站的高震度不參與震度音效。
        let signals = audio.apply(
            &frame(&[("a", 0.0, 0.0, true), ("b", 6.0, 0.0, false)]),
            true,
        );
        assert_eq!(signals, vec![RtsSignal::Shindo0]);
    }

    #[test]
    fn resets_without_any_alert_station() {
        let mut audio = RtsAudio::default();
        audio.apply(&frame(&[("a", 4.0, 250.0, true)]), true);
        assert!(audio
            .apply(&frame(&[("a", 0.0, 0.0, false)]), false)
            .is_empty());
        // 重設後同一個等級會再播一次。
        let signals = audio.apply(&frame(&[("a", 2.0, 10.0, true)]), true);
        assert_eq!(signals, vec![RtsSignal::Pga1, RtsSignal::Shindo1]);
    }

    #[test]
    fn pga_downgrade_needs_thirty_decreasing_frames() {
        let mut audio = RtsAudio::default();
        audio.apply(&frame(&[("a", 2.0, 250.0, true)]), true);
        assert_eq!(audio.pga_status, 2);
        // 每幀遞減 1 gal：前 29 幀還在 PGA2。
        for step in 0..29 {
            let pga = 199.0 - step as f32;
            assert!(audio
                .apply(&frame(&[("a", 2.0, pga, true)]), true)
                .is_empty());
            assert_eq!(audio.pga_status, 2, "第 {} 幀不該降級", step + 1);
        }
        let pga = 199.0 - 29.0;
        audio.apply(&frame(&[("a", 2.0, pga, true)]), true);
        assert_eq!(audio.pga_status, 1);
    }

    #[test]
    fn shindo_does_not_retrigger_after_drop() {
        let mut audio = RtsAudio::default();
        audio.apply(&frame(&[("a", 5.0, 1.0, true)]), true);
        assert_eq!(audio.shindo_status, 3);
        // 震度掉回 2 級（降級不播），再升回 5 強也不會重播 SHINDO2。
        assert!(audio
            .apply(&frame(&[("a", 2.0, 1.0, true)]), true)
            .is_empty());
        assert!(audio
            .apply(&frame(&[("a", 5.0, 1.0, true)]), true)
            .is_empty());
    }
}
