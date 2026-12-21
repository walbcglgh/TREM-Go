//! ML 震度分類器 —— `TDN-IntensityCLF-TW-524k-v1.onnx`。
//!
//! 這個模型吃 10 個特徵（與 TDN GMM v1 相同），輸出 0–9 級震度的 10 類機率。
//! 特徵公式對齊 TDN 倉庫 `palert/features.py` 與 TREM-Lite `mlIntensity.ts`：
//! `M, depth, dist, lnR, ev_lat, ev_lon, t_lat, t_lon, sinAz, cosAz`。
//!
//! 推理同樣走純 Rust 的 `tract-onnx`，模型約 550 KB，直接嵌進執行檔。

use crate::geo::RegionTown;
use std::collections::HashMap;
use std::io::Cursor;
use std::sync::Arc;
use tract_onnx::prelude::*;

/// TDN-IntensityCLF-TW-524k-v1（Apache-2.0）。
const MODEL: &[u8] = include_bytes!("../assets/models/tdn_clf.onnx");
/// 特徵數。
pub const FEATURES: usize = 10;
/// 震度級數。
pub const LEVELS: usize = 10;
/// 訓練特徵用的地球半徑（不是 app 的 6371.008）。
const EARTH_KM: f64 = 6371.0;
const D2R: f64 = std::f64::consts::PI / 180.0;

/// 一點的 10 個特徵（f64 計算後轉 f32）。
pub fn feature_row(
    mag: f64,
    depth: f64,
    ev_lat: f64,
    ev_lon: f64,
    t_lat: f64,
    t_lon: f64,
) -> [f32; FEATURES] {
    let p1 = ev_lat * D2R;
    let p2 = t_lat * D2R;
    let dl = (t_lon - ev_lon) * D2R;
    let s1 = ((p2 - p1) / 2.0).sin();
    let s2 = (dl / 2.0).sin();
    let a = (s1 * s1 + p1.cos() * p2.cos() * s2 * s2).clamp(0.0, 1.0);
    let dist = 2.0 * EARTH_KM * a.sqrt().asin();
    let ln_r = dist.hypot(depth).max(3.0).ln();
    let az = (dl.sin() * p2.cos()).atan2(p1.cos() * p2.sin() - p1.sin() * p2.cos() * dl.cos());
    [
        mag as f32,
        depth as f32,
        dist as f32,
        ln_r as f32,
        ev_lat as f32,
        ev_lon as f32,
        t_lat as f32,
        t_lon as f32,
        az.sin() as f32,
        az.cos() as f32,
    ]
}

/// 已編譯的 CLF 模型。
#[derive(Clone)]
pub struct ClfModel {
    model: Arc<TypedRunnableModel>,
    batch: usize,
}

impl ClfModel {
    /// 建立模型；`batch` 是每次推理的點數。
    pub fn new(batch: usize) -> Result<Self, String> {
        if batch == 0 {
            return Err("CLF 模型的 batch 不能是 0".to_string());
        }

        let mut model = onnx()
            .model_for_read(&mut Cursor::new(MODEL))
            .map_err(|error| format!("讀取 CLF 模型失敗：{error}"))?;

        // ONNX 的輸入維度是符號 `N`，在這裡固定成 batch。
        let n = model.symbols.sym("N");
        let symbols = HashMap::from([(n, TDim::from(batch))]);
        model
            .set_symbols(&symbols)
            .map_err(|error| format!("設定 CLF 模型 batch 失敗：{error}"))?;

        let model = model
            .into_optimized()
            .and_then(|model| model.into_runnable())
            .map_err(|error| format!("編譯 CLF 模型失敗：{error}"))?;

        Ok(Self { model, batch })
    }

