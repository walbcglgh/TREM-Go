//! 主畫面 —— 版面對齊 TREM-Tauri 舊版。
//!
//! 舊版的結構是：整個視窗鋪滿地圖，右側浮著卡片（狀態膠囊、近期地震報告、
//! 即時地震資料），左上角是「主頁」膠囊與圓形圖示按鈕，左下角是時間。
//! 這裡用 egui 的 `CentralPanel` 畫地圖、`Area` 疊浮動層，重現同一個版面。

use crate::audio::{Audio, Clip};
use crate::boxes;
use crate::clf::ClfModel;
use crate::clock;
use crate::config::Config;
use crate::eew::{ActiveEew, EewBoard, Signal, Status};
use crate::estimate::{distance_km, epicenter_distance, local_countdown};
use crate::feed::{Feed, FeedMessage};
use crate::geo::{project, region_names, region_towns, MapView, RegionTown};
use crate::map::{Map, MapStyle, TOWN_ZOOM_THRESHOLD};
use crate::ml::MlModel;
use crate::rts_audio::RtsAudio;
use crate::theme;
use crate::travel::TravelTable;
use crate::tray::{Tray, TrayAction};
use crate::update::{self, UpdateEvent};
use crate::wavefront;
use egui::{
    pos2, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Response, RichText, ScrollArea, Sense,
    Stroke, Ui, UserAttentionType, Vec2, ViewportCommand, WindowLevel,
};
use std::collections::HashMap;
use trem_core::client::Event;
use trem_core::intensity::level_from_float;
use trem_core::model::{CityIntensity, Report, ReportListItem, RtsStationRaw, StationRecord};
use trem_core::replay::{self, ReplayClock};
use trem_core::report;
use trem_core::shake::{parse as parse_shake, ShakeReport};

/// 右側面板的寬度。
const SIDE_WIDTH: f32 = 280.0;
/// 浮動層與視窗邊緣的距離。
const EDGE: f32 = 14.0;
/// 測站圓點的基準半徑。
const STATION_RADIUS: f32 = 4.5;
/// EEW 資訊卡標題內層的高度（震度方塊 72 + 間距 4 + 頁尾 16 + 上下留白 16）。
const EEW_BODY_HEIGHT: f32 = 108.0;

/// 連線狀態。
#[derive(Debug, Clone, PartialEq)]
enum Connection {
    Connecting,
    Connected,
    Replaying,
    Reconnecting { delay_secs: f32 },
}

impl Connection {
    /// 狀態頁用的簡短文字 —— 不提節點名稱。
    fn status_label(&self) -> &'static str {
        match self {
            Self::Connecting => "連線中…",
            Self::Connected => "已連線 Live",
            Self::Replaying => "重播中（即時連線暫停）",
            Self::Reconnecting { .. } => "重新連線中",
        }
    }

    /// 狀態頁的補充說明 —— 只講幾秒後重試，不提節點名稱。
    fn status_hint(&self) -> Option<String> {
        match self {
            Self::Reconnecting { delay_secs } => {
                Some(format!("將在 {:.0} 秒後重試", delay_secs.max(1.0)))
            }
            _ => None,
        }
    }

    /// 狀態小圓的顏色：連上為綠，重播為灰，其餘為紅。
    fn status_color(&self) -> Color32 {
        match self {
            Self::Connected => theme::BOX[0],
            Self::Replaying => theme::MUTED,
            _ => theme::ALERT,
        }
    }
}

/// 進行中的重播。
struct ReplayUi {
    /// 正在重播的報告編號；檔案重播為 `None`。
    report_id: Option<String>,
    /// 重播時鐘 —— 預警過期、取消超時都依它判斷。
    clock: ReplayClock,
    /// 檔案重播的總秒數（影格數）；報告重播為 `None`。
    file_total_secs: Option<u64>,
}

/// 一個測站。
struct Station {
    id: String,
    plane: Vec2,
    /// 經緯度 —— 算最近地震與所屬偵測框用。
    lat: f64,
    lon: f64,
    /// 測站落在哪個偵測框。
    box_id: Option<u32>,
    working: bool,
    /// 鄉鎮代碼對應的（縣市, 鄉鎮）。
    place: Option<(String, String)>,
}

/// 最大觀測震度清單的一列 —— 一個鄉鎮的最高級數。
struct Observed {
    county: String,
    town: String,
    level: u8,
}

/// 所在地預估卡的資料。
struct LocalEstimate {
    /// 所在地的預估震度級數。
    level: u8,
    /// P 波倒數（秒，`<= 0` 代表已抵達）。
    p_left: i64,
    /// S 波倒數（秒，`<= 0` 代表已抵達）。
    s_left: i64,
}

/// 設定視窗的頁籤。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum SettingsTab {
    #[default]
    General,
    Alerts,
    Audio,
    Status,
    Update,
    About,
}

impl SettingsTab {
    const ALL: [Self; 6] = [
        Self::General,
        Self::Alerts,
        Self::Audio,
        Self::Status,
        Self::Update,
        Self::About,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::General => "一般",
            Self::Alerts => "警報",
            Self::Audio => "音效",
            Self::Status => "狀態",
            Self::Update => "更新",
            Self::About => "關於",
        }
    }
}

/// 「更新」頁的狀態。
#[derive(Debug, Clone, Default)]
enum UpdateState {
    /// 還沒檢查過。
    #[default]
    Idle,
    /// 正在檢查有沒有新版本。
    Checking,
    /// 已經是最新版。
    UpToDate { current: String },
    /// 有新版本，等使用者決定要不要下載。
    Available { version: String },
    /// 正在下載更新。
    Downloading { version: String },
    /// 下載完成、等待重新啟動套用。
    Staged { version: String },
    /// 檢查或下載失敗。
    Failed { what: &'static str, reason: String },
}

impl UpdateState {
    /// 已下載完成、等待重新啟動的版本。
    fn staged(&self) -> Option<&str> {
        match self {
            Self::Staged { version } => Some(version),
            _ => None,
        }
    }
}

/// 設定視窗的狀態。
#[derive(Default)]
struct SettingsUi {
    open: bool,
    tab: SettingsTab,
    /// 所在地獨立視窗是否開啟。
    location_open: bool,
    area_query: String,
}

/// 設定視窗收集的變更，離開視窗後一次套用。
#[derive(Default)]
struct SettingsChanges {
    save: bool,
    area_changed: bool,
    autostart: Option<bool>,
}

/// 設定視窗的原生視窗 ID。
fn settings_viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("trem-settings")
}

/// 主應用程式。
pub struct TremGo {
    ctx: egui::Context,
    map: Map,
    view: MapView,
    feed: Feed,
    /// TOML 設定檔。
    config: Config,
    /// 音效執行緒的把手。
    audio: Audio,
    /// 鄉鎮代碼 →（縣市, 鄉鎮）。
    names: HashMap<u32, (String, String)>,
    /// 攤平的鄉鎮清單 —— 地震學計算用。
    towns: Vec<RegionTown>,
    /// P/S 走時表。
    travel: TravelTable,
    /// ML 震度預估模型；載入失敗時為 `None`，會退回舊版衰減式。
    ml: Option<MlModel>,
    /// ML 震度分類器（CLF）；載入失敗時為 `None`。
    clf: Option<ClfModel>,
    /// 目前 EEW 的所在地 10 類震度機率：`(eew id, serial, 機率)`。
    clf_probs: Option<(String, u32, [f32; 10])>,
    /// 生效中的強震即時警報。
    board: EewBoard,
    stations: Vec<Station>,
    /// 各測站的即時讀數，鍵為裝置 ID。
    reading: HashMap<String, RtsStationRaw>,
    /// RTS 測站音效狀態機（PGA／震度門檻）。
    rts_audio: RtsAudio,
    /// RTS 自行追蹤中的地震 `[lat, lon, depth_km, origin_s]`。
    rts_eq: Vec<[f64; 4]>,
    reports: Vec<ReportListItem>,
    /// 收到的報告明細，鍵為報告編號。
    report_details: HashMap<String, Report>,
    /// 使用者在報告列表選中的報告編號。
    selected_report: Option<String>,
    /// 最新的震度速報（收到更新報數才覆蓋）。
    shake: Option<ShakeReport>,
    connection: Connection,
    /// 滑鼠懸停的鄉鎮（`map.towns` 的索引）與畫面座標。
    hovered_town: Option<(usize, Pos2)>,
    /// 地圖的畫面範圍。
    map_rect: Rect,
    /// 底圖著色版本 —— 變動時才重算 mesh。
    revision: u64,
    /// 是否已經依實際視窗大小調整過預設視角。
    fitted: bool,
    notice: Option<String>,
    /// 是否已經試過建立系統匣圖示。
    tray_checked: bool,
    /// 系統匣圖示（建立失敗就沒有）。
    tray: Option<Tray>,
    /// 主視窗目前是否顯示（給系統匣切換用）。
    window_visible: bool,
    /// 子母畫面視窗目前是否開著。
    pip_open: bool,
    /// 使用者按了子母畫面的關閉 —— 記住是哪一場預警，換場才再顯示。
    pip_dismissed_for: Option<String>,
    /// 進行中的地震報告重播（沒有就是即時模式）。
    replay: Option<ReplayUi>,
    /// 更新器。
    updater: update::Updater,
    /// 「更新」頁的狀態（也包含已下載完成、等待重新啟動的版本）。
    update_state: UpdateState,
    /// 最後一個資料事件的時間（毫秒）—— 判斷更新重啟的安靜時段。
    last_event_ms: u64,
    /// 報告列表是否展開顯示全部。
    reports_expanded: bool,
    /// 上次按「複製」的時間（毫秒）—— 短暫顯示「已複製」。
    copied_at: Option<u64>,
    /// 設定視窗。
    settings: SettingsUi,
}

impl TremGo {
    /// 建立應用程式並啟動背景饋送。
    pub fn new(ctx: &egui::Context, config: Config) -> Result<Self, String> {
        let map = Map::load()?;
        let regions = crate::geo::load_regions()?;
        let names = region_names(&regions);
        let towns = region_towns(&regions);
        let travel = TravelTable::builtin()?;
        let (ml, notice) = match MlModel::new(towns.len()) {
            Ok(model) => (Some(model), None),
            Err(error) => {
                log::warn!("ML 模型不可用，改用舊版衰減式：{error}");
                (None, Some(format!("ML 模型載入失敗：{error}")))
            }
        };
        // CLF 只用來算所在地的機率，batch 固定 1。
        let clf = match ClfModel::new(1) {
            Ok(model) => Some(model),
            Err(error) => {
                log::warn!("CLF 模型不可用：{error}");
                None
            }
        };
        if config.behavior.always_on_top {
            ctx.send_viewport_cmd(ViewportCommand::WindowLevel(WindowLevel::AlwaysOnTop));
        }

        let wake = ctx.clone();
        let feed = Feed::spawn(move || wake.request_repaint());
        let updater = update::Updater::spawn(config.update.clone(), {
            let wake = ctx.clone();
            move || wake.request_repaint()
        });

        Ok(Self {
            ctx: ctx.clone(),
            map,
            view: MapView::taiwan(),
            feed,
            config,
            audio: Audio::spawn(),
            names,
            towns,
            travel,
            ml,
            clf,
            clf_probs: None,
            board: EewBoard::default(),
            stations: Vec::new(),
            reading: HashMap::new(),
            rts_audio: RtsAudio::default(),
            rts_eq: Vec::new(),
            reports: Vec::new(),
            report_details: HashMap::new(),
            selected_report: None,
            shake: None,
            connection: Connection::Connecting,
            hovered_town: None,
            map_rect: Rect::NOTHING,
            revision: 0,
            fitted: false,
            notice,
            tray_checked: false,
            tray: None,
            window_visible: true,
            pip_open: false,
            pip_dismissed_for: None,
            replay: None,
            updater,
            update_state: UpdateState::Idle,
            last_event_ms: clock::now_millis(),
            reports_expanded: false,
            copied_at: None,
            settings: SettingsUi::default(),
        })
    }

    /// 讓臺灣本島塞進畫面，並避開右側面板。
    fn fit_taiwan(&mut self) {
        if self.map_rect.width() <= 0.0 || self.map_rect.height() <= 0.0 {
            return;
        }
        let visible = Rect::from_min_max(
            self.map_rect.min,
            Pos2::new(
                (self.map_rect.max.x - SIDE_WIDTH - EDGE * 2.0).max(self.map_rect.min.x + 1.0),
                self.map_rect.max.y,
            ),
        );
        // 縣市資料含東沙島（北緯 10°）與馬祖（北緯 26°），直接拿它的 bounds 會把
        // 台灣本島縮成一小點或整張往北偏。這裡用本島加澎湖的經緯度範圍，投影成平面座標再 fit。
        let island = Rect::from_min_max(
            project(119.3, 25.35).to_pos2(),
            project(122.1, 21.85).to_pos2(),
        );
        self.view.fit(island, self.map_rect, visible, 16.0);
    }

    /// 第一報時把地圖移到受影響鄉鎮（舊版 `focusEew`）。
    fn focus_map_on_eew(&mut self, eew: &ActiveEew) {
        if self.map_rect.width() <= 0.0 || self.map_rect.height() <= 0.0 {
            return;
        }
        let mut min = project(eew.lon, eew.lat);
        let mut max = min;
        for district in &self.map.towns.districts {
            let Some(code) = district.code else {
                continue;
            };
            if eew.level_of(code) == 0 {
                continue;
            }
            min.x = min.x.min(district.bounds.min.x);
            min.y = min.y.min(district.bounds.min.y);
            max.x = max.x.max(district.bounds.max.x);
            max.y = max.y.max(district.bounds.max.y);
        }
        let visible = Rect::from_min_max(
            self.map_rect.min,
            Pos2::new(
                (self.map_rect.max.x - SIDE_WIDTH - EDGE * 2.0).max(self.map_rect.min.x + 1.0),
                self.map_rect.max.y,
            ),
        );
        self.view.fit(
            Rect::from_min_max(Pos2::new(min.x, min.y), Pos2::new(max.x, max.y)),
            self.map_rect,
            visible,
            32.0,
        );
    }

