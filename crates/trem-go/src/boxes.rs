//! 偵測框（`box.json`）—— RTS v1 沒有伺服器端 box，由客戶端自己算。
//!
//! 對齊 TREM-Lite `features/box/polygons.ts` 與 `rtsV1.ts`：框是矩形多邊形，
//! 用 even-odd 射線法判斷測站落在哪個框；再對每個框取觸發測站的最高震度。

use std::sync::OnceLock;

/// 內嵌的偵測框多邊形。
const BOX_JSON: &str = include_str!("../assets/map/box.json");

/// 一個偵測框。
#[derive(Debug, Clone)]
pub struct DetectionBox {
    /// 框的編號（0 起算）。
    pub id: u32,
    /// 外環的 `[經度, 緯度]` 頂點。
    pub ring: Vec<[f64; 2]>,
}

#[derive(serde::Deserialize)]
struct Collection {
    features: Vec<Feature>,
}

#[derive(serde::Deserialize)]
struct Feature {
    id: String,
    geometry: Geometry,
}

#[derive(serde::Deserialize)]
struct Geometry {
    coordinates: Vec<Vec<[f64; 2]>>,
}

fn load() -> Vec<DetectionBox> {
    let Ok(collection) = serde_json::from_str::<Collection>(BOX_JSON) else {
        log::warn!("偵測框 box.json 解析失敗");
        return Vec::new();
    };
    collection
        .features
        .into_iter()
        .filter_map(|feature| {
            let id = feature.id.parse::<u32>().ok()?;
            let ring = feature.geometry.coordinates.into_iter().next()?;
            (ring.len() >= 3).then_some(DetectionBox { id, ring })
        })
        .collect()
}

/// 全部偵測框（首次使用時解析，之後共用）。
pub fn all() -> &'static [DetectionBox] {
    static BOXES: OnceLock<Vec<DetectionBox>> = OnceLock::new();
    BOXES.get_or_init(load)
}

/// 點 `(lon, lat)` 落在哪個偵測框；不在任何框內回 `None`。
pub fn box_of(lon: f64, lat: f64) -> Option<u32> {
    all()
        .iter()
        .find(|area| inside(lon, lat, &area.ring))
        .map(|area| area.id)
}

/// even-odd 射線法（與 TREM-Lite `polygons.ts` 相同）。
pub fn inside(lon: f64, lat: f64, ring: &[[f64; 2]]) -> bool {
    if ring.len() < 3 {
        return false;
    }
    let mut hit = false;
    let mut j = ring.len() - 1;
    for i in 0..ring.len() {
        let [xi, yi] = ring[i];
        let [xj, yj] = ring[j];
        if (yi > lat) != (yj > lat) && lon < (xj - xi) * (lat - yi) / (yj - yi) + xi {
            hit = !hit;
        }
        j = i;
    }
    hit
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_all_boxes() {
        assert_eq!(all().len(), 43);
        let first = &all()[0];
        assert_eq!(first.id, 0);
        assert!(first.ring.len() >= 4);
    }

    #[test]
    fn point_in_box() {
        // 第一個框：經度 120.89–121.38、緯度 25.1–25.46。
        assert_eq!(box_of(121.1, 25.3), Some(0));
        assert!(inside(121.1, 25.3, &all()[0].ring));
        assert!(!inside(121.1, 25.3, &all()[1].ring));
        assert!(!inside(0.0, 0.0, &all()[0].ring));
        assert!(!inside(121.1, 25.3, &[]));
    }
}
