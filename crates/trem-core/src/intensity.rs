//! 震度換算。
//!
//! 兩套規則：
//! - [`level_from_pga_pgv`]：中央氣象署官方判定，由 PGA/PGV 推算震度級數。
//! - [`level_from_float`]：TREM 連續震度值（rts.v1 的 `i`）轉 0–9 級。

/// PGA (gal) 各級門檻，索引即級數。
pub const PGA_BOUNDS: [f32; 9] = [0.8, 2.5, 8.0, 25.0, 80.0, 140.0, 250.0, 440.0, 800.0];

/// PGV (cm/s) 各級門檻，索引即級數。
pub const PGV_BOUNDS: [f32; 9] = [0.2, 0.7, 1.9, 5.7, 15.0, 30.0, 50.0, 80.0, 140.0];

/// 中央氣象署官方震度判定。
///
/// 先以 PGA 判定；未達 5 級即定案。PGA 達 5 級以上才改用 PGV，
/// 且 PGV 換算結果低於 4 級時以 4 級計。
///
/// 這不是「取 PGA 級與 PGV 級較高者」—— 那會把 PGA 未達 5 級、
/// 但 PGV 偏高的紀錄誤判成高等級。
pub fn level_from_pga_pgv(pga: f32, pgv: f32) -> u8 {
    let by_pga = PGA_BOUNDS.iter().filter(|&&b| pga >= b).count();
    if by_pga < 5 {
        return by_pga as u8;
    }
    let by_pgv = PGV_BOUNDS.iter().filter(|&&b| pgv >= b).count();
    by_pgv.max(4) as u8
}

/// TREM 連續震度值轉 0–9 級。
///
/// 移植自 TREM-Lite `domain/utils.ts` 的 `intensity_float_to_int`：
/// 4.5 以下四捨五入，4.5–6.5 之間每 0.5 一級，6.5 以上為 7 級（代碼 9）。
pub fn level_from_float(v: f32) -> u8 {
    if !v.is_finite() || v < 0.0 {
        return 0;
    }
    if v < 4.5 {
        v.round() as u8
    } else if v < 6.5 {
        ((v * 2.0).floor() as i32 - 4) as u8
    } else {
        9
    }
}

/// 震度級數的名稱：5–9 級有弱/強之分，其餘就是數字。
pub fn level_name(level: u8) -> String {
    match level {
        5 => "5弱".to_string(),
        6 => "5強".to_string(),
        7 => "6弱".to_string(),
        8 => "6強".to_string(),
        9 => "7級".to_string(),
        n => format!("{n}級"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pga_below_five_ignores_pgv() {
        // PGA 3 級：PGV 再高也不採計。
        assert_eq!(level_from_pga_pgv(10.0, 100.0), 3);
        assert_eq!(level_from_pga_pgv(0.5, 0.1), 0);
        assert_eq!(level_from_pga_pgv(79.9, 999.0), 4);
    }

    #[test]
    fn pga_five_or_above_switches_to_pgv() {
        assert_eq!(level_from_pga_pgv(100.0, 20.0), 5);
        assert_eq!(level_from_pga_pgv(300.0, 60.0), 7);
        assert_eq!(level_from_pga_pgv(900.0, 150.0), 9);
    }

    #[test]
    fn pgv_below_four_floors_at_four() {
        // PGA 達 5 級但 PGV 只夠 3 級 → 以 4 級計。
        assert_eq!(level_from_pga_pgv(100.0, 3.0), 4);
        assert_eq!(level_from_pga_pgv(100.0, 0.0), 4);
        // PGA 7 級、PGV 只夠 2 級 → 仍是 4 級。
        assert_eq!(level_from_pga_pgv(300.0, 1.0), 4);
    }

    #[test]
    fn float_levels_follow_trem_lite() {
        assert_eq!(level_from_float(-0.3), 0);
        assert_eq!(level_from_float(0.0), 0);
        assert_eq!(level_from_float(0.6), 1);
        assert_eq!(level_from_float(4.4), 4);
        assert_eq!(level_from_float(4.5), 5);
        assert_eq!(level_from_float(5.0), 6);
        assert_eq!(level_from_float(5.5), 7);
        assert_eq!(level_from_float(6.0), 8);
        assert_eq!(level_from_float(6.4), 8);
        assert_eq!(level_from_float(6.5), 9);
        assert_eq!(level_from_float(f32::NAN), 0);
    }

    #[test]
    fn names_split_weak_and_strong() {
        assert_eq!(level_name(0), "0級");
        assert_eq!(level_name(4), "4級");
        assert_eq!(level_name(5), "5弱");
        assert_eq!(level_name(6), "5強");
        assert_eq!(level_name(7), "6弱");
        assert_eq!(level_name(8), "6強");
        assert_eq!(level_name(9), "7級");
    }
}
