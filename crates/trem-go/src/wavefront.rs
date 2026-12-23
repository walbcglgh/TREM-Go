//! 地圖上的 EEW 疊層 —— P/S 波前圓、S 波漸層與震央叉叉。
//!
//! 波前圓用球面大圓公式取點（與 TREM-Lite `createCircleFeature` 相同），
//! 再投影到我們的地圖平面上 —— 所以在等距圓柱投影下仍是真正的大圓。
//! S 波的徑向漸層（0% 1%、50% 5%、100% 20%）用同心環帶的頂點色插值畫出來，
//! 對應舊版 SVG 的 `radialGradient`。

use crate::eew::{ActiveEew, Status};
use crate::geo::{project, MapView};
use crate::theme;
use crate::travel::WaveDistance;
use egui::{Color32, Mesh, Painter, Pos2, Rect, Shape, Stroke};
use std::sync::Arc;

/// 地球半徑（公里）—— 與 TREM 系列一致。
const EARTH_RADIUS_KM: f64 = 6371.008;
/// 波前圓的取樣點數。
const CIRCLE_STEPS: usize = 96;
/// S 波漸層的取樣點數。
const FILL_STEPS: usize = 48;

fn wave_color(status: Status) -> Color32 {
    if status == Status::Alert {
        theme::WAVE_S_ALERT
    } else {
        theme::WAVE_S_WARN
    }
}

/// S 波漸層的填色（畫在底圖之前，海面上才看得到）。
pub fn paint_s_fill(
    painter: &Painter,
    eew: &ActiveEew,
    wave: &WaveDistance,
    view: MapView,
    rect: Rect,
) {
    paint_s_fill_at(painter, eew.lat, eew.lon, eew.status, wave, view, rect);
}

/// 同 [`paint_s_fill`]，但接受任意震源座標 —— RTS 自己追蹤到的地震也用得上。
pub fn paint_s_fill_at(
    painter: &Painter,
    lat: f64,
    lon: f64,
    status: Status,
    wave: &WaveDistance,
    view: MapView,
    rect: Rect,
) {
    if status == Status::Cancel || wave.s <= 0.0 {
        return;
    }
    let color = wave_color(status);
    let center = view.to_screen(project(lon, lat), rect);
    let inner = ring_points(lat, lon, wave.s * 0.5, view, rect, FILL_STEPS);
    let outer = ring_points(lat, lon, wave.s, view, rect, FILL_STEPS);

    // 舊版 radialGradient：0% → 1%、50% → 5%、100% → 20% 透明度。
    let alpha = |fraction: f32| -> Color32 {
        let a = if fraction <= 0.5 {
            0.01 + (0.05 - 0.01) * (fraction / 0.5)
        } else {
            0.05 + (0.20 - 0.05) * ((fraction - 0.5) / 0.5)
        };
        Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), (a * 255.0).round() as u8)
    };

    let mut mesh = Mesh::default();
    let center_index = mesh.vertices.len() as u32;
    mesh.colored_vertex(center, alpha(0.0));
    let inner_start = mesh.vertices.len() as u32;
    for point in &inner {
        mesh.colored_vertex(*point, alpha(0.5));
    }
    let outer_start = mesh.vertices.len() as u32;
    for point in &outer {
        mesh.colored_vertex(*point, alpha(1.0));
    }

    let steps = FILL_STEPS as u32;
    for i in 0..steps {
        let next = (i + 1) % steps;
        // 中心 → 內環。
        mesh.indices
            .extend_from_slice(&[center_index, inner_start + i, inner_start + next]);
        // 內環 → 外環（兩個三角形）。
        mesh.indices
            .extend_from_slice(&[inner_start + i, outer_start + i, outer_start + next]);
        mesh.indices
            .extend_from_slice(&[inner_start + i, outer_start + next, inner_start + next]);
    }
    painter.add(Shape::Mesh(Arc::new(mesh)));
}

