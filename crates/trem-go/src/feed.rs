//! 背景資料饋送 —— 把網路 I/O 從 UI 執行緒隔離開。
//!
//! 一條 tokio 執行緒負責：抓測站清單、抓報告清單、維持 SSE 串流。
//! 收到的事件透過 `std::sync::mpsc` 交給 UI，UI 每幀把佇列清空。
//!
//! 地震報告重播（舊版 `ReplayControler`、TREM-Lite `replay.ts`）也走同一條
//! 執行緒：進入重播時收掉即時 SSE，改成依重播時鐘每秒輪詢 archive；背景另開
//! 一條只聽即時 EEW 的連線，真的發生新地震時切回即時。結束或使用者停止後
//! 再重新連回即時串流。
//!
//! 這個模組不碰任何 egui 的東西 —— 方便之後換成別的 GUI 或加 headless 模式。

use crate::clock;
use crate::config::Config;
use crate::eew::{Status, EEW_AUTHOR};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use trem_core::client::{Event, Mode};
use trem_core::endpoint::{HostPool, CORE_HOSTS, CORE_STATIC_HOSTS};
use trem_core::live::{LiveEvent, LiveStream};
use trem_core::model::{Eew, Report, ReportListItem, StationRecord};
use trem_core::replay::{self, PollPlan, ReplayClock};
use trem_core::report;
use trem_core::shake::{self, ShakeReport};
use trem_core::sse::{topic, LIVE_TOPICS};
use trem_core::station::parse_stations;

/// 喚醒 UI 重繪的回呼 —— 主執行緒與重播期間的即時監聽共用。
type Wake = Arc<dyn Fn() + Send + Sync>;

/// 資料 API 的請求逾時 —— 官方建議每個請求都設逾時。
const HTTP_TIMEOUT: Duration = Duration::from_secs(8);

/// 報告清單要抓幾筆。
const REPORT_COUNT: u32 = 30;

/// 重播每次輪詢的間隔 —— TREM-Lite `HTTP_TIMEOUT.LOOP` 是 1000 毫秒。
const REPLAY_INTERVAL: Duration = Duration::from_secs(1);
/// 重播開始前這麼久之內發震的預警，仍算重播期間發生的新地震。
const LIVE_EEW_GRACE_MS: u64 = 15_000;

/// 饋送執行緒傳給 UI 的訊息。
#[derive(Debug)]
pub enum FeedMessage {
    /// 串流已建立。
    Connected,
    /// 串流中斷，`delay` 秒後會重連。
    Reconnecting { delay: Duration },
    /// 串流上的一個事件。
    Event(Event),
    /// 重播 archive 的震度速報（JSON 格式，不是即時串流的 XML）。
    Shake(ShakeReport),
    /// 測站清單載入完成。
    Stations(Vec<StationRecord>),
    /// 報告清單載入完成。
    Reports(Vec<ReportListItem>),
    /// 單筆報告明細載入完成（含各鄉鎮震度）。
    ReportDetail(Box<Report>),
    /// 載入失敗（測站或報告）。
    Failed { what: &'static str, reason: String },
    /// 檔案重播開始。
    FileReplayStarted { start_ms: u64 },
    /// 重播結束；`report_id` 為 `None` 表示檔案重播。
    ReplayEnded { report_id: Option<String> },
    /// 重播期間收到即時的新預警（真的地震）—— UI 要切回即時。
    LiveEew(Vec<Eew>),
}

/// UI 傳給饋送執行緒的命令。
#[derive(Debug)]
enum FeedCommand {
    /// 開始（或切換到）某場報告的重播。
    StartReplay { start_ms: u64, report_id: String },
    /// 停止重播，回到即時串流。
    StopReplay,
}

/// 饋送的接收端。
pub struct Feed {
    rx: Receiver<FeedMessage>,
    commands: UnboundedSender<FeedCommand>,
    tx: Sender<FeedMessage>,
    handle: tokio::runtime::Handle,
    wake: Wake,
    /// 共用的 HTTP 客戶端：共用連線池、TLS session 與根憑證設定，不必每次重抓明細都重建。
    http: reqwest::Client,
}

impl Feed {
    /// 啟動背景執行緒。
    ///
    /// `wake` 在每次送出訊息後被呼叫 —— 傳 `egui::Context::request_repaint`
    /// 就能讓 UI 在有新資料時立刻重畫，而不必固定輪詢。
    pub fn spawn(wake: impl Fn() + Send + Sync + 'static) -> Self {
        let (tx, rx) = mpsc::channel();
        let (commands, command_rx) = unbounded_channel();
        let wake: Wake = Arc::new(wake);
        let http = reqwest::Client::builder()
            .timeout(HTTP_TIMEOUT)
            .build()
            .unwrap_or_default();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("無法建立饋送 runtime");
        let handle = runtime.handle().clone();
        let thread_tx = tx.clone();
        let thread_wake = Arc::clone(&wake);
        let thread_http = http.clone();
        std::thread::Builder::new()
            .name("trem-feed".to_string())
            .spawn(move || {
                runtime.block_on(run(thread_http, &thread_tx, &thread_wake, command_rx));
            })
            .expect("無法啟動背景執行緒");
        Self {
            rx,
            commands,
            tx,
            handle,
            wake,
            http,
        }
    }