    /// 把饋送佇列清空。
    fn pump(&mut self) {
        for message in self.feed.drain() {
            match message {
                FeedMessage::Connected => {
                    self.connection = Connection::Connected;
                }
                FeedMessage::Reconnecting { delay } => {
                    self.connection = Connection::Reconnecting {
                        delay_secs: delay.as_secs_f32(),
                    };
                }
                FeedMessage::Stations(records) => self.set_stations(records),
                FeedMessage::Reports(list) => self.reports = list,
                FeedMessage::Failed { what, reason } => {
                    self.notice = Some(format!("{what}載入失敗：{reason}"));
                }
                FeedMessage::Event(event) => {
                    self.last_event_ms = clock::now_millis();
                    self.on_event(event);
                }
                FeedMessage::Shake(report) => {
                    self.last_event_ms = clock::now_millis();
                    self.apply_shake(report);
                }
                FeedMessage::FileReplayStarted {
                    start_ms,
                    total_secs,
                } => {
                    self.enter_file_replay(start_ms, total_secs);
                }
                FeedMessage::ReplayEnded { report_id } => {
                    self.on_replay_ended(report_id.as_deref());
                }
                FeedMessage::LiveEew(list) => {
                    // 重播期間真的發生地震 —— 立刻停止重播、切回即時時鐘與真實預警。
                    if self.replay.is_some() {
                        self.stop_replay();
                    }
                    self.last_event_ms = clock::now_millis();
                    self.on_event(Event::Eew(list));
                }
            }
        }
        for event in self.updater.drain() {
            match event {
                UpdateEvent::Checking => self.update_state = UpdateState::Checking,
                UpdateEvent::UpToDate { current } => {
                    self.update_state = UpdateState::UpToDate { current };
                }
                UpdateEvent::Available { version } => {
                    self.update_state = UpdateState::Available { version };
                }
                UpdateEvent::Downloading { version } => {
                    self.update_state = UpdateState::Downloading { version };
                }
                UpdateEvent::Staged { version } => {
                    self.update_state = UpdateState::Staged { version };
                    self.last_event_ms = clock::now_millis();
                }
                UpdateEvent::Failed { what, reason } => {
                    self.update_state = UpdateState::Failed { what, reason };
                }
            }
        }
    }

    /// 目前的時間（毫秒）—— 重播時是重播時鐘，否則就是本機時鐘。
    fn now_ms(&self) -> u64 {
        match &self.replay {
            Some(replay) => replay.clock.now(clock::now_millis()),
            None => clock::now_millis(),
        }
    }

    /// 套用一則震度速報：同一場看報數，不同場看 id。
    fn apply_shake(&mut self, report: ShakeReport) {
        let newer = self.shake.as_ref().is_none_or(|current| {
            report.id > current.id || (report.id == current.id && report.serial >= current.serial)
        });
        if newer {
            self.shake = Some(report);
            self.revision += 1;
        }
    }

    /// 清掉即時／重播的暫態 —— 進出重播時什麼都不該跨過邊界。
    fn reset_live_state(&mut self) {
        self.board = EewBoard::default();
        self.reading.clear();
        self.rts_eq.clear();
        self.rts_audio = RtsAudio::default();
        self.clf_probs = None;
        self.shake = None;
        self.connection = Connection::Connecting;
        self.revision += 1;
    }

    /// 進入重播：記住重播時鐘並清掉即時資料。
    fn enter_replay(&mut self, report_id: String, start_ms: u64) {
        self.replay = Some(ReplayUi {
            report_id: Some(report_id),
            clock: ReplayClock::new(start_ms, clock::now_millis()),
            file_total_secs: None,
        });
        self.reset_live_state();
        self.connection = Connection::Replaying;
    }

    /// 進入檔案重播（啟動時在 `replay/` 找到影格）。
    fn enter_file_replay(&mut self, start_ms: u64, total_secs: u64) {
        self.replay = Some(ReplayUi {
            report_id: None,
            clock: ReplayClock::new(start_ms, clock::now_millis()),
            file_total_secs: Some(total_secs),
        });
        self.reset_live_state();
        self.connection = Connection::Replaying;
    }

    /// 離開重播：回到即時模式，等待串流重連。
    fn leave_replay(&mut self) {
        if self.replay.take().is_some() {
            self.reset_live_state();
        }
    }

    /// 開始（或切換）某份報告的重播。
    fn toggle_replay(&mut self, report_id: &str) {
        if self
            .replay
            .as_ref()
            .is_some_and(|replay| replay.report_id.as_deref() == Some(report_id))
        {
            self.stop_replay();
            return;
        }
        let Some(time) = self
            .reports
            .iter()
            .find(|item| item.id == report_id)
            .map(|item| item.time)
        else {
            return;
        };
        let start = replay::start_time(time);
        self.feed.start_replay(start, report_id.to_string());
        self.enter_replay(report_id.to_string(), start);
    }

    /// 停止重播（按下停止按鈕或再次點擊重播）。
    fn stop_replay(&mut self) {
        if self.replay.is_some() {
            self.feed.stop_replay();
            self.leave_replay();
        }
    }

    /// 背景回報重播結束（到期、停止或檔案播完）—— 直接回到待機狀態，不跳提示。
    fn on_replay_ended(&mut self, report_id: Option<&str>) {
        let matches = match (&self.replay, report_id) {
            (Some(replay), Some(id)) => replay.report_id.as_deref() == Some(id),
            (Some(replay), None) => replay.report_id.is_none(),
            _ => false,
        };
        if !matches {
            return;
        }
        self.leave_replay();
    }

    /// 更新重啟的安靜時段：沒有預警、測站觸發、重播，且最後事件已過 5 分鐘。
    fn update_quiet(&self) -> bool {
        self.replay.is_none()
            && self.board.active().is_empty()
            && !self.reading.values().any(RtsStationRaw::is_alert)
            && clock::now_millis().saturating_sub(self.last_event_ms) > update::QUIET_MS
    }

    /// 更新已就緒且安靜時自動重新啟動（TREM-Lite `update.ts`）。
    fn check_update_restart(&mut self) {
        if self.update_state.staged().is_none() || !self.config.update.auto_restart {
            return;
        }
        self.ctx
            .request_repaint_after(std::time::Duration::from_secs(1));
        if self.update_quiet() {
            log::info!("沒有預警與重播，重新啟動以套用更新");
            update::restart();
        }
    }

    fn set_stations(&mut self, records: Vec<StationRecord>) {
        self.stations = records
            .into_iter()
            .map(|record| Station {
                id: record.id,
                plane: project(record.lon, record.lat),
                lat: record.lat,
                lon: record.lon,
                box_id: boxes::box_of(record.lon, record.lat),
                working: record.work == 1,
                place: self.names.get(&record.code).cloned(),
            })
            .collect();
        self.revision += 1;
    }

    fn on_event(&mut self, event: Event) {
        match event {
            Event::Rts(frame) => {
                let alert = frame.stations.values().any(RtsStationRaw::is_alert);
                let signals = self.rts_audio.apply(&frame.stations, alert);
                if self.config.audio.enabled {
                    for signal in signals {
                        self.audio.play(signal.clip());
                    }
                }
                self.reading = frame.stations;
                self.rts_eq = frame.eq;
                self.revision += 1;
            }
            Event::Eew(list) => {
                let now = self.now_ms();
                let signals = self
                    .board
                    .apply_with_ml(&list, now, &self.towns, self.ml.as_ref());
                self.handle_signals(signals);
                self.refresh_clf();
                self.revision += 1;
            }
            Event::IntensityXml(xml) => match parse_shake(&xml) {
                Ok(report) => self.apply_shake(report),
                Err(error) => log::warn!("震度速報解析失敗：{error}"),
            },
            Event::Report(message) => {
                if self.config.audio.enabled {
                    self.audio.play(Clip::Report);
                }
                match serde_json::from_value::<Report>(message.data) {
                    Ok(report) => {
                        let row = ReportListItem {
                            id: report.id.clone(),
                            lat: report.lat,
                            lon: report.lon,
                            depth: report.depth,
                            loc: report.loc.clone(),
                            mag: report.mag,
                            time: report.time,
                            int: report.list.values().map(|city| city.int).max(),
                            trem: report.trem,
                            md5: None,
                        };
                        if let Some(existing) =
                            self.reports.iter_mut().find(|item| item.id == row.id)
                        {
                            *existing = row;
                        } else {
                            self.reports.push(row);
                        }
                        self.reports.sort_by_key(|a| std::cmp::Reverse(a.time));
                        self.report_details.insert(report.id.clone(), report);
                        self.revision += 1;
                    }
                    Err(error) => log::warn!("地震報告解析失敗：{error}"),
                }
            }
            Event::Info(_) | Event::Ping(_) => {}
            Event::Unknown(_) => {}
            Event::Unsubscribed { reason, .. } => {
                self.notice = Some(format!("即時資料訂閱被拒：{reason}"));
            }
            Event::Close(reason) => self.notice = Some(format!("伺服器關閉連線：{reason}")),
            Event::Bad { event, error } => {
                self.notice = Some(format!("事件 {event} 解析失敗：{error}"));
            }
        }
    }

    /// 處理預警生命週期的訊號 —— 音效、桌面通知與視窗行為對齊 Tauri 舊版。
    fn handle_signals(&mut self, signals: Vec<Signal>) {
        if signals.is_empty() {
            return;
        }
        // 重播時照樣播預警音效，但不要閃視窗、跳通知或把視窗釘在最上層。
        let replaying = self.replay.is_some();
        for signal in signals {
            match signal {
                Signal::Release { id, status } => {
                    let flash = self.config.behavior.flash_window_when_eew && !replaying;
                    // 舊版：新預警 Critical、更新 Informational、結束 Reset。
                    if flash {
                        self.ctx
                            .send_viewport_cmd(ViewportCommand::RequestUserAttention(
                                UserAttentionType::Critical,
                            ));
                    }
                    if self.config.audio.enabled {
                        self.audio.play(Clip::Cwa);
                    }

                    // 舊版：第一報且目前沒有其他預警 → 把視窗叫到前面。
                    let first = self.board.active().len() == 1
                        && self
                            .board
                            .active()
                            .first()
                            .is_some_and(|eew| eew.id == id && eew.serial == 1);
                    if first && self.config.behavior.focus_window_when_eew && !replaying {
                        self.ctx.send_viewport_cmd(ViewportCommand::Focus);
                    }
                    if first && self.config.behavior.focus_map_when_eew && !replaying {
                        if let Some(target) = self
                            .board
                            .active()
                            .iter()
                            .find(|eew| eew.id == id && eew.serial == 1)
                            .cloned()
                        {
                            self.focus_map_on_eew(&target);
                        }
                    }
                    if self.config.behavior.always_on_top_when_eew && !replaying {
                        self.ctx.send_viewport_cmd(ViewportCommand::WindowLevel(
                            WindowLevel::AlwaysOnTop,
                        ));
                    }
                    if let Some(eew) = self
                        .board
                        .active()
                        .iter()
                        .find(|eew| eew.id == id)
                        .filter(|_| !replaying)
                    {
                        notify_eew(eew, status);
                    }
                }
                Signal::Update { status } => {
                    if self.config.behavior.flash_window_when_eew && !replaying {
                        self.ctx
                            .send_viewport_cmd(ViewportCommand::RequestUserAttention(
                                UserAttentionType::Informational,
                            ));
                    }
                    if self.config.audio.enabled {
                        if status == Status::Cancel {
                            self.audio.play(Clip::Cancel);
                        } else {
                            self.audio.play(Clip::Update);
                        }
                    }
                }
                Signal::End => {
                    if self.board.active().is_empty() {
                        self.clf_probs = None;
                        if !replaying {
                            self.ctx
                                .send_viewport_cmd(ViewportCommand::RequestUserAttention(
                                    UserAttentionType::Reset,
                                ));
                            if self.config.behavior.always_on_top_when_eew
                                && !self.config.behavior.always_on_top
                            {
                                self.ctx.send_viewport_cmd(ViewportCommand::WindowLevel(
                                    WindowLevel::Normal,
                                ));
                            }
                        }
                    }
                }
            }
        }
        self.revision += 1;
    }

    /// 測站的震度級數（沒有讀數回傳 `None`）。
    fn station_level(&self, id: &str) -> Option<u8> {
        self.reading.get(id).map(|raw| level_from_float(raw.i))
    }

    fn county_colors(&self) -> Vec<Color32> {
        vec![theme::SURFACE_VARIANT; self.map.counties.districts.len()]
    }

    /// 震度速報中某個鄉鎮的級數。
    fn shake_level(&self, code: u32) -> Option<u8> {
        let shake = self.shake.as_ref()?;
        shake
            .area
            .iter()
            .find_map(|(level, codes)| codes.contains(&code).then_some(*level))
    }

    /// 鄉鎮的填色與邊框色 —— 有 EEW 時依預估震度上色，CWA 公布的區域加白框。
    fn town_style(&self) -> (Vec<Color32>, Option<Vec<Color32>>) {
        let count = self.map.towns.districts.len();
        let Some(eew) = self.board.current(self.now_ms()) else {
            let mut colors = vec![theme::SURFACE_VARIANT; count];
            if self.shake.is_some() {
                for (index, district) in self.map.towns.districts.iter().enumerate() {
                    let Some(code) = district.code else {
                        continue;
                    };
                    if let Some(level) = self.shake_level(code) {
                        colors[index] = theme::INTENSITY[level.min(9) as usize];
                    }
                }
            }
            return (colors, None);
        };
        let mut colors = vec![theme::SURFACE_VARIANT; count];
        let mut strokes = vec![theme::TOWN_OUTLINE; count];
        for (index, district) in self.map.towns.districts.iter().enumerate() {
            let Some(code) = district.code else {
                continue;
            };
            let level = eew.level_of(code);
            if level > 0 {
                colors[index] = theme::INTENSITY[level as usize];
            }
            if eew.area.contains_key(&code) {
                strokes[index] = theme::TEXT;
            }
        }
        (colors, Some(strokes))
    }

    // ---- 版面 ------------------------------------------------------------

    /// 地圖：整個視窗。
    fn map_panel(&mut self, ui: &mut Ui) {
        let rect = ui.available_rect_before_wrap();
        self.map_rect = rect;
        if !self.fitted {
            self.fitted = true;
            self.fit_taiwan();
        }

        let (response, painter) = ui.allocate_painter(rect.size(), Sense::click_and_drag());
        painter.rect_filled(rect, CornerRadius::ZERO, theme::BACKGROUND);

        self.handle_map_input(ui, &response, rect);

        // S 波的漸層填在底圖之下 —— 陸地會被鄉鎮的預估震度蓋住，海面上才看得到。
        self.paint_wave_fills(&painter, rect);

        let county_colors = self.county_colors();
        let (town_colors, town_strokes) = self.town_style();
        let eew_active = !self.board.active().is_empty();
        let style = MapStyle {
            county_colors: &county_colors,
            town_colors: &town_colors,
            town_strokes: town_strokes.as_deref(),
            hide_counties: eew_active,
            force_towns: eew_active,
        };
        self.map
            .paint(&painter, self.view, rect, self.revision, &style);

        self.paint_waves(&painter, rect);
        self.paint_boxes(&painter, rect);
        self.paint_stations(&painter, rect);
        self.paint_report(&painter, rect);
        self.paint_home_marker(&painter, rect);
    }

