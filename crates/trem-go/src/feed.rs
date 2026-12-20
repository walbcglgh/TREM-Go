//! 背景資料饋送 —— 把網路 I/O 從 UI 執行緒隔離開。
//!
//! 一條 tokio 執行緒負責：抓測站清單、抓報告清單、維持 SSE 串流。
//! 收到的事件透過 `std::sync::mpsc` 交給 UI，UI 每幀把佇列清空。
//!
//! 這個模組不碰任何 egui 的東西 —— 方便之後換成別的 GUI 或加 headless 模式。

use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;
use trem_core::client::{Event, Mode};
use trem_core::endpoint::{HostPool, CORE_HOSTS, CORE_STATIC_HOSTS};
use trem_core::live::{LiveEvent, LiveStream};
use trem_core::model::{ReportListItem, StationRecord};
use trem_core::report;
use trem_core::sse::LIVE_TOPICS;
use trem_core::station::parse_stations;

/// 資料 API 的請求逾時 —— 官方建議每個請求都設逾時。
const HTTP_TIMEOUT: Duration = Duration::from_secs(8);

/// 報告清單要抓幾筆。
const REPORT_COUNT: u32 = 30;

/// 饋送執行緒傳給 UI 的訊息。
#[derive(Debug)]
pub enum FeedMessage {
    /// 串流已建立。
    Connected { host: String, mode: Mode },
    /// 串流中斷，`delay` 秒後會重連。
    Reconnecting { reason: String, delay: Duration },
    /// 串流上的一個事件。
    Event(Event),
    /// 測站清單載入完成。
    Stations(Vec<StationRecord>),
    /// 報告清單載入完成。
    Reports(Vec<ReportListItem>),
    /// 載入失敗（測站或報告）。
    Failed { what: &'static str, reason: String },
}

/// 饋送的接收端。
pub struct Feed {
    rx: Receiver<FeedMessage>,
}

impl Feed {
    /// 啟動背景執行緒。
    ///
    /// `wake` 在每次送出訊息後被呼叫 —— 傳 `egui::Context::request_repaint`
    /// 就能讓 UI 在有新資料時立刻重畫，而不必固定輪詢。
    pub fn spawn(wake: impl Fn() + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("trem-feed".to_string())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        let _ = tx.send(FeedMessage::Failed {
                            what: "runtime",
                            reason: error.to_string(),
                        });
                        return;
                    }
                };
                runtime.block_on(run(&tx, &wake));
            })
            .expect("無法啟動背景執行緒");
        Self { rx }
    }

    /// 把目前為止收到的訊息全部取出（不阻塞）。
    pub fn drain(&self) -> Vec<FeedMessage> {
        self.rx.try_iter().collect()
    }
}

/// 饋送主迴圈。
async fn run<F: Fn() + Send + 'static>(tx: &Sender<FeedMessage>, wake: &F) {
    let http = match reqwest::Client::builder().timeout(HTTP_TIMEOUT).build() {
        Ok(http) => http,
        Err(error) => {
            let _ = tx.send(FeedMessage::Failed {
                what: "HTTP 客戶端",
                reason: error.to_string(),
            });
            wake();
            return;
        }
    };

    fetch_stations(&http, tx).await;
    fetch_reports(&http, tx).await;
    wake();

    let mut live = match LiveStream::new(LIVE_TOPICS.to_vec(), Mode::Live) {
        Ok(live) => live,
        Err(error) => {
            let _ = tx.send(FeedMessage::Failed {
                what: "串流",
                reason: error.to_string(),
            });
            wake();
            return;
        }
    };

    loop {
        match live.next().await {
            LiveEvent::Event(event) => {
                // 收到報告事件就重新抓清單 —— 報告是完整快照，不保證逐筆推送。
                let refresh = matches!(event, Event::Report(_));
                let _ = tx.send(FeedMessage::Event(event));
                wake();
                if refresh {
                    fetch_reports(&http, tx).await;
                    wake();
                }
            }
            LiveEvent::Connected { host, mode } => {
                let _ = tx.send(FeedMessage::Connected {
                    host: host.to_string(),
                    mode,
                });
                wake();
            }
            LiveEvent::Reconnecting {
                reason,
                delay,
                host: _,
            } => {
                let _ = tx.send(FeedMessage::Reconnecting { reason, delay });
                wake();
                tokio::time::sleep(delay).await;
            }
        }
    }
}

/// 抓測站清單。端點的 `Content-Type` 標 JSON，內容其實是 CSV。
async fn fetch_stations(http: &reqwest::Client, tx: &Sender<FeedMessage>) {
    let mut pool = HostPool::new(&CORE_STATIC_HOSTS);
    for _ in 0..CORE_STATIC_HOSTS.len() {
        let host = pool.current();
        let result: Result<Vec<StationRecord>, Box<dyn std::error::Error>> = async {
            let body = http
                .get(format!("{host}/resource/station"))
                .send()
                .await?
                .error_for_status()?
                .text()
                .await?;
            Ok(parse_stations(&body)?)
        }
        .await;

        match result {
            Ok(records) => {
                let _ = tx.send(FeedMessage::Stations(records));
                return;
            }
            Err(error) => {
                pool.advance();
                let _ = tx.send(FeedMessage::Failed {
                    what: "測站清單",
                    reason: error.to_string(),
                });
            }
        }
    }
}

/// 抓報告清單。
async fn fetch_reports(http: &reqwest::Client, tx: &Sender<FeedMessage>) {
    let mut pool = HostPool::new(&CORE_HOSTS);
    for _ in 0..CORE_HOSTS.len() {
        let host = pool.current();
        match report::fetch_list(http, host, REPORT_COUNT).await {
            Ok(list) => {
                let _ = tx.send(FeedMessage::Reports(list));
                return;
            }
            Err(error) => {
                pool.advance();
                let _ = tx.send(FeedMessage::Failed {
                    what: "報告清單",
                    reason: error.to_string(),
                });
            }
        }
    }
}
