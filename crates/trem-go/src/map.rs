//! 向量底圖 —— 內建的行政區與周邊國家邊界。
//!
//! 資料在編譯期用 `include_str!` 併進執行檔，執行期不打任何網路請求。
//! 啟動時把每個多邊形三角化一次（見 [`crate::triangulate`]），
//! 畫的時候只做「平面座標 → 螢幕座標」的轉換。

use crate::geo::{project, Feature, FeatureCollection, Geometry, MapView};
use crate::theme;
use crate::triangulate::triangulate;
use egui::{epaint::PathShape, pos2, Color32, Mesh, Painter, Pos2, Rect, Shape, Stroke, Vec2};
use serde::Deserialize;
use std::sync::Arc;

const COUNTY_JSON: &str = include_str!("../assets/map/tw_county.json");
const TOWN_JSON: &str = include_str!("../assets/map/tw_town.json");
const CN_JSON: &str = include_str!("../assets/map/cn.json");
const JP_JSON: &str = include_str!("../assets/map/jp.json");
const KP_JSON: &str = include_str!("../assets/map/kp.json");
const KR_JSON: &str = include_str!("../assets/map/kr.json");

/// 縮放超過這個值才畫鄉鎮邊界 —— 整個臺灣的視角下畫 368 個鄉鎮只會糊成一片。
pub const TOWN_ZOOM_THRESHOLD: f32 = 520.0;

/// 一個三角化過的多邊形。
#[derive(Debug, Clone)]
pub struct Polygon {
    /// 平面座標的頂點（橋接洞時可能含重複點）。
    pub vertices: Vec<Vec2>,
    /// 三角形索引，指向 `vertices`。
    pub triangles: Vec<[u32; 3]>,
    /// 原始的環（第一個是外環，其餘是洞），畫邊界線用。
    pub rings: Vec<Vec<Vec2>>,
    /// 平面座標下的包圍盒。
    pub bounds: Rect,
}

/// 一個行政區 —— 可能由多個多邊形組成（例如連江縣的 19 個島）。
#[derive(Debug, Clone)]
pub struct District {
    pub name: String,
    pub polygons: Vec<Polygon>,
    pub bounds: Rect,
}

/// 一層底圖。
#[derive(Debug, Clone)]
pub struct Layer {
    pub districts: Vec<District>,
    pub bounds: Rect,
}

/// `Rect` 沒有 `Default`，空的一層用 `Rect::NOTHING` 當 bounds。
impl Default for Layer {
    fn default() -> Self {
        Self {
            districts: Vec::new(),
            bounds: Rect::NOTHING,
        }
    }
}

/// GeoJSON 的 GeometryCollection —— `cn.json` 與 `jp.json` 用這個格式。
#[derive(Debug, Deserialize)]
struct GeometryCollection {
    #[serde(default)]
    geometries: Vec<Geometry>,
}

impl Layer {
    /// 從 FeatureCollection 建立，行政區名稱取自 `name_of`。
    fn from_features(features: &[Feature], name_of: impl Fn(&Feature) -> String) -> Self {
        let districts: Vec<District> = features
            .iter()
            .map(|feature| {
                let polygons: Vec<Polygon> = feature
                    .geometry
                    .polygons()
                    .into_iter()
                    .filter_map(|rings| build_polygon(rings))
                    .collect();
                District {
                    name: name_of(feature),
                    bounds: bounds_of(polygons.iter().map(|p| p.bounds)),
                    polygons,
                }
            })
            .filter(|district| !district.polygons.is_empty())
            .collect();

        Self {
            bounds: bounds_of(districts.iter().map(|d| d.bounds)),
            districts,
        }
    }

    fn from_collection(json: &str, name_of: impl Fn(&Feature) -> String) -> Result<Self, String> {
        let collection: FeatureCollection =
            serde_json::from_str(json).map_err(|error| error.to_string())?;
        Ok(Self::from_features(&collection.features, name_of))
    }

    fn from_geometries(json: &str) -> Result<Self, String> {
        let collection: GeometryCollection =
            serde_json::from_str(json).map_err(|error| error.to_string())?;
        let features: Vec<Feature> = collection
            .geometries
            .into_iter()
            .map(|geometry| Feature {
                properties: None,
                geometry,
            })
            .collect();
        Ok(Self::from_features(&features, |_| String::new()))
    }
}

