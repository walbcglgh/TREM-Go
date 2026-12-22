//! 座標投影與地圖視窗。
//!
//! 底圖是內建的向量資料（見 `assets/map/`），不使用 tile server。
//! 投影採等距圓柱投影並以臺灣所在緯度做 cos 修正 —— 對一個南北狹長的島來說，
//! 這比 Mercator 接近舊版用起來的手感，形變也小到看不出來。

use egui::{Pos2, Rect, Vec2};
use serde::Deserialize;
use std::collections::HashMap;

/// 臺灣所在緯度（約 23.5°N）的 cos 值。
pub const COS_LAT: f64 = 0.917;

/// 經緯度 → 平面座標。
///
/// y 軸朝下（與螢幕一致），所以緯度取負。
pub fn project(lon: f64, lat: f64) -> Vec2 {
    Vec2::new((lon * COS_LAT) as f32, -(lat as f32))
}

/// 縮放上下限（每平面單位的像素數）。
pub const MIN_ZOOM: f32 = 40.0;
pub const MAX_ZOOM: f32 = 6000.0;

/// 地圖視窗：中心點與縮放。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapView {
    /// 視窗中心（平面座標）。
    pub center: Vec2,
    /// 每個平面單位畫幾個像素。
    pub zoom: f32,
}

impl MapView {
    /// 預設視角 —— 臺灣本島置中。
    pub fn taiwan() -> Self {
        Self {
            center: project(120.95, 23.75),
            zoom: 190.0,
        }
    }

    /// 平面座標 → 螢幕座標。
    pub fn to_screen(self, plane: Vec2, rect: Rect) -> Pos2 {
        rect.center() + (plane - self.center) * self.zoom
    }

    /// 螢幕座標 → 平面座標。
    pub fn to_plane(self, pos: Pos2, rect: Rect) -> Vec2 {
        self.center + (pos - rect.center()) / self.zoom
    }

    /// 以 `anchor` 為不動點縮放。
    pub fn zoom_at(&mut self, factor: f32, anchor: Pos2, rect: Rect) {
        let before = self.to_plane(anchor, rect);
        self.zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        let after = self.to_plane(anchor, rect);
        self.center += before - after;
    }

    /// 平移（`delta` 是螢幕上的拖曳量）。
    pub fn pan(&mut self, delta: Vec2) {
        self.center -= delta / self.zoom;
    }

    /// 讓 `bounds` 剛好塞進 `area`（`screen` 是地圖實際繪製的範圍），並把 `bounds`
    /// 置中在 `area` 裡 —— 右側有面板時 `area` 會比 `screen` 窄，地圖才不會被面板擋住。
    pub fn fit(&mut self, bounds: Rect, screen: Rect, area: Rect, margin: f32) {
        let size = bounds.size();
        if size.x <= 0.0 || size.y <= 0.0 || area.width() <= 0.0 || area.height() <= 0.0 {
            return;
        }
        let zoom_x = (area.width() - margin * 2.0).max(1.0) / size.x;
        let zoom_y = (area.height() - margin * 2.0).max(1.0) / size.y;
        self.zoom = zoom_x.min(zoom_y).clamp(MIN_ZOOM, MAX_ZOOM);
        let offset = area.center() - screen.center();
        self.center = bounds.center().to_vec2() - offset / self.zoom;
    }
}

/// GeoJSON 的 FeatureCollection。
#[derive(Debug, Clone, Deserialize)]
pub struct FeatureCollection {
    #[serde(default)]
    pub features: Vec<Feature>,
}

/// 一個 feature。
#[derive(Debug, Clone, Deserialize)]
pub struct Feature {
    /// GeoJSON 的 feature id。
    ///
    /// `tw_town.json` 是鄉鎮代碼字串（其中一個是 `"undefined"`），
    /// `box.json` 是偵測框編號字串。
    #[serde(default)]
    pub id: Option<serde_json::Value>,
    #[serde(default)]
    pub properties: Option<Properties>,
    pub geometry: Geometry,
}

