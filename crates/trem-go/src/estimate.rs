//! 震央距離、預估震度與所在地波抵達時間。
//!
//! 公式逐行對齊 TREM-Tauri 舊版的 `scripts/helper/utils.ts`：
//! 大圓距離用球面餘弦定律、衰減用 Atkinson 式（PGA）與速度式（PGV）兩段、
//! P/S 走時用兩層速度模型（`speedModel`）。這樣算出來的數字才會與舊版一致。

use crate::geo::RegionTown;
use std::collections::HashMap;
use trem_core::intensity::level_from_float;

/// 地球半徑（公里）—— 與 TREM 系列一致。
const EARTH_RADIUS_KM: f64 = 6371.008;

/// 兩點間的大圓距離（公里）。
///
/// 球面餘弦定律。`cos` 夾在 1 以下 —— 同一點的雜訊可能讓它略大於 1，
/// 那時 `acos` 會變 NaN。
pub fn distance_km(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let (phi1, phi2) = (lat1.to_radians(), lat2.to_radians());
    let d_lambda = (lon1 - lon2).to_radians();
    let cos = (phi1.sin() * phi2.sin() + phi1.cos() * phi2.cos() * d_lambda.cos()).min(1.0);
    cos.acos() * EARTH_RADIUS_KM
}

/// PGA（gal）→ 連續震度。
pub fn pga_to_float(pga: f64) -> f64 {
    2.0 * pga.log10() + 0.7
}

/// 震央到一個地點的（地表距離, 震源距離），單位公里。
pub fn epicenter_distance(
    lat: f64,
    lon: f64,
    target_lat: f64,
    target_lon: f64,
    depth: f64,
) -> (f64, f64) {
    let surface = distance_km(lat, lon, target_lat, target_lon);
    (surface, (surface * surface + depth * depth).sqrt())
}

/// Atkinson 衰減式（PGA）＋速度式（PGV）的連續震度。
///
/// 先以 PGA 換算；連續震度超過 3 才改用 PGV 的式子（舊版 `calculateIntensity`）。
pub fn intensity_float(surface_km: f64, distance_km: f64, mag: f64, depth: f64, site: f64) -> f64 {
    let pga = 1.657 * (1.533 * mag).exp() * distance_km.powf(-1.607) * site;
    let mut i = pga_to_float(pga);

    if i > 3.0 {
        let long = 10f64.powf(0.5 * mag - 1.85) / 2.0;
        let hypocenter = (depth * depth + surface_km * surface_km).sqrt() - long;
        let x = hypocenter.max(3.0);
        let gpv600 = 10f64.powf(
            0.58 * mag + 0.0038 * depth
                - 1.29
                - (x + 0.0028 * 10f64.powf(0.5 * mag)).log10()
                - 0.002 * x,
        );
        let pgv = gpv600 * 1.31;
        i = 2.68 + 1.72 * pgv.log10();
    }
    i
}

/// 各地預估震度。
#[derive(Debug, Clone, Default)]
pub struct ExpectedIntensity {
    /// 鄉鎮代碼 → 震度級數。
    pub by_code: HashMap<u32, u8>,
    /// 全臺最高的預估級數。
    pub max: u8,
}

/// 對每個鄉鎮算預估震度（舊版 `calculateExpectedIntensity`）。
pub fn expected_intensity(
    lat: f64,
    lon: f64,
    mag: f64,
    depth: f64,
    towns: &[RegionTown],
) -> ExpectedIntensity {
    let mut by_code = HashMap::with_capacity(towns.len());
    let mut max = 0u8;
    for town in towns {
        let (surface, distance) = epicenter_distance(lat, lon, town.lat, town.lon, depth);
        let level =
            level_from_float(intensity_float(surface, distance, mag, depth, town.site) as f32);
        if level > max {
            max = level;
        }
        by_code.insert(town.code, level);
    }
    ExpectedIntensity { by_code, max }
}