    /// S 波的徑向漸層（底圖之前）。
    fn paint_wave_fills(&self, painter: &egui::Painter, rect: Rect) {
        let now = self.now_ms();
        for eew in self.board.active() {
            let wave = self.travel.ps_wave_dist(eew.depth, eew.origin_ms, now);
            wavefront::paint_s_fill(painter, eew, &wave, self.view, rect);
        }
    }

    /// P/S 波前圓與震央叉叉（底圖之後）。
    fn paint_waves(&self, painter: &egui::Painter, rect: Rect) {
        let now = self.now_ms();
        // 舊版的叉叉每 500 毫秒閃一次。
        let blink = (now / 500).is_multiple_of(2);
        for eew in self.board.active() {
            let wave = self.travel.ps_wave_dist(eew.depth, eew.origin_ms, now);
            wavefront::paint_rings(painter, eew, &wave, self.view, rect);
            // 取消的預警不閃，固定顯示。
            wavefront::paint_cross(
                painter,
                eew,
                self.view,
                rect,
                blink || eew.status == Status::Cancel,
            );
        }
    }

    /// 觸發中測站所在的偵測框，每個框取最高震度級數。
    fn box_levels(&self) -> HashMap<u32, u8> {
        let mut levels: HashMap<u32, u8> = HashMap::new();
        for station in &self.stations {
            let Some(id) = station.box_id else {
                continue;
            };
            let Some(raw) = self.reading.get(&station.id) else {
                continue;
            };
            if !raw.is_alert() {
                continue;
            }
            let level = level_from_float(raw.i);
            let entry = levels.entry(id).or_insert(0);
            if level > *entry {
                *entry = level;
            }
        }
        levels
    }

    /// 偵測框或 RTS 地震的替代波前（舊版 `box.js`、TREM-Lite `box.ts`）。
    ///
    /// 有觸發測站時才畫：
    /// - `rts.eq` 沒有地震 → 畫觸發測站所在偵測框的線框，每 500 毫秒閃一次，
    ///   顏色依框內最高震度；
    /// - `rts.eq` 有地震 → 不畫框，改畫每場地震的 S 波前圓與震央小點。這是
    ///   測站推估的地震，不是官方預警，所以圓用虛線、並以 1 秒為間隔閃爍
    ///   （亮 1 秒、暗 1 秒），避免民眾誤會。
    fn paint_boxes(&self, painter: &egui::Painter, rect: Rect) {
        let levels = self.box_levels();
        if levels.is_empty() {
            return;
        }
        let now = self.now_ms();
        if !self.rts_eq.is_empty() {
            if (now / 1_000).is_multiple_of(2) {
                self.paint_eq_waves(painter, rect);
            }
            return;
        }
        if !(now / 500).is_multiple_of(2) {
            return;
        }
        for area in boxes::all() {
            let Some(&level) = levels.get(&area.id) else {
                continue;
            };
            if self
                .board
                .active()
                .iter()
                .any(|eew| self.box_swallowed(eew, area, now))
            {
                continue;
            }
            let points: Vec<Pos2> = area
                .ring
                .iter()
                .map(|&[lon, lat]| self.view.to_screen(project(lon, lat), rect))
                .collect();
            painter.add(egui::Shape::closed_line(
                points,
                Stroke::new(2.0, theme::box_color(level)),
            ));
        }
    }

    /// EEW 的 S 波是否已完全吞沒一個偵測框（四個角都在波前之外）。
    fn box_swallowed(&self, eew: &ActiveEew, area: &boxes::DetectionBox, now: u64) -> bool {
        if eew.status == Status::Cancel {
            return false;
        }
        let wave = self.travel.ps_wave_dist(eew.depth, eew.origin_ms, now);
        area.ring
            .iter()
            .take(4)
            .all(|&[lon, lat]| wave.s > distance_km(eew.lat, eew.lon, lat, lon))
    }

