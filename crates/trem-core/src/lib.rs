//! TREM-Go 核心 —— 地震資料層。
//!
//! 對接 ExpTech API（<https://exptech.dev/docs/api/start>）：SSE 即時串流、
//! 測站清單、地震報告。不含任何 UI 依賴，可在 headless 環境獨立使用。
//!
//! 資料來源：ExpTech Studio TREM（exptech.dev）。非官方資訊，
//! 以中央氣象署發布為準。

pub mod client;
pub mod endpoint;
pub mod intensity;
pub mod live;
pub mod model;
pub mod replay;
pub mod report;
pub mod shake;
pub mod sse;
pub mod station;