/// P/S 波走時（秒）—— 兩層速度模型（舊版 `speedModel`）。
#[allow(dead_code)] // 所在地預估卡（P3-4）會用到
pub fn speed_model(depth: f64, distance: f64) -> (f64, f64) {
    // 距離為零時兩層模型的幾何會除以零，夾一個極小值避免 NaN。
    let distance = distance.max(0.001);
    let (g0, g) = if depth <= 40.0 {
        (5.10298, 0.06659)
    } else {
        (7.804799, 0.004573)
    };
    let p = travel_time(depth, distance, g0, g);
    let s = travel_time(depth, distance, g0 / 3f64.sqrt(), g / 3f64.sqrt());

    // 走時不會比用固定速度（P 7 km/s、S 4 km/s）算的更長。
    let p = if !p.is_finite() || p <= 0.0 || distance / p > 7.0 {
        distance / 7.0
    } else {
        p
    };
    let s = if !s.is_finite() || s <= 0.0 || distance / s > 4.0 {
        distance / 4.0
    } else {
        s
    };
    (p, s)
}

/// 一層速度模型的走時（秒）。
fn travel_time(depth: f64, distance: f64, g0: f64, g: f64) -> f64 {
    let za = depth;
    let zc = -(g0 / g);
    let xc = (distance * distance - 2.0 * (g0 / g) * za - za * za) / (2.0 * distance);
    let mut theta_a = ((za - zc) / xc).atan();
    if theta_a < 0.0 {
        theta_a += std::f64::consts::PI;
    }
    theta_a = std::f64::consts::PI - theta_a;
    let theta_b = (-zc / (distance - xc)).atan();
    (1.0 / g) * ((theta_a / 2.0).tan() / (theta_b / 2.0).tan()).ln()
}