    /// `rts.eq` 的 S 波前圓與震央小點 —— 測站推估的地震，圓用虛線、比 EEW 的圓淡（透明度 0.6）。
    fn paint_eq_waves(&self, painter: &egui::Painter, rect: Rect) {
        let now = self.now_ms();
        let mut levels = vec![0u8; self.rts_eq.len()];
        for station in &self.stations {
            let Some(raw) = self.reading.get(&station.id) else {
                continue;
            };
            if !raw.is_alert() {
                continue;
            }
            let level = level_from_float(raw.i);
            let index = if self.rts_eq.len() == 1 {
                0
            } else {
                let mut best = f64::INFINITY;
                let mut nearest = 0;
                for (n, eq) in self.rts_eq.iter().enumerate() {
                    let km = distance_km(eq[0], eq[1], station.lat, station.lon);
                    if km < best {
                        best = km;
                        nearest = n;
                    }
                }
                nearest
            };
            if level > levels[index] {
                levels[index] = level;
            }
        }
        for (n, eq) in self.rts_eq.iter().enumerate() {
            if eq[3] == 0.0 {
                continue;
            }
            // 50 公里內有 EEW 就不畫 —— 那個預警自己的波前圓已經表示它了。
            if self
                .board
                .active()
                .iter()
                .any(|eew| distance_km(eq[0], eq[1], eew.lat, eew.lon) <= 50.0)
            {
                continue;
            }
            let color = theme::box_color(levels[n]);
            let center = self.view.to_screen(project(eq[1], eq[0]), rect);
            if rect.expand(8.0).contains(center) {
                painter.circle_filled(
                    center,
                    4.0,
                    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 153),
                );
            }
            let wave = self
                .travel
                .ps_wave_dist(eq[2], (eq[3] * 1_000.0) as u64, now);
            wavefront::paint_s_ring_dashed(
                painter, eq[0], eq[1], &wave, self.view, rect, color, 0.6,
            );
        }
    }

    /// 拖曳平移、滾輪縮放、點選測站。
    fn handle_map_input(&mut self, ui: &mut Ui, response: &Response, rect: Rect) {
        if response.dragged() {
            self.view.pan(response.drag_delta());
        }

        let (scroll, zoom) = ui
            .ctx()
            .input(|input| (input.smooth_scroll_delta(), input.zoom_delta()));
        if let Some(anchor) = response.hover_pos() {
            if zoom != 1.0 {
                self.view.zoom_at(zoom, anchor, rect);
            } else if scroll.y != 0.0 {
                self.view.zoom_at((scroll.y * 0.004).exp2(), anchor, rect);
            }
        }

        // 放大到看得出鄉鎮時，滑鼠停在哪個鄉鎮就提示它的名字。
        self.hovered_town = response
            .hover_pos()
            .filter(|_| self.view.zoom >= TOWN_ZOOM_THRESHOLD)
            .and_then(|pos| {
                self.map
                    .town_at(pos, self.view, rect)
                    .map(|index| (index, pos))
            });

        if response.double_clicked() {
            self.fit_taiwan();
        }
    }

    /// 畫測站圓點。
    fn paint_stations(&self, painter: &egui::Painter, rect: Rect) {
        let radius = (STATION_RADIUS * (self.view.zoom / 190.0).sqrt()).clamp(3.0, 9.0);
        let cull = rect.expand(radius * 4.0);
        let eew_active = !self.board.active().is_empty();
        for station in &self.stations {
            let center = self.view.to_screen(station.plane, rect);
            if !cull.contains(center) {
                continue;
            }

            let raw = self.reading.get(&station.id);
            let alerting = raw.is_some_and(|reading| reading.is_alert());
            // EEW 時只留觸發中的測站（舊版 MapRtsMarker 的 hide-non-alert）。
            if eew_active && !alerting {
                continue;
            }
            if alerting {
                // 觸發中的測站：16px 圓點、2px 白框、震度文字（舊版 RtsMarker）。
                let level = raw.map(|reading| level_from_float(reading.i)).unwrap_or(0);
                let fill = if level > 0 {
                    theme::INTENSITY[level as usize]
                } else {
                    theme::SURFACE
                };
                painter.circle_filled(center, 8.0, fill);
                painter.circle_stroke(center, 8.0, Stroke::new(2.0, theme::TEXT));
                if level > 0 {
                    painter.text(
                        center,
                        Align2::CENTER_CENTER,
                        theme::intensity_label(level),
                        theme::bold(13.0),
                        theme::intensity_text_color(level),
                    );
                }
                continue;
            }

            let fill = match self.station_level(&station.id) {
                Some(level) if level > 0 => theme::INTENSITY[level as usize],
                _ if station.working => theme::STATION,
                _ => theme::STATION_OFF,
            };
            painter.circle_filled(center, radius, fill);
            painter.circle_stroke(
                center,
                radius,
                Stroke::new(1.0, theme::BACKGROUND.linear_multiply(0.6)),
            );
        }
    }

    /// 所在地的經緯度（設定檔 `[location] area` 對應的鄉鎮代表點）。
    fn home_location(&self) -> Option<(f64, f64)> {
        let code = self.config.location_code()?;
        self.towns
            .iter()
            .find(|town| town.code == code)
            .map(|town| (town.lat, town.lon))
    }

    /// 在地圖上標出使用者設定的所在地 —— 水滴形定位圖釘，尖端對準所在地。
    fn paint_home_marker(&self, painter: &egui::Painter, rect: Rect) {
        let Some((lat, lon)) = self.home_location() else {
            return;
        };
        let tip = self.view.to_screen(project(lon, lat), rect);
        if !rect.contains(tip) {
            return;
        }
        let head = pos2(tip.x, tip.y - 10.5);
        // 深色外框，讓圖釘在任何底色上都清楚。
        painter.circle_filled(head, 7.8, theme::BACKGROUND);
        painter.add(egui::Shape::convex_polygon(
            vec![
                pos2(tip.x - 5.8, tip.y - 5.2),
                pos2(tip.x + 5.8, tip.y - 5.2),
                pos2(tip.x, tip.y + 1.8),
            ],
            theme::BACKGROUND,
            Stroke::NONE,
        ));
        // 白色圖釘本體。
        painter.circle_filled(head, 6.0, theme::TEXT);
        painter.add(egui::Shape::convex_polygon(
            vec![
                pos2(tip.x - 4.4, tip.y - 5.8),
                pos2(tip.x + 4.4, tip.y - 5.8),
                pos2(tip.x, tip.y - 0.2),
            ],
            theme::TEXT,
            Stroke::NONE,
        ));
        // 中間的圓孔。
        painter.circle_filled(head, 2.4, theme::BACKGROUND);
    }

    /// 選中地震報告的震央叉叉與鄉鎮震度點（沒有 EEW、也不在重播時才畫）。
    fn paint_report(&self, painter: &egui::Painter, rect: Rect) {
        if self.replay.is_some() || !self.board.active().is_empty() {
            return;
        }
        let Some(id) = self.selected_report.as_deref() else {
            return;
        };
        let Some(report) = self.report_details.get(id) else {
            return;
        };
        for city in report.list.values() {
            for town in city.town.values() {
                if town.int == 0 {
                    continue;
                }
                let center = self.view.to_screen(project(town.lon, town.lat), rect);
                if !rect.contains(center) {
                    continue;
                }
                let level = town.int.min(9);
                painter.circle_filled(center, 8.0, theme::INTENSITY[level as usize]);
                painter.circle_stroke(center, 8.0, Stroke::new(2.0, theme::TEXT));
                painter.text(
                    center,
                    Align2::CENTER_CENTER,
                    theme::intensity_label(level),
                    theme::bold(13.0),
                    theme::intensity_text_color(level),
                );
            }
        }
        wavefront::paint_cross_at(
            painter,
            report.lat,
            report.lon,
            self.view,
            rect,
            true,
            theme::BACKGROUND,
            theme::WAVE_S_ALERT,
        );
    }

    // ---- 右側面板 ----------------------------------------------------------

    /// 重新計算目前 EEW 在所在地的 10 類震度機率（只在 id／報數變動時推理）。
    fn refresh_clf(&mut self) {
        let Some(code) = self.config.location_code() else {
            self.clf_probs = None;
            return;
        };
        let Some(eew) = self.board.current(self.now_ms()) else {
            self.clf_probs = None;
            return;
        };
        if self
            .clf_probs
            .as_ref()
            .is_some_and(|(id, serial, _)| *id == eew.id && *serial == eew.serial)
        {
            return;
        }
        let Some(clf) = self.clf.as_ref() else {
            self.clf_probs = None;
            return;
        };
        let Some(town) = self.towns.iter().find(|town| town.code == code) else {
            self.clf_probs = None;
            return;
        };
        let point = [RegionTown {
            code: town.code,
            lat: town.lat,
            lon: town.lon,
            site: town.site,
        }];
        match clf.probabilities(eew.lat, eew.lon, eew.mag, eew.depth, &point) {
            Ok(map) => {
                if let Some(probs) = map.get(&code) {
                    self.clf_probs = Some((eew.id.clone(), eew.serial, *probs));
                }
            }
            Err(error) => {
                log::warn!("CLF 推論失敗：{error}");
                self.clf_probs = None;
            }
        }
    }

    /// 所在地的預估震度與 P/S 波倒數（舊版 `calculateLocalExpectedWaveTime`）。
    fn local_estimate(&self, eew: &ActiveEew, now: u64) -> Option<LocalEstimate> {
        let code = self.config.location_code()?;
        let town = self.towns.iter().find(|town| town.code == code)?;
        let level = eew.expected.by_code.get(&code).copied().unwrap_or(0);
        let (_, distance) = epicenter_distance(eew.lat, eew.lon, town.lat, town.lon, eew.depth);
        let (p_left, s_left) = local_countdown(distance, eew.depth, eew.origin_ms, now);
        Some(LocalEstimate {
            level,
            p_left,
            s_left,
        })
    }

    /// 把各測站的即時震度聚合到鄉鎮，取每個鄉鎮的最高級數，由高到低排序。
    fn observed_intensity(&self) -> Vec<Observed> {
        let mut best: HashMap<(String, String), u8> = HashMap::new();
        for station in &self.stations {
            let Some((county, town)) = &station.place else {
                continue;
            };
            let Some(raw) = self.reading.get(&station.id) else {
                continue;
            };
            let level = level_from_float(raw.i);
            if level == 0 {
                continue;
            }
            let entry = best.entry((county.clone(), town.clone())).or_insert(0);
            if level > *entry {
                *entry = level;
            }
        }
        let mut list: Vec<Observed> = best
            .into_iter()
            .map(|((county, town), level)| Observed {
                county,
                town,
                level,
            })
            .collect();
        list.sort_by(|a, b| {
            b.level
                .cmp(&a.level)
                .then_with(|| a.county.cmp(&b.county))
                .then_with(|| a.town.cmp(&b.town))
        });
        list
    }

    /// EEW 資訊卡 —— 版面對齊舊版 `HomeView.vue` 的 `.home-info-box`。
    fn eew_card(&self, ui: &mut Ui) {
        egui::Frame::new()
            .fill(theme::SURFACE)
            .corner_radius(theme::RADIUS_BOX)
            .inner_margin(egui::Margin::ZERO)
            .show(ui, |ui| {
                ui.set_width(SIDE_WIDTH);
                ui.spacing_mut().item_spacing.y = 0.0;
                self.eew_header(ui);
                let observed = self.observed_intensity();
                if !observed.is_empty() {
                    self.observed_section(ui, &observed);
                }
            });
    }

    /// 資訊卡標題 —— 依狀態上色，下面接預警內容或「目前無發布地震預警」。
    fn eew_header(&self, ui: &mut Ui) {
        let now = self.now_ms();
        let active = self.board.active();
        let current = self.board.current(now);
        let width = ui.available_width();
        let pad = 8.0;
        let title_height = 18.0;
        let height = if current.is_some() {
            pad + title_height + pad + EEW_BODY_HEIGHT + pad
        } else {
            pad + title_height + pad
        };
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
        let painter = ui.painter().with_clip_rect(rect);

        let (fill, foreground) = match current {
            Some(eew) => match eew.status {
                Status::Warn => (theme::EEW_WARN, theme::BLACK),
                Status::Alert => (theme::EEW_ALERT, theme::TEXT),
                Status::Cancel => (theme::EEW_CANCEL, theme::TEXT),
            },
            None => (theme::SURFACE, theme::TEXT),
        };
        painter.rect_filled(rect, theme::RADIUS_BOX, fill);

        let title_y = rect.min.y + pad + title_height / 2.0;
        let title_left = rect.min.x + pad + 8.0;
        let title_right = rect.max.x - pad - 8.0;
        let Some(eew) = current else {
            painter.text(
                pos2(title_left, title_y),
                Align2::LEFT_CENTER,
                "目前無發布地震預警",
                theme::bold(14.0),
                foreground,
            );
            return;
        };

        let status_text = match eew.status {
            Status::Warn => "(注意)",
            Status::Alert => "(警報)",
            Status::Cancel => "(取消)",
        };
        let mut title = String::from("地震速報");
        if active.len() > 1 {
            let index = active
                .iter()
                .position(|item| item.id == eew.id)
                .unwrap_or(0);
            title.push_str(&format!("{}/{}", index + 1, active.len()));
        }
        title.push_str(&format!("｜CWA {status_text}"));
        painter.text(
            pos2(title_left, title_y),
            Align2::LEFT_CENTER,
            title,
            theme::bold(14.0),
            foreground,
        );
        let subtitle = if eew.is_final {
            format!("#{} (最終)", eew.serial)
        } else {
            format!("第{}報", eew.serial)
        };
        painter.text(
            pos2(title_right, title_y),
            Align2::RIGHT_CENTER,
            subtitle,
            theme::bold(14.0),
            foreground,
        );

        let body = Rect::from_min_size(
            pos2(rect.min.x + pad, rect.min.y + pad + title_height + pad),
            Vec2::new(width - pad * 2.0, EEW_BODY_HEIGHT),
        );
        self.eew_body(&painter, body, eew);
    }

    /// 資訊卡標題內層 —— 震度方塊、地點、規模與深度、頁尾；取消時蓋上半透明遮罩。
    fn eew_body(&self, painter: &egui::Painter, body: Rect, eew: &ActiveEew) {
        painter.rect_filled(body, theme::RADIUS_INNER, theme::SURFACE_VARIANT);

        let inner = body.shrink(8.0);
        let box_rect = Rect::from_min_size(inner.min, Vec2::splat(72.0));
        let level = if eew.max == 0 {
            None
        } else {
            Some(eew.max.min(9))
        };
        let fill = theme::INTENSITY[level.unwrap_or(0) as usize];
        painter.rect_filled(box_rect, theme::RADIUS_INTENSITY_BOX, fill);
        let label = level.map(theme::intensity_label).unwrap_or("?");
        let color = level
            .map(theme::intensity_text_color)
            .unwrap_or(theme::TEXT);
        painter.text(
            box_rect.center(),
            Align2::CENTER_CENTER,
            label,
            theme::bold(50.0),
            color,
        );

        let detail = Rect::from_min_max(
            pos2(box_rect.max.x + 8.0, inner.min.y),
            pos2(inner.max.x, inner.min.y + 72.0),
        );
        painter.rect_filled(detail, theme::RADIUS_ITEM, theme::DETAIL);
        let detail_painter = painter.with_clip_rect(detail);
        let content = detail.shrink(8.0);
        let location = if eew.loc.is_empty() {
            "未知區域"
        } else {
            eew.loc.as_str()
        };
        detail_painter.text(
            content.min,
            Align2::LEFT_TOP,
            location,
            theme::bold(20.0),
            theme::TEXT,
        );
        let row = Rect::from_min_max(pos2(content.min.x, content.max.y - 28.0), content.max);
        paint_parameters(&detail_painter, row, eew.mag, eew.depth);

        // 頁尾：震度方塊下方標「預估最大震度」，右邊是發震時間。
        let footer_cy = inner.min.y + 72.0 + 10.0;
        painter.text(
            pos2(box_rect.center().x, footer_cy),
            Align2::CENTER_CENTER,
            "預估最大震度",
            theme::body(10.5),
            theme::fade(theme::TEXT, 0.7),
        );
        let time_text = clock::format_millis(eew.origin_ms);
        let time_width = painter
            .layout_no_wrap(time_text.clone(), theme::body(14.0), theme::TEXT)
            .size()
            .x;
        let time_right = body.max.x - 12.0;
        painter.text(
            pos2(time_right, footer_cy),
            Align2::RIGHT_CENTER,
            time_text,
            theme::body(14.0),
            theme::TEXT,
        );
        painter.text(
            pos2(time_right - time_width - 4.0, footer_cy),
            Align2::RIGHT_CENTER,
            "發震",
            theme::body(11.5),
            theme::fade(theme::TEXT, 0.7),
        );

        if eew.status == Status::Cancel {
            paint_cancel_overlay(painter, body);
        }
    }

    /// 「最大觀測震度」區塊 —— 舊版 `.intensity`。
    fn observed_section(&self, ui: &mut Ui, observed: &[Observed]) {
        egui::Frame::new()
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                ui.set_width(SIDE_WIDTH - 16.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(
                    RichText::new("最大觀測震度")
                        .font(theme::bold(14.0))
                        .color(theme::TEXT),
                );
                ui.add_space(8.0);
                egui::Frame::new()
                    .fill(theme::SURFACE_VARIANT)
                    .corner_radius(theme::RADIUS_INNER)
                    .inner_margin(egui::Margin::same(8))
                    .show(ui, |ui| {
                        ui.set_width(SIDE_WIDTH - 32.0);
                        let content_height = observed.len() as f32 * 28.0 - 4.0;
                        let max_height = (ui.ctx().content_rect().height() - 400.0)
                            .clamp(112.0, 480.0)
                            .min(content_height);
                        egui::ScrollArea::vertical()
                            .id_salt("observed-intensity")
                            .max_height(max_height)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 4.0;
                                for item in observed {
                                    observed_row(ui, item);
                                }
                            });
                    });
            });
    }

    /// 右側浮動面板。
    fn side_panel(&mut self, ctx: &egui::Context) {
        egui::Area::new(egui::Id::unique("side"))
            .anchor(Align2::RIGHT_TOP, Vec2::new(-EDGE, EDGE))
            .show(ctx, |ui| {
                ui.set_width(SIDE_WIDTH);
                let now = self.now_ms();
                ui.vertical(|ui| {
                    let mut stop_replay = false;
                    if let Some(replay) = self.replay.as_ref() {
                        let elapsed = replay.clock.elapsed(clock::now_millis()) / 1_000;
                        if replay_pill(ui, elapsed, replay.file_total_secs) {
                            stop_replay = true;
                        }
                    }
                    if stop_replay {
                        self.stop_replay();
                    }
                    let mut restart = false;
                    if let Some(version) = self.update_state.staged() {
                        if update_pill(ui, version).clicked() {
                            restart = true;
                        }
                        ui.add_space(6.0);
                    }
                    if restart {
                        update::restart();
                    }
                    ui.add_space(10.0);
                    self.eew_card(ui);
                    // 舊版把所在地預估卡放在資訊卡下面，一場預警一張。
                    let multiple = self.board.active().len() > 1;
                    for (index, eew) in self.board.active().iter().enumerate() {
                        if let Some(estimate) = self.local_estimate(eew, now) {
                            ui.add_space(4.0);
                            wave_timer_card(ui, &estimate, multiple.then_some(index + 1));
                        }
                    }
                    if !self.board.active().is_empty() && self.clf_probs.is_some() {
                        ui.add_space(4.0);
                        self.clf_card(ui);
                    }
                    // 有預警時先讓位給資訊卡，跟舊版一樣。
                    if self.board.active().is_empty() {
                        if self.shake.is_some() {
                            ui.add_space(10.0);
                            self.shake_card(ui);
                        }
                        ui.add_space(10.0);
                        self.reports_card(ui);
                        self.report_detail_card(ui);
                    }
                    if self.configured_station().is_some() {
                        ui.add_space(10.0);
                        self.station_card(ui);
                    }
                });
            });
    }

    /// 「ML 震度機率」卡片 —— 顯示所在地的 10 類震度機率（CLF 模型）。
    fn clf_card(&self, ui: &mut Ui) {
        let Some((_, _, probs)) = self.clf_probs.as_ref() else {
            return;
        };
        let place = self
            .config
            .location_code()
            .and_then(|code| self.names.get(&code))
            .map(|(county, town)| format!("{county}{town}"))
            .unwrap_or_default();
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("ML 震度機率")
                        .font(theme::bold(15.0))
                        .color(theme::TEXT),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(place.as_str())
                            .font(theme::body(12.0))
                            .color(theme::MUTED),
                    );
                });
            });
            ui.add_space(8.0);

            // 10 級機率堆疊條。
            let width = ui.available_width();
            let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 14.0), Sense::hover());
            let painter = ui.painter().with_clip_rect(rect);
            let mut x = rect.min.x;
            for (level, probability) in probs.iter().enumerate() {
                let segment = width * probability.clamp(0.0, 1.0);
                if segment <= 0.0 {
                    continue;
                }
                let piece =
                    Rect::from_min_size(pos2(x, rect.min.y), Vec2::new(segment, rect.height()));
                painter.rect_filled(piece, CornerRadius::same(2), theme::INTENSITY[level]);
                x += segment;
            }

            ui.add_space(8.0);
            let mut ranked: Vec<(usize, f32)> = probs.iter().copied().enumerate().collect();
            ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for (level, probability) in ranked.iter().take(3) {
                    let level = *level as u8;
                    let (chip, _) = ui.allocate_exact_size(Vec2::new(32.0, 20.0), Sense::hover());
                    ui.painter().rect_filled(
                        chip,
                        CornerRadius::same(5),
                        theme::INTENSITY[level as usize],
                    );
                    ui.painter().text(
                        chip.center(),
                        Align2::CENTER_CENTER,
                        theme::intensity_label(level),
                        theme::bold(12.0),
                        theme::intensity_text_color(level),
                    );
                    ui.label(
                        RichText::new(format!("{:.0}%", *probability * 100.0))
                            .font(theme::body(12.0))
                            .color(theme::TEXT),
                    );
                    ui.add_space(4.0);
                }
            });
        });
    }

    /// 「震度速報」卡片 —— 收到震度速報時顯示。
    fn shake_card(&self, ui: &mut Ui) {
        let Some(shake) = self.shake.as_ref() else {
            return;
        };
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("震度速報")
                        .font(theme::bold(15.0))
                        .color(theme::TEXT),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("第 {} 報", shake.serial))
                            .font(theme::body(12.0))
                            .color(theme::MUTED),
                    );
                });
            });
            ui.add_space(8.0);

            ui.horizontal(|ui| {
                let level = shake.max.min(9);
                let (badge, _) = ui.allocate_exact_size(Vec2::splat(44.0), Sense::hover());
                ui.painter().rect_filled(
                    badge,
                    theme::RADIUS_BADGE,
                    theme::INTENSITY[level as usize],
                );
                ui.painter().text(
                    badge.center(),
                    Align2::CENTER_CENTER,
                    theme::intensity_label(level),
                    theme::bold(26.0),
                    theme::intensity_text_color(level),
                );

                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(format!("最大 {} 級", theme::intensity_label(level)))
                            .font(theme::bold(16.0))
                            .color(theme::TEXT),
                    );
                    let status = match shake.status.as_str() {
                        "issued" => "發表",
                        "updated" => "更新",
                        "final" => "最終",
                        "cancel" => "取消",
                        other => other,
                    };
                    let towns = shake.area.values().map(Vec::len).sum::<usize>();
                    ui.label(
                        RichText::new(format!("{status} · {towns} 個鄉鎮"))
                            .font(theme::body(12.0))
                            .color(theme::MUTED),
                    );
                });
            });
        });
    }

    /// 「近期地震報告」卡片。
    fn reports_card(&mut self, ui: &mut Ui) {
        let mut clicked: Option<String> = None;
        let mut expand = false;
        // 重播中只顯示重播起點之前（以及正在重播）的報告。
        let replay_start = self.replay.as_ref().map(|replay| replay.clock.start_ms());
        let replay_id = self
            .replay
            .as_ref()
            .and_then(|replay| replay.report_id.clone());
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("近期地震報告")
                        .font(theme::bold(15.0))
                        .color(theme::TEXT),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let label = if self.reports_expanded {
                        "收起 ↑"
                    } else {
                        "顯示更多 ↓"
                    };
                    if pill_button(ui, label).clicked() {
                        expand = true;
                    }
                });
            });
            ui.add_space(8.0);

            if self.reports.is_empty() {
                ui.label(
                    RichText::new("載入中…")
                        .font(theme::body(13.0))
                        .color(theme::MUTED),
                );
                return;
            }

            // 收合時顯示 3 筆；展開時卡片長高到約 4 筆，其餘用捲軸滑動，
            // 避免整個列表衝出視窗。
            let limit = if self.reports_expanded { 24 } else { 3 };
            let visible = self.reports.iter().filter(|item| match replay_start {
                Some(start) => item.time < start || replay_id.as_deref() == Some(item.id.as_str()),
                None => true,
            });
            if self.reports_expanded {
                ui.scope(|ui| {
                    ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
                    ui.spacing_mut().item_spacing.y = 6.0;
                    egui::ScrollArea::vertical()
                        .id_salt("reports-scroll")
                        .max_height(4.0 * 68.0 + 3.0 * 6.0)
                        .auto_shrink([false, false])
                        .scroll_bar_visibility(
                            egui::scroll_area::ScrollBarVisibility::AlwaysVisible,
                        )
                        .show(ui, |ui| {
                            for item in visible.take(limit) {
                                let selected =
                                    self.selected_report.as_deref() == Some(item.id.as_str());
                                if report_row(ui, item, selected).clicked() {
                                    clicked = Some(item.id.clone());
                                }
                            }
                        });
                });
            } else {
                for item in visible.take(limit) {
                    let selected = self.selected_report.as_deref() == Some(item.id.as_str());
                    if report_row(ui, item, selected).clicked() {
                        clicked = Some(item.id.clone());
                    }
                    ui.add_space(6.0);
                }
            }
        });
        if expand {
            self.reports_expanded = !self.reports_expanded;
        }
        if let Some(id) = clicked {
            if self.selected_report.as_deref() == Some(id.as_str()) {
                self.selected_report = None;
            } else {
                self.selected_report = Some(id);
            }
        }
    }

    /// 選中報告的明細卡片 —— 位置、規模、深度、時間與各縣市震度。
    fn report_detail_card(&mut self, ui: &mut Ui) {
        let Some(id) = self.selected_report.clone() else {
            return;
        };
        let Some(row) = self.reports.iter().find(|item| item.id == id) else {
            return;
        };
        let detail = self.report_details.get(&id);
        let active = self
            .replay
            .as_ref()
            .is_some_and(|replay| replay.report_id.as_deref() == Some(id.as_str()));
        let level = row.int.or(row.trem).unwrap_or(0).min(9);
        let (link_label, link_url) = report::web_url(&row.id, row.trem);
        let mut toggle = false;
        let mut open: Option<String> = None;
        let mut copy = false;
        let copied = self
            .copied_at
            .is_some_and(|at| self.now_ms().saturating_sub(at) < 1_500);
        let summary = report_summary(row, detail);
        ui.add_space(10.0);
        card(ui, |ui| {
            ui.label(
                RichText::new(format!("地震報告 {}", row.id))
                    .font(theme::bold(15.0))
                    .color(theme::TEXT),
            );
            ui.add_space(8.0);

            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                let label = if active {
                    "■ 停止重播"
                } else {
                    "▶ 重播"
                };
                if pill_button(ui, label).clicked() {
                    toggle = true;
                }
                if pill_button(ui, link_label).clicked() {
                    open = Some(link_url.clone());
                }
                if pill_button(ui, "複製").clicked() {
                    copy = true;
                }
                if copied {
                    ui.label(
                        RichText::new("已複製")
                            .font(theme::body(11.0))
                            .color(theme::MUTED),
                    );
                }
                if active {
                    ui.label(
                        RichText::new("重播中")
                            .font(theme::body(11.0))
                            .color(theme::EEW_WARN),
                    );
                }
            });
            ui.add_space(10.0);

            // 震度方塊與三行資訊固定高度，長地名截斷，不讓內容把卡片撐寬。
            let width = ui.available_width();
            let (info, _) = ui.allocate_exact_size(Vec2::new(width, 56.0), Sense::hover());
            let painter = ui.painter().with_clip_rect(info);
            let badge =
                Rect::from_min_size(pos2(info.min.x, info.center().y - 24.0), Vec2::splat(48.0));
            painter.rect_filled(badge, theme::RADIUS_BADGE, theme::INTENSITY[level as usize]);
            painter.text(
                badge.center(),
                Align2::CENTER_CENTER,
                theme::intensity_label(level),
                theme::bold(24.0),
                theme::intensity_text_color(level),
            );
            let text_x = badge.max.x + 10.0;
            let max_width = (info.max.x - text_x).max(0.0);
            let loc_font = theme::bold(15.0);
            let loc = truncate_to_width(&painter, row.loc.as_str(), &loc_font, max_width);
            painter.text(
                pos2(text_x, info.min.y + 11.0),
                Align2::LEFT_CENTER,
                loc,
                loc_font,
                theme::TEXT,
            );
            painter.text(
                pos2(text_x, info.min.y + 31.0),
                Align2::LEFT_CENTER,
                format!("M{:.1} · 深度 {:.1} km", row.mag, row.depth),
                theme::body(12.0),
                theme::TEXT,
            );
            painter.text(
                pos2(text_x, info.min.y + 48.0),
                Align2::LEFT_CENTER,
                clock::format_millis(row.time),
                theme::body(11.0),
                theme::MUTED,
            );

            let Some(report) = detail else {
                ui.add_space(6.0);
                ui.label(
                    RichText::new("只有即時收到的報告才有鄉鎮明細")
                        .font(theme::body(11.0))
                        .color(theme::FAINT),
                );
                return;
            };

            ui.add_space(6.0);
            if let Some(trem) = report.trem {
                ui.label(
                    RichText::new(format!(
                        "TREM 最大震度 {}",
                        theme::intensity_label(trem.min(9))
                    ))
                    .font(theme::body(12.0))
                    .color(theme::MUTED),
                );
            }
            if report.list.is_empty() {
                return;
            }
            ui.add_space(8.0);
            ui.label(
                RichText::new("各縣市震度")
                    .font(theme::bold(12.0))
                    .color(theme::MUTED),
            );
            ui.add_space(4.0);
            let mut counties: Vec<(&String, &CityIntensity)> = report.list.iter().collect();
            counties.sort_by(|a, b| b.1.int.cmp(&a.1.int).then_with(|| a.0.cmp(b.0)));
            ScrollArea::vertical()
                .id_salt("report-counties")
                .max_height(160.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    for (county, city) in counties {
                        county_row(ui, county, city.int);
                    }
                });
        });
        if let Some(url) = open {
            self.ctx.open_url(egui::OpenUrl::new_tab(url));
        }
        if copy {
            self.ctx.copy_text(summary);
            self.copied_at = Some(self.now_ms());
        }
        if toggle {
            self.toggle_replay(&id);
        }
    }

    /// 設定裡選定的即時地動資料測站。
    fn configured_station(&self) -> Option<&Station> {
        let id = self.config.location.station.trim();
        if id.is_empty() {
            return None;
        }
        self.stations.iter().find(|station| station.id == id)
    }

    /// 「即時地動資料」卡片 —— 在設定裡選定測站後固定顯示它的讀數。
    fn station_card(&self, ui: &mut Ui) {
        let Some(station) = self.configured_station() else {
            return;
        };
        card(ui, |ui| {
            ui.label(
                RichText::new("即時地動資料")
                    .font(theme::bold(15.0))
                    .color(theme::TEXT),
            );
            ui.add_space(8.0);

            let width = ui.available_width();
            let (info, _) = ui.allocate_exact_size(Vec2::new(width, 44.0), Sense::hover());
            let painter = ui.painter().with_clip_rect(info);
            let name_font = theme::bold(17.0);
            let place = truncate_to_width(&painter, &station_place(station), &name_font, width);
            painter.text(
                pos2(info.min.x, info.min.y + 11.0),
                Align2::LEFT_CENTER,
                place,
                name_font,
                theme::TEXT,
            );
            painter.text(
                pos2(info.min.x, info.min.y + 32.0),
                Align2::LEFT_CENTER,
                format!("SE-Net {}", station.id),
                theme::body(12.0),
                theme::MUTED,
            );

            ui.add_space(8.0);
            let reading = self.reading.get(&station.id);
            let intensity = reading
                .map(|raw| format!("{:.1}", raw.i))
                .unwrap_or_else(|| "—".to_string());
            let pga = reading
                .map(|raw| format!("{:.2}", raw.pga))
                .unwrap_or_else(|| "—".to_string());
            // 測站讀數只有連續震度與 PGA 兩項。
            reading_row(ui, "計測震度", &intensity);
            ui.add_space(4.0);
            reading_row(ui, "PGA gal", &pga);
        });
    }

    /// 設定視窗 —— 獨立原生視窗，左側選單（TREM-Lite 風格）。
    fn show_settings(&mut self, ctx: &egui::Context) {
        if !self.settings.open {
            return;
        }
        let viewport_id = settings_viewport_id();
        let builder = egui::ViewportBuilder::default()
            .with_title("TREM-Go — 設定")
            .with_inner_size([720.0, 580.0])
            .with_min_inner_size([640.0, 480.0]);
        let ctx = ctx.clone();
        let mut changes = SettingsChanges::default();
        let mut close = false;
        ctx.show_viewport_immediate(viewport_id, builder, |ui, _class| {
            if ui.ctx().input(|input| input.viewport().close_requested()) {
                close = true;
            }
            egui::CentralPanel::default()
                .frame(
                    egui::Frame::new()
                        .fill(theme::BACKGROUND)
                        .inner_margin(egui::Margin::same(16)),
                )
                .show(ui, |ui| {
                    self.settings_shell(ui, &mut changes);
                });
            // 所在地選擇視窗開在設定視窗裡，不再疊在地圖上。
            self.show_location_window(ui.ctx());
        });
        if close {
            self.settings.open = false;
            self.settings.location_open = false;
        }
        self.apply_settings_changes(changes);
    }

    /// 設定視窗的內容：左側分頁選單 + 右側可捲動的設定頁。
    fn settings_shell(&mut self, ui: &mut Ui, changes: &mut SettingsChanges) {
        ui.spacing_mut().item_spacing = Vec2::new(10.0, 8.0);
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_width(140.0);
                ui.add_space(4.0);
                for tab in SettingsTab::ALL {
                    let selected = self.settings.tab == tab;
                    if settings_tab_button(ui, tab.label(), selected).clicked() {
                        self.settings.tab = tab;
                    }
                }
            });
            ui.separator();
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                egui::ScrollArea::vertical()
                    .id_salt("settings-content")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        match self.settings.tab {
                            SettingsTab::General => self.settings_general(ui, changes),
                            SettingsTab::Alerts => self.settings_alerts(ui, changes),
                            SettingsTab::Audio => self.settings_audio(ui, changes),
                            SettingsTab::Status => self.settings_status(ui),
                            SettingsTab::Update => self.settings_update(ui, changes),
                            SettingsTab::About => settings_about(ui),
                        }
                    });
            });
        });
    }

    /// 把設定視窗收集的變更一次套用。
    fn apply_settings_changes(&mut self, changes: SettingsChanges) {
        if changes.area_changed {
            self.clf_probs = None;
            self.refresh_clf();
        }
        if let Some(enabled) = changes.autostart {
            crate::apply_autostart(enabled);
        }
        if changes.save {
            match self.config.save() {
                Ok(()) => {}
                Err(error) => log::warn!("設定檔儲存失敗：{error}"),
            }
        }
    }

    /// 「一般」頁 —— 所在地、即時地動資料測站、地圖行為。
    fn settings_general(&mut self, ui: &mut Ui, changes: &mut SettingsChanges) {
        ui.label(
            RichText::new("一般")
                .font(theme::bold(20.0))
                .color(theme::TEXT),
        );
        ui.add_space(10.0);

        ui.label(
            RichText::new("我的測站")
                .font(theme::bold(14.0))
                .color(theme::TEXT),
        );
        let area_name = self
            .config
            .location_code()
            .and_then(|code| self.names.get(&code))
            .map(|(county, town)| format!("{county}, {town}"))
            .unwrap_or_else(|| "未設定".to_string());
        ui.horizontal(|ui| {
            ui.add_enabled(
                false,
                egui::Button::new(
                    RichText::new(area_name.as_str())
                        .font(theme::body(13.0))
                        .color(theme::TEXT),
                )
                .min_size(Vec2::new(260.0, 28.0)),
            );
            if ui
                .button(RichText::new("選擇…").font(theme::body(13.0)))
                .clicked()
            {
                self.settings.location_open = true;
            }
        });
        ui.label(
            RichText::new("主畫面會顯示這個測站的即時震度與加速度。")
                .font(theme::body(12.0))
                .color(theme::MUTED),
        );

        ui.add_space(14.0);
        ui.label(
            RichText::new("即時地動資料")
                .font(theme::bold(14.0))
                .color(theme::TEXT),
        );
        let current_id = self.config.location.station.trim().to_string();
        let selected_text = match self.configured_station() {
            Some(station) => format!("{}　{}", station_place(station), station.id),
            None if current_id.is_empty() => "不顯示".to_string(),
            None => format!("找不到測站 {}", current_id),
        };
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("測站")
                    .font(theme::body(13.0))
                    .color(theme::MUTED),
            );
            let mut selected_id = current_id.clone();
            let stations: Vec<(String, String)> = self
                .stations
                .iter()
                .map(|s| (s.id.clone(), station_place(s)))
                .collect();
            egui::ComboBox::from_id_salt("settings-station-combo")
                .selected_text(selected_text.as_str())
                .width(300.0)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(selected_id.is_empty(), "不顯示")
                        .clicked()
                    {
                        selected_id.clear();
                    }
                    let mut items = stations.clone();
                    items.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
                    for (id, place) in items {
                        let text = format!("{place}　{id}");
                        if ui.selectable_label(selected_id == id, text).clicked() {
                            selected_id = id;
                        }
                    }
                });
            if selected_id != current_id {
                self.config.location.station = selected_id;
                changes.save = true;
            }
        });
        ui.label(
            RichText::new("選定後右側會固定顯示該測站的即時讀數。")
                .font(theme::body(12.0))
                .color(theme::MUTED),
        );

        ui.add_space(14.0);
        ui.label(
            RichText::new("地圖")
                .font(theme::bold(14.0))
                .color(theme::TEXT),
        );
        ui.label(
            RichText::new("無地震時顯示")
                .font(theme::body(13.0))
                .color(theme::MUTED),
        );
        ui.add_enabled(
            false,
            egui::Button::new(
                RichText::new("即時測站（RTS）")
                    .font(theme::body(13.0))
                    .color(theme::TEXT),
            )
            .min_size(Vec2::new(300.0, 28.0)),
        );
        if setting_check(
            ui,
            &mut self.config.behavior.focus_map_when_eew,
            "自動縮放到事件",
        ) {
            changes.save = true;
        }
        ui.label(
            RichText::new("有地震預警、檢知或報告時，地圖自動移動到相關區域")
                .font(theme::body(12.0))
                .color(theme::MUTED),
        );
    }

    /// 「警報」頁。
    fn settings_alerts(&mut self, ui: &mut Ui, changes: &mut SettingsChanges) {
        ui.label(
            RichText::new("警報")
                .font(theme::bold(20.0))
                .color(theme::TEXT),
        );
        ui.add_space(10.0);
        if setting_check(
            ui,
            &mut self.config.behavior.focus_window_when_eew,
            "預警時自動聚焦視窗",
        ) {
            changes.save = true;
        }
        if setting_check(
            ui,
            &mut self.config.behavior.flash_window_when_eew,
            "預警時閃爍工作列圖示",
        ) {
            changes.save = true;
        }
        if setting_check(
            ui,
            &mut self.config.behavior.always_on_top_when_eew,
            "預警時暫時置頂",
        ) {
            changes.save = true;
        }
        if setting_check(
            ui,
            &mut self.config.behavior.show_pip,
            "主視窗隱藏時以子母畫面顯示預警",
        ) {
            changes.save = true;
        }
        ui.add_space(10.0);
        if setting_check(ui, &mut self.config.behavior.always_on_top, "視窗總是置頂") {
            let level = if self.config.behavior.always_on_top {
                WindowLevel::AlwaysOnTop
            } else {
                WindowLevel::Normal
            };
            ui.ctx()
                .send_viewport_cmd(ViewportCommand::WindowLevel(level));
            changes.save = true;
        }
        if setting_check(
            ui,
            &mut self.config.behavior.close_to_tray,
            "關閉視窗時縮到系統匣",
        ) {
            changes.save = true;
        }
        if setting_check(
            ui,
            &mut self.config.behavior.start_with_system,
            "開機自動啟動",
        ) {
            changes.autostart = Some(self.config.behavior.start_with_system);
            changes.save = true;
        }
    }

    /// 「音效」頁。
    fn settings_audio(&mut self, ui: &mut Ui, changes: &mut SettingsChanges) {
        ui.label(
            RichText::new("音效")
                .font(theme::bold(20.0))
                .color(theme::TEXT),
        );
        ui.add_space(10.0);
        if setting_check(ui, &mut self.config.audio.enabled, "播放音效") {
            changes.save = true;
        }
        ui.label(
            RichText::new("包含地震預警、地震報告與測站觸發音效。")
                .font(theme::body(12.0))
                .color(theme::MUTED),
        );
    }

    /// 「更新」頁 —— 手動檢查更新，有新版本再問使用者要不要下載。
    fn settings_update(&mut self, ui: &mut Ui, changes: &mut SettingsChanges) {
        ui.label(
            RichText::new("更新")
                .font(theme::bold(20.0))
                .color(theme::TEXT),
        );
        ui.add_space(12.0);

        let checking = matches!(self.update_state, UpdateState::Checking);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!("目前版本 {}", env!("CARGO_PKG_VERSION")))
                    .font(theme::body(14.0))
                    .color(theme::TEXT),
            );
            ui.add_space(10.0);
            let label = if checking {
                "檢查中…"
            } else {
                "檢查更新"
            };
            let button = egui::Button::new(RichText::new(label).font(theme::body(14.0)));
            if ui.add_enabled(!checking, button).clicked() {
                self.update_state = UpdateState::Checking;
                self.updater.check();
            }
        });
        ui.add_space(10.0);

        let state = self.update_state.clone();
        match state {
            UpdateState::Idle => {
                ui.label(
                    RichText::new("按「檢查更新」看看有沒有新版本。")
                        .font(theme::body(13.0))
                        .color(theme::MUTED),
                );
            }
            UpdateState::Checking => {
                ui.label(
                    RichText::new("正在檢查更新…")
                        .font(theme::body(13.0))
                        .color(theme::MUTED),
                );
            }
            UpdateState::UpToDate { current } => {
                ui.label(
                    RichText::new(format!("已經是最新版了（{current}）"))
                        .font(theme::body(14.0))
                        .color(theme::TEXT),
                );
            }
            UpdateState::Available { version } => {
                ui.label(
                    RichText::new(format!("發現新版本 {version}，要下載嗎？"))
                        .font(theme::body(14.0))
                        .color(theme::TEXT),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui
                        .button(RichText::new("下載").font(theme::body(14.0)))
                        .clicked()
                    {
                        self.update_state = UpdateState::Downloading {
                            version: version.clone(),
                        };
                        self.updater.download();
                    }
                    if ui
                        .button(RichText::new("不要").font(theme::body(14.0)))
                        .clicked()
                    {
                        self.update_state = UpdateState::Idle;
                    }
                });
            }
            UpdateState::Downloading { version } => {
                ui.label(
                    RichText::new(format!("正在下載更新 {version}…"))
                        .font(theme::body(13.0))
                        .color(theme::MUTED),
                );
            }
            UpdateState::Staged { version } => {
                ui.label(
                    RichText::new(format!("更新 {version} 已下載完成，重新啟動即可套用。"))
                        .font(theme::body(14.0))
                        .color(theme::TEXT),
                );
                ui.add_space(6.0);
                if ui
                    .button(RichText::new("立即重新啟動").font(theme::body(14.0)))
                    .clicked()
                {
                    update::restart();
                }
            }
            UpdateState::Failed { what, reason } => {
                ui.label(
                    RichText::new(format!("{what}失敗：{reason}"))
                        .font(theme::body(13.0))
                        .color(theme::WAVE_S_ALERT),
                );
            }
        }

        ui.add_space(14.0);
        ui.label(
            RichText::new("新版本只會在按下「下載」後才下載，不會在背景自動更新。")
                .font(theme::body(12.0))
                .color(theme::MUTED),
        );
        ui.add_space(8.0);
        if setting_check(
            ui,
            &mut self.config.update.auto_restart,
            "下載完成後，沒有地震事件時自動重新啟動以套用更新",
        ) {
            changes.save = true;
        }
        ui.label(
            RichText::new("關閉時，下載完成後會在下次開啟程式時套用。")
                .font(theme::body(12.0))
                .color(theme::MUTED),
        );
    }

    /// 「狀態」頁 —— 連線狀態用綠／紅小圓表示，不提節點名稱。
    fn settings_status(&self, ui: &mut Ui) {
        ui.label(
            RichText::new("狀態")
                .font(theme::bold(20.0))
                .color(theme::TEXT),
        );
        ui.add_space(12.0);
        let (rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), Sense::hover());
        let painter = ui.painter().with_clip_rect(rect);
        let center = pos2(rect.min.x + 9.0, rect.center().y);
        painter.circle_filled(center, 6.0, self.connection.status_color());
        painter.text(
            pos2(rect.min.x + 24.0, rect.center().y),
            Align2::LEFT_CENTER,
            self.connection.status_label(),
            theme::bold(15.0),
            theme::TEXT,
        );
        if let Some(hint) = self.connection.status_hint() {
            ui.label(
                RichText::new(hint)
                    .font(theme::body(12.0))
                    .color(theme::MUTED),
            );
        }
        ui.add_space(10.0);
        ui.label(
            RichText::new("版本")
                .font(theme::body(13.0))
                .color(theme::MUTED),
        );
        ui.label(
            RichText::new(env!("CARGO_PKG_VERSION"))
                .font(theme::body(14.0))
                .color(theme::TEXT),
        );
    }

    /// 所在地獨立視窗 —— 下拉式選擇鄉鎮（TREM-Lite 風格）。
    fn show_location_window(&mut self, ctx: &egui::Context) {
        if !self.settings.location_open {
            return;
        }
        let mut open = true;
        let mut area_changed = false;
        let mut selected_code: Option<u32> = None;
        let _ = egui::Window::new("所在地")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(400.0)
            .default_pos(pos2(180.0, 110.0))
            .show(ctx, |ui| {
                ui.set_width(376.0);
                ui.spacing_mut().item_spacing = Vec2::new(10.0, 8.0);
                ui.label(
                    RichText::new("我的測站")
                        .font(theme::bold(18.0))
                        .color(theme::TEXT),
                );
                let current = self
                    .config
                    .location_code()
                    .and_then(|code| self.names.get(&code))
                    .map(|(county, town)| format!("{county}, {town}"))
                    .unwrap_or_else(|| "未設定".to_string());
                let mut selected = current.clone();
                egui::ComboBox::from_id_salt("location-area-combo")
                    .selected_text(selected.as_str())
                    .width(340.0)
                    .show_ui(ui, |ui| {
                        let query = self.settings.area_query.trim().to_lowercase();
                        ui.add(
                            egui::TextEdit::singleline(&mut self.settings.area_query)
                                .hint_text("搜尋縣市或鄉鎮")
                                .font(theme::body(13.0))
                                .desired_width(300.0),
                        );
                        ui.separator();
                        let mut areas: Vec<(u32, String, String)> = self
                            .names
                            .iter()
                            .filter(|(_, (county, town))| {
                                query.is_empty()
                                    || county.to_lowercase().contains(&query)
                                    || town.to_lowercase().contains(&query)
                            })
                            .map(|(code, (county, town))| (*code, county.clone(), town.clone()))
                            .collect();
                        areas.sort_by_key(|(code, _, _)| *code);
                        for (code, county, town) in areas.into_iter().take(200) {
                            let text = format!("{county}, {town}");
                            if ui
                                .selectable_label(selected == text, text.clone())
                                .clicked()
                            {
                                selected = text;
                                selected_code = Some(code);
                            }
                        }
                    });
                if selected_code.is_none() && selected != current {
                    if let Some(code) = self
                        .names
                        .iter()
                        .find(|(_, (county, town))| format!("{county}, {town}") == selected)
                        .map(|(code, _)| *code)
                    {
                        selected_code = Some(code);
                    }
                }
                if self.config.location_code().is_some()
                    && ui
                        .button(RichText::new("清除所在地").font(theme::body(13.0)))
                        .clicked()
                {
                    self.config.location.area.clear();
                    area_changed = true;
                }
                ui.label(
                    RichText::new("主畫面會在地圖上標示所在地，並顯示所在地預估。")
                        .font(theme::body(12.0))
                        .color(theme::MUTED),
                );
            });
        if !open {
            self.settings.location_open = false;
        }
        if let Some(code) = selected_code {
            self.config.location.area = code.to_string();
            area_changed = true;
        }
        if area_changed {
            self.clf_probs = None;
            self.refresh_clf();
            match self.config.save() {
                Ok(()) => {}
                Err(error) => log::warn!("設定檔儲存失敗：{error}"),
            }
        }
    }

    /// 左上角的主頁（房子）與設定（齒輪）圓形按鈕。
    fn top_left(&mut self, ctx: &egui::Context) {
        egui::Area::new(egui::Id::unique("top-left"))
            .anchor(Align2::LEFT_TOP, Vec2::new(EDGE, EDGE))
            .show(ctx, |ui| {
                ui.vertical(|ui| {
                    if circle_button(ui, "⌂")
                        .on_hover_text("主頁：回到臺灣全圖")
                        .clicked()
                    {
                        self.fit_taiwan();
                    }
                    ui.add_space(10.0);
                    if circle_button(ui, "⚙").on_hover_text("設定").clicked() {
                        if self.settings.open {
                            ctx.send_viewport_cmd_to(
                                settings_viewport_id(),
                                ViewportCommand::Focus,
                            );
                        } else {
                            self.settings.open = true;
                        }
                    }
                });
            });
    }

    /// 左下角的時間 —— 重播時顯示重播時鐘（黃色），回到即時就恢復白字。
    fn bottom_left(&self, ctx: &egui::Context) {
        egui::Area::new(egui::Id::unique("bottom-left"))
            .anchor(Align2::LEFT_BOTTOM, Vec2::new(EDGE, -EDGE))
            .show(ctx, |ui| {
                let (text, color) = if self.replay.is_some() {
                    (clock::format_millis(self.now_ms()), theme::EEW_WARN)
                } else {
                    (clock::now(), theme::TEXT)
                };
                ui.label(RichText::new(text).font(theme::body(15.0)).color(color));
            });
    }

    /// 震度圖例 —— 固定顯示。
    fn legend(&self, ctx: &egui::Context) {
        egui::Area::new(egui::Id::unique("legend"))
            .anchor(Align2::LEFT_BOTTOM, Vec2::new(EDGE, -EDGE - 28.0))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    for level in 1..=9u8 {
                        let (rect, _) =
                            ui.allocate_exact_size(Vec2::new(22.0, 18.0), Sense::hover());
                        ui.painter().rect_filled(
                            rect,
                            CornerRadius::same(4),
                            theme::INTENSITY[level as usize],
                        );
                        ui.painter().text(
                            rect.center(),
                            Align2::CENTER_CENTER,
                            theme::intensity_label(level),
                            theme::body(11.0),
                            theme::intensity_text_color(level),
                        );
                    }
                });
            });
    }

    /// 畫面上方的錯誤提示。
    fn notice_bar(&self, ctx: &egui::Context) {
        let Some(notice) = &self.notice else {
            return;
        };
        egui::Area::new(egui::Id::unique("notice"))
            .anchor(Align2::CENTER_TOP, Vec2::new(0.0, EDGE))
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(theme::ALERT.linear_multiply(0.85))
                    .corner_radius(theme::RADIUS_PILL)
                    .inner_margin(egui::Margin::symmetric(16, 8))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(notice.as_str())
                                .font(theme::body(13.0))
                                .color(theme::TEXT),
                        );
                    });
            });
    }

    /// 子母畫面 —— 主視窗隱藏或最小化、且有生效中的預警時顯示（舊版 `show-pip`）。
    fn show_pip(&mut self) {
        let viewport_id = egui::ViewportId::from_hash_of("trem-pip");
        let minimized = self
            .ctx
            .input(|input| input.viewport().minimized)
            .unwrap_or(false);
        let hidden = !self.window_visible || minimized;
        if !hidden {
            self.pip_dismissed_for = None;
        }
        let eew = if hidden && self.config.behavior.show_pip && self.replay.is_none() {
            self.board
                .current(self.now_ms())
                .filter(|eew| self.pip_dismissed_for.as_deref() != Some(eew.id.as_str()))
                .cloned()
        } else {
            None
        };
        let Some(eew) = eew else {
            if self.pip_open {
                self.pip_open = false;
                self.ctx
                    .send_viewport_cmd_to(viewport_id, ViewportCommand::Close);
            }
            return;
        };

        self.pip_open = true;
        let viewport = egui::ViewportBuilder::default()
            .with_title("TREM-Go 子母畫面")
            .with_inner_size([300.0, 152.0])
            .with_resizable(false)
            .with_decorations(false)
            .with_always_on_top();
        let mut return_main = false;
        let mut dismiss = false;
        self.ctx
            .show_viewport_immediate(viewport_id, viewport, |ui, _class| {
                paint_pip(ui, &eew, &mut return_main, &mut dismiss);
            });
        if return_main {
            self.window_visible = true;
            self.pip_dismissed_for = None;
            self.ctx.send_viewport_cmd(ViewportCommand::Visible(true));
            self.ctx.send_viewport_cmd(ViewportCommand::Focus);
        }
        if dismiss {
            self.pip_dismissed_for = Some(eew.id.clone());
        }
    }

    /// 滑鼠懸停的鄉鎮名稱。
    fn town_tooltip(&self, ctx: &egui::Context) {
        let Some((index, pos)) = self.hovered_town else {
            return;
        };
        let Some(district) = self.map.towns.districts.get(index) else {
            return;
        };
        if district.name.is_empty() {
            return;
        }
        egui::Area::new(egui::Id::unique("town-tooltip"))
            .fixed_pos(pos + Vec2::new(14.0, 14.0))
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(theme::SURFACE)
                    .corner_radius(theme::RADIUS_ITEM)
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(district.name.as_str())
                                .font(theme::body(13.0))
                                .color(theme::TEXT),
                        );
                    });
            });
    }
}

