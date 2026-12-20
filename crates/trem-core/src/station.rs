//! TREM 測站清單。

use crate::model::StationRecord;

/// 解析測站清單。
///
/// 端點 `static.core-tnn1.exptech.dev/resource/station` 的 `Content-Type`
/// 標為 JSON，內容其實是 CSV。
pub fn parse_stations(csv: &str) -> Result<Vec<StationRecord>, csv::Error> {
    let mut reader = csv::Reader::from_reader(csv.as_bytes());
    reader.deserialize().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "loc_code,id,lat,lon,floor,code,net,time,work\n\
                          1,125313C,23.3188,121.4564,2,962,3,2026-02-16,1\n\
                          1,1261118,24.1532,121.6483,2,972,3,2026-02-12,1\n\
                          ,1A3383C,24.7109,121.6988,2,264,4,2026-03-18,0\n";

    #[test]
    fn parses_station_csv() {
        let stations = parse_stations(SAMPLE).unwrap();
        assert_eq!(stations.len(), 3);
        assert_eq!(stations[0].id, "125313C");
        assert_eq!(stations[0].code, 962);
        assert_eq!(stations[0].lat, 23.3188);
        assert_eq!(stations[0].floor, 2);
        assert_eq!(stations[0].loc_code, Some(1));
        assert_eq!(stations[1].id, "1261118");
        assert_eq!(stations[1].code, 972);
        assert_eq!(stations[1].work, 1);
        assert_eq!(stations[2].id, "1A3383C");
        assert_eq!(stations[2].loc_code, None, "loc_code 可以是空的");
    }
}
