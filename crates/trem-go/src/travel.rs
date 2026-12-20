//! P 波與 S 波的走時表。
//!
//! 資料是 `assets/data/time.bin` —— TREM-Lite 的 `scripts/encode-data.mjs`
//! 編碼的 varint 格式（與 `time.json` 逐值相同）：
//!
//! ```text
//! version | scale | 深度數
//! 每個深度：深度 | 列數 | P、S、R、D 四欄的差分 varint（除以 scale）
//! ```
//!
//! 表裡每個深度有 236 列，每列是「震央距 R（公里）→ P/S 走時（秒）」。
//! 發震後 `t` 秒的波前半徑，就是在相鄰兩列之間線性內插。

use std::collections::HashMap;

/// 走時表的一列。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Row {
    /// P 波走時（秒）。
    pub p: f64,
    /// S 波走時（秒）。
    pub s: f64,
    /// 震央距（公里）。
    pub r: f64,
    /// 深度（公里）。
    pub d: f64,
}

/// P 波與 S 波前已走的半徑（公里）。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct WaveDistance {
    /// P 波前進到多遠（公里）。
    pub p: f64,
    /// S 波前進到多遠（公里）。
    pub s: f64,
    /// S 波第一列的走時（秒）—— 用來看 S 波是否還沒離開震源。
    pub s_t: f64,
}

/// 內建的走時表。
const TIME_BIN: &[u8] = include_bytes!("../assets/data/time.bin");

/// 走時表：深度（公里）→ 各震央距的走時列。
#[derive(Debug, Clone)]
pub struct TravelTable {
    /// 表定的深度，依檔案順序（由淺到深）。
    depths: Vec<u32>,
    rows: HashMap<u32, Vec<Row>>,
}

impl TravelTable {
    /// 解碼內建的 `time.bin`。
    pub fn builtin() -> Result<Self, String> {
        Self::decode(TIME_BIN)
    }

    /// 解碼一份 `time.bin`。
    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        let mut reader = VarintReader::new(bytes);
        let version = reader.varint()?;
        if version != 1 {
            return Err(format!("走時表版本不認得：{version}"));
        }
        let scale = reader.varint()? as f64;
        if scale <= 0.0 {
            return Err("走時表的 scale 必須大於零".to_string());
        }
        let count = reader.varint()? as usize;
        let mut depths = Vec::with_capacity(count);
        let mut rows = HashMap::with_capacity(count);

        for _ in 0..count {
            let depth = reader.varint()? as u32;
            let n = reader.varint()? as usize;
            // 四欄（P、S、R、D）各自是差分編碼的 varint。
            let mut columns: [Vec<f64>; 4] = std::array::from_fn(|_| Vec::with_capacity(n));
            for column in &mut columns {
                let mut acc = 0u64;
                for _ in 0..n {
                    acc += reader.varint()?;
                    column.push(acc as f64 / scale);
                }
            }
            let table: Vec<Row> = (0..n)
                .map(|i| Row {
                    p: columns[0][i],
                    s: columns[1][i],
                    r: columns[2][i],
                    d: columns[3][i],
                })
                .collect();
            depths.push(depth);
            rows.insert(depth, table);
        }

        if depths.is_empty() {
            return Err("走時表沒有任何深度".to_string());
        }
        Ok(Self { depths, rows })
    }

    /// 最接近 `depth` 的表定深度（一樣近取較淺的，與 TREM-Lite 一致）。
    pub fn closest_depth(&self, depth: f64) -> u32 {
        let mut best = self.depths[0];
        let mut best_diff = (f64::from(best) - depth).abs();
        for &candidate in &self.depths[1..] {
            let diff = (f64::from(candidate) - depth).abs();
            if diff < best_diff {
                best = candidate;
                best_diff = diff;
            }
        }
        best
    }

    /// 發震後 `now_ms - origin_ms` 毫秒時，P 與 S 波前走了多遠（公里）。
    ///
    /// 超過表格最長的走時就回傳 0 —— 那時波前已經遠到畫不出有意義的圓。
    pub fn ps_wave_dist(&self, depth: f64, origin_ms: u64, now_ms: u64) -> WaveDistance {
        let t = (now_ms as f64 - origin_ms as f64) / 1000.0;
        let Some(table) = self.rows.get(&self.closest_depth(depth)) else {
            return WaveDistance::default();
        };

        // 0 是合法的半徑（第一列），所以要用 Option 而不是 0 當「還沒找到」。
        let mut p: Option<f64> = None;
        let mut s: Option<f64> = None;
        let mut s_t = 0.0;
        let mut prev: Option<Row> = None;

        for &row in table {
            if p.is_none() && row.p > t {
                p = Some(match prev {
                    Some(prev) if row.p > prev.p => {
                        prev.r + (t - prev.p) / (row.p - prev.p) * (row.r - prev.r)
                    }
                    Some(_) => row.r,
                    None => row.r,
                });
            }
            if s.is_none() && row.s > t {
                s = Some(match prev {
                    Some(prev) if row.s > prev.s => {
                        prev.r + (t - prev.s) / (row.s - prev.s) * (row.r - prev.r)
                    }
                    Some(_) => row.r,
                    None => {
                        s_t = row.s;
                        row.r
                    }
                });
            }
            if p.is_some() && s.is_some() {
                break;
            }
            prev = Some(row);
        }

        WaveDistance {
            p: p.filter(|value| *value >= 0.0).unwrap_or(0.0),
            s: s.filter(|value| *value >= 0.0).unwrap_or(0.0),
            s_t,
        }
    }
}