impl eframe::App for TremGo {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.pump();
        let signals = self.board.expire(self.now_ms());
        self.handle_signals(signals);

        // 系統匣要在事件迴圈跑起來之後建立（macOS 的限制）。
        if !self.tray_checked {
            self.tray_checked = true;
            match Tray::new() {
                Ok(tray) => self.tray = Some(tray),
                Err(error) => log::warn!("系統匣建立失敗：{error}"),
            }
        }
        match self.tray.as_ref().and_then(Tray::poll) {
            Some(TrayAction::ToggleVisible) => {
                self.window_visible = !self.window_visible;
                self.ctx
                    .send_viewport_cmd(ViewportCommand::Visible(self.window_visible));
                if self.window_visible {
                    self.ctx.send_viewport_cmd(ViewportCommand::Focus);
                }
            }
            Some(TrayAction::Quit) => self.ctx.send_viewport_cmd(ViewportCommand::Close),
            None => {}
        }

        // 關閉按鈕：依設定縮到系統匣，而不是直接結束。
        if self.config.behavior.close_to_tray
            && ui.ctx().input(|input| input.viewport().close_requested())
        {
            self.ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.window_visible = false;
            self.ctx.send_viewport_cmd(ViewportCommand::Visible(false));
        }

        // 有預警時波前圓與閃爍需要 100 毫秒的節奏，平常每秒更新時鐘就夠。
        let interval = if self.board.active().is_empty() {
            1000
        } else {
            100
        };
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(interval));

        egui::CentralPanel::no_frame().show(ui, |ui| self.map_panel(ui));

        let ctx = ui.ctx().clone();
        self.side_panel(&ctx);
        self.top_left(&ctx);
        self.show_settings(&ctx);
        self.bottom_left(&ctx);
        self.legend(&ctx);
        self.notice_bar(&ctx);
        self.town_tooltip(&ctx);
        self.show_pip();
        self.check_update_restart();
    }
}