/// 所在地的 P/S 波倒數（秒）。
///
/// 正值是還有幾秒抵達；`<= 0` 代表已經到了（舊版 `Math.floor` 之後
/// `> 0 ? 秒數 : "抵達"`）。
#[allow(dead_code)] // 所在地預估卡（P3-4）會用到
pub fn local_countdown(distance: f64, depth: f64, origin_ms: u64, now_ms: u64) -> (i64, i64) {
    let (p, s) = speed_model(depth, distance);
    let elapsed = (now_ms as f64 - origin_ms as f64) / 1000.0;
    let p_left = (p - elapsed).floor() as i64;
    let s_left = (s - elapsed).floor() as i64;
    (p_left, s_left)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn great_circle_distance_matches_the_old_formula() {
        // 同一個點是 0（不是 NaN）。
        assert_eq!(distance_km(25.0, 121.5, 25.0, 121.5), 0.0);

        // 臺北市中正區 → 花蓮縣萬榮鄉。
        let km = distance_km(25.044_321_2, 121.524_761_3, 23.714_875, 121.410_961_7);
        assert!((km - 148.276_450_375_679_25).abs() < 1e-6, "距離 {km}");

        // 緯度一度約 111.2 公里。
        let one_degree = distance_km(24.0, 121.0, 25.0, 121.0);
        assert!(
            (one_degree - 111.195).abs() < 0.01,
            "一度緯度 {one_degree} 公里"
        );
    }

    #[test]
    fn attenuation_matches_the_old_formula() {
        // 花蓮市（距震央 9.1511 公里）在 M5.2、深度 10 的預估連續震度。
        let (surface, distance) =
            epicenter_distance(23.9, 121.6, 23.991_056_4, 121.606_067_6, 10.0);
        let i = intensity_float(surface, distance, 5.2, 10.0, 1.6);
        assert!(i > 0.0 && i < 9.0, "連續震度 {i} 應該在合理範圍");

        // 中正區：地表 127.4705、震源 127.8621 公里，場址 1.944 → 1.8690（2 級）。
        let (surface, distance) =
            epicenter_distance(23.9, 121.6, 25.044_321_2, 121.524_761_3, 10.0);
        assert!((surface - 127.470_5).abs() < 1e-3, "地表距離 {surface}");
        assert!((distance - 127.862_1).abs() < 1e-3, "震源距離 {distance}");
        let i = intensity_float(surface, distance, 5.2, 10.0, 1.944);
        assert!((i - 1.869_0).abs() < 1e-3, "連續震度 {i}");
        assert_eq!(level_from_float(i as f32), 2);

        // 花蓮市：地表 9.1511、震源 13.5552 公里，場址 1.433 → 4.0315（4 級）。
        let (surface, distance) =
            epicenter_distance(23.9, 121.6, 23.982_065_1, 121.606_770_5, 10.0);
        assert!((surface - 9.151_1).abs() < 1e-3, "地表距離 {surface}");
        assert!((distance - 13.555_2).abs() < 1e-3, "震源距離 {distance}");
        let i = intensity_float(surface, distance, 5.2, 10.0, 1.433);
        assert!((i - 4.031_5).abs() < 1e-3, "連續震度 {i}");
        assert_eq!(level_from_float(i as f32), 4, "花蓮市連續震度 {i}");
    }

    #[test]
    fn speed_model_matches_the_old_formula() {
        // 中正區：震源距離 127.8621 公里 → P 21.7000 秒、S 37.5856 秒。
        let (p, s) = speed_model(10.0, 127.862_1);
        assert!((p - 21.700_0).abs() < 1e-3, "P 走時 {p}");
        assert!((s - 37.585_6).abs() < 1e-3, "S 走時 {s}");

        // 花蓮市：13.5552 公里 → P 3.0991、S 5.3678 秒。
        let (p, s) = speed_model(10.0, 13.555_2);
        assert!((p - 3.099_1).abs() < 1e-3, "P 走時 {p}");
        assert!((s - 5.367_8).abs() < 1e-3, "S 走時 {s}");

        // 深層地震（>40 公里）用另一組係數。
        let (p, s) = speed_model(50.0, 10.0);
        assert!((p - 6.439_3).abs() < 1e-3, "P 走時 {p}");
        assert!((s - 11.153_2).abs() < 1e-3, "S 走時 {s}");

        // 走時有上限：不會比固定速度（P 7、S 4 公里/秒）慢。
        let (p, s) = speed_model(80.0, 300.0);
        assert!((p - 300.0 / 7.0).abs() < 1e-9, "P 走時 {p}");
        assert!((s - 300.0 / 4.0).abs() < 1e-9, "S 走時 {s}");

        // 距離為零不會變 NaN。
        let (p, s) = speed_model(10.0, 0.0);
        assert!(p.is_finite() && s.is_finite());
    }

    #[test]
    fn countdown_counts_down_to_arrival() {
        // 中正區的 P 波 21.7 秒、S 波 37.5856 秒；發震後 10 秒。
        let (p, s) = local_countdown(127.862_1, 10.0, 1_000_000, 1_010_000);
        assert_eq!(p, 11, "P 波還有 11 秒");
        assert_eq!(s, 27, "S 波還有 27 秒");

        // 超過走時 → 0 或負（UI 顯示「抵達」）。
        let (p, s) = local_countdown(127.862_1, 10.0, 1_000_000, 1_100_000);
        assert!(p <= 0 && s <= 0, "P {p}、S {s} 都該到了");
    }

    #[test]
    fn expected_intensity_covers_every_town() {
        let regions = crate::geo::load_regions().expect("region.json 應該能載入");
        let towns = crate::geo::region_towns(&regions);
        assert_eq!(towns.len(), 368, "368 個鄉鎮");

        let expected = expected_intensity(23.9, 121.6, 5.2, 10.0, &towns);
        // 新竹市北區與香山區共用代碼 300，所以只有 367 個代碼。
        assert_eq!(expected.by_code.len(), 367);
        assert_eq!(expected.max, 4, "M5.2 深度 10 的花蓮地震最大預估 4 級");
        assert_eq!(expected.by_code.get(&100), Some(&2), "臺北市中正區 2 級");
        assert_eq!(expected.by_code.get(&970), Some(&4), "花蓮縣花蓮市 4 級");
        assert_eq!(expected.by_code.get(&979), Some(&3), "花蓮縣萬榮鄉 3 級");
        assert_eq!(expected.by_code.get(&962), Some(&3), "臺東縣長濱鄉 3 級");
    }
}