/// P 波與 S 波的圓形描邊（畫在底圖之後）。
pub fn paint_rings(
    painter: &Painter,
    eew: &ActiveEew,
    wave: &WaveDistance,
    view: MapView,
    rect: Rect,
) {
    paint_rings_at(painter, eew.lat, eew.lon, eew.status, wave, view, rect);
}

/// 同 [`paint_rings`]，但接受任意震源座標。
pub fn paint_rings_at(
    painter: &Painter,
    lat: f64,
    lon: f64,
    status: Status,
    wave: &WaveDistance,
    view: MapView,
    rect: Rect,
) {
    if status == Status::Cancel {
        return;
    }
    if wave.p > 0.0 {
        let points = ring_points(lat, lon, wave.p, view, rect, CIRCLE_STEPS);
        painter.add(Shape::closed_line(points, Stroke::new(2.0, theme::WAVE_P)));
    }
    if wave.s > 0.0 {
        let points = ring_points(lat, lon, wave.s, view, rect, CIRCLE_STEPS);
        painter.add(Shape::closed_line(
            points,
            Stroke::new(2.0, wave_color(status)),
        ));
    }
}

/// 只畫 S 波前圓，自訂顏色與透明度 —— RTS 地震的替代波前用。
///
/// 畫成虛線：這種地震是測站推估出來的，不是官方預警；虛線可避免被誤認成
/// 預警的實線波前圓。
#[allow(clippy::too_many_arguments)]
pub fn paint_s_ring_dashed(
    painter: &Painter,
    lat: f64,
    lon: f64,
    wave: &WaveDistance,
    view: MapView,
    rect: Rect,
    color: Color32,
    opacity: f32,
) {
    if wave.s <= 0.0 {
        return;
    }
    let points = ring_points(lat, lon, wave.s, view, rect, CIRCLE_STEPS);
    let color = Color32::from_rgba_unmultiplied(
        color.r(),
        color.g(),
        color.b(),
        (opacity.clamp(0.0, 1.0) * 255.0).round() as u8,
    );
    let stroke = Stroke::new(2.0, color);
    // 一圈約 14 段虛線：每 7 個取樣點畫 5 點（4 段線）、空 3 段。
    const DASH_POINTS: usize = 5;
    const DASH_PERIOD: usize = 7;
    let count = points.len();
    for start in (0..count).step_by(DASH_PERIOD) {
        let dash: Vec<Pos2> = (0..DASH_POINTS)
            .map(|offset| points[(start + offset) % count])
            .collect();
        painter.add(Shape::line(dash, stroke));
    }
}

/// 震央的叉叉 —— 紅叉加深色描邊，在亮底或暗底上都清楚。
pub fn paint_cross(painter: &Painter, eew: &ActiveEew, view: MapView, rect: Rect, visible: bool) {
    let (outline, inner) = if eew.status == Status::Cancel {
        (theme::BACKGROUND, theme::MUTED)
    } else {
        (theme::BACKGROUND, theme::WAVE_S_ALERT)
    };
    paint_cross_at(
        painter, eew.lat, eew.lon, view, rect, visible, outline, inner,
    );
}

/// 任意座標的叉叉（地震報告的震央用）。
#[allow(clippy::too_many_arguments)]
pub fn paint_cross_at(
    painter: &Painter,
    lat: f64,
    lon: f64,
    view: MapView,
    rect: Rect,
    visible: bool,
    outline: Color32,
    inner: Color32,
) {
    if !visible {
        return;
    }
    let center = view.to_screen(project(lon, lat), rect);
    if !rect.expand(64.0).contains(center) {
        return;
    }
    let scale = (view.zoom / 190.0).sqrt();
    let size = (24.0 * scale).clamp(16.0, 56.0);
    let half = size * 0.36;
    let a = Pos2::new(center.x - half, center.y - half);
    let b = Pos2::new(center.x + half, center.y + half);
    let c = Pos2::new(center.x + half, center.y - half);
    let d = Pos2::new(center.x - half, center.y + half);
    let width = (size * 0.26).clamp(3.0, 10.0);
    // 描邊只比紅線寬一點點，收成乾淨的深色鍵邊，不再露出白邊。
    painter.line_segment([a, b], Stroke::new(width + 2.4, outline));
    painter.line_segment([c, d], Stroke::new(width + 2.4, outline));
    painter.line_segment([a, b], Stroke::new(width, inner));
    painter.line_segment([c, d], Stroke::new(width, inner));
}