// ---- 小元件 --------------------------------------------------------------

/// 新預警的桌面通知。
fn notify_eew(eew: &ActiveEew, status: Status) {
    let kind = match status {
        Status::Warn => "注意",
        Status::Alert => "警報",
        Status::Cancel => "取消",
    };
    let location = if eew.loc.is_empty() {
        "未知區域"
    } else {
        eew.loc.as_str()
    };
    let max = if eew.max == 0 {
        "?".to_string()
    } else {
        theme::intensity_label(eew.max.min(9)).to_string()
    };
    let _ = notify_rust::Notification::new()
        .appname("TREM-Go")
        .summary(&format!("地震速報（{kind}）"))
        .body(&format!("{location}　M{:.1}　最大震度{max}", eew.mag))
        .show();
}

/// 子母畫面的內容 —— 狀態色標題列（可拖曳）、震度方塊、地點與規模深度。
fn paint_pip(ui: &mut Ui, eew: &ActiveEew, return_main: &mut bool, dismiss: &mut bool) {
    let rect = ui.max_rect();
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, theme::RADIUS_CARD, theme::SURFACE);

    let (fill, foreground) = match eew.status {
        Status::Warn => (theme::EEW_WARN, theme::BLACK),
        Status::Alert => (theme::EEW_ALERT, theme::TEXT),
        Status::Cancel => (theme::EEW_CANCEL, theme::TEXT),
    };

    // 標題列：左邊狀態文字，右邊「返回主視窗」與「關閉」；整條可拖曳。
    let bar = Rect::from_min_size(rect.min, Vec2::new(rect.width(), 28.0));
    let bar_radius = CornerRadius {
        nw: 16,
        ne: 16,
        sw: 0,
        se: 0,
    };
    painter.rect_filled(bar, bar_radius, fill);
    let drag = ui.interact(bar, ui.scope_id().with("pip-drag"), Sense::click_and_drag());
    if drag.dragged() {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
    let status = match eew.status {
        Status::Warn => "地震速報（注意）",
        Status::Alert => "地震速報（警報）",
        Status::Cancel => "地震速報（取消）",
    };
    painter.text(
        pos2(bar.min.x + 10.0, bar.center().y),
        Align2::LEFT_CENTER,
        status,
        theme::bold(13.0),
        foreground,
    );

    let close = Rect::from_min_size(pos2(bar.max.x - 26.0, bar.min.y + 4.0), Vec2::splat(20.0));
    let close_response = ui.interact(close, ui.scope_id().with("pip-close"), Sense::click());
    painter.text(
        close.center(),
        Align2::CENTER_CENTER,
        "×",
        theme::bold(16.0),
        foreground,
    );
    if close_response.clicked() {
        *dismiss = true;
    }
    let back = Rect::from_min_size(pos2(bar.max.x - 52.0, bar.min.y + 4.0), Vec2::splat(20.0));
    let back_response = ui.interact(back, ui.scope_id().with("pip-back"), Sense::click());
    painter.text(
        back.center(),
        Align2::CENTER_CENTER,
        "↗",
        theme::bold(14.0),
        foreground,
    );
    if back_response.clicked() {
        *return_main = true;
    }

    // 震度方塊與文字。
    let body = Rect::from_min_max(
        pos2(rect.min.x + 12.0, bar.max.y + 12.0),
        pos2(rect.max.x - 12.0, rect.max.y - 12.0),
    );
    let box_rect = Rect::from_min_size(body.min, Vec2::splat(64.0));
    let level = if eew.max == 0 {
        None
    } else {
        Some(eew.max.min(9))
    };
    painter.rect_filled(
        box_rect,
        theme::RADIUS_INTENSITY_BOX,
        theme::INTENSITY[level.unwrap_or(0) as usize],
    );
    painter.text(
        box_rect.center(),
        Align2::CENTER_CENTER,
        level.map(theme::intensity_label).unwrap_or("?"),
        theme::bold(40.0),
        level
            .map(theme::intensity_text_color)
            .unwrap_or(theme::TEXT),
    );

    let text_x = box_rect.max.x + 12.0;
    let location = if eew.loc.is_empty() {
        "未知區域"
    } else {
        eew.loc.as_str()
    };
    painter.text(
        pos2(text_x, body.min.y + 10.0),
        Align2::LEFT_CENTER,
        location,
        theme::bold(17.0),
        theme::TEXT,
    );
    painter.text(
        pos2(text_x, body.min.y + 33.0),
        Align2::LEFT_CENTER,
        format!("M {:.1}　深度 {:.1} ㎞", eew.mag, eew.depth),
        theme::body(13.0),
        theme::MUTED,
    );
    let serial = if eew.is_final {
        format!("#{} (最終)", eew.serial)
    } else {
        format!("第 {} 報", eew.serial)
    };
    painter.text(
        pos2(text_x, body.min.y + 54.0),
        Align2::LEFT_CENTER,
        serial,
        theme::body(12.0),
        theme::MUTED,
    );

    if eew.status == Status::Cancel {
        painter.rect_filled(
            body,
            theme::RADIUS_INNER,
            Color32::from_rgba_unmultiplied(0, 0, 0, 120),
        );
        painter.text(
            body.center(),
            Align2::CENTER_CENTER,
            "此地震速報已取消",
            theme::bold(16.0),
            theme::TEXT,
        );
    }
}