/// 把 GeoJSON 的一個多邊形（外環 + 洞）建成 [`Polygon`]。
fn build_polygon(rings: &[Vec<[f64; 2]>]) -> Option<Polygon> {
    let outer: Vec<Vec2> = rings
        .first()?
        .iter()
        .map(|&[lon, lat]| project(lon, lat))
        .collect();
    if outer.len() < 3 {
        return None;
    }
    let holes: Vec<Vec<Vec2>> = rings[1..]
        .iter()
        .map(|ring| {
            ring.iter()
                .map(|&[lon, lat]| project(lon, lat))
                .collect::<Vec<Vec2>>()
        })
        .filter(|ring| ring.len() >= 3)
        .collect();

    let triangulation = triangulate(&outer, &holes);
    if triangulation.triangles.is_empty() {
        return None;
    }

    let mut all_rings = Vec::with_capacity(1 + holes.len());
    all_rings.push(outer);
    all_rings.extend(holes);

    Some(Polygon {
        vertices: triangulation.vertices,
        triangles: triangulation.triangles,
        bounds: bounds_of(all_rings.iter().map(|ring| bounds_of_ring(ring))),
        rings: all_rings,
    })
}

fn bounds_of_ring(ring: &[Vec2]) -> Rect {
    let mut min = Vec2::splat(f32::INFINITY);
    let mut max = Vec2::splat(f32::NEG_INFINITY);
    for point in ring {
        min = min.min(*point);
        max = max.max(*point);
    }
    Rect::from_min_max(pos2(min.x, min.y), pos2(max.x, max.y))
}

fn bounds_of(rects: impl Iterator<Item = Rect>) -> Rect {
    let mut min = Vec2::splat(f32::INFINITY);
    let mut max = Vec2::splat(f32::NEG_INFINITY);
    for rect in rects {
        min = min.min(rect.min.to_vec2());
        max = max.max(rect.max.to_vec2());
    }
    if !min.x.is_finite() || !max.x.is_finite() {
        return Rect::NOTHING;
    }
    Rect::from_min_max(pos2(min.x, min.y), pos2(max.x, max.y))
}

/// 底圖快取的鍵 —— 視窗、畫面範圍或著色變了才重算。
#[derive(Debug, Clone, Copy, PartialEq)]
struct CacheKey {
    view: MapView,
    rect: Rect,
    revision: u64,
}

/// 整張底圖。
pub struct Map {
    /// 周邊國家（中國、日本、韓國、北韓）。
    pub neighbors: Layer,
    /// 22 個縣市。
    pub counties: Layer,
    /// 368 個鄉鎮。
    pub towns: Layer,
    key: Option<CacheKey>,
    shapes: Vec<Shape>,
}

impl Map {
    /// 載入並三角化所有底圖。
    pub fn load() -> Result<Self, String> {
        let counties = Layer::from_collection(COUNTY_JSON, |feature| {
            feature
                .properties
                .as_ref()
                .and_then(|p| p.county.clone())
                .unwrap_or_default()
        })?;
        let towns = Layer::from_collection(TOWN_JSON, |feature| {
            feature
                .properties
                .as_ref()
                .and_then(|p| p.town.clone())
                .unwrap_or_default()
        })?;

        let mut neighbors = Layer::default();
        for json in [CN_JSON, JP_JSON] {
            let layer = Layer::from_geometries(json)?;
            neighbors.districts.extend(layer.districts);
        }
        for json in [KP_JSON, KR_JSON] {
            let layer = Layer::from_collection(json, |_| String::new())?;
            neighbors.districts.extend(layer.districts);
        }
        neighbors.bounds = bounds_of(neighbors.districts.iter().map(|d| d.bounds));

        Ok(Self {
            neighbors,
            counties,
            towns,
            key: None,
            shapes: Vec::new(),
        })
    }

    /// 畫底圖。
    ///
    /// `county_colors` 與 `town_colors` 是各行政區的填色（長度需等於行政區數）；
    /// `revision` 只要在著色改變時遞增即可，底圖會據此判斷要不要重算。
    pub fn paint(
        &mut self,
        painter: &Painter,
        view: MapView,
        rect: Rect,
        revision: u64,
        county_colors: &[Color32],
        town_colors: &[Color32],
    ) {
        let key = CacheKey {
            view,
            rect,
            revision,
        };
        if self.key != Some(key) {
            self.shapes.clear();
            let neighbor_colors = vec![theme::BACKGROUND_VARIANT; self.neighbors.districts.len()];
            push_layer(
                &self.neighbors,
                &mut self.shapes,
                view,
                rect,
                &neighbor_colors,
                // 周邊國家只填色不描邊 —— 舊版也是這樣，而且省下四萬個點的線條。
                Stroke::NONE,
            );
            push_layer(
                &self.counties,
                &mut self.shapes,
                view,
                rect,
                county_colors,
                Stroke::new(1.0, theme::BORDER),
            );
            if view.zoom >= TOWN_ZOOM_THRESHOLD {
                push_layer(
                    &self.towns,
                    &mut self.shapes,
                    view,
                    rect,
                    town_colors,
                    Stroke::new(1.0, theme::BORDER_TOWN),
                );
            }
            self.key = Some(key);
        }
        painter.extend(self.shapes.iter().cloned());
    }