    /// 把目前為止收到的訊息全部取出（不阻塞）。
    pub fn drain(&self) -> Vec<FeedMessage> {
        self.rx.try_iter().collect()
    }

    /// 開始重播（`start_ms` 是重播起點的 Unix 毫秒）。
    pub fn start_replay(&self, start_ms: u64, report_id: String) {
        let _ = self.commands.send(FeedCommand::StartReplay {
            start_ms,
            report_id,
        });
    }

    /// 停止重播，回到即時串流。
    pub fn stop_replay(&self) {
        let _ = self.commands.send(FeedCommand::StopReplay);
    }

    /// 在背景抓一筆報告明細，完成後回傳 [`FeedMessage::ReportDetail`]。
    pub fn fetch_report(&self, id: String) {
        let tx = self.tx.clone();
        let wake = Arc::clone(&self.wake);
        let http = self.http.clone();
        self.handle.spawn(async move {
            match fetch_one_report(&http, &id).await {
                Ok(report) => {
                    let _ = tx.send(FeedMessage::ReportDetail(Box::new(report)));
                    wake();
                }
                Err(reason) => log::warn!("報告 {id} 明細載入失敗：{reason}"),
            }
        });
    }
}

/// 饋送主迴圈：即時串流與重播之間切換。
async fn run(
    http: reqwest::Client,
    tx: &Sender<FeedMessage>,
    wake: &Wake,
    mut commands: UnboundedReceiver<FeedCommand>,
) {
    fetch_stations(&http, tx).await;
    fetch_reports(&http, tx.clone()).await;
    wake();

    let mut replay: Option<ReplaySession> = None;
    // 啟動時若 `replay/` 有影格，先跑檔案重播，播完再回到即時串流。
    if let Some(dir) = Config::replay_dir() {
        let frames = replay::list_frames(&dir);
        if !frames.is_empty() {
            log::info!(
                "找到 {} 個重播檔（{}），進入檔案重播",
                frames.len(),
                dir.display()
            );
            match run_file_replay(tx, wake, &mut commands, &frames).await {
                FileOutcome::Done => {
                    fetch_reports(&http, tx.clone()).await;
                    wake();
                }
                FileOutcome::Switch(request) => replay = Some(ReplaySession::new(request)),
            }
        }
    }
    loop {
        if let Some(session) = replay.take() {
            match run_replay(&http, tx, wake, &mut commands, session).await {
                ReplayOutcome::Done => {
                    // 重播期間可能出了新報告，回到即時前補抓一次清單。
                    fetch_reports(&http, tx.clone()).await;
                    wake();
                }
                ReplayOutcome::Switch(next) => replay = Some(next),
            }
            continue;
        }
        match run_live(&http, tx, wake, &mut commands).await {
            LiveOutcome::Replay(request) => replay = Some(ReplaySession::new(request)),
            LiveOutcome::Fatal => return,
        }
    }
}

/// 即時串流跑完的原因。
enum LiveOutcome {
    /// 收到開始重播的命令。
    Replay(ReplayRequest),
    /// 無法繼續（例如無法建立客戶端）。
    Fatal,
}

/// 開始重播的請求。
struct ReplayRequest {
    start_ms: u64,
    report_id: String,
}

/// 維持即時 SSE 串流，直到收到重播命令或無法繼續。
async fn run_live(
    http: &reqwest::Client,
    tx: &Sender<FeedMessage>,
    wake: &Wake,
    commands: &mut UnboundedReceiver<FeedCommand>,
) -> LiveOutcome {
    let mut live = match LiveStream::new(LIVE_TOPICS.to_vec(), Mode::Live) {
        Ok(live) => live,
        Err(error) => {
            let _ = tx.send(FeedMessage::Failed {
                what: "串流",
                reason: error.to_string(),
            });
            wake();
            return LiveOutcome::Fatal;
        }
    };

    loop {
        tokio::select! {
            command = commands.recv() => match command {
                Some(FeedCommand::StartReplay { start_ms, report_id }) => {
                    return LiveOutcome::Replay(ReplayRequest { start_ms, report_id });
                }
                Some(FeedCommand::StopReplay) => {}
                None => return LiveOutcome::Fatal,
            },
            event = live.next() => match event {
                LiveEvent::Event(event) => {
                    // 收到報告事件就重新抓清單 —— 報告是完整快照，不保證逐筆推送；
                    // 連外層解析失敗（Event::Bad）也照樣刷新，避免整筆更新被跳過。
                    let refresh = match &event {
                        Event::Report(_) => true,
                        Event::Bad { event, .. } => event.as_str() == topic::REPORT,
                        _ => false,
                    };
                    let _ = tx.send(FeedMessage::Event(event));
                    wake();
                    if refresh {
                        spawn_fetch_reports(http, tx, wake);
                    }
                }
                LiveEvent::Connected { .. } => {
                    let _ = tx.send(FeedMessage::Connected);
                    wake();
                    // 伺服器不會重送連線前的舊報告；每次（重新）連上都補抓一次清單，
                    // 對齊 TREM-Lite 在 StreamUp 時抓清單的做法，避免斷線期間漏掉新報告。
                    spawn_fetch_reports(http, tx, wake);
                }
                LiveEvent::Reconnecting { delay, .. } => {
                    let _ = tx.send(FeedMessage::Reconnecting { delay });
                    wake();
                    // 退避期間仍要能接收重播命令。
                    let sleep = tokio::time::sleep(delay);
                    tokio::pin!(sleep);
                    loop {
                        tokio::select! {
                            _ = &mut sleep => break,
                            command = commands.recv() => match command {
                                Some(FeedCommand::StartReplay { start_ms, report_id }) => {
                                    return LiveOutcome::Replay(ReplayRequest { start_ms, report_id });
                                }
                                Some(FeedCommand::StopReplay) => {}
                                None => return LiveOutcome::Fatal,
                            },
                        }
                    }
                }
            },
        }
    }
}

/// 一場重播的狀態。
struct ReplaySession {
    start_ms: u64,
    report_id: String,
    /// 進入重播當下的本機時間（毫秒）。
    local_ms: u64,
    /// 已輪詢次數（從 1 起算）。
    count: u64,
}

impl ReplaySession {
    fn new(request: ReplayRequest) -> Self {
        Self {
            start_ms: request.start_ms,
            report_id: request.report_id,
            local_ms: clock::now_millis(),
            count: 0,
        }
    }
}

/// 離開作用域時自動取消背景任務。
struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// 重播期間在背景聽即時 EEW；真的出現新預警就送出快照並結束。
///
/// 連線當下的快照可能含重播前就存在的舊預警，所以用「沒見過的 id + 發震時間
/// 在重播開始前後」判斷是不是重播期間才發生的新地震。
async fn watch_live_eew(tx: Sender<FeedMessage>, wake: Wake, started_real_ms: u64) {
    let mut live = match LiveStream::new(vec![topic::EEW], Mode::Live) {
        Ok(live) => live,
        Err(error) => {
            log::warn!("重播期間的即時預警監聽建立失敗：{error}");
            return;
        }
    };
    let mut seen: HashSet<String> = HashSet::new();
    loop {
        match live.next().await {
            LiveEvent::Connected { .. } => {}
            LiveEvent::Reconnecting { delay, .. } => tokio::time::sleep(delay).await,
            LiveEvent::Event(Event::Eew(list)) => {
                let mut fresh = false;
                for eew in &list {
                    if eew.author != EEW_AUTHOR || eew.eq.time == 0 {
                        continue;
                    }
                    if !seen.insert(eew.id.clone()) {
                        continue;
                    }
                    // 重播前就存在的舊預警不算，只有重播開始前後才發震的才算新地震。
                    if Status::from_code(eew.status) != Status::Cancel
                        && eew.eq.time.saturating_add(LIVE_EEW_GRACE_MS) >= started_real_ms
                    {
                        fresh = true;
                    }
                }
                if fresh {
                    let _ = tx.send(FeedMessage::LiveEew(list));
                    wake();
                    return;
                }
            }
            LiveEvent::Event(_) => {}
        }
    }
}

/// 重播跑完的原因。
enum ReplayOutcome {
    /// 停止或到期，回到即時串流。
    Done,
    /// 使用者改按另一場報告的重播。
    Switch(ReplaySession),
}

/// 依重播時鐘每秒輪詢 archive，直到停止、切換報告或滿 600 秒。
async fn run_replay(
    http: &reqwest::Client,
    tx: &Sender<FeedMessage>,
    wake: &Wake,
    commands: &mut UnboundedReceiver<FeedCommand>,
    mut session: ReplaySession,
) -> ReplayOutcome {
    let replay_clock = ReplayClock::new(session.start_ms, session.local_ms);
    // 重播期間仍在背景聽即時 EEW，真的發生新地震才能切回即時。
    let _watcher = AbortOnDrop(tokio::spawn(watch_live_eew(
        tx.clone(),
        Arc::clone(wake),
        clock::now_millis(),
    )));
    loop {
        let local = clock::now_millis();
        if replay_clock.expired(local) {
            let _ = tx.send(FeedMessage::ReplayEnded {
                report_id: Some(session.report_id.clone()),
            });
            wake();
            return ReplayOutcome::Done;
        }

        session.count += 1;
        let plan = replay::poll_plan(session.count);
        poll_once(http, tx, replay_clock.now(local), plan).await;
        wake();

        // 固定每秒一次；等待期間仍可接收停止或切換報告的命令。
        let sleep = tokio::time::sleep(REPLAY_INTERVAL);
        tokio::pin!(sleep);
        tokio::select! {
            _ = &mut sleep => {}
            command = commands.recv() => match command {
                Some(FeedCommand::StartReplay { start_ms, report_id }) => {
                    return ReplayOutcome::Switch(ReplaySession {
                        start_ms,
                        report_id,
                        local_ms: clock::now_millis(),
                        count: 0,
                    });
                }
                Some(FeedCommand::StopReplay) => {
                    let _ = tx.send(FeedMessage::ReplayEnded {
                        report_id: Some(session.report_id.clone()),
                    });
                    wake();
                    return ReplayOutcome::Done;
                }
                None => return ReplayOutcome::Done,
            },
        }
    }
}

/// 檔案重播跑完的原因。
enum FileOutcome {
    /// 播完或使用者停止。
    Done,
    /// 使用者改按某場報告的重播。
    Switch(ReplayRequest),
}

/// 依序播放 `replay/` 的影格，每秒一格，直到播完、停止或切換報告。
async fn run_file_replay(
    tx: &Sender<FeedMessage>,
    wake: &Wake,
    commands: &mut UnboundedReceiver<FeedCommand>,
    frames: &[(u64, PathBuf)],
) -> FileOutcome {
    let Some(&(start_ms, _)) = frames.first() else {
        return FileOutcome::Done;
    };
    // 檔案重播期間同樣在背景聽即時 EEW。
    let _watcher = AbortOnDrop(tokio::spawn(watch_live_eew(
        tx.clone(),
        Arc::clone(wake),
        clock::now_millis(),
    )));
    let _ = tx.send(FeedMessage::FileReplayStarted { start_ms });
    wake();

    for (_, path) in frames {
        match std::fs::read_to_string(path) {
            Ok(text) => match replay::parse_frame(&text) {
                Ok(frame) => {
                    if let Some(rts) = frame.rts {
                        let _ = tx.send(FeedMessage::Event(Event::Rts(rts)));
                    }
                    // 每格都送一次快照（即使是空的），讓過期預警能被清掉。
                    let _ = tx.send(FeedMessage::Event(Event::Eew(frame.eew)));
                    for report in frame.intensity {
                        let _ = tx.send(FeedMessage::Shake(report));
                    }
                    wake();
                }
                Err(error) => log::warn!("重播檔 {} 解析失敗，略過：{error}", path.display()),
            },
            Err(error) => log::warn!("重播檔 {} 讀取失敗，略過：{error}", path.display()),
        }

        // 每秒一格；等待期間仍可接收停止或切換報告的命令。
        let sleep = tokio::time::sleep(REPLAY_INTERVAL);
        tokio::pin!(sleep);
        tokio::select! {
            _ = &mut sleep => {}
            command = commands.recv() => match command {
                Some(FeedCommand::StartReplay { start_ms, report_id }) => {
                    return FileOutcome::Switch(ReplayRequest { start_ms, report_id });
                }
                Some(FeedCommand::StopReplay) => {
                    let _ = tx.send(FeedMessage::ReplayEnded { report_id: None });
                    wake();
                    return FileOutcome::Done;
                }
                None => return FileOutcome::Done,
            },
        }
    }

    let _ = tx.send(FeedMessage::ReplayEnded { report_id: None });
    wake();
    FileOutcome::Done
}

/// 抓重播時鐘當下的那一秒：RTS、EEW 每次都抓，震度速報依 `plan`。
async fn poll_once(http: &reqwest::Client, tx: &Sender<FeedMessage>, now_ms: u64, plan: PollPlan) {
    // TREM-Lite 用 `Math.round(time / 1000)` 取秒。
    let second = (now_ms + 500) / 1_000;
    let rts_path = format!("/api/v3/trem/rts/{second}");
    let eew_path = format!("/api/v2/eq/eew/{second}");
    let (rts, eew) = tokio::join!(get_core(http, &rts_path), get_core(http, &eew_path));

    if let Some(text) = rts {
        match replay::parse_rts(&text) {
            Ok(Some(frame)) => {
                let _ = tx.send(FeedMessage::Event(Event::Rts(frame)));
            }
            Ok(None) => {}
            Err(error) => log::warn!("重播 RTS 解析失敗：{error}"),
        }
    }
    if let Some(text) = eew {
        match replay::parse_eew(&text) {
            Ok(list) => {
                let _ = tx.send(FeedMessage::Event(Event::Eew(list)));
            }
            Err(error) => log::warn!("重播 EEW 解析失敗：{error}"),
        }
    }
    if plan.intensity {
        let path = format!("/api/v3/trem/intensity/{second}");
        if let Some(text) = get_core(http, &path).await {
            for report in shake::parse_archive(&text) {
                let _ = tx.send(FeedMessage::Shake(report));
            }
        }
    }
}

/// 從 Core 節點抓一份 archive 文字；失敗時換下一個 host 重試。
async fn get_core(http: &reqwest::Client, path: &str) -> Option<String> {
    let mut pool = HostPool::new(&CORE_HOSTS);
    for _ in 0..CORE_HOSTS.len() {
        let host = pool.current();
        match http.get(format!("{host}{path}")).send().await {
            Ok(response) if response.status().is_success() => match response.text().await {
                Ok(text) => return Some(text),
                Err(error) => log::warn!("重播 {path} 讀取失敗：{error}"),
            },
            Ok(response) => log::warn!("重播 {path} 回 HTTP {}", response.status().as_u16()),
            Err(error) => log::warn!("重播 {path} 連線失敗：{error}"),
        }
        pool.advance();
    }
    None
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

/// 在背景補抓一次報告清單，不阻塞 SSE 事件讀取。
fn spawn_fetch_reports(http: &reqwest::Client, tx: &Sender<FeedMessage>, wake: &Wake) {
    let http = http.clone();
    let tx = tx.clone();
    let wake = Arc::clone(wake);
    tokio::spawn(async move {
        fetch_reports(&http, tx).await;
        wake();
    });
}

/// 抓報告清單，順便抓最新一筆的明細讓閒置地圖能立刻畫出震央與鄉鎮震度。
async fn fetch_reports(http: &reqwest::Client, tx: Sender<FeedMessage>) {
    let mut pool = HostPool::new(&CORE_HOSTS);
    for _ in 0..CORE_HOSTS.len() {
        let host = pool.current();
        match report::fetch_list(http, host, REPORT_COUNT).await {
            Ok(list) => {
                let latest = list.first().map(|item| item.id.clone());
                let _ = tx.send(FeedMessage::Reports(list));
                if let Some(id) = latest {
                    if let Ok(detail) = fetch_one_report(http, &id).await {
                        let _ = tx.send(FeedMessage::ReportDetail(Box::new(detail)));
                    }
                }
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

/// 抓單筆報告明細（依序嘗試 Core 節點）。
async fn fetch_one_report(http: &reqwest::Client, id: &str) -> Result<Report, String> {
    let mut pool = HostPool::new(&CORE_HOSTS);
    let mut last = "沒有可用的節點".to_string();
    for _ in 0..CORE_HOSTS.len() {
        match report::fetch_one(http, pool.current(), id).await {
            Ok(report) => return Ok(report),
            Err(error) => {
                last = error.to_string();
                pool.advance();
            }
        }
    }
    Err(last)
}