/// 所在地預估卡 —— 舊版 `WaveTimer.vue`。
fn wave_timer_card(ui: &mut Ui, estimate: &LocalEstimate, badge: Option<usize>) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 80.0), Sense::hover());
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, theme::RADIUS_BOX, theme::SURFACE);

    // 標題列：左邊「所在地預估」，多場預警時右邊顯示編號。
    let header_cy = rect.min.y + 16.0;
    painter.text(
        pos2(rect.min.x + 12.0, header_cy),
        Align2::LEFT_CENTER,
        "所在地預估",
        theme::body(11.5),
        theme::fade(theme::TEXT, 0.65),
    );
    if let Some(index) = badge {
        let badge_center = pos2(rect.max.x - 21.0, header_cy);
        painter.circle_filled(badge_center, 9.0, theme::BADGE);
        painter.text(
            badge_center,
            Align2::CENTER_CENTER,
            index.to_string(),
            theme::bold(11.0),
            theme::BLACK,
        );
    }

    // 內容列：震度方塊 + P/S 波倒數。
    let container = Rect::from_min_max(
        pos2(rect.min.x + 8.0, rect.min.y + 28.0),
        pos2(rect.max.x - 8.0, rect.max.y - 8.0),
    );
    painter.rect_filled(container, theme::RADIUS_ITEM, theme::SURFACE_VARIANT);

    let level = estimate.level.min(9);
    let intensity_box = Rect::from_min_size(container.min, Vec2::splat(44.0));
    painter.rect_filled(
        intensity_box,
        theme::RADIUS_ITEM,
        theme::INTENSITY[level as usize],
    );
    painter.text(
        intensity_box.center(),
        Align2::CENTER_CENTER,
        theme::intensity_label(level),
        theme::bold(28.0),
        theme::intensity_text_color(level),
    );

    let timers = Rect::from_min_max(
        pos2(intensity_box.max.x + 8.0, container.min.y),
        pos2(container.max.x - 4.0, container.max.y),
    );
    let column = timers.width() / 2.0;
    for (offset, (name, left)) in [("P波", estimate.p_left), ("S波", estimate.s_left)]
        .into_iter()
        .enumerate()
    {
        let x = timers.min.x + column * offset as f32;
        if offset == 1 {
            painter.line_segment(
                [pos2(x, timers.min.y + 9.0), pos2(x, timers.max.y - 9.0)],
                Stroke::new(1.0, theme::fade(theme::TEXT, 0.12)),
            );
        }
        painter.text(
            pos2(x + 10.0, container.min.y + 8.5),
            Align2::LEFT_CENTER,
            name,
            theme::body(11.5),
            theme::fade(theme::TEXT, 0.6),
        );
        let value = if left > 0 {
            left.to_string()
        } else {
            "抵達".to_string()
        };
        painter.text(
            pos2(x + 10.0, container.min.y + 28.5),
            Align2::LEFT_CENTER,
            value,
            theme::bold(if left > 0 { 20.0 } else { 18.0 }),
            theme::TEXT,
        );
    }
}

/// 規模與深度 —— 左邊紫色色條、右邊紅色色條，背景壓著淡淡的「規模」「深度」。
fn paint_parameters(painter: &egui::Painter, row: Rect, mag: f64, depth: f64) {
    let number_font = theme::bold(20.0);
    let unit_font = theme::body(12.0);
    let unit_color = theme::fade(theme::TEXT, 0.75);
    let number_text = depth.to_string();
    let number_width = painter
        .layout_no_wrap(number_text.clone(), number_font.clone(), theme::TEXT)
        .size()
        .x;
    let unit_width = painter
        .layout_no_wrap("㎞".to_string(), unit_font.clone(), unit_color)
        .size()
        .x;
    let depth_width = number_width + 4.0 + unit_width;
    let depth_left = row.max.x - 8.0 - depth_width;

    // 深度：色條在右。
    let depth_bar = Rect::from_min_size(
        pos2(row.max.x - 4.0, row.min.y),
        Vec2::new(4.0, row.height()),
    );
    painter.rect_filled(depth_bar, CornerRadius::same(2), theme::DEPTH_BAR);
    let cy = row.center().y + 3.0;
    painter.text(
        pos2(depth_left, cy),
        Align2::LEFT_CENTER,
        number_text,
        number_font,
        theme::TEXT,
    );
    painter.text(
        pos2(depth_left + number_width + 4.0, cy),
        Align2::LEFT_CENTER,
        "㎞",
        unit_font,
        unit_color,
    );

    // 規模：色條在左，背景字「規模」。
    let mag_rect = Rect::from_min_max(row.min, pos2(depth_left - 8.0, row.max.y));
    let mag_bar = Rect::from_min_size(mag_rect.min, Vec2::new(4.0, mag_rect.height()));
    painter.rect_filled(mag_bar, CornerRadius::same(2), theme::MAG_BAR);
    painter.text(
        pos2(mag_rect.min.x + 6.0, row.center().y),
        Align2::LEFT_CENTER,
        "規模",
        theme::bold(28.0),
        theme::fade(theme::TEXT, 0.15),
    );
    let m_font = theme::body(16.0);
    let m_width = painter
        .layout_no_wrap("M".to_string(), m_font.clone(), theme::TEXT)
        .size()
        .x;
    painter.text(
        pos2(mag_rect.min.x + 8.0, row.center().y + 2.0),
        Align2::LEFT_CENTER,
        "M",
        m_font,
        theme::fade(theme::TEXT, 0.75),
    );
    painter.text(
        pos2(mag_rect.min.x + 8.0 + m_width + 4.0, row.center().y + 1.0),
        Align2::LEFT_CENTER,
        format!("{mag:.1}"),
        theme::bold(24.0),
        theme::TEXT,
    );
}

/// 取消遮罩 —— 半透明黑底、「取 消」大字與說明，文字帶四向黑色陰影。
fn paint_cancel_overlay(painter: &egui::Painter, body: Rect) {
    painter.rect_filled(
        body,
        theme::RADIUS_INNER,
        Color32::from_rgba_unmultiplied(0, 0, 0, 102),
    );
    let overlay = painter.with_clip_rect(body);
    let center = body.center();
    let span = body.width() * 0.3;
    shadowed_text(
        &overlay,
        pos2(center.x - span / 2.0, center.y - 11.0),
        Align2::LEFT_CENTER,
        "取",
        theme::bold(36.0),
    );
    shadowed_text(
        &overlay,
        pos2(center.x + span / 2.0, center.y - 11.0),
        Align2::RIGHT_CENTER,
        "消",
        theme::bold(36.0),
    );
    shadowed_text(
        &overlay,
        pos2(center.x, center.y + 22.0),
        Align2::CENTER_CENTER,
        "此地震速報已取消",
        theme::body(14.0),
    );
}

