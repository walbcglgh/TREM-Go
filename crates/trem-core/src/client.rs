//! SSE 即時串流客戶端。
//!
//! 一條連線承載所有 topic（見 [`crate::sse`]）。本模組負責開連線、
//! 把 frame 分派成事件，以及判定斷線。

use crate::model::{Eew, ReportMessage, RtsFrame};
use crate::sse::{decode_payload, topic, Frame, FrameReader};
use bytes::Bytes;
use futures_util::stream::BoxStream;
use futures_util::StreamExt;
use std::collections::HashMap;
use std::time::Duration;

/// 心跳逾時。官方心跳 30 秒，45 秒無聲即判定斷線。
pub const SILENCE_TIMEOUT: Duration = Duration::from_secs(45);

/// 連線模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// 持續推送所有測站資料。
    #[default]
    Live,
    /// 只在有測站觸發時才送資料，省頻寬。
    Sleep,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Live => "live",
            Mode::Sleep => "sleep",
        }
    }
}

/// `info` 問候：節點、獲准的 topic、被拒的原因。
#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct Greeting {
    #[serde(default)]
    pub location: Option<String>,
    /// 獲准的 topic，依投遞優先順序。
    #[serde(default)]
    pub topics: Vec<String>,
    #[serde(default)]
    pub denied: HashMap<String, String>,
    #[serde(default)]
    pub anonymous: Option<bool>,
}

/// 串流上的一個事件。
#[derive(Debug)]
pub enum Event {
    Info(Greeting),
    Rts(RtsFrame),
    /// 震度速報，TREM XML。
    IntensityXml(String),
    /// 所有生效中的預警 —— 完整快照，取代前一份清單。
    Eew(Vec<Eew>),
    Report(ReportMessage),
    /// 單一 topic 停止，其餘照常。
    Unsubscribed {
        topic: Option<String>,
        reason: String,
    },
    /// 伺服器即將關閉連線。帳號或配額問題，換 host 沒用。
    Close(String),
    /// `: ping <unix s>` 心跳。
    Ping(String),
    /// 不認識的事件。
    Unknown(String),
    /// 已知 topic 但 payload 讀不出來。
    Bad {
        event: String,
        error: String,
    },
}

/// 把一個 frame 分派成事件。沒有內容的 frame 回傳 `None`。
pub fn dispatch(frame: Frame) -> Option<Event> {
    if let Some(comment) = frame.comment.clone() {
        if comment.starts_with("ping") {
            return Some(Event::Ping(comment));
        }
    }
    if frame.data.is_empty() && frame.event.is_none() {
        return None;
    }

    let name = frame.event.unwrap_or_else(|| "message".to_string());
    match name.as_str() {
        "info" => Some(Event::Info(
            serde_json::from_str(&frame.data).unwrap_or_default(),
        )),
        "unsubscribed" => {
            let parsed: Option<serde_json::Value> = serde_json::from_str(&frame.data).ok();
            let field = |key: &str| {
                parsed
                    .as_ref()
                    .and_then(|v| v.get(key))
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
            };
            Some(Event::Unsubscribed {
                topic: field("topic"),
                reason: field("reason").unwrap_or_else(|| frame.data.clone()),
            })
        }
        "close" => Some(Event::Close(frame.data)),
        topic::RTS | topic::INTENSITY | topic::EEW | topic::REPORT => {
            let text = match decode_payload(&frame.data) {
                Ok(text) => text,
                Err(error) => return Some(bad(&name, error)),
            };
            let parsed = match name.as_str() {
                topic::INTENSITY => return Some(Event::IntensityXml(text)),
                topic::RTS => serde_json::from_str(&text).map(Event::Rts),
                topic::EEW => serde_json::from_str(&text).map(Event::Eew),
                _ => parse_report_message(&text).map(Event::Report),
            };
            match parsed {
                Ok(event) => Some(event),
                Err(error) => Some(bad(&name, error)),
            }
        }
        other => Some(Event::Unknown(other.to_string())),
    }
}

fn bad(name: &str, error: impl std::fmt::Display) -> Event {
    Event::Bad {
        event: name.to_string(),
        error: error.to_string(),
    }
}

/// 解析 `eq.report.v1`：`reason` 型別寬容（缺省為 0），`data` 原樣保留給呼叫端解析，
/// 避免外層格式小變動就讓整則報告被丟掉、也連帶跳過後續的清單刷新。
fn parse_report_message(text: &str) -> Result<ReportMessage, serde_json::Error> {
    let value: serde_json::Value = serde_json::from_str(text)?;
    let reason = value
        .get("reason")
        .and_then(|value| value.as_i64())
        .unwrap_or(0) as i32;
    let data = value.get("data").cloned().unwrap_or(value.clone());
    Ok(ReportMessage { reason, data })
}

/// 串流錯誤。
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("HTTP 請求失敗：{0}")]
    Http(#[from] reqwest::Error),
    #[error("HTTP {status}：{body}")]
    Status { status: u16, body: String },
    #[error("逾時：{} 秒內沒有任何資料", SILENCE_TIMEOUT.as_secs())]
    Silence,
    #[error("連線已關閉")]
    Closed,
}

/// 一條串流連線。
pub struct Stream {
    inner: BoxStream<'static, reqwest::Result<Bytes>>,
    reader: FrameReader,
}