/// 無號 LEB128 的順序讀取器。
struct VarintReader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> VarintReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    fn varint(&mut self) -> Result<u64, String> {
        let mut result = 0u64;
        let mut shift = 0u32;
        loop {
            let Some(&byte) = self.bytes.get(self.pos) else {
                return Err("走時表資料提前結束".to_string());
            };
            self.pos += 1;
            result |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(result);
            }
            shift += 7;
            if shift >= 64 {
                return Err("走時表的 varint 太長".to_string());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> TravelTable {
        TravelTable::builtin().expect("內建走時表應該能解碼")
    }

    #[test]
    fn decodes_the_builtin_table() {
        let table = table();
        assert_eq!(table.depths.len(), 106, "time.bin 有 106 個深度");
        assert_eq!(table.depths[0], 0);
        assert_eq!(table.depths[1], 2);
        assert_eq!(table.depths.last().copied(), Some(700));

        let rows = &table.rows[&10];
        assert_eq!(rows.len(), 236, "每個深度有 236 列");
        assert_eq!(
            rows[0],
            Row {
                p: 1.773,
                s: 3.007,
                r: 0.0,
                d: 10.0
            }
        );
        assert_eq!(
            rows[1],
            Row {
                p: 1.808,
                s: 3.066,
                r: 2.0,
                d: 10.0
            }
        );
        assert_eq!(rows[235].r, 2000.0);
        assert_eq!(rows[235].p, 251.336);
        assert_eq!(rows[235].s, 449.702);
    }

    #[test]
    fn rejects_bad_input() {
        assert!(TravelTable::decode(&[]).is_err(), "空資料要報錯");
        assert!(TravelTable::decode(&[2, 232, 7, 1]).is_err(), "版本不認得");
        assert!(TravelTable::decode(&[1, 0, 1]).is_err(), "scale 為零要報錯");
    }

    #[test]
    fn picks_the_closest_depth() {
        let table = table();
        assert_eq!(table.closest_depth(10.0), 10);
        assert_eq!(table.closest_depth(7.0), 6, "7 在 6 與 8 之間取較淺的");
        assert_eq!(table.closest_depth(35.0), 34, "35 在 34 與 36 之間取較淺的");
        assert_eq!(table.closest_depth(0.0), 0);
        assert_eq!(table.closest_depth(1000.0), 700, "超過表格取最深");
    }

    #[test]
    fn interpolates_the_wavefront() {
        let table = table();

        // 剛發震：P、S 都還沒出發（第一列走時 1.773 / 3.007 秒）。
        assert_eq!(
            table.ps_wave_dist(10.0, 0, 0),
            WaveDistance {
                p: 0.0,
                s: 0.0,
                s_t: 3.007
            }
        );

        // 發震後 5 秒（depth 10 的 P 在 4.1~5.1 秒之間、S 在 3~6 秒之間內插）。
        let d = table.ps_wave_dist(10.0, 0, 5_000);
        assert!(
            (d.p - 26.681_114_551_083_592).abs() < 1e-9,
            "P 半徑 {}",
            d.p
        );
        assert!(
            (d.s - 13.341_825_902_335_456).abs() < 1e-9,
            "S 半徑 {}",
            d.s
        );

        // 發震後 30 秒。
        let d = table.ps_wave_dist(10.0, 0, 30_000);
        assert!(
            (d.p - 188.333_333_333_333_31).abs() < 1e-9,
            "P 半徑 {}",
            d.p
        );
        assert!(
            (d.s - 103.427_536_231_884_06).abs() < 1e-9,
            "S 半徑 {}",
            d.s
        );

        // depth 35 → 用 depth 34 的表。
        let d = table.ps_wave_dist(35.0, 0, 20_000);
        assert!(
            (d.p - 126.421_207_658_321_07).abs() < 1e-9,
            "P 半徑 {}",
            d.p
        );
        assert!((d.s - 65.729_522_184_300_34).abs() < 1e-9, "S 半徑 {}", d.s);
    }

    #[test]
    fn wavefront_uses_the_origin_time() {
        let table = table();
        let a = table.ps_wave_dist(10.0, 1_000_000, 1_030_000);
        let b = table.ps_wave_dist(10.0, 0, 30_000);
        assert!((a.p - b.p).abs() < 1e-9);
        assert!((a.s - b.s).abs() < 1e-9);
    }

    #[test]
    fn returns_zero_past_the_table() {
        let table = table();
        // 1000 秒後已經超過表格最長的走時（S 最長 449.702 秒）。
        let d = table.ps_wave_dist(10.0, 0, 1_000_000);
        assert_eq!(d.p, 0.0);
        assert_eq!(d.s, 0.0);
        assert_eq!(d.s_t, 0.0);
    }
}