/// 四向黑色陰影的白字（舊版 `text-shadow: 2px 2px black, ...`）。
fn shadowed_text(painter: &egui::Painter, pos: Pos2, align: Align2, text: &str, font: FontId) {
    for offset in [
        Vec2::new(2.0, 2.0),
        Vec2::new(-2.0, -2.0),
        Vec2::new(-2.0, 2.0),
        Vec2::new(2.0, -2.0),
    ] {
        painter.text(pos + offset, align, text, font.clone(), theme::BLACK);
    }
    painter.text(pos, align, text, font, theme::TEXT);
}

/// 最大觀測震度的一列 —— 震度膠囊、縣市、鄉鎮。
fn observed_row(ui: &mut Ui, item: &Observed) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 24.0), Sense::hover());
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, CornerRadius::same(12), theme::BACKGROUND_VARIANT);
    let level = item.level.min(9);
    let capsule = Rect::from_min_size(rect.min, Vec2::new(44.0, 24.0));
    painter.rect_filled(
        capsule,
        CornerRadius::same(12),
        theme::INTENSITY[level as usize],
    );
    painter.text(
        capsule.center(),
        Align2::CENTER_CENTER,
        theme::intensity_label(level),
        theme::bold(19.0),
        theme::intensity_text_color(level),
    );
    let y = rect.center().y;
    let county = painter.text(
        pos2(capsule.max.x + 8.0, y),
        Align2::LEFT_CENTER,
        item.county.as_str(),
        theme::bold(13.0),
        theme::TEXT,
    );
    painter.text(
        pos2(county.max.x + 8.0, y),
        Align2::LEFT_CENTER,
        item.town.as_str(),
        theme::body(13.0),
        theme::TEXT,
    );
}

/// 卡片外框。
fn card(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(theme::SURFACE_VARIANT)
        .corner_radius(theme::RADIUS_CARD)
        .inner_margin(egui::Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(SIDE_WIDTH - 28.0);
            add_contents(ui);
        });
}

/// 重播中的狀態膠囊 —— 黃底黑字，右邊是正方形停止按鈕；按下時回傳 `true`。
fn replay_pill(ui: &mut Ui, elapsed_secs: u64, file_total_secs: Option<u64>) -> bool {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(SIDE_WIDTH, 40.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, theme::RADIUS_PILL, theme::EEW_WARN);
    ui.painter().text(
        pos2(rect.min.x + 16.0, rect.center().y),
        Align2::LEFT_CENTER,
        "重播中…",
        theme::bold(14.0),
        theme::BLACK,
    );

    // 右邊的停止按鈕：正方形代表停止。
    let stop_rect =
        Rect::from_center_size(pos2(rect.max.x - 26.0, rect.center().y), Vec2::splat(28.0));
    let stop = ui.interact(stop_rect, ui.scope_id().with("replay-stop"), Sense::click());
    let total = file_total_secs.unwrap_or(600);
    ui.painter().text(
        pos2(stop_rect.min.x - 10.0, rect.center().y),
        Align2::RIGHT_CENTER,
        format!("{elapsed_secs} / {total} 秒"),
        theme::body(11.0),
        theme::fade(theme::BLACK, 0.65),
    );
    let fill = if stop.is_pointer_button_down_on() {
        theme::fade(theme::BLACK, 0.28)
    } else if stop.hovered() {
        theme::fade(theme::BLACK, 0.16)
    } else {
        theme::fade(theme::BLACK, 0.08)
    };
    ui.painter().circle_filled(stop_rect.center(), 14.0, fill);
    ui.painter().rect_filled(
        Rect::from_center_size(stop_rect.center(), Vec2::splat(9.0)),
        CornerRadius::same(2),
        theme::BLACK,
    );
    stop.on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

/// 更新已就緒的提示膠囊 —— 點擊立即重新啟動。
fn update_pill(ui: &mut Ui, version: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(SIDE_WIDTH, 32.0), Sense::click());
    let fill = if response.hovered() {
        theme::BOX[0]
    } else {
        theme::BOX[0].linear_multiply(0.8)
    };
    ui.painter().rect_filled(rect, theme::RADIUS_PILL, fill);
    ui.painter().text(
        pos2(rect.min.x + 16.0, rect.center().y),
        Align2::LEFT_CENTER,
        format!("更新 {version} 已就緒，點擊重啟"),
        theme::body(13.0),
        theme::BLACK,
    );
    response
}

/// 膠囊按鈕。
fn pill_button(ui: &mut Ui, text: &str) -> Response {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), theme::bold(13.0), theme::TEXT);
    let (rect, response) =
        ui.allocate_exact_size(galley.size() + Vec2::new(20.0, 10.0), Sense::click());
    let fill = if response.is_pointer_button_down_on() {
        theme::SURFACE.linear_multiply(1.45)
    } else if response.hovered() {
        theme::SURFACE.linear_multiply(1.25)
    } else {
        theme::SURFACE
    };
    ui.painter().rect_filled(rect, theme::RADIUS_PILL, fill);
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, theme::TEXT);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// 圓形圖示按鈕 —— 左側按鈕統一用同一種底色，只有按下時加深。
fn circle_button(ui: &mut Ui, glyph: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::click());
    let fill = if response.is_pointer_button_down_on() {
        theme::SURFACE.linear_multiply(1.5)
    } else if response.hovered() {
        theme::SURFACE.linear_multiply(1.25)
    } else {
        theme::SURFACE
    };
    ui.painter().circle_filled(rect.center(), 20.0, fill);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        glyph,
        theme::body(20.0),
        theme::TEXT,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// 報告「複製」按鈕的文字摘要。
fn report_summary(row: &ReportListItem, detail: Option<&Report>) -> String {
    let mut text = format!(
        "地震報告 {}\n{}\n規模 M{:.1}　深度 {:.1} km\n{} 發震",
        row.id,
        row.loc,
        row.mag,
        row.depth,
        clock::format_millis(row.time)
    );
    if let Some(report) = detail {
        if let Some(trem) = report.trem {
            text.push_str(&format!(
                "\nTREM 最大震度 {}",
                theme::intensity_label(trem.min(9))
            ));
        }
        if !report.list.is_empty() {
            let mut counties: Vec<(&String, &CityIntensity)> = report.list.iter().collect();
            counties.sort_by(|a, b| b.1.int.cmp(&a.1.int).then_with(|| a.0.cmp(b.0)));
            text.push_str("\n各地最大震度：");
            for (county, city) in counties {
                text.push_str(&format!(
                    "\n{} {}",
                    theme::intensity_label(city.int.min(9)),
                    county
                ));
            }
        }
    }
    text
}

/// 把文字截到指定寬度，超出時以「…」結尾。
fn truncate_to_width(painter: &egui::Painter, text: &str, font: &FontId, max_width: f32) -> String {
    let full = painter
        .layout_no_wrap(text.to_string(), font.clone(), theme::TEXT)
        .size()
        .x;
    if full <= max_width {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut end = chars.len().saturating_sub(1);
    while end > 0 {
        let candidate = format!("{}…", chars[..end].iter().collect::<String>());
        let width = painter
            .layout_no_wrap(candidate.clone(), font.clone(), theme::TEXT)
            .size()
            .x;
        if width <= max_width {
            return candidate;
        }
        end -= 1;
    }
    "…".to_string()
}

/// 測站的（縣市, 鄉鎮）顯示字串。
fn station_place(station: &Station) -> String {
    match &station.place {
        Some((county, town)) => format!("{county}{town}"),
        None => "未知測站".to_string(),
    }
}

/// 報告清單的一列（可點選）—— 固定高度、固定欄寬，長文字截斷。
fn report_row(ui: &mut Ui, item: &ReportListItem, selected: bool) -> Response {
    let level = item.int.or(item.trem).unwrap_or(0).min(9);
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 68.0), Sense::click());
    let fill = if selected {
        theme::SURFACE.linear_multiply(1.35)
    } else if response.hovered() {
        theme::SURFACE.linear_multiply(1.15)
    } else {
        theme::SURFACE
    };
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, theme::RADIUS_ITEM, fill);

    let badge = Rect::from_min_size(
        pos2(rect.min.x + 8.0, rect.center().y - 24.0),
        Vec2::splat(48.0),
    );
    painter.rect_filled(badge, theme::RADIUS_BADGE, theme::INTENSITY[level as usize]);
    painter.text(
        badge.center(),
        Align2::CENTER_CENTER,
        theme::intensity_label(level),
        theme::bold(24.0),
        theme::intensity_text_color(level),
    );

    // 右欄：規模與深度，固定靠右對齊。
    let right = rect.max.x - 10.0;
    painter.text(
        pos2(right, rect.center().y - 10.0),
        Align2::RIGHT_CENTER,
        format!("M{:.1}", item.mag),
        theme::bold(16.0),
        theme::TEXT,
    );
    painter.text(
        pos2(right, rect.center().y + 11.0),
        Align2::RIGHT_CENTER,
        format!("{:.1} km", item.depth),
        theme::body(13.0),
        theme::MUTED,
    );

    // 左欄：地點與「編號 · 時間」。
    let left = badge.max.x + 10.0;
    let max_width = (right - 60.0 - left).max(0.0);
    let loc_font = theme::bold(16.0);
    let loc = truncate_to_width(&painter, item.loc.as_str(), &loc_font, max_width);
    painter.text(
        pos2(left, rect.center().y - 10.0),
        Align2::LEFT_CENTER,
        loc,
        loc_font,
        theme::TEXT,
    );
    let sub = format!("{} · {}", item.id, clock::format_short(item.time));
    let sub_font = theme::body(13.0);
    let sub = truncate_to_width(&painter, &sub, &sub_font, max_width);
    painter.text(
        pos2(left, rect.center().y + 11.0),
        Align2::LEFT_CENTER,
        sub,
        sub_font,
        theme::MUTED,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// 地震報告明細裡的一列縣市震度。
fn county_row(ui: &mut Ui, county: &str, intensity: u8) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 24.0), Sense::hover());
    let painter = ui.painter().with_clip_rect(rect);
    let level = intensity.min(9);
    let chip = Rect::from_min_size(
        pos2(rect.min.x, rect.center().y - 11.0),
        Vec2::new(36.0, 22.0),
    );
    painter.rect_filled(
        chip,
        CornerRadius::same(6),
        theme::INTENSITY[level as usize],
    );
    painter.text(
        chip.center(),
        Align2::CENTER_CENTER,
        theme::intensity_label(level),
        theme::bold(13.0),
        theme::intensity_text_color(level),
    );
    let font = theme::body(13.0);
    let max_width = (rect.max.x - chip.max.x - 10.0).max(0.0);
    let name = truncate_to_width(&painter, county, &font, max_width);
    painter.text(
        pos2(chip.max.x + 8.0, rect.center().y),
        Align2::LEFT_CENTER,
        name,
        font,
        theme::TEXT,
    );
}

/// 設定視窗左側選單的一項。
fn settings_tab_button(ui: &mut Ui, label: &str, selected: bool) -> Response {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 34.0), Sense::click());
    let fill = if selected {
        theme::SURFACE
    } else if response.hovered() {
        theme::SURFACE.linear_multiply(0.8)
    } else {
        Color32::TRANSPARENT
    };
    let painter = ui.painter().with_clip_rect(rect);
    if fill != Color32::TRANSPARENT {
        painter.rect_filled(rect, CornerRadius::same(8), fill);
    }
    let font = if selected {
        theme::bold(14.0)
    } else {
        theme::body(14.0)
    };
    let shown = truncate_to_width(&painter, label, &font, (width - 16.0).max(0.0));
    painter.text(
        pos2(rect.min.x + 8.0, rect.center().y),
        Align2::LEFT_CENTER,
        shown,
        font,
        if selected { theme::TEXT } else { theme::MUTED },
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// 「關於」頁 —— 顯示 SVG logo 與專案資訊。
fn settings_about(ui: &mut Ui) {
    ui.label(
        RichText::new("關於")
            .font(theme::bold(20.0))
            .color(theme::TEXT),
    );
    ui.add_space(14.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(64.0, 64.0), Sense::hover());
    paint_logo(&ui.painter().with_clip_rect(rect), rect);
    ui.add_space(8.0);
    ui.label(
        RichText::new("TREM-Go")
            .font(theme::bold(20.0))
            .color(theme::TEXT),
    );
    ui.label(
        RichText::new(format!("版本 {}", env!("CARGO_PKG_VERSION")))
            .font(theme::body(13.0))
            .color(theme::MUTED),
    );
    ui.add_space(10.0);
    ui.label(
        RichText::new("以 Rust 重寫的臺灣即時地震監測桌面軟體。")
            .font(theme::body(13.0))
            .color(theme::TEXT),
    );
    ui.label(
        RichText::new("資料來源：ExpTech Studio TREM · 非官方資訊，以中央氣象署發布為準。")
            .font(theme::body(12.0))
            .color(theme::MUTED),
    );
    ui.label(
        RichText::new("授權：AGPL-3.0-only")
            .font(theme::body(12.0))
            .color(theme::MUTED),
    );
}

/// 畫簡單的 logo —— 深色圓底加上藍色震波，與 assets/logo.svg 一致。
fn paint_logo(painter: &egui::Painter, rect: Rect) {
    let center = rect.center();
    let radius = rect.width().min(rect.height()) / 2.0;
    painter.circle_filled(center, radius, theme::SURFACE_VARIANT);
    painter.circle_stroke(center, radius, Stroke::new(2.0, theme::WAVE_P));
    let w = radius * 1.2;
    let h = radius * 0.62;
    let points = [
        pos2(center.x - w, center.y),
        pos2(center.x - w * 0.45, center.y),
        pos2(center.x - w * 0.22, center.y - h),
        pos2(center.x + w * 0.12, center.y + h),
        pos2(center.x + w * 0.38, center.y),
        pos2(center.x + w, center.y),
    ];
    for pair in points.windows(2) {
        painter.line_segment([pair[0], pair[1]], Stroke::new(2.5, theme::WAVE_P));
    }
}

/// 設定視窗的勾選列。
fn setting_check(ui: &mut Ui, value: &mut bool, text: &str) -> bool {
    ui.checkbox(
        value,
        RichText::new(text)
            .font(theme::body(14.0))
            .color(theme::TEXT),
    )
    .changed()
}

/// 測站卡片裡的一列讀數。
fn reading_row(ui: &mut Ui, label: &str, value: &str) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 20.0), Sense::hover());
    let painter = ui.painter().with_clip_rect(rect);
    painter.text(
        pos2(rect.min.x, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        theme::body(12.0),
        theme::MUTED,
    );
    painter.text(
        pos2(rect.max.x, rect.center().y),
        Align2::RIGHT_CENTER,
        value,
        theme::bold(14.0),
        theme::TEXT,
    );
}
