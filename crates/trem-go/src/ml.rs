//! ML 震度預估 —— 只使用 `TDN-IntensityGMM-TW-524k-v2-preview.onnx`。
//!
//! 這個模型輸入六個物理量（規模、深度、震央與目標點經緯度），輸出 PGA（gal）
//! 與 PGV（cm/s）。再用氣象署官方流程把 PGA/PGV 轉成 0–9 級震度。
//!
//! 選 `tract-onnx` 而不是 ONNX Runtime：純 Rust、無需幫三個平台準備原生程式庫，
//! 模型檔也只有約 540 KB，可以直接嵌進執行檔。

use crate::estimate::ExpectedIntensity;
use crate::geo::RegionTown;
use std::collections::HashMap;
use std::io::Cursor;
use std::sync::Arc;
use tract_onnx::prelude::*;
use trem_core::intensity::level_from_pga_pgv;

/// TDN-IntensityGMM-TW-524k-v2-preview（Apache-2.0）。
const MODEL: &[u8] = include_bytes!("../assets/models/tdn_v2.onnx");

/// 已編譯的 ONNX 模型。
#[derive(Clone)]
pub struct MlModel {
    model: Arc<TypedRunnableModel>,
    batch: usize,
}

impl MlModel {
    /// 建立模型；`batch` 是每次推理要處理的鄉鎮數。
    pub fn new(batch: usize) -> Result<Self, String> {
        if batch == 0 {
            return Err("ML 模型的 batch 不能是 0".to_string());
        }

        let mut model = onnx()
            .model_for_read(&mut Cursor::new(MODEL))
            .map_err(|error| format!("讀取 ML 模型失敗：{error}"))?;

        // ONNX 的輸入維度是符號 `N`，在這裡固定成實際鄉鎮數。
        let n = model.symbols.sym("N");
        let symbols = HashMap::from([(n, TDim::from(batch))]);
        model
            .set_symbols(&symbols)
            .map_err(|error| format!("設定 ML 模型 batch 失敗：{error}"))?;

        let model = model
            .into_optimized()
            .and_then(|model| model.into_runnable())
            .map_err(|error| format!("編譯 ML 模型失敗：{error}"))?;

        Ok(Self { model, batch })
    }

    /// 每次推理處理的筆數。
    pub fn batch(&self) -> usize {
        self.batch
    }

    /// 對單一點做預估。
    pub fn predict(
        &self,
        mag: f64,
        depth: f64,
        ev_lat: f64,
        ev_lon: f64,
        t_lat: f64,
        t_lon: f64,
    ) -> Result<(f32, f32), String> {
        let (pga, pgv) = self.run(
            &[mag as f32],
            &[depth as f32],
            &[ev_lat as f32],
            &[ev_lon as f32],
            &[t_lat as f32],
            &[t_lon as f32],
        )?;
        Ok((pga[0], pgv[0]))
    }

    /// 對所有鄉鎮做預估，並轉成官方震度級數。
    pub fn expected_intensity(
        &self,
        lat: f64,
        lon: f64,
        mag: f64,
        depth: f64,
        towns: &[RegionTown],
    ) -> Result<ExpectedIntensity, String> {
        if towns.len() != self.batch {
            return Err(format!(
                "ML 模型 batch 是 {}，但收到 {} 個鄉鎮",
                self.batch,
                towns.len()
            ));
        }

        let m = vec![mag as f32; self.batch];
        let d = vec![depth as f32; self.batch];
        let ev_lat = vec![lat as f32; self.batch];
        let ev_lon = vec![lon as f32; self.batch];
        let t_lat: Vec<f32> = towns.iter().map(|town| town.lat as f32).collect();
        let t_lon: Vec<f32> = towns.iter().map(|town| town.lon as f32).collect();

        let (pga, pgv) = self.run(&m, &d, &ev_lat, &ev_lon, &t_lat, &t_lon)?;
        let mut by_code = HashMap::with_capacity(towns.len());
        for (town, (pga, pgv)) in towns.iter().zip(pga.into_iter().zip(pgv)) {
            by_code.insert(town.code, level_from_pga_pgv(pga, pgv));
        }
        Ok(ExpectedIntensity { by_code })
    }

    #[allow(clippy::too_many_arguments)]
    fn run(
        &self,
        m: &[f32],
        depth: &[f32],
        ev_lat: &[f32],
        ev_lon: &[f32],
        t_lat: &[f32],
        t_lon: &[f32],
    ) -> Result<(Vec<f32>, Vec<f32>), String> {
        let inputs = [m, depth, ev_lat, ev_lon, t_lat, t_lon];
        if inputs.iter().any(|values| values.len() != self.batch) {
            return Err(format!("ML 模型所有輸入都要有 {} 筆", self.batch));
        }

        let outputs = self
            .model
            .run(tvec!(
                tensor1(m).into(),
                tensor1(depth).into(),
                tensor1(ev_lat).into(),
                tensor1(ev_lon).into(),
                tensor1(t_lat).into(),
                tensor1(t_lon).into(),
            ))
            .map_err(|error| format!("ML 推論失敗：{error}"))?;
        if outputs.len() < 2 {
            return Err(format!("ML 模型只回傳 {} 個輸出", outputs.len()));
        }

        let pga = outputs[0]
            .view()
            .as_slice::<f32>()
            .map_err(|error| format!("讀取 PGA 失敗：{error}"))?
            .to_vec();
        let pgv = outputs[1]
            .view()
            .as_slice::<f32>()
            .map_err(|error| format!("讀取 PGV 失敗：{error}"))?
            .to_vec();
        Ok((pga, pgv))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_onnx_runtime_reference() {
        let model = MlModel::new(1).expect("模型應該能載入");
        let (pga, pgv) = model
            .predict(6.5, 30.0, 24.0, 121.6, 25.05, 121.56)
            .expect("應該能推論");

        // 以 onnxruntime 1.x 在同一組輸入上得到的參考值。
        assert!((pga - 29.287_895).abs() < 0.02, "PGA = {pga}");
        assert!((pgv - 2.692_842).abs() < 0.01, "PGV = {pgv}");
        assert_eq!(level_from_pga_pgv(pga, pgv), 4);
    }

    #[test]
    fn rejects_zero_batch() {
        assert!(MlModel::new(0).is_err());
    }
}