/// 大圓上的一點：從 `(lat, lon)` 出發、走 `radius_km`、方位角 `bearing`（弧度）。
///
/// 回傳 `(緯度, 經度)`（度）。與 TREM-Lite `createCircleFeature` 的球面公式相同。
pub(crate) fn destination(lat: f64, lon: f64, radius_km: f64, bearing: f64) -> (f64, f64) {
    let delta = radius_km / EARTH_RADIUS_KM;
    let phi1 = lat.to_radians();
    let lambda1 = lon.to_radians();
    let (sin_phi1, cos_phi1) = phi1.sin_cos();
    let (sin_delta, cos_delta) = delta.sin_cos();
    let (sin_bearing, cos_bearing) = bearing.sin_cos();
    let sin_phi2 = (sin_phi1 * cos_delta + cos_phi1 * sin_delta * cos_bearing).clamp(-1.0, 1.0);
    let phi2 = sin_phi2.asin();
    let lambda2 =
        lambda1 + (sin_bearing * sin_delta * cos_phi1).atan2(cos_delta - sin_phi1 * sin_phi2);
    (phi2.to_degrees(), lambda2.to_degrees())
}

/// 以 `(lat, lon)` 為心、`radius_km` 為半徑的圓在螢幕上的取樣點。
fn ring_points(
    lat: f64,
    lon: f64,
    radius_km: f64,
    view: MapView,
    rect: Rect,
    steps: usize,
) -> Vec<Pos2> {
    (0..steps)
        .map(|index| {
            let bearing = index as f64 * std::f64::consts::TAU / steps as f64;
            let (point_lat, point_lon) = destination(lat, lon, radius_km, bearing);
            view.to_screen(project(point_lon, point_lat), rect)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destination_goes_north_and_east() {
        // 往北 111.195 公里 ≈ 緯度 +1 度。
        let (lat, lon) = destination(23.5, 121.0, 111.195, 0.0);
        assert!((lat - 24.5).abs() < 1e-3, "北邊的緯度 {lat}");
        assert!((lon - 121.0).abs() < 1e-6, "往北經度不變 {lon}");

        // 往東 111.195 公里在緯度 23.5 約經度 +1.085 度（除以 cos）。
        // 大圓往東會略往赤道彎，緯度掉約 0.004 度。
        let (lat, lon) = destination(23.5, 121.0, 111.195, std::f64::consts::FRAC_PI_2);
        assert!((lat - 23.5).abs() < 0.01, "東邊的緯度 {lat}");
        let expected = 1.0 / 23.5_f64.to_radians().cos();
        assert!((lon - 121.0 - expected).abs() < 1e-2, "往東經度 {lon}");

        // 半徑為零就是同一個點。
        let (lat, lon) = destination(23.5, 121.0, 0.0, 1.0);
        assert!((lat - 23.5).abs() < 1e-9 && (lon - 121.0).abs() < 1e-9);
    }

    #[test]
    fn ring_points_are_evenly_spaced() {
        let rect = Rect::from_min_size(Pos2::new(0.0, 0.0), egui::Vec2::new(1280.0, 720.0));
        let view = MapView::taiwan();
        let points = ring_points(23.5, 121.0, 50.0, view, rect, 96);
        assert_eq!(points.len(), 96);
        let center = view.to_screen(project(121.0, 23.5), rect);
        let distances: Vec<f32> = points.iter().map(|p| p.distance(center)).collect();
        let min = distances.iter().cloned().fold(f32::INFINITY, f32::min);
        let max = distances.iter().cloned().fold(0.0_f32, f32::max);
        assert!(min > 10.0, "圓半徑不該是零：{min}");
        assert!(
            (max - min) / max < 0.05,
            "圓上的點到圓心距離要差不多：{min} vs {max}"
        );
    }
}