impl Stream {
    /// 讀下一個事件。
    ///
    /// 逾時回傳 [`Error::Silence`]、連線關閉回傳 [`Error::Closed`] —— 兩種都該重連。
    pub async fn next_event(&mut self) -> Result<Event, Error> {
        loop {
            let chunk = tokio::time::timeout(SILENCE_TIMEOUT, self.inner.next())
                .await
                .map_err(|_| Error::Silence)?
                .ok_or(Error::Closed)??;
            for frame in self.reader.push(&chunk) {
                if let Some(event) = dispatch(frame) {
                    return Ok(event);
                }
            }
        }
    }
}

/// 開串流連線的客戶端。
#[derive(Debug, Clone)]
pub struct StreamClient {
    http: reqwest::Client,
}

impl StreamClient {
    pub fn new() -> Result<Self, reqwest::Error> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .build()?;
        Ok(Self { http })
    }

    /// 對指定 host 開一條串流連線。
    ///
    /// host 交由呼叫端從 [`crate::endpoint::LB_HOSTS`] 挑選 —— 串流只由 LB 提供。
    pub async fn connect(&self, host: &str, topics: &[&str], mode: Mode) -> Result<Stream, Error> {
        let url = format!(
            "{host}/api/v1/sse?topics={}&mode={}",
            topics.join(","),
            mode.as_str()
        );
        let response = self.http.get(&url).send().await?;
        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(Error::Status {
                status: status.as_u16(),
                body,
            });
        }
        Ok(Stream {
            inner: response.bytes_stream().boxed(),
            reader: FrameReader::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::engine::general_purpose::STANDARD as B64;
    use base64::Engine as _;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::Write;

    fn packed(event: &str, payload: &str) -> Frame {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(payload.as_bytes()).unwrap();
        Frame {
            event: Some(event.to_string()),
            data: B64.encode(encoder.finish().unwrap()),
            comment: None,
        }
    }

    fn plain(event: &str, data: &str) -> Frame {
        Frame {
            event: Some(event.to_string()),
            data: data.to_string(),
            comment: None,
        }
    }

    #[test]
    fn dispatches_rts() {
        let frame = packed(
            topic::RTS,
            r#"{"source":"core-tnn1","ts":1790487323000,
                "stations":{"117825C":{"i":-0.3,"pga":0.47,"alert":1}}}"#,
        );
        match dispatch(frame).unwrap() {
            Event::Rts(rts) => {
                assert_eq!(rts.ts, 1_790_487_323_000);
                assert!(rts.stations["117825C"].is_alert());
            }
            other => panic!("預期 Rts，得到 {other:?}"),
        }
    }

    #[test]
    fn dispatches_eew_snapshot() {
        let frame = packed(topic::EEW, "[]");
        match dispatch(frame).unwrap() {
            Event::Eew(list) => assert!(list.is_empty()),
            other => panic!("預期 Eew，得到 {other:?}"),
        }
    }

    #[test]
    fn intensity_payload_stays_raw_text() {
        let xml = "<Head><EventID>20260726203641</EventID></Head>";
        let frame = packed(topic::INTENSITY, xml);
        match dispatch(frame).unwrap() {
            Event::IntensityXml(text) => assert_eq!(text, xml),
            other => panic!("預期 IntensityXml，得到 {other:?}"),
        }
    }

    #[test]
    fn report_message_tolerates_missing_or_string_reason() {
        let payload = r#"{"reason":"1","data":{"id":"x","list":{}}}"#;
        let frame = packed(topic::REPORT, payload);
        match dispatch(frame).unwrap() {
            Event::Report(message) => {
                assert_eq!(message.reason, 0);
                assert_eq!(message.data["id"], "x");
            }
            other => panic!("預期 Report，得到 {other:?}"),
        }

        let frame = packed(topic::REPORT, r#"{"data":{"id":"y"}}"#);
        assert!(matches!(dispatch(frame), Some(Event::Report(_))));
    }

    #[test]
    fn dispatches_server_events() {
        let greeting = dispatch(plain(
            "info",
            r#"{"location":"tpe-1","topics":["trem.rts.v1"]}"#,
        ));
        match greeting.unwrap() {
            Event::Info(g) => {
                assert_eq!(g.location.as_deref(), Some("tpe-1"));
                assert_eq!(g.topics, vec!["trem.rts.v1".to_string()]);
            }
            other => panic!("預期 Info，得到 {other:?}"),
        }

        let closed = dispatch(plain("close", "quota exceeded"));
        assert!(matches!(closed, Some(Event::Close(reason)) if reason == "quota exceeded"));

        let stopped = dispatch(plain(
            "unsubscribed",
            r#"{"topic":"eq.eew.v1","reason":"denied"}"#,
        ));
        match stopped.unwrap() {
            Event::Unsubscribed { topic, reason } => {
                assert_eq!(topic.as_deref(), Some("eq.eew.v1"));
                assert_eq!(reason, "denied");
            }
            other => panic!("預期 Unsubscribed，得到 {other:?}"),
        }
    }

    #[test]
    fn ping_comment_becomes_event() {
        let frame = Frame {
            event: None,
            data: String::new(),
            comment: Some("ping 1790487323".to_string()),
        };
        assert!(matches!(dispatch(frame), Some(Event::Ping(text)) if text == "ping 1790487323"));
    }

    #[test]
    fn empty_frame_is_ignored() {
        assert!(dispatch(Frame::default()).is_none());
    }

    #[test]
    fn unknown_topic_and_bad_payload_are_reported() {
        let unknown = dispatch(plain("trem.something.v9", "{}"));
        assert!(matches!(unknown, Some(Event::Unknown(name)) if name == "trem.something.v9"));

        let broken = dispatch(plain(topic::RTS, "not json"));
        assert!(matches!(broken, Some(Event::Bad { event, .. }) if event == topic::RTS));
    }
}