    /// 對一批點算 10 類震度機率，鍵為鄉鎮代碼。
    pub fn probabilities(
        &self,
        lat: f64,
        lon: f64,
        mag: f64,
        depth: f64,
        towns: &[RegionTown],
    ) -> Result<HashMap<u32, [f32; LEVELS]>, String> {
        if towns.len() != self.batch {
            return Err(format!(
                "CLF 模型 batch 是 {}，但收到 {} 個點",
                self.batch,
                towns.len()
            ));
        }

        let mut features = Vec::with_capacity(self.batch * FEATURES);
        for town in towns {
            features.extend_from_slice(&feature_row(mag, depth, lat, lon, town.lat, town.lon));
        }
        let input: Tensor = tract_ndarray::Array2::from_shape_vec((self.batch, FEATURES), features)
            .map_err(|error| format!("建立 CLF 特徵矩陣失敗：{error}"))?
            .into();

        let outputs = self
            .model
            .run(tvec!(input.into()))
            .map_err(|error| format!("CLF 推論失敗：{error}"))?;
        let output = outputs
            .first()
            .ok_or_else(|| "CLF 模型沒有輸出".to_string())?;
        let flat = output
            .view()
            .as_slice::<f32>()
            .map_err(|error| format!("讀取 CLF 輸出失敗：{error}"))?;
        if flat.len() < self.batch * LEVELS {
            return Err(format!(
                "CLF 輸出長度是 {}，預期 {}",
                flat.len(),
                self.batch * LEVELS
            ));
        }

        let mut by_code = HashMap::with_capacity(self.batch);
        for (index, town) in towns.iter().enumerate() {
            let mut probs = [0f32; LEVELS];
            probs.copy_from_slice(&flat[index * LEVELS..(index + 1) * LEVELS]);
            by_code.insert(town.code, probs);
        }
        Ok(by_code)
    }

    /// 對單一點算機率（僅供測試用）。
    #[cfg(test)]
    pub fn predict(
        &self,
        mag: f64,
        depth: f64,
        ev_lat: f64,
        ev_lon: f64,
        t_lat: f64,
        t_lon: f64,
    ) -> Result<[f32; LEVELS], String> {
        let towns = [RegionTown {
            code: 1,
            lat: t_lat,
            lon: t_lon,
            site: 1.0,
        }];
        let mut probs = self.probabilities(ev_lat, ev_lon, mag, depth, &towns)?;
        Ok(probs.remove(&1).expect("應該有結果"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn features_match_reference() {
        let row = feature_row(6.5, 30.0, 24.0, 121.6, 25.05, 121.56);
        // 與 Python `palert.predict.build_features` 的輸出對照。
        let expected = [
            6.5,
            30.0,
            116.824_77,
            4.792_605_4,
            24.0,
            121.6,
            25.05,
            121.56,
            -0.034_493_17,
            0.999_404_9,
        ];
        for (got, want) in row.iter().zip(expected) {
            assert!(
                (got - want).abs() < 1e-3,
                "特徵不符：got {got}，want {want}"
            );
        }
    }

    #[test]
    fn matches_onnx_runtime_reference() {
        let model = ClfModel::new(1).expect("模型應該能載入");
        let probs = model
            .predict(6.5, 30.0, 24.0, 121.6, 25.05, 121.56)
            .expect("應該能推論");
        // 以 onnxruntime 1.x 在同一組輸入上得到的參考值。
        let expected = [
            0.003_235, 0.008_635, 0.082_858, 0.278_681, 0.469_630, 0.096_596, 0.057_164, 0.002_939,
            0.000_151, 0.000_111,
        ];
        for (index, (got, want)) in probs.iter().zip(expected).enumerate() {
            assert!(
                (got - want).abs() < 1e-4,
                "第 {index} 級機率不符：got {got}，want {want}"
            );
        }
        assert!((probs.iter().sum::<f32>() - 1.0).abs() < 1e-4);
        let argmax = probs
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map(|(index, _)| index);
        assert_eq!(argmax, Some(4));
    }

    #[test]
    fn rejects_zero_batch() {
        assert!(ClfModel::new(0).is_err());
    }
}