impl Feature {
    /// feature id 當成整數（`"961"` 或 `961`），不是數字就回傳 `None`。
    pub fn id_u32(&self) -> Option<u32> {
        match self.id.as_ref()? {
            serde_json::Value::String(text) => text.parse().ok(),
            serde_json::Value::Number(number) => {
                number.as_u64().and_then(|value| u32::try_from(value).ok())
            }
            _ => None,
        }
    }
}

/// feature 的屬性 —— 只取我們用得到的欄位。
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Properties {
    #[serde(rename = "COUNTYNAME", default)]
    pub county: Option<String>,
    #[serde(rename = "TOWNNAME", default)]
    pub town: Option<String>,
}

/// GeoJSON 的幾何 —— 只支援 Polygon 與 MultiPolygon。
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type")]
pub enum Geometry {
    Polygon {
        coordinates: Vec<Vec<[f64; 2]>>,
    },
    MultiPolygon {
        coordinates: Vec<Vec<Vec<[f64; 2]>>>,
    },
}

impl Geometry {
    /// 展開成「多邊形」的串列，每個多邊形是「環」的串列。
    ///
    /// 第一個環是外環，其餘是洞。
    pub fn polygons(&self) -> Vec<&Vec<Vec<[f64; 2]>>> {
        match self {
            Self::Polygon { coordinates } => vec![coordinates],
            Self::MultiPolygon { coordinates } => coordinates.iter().collect(),
        }
    }
}

/// `region.json` 的一個鄉鎮。
#[derive(Debug, Clone, Deserialize)]
pub struct Region {
    /// 鄉鎮代碼。
    pub code: u32,
    /// 代表點緯度。
    pub lat: f64,
    /// 代表點經度。
    pub lon: f64,
    /// 場址放大係數 —— 離島 10 個鄉鎮沒有這個欄位，沿用舊版的預設值。
    #[serde(default = "default_site")]
    pub site: f64,
}

fn default_site() -> f64 {
    DEFAULT_SITE
}

/// 沒有場址係數的鄉鎮沿用的預設值 —— Tauri 舊版 `calculateIntensity` 的預設參數。
pub const DEFAULT_SITE: f64 = 1.751;

/// `region.json` —— `{縣市: {鄉鎮: Region}}`。
pub type Regions = HashMap<String, HashMap<String, Region>>;

/// 攤平後的鄉鎮資料 —— 地震學計算用。
#[derive(Debug, Clone)]
pub struct RegionTown {
    /// 鄉鎮代碼。
    pub code: u32,
    /// 代表點緯度。
    pub lat: f64,
    /// 代表點經度。
    pub lon: f64,
    /// 場址放大係數。
    pub site: f64,
}

/// 內建的鄉鎮對照表。
pub const REGION_JSON: &str = include_str!("../assets/map/region.json");

/// 載入鄉鎮對照表。
pub fn load_regions() -> Result<Regions, String> {
    serde_json::from_str(REGION_JSON).map_err(|error| error.to_string())
}

/// 鄉鎮代碼 →（縣市, 鄉鎮）。
///
/// 測站清單只給代碼，顯示時要靠這張表換成地名。
pub fn region_names(regions: &Regions) -> HashMap<u32, (String, String)> {
    let mut names = HashMap::new();
    for (county, towns) in regions {
        for (town, region) in towns {
            names.insert(region.code, (county.clone(), town.clone()));
        }
    }
    names
}

