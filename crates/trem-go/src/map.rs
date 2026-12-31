//! 向量底圖 —— 內建的行政區與周邊國家邊界。
//!
//! 資料在編譯期用 `include_str!` 併進執行檔，執行期不打任何網路請求。
//! 啟動時把每個多邊形三角化一次（見 [`crate::triangulate`]），
//! 畫的時候只做「平面座標 → 螢幕座標」的轉換。

use crate::geo::{project, Feature, FeatureCollection, Geometry, MapView};
use crate::theme;
use crate::triangulate::triangulate;
use egui::{
    epaint::{PathShape, TessellationOptions, Tessellator},
    pos2, Color32, Mesh, Painter, Pos2, Rect, Shape, Stroke, Vec2,
};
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

/// 地形暈渲貼圖：離線由公開高程資料烘焙成 8 位元灰階 alpha（premultiplied RGBA）後以 zlib 壓縮。
///
/// 只覆蓋臺灣本島與澎湖一帶的經緯範圍，非陸地像素 alpha 為 0，疊上去不會影響海洋。
/// 尺寸刻意控制在 1024×1360（解碼後約 5.3 MiB、含 mipmap 約 7.1 MiB GPU 記憶體），
/// 並在使用者選「關閉」時完全不載入。
const HILLSHADE_ZLIB: &[u8] = include_bytes!("../assets/map/hillshade.rgba.zlib");
const HILLSHADE_W: usize = 1024;
const HILLSHADE_H: usize = 1360;
const HILLSHADE_LON_MIN: f64 = 119.15;
const HILLSHADE_LON_MAX: f64 = 122.08;
const HILLSHADE_LAT_MIN: f64 = 21.8362;
const HILLSHADE_LAT_MAX: f64 = 25.4038;

/// 一個三角化過的多邊形。
#[derive(Debug, Clone)]
pub struct Polygon {
    /// 平面座標的頂點（橋接洞時可能含重複點）。
    pub vertices: Vec<Vec2>,
    /// 三角形索引，指向 `vertices`。
    pub triangles: Vec<[u32; 3]>,
    /// 原始的環（第一個是外環，其餘是洞），命中測試用。
    pub rings: Vec<Vec<Vec2>>,
    /// 預先清理並選好最小轉角接縫的平面座標描邊折線（首尾同點，各長 n + 1）。
    ///
    /// 清理與接縫選擇都在平面座標做，跟視角無關，所以載入時算一次即可；
    /// 畫的時候只需線性投影到螢幕座標再三角化，不必每次重新清點與掃接縫。
    pub outlines: Vec<Vec<Vec2>>,
    /// 平面座標下的包圍盒。
    pub bounds: Rect,
}

/// 一個行政區 —— 可能由多個多邊形組成（例如連江縣的 19 個島）。
#[derive(Debug, Clone)]
pub struct District {
    pub name: String,
    /// 鄉鎮代碼（`tw_town.json` 的 feature id）；縣市層與沒有 id 的鄉鎮是 `None`。
    pub code: Option<u32>,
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
                    code: feature.id_u32(),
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
                id: None,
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
    let outlines: Vec<Vec<Vec2>> = all_rings.iter().filter_map(|r| outline_ring(r)).collect();

