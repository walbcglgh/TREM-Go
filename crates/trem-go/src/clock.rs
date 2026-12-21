//! 時間格式化 —— 不引入 chrono。
//!
//! 全部以 UTC+8 呈現：地震資料的時間語意是臺灣時間，顯示成 UTC 會誤導人。
//! 日期換算用 Howard Hinnant 的 `civil_from_days`，與 `trem-core` 裡
//! `days_from_civil` 是同一套演算法的一對。

/// 臺灣時區的 UTC 偏移（秒）。
pub const TAIPEI_OFFSET: i64 = 8 * 3600;

/// 把 epoch 毫秒格式化成 `YYYY/MM/DD HH:MM:SS`（UTC+8）。
pub fn format_millis(millis: u64) -> String {
    let seconds = (millis / 1000) as i64 + TAIPEI_OFFSET;
    let days = seconds.div_euclid(86_400);
    let time_of_day = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}/{month:02}/{day:02} {:02}:{:02}:{:02}",
        time_of_day / 3600,
        (time_of_day % 3600) / 60,
        time_of_day % 60
    )
}

/// 把 epoch 毫秒格式化成 `MM/DD HH:MM`（UTC+8）—— 列表列用。
pub fn format_short(millis: u64) -> String {
    let seconds = (millis / 1000) as i64 + TAIPEI_OFFSET;
    let days = seconds.div_euclid(86_400);
    let time_of_day = seconds.rem_euclid(86_400);
    let (_, month, day) = civil_from_days(days);
    format!(
        "{month:02}/{day:02} {:02}:{:02}",
        time_of_day / 3600,
        (time_of_day % 3600) / 60
    )
}

/// 現在的 Unix 時間（毫秒）。
pub fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 現在的臺灣時間，格式同 [`format_millis`]。
pub fn now() -> String {
    format_millis(now_millis())
}

/// epoch 天數 →（年, 月, 日）。
///
/// Howard Hinnant 的 `civil_from_days`。
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097; // [0, 146096]
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153; // [0, 11]
    let day = (day_of_year - (153 * month_prime + 2) / 5 + 1) as u32;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_a_known_instant() {
        // 2024-02-13 07:58:09 UTC+8 = 2024-02-12 23:58:09 UTC
        assert_eq!(format_millis(1_707_782_289_000), "2024/02/13 07:58:09");
    }

    #[test]
    fn formats_short_for_lists() {
        assert_eq!(format_short(1_707_782_289_000), "02/13 07:58");
        assert_eq!(format_short(0), "01/01 08:00");
    }

    #[test]
    fn formats_the_epoch() {
        // UTC+8 的 1970-01-01 08:00:00
        assert_eq!(format_millis(0), "1970/01/01 08:00:00");
    }

    #[test]
    fn handles_leap_day() {
        // 2024-02-29 12:00:00 UTC+8 = 2024-02-29 04:00:00 UTC
        assert_eq!(format_millis(1_709_179_200_000), "2024/02/29 12:00:00");
    }

    #[test]
    fn handles_year_end_rollover() {
        // 2023-12-31 23:59:59 UTC+8 = 2023-12-31 15:59:59 UTC
        assert_eq!(format_millis(1_704_038_399_000), "2023/12/31 23:59:59");
    }
}