    /// 螢幕座標 `pos` 落在哪個鄉鎮裡。
    ///
    /// 只有在真的落在某個鄉鎮的多邊形內才回傳，落在海上就是 `None`。
    pub fn town_at(&self, pos: Pos2, view: MapView, rect: Rect) -> Option<usize> {
        let plane = view.to_plane(pos, rect);
        let point = pos2(plane.x, plane.y);
        for (index, district) in self.towns.districts.iter().enumerate() {
            for polygon in &district.polygons {
                if polygon.bounds.contains(point) && point_in_polygon(plane, polygon) {
                    return Some(index);
                }
            }
        }
        None
    }
}

fn point_in_polygon(point: Vec2, polygon: &Polygon) -> bool {
    polygon.rings.iter().all(|ring| {
        let n = ring.len();
        let mut inside = false;
        for (i, &a) in ring.iter().enumerate() {
            let b = ring[(i + 1) % n];
            if (a.y > point.y) != (b.y > point.y) {
                let x = a.x + (point.y - a.y) * (b.x - a.x) / (b.y - a.y);
                if x > point.x {
                    inside = !inside;
                }
            }
        }
        inside
    })
}

/// 把一層的多邊形轉成螢幕座標的 shape。
fn push_layer(
    layer: &Layer,
    shapes: &mut Vec<Shape>,
    view: MapView,
    rect: Rect,
    colors: &[Color32],
    stroke: Stroke,
) {
    for (index, district) in layer.districts.iter().enumerate() {
        let color = colors.get(index).copied().unwrap_or(theme::SURFACE_VARIANT);
        for polygon in &district.polygons {
            let min = view.to_screen(polygon.bounds.min.to_vec2(), rect);
            let max = view.to_screen(polygon.bounds.max.to_vec2(), rect);
            if !Rect::from_min_max(min, max).intersects(rect) {
                continue;
            }

            let mut mesh = Mesh::default();
            mesh.vertices.reserve(polygon.vertices.len());
            for vertex in &polygon.vertices {
                mesh.colored_vertex(view.to_screen(*vertex, rect), color);
            }
            mesh.indices.reserve(polygon.triangles.len() * 3);
            for triangle in &polygon.triangles {
                mesh.indices.extend_from_slice(triangle);
            }
            shapes.push(Shape::Mesh(Arc::new(mesh)));

            if stroke.is_empty() {
                continue;
            }
            for ring in &polygon.rings {
                let points: Vec<Pos2> = ring.iter().map(|p| view.to_screen(*p, rect)).collect();
                shapes.push(Shape::Path(PathShape::closed_line(points, stroke)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 環的面積（shoelace）。
    ///
    /// 累加用 `f64` —— 座標在 110 上下，`f32` 只有 7 位有效數字，
    /// 叉積 `a.x * b.y - b.x * a.y` 會互相抵銷到只剩垃圾：
    /// 連江縣一個小島用 `f32` 算會得到 0.000244，實際是 0.0001905（差 28%）。
    ///
    /// 環裡可能會有「出去又折返」的退化線段（`a → b → a`）——
    /// 舊版地圖資料裡有 67 個環這樣。shoelace 會把往返的部分抵銷掉，
    /// 所以要先清掉再算，才是真的環面積。
    fn ring_area(ring: &[Vec2]) -> f64 {
        let cleaned = drop_spikes(ring);
        let n = cleaned.len();
        if n < 3 {
            return 0.0;
        }
        let mut sum = 0.0f64;
        for (i, &a) in cleaned.iter().enumerate() {
            let b = cleaned[(i + 1) % n];
            sum += f64::from(a.x) * f64::from(b.y) - f64::from(b.x) * f64::from(a.y);
        }
        sum.abs() * 0.5
    }

    /// 去掉 `a → b → a` 這種往返的退化線段。
    ///
    /// 與 [`crate::triangulate::push_ring`] 的清理邏輯一致 —— `polygon.rings`
    /// 存的是未清理的原始環，所以測試這邊要自己清。
    fn drop_spikes(ring: &[Vec2]) -> Vec<Vec2> {
        let mut out: Vec<Vec2> = ring.to_vec();
        loop {
            let n = out.len();
            if n < 3 {
                return out;
            }
            let mut removed = false;
            for i in 0..n {
                let a = out[i];
                let b = out[(i + 1) % n];
                let c = out[(i + 2) % n];
                if a == c && a != b {
                    // 由大到小移除，避免環狀索引下第二次 remove 越界。
                    let first = (i + 1) % n;
                    let second = (i + 2) % n;
                    let (hi, lo) = if first > second {
                        (first, second)
                    } else {
                        (second, first)
                    };
                    out.remove(hi);
                    out.remove(lo);
                    removed = true;
                    break;
                }
            }
            if !removed {
                return out;
            }
        }
    }

    fn mesh_area(polygon: &Polygon) -> f64 {
        polygon
            .triangles
            .iter()
            .map(|&[a, b, c]| {
                let (pa, pb, pc) = (
                    polygon.vertices[a as usize],
                    polygon.vertices[b as usize],
                    polygon.vertices[c as usize],
                );
                // 先減再乘 —— 用相對座標，避免大數相乘的抵銷。
                let (abx, aby) = (
                    f64::from(pb.x) - f64::from(pa.x),
                    f64::from(pb.y) - f64::from(pa.y),
                );
                let (acx, acy) = (
                    f64::from(pc.x) - f64::from(pa.x),
                    f64::from(pc.y) - f64::from(pa.y),
                );
                (abx * acy - aby * acx).abs() * 0.5
            })
            .sum()
    }

    #[test]
    fn loads_all_layers() {
        let map = Map::load().expect("底圖應該能載入");
        assert_eq!(map.counties.districts.len(), 22, "臺灣有 22 個縣市");
        assert_eq!(map.towns.districts.len(), 368, "368 個鄉鎮");
        assert!(!map.neighbors.districts.is_empty());
    }

    #[test]
    fn triangulation_covers_every_district() {
        let map = Map::load().expect("底圖應該能載入");
        for layer in [&map.counties, &map.towns, &map.neighbors] {
            for district in &layer.districts {
                for polygon in &district.polygons {
                    assert!(
                        !polygon.triangles.is_empty(),
                        "{} 有多邊形沒被三角化",
                        district.name
                    );
                }
            }
        }
    }

    #[test]
    fn triangulated_area_matches_ring_area() {
        let map = Map::load().expect("底圖應該能載入");

        // 容差以「座標精度」為基準，不是相對比例。
        //
        // 平面座標約 110，`f32` 在那裡的最小解析度是 7.6e-6；
        // 而最小的多邊形面積只有 4.75e-9 —— 面積比座標精度還小一千倍。
        // 對這種多邊形談相對誤差沒有意義（誤差上限可達 367%），
        // 所以改成：絕對誤差不得超過 `ulp × 周長`，再加一點橋接與去重的餘裕。
        let ulp = 8e-6_f64;
        let mut checked = 0;
        for layer in [&map.counties, &map.towns] {
            for district in &layer.districts {
                for polygon in &district.polygons {
                    let expected: f64 = polygon
                        .rings
                        .iter()
                        .enumerate()
                        .map(|(i, ring)| {
                            if i == 0 {
                                ring_area(ring)
                            } else {
                                -ring_area(ring)
                            }
                        })
                        .sum();
                    let actual = mesh_area(polygon);

                    let perimeter: f64 = polygon
                        .rings
                        .iter()
                        .map(|ring| {
                            let n = ring.len();
                            (0..n)
                                .map(|i| {
                                    let a = ring[i];
                                    let b = ring[(i + 1) % n];
                                    f64::from(a.x - b.x).abs() + f64::from(a.y - b.y).abs()
                                })
                                .sum::<f64>()
                        })
                        .sum();
                    let tolerance = ulp * perimeter + expected.abs() * 0.01 + 1e-12;

                    assert!(
                        (actual - expected).abs() <= tolerance,
                        "{} 的面積不符：環 {} vs 三角 {}（容差 {}）",
                        district.name,
                        expected,
                        actual,
                        tolerance
                    );
                    checked += 1;
                }
            }
        }
        assert!(checked > 400, "應該檢查到四百多個多邊形");
    }

    #[test]
    fn new_taipei_keeps_its_hole() {
        let map = Map::load().expect("底圖應該能載入");
        let district = map
            .counties
            .districts
            .iter()
            .find(|d| d.name == "新北市")
            .expect("應該有新北市");
        assert!(
            district.polygons.iter().any(|p| p.rings.len() > 1),
            "新北市應該有一個洞（臺北市）"
        );
    }

    #[test]
    fn county_names_are_loaded() {
        let map = Map::load().expect("底圖應該能載入");
        for name in ["臺北市", "新北市", "花蓮縣", "連江縣", "屏東縣"] {
            assert!(
                map.counties.districts.iter().any(|d| d.name == name),
                "缺少 {name}"
            );
        }
    }
}
