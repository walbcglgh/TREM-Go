//! SSE 封包解析與 payload 解碼。
//!
//! 一條連線（`/api/v1/sse`）承載所有 topic，事件名稱就是 topic：
//!
//! | topic               | payload                                   |
//! |---------------------|-------------------------------------------|
//! | `trem.rts.v1`       | JSON，測站即時 frame（見 [`crate::model`]） |
//! | `trem.intensity.v1` | TREM XML，震度速報                         |
//! | `eq.eew.v1`         | JSON 陣列，所有生效中的預警（完整快照）     |
//! | `eq.report.v1`      | JSON `{ reason, data }`，一筆地震報告      |
//!
//! 伺服器自己的事件：`info`（問候，純 JSON）、`unsubscribed`（單一 topic 停止）、
//! `close`（即將關閉），以及 `: ping <unix s>` 註解行心跳。
//!
//! `data` 欄位是 base64(gzip(payload))；不是的話原樣回傳。

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use flate2::read::GzDecoder;
use std::io::Read;

/// 即時串流的 topic 名稱。
pub mod topic {
    /// 測站即時震度。
    pub const RTS: &str = "trem.rts.v1";
    /// 震度速報（XML）。
    pub const INTENSITY: &str = "trem.intensity.v1";
    /// 強震即時警報。
    pub const EEW: &str = "eq.eew.v1";
    /// 地震報告。
    pub const REPORT: &str = "eq.report.v1";
}

/// 一次連線訂閱的全部 topic。
pub const LIVE_TOPICS: [&str; 4] = [topic::INTENSITY, topic::EEW, topic::REPORT, topic::RTS];

/// 一個 SSE block。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Frame {
    /// `event:` 欄位 —— topic 名稱或伺服器事件。
    pub event: Option<String>,
    /// `data:` 欄位（多行以 `\n` 串接）。
    pub data: String,
    /// `:` 開頭的註解行 —— 伺服器的 `: ping <unix s>` 心跳。
    pub comment: Option<String>,
}

/// 解析一個 SSE block。
pub fn parse_frame(block: &str) -> Frame {
    let mut frame = Frame::default();
    let mut data: Vec<&str> = Vec::new();
    for line in block.split('\n') {
        if line.is_empty() {
            continue;
        }
        if let Some(comment) = line.strip_prefix(':') {
            frame.comment = Some(comment.trim().to_string());
            continue;
        }
        let (field, value) = match line.split_once(':') {
            Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
            None => (line, ""),
        };
        match field {
            "event" => frame.event = Some(value.to_string()),
            "data" => data.push(value),
            _ => {}
        }
    }
    frame.data = data.join("\n");
    frame
}

/// 把位元組流切成 SSE block，未完成的尾巴留到下一次。
#[derive(Debug, Default)]
pub struct FrameReader {
    buffer: Vec<u8>,
}

impl FrameReader {
    pub fn new() -> Self {
        Self::default()
    }

    /// 餵入一段位元組，回傳這次能完整切出的 block。
    ///
    /// 裸 CR 會先丟掉：SSE 允許 CRLF，去掉後 block 分隔一律是 `\n\n`。
    /// base64 與 JSON 內容不會有裸 CR。
    pub fn push(&mut self, chunk: &[u8]) -> Vec<Frame> {
        self.buffer
            .extend(chunk.iter().copied().filter(|b| *b != b'\r'));
        let mut frames = Vec::new();
        while let Some(pos) = self.buffer.windows(2).position(|w| w == b"\n\n") {
            let block: Vec<u8> = self.buffer.drain(..pos + 2).collect();
            frames.push(parse_frame(&String::from_utf8_lossy(&block)));
        }
        frames
    }
}

/// payload 解碼失敗。
#[derive(Debug, thiserror::Error)]
pub enum DecodeError {
    #[error("gzip 解壓失敗：{0}")]
    Gzip(#[from] std::io::Error),
    #[error("payload 不是 UTF-8：{0}")]
    Utf8(#[from] std::string::FromUtf8Error),
}

/// 解開 `data` 欄位：base64(gzip(payload))。
///
/// 不是 base64 或不是 gzip 時原樣回傳 —— 伺服器自己的事件（`info` 等）是純 JSON。
pub fn decode_payload(data: &str) -> Result<String, DecodeError> {
    let compact: String = data.chars().filter(|c| !c.is_whitespace()).collect();
    let Ok(bytes) = B64.decode(compact.as_bytes()) else {
        return Ok(data.to_string());
    };
    if bytes.len() < 2 || bytes[0] != 0x1f || bytes[1] != 0x8b {
        return Ok(data.to_string());
    }
    let mut out = Vec::new();
    GzDecoder::new(&bytes[..]).read_to_end(&mut out)?;
    Ok(String::from_utf8(out)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use std::io::Write;

    fn gzip_base64(text: &str) -> String {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(text.as_bytes()).unwrap();
        B64.encode(encoder.finish().unwrap())
    }

    #[test]
    fn parses_event_data_and_comment() {
        let frame = parse_frame("event: trem.rts.v1\ndata: abc\n: ping 1790487323");
        assert_eq!(frame.event.as_deref(), Some("trem.rts.v1"));
        assert_eq!(frame.data, "abc");
        assert_eq!(frame.comment.as_deref(), Some("ping 1790487323"));
    }

    #[test]
    fn joins_multiple_data_lines() {
        let frame = parse_frame("data: one\ndata: two");
        assert_eq!(frame.data, "one\ntwo");
        assert_eq!(frame.event, None);
    }

    #[test]
    fn value_without_leading_space_is_kept() {
        let frame = parse_frame("event:info\ndata:{}\n");
        assert_eq!(frame.event.as_deref(), Some("info"));
        assert_eq!(frame.data, "{}");
    }

    #[test]
    fn decodes_base64_gzip() {
        let payload = r#"{"source":"core-tnn1","ts":1790487323000}"#;
        assert_eq!(decode_payload(&gzip_base64(payload)).unwrap(), payload);
    }

    #[test]
    fn plain_json_passes_through() {
        let raw = r#"{"location":"tpe-1","topics":["trem.rts.v1"]}"#;
        assert_eq!(decode_payload(raw).unwrap(), raw);
    }

    #[test]
    fn reader_holds_partial_block() {
        let mut reader = FrameReader::new();
        let frames = reader.push(b"event: info\ndata: {}\n\nevent: trem.rts.v1\n");
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].event.as_deref(), Some("info"));

        let frames = reader.push(b"data: xyz\n\n");
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].event.as_deref(), Some("trem.rts.v1"));
        assert_eq!(frames[0].data, "xyz");
    }

    #[test]
    fn reader_handles_crlf() {
        let mut reader = FrameReader::new();
        let frames = reader.push(b"event: info\r\ndata: {}\r\n\r\n");
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].event.as_deref(), Some("info"));
        assert_eq!(frames[0].data, "{}");
    }

    #[test]
    fn reader_splits_across_chunk_boundary() {
        let mut reader = FrameReader::new();
        assert!(reader.push(b"event: clo").is_empty());
        let frames = reader.push(b"se\ndata: bye\n\n");
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].event.as_deref(), Some("close"));
        assert_eq!(frames[0].data, "bye");
    }
}