/// 把 [`Regions`] 攤平成串列（含座標與場址係數）。
pub fn region_towns(regions: &Regions) -> Vec<RegionTown> {
    let mut towns = Vec::new();
    for list in regions.values() {
        for region in list.values() {
            towns.push(RegionTown {
                code: region.code,
                lat: region.lat,
                lon: region.lon,
                site: region.site,
            });
        }
    }
    towns
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projection_keeps_north_up() {
        let north = project(121.0, 25.0);
        let south = project(121.0, 22.0);
        assert!(north.y < south.y, "緯度高的應該在螢幕上方");
    }

    #[test]
    fn screen_and_plane_round_trip() {
        let rect = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(1280.0, 720.0));
        let view = MapView::taiwan();
        let plane = project(120.9, 23.7);
        let screen = view.to_screen(plane, rect);
        let back = view.to_plane(screen, rect);
        assert!((back - plane).length() < 1e-3);
    }

    #[test]
    fn zoom_keeps_the_anchor_fixed() {
        let rect = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(1280.0, 720.0));
        let mut view = MapView::taiwan();
        let anchor = Pos2::new(300.0, 200.0);
        let before = view.to_plane(anchor, rect);
        view.zoom_at(2.0, anchor, rect);
        let after = view.to_plane(anchor, rect);
        assert!((before - after).length() < 1e-3, "縮放時錨點不該移動");
    }

    #[test]
    fn zoom_is_clamped() {
        let rect = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(1280.0, 720.0));
        let mut view = MapView::taiwan();
        for _ in 0..50 {
            view.zoom_at(4.0, rect.center(), rect);
        }
        assert_eq!(view.zoom, MAX_ZOOM);
        for _ in 0..50 {
            view.zoom_at(0.25, rect.center(), rect);
        }
        assert_eq!(view.zoom, MIN_ZOOM);
    }

    #[test]
    fn fit_centers_in_the_visible_area() {
        let screen = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(1280.0, 720.0));
        let area = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(968.0, 720.0));
        let bounds = Rect::from_min_max(
            project(119.3, 25.35).to_pos2(),
            project(122.1, 21.85).to_pos2(),
        );
        let mut view = MapView::taiwan();
        view.fit(bounds, screen, area, 16.0);
        let center = view.to_screen(bounds.center().to_vec2(), screen);
        assert!(
            (center - area.center()).length() < 0.5,
            "bounds 中心應對齊可見區域中心，得到 {center:?} 而非 {:?}",
            area.center()
        );
    }

    #[test]
    fn parses_a_feature_collection() {
        let raw = r#"{"type":"FeatureCollection","features":[
            {"type":"Feature","properties":{"COUNTYNAME":"測試縣"},
             "geometry":{"type":"Polygon","coordinates":[[[121.0,25.0],[122.0,25.0],[122.0,24.0],[121.0,25.0]]]}},
            {"type":"Feature","geometry":{"type":"MultiPolygon","coordinates":[
                [[[120.0,23.0],[121.0,23.0],[120.0,22.0],[120.0,23.0]]],
                [[[119.0,22.0],[120.0,22.0],[119.0,21.0],[119.0,22.0]]]]}}]}"#;
        let collection: FeatureCollection = serde_json::from_str(raw).unwrap();
        assert_eq!(collection.features.len(), 2);
        assert_eq!(
            collection.features[0]
                .properties
                .as_ref()
                .unwrap()
                .county
                .as_deref(),
            Some("測試縣")
        );
        assert_eq!(collection.features[0].geometry.polygons().len(), 1);
        assert_eq!(collection.features[1].geometry.polygons().len(), 2);
        assert!(
            collection.features[1].properties.is_none(),
            "沒有 properties 的 feature 要能解析"
        );
    }

    #[test]
    fn loads_regions_with_site_and_coordinates() {
        let regions = load_regions().expect("region.json 應該能載入");
        let towns = region_towns(&regions);
        assert_eq!(towns.len(), 368, "368 個鄉鎮");

        let taipei = regions["臺北市"]["中正區"].clone();
        assert_eq!(taipei.code, 100);
        assert!((taipei.site - 1.944).abs() < 1e-9);
        assert!((taipei.lat - 25.044_321_2).abs() < 1e-9);

        // 金門縣的鄉鎮沒有 site 欄位 → 用舊版的預設值。
        let kinmen = regions["金門縣"]
            .values()
            .next()
            .expect("應該有金門縣的鄉鎮");
        assert!(
            (kinmen.site - DEFAULT_SITE).abs() < 1e-9,
            "沒有 site 的鄉鎮要用預設值，得到 {}",
            kinmen.site
        );
    }
}