    Some(Polygon {
        vertices: triangulation.vertices,
        triangles: triangulation.triangles,
        bounds: bounds_of(all_rings.iter().map(|ring| bounds_of_ring(ring))),
        rings: all_rings,
        outlines,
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

/// 底圖的著色方式。
pub struct MapStyle<'a> {
    /// 各縣市的填色（長度需等於縣市數）。
    pub county_colors: &'a [Color32],
    /// 各鄉鎮的填色（長度需等於鄉鎮數）。
    pub town_colors: &'a [Color32],
    /// 各鄉鎮的邊框色；`None` 用預設的 [`theme::BORDER_TOWN`]。
    pub town_strokes: Option<&'a [Color32]>,
    /// 隱藏縣市層（EEW 時改顯示鄉鎮層）。
    pub hide_counties: bool,
    /// 不論縮放都顯示鄉鎮層。
    pub force_towns: bool,
    /// 地形暈渲強度倍率（0.0 = 關閉且不載入貼圖、0.62 = 標準、1.0 = 明顯）。
    pub hillshade_strength: f32,
}

/// 底圖填色快取的鍵 —— 著色版本或視角變了才重算填色網格。
#[derive(Debug, Clone, Copy, PartialEq)]
struct FillCacheKey {
    view: MapView,
    rect: Rect,
    revision: u64,
    hide_counties: bool,
    force_towns: bool,
}

/// 底圖描邊快取的鍵 —— 不含 `revision` 與 DPI 以外的填色參數：
/// RTS 心跳、報告清單或震度填色更新都不會改變行政區邊界線的幾何。
#[derive(Debug, Clone, Copy, PartialEq)]
struct StrokeCacheKey {
    view: MapView,
    rect: Rect,
    pixels_per_point: f32,
    hide_counties: bool,
    force_towns: bool,
}

/// 整張底圖。
pub struct Map {
    /// 周邊國家（中國、日本、韓國、北韓）。
    pub neighbors: Layer,
    /// 22 個縣市。
    pub counties: Layer,
    /// 368 個鄉鎮。
    pub towns: Layer,
    fill_key: Option<FillCacheKey>,
    stroke_key: Option<StrokeCacheKey>,
    /// 周邊國家填色固定，預建一次避免每次重建填色都重新配置。
    neighbor_colors: Vec<Color32>,
    /// 上一次描邊實際使用的鄉鎮邊框色（EEW 白框增減時才重建描邊，平時零配置比對）。
    stroke_town_colors: Option<Vec<Color32>>,
    fills: Vec<Shape>,
    strokes: Vec<Shape>,
    /// 延遲載入的地形暈渲貼圖；關閉設定時設回 `None` 以釋放顯示記憶體。
    hillshade_tex: Option<egui::TextureHandle>,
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
        let neighbor_colors = vec![theme::BACKGROUND_VARIANT; neighbors.districts.len()];

        Ok(Self {
            neighbors,
            counties,
            towns,
            fill_key: None,
            stroke_key: None,
            neighbor_colors,
            stroke_town_colors: None,
            fills: Vec::new(),
            strokes: Vec::new(),
            hillshade_tex: None,
        })
    }

    /// 畫底圖。
    ///
    /// `revision` 只要在填色改變時遞增即可：只會重算填色網格，描邊網格會繼續沿用，
    /// 除非視角、DPI、縣市層開關或鄉鎮邊框色也跟著改變。
    pub fn paint(
        &mut self,
        painter: &Painter,
        view: MapView,
        rect: Rect,
        revision: u64,
        style: &MapStyle<'_>,
    ) {
        self.update_cache(
            view,
            rect,
            painter.ctx().pixels_per_point(),
            revision,
            style,
        );
        // 快取的 shape 全部已三角化成 `Shape::Mesh`（內部 `Arc<Mesh>`），
        // 每幀只是複製幾個 `Arc` 指標再交給 egui 合併頂點，不再逐環三角化邊界線。
        // 順序：填色 → 地形暈渲 → 邊界線，讓山脈陰影不會蓋掉縣界與鄉鎮界。
        painter.extend(self.fills.iter().cloned());
        if style.hillshade_strength > 0.0 {
            self.paint_hillshade(painter, view, rect, style.hillshade_strength);
        } else if self.hillshade_tex.is_some() {
            self.hillshade_tex = None;
        }
        painter.extend(self.strokes.iter().cloned());
    }

    /// 填色與描邊各自獨立判斷快取是否過期，避免只改填色時連帶重三角化兩萬多個邊界頂點。
    fn update_cache(
        &mut self,
        view: MapView,
        rect: Rect,
        pixels_per_point: f32,
        revision: u64,
        style: &MapStyle<'_>,
    ) {
        let fill_key = FillCacheKey {
            view,
            rect,
            revision,
            hide_counties: style.hide_counties,
            force_towns: style.force_towns,
        };
        if self.fill_key != Some(fill_key) {
            self.rebuild_fills(fill_key, style);
            self.fill_key = Some(fill_key);
        }

        let towns_visible = style.force_towns || view.zoom >= TOWN_ZOOM_THRESHOLD;
        let active_town_strokes = if towns_visible {
            style.town_strokes
        } else {
            None
        };
        let stroke_key = StrokeCacheKey {
            view,
            rect,
            pixels_per_point,
            hide_counties: style.hide_counties,
            force_towns: style.force_towns,
        };
        if self.stroke_key != Some(stroke_key)
            || self.stroke_town_colors.as_deref() != active_town_strokes
        {
            self.rebuild_strokes(stroke_key, active_town_strokes, style);
            self.stroke_key = Some(stroke_key);
            self.stroke_town_colors = active_town_strokes.map(<[Color32]>::to_vec);
        }
    }

    /// 重建填色網格快取（純頂點投影與索引拼接，不做線條三角化，也不配置 `Tessellator`）。
    fn rebuild_fills(&mut self, key: FillCacheKey, style: &MapStyle<'_>) {
        self.fills.clear();
        push_fills_layer(
            &self.neighbors,
            &mut self.fills,
            key.view,
            key.rect,
            &self.neighbor_colors,
        );
        if !style.hide_counties {
            push_fills_layer(
                &self.counties,
                &mut self.fills,
                key.view,
                key.rect,
                style.county_colors,
            );
        }
        if style.force_towns || key.view.zoom >= TOWN_ZOOM_THRESHOLD {
            push_fills_layer(
                &self.towns,
                &mut self.fills,
                key.view,
                key.rect,
                style.town_colors,
            );
        }
    }

    /// 重建描邊網格快取（只在視角、DPI、層開關或鄉鎮邊框色改變時呼叫）。
    fn rebuild_strokes(
        &mut self,
        key: StrokeCacheKey,
        town_strokes: Option<&[Color32]>,
        style: &MapStyle<'_>,
    ) {
        self.strokes.clear();
        // 周邊國家只填色不描邊 —— 舊版也是這樣，而且省下四萬個點的線條。
        if !style.hide_counties {
            push_strokes_layer(
                &self.counties,
                &mut self.strokes,
                key.view,
                key.rect,
                Stroke::new(1.0, theme::BORDER),
                None,
                key.pixels_per_point,
            );
        }
        if style.force_towns || key.view.zoom >= TOWN_ZOOM_THRESHOLD {
            push_strokes_layer(
                &self.towns,
                &mut self.strokes,
                key.view,
                key.rect,
                Stroke::new(1.0, theme::BORDER_TOWN),
                town_strokes,
                key.pixels_per_point,
            );
        }
    }

    /// 疊上地形暈渲貼圖（只覆蓋陸地的半透明黑白陰影，不影響海洋）。
    fn paint_hillshade(&mut self, painter: &Painter, view: MapView, rect: Rect, strength: f32) {
        if let Some(texture) = self.hillshade_texture(painter.ctx()) {
            // 貼圖本身已是最大強度，縮小時用頂點顏色的灰階值等比例縮放顏色與 alpha，
            // 不必為不同檔位另存貼圖或重建紋理。
            let gray = (strength.clamp(0.0, 1.0) * 255.0).round() as u8;
            let tint = Color32::from_rgba_premultiplied(gray, gray, gray, gray);
            let corners = [
                (
                    project(HILLSHADE_LON_MIN, HILLSHADE_LAT_MAX),
                    pos2(0.0, 0.0),
                ),
                (
                    project(HILLSHADE_LON_MAX, HILLSHADE_LAT_MAX),
                    pos2(1.0, 0.0),
                ),
                (
                    project(HILLSHADE_LON_MAX, HILLSHADE_LAT_MIN),
                    pos2(1.0, 1.0),
                ),
                (
                    project(HILLSHADE_LON_MIN, HILLSHADE_LAT_MIN),
                    pos2(0.0, 1.0),
                ),
            ];
            let mut mesh = Mesh::with_texture(texture.id());
            for (plane, uv) in corners {
                mesh.vertices.push(egui::epaint::Vertex {
                    pos: view.to_screen(plane, rect),
                    uv,
                    color: tint,
                });
            }
            mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
            painter.add(Shape::Mesh(Arc::new(mesh)));
        }
    }

    /// 第一次需要時才解壓並上傳貼圖（含 mipmap，縮小看全台時不會產生摩爾紋）。
    fn hillshade_texture(&mut self, ctx: &egui::Context) -> Option<egui::TextureHandle> {
        if self.hillshade_tex.is_none() {
            use std::io::Read;
            let mut rgba = Vec::with_capacity(HILLSHADE_W * HILLSHADE_H * 4);
            flate2::read::ZlibDecoder::new(HILLSHADE_ZLIB)
                .read_to_end(&mut rgba)
                .ok()?;
            if rgba.len() != HILLSHADE_W * HILLSHADE_H * 4 {
                return None;
            }
            let image =
                egui::ColorImage::from_rgba_premultiplied([HILLSHADE_W, HILLSHADE_H], &rgba);
            let options = egui::TextureOptions {
                mipmap_mode: Some(egui::TextureFilter::Linear),
                ..egui::TextureOptions::LINEAR
            };
            self.hillshade_tex = Some(ctx.load_texture("tw-terrain-hillshade", image, options));
        }
        self.hillshade_tex.clone()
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

/// 清掉環裡的退化點：相鄰重複、首尾重複、往返線段（`a → b → a`）——
/// 與 `triangulate::push_ring` 的清理邏輯一致。
fn clean_ring(ring: &[Vec2]) -> Vec<Vec2> {
    let mut out: Vec<Vec2> = Vec::with_capacity(ring.len());
    for point in ring {
        if out.last() == Some(point) {
            continue;
        }
        out.push(*point);
    }
    while out.len() > 1 && out.first() == out.last() {
        out.pop();
    }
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

/// 把一個環轉成描邊用的平面座標開放折線（首尾同一個點）。
///
/// 不用 `PathShape::closed_line`：epaint 的封閉路徑對銳角用不截斷的 miter join，
/// 遇到近 180° 折返的頂點（例如澎湖縣幾個細長小島）會把接角拉成無限長的尖刺。
/// 開放路徑在銳角會把接角切掉，不會爆開；接縫放在轉角最小的頂點，
/// 讓頭尾兩端的法線幾乎一致，看不出缺口。平面投影是正比例的，縮放平移後接縫依然正確。
fn outline_ring(ring: &[Vec2]) -> Option<Vec<Vec2>> {
    let cleaned = clean_ring(ring);
    let n = cleaned.len();
    if n < 3 {
        return None;
    }
    let mut seam = 0;
    let mut straightest = f32::INFINITY;
    for i in 0..n {
        let prev = cleaned[(i + n - 1) % n];
        let cur = cleaned[i];
        let next = cleaned[(i + 1) % n];
        let incoming = (cur - prev).normalized();
        let outgoing = (next - cur).normalized();
        // 1 - dot：0 代表完全直線，越小轉角越平。
        let turn = 1.0 - incoming.dot(outgoing);
        if turn < straightest {
            straightest = turn;
            seam = i;
        }
    }
    let mut points: Vec<Vec2> = Vec::with_capacity(n + 1);
    for k in 0..n {
        points.push(cleaned[(seam + k) % n]);
    }
    points.push(points[0]);
    Some(points)
}

/// 把一層在畫面範圍內的多邊形填色轉成螢幕座標並拼成一個 `Mesh`。
fn push_fills_layer(
    layer: &Layer,
    fills: &mut Vec<Shape>,
    view: MapView,
    rect: Rect,
    colors: &[Color32],
) {
    let mut fill_mesh = Mesh::default();
    for (index, district) in layer.districts.iter().enumerate() {
        let color = colors.get(index).copied().unwrap_or(theme::SURFACE_VARIANT);
        for polygon in &district.polygons {
            let min = view.to_screen(polygon.bounds.min.to_vec2(), rect);
            let max = view.to_screen(polygon.bounds.max.to_vec2(), rect);
            if !Rect::from_min_max(min, max).expand(4.0).intersects(rect) {
                continue;
            }

            let base = fill_mesh.vertices.len() as u32;
            fill_mesh.vertices.reserve(polygon.vertices.len());
            for vertex in &polygon.vertices {
                fill_mesh.colored_vertex(view.to_screen(*vertex, rect), color);
            }
            fill_mesh.indices.reserve(polygon.triangles.len() * 3);
            for triangle in &polygon.triangles {
                fill_mesh.indices.extend(triangle.iter().map(|&i| base + i));
            }
        }
    }
    if !fill_mesh.is_empty() {
        fills.push(Shape::Mesh(Arc::new(fill_mesh)));
    }
}

/// 把一層在畫面範圍內的多邊形描邊折線用 `Tessellator` 預先三角化成一個 `Mesh` 存進快取。
///
/// 之後每一幀都不用再跑折線 miter／圓角三角化，也不會有幾百個小 `Shape` 需要逐一處理。
fn push_strokes_layer(
    layer: &Layer,
    strokes: &mut Vec<Shape>,
    view: MapView,
    rect: Rect,
    stroke: Stroke,
    stroke_colors: Option<&[Color32]>,
    pixels_per_point: f32,
) {
    let mut stroke_mesh = Mesh::default();
    let mut tessellator = Tessellator::new(
        pixels_per_point,
        TessellationOptions::default(),
        [1, 1],
        Vec::new(),
    );

    for (index, district) in layer.districts.iter().enumerate() {
        // 每區不同的邊框色（EEW 時 CWA 公布的區域用白框）。
        let district_stroke = match stroke_colors {
            Some(list) => Stroke::new(1.0, list.get(index).copied().unwrap_or(theme::BORDER_TOWN)),
            None => stroke,
        };
        if district_stroke.is_empty() {
            continue;
        }
        for polygon in &district.polygons {
            let min = view.to_screen(polygon.bounds.min.to_vec2(), rect);
            let max = view.to_screen(polygon.bounds.max.to_vec2(), rect);
            if !Rect::from_min_max(min, max).expand(4.0).intersects(rect) {
                continue;
            }

            for outline in &polygon.outlines {
                let points: Vec<Pos2> = outline.iter().map(|&p| view.to_screen(p, rect)).collect();
                tessellator.tessellate_shape(
                    Shape::Path(PathShape::line(points, district_stroke)),
                    &mut stroke_mesh,
                );
            }
        }
    }

    if !stroke_mesh.is_empty() {
        strokes.push(Shape::Mesh(Arc::new(stroke_mesh)));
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
    ///
    /// 注意：這個面積對**自相交**的環沒有意義（正負號會把重疊的兩個瓣
    /// 互相抵銷），呼叫端要先確認 `self_intersects` 為假。
    fn ring_area(ring: &[Vec2]) -> f64 {
        let cleaned = clean_ring(ring);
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

    /// 三點的有號轉向（`f64`，理由同 `triangulate::cross`）。
    fn orient(a: Vec2, b: Vec2, c: Vec2) -> f64 {
        (f64::from(b.x) - f64::from(a.x)) * (f64::from(c.y) - f64::from(a.y))
            - (f64::from(b.y) - f64::from(a.y)) * (f64::from(c.x) - f64::from(a.x))
    }

    /// 點是否落在線段 `a → b` 的包圍盒裡（已知共線時用）。
    fn on_segment(a: Vec2, b: Vec2, p: Vec2) -> bool {
        (a.x.min(b.x)..=a.x.max(b.x)).contains(&p.x) && (a.y.min(b.y)..=a.y.max(b.y)).contains(&p.y)
    }

    /// 兩條線段是否相交（含端點碰在另一條邊上的情況）。
    fn segments_cross(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> bool {
        let o1 = orient(a, b, c);
        let o2 = orient(a, b, d);
        let o3 = orient(c, d, a);
        let o4 = orient(c, d, b);
        if o1 != 0.0 && o2 != 0.0 && o3 != 0.0 && o4 != 0.0 {
            // 兩端點分居直線兩側，且另一條也一樣 → 真的交叉。
            return (o1 > 0.0) != (o2 > 0.0) && (o3 > 0.0) != (o4 > 0.0);
        }
        // 有端點正好落在另一條的直線上：看它是否落在線段內。
        (o1 == 0.0 && on_segment(a, b, c))
            || (o2 == 0.0 && on_segment(a, b, d))
            || (o3 == 0.0 && on_segment(c, d, a))
            || (o4 == 0.0 && on_segment(c, d, b))
    }

    /// 環是否自相交 —— 任兩條不相鄰的邊有交點就算。
    ///
    /// 自相交的環用 shoelace 算面積沒有意義：重疊的兩個瓣正負相消，
    /// 而三角化是每塊各自取絕對值。整份地圖資料只有莒光鄉一個 4 點的小島
    /// 這樣（原始資料裡頂點 B 就落在 D→A 上，投影成 `f32` 後偏離 0.5 個
    /// y-ulp 變成一個蝴蝶結）。呼叫端要跳過它，並把數量釘住。
    fn self_intersects(ring: &[Vec2]) -> bool {
        let n = ring.len();
        if n < 4 {
            return false;
        }
        for i in 0..n {
            let a = ring[i];
            let b = ring[(i + 1) % n];
            // 先用包圍盒刷掉大部分不可能相交的邊對。
            let (min_x, max_x) = (a.x.min(b.x), a.x.max(b.x));
            let (min_y, max_y) = (a.y.min(b.y), a.y.max(b.y));
            for j in (i + 2)..n {
                if i == 0 && j == n - 1 {
                    // 首尾兩條邊共用頂點，不算相交。
                    continue;
                }
                let c = ring[j];
                let d = ring[(j + 1) % n];
                if c.x.max(d.x) < min_x
                    || c.x.min(d.x) > max_x
                    || c.y.max(d.y) < min_y
                    || c.y.min(d.y) > max_y
                {
                    continue;
                }
                if segments_cross(a, b, c, d) {
                    return true;
                }
            }
        }
        false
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
        let mut skipped = 0;
        for layer in [&map.counties, &map.towns] {
            for district in &layer.districts {
                for polygon in &district.polygons {
                    // 自相交的環沒有「面積」可言：shoelace 會把重疊的兩瓣
                    // 正負相消，三角化卻各自取絕對值。跳過，但把數量釘住。
                    if polygon
                        .rings
                        .iter()
                        .any(|ring| self_intersects(&clean_ring(ring)))
                    {
                        skipped += 1;
                        continue;
                    }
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
        assert_eq!(
            skipped, 1,
            "資料裡應該只有莒光鄉一個自相交的環（多了代表新資料有壞環，少了代表資料被修好了）"
        );
        assert!(checked > 400, "應該檢查到四百多個多邊形");
    }

    #[test]
    fn spots_a_self_intersecting_ring() {
        let square = [
            Vec2::new(0.0, 0.0),
            Vec2::new(2.0, 0.0),
            Vec2::new(2.0, 2.0),
            Vec2::new(0.0, 2.0),
        ];
        assert!(!self_intersects(&square), "正方形不該被當成自相交");
        // 蝴蝶結：A → B 與 C → D 在中心交叉。
        let bowtie = [
            Vec2::new(0.0, 0.0),
            Vec2::new(2.0, 2.0),
            Vec2::new(2.0, 0.0),
            Vec2::new(0.0, 2.0),
        ];
        assert!(self_intersects(&bowtie), "蝴蝶結應該被認出自相交");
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

    #[test]
    fn towns_carry_their_codes() {
        let map = Map::load().expect("底圖應該能載入");
        let with_code = map
            .towns
            .districts
            .iter()
            .filter(|district| district.code.is_some())
            .count();
        assert_eq!(
            with_code, 367,
            "368 個鄉鎮中 367 個有代碼（新竹市北區的 id 是 undefined）"
        );
        let hualien = map
            .towns
            .districts
            .iter()
            .find(|district| district.name == "花蓮市")
            .expect("應該有花蓮市");
        assert_eq!(hualien.code, Some(970), "花蓮市的鄉鎮代碼是 970");
        // 縣市層沒有 id。
        assert!(map.counties.districts.iter().all(|d| d.code.is_none()));
    }

    /// 描邊不能出現尖刺：以前 `PathShape::closed_line` 在澎湖縣兩個近 180° 折返的
    /// 小島頂點會把接角拉到數百像素外，地圖上澎湖附近就多出幾條不知哪來的白線。
    #[test]
    fn outlines_never_spike_at_sharp_vertices() {
        let map = Map::load().expect("底圖應該能載入");
        let view = MapView {
            center: project(119.65, 23.70),
            zoom: 300.0,
        };
        let rect = Rect::from_min_size(pos2(0.0, 0.0), Vec2::new(800.0, 800.0));
        let mut tessellator =
            Tessellator::new(1.0, TessellationOptions::default(), [1, 1], Vec::new());
        let mut checked = 0;
        for layer in [&map.counties, &map.towns] {
            for district in &layer.districts {
                for polygon in &district.polygons {
                    let min = view.to_screen(polygon.bounds.min.to_vec2(), rect);
                    let max = view.to_screen(polygon.bounds.max.to_vec2(), rect);
                    let allowed = Rect::from_min_max(min, max).expand(4.0);
                    for outline in &polygon.outlines {
                        let points: Vec<Pos2> =
                            outline.iter().map(|&p| view.to_screen(p, rect)).collect();
                        assert_eq!(points.first(), points.last(), "描邊折線應首尾同點");
                        let mut mesh = Mesh::default();
                        tessellator.tessellate_shape(
                            Shape::Path(PathShape::line(points, Stroke::new(1.0, Color32::WHITE))),
                            &mut mesh,
                        );
                        for vertex in &mesh.vertices {
                            assert!(
                                allowed.contains(vertex.pos),
                                "{} 的邊界出現超出範圍的頂點 {:?}（允許 {:?}）",
                                district.name,
                                vertex.pos,
                                allowed
                            );
                        }
                        checked += 1;
                    }
                }
            }
        }
        assert!(checked > 400, "應該檢查到四百多個環");
    }

    #[test]
    fn cached_base_map_is_pretessellated_meshes() {
        let mut map = Map::load().expect("底圖載入");
        let view = MapView::taiwan();
        let rect = Rect::from_min_size(pos2(0.0, 0.0), Vec2::new(1280.0, 720.0));
        let county_colors = vec![theme::SURFACE_VARIANT; map.counties.districts.len()];
        let town_colors = vec![theme::SURFACE_VARIANT; map.towns.districts.len()];
        let style = MapStyle {
            county_colors: &county_colors,
            town_colors: &town_colors,
            town_strokes: None,
            hide_counties: false,
            force_towns: true,
            hillshade_strength: 0.0,
        };
        map.update_cache(view, rect, 1.0, 0, &style);

        // 只剩少數合併好的網格，且全部是可直接畫的三角形 Mesh（無每幀重算的 Path）。
        let total = map.fills.len() + map.strokes.len();
        assert!(total <= 5, "預期最多五個網格，實際 {total}");
        assert!(map.fills.iter().all(|s| matches!(s, Shape::Mesh(_))));
        assert!(map.strokes.iter().all(|s| matches!(s, Shape::Mesh(_))));
        for shape in map.fills.iter().chain(map.strokes.iter()) {
            if let Shape::Mesh(mesh) = shape {
                assert!(mesh.is_valid());
            }
        }
        // 確保描邊也有真的被三角化成線條三角形（不只填色網格）。
        assert!(
            map.strokes
                .iter()
                .any(|s| matches!(s, Shape::Mesh(m) if m.vertices.len() > 20_000)),
            "描邊應該已經三角化成大量頂點"
        );
    }

    /// 填色版本（revision）或鄉鎮填色改變時，描邊網格應原封不動沿用（不重三角化）；
    /// 只有視角、縣市層開關或鄉鎮邊框色（EEW 白框）改變時才重建描邊。
    #[test]
    fn map_stroke_cache_survives_revision_bumps() {
        fn assert_meshes_state(before: &[Shape], after: &[Shape], reused: bool, label: &str) {
            let collect_meshes = |shapes: &[Shape]| {
                shapes
                    .iter()
                    .map(|s| match s {
                        Shape::Mesh(m) => Arc::clone(m),
                        other => panic!("{label}：預期 Mesh，實際 {other:?}"),
                    })
                    .collect::<Vec<_>>()
            };
            let old = collect_meshes(before);
            let new = collect_meshes(after);
            if reused {
                assert_eq!(new.len(), old.len(), "{label}：沿用時網格數量不變");
            }
            for mesh in &new {
                let is_old = old.iter().any(|m| Arc::ptr_eq(m, mesh));
                assert_eq!(is_old, reused, "{label}：網格 Arc 是否沿用與預期不符");
            }
        }

        let mut map = Map::load().expect("底圖載入");
        let view = MapView::taiwan();
        let rect = Rect::from_min_size(pos2(0.0, 0.0), Vec2::new(1280.0, 720.0));
        let county_colors = vec![theme::SURFACE_VARIANT; map.counties.districts.len()];
        let town_colors = vec![theme::SURFACE_VARIANT; map.towns.districts.len()];
        let town_strokes = vec![theme::TOWN_OUTLINE; map.towns.districts.len()];
        let mut style = MapStyle {
            county_colors: &county_colors,
            town_colors: &town_colors,
            town_strokes: None,
            hide_counties: false,
            force_towns: true,
            hillshade_strength: 0.0,
        };
        map.update_cache(view, rect, 1.0, 0, &style);

        // 只改 revision（例如 RTS 或震度覆蓋到期）：描邊 Arc 必須完全不變，填色重建。
        let fills_before = map.fills.clone();
        let strokes_before = map.strokes.clone();
        map.update_cache(view, rect, 1.0, 1, &style);
        assert_meshes_state(&strokes_before, &map.strokes, true, "只改填色");
        assert_meshes_state(&fills_before, &map.fills, false, "只改填色");

        // 只有鄉鎮邊框色出現（EEW 白框）時：描邊重建，填色沿用。
        let fills_before = map.fills.clone();
        let strokes_before = map.strokes.clone();
        style.town_strokes = Some(&town_strokes);
        map.update_cache(view, rect, 1.0, 1, &style);
        assert_meshes_state(&strokes_before, &map.strokes, false, "新增鄉鎮邊框色");
        assert_meshes_state(&fills_before, &map.fills, true, "新增鄉鎮邊框色");

        // 鄉鎮邊框色內容微調（某鄉鎮變白框）：描邊重建。
        let strokes_before = map.strokes.clone();
        let mut town_strokes_white = town_strokes.clone();
        town_strokes_white[3] = theme::TEXT;
        style.town_strokes = Some(&town_strokes_white);
        map.update_cache(view, rect, 1.0, 1, &style);
        assert_meshes_state(&strokes_before, &map.strokes, false, "白框範圍改變");

        // 重複傳入相同的鄉鎮邊框色：內容沒變，描邊與填色都不重建。
        let fills_before = map.fills.clone();
        let strokes_before = map.strokes.clone();
        map.update_cache(view, rect, 1.0, 1, &style);
        assert_meshes_state(&strokes_before, &map.strokes, true, "重複相同邊框色");
        assert_meshes_state(&fills_before, &map.fills, true, "重複相同邊框色");

        // 視角改變（縮放或平移）：填色與描邊都重建。
        let fills_before = map.fills.clone();
        let strokes_before = map.strokes.clone();
        let zoomed = MapView {
            center: view.center,
            zoom: view.zoom * 1.2,
        };
        map.update_cache(zoomed, rect, 1.0, 1, &style);
        assert_meshes_state(&strokes_before, &map.strokes, false, "縮放改變");
        assert_meshes_state(&fills_before, &map.fills, false, "縮放改變");

        // 縣市層開關切換（例如進入 EEW hide_counties）：兩者都重建（網格個數也隨之改變）。
        let fills_before = map.fills.clone();
        let strokes_before = map.strokes.clone();
        style.hide_counties = true;
        map.update_cache(zoomed, rect, 1.0, 1, &style);
        assert_meshes_state(&strokes_before, &map.strokes, false, "切換縣市層開關");
        assert_meshes_state(&fills_before, &map.fills, false, "切換縣市層開關");
    }

    /// 地形暈渲貼圖資產：壓縮檔必須能解出預期尺寸的 RGBA，且四角海上透明、陸地有陰影。
    #[test]
    fn hillshade_asset_matches_size_and_alpha() {
        use std::io::Read;
        let mut rgba = Vec::new();
        flate2::read::ZlibDecoder::new(HILLSHADE_ZLIB)
            .read_to_end(&mut rgba)
            .expect("地形暈渲貼圖解壓");
        assert_eq!(rgba.len(), HILLSHADE_W * HILLSHADE_H * 4);
        for (x, y) in [
            (0, 0),
            (HILLSHADE_W - 1, 0),
            (0, HILLSHADE_H - 1),
            (HILLSHADE_W - 1, HILLSHADE_H - 1),
        ] {
            assert_eq!(
                rgba[(y * HILLSHADE_W + x) * 4 + 3],
                0,
                "四角皆為海上應全透明"
            );
        }
        let non_zero = rgba.iter().skip(3).step_by(4).filter(|&&a| a > 0).count();
        assert!(
            non_zero > HILLSHADE_W * HILLSHADE_H / 10,
            "陸地上應有地形陰影（目前非透明像素 {non_zero}）"
        );
    }
}
