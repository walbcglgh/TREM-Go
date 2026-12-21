//! 地震報告 API。
//!
//! 資料 API 由 Core 節點提供（見 [`crate::endpoint::CORE_HOSTS`]）。

use crate::model::{Report, ReportListItem};

/// 報告清單的預設筆數。
pub const REPORT_LIMIT: u32 = 75;

/// 報告 API 的錯誤。
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("HTTP 請求失敗：{0}")]
    Http(#[from] reqwest::Error),
    #[error("HTTP {status}：{body}")]
    Status { status: u16, body: String },
}

/// 抓報告清單。
///
/// 端點會 `302` 正規化路徑，reqwest 預設跟隨重導向。
pub async fn fetch_list(
    http: &reqwest::Client,
    host: &str,
    limit: u32,
) -> Result<Vec<ReportListItem>, Error> {
    get_json(http, &format!("{host}/api/v2/eq/report?limit={limit}")).await
}

/// 抓單筆報告，含各縣市與鄉鎮的震度。
pub async fn fetch_one(http: &reqwest::Client, host: &str, id: &str) -> Result<Report, Error> {
    get_json(http, &format!("{host}/api/v2/eq/report/{id}")).await
}

/// 報告的網頁連結（TREM-Lite `openReportUrl`）。
///
/// `trem` 有非零值時連到 TREM 檢知頁，否則連到中央氣象署的報告頁。
/// 回傳 `(按鈕文字, 網址)`。
pub fn web_url(id: &str, trem: Option<u8>) -> (&'static str, String) {
    if let Some(trem) = trem.filter(|value| *value != 0) {
        return (
            "檢知",
            format!("https://api.exptech.dev/file/trem_info.html?id={trem}"),
        );
    }
    // 舊版把 `115000-2026-1220-164421` 的第二段（年份）拿掉，變成
    // `115000-1220-164421`，才是氣象署網址的報告編號。
    let report_id = id
        .split_once('-')
        .and_then(|(head, rest)| {
            rest.split_once('-')
                .map(|(_, tail)| format!("{head}-{tail}"))
        })
        .unwrap_or_else(|| id.to_string());
    (
        "報告",
        format!("https://www.cwa.gov.tw/V8/C/E/EQ/EQ{report_id}.html"),
    )
}

async fn get_json<T: serde::de::DeserializeOwned>(
    http: &reqwest::Client,
    url: &str,
) -> Result<T, Error> {
    let response = http.get(url).send().await?;
    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        return Err(Error::Status {
            status: status.as_u16(),
            body,
        });
    }
    Ok(response.json().await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_url_picks_cwa_or_trem_page() {
        let (label, url) = web_url("115000-2026-1220-164421", Some(2));
        assert_eq!(label, "檢知");
        assert_eq!(url, "https://api.exptech.dev/file/trem_info.html?id=2");

        let (label, url) = web_url("115000-2026-1220-164421", Some(0));
        assert_eq!(label, "報告");
        assert_eq!(
            url,
            "https://www.cwa.gov.tw/V8/C/E/EQ/EQ115000-1220-164421.html"
        );

        let (label, url) = web_url("115000-2026-1220-164421", None);
        assert_eq!(label, "報告");
        assert_eq!(
            url,
            "https://www.cwa.gov.tw/V8/C/E/EQ/EQ115000-1220-164421.html"
        );
    }
}
