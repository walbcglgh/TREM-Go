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
