//! 主畫面 —— 全螢幕向量地圖加上浮動卡片與右側地震報告抽屜。
//!
//! 左上角是「主頁」與「設定」圓形按鈕，其下固定顯示「即時地動資料」（我的測站）；
//! 右緣是可收合的地震報告抽屜，右側卡片放在抽屜左邊；左上角下方以外不擋地圖。

use crate::audio::{Audio, Clip};
use crate::boxes;
use crate::clf::ClfModel;
use crate::clock;
use crate::config::{
    sanitize_ui_scale, Config, HillshadeLevel, IdleMap, UI_SCALE_MAX, UI_SCALE_MIN,
};
use crate::eew::{ActiveEew, EewBoard, Signal, Status};
use crate::estimate::{distance_km, epicenter_distance, local_countdown};
use crate::feed::{Feed, FeedMessage};
use crate::geo::{project, region_names, region_towns, MapView, RegionTown, MIN_ZOOM};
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
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use trem_core::client::Event;
use trem_core::intensity::level_from_float;
use trem_core::model::{Report, ReportListItem, RtsStationRaw, StationRecord};
use trem_core::replay::{self, ReplayClock};
use trem_core::report;
use trem_core::shake::{parse as parse_shake, ShakeReport};

/// 右側資訊欄的寬度（含底板內距）。
const SIDE_WIDTH: f32 = 300.0;
/// 右側資訊欄底板與內容的內距。
const SIDE_PAD: f32 = 8.0;
/// 浮動層與視窗邊緣的距離。
const EDGE: f32 = 14.0;
/// 測站圓點的基準半徑。
const STATION_RADIUS: f32 = 4.5;
/// EEW 資訊卡標題內層的高度（震度方塊 72 + 間距 4 + 頁尾 16 + 上下留白 16）。
const EEW_BODY_HEIGHT: f32 = 108.0;
/// 右側島狀欄（報告與即時地動資料）的寬度，與左側 EEW 卡相同寬度並排。
const REPORT_DRAWER_WIDTH: f32 = SIDE_WIDTH;
/// 報告收合時的小箭頭按鈕邊長。
/// 「即時地動資料」島卡的高度。
const STATION_CARD_H: f32 = 114.0;
/// 地震報告標題列高度。
const REPORT_BAR_H: f32 = 32.0;
/// 右欄島卡之間的垂直間距。
const COLUMN_GAP: f32 = 6.0;
/// 收合預覽報告卡之間的垂直間距。
const PREVIEW_GAP: f32 = 5.0;
/// 報告卡主體高度（大卡／標準卡）與選取展開按鈕列高度。
const REPORT_CARD_FEATURED_H: f32 = 88.0;
const REPORT_CARD_STD_H: f32 = 64.0;
const REPORT_CARD_FOOTER_H: f32 = 36.0;
/// 報告明細記憶體快取上限（份）。
const REPORT_DETAIL_CAP: usize = 64;
/// 自動對焦的最大縮放（避免小震剛發生時放大過頭）。
const FOCUS_MAX_ZOOM: f32 = 360.0;
/// RTS 觸發後讓閒置報告讓位的毫秒數（TREM-Lite `15000`）。
const RTS_REPORT_HOLD_MS: u64 = 15_000;
/// 震度速報佔據地圖的毫秒數（TREM-Lite `INTENSITY_SHOWN_MS` 7500 ms）。
const SHAKE_OVERLAY_MS: u64 = 7_500;
/// 震度速報的保留毫秒數（TREM-Lite `EXPIRY_TIME` 600000 ms）。
const SHAKE_EXPIRY_MS: u64 = 600_000;
/// RTS 觀測點不穩定：兩次觸發的最大間隔與橫幅持續時間（TREM-Lite `300000` ms）。
const RTS_UNSTABLE_WINDOW_MS: u64 = 300_000;
/// 錯誤通知橫幅自動消退前的停留時間。
const NOTICE_DURATION_MS: u64 = 10_000;
/// 警示橫幅進退場時間（150ms 過渡）。
const BANNER_FADE_MS: u64 = 150;
/// 警示橫幅外框尺寸與間距（對齊 wgpu native `draw_warnings` 84px 卡高、5px 間距）。
const BANNER_H: f32 = 84.0;
const BANNER_GAP: f32 = 5.0;
const BANNER_W: f32 = 184.0;
const NOTICE_W: f32 = 214.0;
/// 新報告單次高亮時長（2.4 秒平滑淡出，不循環）。
const REPORT_HIGHLIGHT_MS: u64 = 2_400;
/// 新報告 48 小時內才算新鮮（TREM-Lite `FRESH_MS`，過濾定期重發舊報告）。
const REPORT_FRESH_MS: u64 = 48 * 60 * 60 * 1_000;
/// 已見報告 ID 記憶上限（TREM-Lite `SEEN_LIMIT`）。
const REPORT_SEEN_LIMIT: usize = 200;
/// 震度方塊單次脈動時長（與預警／震度速報音效同步）。
const INTENSITY_PULSE_MS: u64 = 650;

// 設定視窗沿用主畫面的平面灰階色票（`theme`）：左側選單 `BACKGROUND`、內容底色 `PANEL`、
// 分組卡片 `CARD`、下拉欄位與級聯清單 `BACKGROUND`、彈出選單與工具提示 `SURFACE`。

/// 介面動畫開關（設定 → 一般 → 介面動畫）；關閉時所有過渡直接跳到終值。
static UI_ANIMATIONS: AtomicBool = AtomicBool::new(true);

/// 套用設定檔的「介面動畫」開關。
fn set_ui_animations(enabled: bool) {
    UI_ANIMATIONS.store(enabled, Ordering::Relaxed);
}

/// 依設定決定動畫時間常數：關閉動畫時給 0 秒，egui 會直接跳到終值。
fn anim_time(enabled: bool, time: f32) -> f32 {
    if enabled {
        time
    } else {
        0.0
    }
}

/// 把布林狀態平滑成 0–1（`cubic_out`）。egui 只在 0 < 值 < 1 的過渡期間要求重繪，
/// 動畫結束就停止，不會增加待機時的重繪次數。
///
/// 關閉動畫時改用 0 秒時間常數，讓 egui 內部的動畫狀態直接對齊終值，重新開啟時不會補播舊動畫。
fn anim_bool(ctx: &egui::Context, id: egui::Id, target: bool, time: f32) -> f32 {
    let time = anim_time(UI_ANIMATIONS.load(Ordering::Relaxed), time);
    ctx.animate_bool_with_time_and_easing(id, target, time, egui::emath::easing::cubic_out)
}

/// 按鈕的懸停與按下程度（0–1）：滑鼠移入淡入、按住加深，放開後平滑退回。
fn press_amounts(ctx: &egui::Context, id: egui::Id, hovered: bool, pressed: bool) -> (f32, f32) {
    let hover = anim_bool(ctx, id.with("hover"), hovered, theme::ANIM_HOVER);
    let press = anim_bool(ctx, id.with("press"), pressed, theme::ANIM_PRESS);
    (hover, press)
}

/// 實心按鈕的底色：平時 `SURFACE`、懸停提亮 1.25 倍、按住加深至 0.75 倍。
/// 所有自繪實心按鈕共用同一組比例，避免不同按鈕的按下方向不一致。
fn surface_button_fill(hover: f32, press: f32) -> Color32 {
    let fill = theme::mix(theme::SURFACE, theme::SURFACE.linear_multiply(1.25), hover);
    theme::mix(fill, theme::SURFACE.linear_multiply(0.75), press)
}

/// 縣市顯示順序（北到南，與 TREM-Lite `region` 表一致）。
const CITY_ORDER: [&str; 22] = [
    "基隆市",
    "臺北市",
    "新北市",
    "桃園市",
    "新竹市",
    "新竹縣",
    "苗栗縣",
    "臺中市",
    "彰化縣",
    "南投縣",
    "雲林縣",
    "嘉義市",
    "嘉義縣",
    "臺南市",
    "高雄市",
    "屏東縣",
    "臺東縣",
    "花蓮縣",
    "宜蘭縣",
    "澎湖縣",
    "金門縣",
    "連江縣",
];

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
}

/// RTS 摘要（TREM-Lite `ui.rtsInfo`）：整體搖晃程度與觸發測站數。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct RtsSummary {
    /// 全臺測站計測震度換算的搖晃程度（見 [`shake_level`]）。
    level: u32,
    /// 觸發中的測站數。
    trigger: u32,
}

/// 一個測站。
struct Station {
    id: String,
    plane: Vec2,
    /// 經度（搖晃程度以 0.05° 網格彙整，需要原始經緯度）。
    lon: f64,
    /// 緯度。
    lat: f64,
    /// 測站落在哪個偵測框。
    box_id: Option<u32>,
    /// 鄉鎮代碼（`region.json` 的 code）。
    code: u32,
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
    Update,
    About,
}

impl SettingsTab {
    const ALL: [Self; 5] = [
        Self::General,
        Self::Alerts,
        Self::Audio,
        Self::Update,
        Self::About,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::General => "一般",
            Self::Alerts => "警報",
            Self::Audio => "音效",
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
    /// 有可下載的版本（`versions` 依版本新到舊排序，第一筆是最新版），
    /// `selected` 是目前在下拉選單選中的版本。
    Available {
        versions: Vec<String>,
        selected: String,
    },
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

/// 自動對焦的目標類別。
#[derive(Debug, Clone, PartialEq, Eq)]
enum FocusMode {
    /// 震度速報剛發布的短暫地圖覆蓋 —— 對焦鄉鎮範圍，結束後改對焦地震報告。
    Shake,
    /// 進行中的事件（EEW 或 RTS 觸發測站）—— 觸發集合改變時對焦一次。
    Event,
    /// 閒置時的報告 —— 只在新報告出現時對焦一次。
    Report,
    /// 沒有事件也沒有報告可顯示 —— 事件結束後回臺灣全圖。
    Taiwan,
}

/// 級聯測站選單裡的一個鄉鎮。
struct TownStations {
    code: u32,
    town: String,
    ids: Vec<String>,
}

/// 級聯測站選單裡的一個縣市。
struct CityStations {
    city: String,
    towns: Vec<TownStations>,
}

/// 設定視窗的狀態。
#[derive(Default)]
struct SettingsUi {
    open: bool,
    tab: SettingsTab,
    /// 我的測站級聯選單是否開啟。
    station_picker_open: bool,
    /// 選單目前展開的縣市與鄉鎮代碼。
    picker_city: Option<String>,
    picker_town: Option<u32>,
    /// 剛打開選單時把目前選項捲進可視範圍一次（之後不再強制捲動）。
    picker_scroll_once: bool,
    /// 「還原預設」是否正在二次確認。
    confirm_reset: bool,
    /// 右下角短暫提示（訊息, 建立時間毫秒）—— 對應 TREM-Lite `settings-toast`。
    toast: Option<(String, u64)>,
}

/// 報告列動作：hover 按鈕（報告網頁、重播）或點卡片本體（放到地圖上看／還原）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReportRowAction {
    Map,
    Replay,
    Web,
}

/// 設定視窗收集的變更，離開視窗後一次套用。
#[derive(Default)]
struct SettingsChanges {
    save: bool,
    station_changed: bool,
    autostart: Option<bool>,
    reset: bool,
}

/// 設定視窗的原生視窗 ID。
fn settings_viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("trem-settings")
}

/// 截圖模式的工作：等畫面穩定後擷取整個視窗，存成 PNG 後自動關閉程式。
struct ScreenshotJob {
    path: std::path::PathBuf,
    deadline: std::time::Instant,
    requested: bool,
}

/// 主應用程式。
pub struct TremGo {
    ctx: egui::Context,
    map: Map,
    /// 預建並就地重用的地圖填色緩衝（縣市恆為 `SURFACE_VARIANT`，鄉鎮依狀態覆寫），避免每幀配置 `Vec`。
    map_county_colors: Vec<Color32>,
    map_town_colors: Vec<Color32>,
    map_town_strokes: Vec<Color32>,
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
    /// RTS 摘要（level／trigger），顯示在「即時地動資料」下方。
    rts_info: RtsSummary,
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
    /// 震度速報地圖覆蓋的起始時間（本機毫秒）—— 覆蓋只維持 [`SHAKE_OVERLAY_MS`]。
    shake_shown_ms: u64,
    /// 自動對焦是否正鎖在震度速報的短暫覆蓋上。
    shake_focusing: bool,
    /// 上一幀地圖是否在顯示震度速報覆蓋色 —— 用來在 7.5 秒到期當下重算填色。
    shake_overlay_on_map: bool,
    /// 上一幀地圖著色對應的輪播 EEW 索引 —— 多場 EEW 輪播切換時讓地圖底色跟著換。
    map_eew_index: Option<usize>,
    connection: Connection,
    /// 滑鼠懸停的鄉鎮（`map.towns` 的索引）與畫面座標。
    hovered_town: Option<(usize, Pos2)>,
    /// 地圖的畫面範圍。
    map_rect: Rect,
    /// 底圖填色版本 —— 變動時才重算填色 mesh（描邊網格由地圖模組自行判斷，不受此影響）。
    revision: u64,
    /// 是否已經依實際視窗大小調整過預設視角。
    fitted: bool,
    notice: Option<String>,
    /// 錯誤通知產生的本機時間（毫秒）與文字快取（關閉／到期後供退場淡出使用）。
    notice_since_ms: u64,
    notice_text_cache: String,
    /// 右上警示橫幅的進退場狀態（網路異常、觀測點不穩定、錯誤通知）。
    banner_net: BannerSlot,
    banner_unstable: BannerSlot,
    banner_notice: BannerSlot,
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
    /// 地震報告抽屜是否展開（false 時縮成右緣小把手）。
    reports_expanded: bool,
    /// 設定視窗。
    settings: SettingsUi,
    /// 使用者手動拖曳或縮放地圖後，暫停自動對焦（按小房子或雙擊解除）。
    focus_locked: bool,
    /// 自動對焦要平滑移動到的（中心平面座標, 縮放）。
    focus_target: Option<(Vec2, f32)>,
    /// 上次聚焦的事件來源 key（預警 id 與觸發測站集合）—— 只在集合改變時重新對焦。
    focus_event_key: String,
    /// 目前自動對焦是否鎖在事件上（事件結束後用它決定要不要回臺灣全圖）。
    focusing_event: bool,
    /// 最近一次 RTS 觸發的時間（毫秒），用來判斷閒置報告該不該讓位。
    last_rts_alert_ms: u64,
    /// 上一幀是否處於 RTS 觸發狀態（偵測剛開始觸發的瞬間）。
    rts_was_alert: bool,
    /// 最近一次 RTS 觀測點不穩定事件的時間（串流／重播毫秒，TREM-Lite `cache.unstable`）。
    rts_unstable_ms: u64,
    /// EEW 標題底色平滑過渡。
    header_fill: ColorTransition,
    /// 最近一次預警／震度速報更新音效的本機時間（毫秒），驅動震度方塊單次脈動。
    eew_pulse_ms: u64,
    shake_pulse_ms: u64,
    /// 新報告單次高亮與卡片插入展開狀態。
    report_highlights: ReportHighlights,
    /// 由登入啟動項目進入且需先隱藏主視窗。
    initial_hidden_pending: bool,
    /// 手動選了報告上圖但明細還沒回來 —— 明細到後再補一次包含鄉鎮點的對焦。
    report_fit_pending: bool,
    /// 最近請求過明細的報告與請求時間（避免每幀重複抓同一筆）。
    requested_reports: HashMap<String, u64>,
    /// 閒置模式上次自動對焦過的報告編號。
    focused_report: Option<String>,
    /// 截圖模式（`--screenshot`）的工作；平常為 `None`。
    screenshot: Option<ScreenshotJob>,
}

impl TremGo {
    /// 建立應用程式並啟動背景饋送。
    pub fn new(ctx: &egui::Context, config: Config, initial_hidden: bool) -> Result<Self, String> {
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
        ctx.set_zoom_factor(sanitize_ui_scale(config.behavior.ui_scale));

        let wake = ctx.clone();
        let feed = Feed::spawn(move || wake.request_repaint());
        let updater = update::Updater::spawn(config.update.clone(), {
            let wake = ctx.clone();
            move || wake.request_repaint()
        });

        let notice_since_ms = if notice.is_some() {
            clock::now_millis()
        } else {
            0
        };
        let notice_text_cache = notice.clone().unwrap_or_default();
        let map_county_colors = vec![theme::SURFACE_VARIANT; map.counties.districts.len()];
        let map_town_colors = vec![theme::SURFACE_VARIANT; map.towns.districts.len()];
        let map_town_strokes = vec![theme::TOWN_OUTLINE; map.towns.districts.len()];

        Ok(Self {
            ctx: ctx.clone(),
            map,
            map_county_colors,
            map_town_colors,
            map_town_strokes,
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
            rts_info: RtsSummary::default(),
            rts_audio: RtsAudio::default(),
            rts_eq: Vec::new(),
            reports: Vec::new(),
            report_details: HashMap::new(),
            selected_report: None,
            shake: None,
            shake_shown_ms: 0,
            shake_focusing: false,
            shake_overlay_on_map: false,
            map_eew_index: None,
            connection: Connection::Connecting,
            hovered_town: None,
            map_rect: Rect::NOTHING,
            revision: 0,
            fitted: false,
            notice,
            notice_since_ms,
            notice_text_cache,
            banner_net: BannerSlot::default(),
            banner_unstable: BannerSlot::default(),
            banner_notice: BannerSlot::default(),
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
            settings: SettingsUi::default(),
            focus_locked: false,
            focus_target: None,
            focus_event_key: String::new(),
            focusing_event: false,
            last_rts_alert_ms: 0,
            rts_was_alert: false,
            rts_unstable_ms: 0,
            header_fill: ColorTransition::new(theme::SURFACE),
            eew_pulse_ms: 0,
            shake_pulse_ms: 0,
            report_highlights: ReportHighlights::default(),
            initial_hidden_pending: initial_hidden,
            report_fit_pending: false,
            requested_reports: HashMap::new(),
            focused_report: None,
            screenshot: None,
        })
    }

    /// 啟用截圖模式：等 `delay` 讓字型、地圖與報告穩定後擷取視窗，存成 PNG 並關閉程式。
    pub fn schedule_screenshot(&mut self, path: std::path::PathBuf, delay: std::time::Duration) {
        self.screenshot = Some(ScreenshotJob {
            path,
            deadline: std::time::Instant::now() + delay,
            requested: false,
        });
        // 平常的更新節奏是 1 秒一次，這裡直接要求在等待時間到點時重繪，截圖不必多等一輪。
        self.ctx.request_repaint_after(delay);
    }

    /// 截圖模式每幀檢查：時間到就請 egui 擷取目前視窗，收到像素後寫檔並關閉。
    ///
    /// 截圖模式會跳過縮到系統匣與自動重啟更新，確保存完檔一定結束程式。
    fn handle_screenshot(&mut self, ctx: &egui::Context) {
        let Some(job) = &mut self.screenshot else {
            return;
        };
        if job.requested {
            // 擷取一直沒回來（例如視窗被最小化或繪圖後端失敗）時的保底：直接關閉，不要卡住。
            if std::time::Instant::now() >= job.deadline + std::time::Duration::from_secs(10) {
                log::error!("截圖逾時，關閉程式");
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            return;
        }
        if std::time::Instant::now() < job.deadline {
            return;
        }
        job.requested = true;
        let path = job.path.clone();
        let wake = ctx.clone();
        ctx.request_screenshot(move |image| {
            let [width, height] = image.resolution();
            let mut rgb = Vec::with_capacity(width * height * 3);
            for pixel in image.pixels() {
                rgb.extend_from_slice(&[pixel.r(), pixel.g(), pixel.b()]);
            }
            let png = crate::png::encode_rgb(width as u32, height as u32, &rgb);
            match std::fs::write(&path, png) {
                Ok(()) => log::info!("截圖已儲存：{}（{width}×{height}）", path.display()),
                Err(error) => log::error!("截圖寫入失敗（{}）：{error}", path.display()),
            }
            wake.send_viewport_cmd(ViewportCommand::Close);
            wake.request_repaint();
        });
    }

    /// 右側島狀欄（報告、即時地動資料與事件卡）佔據的右緣寬度。
    fn right_side_margin(&self) -> f32 {
        REPORT_DRAWER_WIDTH + EDGE + 10.0
    }

    /// 地圖上不被右側資訊欄擋住的可視範圍。
    fn map_visible_rect(&self) -> Rect {
        let reserve = self.right_side_margin();
        Rect::from_min_max(
            pos2(self.map_rect.min.x + 12.0, self.map_rect.min.y + 12.0),
            pos2(
                (self.map_rect.max.x - reserve - 8.0).max(self.map_rect.min.x + 120.0),
                (self.map_rect.max.y - 24.0).max(self.map_rect.min.y + 120.0),
            ),
        )
    }

    /// 臺灣本島加澎湖的平面座標範圍（不用含馬祖、東沙的鄉鎮 bounds，避免往北拉偏）。
    fn taiwan_bounds() -> Rect {
        Rect::from_min_max(
            project(119.3, 25.35).to_pos2(),
            project(122.1, 21.85).to_pos2(),
        )
    }

    /// 計算臺灣全圖的平滑對焦目標（不直接改 `self.view`）。
    fn taiwan_target(&self) -> Option<(Vec2, f32)> {
        self.fit_target(Self::taiwan_bounds(), 32.0)
    }

    /// 目前閒置報告的自動對焦 key（含明細是否已載入，讓明細到了只補對焦一次）。
    fn idle_report_focus_key(&self) -> Option<String> {
        let row = self.idle_report_item()?;
        let loaded = self.report_details.contains_key(&row.id);
        Some(format!("{}:{loaded}", row.id))
    }

    /// 讓臺灣本島塞進畫面，清除手動選取的報告、解除手動鎖定並恢復自動對焦。
    fn fit_taiwan(&mut self) {
        self.focus_locked = false;
        self.focus_target = None;
        self.selected_report = None;
        self.report_fit_pending = false;
        self.focusing_event = false;
        self.shake_focusing = false;
        self.focus_event_key.clear();
        self.focused_report = self.idle_report_focus_key();
        if self.map_rect.width() > 0.0 && self.map_rect.height() > 0.0 {
            self.view.fit(
                Self::taiwan_bounds(),
                self.map_rect,
                self.map_visible_rect(),
                20.0,
            );
        }
    }

    /// 依目前事件計算自動對焦範圍（對齊 TREM-Lite `focus.ts` 的點集合，不追著波前圓縮放）。
    ///
    /// 優先順序：震度速報短暫覆蓋鄉鎮點 → EEW 震央與 RTS 觸發測站點 → 閒置報告震央與鄉鎮點 → 臺灣全圖。
    fn auto_focus_plan(&self) -> (Rect, String, FocusMode) {
        if let Some(shake) = self.shake.as_ref().filter(|_| self.shake_overlay_active()) {
            let mut bounds: Option<Rect> = None;
            for town in &self.towns {
                if shake.area.values().any(|codes| codes.contains(&town.code)) {
                    let point = project(town.lon, town.lat).to_pos2();
                    bounds = Some(match bounds {
                        Some(rect) => rect.union(Rect::from_min_max(point, point)),
                        None => Rect::from_min_max(point, point),
                    });
                }
            }
            if let Some(bounds) = bounds {
                return (
                    expand_bounds(bounds, 0.12),
                    format!("shake:{}:{}", shake.id, shake.serial),
                    FocusMode::Shake,
                );
            }
        }

        let mut points: Vec<Vec2> = Vec::new();
        let mut keys: Vec<String> = Vec::new();
        for eew in self.board.active() {
            points.push(project(eew.lon, eew.lat));
            keys.push(format!("eew:{}", eew.id));
        }
        for station in &self.stations {
            if self
                .reading
                .get(&station.id)
                .is_some_and(RtsStationRaw::is_alert)
            {
                points.push(station.plane);
                keys.push(station.id.clone());
            }
        }
        if !points.is_empty() {
            let first = points[0].to_pos2();
            let mut bounds = Rect::from_min_max(first, first);
            for point in &points {
                bounds = bounds.union(Rect::from_min_max(point.to_pos2(), point.to_pos2()));
            }
            keys.sort();
            return (
                expand_bounds(bounds, 0.12),
                format!("ev:{}", keys.join(",")),
                FocusMode::Event,
            );
        }

        if let Some((lat, lon, detail)) = self.report_marker() {
            let point = project(lon, lat).to_pos2();
            let mut rect = Rect::from_min_max(point, point);
            if let Some(detail) = detail {
                for city in detail.list.values() {
                    for town in city.town.values() {
                        if town.int > 0 {
                            let p = project(town.lon, town.lat).to_pos2();
                            rect = rect.union(Rect::from_min_max(p, p));
                        }
                    }
                }
            }
            let key = self.idle_report_focus_key().unwrap_or_default();
            return (expand_bounds(rect, 0.15), key, FocusMode::Report);
        }

        (
            Self::taiwan_bounds(),
            "taiwan".to_string(),
            FocusMode::Taiwan,
        )
    }

    /// 計算把 `bounds` 放進可視範圍後的中心與縮放（不直接改 `self.view`）。
    fn fit_target(&self, bounds: Rect, margin: f32) -> Option<(Vec2, f32)> {
        if self.map_rect.width() <= 0.0 || self.map_rect.height() <= 0.0 {
            return None;
        }
        let visible = self.map_visible_rect();
        let area_w = (visible.width() - margin * 2.0).max(1.0);
        let area_h = (visible.height() - margin * 2.0).max(1.0);
        let size = bounds.size();
        let zoom = (area_w / size.x.max(0.2))
            .min(area_h / size.y.max(0.2))
            .clamp(MIN_ZOOM, FOCUS_MAX_ZOOM);
        let offset = visible.center() - self.map_rect.center();
        let center = bounds.center().to_vec2() - offset / zoom;
        Some((center, zoom))
    }

    /// 只在事件集合或新報告改變時更新目標，再平滑移動過去 —— 平時不跟手搶視角。
    fn update_auto_focus(&mut self, ctx: &egui::Context) {
        if self.initial_hidden_pending {
            self.initial_hidden_pending = false;
            self.window_visible = false;
            ctx.send_viewport_cmd(ViewportCommand::Visible(false));
        }
        if self.focus_locked {
            // 手動檢視報告時鎖住視角，但仍讓這次點選產生的 focus_target 平滑跑完；
            // 使用者一拖地圖或滾輪縮放（handle_map_input 會清 focus_target）就立即交還控制權。
            if self.report_fit_pending {
                if let Some(id) = self.selected_report.as_deref() {
                    if let Some((bounds, true)) = self.report_focus_bounds(id) {
                        self.report_fit_pending = false;
                        self.focus_target = self.fit_target(bounds, 56.0);
                    }
                } else {
                    self.report_fit_pending = false;
                }
            }
            self.focus_event_key.clear();
            self.focusing_event = false;
            self.shake_focusing = false;
            self.step_focus_target(ctx);
            return;
        }
        if !self.config.behavior.focus_map_when_eew {
            self.focus_target = None;
            self.focus_event_key.clear();
            self.focusing_event = false;
            self.shake_focusing = false;
            return;
        }

        let (bounds, key, mode) = self.auto_focus_plan();
        match mode {
            FocusMode::Shake => {
                self.focusing_event = false;
                self.focused_report = None;
                self.shake_focusing = true;
                if key != self.focus_event_key {
                    self.focus_event_key = key;
                    self.focus_target = self.fit_target(bounds, 64.0);
                }
            }
            FocusMode::Event => {
                self.focusing_event = true;
                self.shake_focusing = false;
                self.focused_report = None;
                if key != self.focus_event_key {
                    self.focus_event_key = key;
                    self.focus_target = self.fit_target(bounds, 64.0);
                }
            }
            FocusMode::Report => {
                let came_from_event = self.focusing_event;
                let came_from_shake = std::mem::take(&mut self.shake_focusing);
                self.focusing_event = false;
                self.focus_event_key.clear();
                if came_from_event {
                    // 事件結束先回臺灣全圖，不要馬上跳到某筆報告。
                    self.focused_report = Some(key);
                    self.focus_target = self.taiwan_target();
                } else if came_from_shake || self.focused_report.as_deref() != Some(key.as_str()) {
                    // 震度速報短暫覆蓋結束（或出現新報告）時，直接對焦到目前報告。
                    self.focused_report = Some(key);
                    self.focus_target = self.fit_target(bounds, 64.0);
                }
            }
            FocusMode::Taiwan => {
                let came_from_shake = std::mem::take(&mut self.shake_focusing);
                self.focus_event_key.clear();
                if self.focusing_event || came_from_shake {
                    self.focusing_event = false;
                    self.focus_target = self.taiwan_target();
                }
            }
        }

        self.step_focus_target(ctx);
    }

    /// 把視角往 `focus_target` 平滑推進一幀（不受 `focus_locked` 影響，拖曳／縮放會把 target 清掉）。
    fn step_focus_target(&mut self, ctx: &egui::Context) {
        if let Some((target_center, target_zoom)) = self.focus_target {
            let dt = ctx.input(|input| input.stable_dt).clamp(0.001, 0.1);
            let factor = 1.0 - (-dt * 7.0_f32).exp();
            self.view.center += (target_center - self.view.center) * factor;
            self.view.zoom *= (target_zoom / self.view.zoom).powf(factor);
            let near = (self.view.center - target_center).length() < 0.0008
                && (self.view.zoom / target_zoom - 1.0).abs() < 0.002;
            if near {
                self.view.center = target_center;
                self.view.zoom = target_zoom;
                self.focus_target = None;
            } else {
                ctx.request_repaint();
            }
        }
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
                FeedMessage::Reports(list) => self.merge_reports(list),
                FeedMessage::ReportDetail(detail) => self.cache_report_detail(*detail),
                FeedMessage::Failed { what, reason } => {
                    self.set_notice(format!("{what}載入失敗：{reason}"));
                }
                FeedMessage::Event(event) => {
                    self.last_event_ms = clock::now_millis();
                    self.on_event(event);
                }
                FeedMessage::Shake(report) => {
                    self.last_event_ms = clock::now_millis();
                    self.apply_shake(report);
                }
                FeedMessage::FileReplayStarted { start_ms } => {
                    self.enter_file_replay(start_ms);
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
                UpdateEvent::Available { versions } => {
                    if let Some(selected) = versions.first().cloned() {
                        self.update_state = UpdateState::Available { versions, selected };
                    }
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

    /// 用伺服器清單更新報告列表，但保留比清單最新一筆還新的暫存列。
    ///
    /// `eq.report.v1` 即時推送的報告可能還沒入庫，接著抓回來的清單不含它；
    /// 直接覆蓋會讓剛出現的新報告消失，所以把較新的既有列合併保留。
    fn merge_reports(&mut self, list: Vec<ReportListItem>) {
        self.report_highlights.apply_list(
            &list,
            clock::now_millis(),
            self.config.behavior.animations && self.replay.is_none(),
        );
        self.reports = merge_report_rows(list, &self.reports);
    }

    /// 顯示錯誤通知橫幅並記錄起始時間（10 秒後自動淡出，也可手動關閉）。
    fn set_notice(&mut self, text: String) {
        self.notice_since_ms = clock::now_millis();
        self.notice = Some(text);
    }

    /// 目前的時間（毫秒）—— 重播時是重播時鐘，否則就是本機時鐘。
    fn now_ms(&self) -> u64 {
        match &self.replay {
            Some(replay) => replay.clock.now(clock::now_millis()),
            None => clock::now_millis(),
        }
    }

    /// 套用一則震度速報：同一場看報數（嚴格更新才覆蓋），不同場看 id。
    fn apply_shake(&mut self, report: ShakeReport) {
        if report.id == 0 || shake_expired(self.now_ms(), report.id) {
            return;
        }
        let prev = self
            .shake
            .as_ref()
            .map(|current| (current.id, current.serial));
        let newer = prev.is_none_or(|(id, serial)| {
            report.id > id || (report.id == id && report.serial > serial)
        });
        if !newer {
            return;
        }
        let first_of_id = prev.is_none_or(|(id, _)| report.id != id);
        self.shake = Some(report);
        // 每次新報數都重新起算 7.5 秒的地圖覆蓋（TREM-Lite 每次收到速報都重設計時器）。
        self.shake_shown_ms = clock::now_millis();
        self.shake_pulse_ms = clock::now_millis();
        self.revision += 1;
        // TREM-Lite IntensityRelease 與 IntensityUpdate 都播 INTENSITY。
        self.play_clip(Clip::Intensity);
        self.focus_event_key.clear();
        if first_of_id && self.replay.is_none() && self.config.behavior.focus_window_when_shake {
            self.bring_window_forward(true);
        }
    }

    /// 震度速報的地圖覆蓋是否仍在有效期內（收到後 7.5 秒）；之後卡片保留，
    /// 但地圖回到閒置模式（例如顯示地震報告），不要一直擋著。
    fn shake_overlay_active(&self) -> bool {
        self.shake.is_some() && shake_overlay_live(clock::now_millis(), self.shake_shown_ms)
    }

    /// 清掉超過保留時間（600 秒）的震度速報（TREM-Lite `EXPIRY_TIME`）。
    fn expire_shake(&mut self, now: u64) {
        if self
            .shake
            .as_ref()
            .is_some_and(|shake| shake_expired(now, shake.id))
        {
            self.shake = None;
            self.shake_focusing = false;
            self.focus_event_key.clear();
            self.revision += 1;
        }
    }

    /// 清掉即時／重播的暫態 —— 進出重播時什麼都不該跨過邊界。
    fn reset_live_state(&mut self) {
        self.board = EewBoard::default();
        self.reading.clear();
        self.rts_info = RtsSummary::default();
        self.rts_eq.clear();
        self.rts_audio = RtsAudio::default();
        self.clf_probs = None;
        self.shake = None;
        self.shake_shown_ms = 0;
        self.shake_focusing = false;
        self.shake_overlay_on_map = false;
        self.map_eew_index = None;
        self.connection = Connection::Connecting;
        self.last_rts_alert_ms = 0;
        self.rts_was_alert = false;
        self.rts_unstable_ms = 0;
        self.header_fill = ColorTransition::new(theme::SURFACE);
        self.eew_pulse_ms = 0;
        self.shake_pulse_ms = 0;
        self.report_highlights.clear_active();
        self.focus_event_key.clear();
        self.focus_target = None;
        self.revision += 1;
    }

    /// 進入重播：記住重播時鐘並清掉即時資料。
    fn enter_replay(&mut self, report_id: String, start_ms: u64) {
        self.replay = Some(ReplayUi {
            report_id: Some(report_id),
            clock: ReplayClock::new(start_ms, clock::now_millis()),
        });
        self.reset_live_state();
        self.connection = Connection::Replaying;
    }

    /// 進入檔案重播（啟動時在 `replay/` 找到影格）。
    fn enter_file_replay(&mut self, start_ms: u64) {
        self.replay = Some(ReplayUi {
            report_id: None,
            clock: ReplayClock::new(start_ms, clock::now_millis()),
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
        if self.screenshot.is_some()
            || self.update_state.staged().is_none()
            || !self.config.update.auto_restart
        {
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
                lon: record.lon,
                lat: record.lat,
                box_id: boxes::box_of(record.lon, record.lat),
                code: record.code,
                working: record.work == 1,
                place: self.names.get(&record.code).cloned(),
            })
            .collect();
        // 我的測站決定鄉鎮代碼（所在地預估與 CLF 都用它），不再另外設「所在地」。
        let my_code = self.configured_station().map(|station| station.code);
        if let Some(code) = my_code {
            let area = code.to_string();
            if self.config.location.area != area {
                self.config.location.area = area;
                if let Err(error) = self.config.save() {
                    log::warn!("設定檔儲存失敗：{error}");
                }
            }
        }
        self.clf_probs = None;
        self.refresh_clf();
    }

    /// 依音效總開關與個別音效開關播放音效。
    fn play_clip(&self, clip: Clip) {
        if self.config.audio.enabled && clip.allowed(&self.config.audio) {
            self.audio.play(clip);
        }
    }

    /// 把主視窗叫回前景（TREM-Lite `surfaceAlert` 沒有 PiP 接手時的路徑）。
    fn bring_window_forward(&mut self, critical: bool) {
        self.window_visible = true;
        self.pip_dismissed_for = None;
        self.ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        self.ctx
            .send_viewport_cmd(ViewportCommand::Minimized(false));
        self.ctx.send_viewport_cmd(ViewportCommand::Focus);
        self.ctx
            .send_viewport_cmd(ViewportCommand::RequestUserAttention(if critical {
                UserAttentionType::Critical
            } else {
                UserAttentionType::Informational
            }));
    }

    /// 需要某筆報告明細時到背景抓（已快取或剛請求過就不重抓）。
    fn request_report_detail(&mut self, id: &str) {
        if self.report_details.contains_key(id) {
            return;
        }
        let now = clock::now_millis();
        if self.requested_reports.len() > 256 {
            self.requested_reports
                .retain(|_, at| now.saturating_sub(*at) < 20_000);
        }
        if self
            .requested_reports
            .get(id)
            .is_some_and(|at| now.saturating_sub(*at) < 20_000)
        {
            return;
        }
        self.requested_reports.insert(id.to_string(), now);
        self.feed.fetch_report(id.to_string());
    }

    /// 寫入報告明細快取並限制筆數：每份明細有數百個鄉鎮 BTreeMap，
    /// 長時間運轉不能無限累積；超過上限時淘汰發震時間最舊且非當前選取的一筆。
    fn cache_report_detail(&mut self, report: Report) {
        self.report_details.insert(report.id.clone(), report);
        while self.report_details.len() > REPORT_DETAIL_CAP {
            let oldest = self
                .report_details
                .iter()
                .filter(|(id, _)| self.selected_report.as_deref() != Some(id.as_str()))
                .min_by_key(|(_, detail)| detail.time)
                .map(|(id, _)| id.clone());
            match oldest {
                Some(id) => {
                    self.report_details.remove(&id);
                }
                None => break,
            }
        }
    }

    /// 點報告卡片：把這筆報告的震央與鄉鎮震度點放到地圖上，並平滑移動視角過去檢視。
    fn show_report_on_map(&mut self, id: &str) {
        self.selected_report = Some(id.to_string());
        self.request_report_detail(id);
        let Some((bounds, includes_detail)) = self.report_focus_bounds(id) else {
            return;
        };
        self.focus_locked = true;
        self.focus_event_key.clear();
        self.focus_target = self.fit_target(bounds, 56.0);
        self.report_fit_pending = !includes_detail;
    }

    /// 報告檢視用的範圍與「是否已包含明細鄉鎮點」旗標；回傳 None 表示列表裡找不到該報告。
    fn report_focus_bounds(&self, id: &str) -> Option<(Rect, bool)> {
        let row = self.reports.iter().find(|item| item.id == id)?;
        let point = project(row.lon, row.lat).to_pos2();
        let mut rect = Rect::from_min_max(point, point);
        let mut includes_detail = false;
        if let Some(detail) = self.report_details.get(id) {
            includes_detail = true;
            for city in detail.list.values() {
                for town in city.town.values() {
                    if town.int > 0 {
                        let p = project(town.lon, town.lat).to_pos2();
                        rect = rect.union(Rect::from_min_max(p, p));
                    }
                }
            }
        }
        Some((expand_bounds(rect, 0.2), includes_detail))
    }

    /// 目前佔據地圖的報告清單列（TREM-Lite `showReportPoint` 的顯示條件）。
    fn idle_report_item(&self) -> Option<&ReportListItem> {
        if self.replay.is_some() || !self.board.active().is_empty() || self.shake_overlay_active() {
            return None;
        }
        if self.now_ms().saturating_sub(self.last_rts_alert_ms) < RTS_REPORT_HOLD_MS {
            return None;
        }
        if let Some(id) = self.selected_report.as_deref() {
            if let Some(row) = self.reports.iter().find(|item| item.id == id) {
                return Some(row);
            }
        }
        if self.config.behavior.idle_map == IdleMap::Report {
            self.reports.first()
        } else {
            None
        }
    }

    /// 目前報告在畫面上的震央與明細（`paint_report` 與自動對焦共用）。
    fn report_marker(&self) -> Option<(f64, f64, Option<&Report>)> {
        self.idle_report_item()
            .map(|row| (row.lat, row.lon, self.report_details.get(&row.id)))
    }

    fn on_event(&mut self, event: Event) {
        match event {
            Event::Rts(frame) => {
                let alert = frame.stations.values().any(RtsStationRaw::is_alert);
                let signals = self.rts_audio.apply(&frame.stations, alert);
                for signal in &signals {
                    self.play_clip(signal.clip());
                }
                // 地震檢知跳出主視窗：只在音效門檻事件發生時觸發，避免每幀搶視窗。
                if !signals.is_empty()
                    && self.replay.is_none()
                    && self.config.behavior.focus_window_when_detect
                {
                    let critical = signals.iter().any(|signal| {
                        matches!(
                            signal,
                            crate::rts_audio::RtsSignal::Pga2
                                | crate::rts_audio::RtsSignal::Shindo2
                        )
                    });
                    self.bring_window_forward(critical);
                }
                let rts_now_ms = self.now_ms();
                if let Some(unstable_ms) = update_rts_unstable(
                    self.last_rts_alert_ms,
                    self.rts_was_alert,
                    alert,
                    rts_now_ms,
                ) {
                    self.rts_unstable_ms = unstable_ms;
                }
                if alert {
                    self.last_rts_alert_ms = rts_now_ms;
                    if !self.rts_was_alert {
                        self.focus_event_key.clear();
                    }
                } else if self.rts_was_alert {
                    self.focus_event_key.clear();
                }
                self.rts_was_alert = alert;
                self.rts_info = RtsSummary {
                    level: shake_level(self.stations.iter().filter_map(|station| {
                        let raw = frame.stations.get(&station.id)?;
                        Some((station.lon, station.lat, raw.i))
                    })),
                    trigger: frame.stations.values().filter(|raw| raw.is_alert()).count() as u32,
                };
                self.reading = frame.stations;
                self.rts_eq = frame.eq;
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
                let reason = message.reason;
                match serde_json::from_value::<Report>(message.data) {
                    Ok(report) => {
                        let is_new = !self.reports.iter().any(|item| item.id == report.id);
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
                        self.report_highlights.apply_stream(
                            &report.id,
                            report.time,
                            reason,
                            clock::now_millis(),
                            self.config.behavior.animations && self.replay.is_none(),
                        );
                        self.cache_report_detail(report);
                        if is_new {
                            self.play_clip(Clip::Report);
                            self.focused_report = None;
                            if self.replay.is_none()
                                && self.config.behavior.focus_window_when_report
                            {
                                self.bring_window_forward(false);
                            }
                        }
                    }
                    Err(error) => log::warn!("地震報告解析失敗：{error}"),
                }
            }
            Event::Info(_) | Event::Ping(_) => {}
            Event::Unknown(_) => {}
            Event::Unsubscribed { reason, .. } => {
                self.set_notice(format!("即時資料訂閱被拒：{reason}"));
            }
            Event::Close(reason) => self.set_notice(format!("伺服器關閉連線：{reason}")),
            Event::Bad { event, error } => {
                self.set_notice(format!("事件 {event} 解析失敗：{error}"));
            }
        }
    }

    /// 處理預警生命週期的訊號 —— 音效、桌面通知與視窗行為對齊 TREM-Lite。
    fn handle_signals(&mut self, signals: Vec<Signal>) {
        if signals.is_empty() {
            return;
        }
        // 重播時照樣播預警音效，但不要閃視窗、跳通知或把視窗叫到前景。
        let replaying = self.replay.is_some();
        for signal in signals {
            match signal {
                Signal::Release { id, status } => {
                    self.eew_pulse_ms = clock::now_millis();
                    if self.config.behavior.flash_window_when_eew && !replaying {
                        self.ctx
                            .send_viewport_cmd(ViewportCommand::RequestUserAttention(
                                UserAttentionType::Critical,
                            ));
                    }
                    // TREM-Lite EewRelease：警報播 ALERT（EEW2），其餘播 CWA（EEW）。
                    if status == Status::Alert {
                        self.play_clip(Clip::Alert);
                    } else {
                        self.play_clip(Clip::Cwa);
                    }
                    if self.config.behavior.focus_window_when_eew && !replaying {
                        self.bring_window_forward(true);
                    }
                    // 新預警立即重新計算對焦範圍（尊重手動鎖定）。
                    self.focus_event_key.clear();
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
                Signal::Update {
                    status, escalated, ..
                } => {
                    if status != Status::Cancel {
                        self.eew_pulse_ms = clock::now_millis();
                    }
                    if self.config.behavior.flash_window_when_eew && !replaying {
                        self.ctx
                            .send_viewport_cmd(ViewportCommand::RequestUserAttention(
                                UserAttentionType::Informational,
                            ));
                    }
                    if status == Status::Cancel {
                        self.play_clip(Clip::Cancel);
                    } else if escalated {
                        self.play_clip(Clip::Alert);
                    } else {
                        self.play_clip(Clip::Update);
                    }
                    if escalated {
                        if self.config.behavior.focus_window_when_eew && !replaying {
                            self.bring_window_forward(true);
                        }
                        self.focus_event_key.clear();
                    }
                }
                Signal::End => {
                    self.focus_event_key.clear();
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

    /// 把鄉鎮的填色與邊框色寫進預建緩衝 —— 有 EEW 時依預估震度上色，CWA 公布的區域加白框；
    /// 無 EEW 時維持灰底，若震度速報地圖覆蓋仍在 7.5 秒內則疊上速報震度色。
    /// 回傳 `true` 表示這幀使用自訂鄉鎮邊框色（EEW 白框）。
    fn update_map_town_style(&mut self) -> bool {
        let now = self.now_ms();
        if let Some(eew) = self.board.current(now) {
            self.map_town_colors.fill(theme::SURFACE_VARIANT);
            self.map_town_strokes.fill(theme::TOWN_OUTLINE);
            for (index, district) in self.map.towns.districts.iter().enumerate() {
                let Some(code) = district.code else {
                    continue;
                };
                let level = eew.level_of(code);
                if level > 0 {
                    self.map_town_colors[index] = theme::INTENSITY[level as usize];
                }
                if eew.area.contains_key(&code) {
                    self.map_town_strokes[index] = theme::TEXT;
                }
            }
            return true;
        }

        self.map_town_colors.fill(theme::SURFACE_VARIANT);
        let show_shake = self.shake_overlay_active();
        if let Some(shake) = self.shake.as_ref().filter(|_| show_shake) {
            let table = shake_area_lookup_table(&shake.area);
            for (index, district) in self.map.towns.districts.iter().enumerate() {
                let Some(code) = district.code else {
                    continue;
                };
                let level = table.get(code as usize).copied().unwrap_or(0);
                if level > 0 {
                    self.map_town_colors[index] = theme::INTENSITY[level.min(9) as usize];
                }
            }
        }
        false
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
        self.update_auto_focus(ui.ctx());

        // S 波的漸層填在底圖之下 —— 陸地會被鄉鎮的預估震度蓋住，海面上才看得到。
        self.paint_wave_fills(&painter, rect);

        let has_town_strokes = self.update_map_town_style();
        let eew_active = !self.board.active().is_empty();
        let style = MapStyle {
            county_colors: &self.map_county_colors,
            town_colors: &self.map_town_colors,
            town_strokes: if has_town_strokes {
                Some(&self.map_town_strokes)
            } else {
                None
            },
            hide_counties: eew_active,
            force_towns: eew_active,
            hillshade_strength: hillshade_strength(self.config.behavior.map_hillshade),
        };
        self.map
            .paint(&painter, self.view, rect, self.revision, &style);

        self.paint_boxes(&painter, rect);
        self.paint_waves(&painter, rect);
        self.paint_stations(&painter, rect);
        self.paint_report(&painter, rect);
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
    ///   測站推估的地震，不是官方預警，所以用比官方波前細的黃色實線，
    ///   並以 1 秒為間隔閃爍（亮 1 秒、暗 1 秒）避免民眾誤會。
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

    /// `rts.eq` 的 S 波前圓與震央小點 —— 測站推估的地震，用細黃實線，避免與官方波前混淆。
    fn paint_eq_waves(&self, painter: &egui::Painter, rect: Rect) {
        let now = self.now_ms();
        for eq in &self.rts_eq {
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
            let center = self.view.to_screen(project(eq[1], eq[0]), rect);
            if rect.expand(8.0).contains(center) {
                painter.circle_filled(
                    center,
                    3.5,
                    Color32::from_rgba_unmultiplied(
                        theme::EEW_WARN.r(),
                        theme::EEW_WARN.g(),
                        theme::EEW_WARN.b(),
                        140,
                    ),
                );
            }
            let wave = self
                .travel
                .ps_wave_dist(eq[2], (eq[3] * 1_000.0) as u64, now);
            wavefront::paint_estimated_ring(
                painter,
                eq[0],
                eq[1],
                &wave,
                self.view,
                rect,
                theme::EEW_WARN,
                0.78,
                1.25,
            );
        }
    }

    /// 拖曳平移、滾輪縮放；手動操作會鎖定自動對焦直到按小房子或雙擊。
    fn handle_map_input(&mut self, ui: &mut Ui, response: &Response, rect: Rect) {
        if response.dragged() && response.drag_delta() != Vec2::ZERO {
            self.view.pan(response.drag_delta());
            self.focus_locked = true;
            self.focus_target = None;
            self.report_fit_pending = false;
        }

        let (scroll, zoom) = ui
            .ctx()
            .input(|input| (input.smooth_scroll_delta(), input.zoom_delta()));
        if let Some(anchor) = response.hover_pos() {
            if zoom != 1.0 {
                self.view.zoom_at(zoom, anchor, rect);
                self.focus_locked = true;
                self.focus_target = None;
                self.report_fit_pending = false;
            } else if scroll.y != 0.0 {
                self.view.zoom_at((scroll.y * 0.004).exp2(), anchor, rect);
                self.focus_locked = true;
                self.focus_target = None;
                self.report_fit_pending = false;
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
        // 閒置「顯示地震報告」模式下只畫觸發中測站（TREM-Lite dotCount = 0）。
        let report_on_map = self.report_marker().is_some();
        for station in &self.stations {
            let center = self.view.to_screen(station.plane, rect);
            if !cull.contains(center) {
                continue;
            }

            let raw = self.reading.get(&station.id);
            let alerting = raw.is_some_and(|reading| reading.is_alert());
            // EEW 或報告佔據地圖時只留觸發中的測站。
            if (eew_active || report_on_map) && !alerting {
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

            // 上面已查過一次 `reading`，直接重用 `raw`，避免每幀對上千測站多做一次字串 HashMap 查找。
            let fill = match raw.map(|reading| level_from_float(reading.i)) {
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

    /// 報告的震央叉叉與鄉鎮震度點（閒置報告模式或手動定位時畫）。
    fn paint_report(&self, painter: &egui::Painter, rect: Rect) {
        let Some((lat, lon, detail)) = self.report_marker() else {
            return;
        };
        if let Some(report) = detail {
            // 圓角正方形震度標記；小震度先畫、大震度後畫疊在上面（對齊 TREM-Lite symbol-sort-key）。
            let side = (16.0 + self.view.zoom * 0.012).clamp(24.0, 32.0);
            let radius = CornerRadius::same(5);
            let font_size = (side * 0.6).clamp(14.5, 18.0);
            let mut marks: Vec<(u8, Pos2)> = Vec::new();
            for city in report.list.values() {
                for town in city.town.values() {
                    if town.int == 0 {
                        continue;
                    }
                    let center = self.view.to_screen(project(town.lon, town.lat), rect);
                    if !rect.contains(center) {
                        continue;
                    }
                    marks.push((town.int.min(9), center));
                }
            }
            marks.sort_by_key(|(level, _)| *level);
            for (level, center) in marks {
                let badge = Rect::from_center_size(center, Vec2::splat(side));
                painter.rect_filled(badge, radius, theme::INTENSITY[level as usize]);
                painter.rect_stroke(
                    badge,
                    radius,
                    Stroke::new(1.8, theme::TEXT),
                    egui::StrokeKind::Inside,
                );
                painter.text(
                    center,
                    Align2::CENTER_CENTER,
                    theme::intensity_label(level),
                    theme::bold(font_size),
                    theme::intensity_text_color(level),
                );
            }
        }
        wavefront::paint_cross_at(
            painter,
            lat,
            lon,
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
        // 先用借用字串當鍵，最後輸出前才配置 `String`，避免每幀複製上百個縣市鄉鎮名。
        let mut best: HashMap<(&str, &str), u8> = HashMap::new();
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
            let entry = best.entry((county.as_str(), town.as_str())).or_insert(0);
            if level > *entry {
                *entry = level;
            }
        }
        let mut list: Vec<Observed> = best
            .into_iter()
            .map(|((county, town), level)| Observed {
                county: county.to_string(),
                town: town.to_string(),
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
    ///
    /// 沒有生效中的預警時不畫整張卡片，只留一行狀態文字，讓右欄頂端保持安靜。
    fn eew_card(&mut self, ui: &mut Ui, obs_list_h: f32) {
        let width = ui.available_width();
        let now = self.now_ms();
        let wall_now = clock::now_millis();
        let anim_on = UI_ANIMATIONS.load(Ordering::Relaxed);
        let target_fill = match self.board.current(now) {
            Some(eew) => match eew.status {
                Status::Warn => theme::EEW_WARN,
                Status::Alert => theme::EEW_ALERT,
                Status::Cancel => theme::EEW_CANCEL,
            },
            None => theme::SURFACE,
        };
        if self.header_fill.update(target_fill, wall_now, anim_on) {
            ui.ctx().request_repaint();
        }
        if self.board.current(now).is_none() {
            let (rect, _) =
                ui.allocate_exact_size(Vec2::new(width, eew_header_height(false)), Sense::hover());
            ui.painter().text(
                pos2(rect.min.x + 16.0, rect.center().y),
                Align2::LEFT_CENTER,
                "目前無發布地震預警",
                theme::bold(13.0),
                theme::MUTED,
            );
            return;
        }
        egui::Frame::new()
            .fill(theme::SURFACE)
            .corner_radius(theme::RADIUS_BOX)
            .inner_margin(egui::Margin::ZERO)
            .show(ui, |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = 0.0;
                self.eew_header(ui);
                if obs_list_h > 0.0 {
                    let observed = self.observed_intensity();
                    if !observed.is_empty() {
                        self.observed_section(ui, &observed, obs_list_h);
                    }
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
        let height = eew_header_height(current.is_some());
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
        let painter = ui.painter().with_clip_rect(rect);

        let header_fill = self
            .header_fill
            .value(clock::now_millis(), UI_ANIMATIONS.load(Ordering::Relaxed));
        let foreground = match current {
            Some(eew) => match eew.status {
                Status::Warn => theme::BLACK,
                Status::Alert | Status::Cancel => theme::TEXT,
            },
            None => theme::TEXT,
        };
        painter.rect_filled(rect, theme::RADIUS_BOX, header_fill);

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
        let base_fill = theme::INTENSITY[level.unwrap_or(0) as usize];
        let anim_on = UI_ANIMATIONS.load(Ordering::Relaxed);
        let (lift, ring_alpha, expand) = if anim_on && self.eew_pulse_ms != 0 {
            let elapsed = clock::now_millis().saturating_sub(self.eew_pulse_ms);
            if elapsed < INTENSITY_PULSE_MS {
                painter.ctx().request_repaint();
                intensity_pulse(elapsed)
            } else {
                (0.0, 0.0, 0.0)
            }
        } else {
            (0.0, 0.0, 0.0)
        };
        let fill = theme::mix(base_fill, theme::TEXT, lift);
        painter.rect_filled(box_rect, theme::RADIUS_INTENSITY_BOX, fill);
        if ring_alpha > 0.001 {
            painter.rect_stroke(
                box_rect.expand(expand),
                CornerRadius::same((12.0 + expand).round() as u8),
                Stroke::new(2.0, theme::fade(theme::TEXT, ring_alpha)),
                egui::StrokeKind::Outside,
            );
        }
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
    ///
    /// `list_h` 是由上方事件卡總預算扣除前後卡片後算出的精確列表高度上限（最多 5 整列），
    /// 列表本身在內部捲動，超出的鄉鎮往下翻，不會把報告區往下推。
    fn observed_section(&self, ui: &mut Ui, observed: &[Observed], list_h: f32) {
        let max_height = list_h.min(observed_list_height_cap(observed.len()));
        if max_height < 24.0 {
            return;
        }
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(8, 4))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(
                    RichText::new("最大觀測震度")
                        .font(theme::bold(14.0))
                        .color(theme::TEXT),
                );
                ui.add_space(4.0);
                egui::Frame::new()
                    .fill(theme::SURFACE_VARIANT)
                    .corner_radius(theme::RADIUS_INNER)
                    .inner_margin(egui::Margin {
                        left: 8,
                        right: 8,
                        top: 6,
                        bottom: 4,
                    })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        egui::ScrollArea::vertical()
                            .id_salt("observed-intensity")
                            .max_height(max_height)
                            .min_scrolled_height(0.0)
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

    /// 右側資訊欄：狀態與事件卡 → 地震報告（預覽 3 筆／展開清單）→ 即時地動資料。
    ///
    /// 整欄是一塊不透明的實心圓角底板，卡片以內距縮排在底板上；不用半透明玻璃、
    /// 細亮描邊或陰影，靠深淺層次區分（底板 `PANEL`、卡片 `CARD`、事件卡 `SURFACE`）。
    fn right_islands(&mut self, ctx: &egui::Context) {
        let screen = ctx.content_rect();
        let col_w = REPORT_DRAWER_WIDTH;
        let col_right = screen.max.x - EDGE;
        let col_left = (col_right - col_w).max(screen.min.x + 4.0);
        let col_bottom = (screen.max.y - EDGE).max(EDGE + 160.0);
        let desired = Rect::from_min_max(pos2(col_left, EDGE), pos2(col_right, col_bottom));

        let now = self.now_ms();
        let replay_start = self.replay.as_ref().map(|replay| replay.clock.start_ms());
        let replay_id = self
            .replay
            .as_ref()
            .and_then(|replay| replay.report_id.clone());

        let mut toggle = false;
        let mut action: Option<(String, ReportRowAction)> = None;
        let wall_now_ms = clock::now_millis();
        let report_anim_on = self.config.behavior.animations && self.replay.is_none();

        egui::Area::new(egui::Id::unique("right-islands"))
            .order(egui::Order::Foreground)
            .fixed_pos(desired.min)
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(desired.size(), Sense::hover());
                ui.painter()
                    .rect_filled(rect, theme::RADIUS_PANEL, theme::PANEL);
                let inner = rect.shrink(SIDE_PAD);
                let inner_w = inner.width();
                let mut col = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(inner)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                col.spacing_mut().item_spacing = Vec2::new(0.0, COLUMN_GAP);

                // 依前 3 張預覽卡的實際高度（含選取 footer）預留報告區最低高度：
                // 讓「最大觀測震度」在需要時縮自己的捲動列表，而不是把第 3 張報告卡擠掉。
                // 此處只算出純數值（不持有 `self.reports` 借用），下方才能以 `&mut self` 畫事件卡。
                let expanded = self.reports_expanded;
                let mut preview_sum = 0.0f32;
                let mut preview_n = 0usize;
                if !expanded {
                    for (index, item) in self
                        .reports
                        .iter()
                        .filter(|item| match replay_start {
                            Some(start) => {
                                item.time < start || replay_id.as_deref() == Some(item.id.as_str())
                            }
                            None => true,
                        })
                        .take(3)
                        .enumerate()
                    {
                        let selected = self.selected_report.as_deref() == Some(item.id.as_str());
                        preview_sum +=
                            report_card_height(index == 0 && self.shake.is_none(), selected);
                        preview_n += 1;
                    }
                }
                let min_body_h = if expanded {
                    176.0
                } else if preview_n == 0 {
                    56.0
                } else {
                    (preview_sum + (preview_n - 1) as f32 * PREVIEW_GAP).min(320.0)
                };
                // 收合預覽時，報告區高度就是預覽內容實際高度，讓測站島緊接在報告卡下方，
                // 不要把測站島釘在視窗底部、在兩者之間留下一大片空白；展開時才讓清單撐滿並把測站島推到底部。
                let preview_h = if expanded {
                    None
                } else if preview_n == 0 {
                    Some(52.0)
                } else {
                    Some(min_body_h)
                };
                let top_max_h = right_column_slots(
                    inner.min.y,
                    inner.max.y,
                    STATION_CARD_H,
                    0.0,
                    min_body_h,
                    preview_h,
                )
                .0;
                let top_clip = Rect::from_min_max(
                    inner.min,
                    pos2(inner.max.x, (inner.min.y + top_max_h).min(inner.max.y)),
                );
                let top_resp = col.allocate_ui_with_layout(
                    Vec2::new(inner_w, top_max_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_clip_rect(top_clip);
                        ui.spacing_mut().item_spacing = Vec2::new(0.0, COLUMN_GAP);
                        self.right_event_cards(ui);
                    },
                );
                let top_used = top_resp.response.rect.height();

                // 用明確坐標計算標題列、報告內容與測站島的範圍，彼此永遠不重疊。
                let (_, bar_top, station_top, body_top, body_bottom) = right_column_slots(
                    inner.min.y,
                    inner.max.y,
                    STATION_CARD_H,
                    top_used,
                    min_body_h,
                    preview_h,
                );
                let bar = Rect::from_min_max(
                    pos2(inner.min.x, bar_top),
                    pos2(inner.max.x, bar_top + REPORT_BAR_H),
                );

                // 2) 地震報告標題列：無底色的區段標題，懸停時才浮現淡底；右側是上下箭頭。
                let bar_resp = col.allocate_rect(bar, Sense::click());
                let bar_hover = anim_bool(
                    col.ctx(),
                    bar_resp.id.with("hover"),
                    bar_resp.hovered(),
                    theme::ANIM_HOVER,
                );
                if bar_hover > 0.01 {
                    col.painter().rect_filled(
                        bar,
                        theme::RADIUS_ITEM,
                        theme::fade(theme::TEXT, 0.06 * bar_hover),
                    );
                }
                col.painter().text(
                    pos2(bar.min.x + 10.0, bar.center().y),
                    Align2::LEFT_CENTER,
                    "地震報告",
                    theme::bold(13.0),
                    theme::mix(theme::MUTED, theme::TEXT, bar_hover),
                );
                let chevron_center = pos2(bar.max.x - 12.0, bar.center().y);
                let chev_tip = if expanded {
                    "收合地震報告"
                } else {
                    "展開地震報告"
                };
                // 收合時箭頭向下（π/2，提示往下展開）、展開時向上（-π/2，提示往上收合），切換時平滑旋轉。
                let chevron = anim_bool(
                    col.ctx(),
                    bar_resp.id.with("chevron"),
                    expanded,
                    theme::ANIM_TOGGLE,
                );
                let arrow_color = theme::mix(theme::MUTED, theme::TEXT, bar_hover);
                paint_chevron_angle(
                    col.painter(),
                    chevron_center,
                    12.0,
                    std::f32::consts::FRAC_PI_2 * (1.0 - 2.0 * chevron),
                    arrow_color,
                );
                if bar_resp.clicked() {
                    toggle = true;
                }
                let _ = bar_resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(chev_tip);

                // 3) 報告內容區：展開時拿滿標題列到測站島之間的所有空間；收合時剛好包住預覽卡。
                let body_rect =
                    Rect::from_min_max(pos2(inner.min.x, body_top), pos2(inner.max.x, body_bottom));
                let station_rect = Rect::from_min_max(
                    pos2(inner.min.x, station_top),
                    pos2(inner.max.x, station_top + STATION_CARD_H),
                );

                // 借用報告列資料，不再每幀複製 60 筆 `ReportListItem`（含各兩個 `String`）。
                let items: Vec<&ReportListItem> = self
                    .reports
                    .iter()
                    .filter(|item| match replay_start {
                        Some(start) => {
                            item.time < start || replay_id.as_deref() == Some(item.id.as_str())
                        }
                        None => true,
                    })
                    .take(60)
                    .collect();
                let card_fx: Vec<ReportCardFx> = items
                    .iter()
                    .map(|item| ReportCardFx {
                        highlight: self.report_highlights.strength(
                            &item.id,
                            wall_now_ms,
                            report_anim_on,
                        ),
                        appear: self.report_highlights.insert_progress(
                            &item.id,
                            wall_now_ms,
                            report_anim_on,
                        ),
                    })
                    .collect();

                {
                    let mut body_ui = col.new_child(
                        egui::UiBuilder::new()
                            .max_rect(body_rect)
                            .layout(egui::Layout::top_down(egui::Align::Min)),
                    );
                    body_ui.set_clip_rect(body_rect);
                    body_ui.spacing_mut().item_spacing = Vec2::new(0.0, PREVIEW_GAP);

                    if items.is_empty() {
                        let empty_h = 52.0f32.min(body_rect.height());
                        let empty = Rect::from_min_size(body_rect.min, Vec2::new(inner_w, empty_h));
                        body_ui
                            .painter()
                            .rect_filled(empty, CornerRadius::same(10), theme::CARD);
                        if body_rect.height() >= 20.0 {
                            body_ui.painter().text(
                                empty.center(),
                                Align2::CENTER_CENTER,
                                "載入地震報告中…",
                                theme::body(13.0),
                                theme::MUTED,
                            );
                        }
                    } else if expanded {
                        let mut style = egui::style::ScrollStyle::floating();
                        style.bar_width = 6.0;
                        style.floating_width = 4.0;
                        style.floating_allocated_width = 0.0;
                        style.dormant_handle_opacity = 0.25;
                        style.active_handle_opacity = 0.65;
                        style.interact_handle_opacity = 0.9;
                        body_ui.spacing_mut().scroll = style;
                        ScrollArea::vertical()
                            .id_salt("reports-island-scroll")
                            .max_height(body_rect.height())
                            .min_scrolled_height(0.0)
                            .auto_shrink([false, true])
                            .animated(true)
                            .wheel_scroll_multiplier(Vec2::new(1.0, 2.4))
                            .scroll_bar_visibility(
                                egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded,
                            )
                            .show(&mut body_ui, |ui| {
                                ui.set_width(inner_w);
                                for (index, &item) in items.iter().enumerate() {
                                    let replaying = replay_id.as_deref() == Some(item.id.as_str());
                                    let selected =
                                        self.selected_report.as_deref() == Some(item.id.as_str());
                                    let featured = index == 0 && self.shake.is_none();
                                    let fx = card_fx.get(index).copied().unwrap_or_default();
                                    if let Some(kind) = report_drawer_item(
                                        ui, item, featured, selected, replaying, now, fx,
                                    ) {
                                        action = Some((item.id.clone(), kind));
                                    }
                                }
                            });
                    } else {
                        // 預覽：只畫在槽位裡放得下的卡片（最多 3 筆，第一筆稍大），絕不畫半張卡。
                        body_ui.spacing_mut().item_spacing = Vec2::new(0.0, PREVIEW_GAP);
                        let mut used_h = 0.0f32;
                        for (index, &item) in items.iter().take(3).enumerate() {
                            let replaying = replay_id.as_deref() == Some(item.id.as_str());
                            let selected =
                                self.selected_report.as_deref() == Some(item.id.as_str());
                            let featured = index == 0 && self.shake.is_none();
                            let card_h = report_card_height(featured, selected);
                            let next_h = if index == 0 {
                                card_h
                            } else {
                                used_h + PREVIEW_GAP + card_h
                            };
                            if next_h > body_rect.height() + 0.5 {
                                break;
                            }
                            used_h = next_h;
                            let fx = card_fx.get(index).copied().unwrap_or_default();
                            if let Some(kind) = report_drawer_item(
                                &mut body_ui,
                                item,
                                featured,
                                selected,
                                replaying,
                                now,
                                fx,
                            ) {
                                action = Some((item.id.clone(), kind));
                            }
                        }
                    }
                }

                // 4) 即時地動資料島 —— 固定顯示「我的測站」；收合預覽時緊接報告卡下方，展開清單時貼在右欄底部。
                {
                    let mut station_ui = col.new_child(
                        egui::UiBuilder::new()
                            .max_rect(station_rect)
                            .layout(egui::Layout::top_down(egui::Align::Min)),
                    );
                    self.paint_station_island(&mut station_ui, inner_w);
                }
            });

        if toggle {
            self.reports_expanded = !self.reports_expanded;
        }
        if let Some((id, kind)) = action {
            match kind {
                ReportRowAction::Map => {
                    if self.selected_report.as_deref() == Some(id.as_str()) {
                        self.fit_taiwan();
                    } else {
                        self.show_report_on_map(&id);
                    }
                }
                ReportRowAction::Replay => self.toggle_replay(&id),
                ReportRowAction::Web => {
                    if let Some(row) = self.reports.iter().find(|item| item.id == id) {
                        let (_, url) = report::web_url(&row.id, row.trem);
                        ctx.open_url(egui::OpenUrl::new_tab(url));
                    }
                }
            }
        }
    }

    /// 右欄上方的狀態條與地震事件卡（預警、所在地預估、ML 機率、震度速報）。
    fn right_event_cards(&mut self, ui: &mut Ui) {
        // 一開始的 `available_height()` 就是上方事件卡群的高度上限 `top_max_h`。
        let top_budget = ui.available_height();
        let spacing = ui.spacing().item_spacing.y;
        let now = self.now_ms();
        let mut pre_h = 0.0f32;
        let mut stop_replay = false;
        if self.replay.is_some() {
            pre_h += 40.0 + spacing;
            if replay_pill(ui) {
                stop_replay = true;
            }
        }
        if stop_replay {
            self.stop_replay();
        }
        let mut restart = false;
        if let Some(version) = self.update_state.staged() {
            pre_h += 32.0 + spacing;
            if update_pill(ui, version).clicked() {
                restart = true;
            }
        }
        if restart {
            update::restart();
        }

        // 明確計算 `eew_card` 之前與之後各卡實際高度，給「最大觀測震度」列表精確預算；
        // 剩餘空間由報告區吃下，不再靠巢狀 `available_height()` 估算（避免高估或擠掉報告）。
        let before_h = pre_h + eew_header_height(self.board.current(now).is_some());
        let mut after_cards_h = 0.0f32;
        let mut after_count = 0.0f32;
        let mut estimates = 0usize;
        for eew in self.board.active().iter() {
            if estimates >= 2 {
                break;
            }
            if self.local_estimate(eew, now).is_some() {
                after_cards_h += 80.0; // wave_timer_card 固定高度 80
                after_count += 1.0;
                estimates += 1;
            }
        }
        if !self.board.active().is_empty() && self.clf_probs.is_some() {
            after_cards_h += 110.0; // clf_card 實際約 108
            after_count += 1.0;
        }
        if self.board.active().is_empty() && self.shake.is_some() {
            after_cards_h += 120.0; // shake_card 實際約 115
            after_count += 1.0;
        }
        // eew_card 到第一張後續卡、以及後續卡彼此之間共有 `after_count` 個間距。
        let after_h = if after_count > 0.0 {
            after_cards_h + after_count * spacing
        } else {
            0.0
        };
        let obs_count = self.observed_intensity().len();
        let obs_list_h = observed_list_budget(top_budget, before_h, after_h, obs_count);

        self.eew_card(ui, obs_list_h);
        // 所在地預估卡：一場預警一張（最多兩張，避免溢出畫面）。
        let multiple = self.board.active().len() > 1;
        let mut shown = 0;
        for (index, eew) in self.board.active().iter().enumerate() {
            if shown >= 2 {
                break;
            }
            if let Some(estimate) = self.local_estimate(eew, now) {
                wave_timer_card(ui, &estimate, multiple.then_some(index + 1));
                shown += 1;
            }
        }
        if !self.board.active().is_empty() && self.clf_probs.is_some() {
            self.clf_card(ui);
        }
        if self.board.active().is_empty() && self.shake.is_some() {
            self.shake_card(ui);
        }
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
                if !place.is_empty() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // 地區名稱做成小標籤膠囊，比單純灰字更醒目、好辨識是所在地區。
                        let galley = ui.painter().layout_no_wrap(
                            place.as_str().to_string(),
                            theme::bold(12.0),
                            theme::TEXT,
                        );
                        let size = galley.size() + Vec2::new(14.0, 4.0);
                        let (tag, _) = ui.allocate_exact_size(size, Sense::hover());
                        ui.painter()
                            .rect_filled(tag, CornerRadius::same(6), theme::SURFACE);
                        ui.painter().galley(
                            pos2(
                                tag.center().x - galley.size().x * 0.5,
                                tag.center().y - galley.size().y * 0.5,
                            ),
                            galley,
                            theme::TEXT,
                        );
                    });
                }
            });
            ui.add_space(6.0);

            // 10 級機率堆疊條。
            let width = ui.available_width();
            let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 12.0), Sense::hover());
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

            ui.add_space(6.0);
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
                let base_fill = theme::INTENSITY[level as usize];
                let anim_on = UI_ANIMATIONS.load(Ordering::Relaxed);
                let (lift, ring_alpha, expand) = if anim_on && self.shake_pulse_ms != 0 {
                    let elapsed = clock::now_millis().saturating_sub(self.shake_pulse_ms);
                    if elapsed < INTENSITY_PULSE_MS {
                        ui.ctx().request_repaint();
                        intensity_pulse(elapsed)
                    } else {
                        (0.0, 0.0, 0.0)
                    }
                } else {
                    (0.0, 0.0, 0.0)
                };
                let badge_fill = theme::mix(base_fill, theme::TEXT, lift);
                ui.painter()
                    .rect_filled(badge, theme::RADIUS_BADGE, badge_fill);
                if ring_alpha > 0.001 {
                    ui.painter().rect_stroke(
                        badge.expand(expand),
                        CornerRadius::same((10.0 + expand).round() as u8),
                        Stroke::new(2.0, theme::fade(theme::TEXT, ring_alpha)),
                        egui::StrokeKind::Outside,
                    );
                }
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

    /// 設定裡選定的即時地動資料測站。
    fn configured_station(&self) -> Option<&Station> {
        let id = self.config.location.station.trim();
        if id.is_empty() {
            return None;
        }
        self.stations.iter().find(|station| station.id == id)
    }

    /// 「即時地動資料」島卡 —— 固定顯示「我的測站」的讀數，永遠放在右欄底部。
    fn paint_station_island(&self, ui: &mut Ui, width: f32) {
        let id = self.config.location.station.trim().to_string();
        let station = self.configured_station();
        let place = station.map(station_place).unwrap_or_else(|| {
            self.config
                .location_code()
                .and_then(|code| self.names.get(&code))
                .map(|(county, town)| format!("{county} {town}"))
                .unwrap_or_else(|| "我的測站".to_string())
        });
        let reading = self.reading.get(&id);

        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, STATION_CARD_H), Sense::hover());
        let painter = ui.painter();
        painter.rect_filled(rect, CornerRadius::same(10), theme::CARD);

        let header_y = rect.min.y + 16.0;
        painter.text(
            pos2(rect.min.x + 12.0, header_y),
            Align2::LEFT_CENTER,
            "即時地動資料",
            theme::bold(12.5),
            theme::MUTED,
        );

        let badge = Rect::from_min_size(
            pos2(rect.min.x + 12.0, rect.min.y + 40.0),
            Vec2::splat(58.0),
        );
        let level = reading
            .map(|raw| level_from_float(raw.i).min(9))
            .unwrap_or(0);
        painter.rect_filled(
            badge,
            CornerRadius::same(10),
            theme::INTENSITY[level as usize],
        );
        painter.text(
            badge.center(),
            Align2::CENTER_CENTER,
            theme::intensity_label(level),
            theme::bold(28.0),
            theme::intensity_text_color(level),
        );

        let text_x = badge.max.x + 12.0;
        let text_w = (rect.max.x - 12.0 - text_x).max(0.0);
        let name_font = theme::bold(16.0);
        let name = truncate_to_width(painter, &place, &name_font, text_w);
        painter.text(
            pos2(text_x, rect.min.y + 50.0),
            Align2::LEFT_CENTER,
            name,
            name_font,
            theme::TEXT,
        );
        let raw_i = reading
            .map(|raw| format!("{:.1}", raw.i))
            .unwrap_or_else(|| "---".to_string());
        let pga = reading
            .map(|raw| format!("{:.2}", raw.pga))
            .unwrap_or_else(|| "---".to_string());
        painter.text(
            pos2(text_x, rect.min.y + 72.0),
            Align2::LEFT_CENTER,
            format!("震度 {raw_i}"),
            theme::bold(13.5),
            theme::TEXT,
        );
        painter.text(
            pos2(text_x, rect.min.y + 93.0),
            Align2::LEFT_CENTER,
            format!("加速度 {pga}"),
            theme::body(12.0),
            theme::MUTED,
        );
        painter.text(
            pos2(rect.max.x - 12.0, rect.min.y + 93.0),
            Align2::RIGHT_CENTER,
            id.as_str(),
            theme::body(10.5),
            theme::FAINT,
        );
    }

    /// 設定視窗 —— 獨立原生視窗，左側選單；配色沿用主畫面的平面灰階
    /// （側欄 `BACKGROUND`、內容底色 `PANEL`、分組卡片 `CARD`，無玻璃半透明與描邊）。
    fn show_settings(&mut self, ctx: &egui::Context) {
        if !self.settings.open {
            return;
        }
        let viewport_id = settings_viewport_id();
        let builder = egui::ViewportBuilder::default()
            .with_title("TREM-Go — 設定")
            .with_inner_size([860.0, 600.0])
            .with_min_inner_size([760.0, 520.0]);
        let mut changes = SettingsChanges::default();
        let mut close = false;
        let settings_ctx = ctx.clone();
        settings_ctx.show_viewport_immediate(viewport_id, builder, |ui, _class| {
            let vctx = ui.ctx().clone();
            if vctx.input(|input| input.viewport().close_requested()) {
                close = true;
            }
            if !close && vctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                if self.settings.station_picker_open {
                    // 選單開著時 Esc 只關選單。
                    self.settings.station_picker_open = false;
                } else if egui::Popup::is_any_open(&vctx) {
                    // 下拉選單開著時 Esc 只關下拉選單（選單自身會處理 Esc）。
                } else {
                    close = true;
                    vctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
            egui::CentralPanel::default()
                .frame(
                    egui::Frame::new()
                        .fill(theme::PANEL)
                        .inner_margin(egui::Margin::ZERO),
                )
                .show(ui, |ui| {
                    self.settings_shell(ui, &mut changes);
                });
        });
        if close || !self.settings.open {
            self.settings.open = false;
            self.settings.station_picker_open = false;
            self.settings.confirm_reset = false;
        }
        self.apply_settings_changes(changes);
    }

    /// 設定視窗的內容：左側分頁選單 + 右側可捲動的設定頁。
    fn settings_shell(&mut self, ui: &mut Ui, changes: &mut SettingsChanges) {
        let full = ui.max_rect();
        let sidebar = Rect::from_min_size(full.min, Vec2::new(196.0, full.height()));
        let main = Rect::from_min_max(pos2(full.min.x + 196.0, full.min.y), full.max);
        ui.painter()
            .rect_filled(sidebar, CornerRadius::ZERO, theme::BACKGROUND);

        // 左側：品牌與分頁。
        let mut side = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(sidebar.shrink2(Vec2::new(12.0, 22.0)))
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        side.spacing_mut().item_spacing = Vec2::new(0.0, 2.0);
        side.label(
            RichText::new("TREM-Go")
                .font(theme::bold(17.0))
                .color(theme::TEXT),
        );
        side.add_space(18.0);
        for tab in SettingsTab::ALL {
            let selected = self.settings.tab == tab;
            if settings_tab_button(&mut side, tab.label(), selected).clicked()
                && self.settings.tab != tab
            {
                self.settings.tab = tab;
                self.settings.confirm_reset = false;
                self.settings.station_picker_open = false;
            }
        }

        // 右側：頁首（標題）＋可捲動內容（關閉交給原生視窗標題列按鈕或 Esc）。
        let mut main_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(main)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        main_ui.spacing_mut().item_spacing = Vec2::ZERO;
        let header_h = 56.0;
        let (header, _) =
            main_ui.allocate_exact_size(Vec2::new(main.width(), header_h), Sense::hover());
        let painter = main_ui.painter().with_clip_rect(header);
        painter.text(
            pos2(header.min.x + 32.0, header.center().y),
            Align2::LEFT_CENTER,
            self.settings.tab.label(),
            theme::bold(22.0),
            theme::TEXT,
        );

        let content_rect = Rect::from_min_max(pos2(main.min.x, main.min.y + header_h), main.max);
        let mut content = main_ui.new_child(
            egui::UiBuilder::new()
                .max_rect(content_rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        content.spacing_mut().item_spacing = Vec2::ZERO;
        let mut scroll_style = egui::style::ScrollStyle::floating();
        scroll_style.bar_width = 6.0;
        scroll_style.floating_width = 4.0;
        scroll_style.floating_allocated_width = 0.0;
        scroll_style.dormant_handle_opacity = 0.2;
        scroll_style.active_handle_opacity = 0.5;
        scroll_style.interact_handle_opacity = 0.8;
        content.spacing_mut().scroll = scroll_style;
        ScrollArea::vertical()
            .id_salt("settings-content")
            .auto_shrink([false, false])
            .show(&mut content, |ui| {
                egui::Frame::new()
                    .inner_margin(egui::Margin {
                        left: 32,
                        right: 32,
                        top: 8,
                        bottom: 32,
                    })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing = Vec2::ZERO;
                        match self.settings.tab {
                            SettingsTab::General => self.settings_general(ui, changes),
                            SettingsTab::Alerts => self.settings_alerts(ui, changes),
                            SettingsTab::Audio => self.settings_audio(ui, changes),
                            SettingsTab::Update => self.settings_update(ui, changes),
                            SettingsTab::About => self.settings_about(ui, changes),
                        }
                    });
            });

        // 右下角短暫提示（對應 TREM-Lite `settings-toast`）。
        if let Some((message, at)) = self.settings.toast.clone() {
            let now = clock::now_millis();
            if now.saturating_sub(at) < 3500 {
                let vctx = ui.ctx().clone();
                egui::Area::new(egui::Id::unique("settings-toast"))
                    .order(egui::Order::Foreground)
                    .anchor(Align2::RIGHT_BOTTOM, Vec2::new(-20.0, -20.0))
                    .show(&vctx, |ui| {
                        egui::Frame::new()
                            .fill(theme::SURFACE)
                            .corner_radius(theme::RADIUS_INNER)
                            .inner_margin(egui::Margin::symmetric(14, 10))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(message.as_str())
                                        .font(theme::body(13.0))
                                        .color(theme::TEXT),
                                );
                            });
                    });
                vctx.request_repaint_after(std::time::Duration::from_millis(200));
            } else {
                self.settings.toast = None;
            }
        }
    }

    /// 把設定視窗收集的變更一次套用。
    fn apply_settings_changes(&mut self, changes: SettingsChanges) {
        if changes.reset {
            self.config = Config::default();
            let saved = self.config.save();
            if let Err(error) = saved {
                log::warn!("設定檔儲存失敗：{error}");
                self.settings.toast = Some(("設定檔儲存失敗".to_string(), clock::now_millis()));
            }
            crate::apply_autostart(self.config.behavior.start_with_system);
            set_ui_animations(self.config.behavior.animations);
            self.ctx
                .send_viewport_cmd(ViewportCommand::WindowLevel(WindowLevel::Normal));
            self.settings.station_picker_open = false;
            self.settings.confirm_reset = false;
            if self.settings.toast.is_none() {
                self.settings.toast = Some(("已還原預設設定".to_string(), clock::now_millis()));
            }
            self.clf_probs = None;
            self.refresh_clf();
            self.focused_report = None;
            self.focus_event_key.clear();
            return;
        }
        if changes.station_changed {
            self.clf_probs = None;
            self.refresh_clf();
            self.focused_report = None;
            self.focus_event_key.clear();
        }
        if let Some(enabled) = changes.autostart {
            crate::apply_autostart(enabled);
        }
        if changes.save {
            let saved = self.config.save();
            if let Err(error) = saved {
                log::warn!("設定檔儲存失敗：{error}");
                self.settings.toast = Some(("設定檔儲存失敗".to_string(), clock::now_millis()));
            }
        }
    }

    /// 套用「字體大小」縮放（`egui` zoom factor，同時作用於主視窗與設定視窗），並處理快捷鍵。
    fn update_ui_scale(&mut self, ctx: &egui::Context) {
        let mut scale = sanitize_ui_scale(self.config.behavior.ui_scale);
        let step = ctx.input(|input| {
            if !input.modifiers.command {
                return 0;
            }
            if input.key_pressed(egui::Key::Plus) || input.key_pressed(egui::Key::Equals) {
                1
            } else if input.key_pressed(egui::Key::Minus) {
                -1
            } else {
                0
            }
        });
        let reset =
            ctx.input(|input| input.modifiers.command && input.key_pressed(egui::Key::Num0));
        if reset {
            scale = 1.0;
        } else if step != 0 {
            scale = step_ui_scale(scale, step);
        }
        if (scale - self.config.behavior.ui_scale).abs() > f32::EPSILON {
            self.config.behavior.ui_scale = scale;
            if let Err(error) = self.config.save() {
                log::warn!("字體大小設定儲存失敗：{error}");
            }
        }
        if (ctx.zoom_factor() - scale).abs() > 1e-4 {
            ctx.set_zoom_factor(scale);
        }
    }

    /// 「一般」頁 —— 介面字體大小、我的測站、地圖行為、系統。
    fn settings_general(&mut self, ui: &mut Ui, changes: &mut SettingsChanges) {
        let current_id = self.config.location.station.trim().to_string();
        let here = self.configured_station().and_then(|station| {
            let (county, town) = station.place.clone()?;
            let multi = self
                .stations
                .iter()
                .filter(|s| s.code == station.code && (s.working || s.id == station.id))
                .count()
                > 1;
            Some((county, town, station.code, multi))
        });
        let station_text = match &here {
            Some((county, town, _, multi)) => {
                if *multi {
                    format!("{county} › {town} › {current_id}")
                } else {
                    format!("{county} › {town}")
                }
            }
            None => {
                if let Some((county, town)) = self
                    .config
                    .location_code()
                    .and_then(|code| self.names.get(&code))
                {
                    format!("{county} › {town}")
                } else if current_id.is_empty() {
                    "請選擇測站".to_string()
                } else {
                    current_id.clone()
                }
            }
        };
        let here_city = here.as_ref().map(|(county, ..)| county.clone());
        let here_town = here.as_ref().map(|(_, _, code, _)| *code);
        let here_multi = here.as_ref().is_some_and(|(.., multi)| *multi);
        let has_stations = !self.stations.is_empty();

        // 「介面」：字體大小縮放放在一般頁第一個群組，方便長輩與家人快速找到。
        let mut scale_changed = false;
        let mut anim_changed = false;
        settings_group(ui, "介面", |ui| {
            let scale = sanitize_ui_scale(self.config.behavior.ui_scale);
            settings_row_split(ui, false, "字體大小", None, |ui| {
                // controls_ui 是 right_to_left 配置：先放右側元件，最後放最左側的「-」。
                let mut next_scale = scale;
                if (scale - 1.0).abs() > f32::EPSILON
                    && setting_button(ui, "標準", false)
                        .on_hover_text("恢復預設 100%")
                        .clicked()
                {
                    next_scale = 1.0;
                }
                if setting_button_enabled(ui, "+", false, scale < UI_SCALE_MAX - 0.01)
                    .on_hover_text("放大字體（Ctrl + 加號）")
                    .clicked()
                {
                    next_scale = step_ui_scale(scale, 1);
                }
                let (rect, _) = ui.allocate_exact_size(Vec2::new(52.0, 30.0), Sense::hover());
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    format!("{:.0}%", (next_scale * 100.0).round()),
                    theme::body(14.0),
                    theme::TEXT,
                );
                if setting_button_enabled(ui, "-", false, scale > UI_SCALE_MIN + 0.01)
                    .on_hover_text("縮小字體（Ctrl + 減號）")
                    .clicked()
                {
                    next_scale = step_ui_scale(scale, -1);
                }
                if (next_scale - scale).abs() > f32::EPSILON {
                    self.config.behavior.ui_scale = next_scale;
                    scale_changed = true;
                }
            });
            settings_row_split(
                ui,
                true,
                "介面動畫",
                Some("卡片過渡、新報告高亮、震度脈動與橫幅進退場；關閉後直接切換"),
                |ui| {
                    if setting_switch(
                        ui,
                        "behavior.animations",
                        &mut self.config.behavior.animations,
                    ) {
                        anim_changed = true;
                    }
                },
            );
        });
        if scale_changed || anim_changed {
            changes.save = true;
        }
        if anim_changed {
            set_ui_animations(self.config.behavior.animations);
        }

        let mut picked_station: Option<String> = None;
        let picker_open = self.settings.station_picker_open;
        settings_group(ui, "我的測站", |ui| {
            settings_row_split(ui, picker_open && has_stations, "測站", None, |ui| {
                if has_stations {
                    let resp = station_field_button(ui, &station_text, picker_open);
                    if resp.clicked() {
                        self.settings.station_picker_open = !picker_open;
                        if self.settings.station_picker_open {
                            self.settings.picker_city = here_city.clone();
                            self.settings.picker_town = if here_multi { here_town } else { None };
                            self.settings.picker_scroll_once = true;
                        }
                    }
                } else {
                    ui.label(
                        RichText::new("測站清單載入中…")
                            .font(theme::body(13.0))
                            .color(theme::FAINT),
                    );
                }
            });
            if picker_open && has_stations {
                picked_station = self.station_picker_inline(ui);
                if picked_station.is_some() {
                    self.settings.station_picker_open = false;
                }
            }
        });
        if let Some(id) = picked_station {
            if self.config.location.station != id {
                let code = self
                    .stations
                    .iter()
                    .find(|s| s.id == id)
                    .map(|station| station.code);
                if let Some(code) = code {
                    self.config.location.area = code.to_string();
                }
                self.config.location.station = id;
                changes.save = true;
                changes.station_changed = true;
            }
        }

        let mut idle_changed = false;
        let mut auto_changed = false;
        let mut hillshade_changed = false;
        settings_group(ui, "地圖", |ui| {
            settings_row_split(ui, false, "無地震時顯示", None, |ui| {
                if setting_select_idle(ui, &mut self.config.behavior.idle_map) {
                    idle_changed = true;
                }
            });
            settings_row_split(ui, true, "自動縮放到事件", None, |ui| {
                if setting_switch(
                    ui,
                    "focus_map_when_eew",
                    &mut self.config.behavior.focus_map_when_eew,
                ) {
                    auto_changed = true;
                }
            });
            settings_row_split(
                ui,
                true,
                "地形暈渲",
                Some("山脈陰影疊在陸地上；關閉時不載入貼圖"),
                |ui| {
                    if setting_select_hillshade(ui, &mut self.config.behavior.map_hillshade) {
                        hillshade_changed = true;
                    }
                },
            );
        });
        if hillshade_changed {
            changes.save = true;
            self.ctx.request_repaint();
        }
        if idle_changed {
            changes.save = true;
            self.focused_report = None;
            self.focus_event_key.clear();
        }
        if auto_changed {
            changes.save = true;
            if self.config.behavior.focus_map_when_eew {
                self.focus_locked = false;
                self.focused_report = None;
                self.focus_event_key.clear();
            } else {
                self.fit_taiwan();
            }
        }

        settings_group(ui, "系統", |ui| {
            let mut autostart_changed = false;
            let has_sub = self.config.behavior.start_with_system;
            settings_row_split(ui, has_sub, "開機時自動啟動", None, |ui| {
                if setting_switch(
                    ui,
                    "start_with_system",
                    &mut self.config.behavior.start_with_system,
                ) {
                    autostart_changed = true;
                }
            });
            if autostart_changed {
                changes.save = true;
                changes.autostart = Some(self.config.behavior.start_with_system);
            }
            if self.config.behavior.start_with_system {
                settings_row_split(ui, false, "開機啟動時顯示主視窗", None, |ui| {
                    if setting_switch(
                        ui,
                        "autostart_show_window",
                        &mut self.config.behavior.autostart_show_window,
                    ) {
                        changes.save = true;
                    }
                });
            }
        });
    }

    /// 「警報」頁 —— 跳出主視窗、子母畫面、視窗其他。
    fn settings_alerts(&mut self, ui: &mut Ui, changes: &mut SettingsChanges) {
        let mut saved = false;
        settings_group(ui, "跳出主視窗", |ui| {
            settings_row_split(ui, false, "地震預警", None, |ui| {
                if setting_switch(
                    ui,
                    "focus_window_when_eew",
                    &mut self.config.behavior.focus_window_when_eew,
                ) {
                    saved = true;
                }
            });
            settings_row_split(ui, true, "地震檢知", None, |ui| {
                if setting_switch(
                    ui,
                    "focus_window_when_detect",
                    &mut self.config.behavior.focus_window_when_detect,
                ) {
                    saved = true;
                }
            });
            settings_row_split(ui, true, "震度速報", None, |ui| {
                if setting_switch(
                    ui,
                    "focus_window_when_shake",
                    &mut self.config.behavior.focus_window_when_shake,
                ) {
                    saved = true;
                }
            });
            settings_row_split(ui, true, "地震報告", None, |ui| {
                if setting_switch(
                    ui,
                    "focus_window_when_report",
                    &mut self.config.behavior.focus_window_when_report,
                ) {
                    saved = true;
                }
            });
        });

        settings_group(ui, "子母畫面", |ui| {
            settings_row_split(ui, false, "顯示子母畫面", None, |ui| {
                if setting_switch(ui, "show_pip", &mut self.config.behavior.show_pip) {
                    saved = true;
                }
            });
        });

        settings_group(ui, "視窗其他", |ui| {
            settings_row_split(ui, false, "視窗總是置頂", None, |ui| {
                if setting_switch(ui, "always_on_top", &mut self.config.behavior.always_on_top) {
                    saved = true;
                    let level = if self.config.behavior.always_on_top {
                        WindowLevel::AlwaysOnTop
                    } else {
                        WindowLevel::Normal
                    };
                    self.ctx
                        .send_viewport_cmd(ViewportCommand::WindowLevel(level));
                }
            });
            settings_row_split(ui, true, "預警時暫時置頂", None, |ui| {
                if setting_switch(
                    ui,
                    "always_on_top_when_eew",
                    &mut self.config.behavior.always_on_top_when_eew,
                ) {
                    saved = true;
                }
            });
            settings_row_split(ui, true, "預警時閃爍工作列圖示", None, |ui| {
                if setting_switch(
                    ui,
                    "flash_window_when_eew",
                    &mut self.config.behavior.flash_window_when_eew,
                ) {
                    saved = true;
                }
            });
            settings_row_split(ui, true, "關閉視窗時縮到系統匣", None, |ui| {
                if setting_switch(ui, "close_to_tray", &mut self.config.behavior.close_to_tray) {
                    saved = true;
                }
            });
        });
        if saved {
            changes.save = true;
        }
    }

    /// 「音效」頁 —— 三組共十個音效開關，各自附試聽。
    fn settings_audio(&mut self, ui: &mut Ui, changes: &mut SettingsChanges) {
        let mut saved = false;
        settings_group(ui, "音效", |ui| {
            settings_row_split(ui, false, "播放音效", None, |ui| {
                if setting_switch(ui, "audio.enabled", &mut self.config.audio.enabled) {
                    saved = true;
                }
            });
        });
        settings_group(ui, "地震預警", |ui| {
            if audio_row(
                ui,
                false,
                "地震預警",
                None,
                &self.audio,
                &mut self.config.audio.sound_eew,
                Clip::Cwa,
            ) {
                saved = true;
            }
            if audio_row(
                ui,
                true,
                "緊急地震速報",
                Some("預警升級為警報時"),
                &self.audio,
                &mut self.config.audio.sound_eew2,
                Clip::Alert,
            ) {
                saved = true;
            }
            if audio_row(
                ui,
                true,
                "預警更新",
                None,
                &self.audio,
                &mut self.config.audio.sound_update,
                Clip::Update,
            ) {
                saved = true;
            }
        });
        settings_group(ui, "地震檢知", |ui| {
            if audio_row(
                ui,
                false,
                "檢知・弱",
                Some("測站偵測到搖晃"),
                &self.audio,
                &mut self.config.audio.sound_shindo0,
                Clip::Shindo0,
            ) {
                saved = true;
            }
            if audio_row(
                ui,
                true,
                "檢知・中",
                Some("測站震度 2 以上"),
                &self.audio,
                &mut self.config.audio.sound_shindo1,
                Clip::Shindo1,
            ) {
                saved = true;
            }
            if audio_row(
                ui,
                true,
                "檢知・強",
                Some("測站震度 4 以上"),
                &self.audio,
                &mut self.config.audio.sound_shindo2,
                Clip::Shindo2,
            ) {
                saved = true;
            }
            if audio_row(
                ui,
                true,
                "加速度・中",
                Some("測站加速度超過 8 gal"),
                &self.audio,
                &mut self.config.audio.sound_pga1,
                Clip::Pga1,
            ) {
                saved = true;
            }
            if audio_row(
                ui,
                true,
                "加速度・強",
                Some("測站加速度超過 200 gal"),
                &self.audio,
                &mut self.config.audio.sound_pga2,
                Clip::Pga2,
            ) {
                saved = true;
            }
        });
        settings_group(ui, "報告", |ui| {
            if audio_row(
                ui,
                false,
                "震度速報",
                None,
                &self.audio,
                &mut self.config.audio.sound_palert,
                Clip::Intensity,
            ) {
                saved = true;
            }
            if audio_row(
                ui,
                true,
                "地震報告",
                None,
                &self.audio,
                &mut self.config.audio.sound_report,
                Clip::Report,
            ) {
                saved = true;
            }
        });
        if saved {
            changes.save = true;
        }
    }

    /// 「更新」頁 —— 手動檢查更新，有新版本再問使用者要不要下載。
    fn settings_update(&mut self, ui: &mut Ui, changes: &mut SettingsChanges) {
        let checking = matches!(self.update_state, UpdateState::Checking);
        let state = self.update_state.clone();
        let current = env!("CARGO_PKG_VERSION");
        let mut check_clicked = false;
        let mut download = false;
        let mut dismiss = false;
        let mut restart = false;
        let mut picked: Option<String> = None;
        let (status, _, can_download, can_restart) = match &state {
            UpdateState::Idle => (
                "按「檢查更新」看看有沒有新版本。".to_string(),
                theme::MUTED,
                false,
                false,
            ),
            UpdateState::Checking => ("正在檢查更新…".to_string(), theme::MUTED, false, false),
            UpdateState::UpToDate { current } => (
                format!("已經是最新版了（{current}）"),
                theme::TEXT,
                false,
                false,
            ),
            UpdateState::Available { versions, selected } => {
                let latest = versions
                    .first()
                    .map(String::as_str)
                    .unwrap_or(selected.as_str());
                let status = if selected == latest {
                    format!("發現新版本 {selected}，要下載嗎？")
                } else {
                    format!("已選擇版本 {selected}（最新為 {latest}），要下載嗎？")
                };
                (status, theme::TEXT, true, false)
            }
            UpdateState::Downloading { version } => (
                format!("正在下載更新 {version}…"),
                theme::MUTED,
                false,
                false,
            ),
            UpdateState::Staged { version } => (
                format!("更新 {version} 已下載完成，重新啟動即可套用。"),
                theme::TEXT,
                false,
                true,
            ),
            UpdateState::Failed { what, reason } => {
                (format!("{what}失敗：{reason}"), theme::DANGER, false, false)
            }
        };

        settings_group(ui, "版本", |ui| {
            settings_row_split(ui, false, "目前版本", None, |ui| {
                let label = if checking {
                    "檢查中…"
                } else {
                    "檢查更新"
                };
                if setting_button_enabled(ui, label, false, !checking).clicked() {
                    check_clicked = true;
                }
                ui.label(
                    RichText::new(format!("v{current}"))
                        .font(theme::body(13.5))
                        .color(theme::MUTED),
                );
            });
            let version_options = match &state {
                UpdateState::Available { versions, selected } if versions.len() > 1 => {
                    Some((versions, selected.clone()))
                }
                _ => None,
            };
            if let Some((versions, selected)) = version_options {
                let mut chosen = selected;
                settings_row_split(ui, true, "下載版本", None, |ui| {
                    let options: Vec<(String, String)> = versions
                        .iter()
                        .enumerate()
                        .map(|(index, version)| {
                            (version.clone(), version_option_label(version, index == 0))
                        })
                        .collect();
                    if setting_dropdown(
                        ui,
                        egui::Id::unique("settings-update-version-popup"),
                        216.0,
                        &options,
                        &mut chosen,
                    ) {
                        picked = Some(chosen.clone());
                    }
                });
            }
            settings_row_split(ui, true, "更新狀態", Some(status.as_str()), |ui| {
                if can_restart && setting_button(ui, "立即重新啟動", false).clicked() {
                    restart = true;
                }
                if can_download {
                    if setting_button(ui, "下載", false).clicked() {
                        download = true;
                    }
                    if setting_button(ui, "不要", false).clicked() {
                        dismiss = true;
                    }
                }
            });
        });

        let mut auto_restart = self.config.update.auto_restart;
        settings_group(ui, "套用更新", |ui| {
            settings_row_split(ui, false, "下載完成後自動重新啟動", None, |ui| {
                if setting_switch(ui, "update.auto_restart", &mut auto_restart) {
                    changes.save = true;
                }
            });
        });
        self.config.update.auto_restart = auto_restart;

        if let Some(version) = picked {
            let versions = match &self.update_state {
                UpdateState::Available { versions, .. } => Some(versions.clone()),
                _ => None,
            };
            if let Some(versions) = versions {
                self.update_state = UpdateState::Available {
                    versions,
                    selected: version,
                };
            }
        }
        if check_clicked {
            self.update_state = UpdateState::Checking;
            self.updater.check();
        }
        if dismiss {
            self.update_state = UpdateState::Idle;
        }
        if restart {
            update::restart();
        }
        if !download {
            return;
        }
        if let UpdateState::Available { selected, .. } = self.update_state.clone() {
            self.update_state = UpdateState::Downloading {
                version: selected.clone(),
            };
            self.updater.download(&selected);
        }
    }

    /// 「關於」頁 —— 版本資訊、連線狀態、資料來源、連結與還原預設。
    fn settings_about(&mut self, ui: &mut Ui, changes: &mut SettingsChanges) {
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(56.0), Sense::hover());
            paint_logo(ui.painter(), rect);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(
                    RichText::new("TREM-Go")
                        .font(theme::bold(20.0))
                        .color(theme::TEXT),
                );
                ui.label(
                    RichText::new("以 Rust 重寫的臺灣即時地震監測桌面軟體")
                        .font(theme::body(12.5))
                        .color(theme::FAINT),
                );
            });
        });
        ui.add_space(18.0);

        let connection = self.connection.clone();
        let version = env!("CARGO_PKG_VERSION");
        let platform = format!("{} · {}", std::env::consts::OS, std::env::consts::ARCH);
        let mut open_github = false;

        settings_group(ui, "版本", |ui| {
            settings_row_split(ui, false, "目前版本", None, |ui| {
                ui.label(
                    RichText::new(format!("v{version}"))
                        .font(theme::body(13.5))
                        .color(theme::MUTED),
                );
            });
            settings_row_split(ui, true, "系統", None, |ui| {
                ui.label(
                    RichText::new(platform.as_str())
                        .font(theme::body(13.0))
                        .color(theme::MUTED),
                );
            });
            settings_row_split(
                ui,
                true,
                "連線狀態",
                connection.status_hint().as_deref(),
                |ui| {
                    let color = connection.status_color();
                    let label = connection.status_label();
                    let galley = ui.painter().layout_no_wrap(
                        label.to_string(),
                        theme::body(13.0),
                        theme::MUTED,
                    );
                    let (rect, _) = ui.allocate_exact_size(
                        Vec2::new(galley.size().x + 20.0, 24.0),
                        Sense::hover(),
                    );
                    let painter = ui.painter();
                    painter.circle_filled(pos2(rect.min.x + 6.0, rect.center().y), 5.0, color);
                    painter.galley(
                        pos2(rect.min.x + 18.0, rect.center().y - galley.size().y / 2.0),
                        galley,
                        theme::MUTED,
                    );
                },
            );
        });

        settings_group(ui, "資料來源", |ui| {
            settings_row_split(ui, false, "地震預警、地震報告", None, |ui| {
                ui.label(
                    RichText::new("交通部中央氣象署")
                        .font(theme::body(13.0))
                        .color(theme::MUTED),
                );
            });
            settings_row_split(ui, true, "即時測站、震度速報", None, |ui| {
                ui.label(
                    RichText::new("ExpTech Studio（TREM 測站網）")
                        .font(theme::body(13.0))
                        .color(theme::MUTED),
                );
            });
        });

        settings_group(ui, "連結", |ui| {
            settings_row_split(ui, false, "原始碼與問題回報", None, |ui| {
                if setting_link_button(ui, "GitHub").clicked() {
                    open_github = true;
                }
            });
            settings_row_split(ui, true, "授權", None, |ui| {
                ui.label(
                    RichText::new("AGPL-3.0-only")
                        .font(theme::body(13.0))
                        .color(theme::MUTED),
                );
            });
        });

        settings_group(ui, "還原", |ui| {
            let confirm = self.settings.confirm_reset;
            settings_row_split(
                ui,
                false,
                "還原預設設定",
                Some("把所有設定還原成預設值（含我的測站）"),
                |ui| {
                    if confirm {
                        if setting_button(ui, "確定還原", true).clicked() {
                            self.settings.confirm_reset = false;
                            changes.reset = true;
                            changes.save = true;
                        }
                        if setting_button(ui, "取消", false).clicked() {
                            self.settings.confirm_reset = false;
                        }
                    } else if setting_button(ui, "還原預設", true).clicked() {
                        self.settings.confirm_reset = true;
                    }
                },
            );
        });

        if open_github {
            ui.ctx().open_url(egui::OpenUrl::new_tab(
                "https://github.com/walbcglgh/TREM-Go".to_string(),
            ));
        }
    }

    /// 我的測站級聯選單的資料樹（過濾停用測站，保留目前選定的）。
    fn station_tree(&self) -> Vec<CityStations> {
        let chosen = self.config.location.station.trim();
        let mut grouped: HashMap<String, HashMap<u32, Vec<String>>> = HashMap::new();
        for station in &self.stations {
            if !station.working && station.id != chosen {
                continue;
            }
            let Some((county, _)) = &station.place else {
                continue;
            };
            grouped
                .entry(county.clone())
                .or_default()
                .entry(station.code)
                .or_default()
                .push(station.id.clone());
        }
        let mut tree = Vec::new();
        let mut push_city = |city: &str, towns: HashMap<u32, Vec<String>>| {
            let mut list: Vec<TownStations> = towns
                .into_iter()
                .map(|(code, mut ids)| {
                    ids.sort();
                    let town = self
                        .names
                        .get(&code)
                        .map(|(_, town)| town.clone())
                        .unwrap_or_else(|| code.to_string());
                    TownStations { code, town, ids }
                })
                .collect();
            list.sort_by_key(|town| town.code);
            tree.push(CityStations {
                city: city.to_string(),
                towns: list,
            });
        };
        for city in CITY_ORDER {
            if let Some(towns) = grouped.remove(city) {
                push_city(city, towns);
            }
        }
        let mut rest: Vec<(String, HashMap<u32, Vec<String>>)> = grouped.into_iter().collect();
        rest.sort_by_key(|(city, _)| city.clone());
        for (city, towns) in rest {
            push_city(&city, towns);
        }
        tree
    }

    /// 我的測站級聯選單（縣市 → 鄉鎮市區 → 測站）—— 內嵌在設定卡片裡，不開浮動視窗。
    ///
    /// 三欄固定同寬等高、各自有明顯捲軸；單站鄉鎮點下去立即生效，多站鄉鎮在右欄選站號。
    /// 回傳這幀剛選定的測站 ID。
    fn station_picker_inline(&mut self, ui: &mut Ui) -> Option<String> {
        let tree = self.station_tree();
        let current_id = self.config.location.station.trim().to_string();
        let mut here_city: Option<String> = None;
        let mut here_code: Option<u32> = None;
        for city in &tree {
            for town in &city.towns {
                if town.ids.contains(&current_id) {
                    here_city = Some(city.city.clone());
                    here_code = Some(town.code);
                }
            }
        }

        let width = ui.available_width();
        let strip_h = 38.0;
        let pad_x = 12.0;
        let gap = 8.0;
        let col_h = 268.0;
        let bottom_pad = 12.0;
        let total_h = strip_h + 8.0 + col_h + bottom_pad;
        let (panel, _) = ui.allocate_exact_size(Vec2::new(width, total_h), Sense::hover());
        let painter = ui.painter().clone();

        // 上方導覽條：路徑提示 + 收起按鈕。
        painter.hline(
            panel.x_range(),
            panel.min.y,
            Stroke::new(1.0, theme::fade(theme::TEXT, 0.08)),
        );
        let crumb = match (&self.settings.picker_city, self.settings.picker_town) {
            (Some(city), Some(code)) => {
                let town = tree
                    .iter()
                    .find(|c| &c.city == city)
                    .and_then(|c| c.towns.iter().find(|t| t.code == code))
                    .map(|t| t.town.as_str())
                    .unwrap_or("");
                format!("{city} › {town}")
            }
            (Some(city), None) => city.clone(),
            (None, _) => "請選擇縣市（單站鄉鎮點鄉鎮即可）".to_string(),
        };
        painter.text(
            pos2(panel.min.x + 16.0, panel.min.y + strip_h / 2.0),
            Align2::LEFT_CENTER,
            crumb,
            theme::body(12.5),
            theme::MUTED,
        );

        let close_rect = Rect::from_center_size(
            pos2(panel.max.x - 38.0, panel.min.y + strip_h / 2.0),
            Vec2::new(44.0, 24.0),
        );
        let close_id = ui.make_persistent_id("picker-inline-close");
        let close_resp = ui.interact(close_rect, close_id, Sense::click());
        let close_hover = anim_bool(
            ui.ctx(),
            close_id.with("hover"),
            close_resp.hovered(),
            theme::ANIM_HOVER,
        );
        let close_bg = theme::mix(
            theme::SURFACE,
            theme::SURFACE.linear_multiply(1.25),
            close_hover,
        );
        painter.rect_filled(close_rect, CornerRadius::same(6), close_bg);
        painter.text(
            close_rect.center(),
            Align2::CENTER_CENTER,
            "收起",
            theme::body(12.0),
            theme::TEXT,
        );
        let close_clicked = close_resp.clicked();
        let _ = close_resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("收起測站選單");

        let cols_w = (width - pad_x * 2.0 - gap * 2.0).max(180.0);
        let col_w = cols_w / 3.0;
        let top = panel.min.y + strip_h + 8.0;
        let rect_at = |index: usize| {
            Rect::from_min_size(
                pos2(panel.min.x + pad_x + index as f32 * (col_w + gap), top),
                Vec2::new(col_w, col_h),
            )
        };

        let mut picked: Option<String> = None;
        let scroll_once = self.settings.picker_scroll_once;

        // 欄 0：縣市。
        picker_list_column(ui, "picker-inline-cities", rect_at(0), "縣市", |ui| {
            for city in &tree {
                let open = self.settings.picker_city.as_deref() == Some(city.city.as_str());
                let current = here_city.as_deref() == Some(city.city.as_str());
                let scroll_to = scroll_once && open;
                if picker_item(ui, &city.city, open, current, None, scroll_to) {
                    self.settings.picker_city = Some(city.city.clone());
                    // 若這個縣市剛好包含目前測站鄉鎮且該鄉鎮有多站，直接帶出右欄。
                    self.settings.picker_town = here_code.filter(|code| {
                        city.towns
                            .iter()
                            .any(|t| t.code == *code && t.ids.len() > 1)
                    });
                }
            }
        });

        // 欄 1：鄉鎮市區。
        picker_list_column(ui, "picker-inline-towns", rect_at(1), "鄉鎮市區", |ui| {
            let selected_city = self.settings.picker_city.clone();
            let city = selected_city
                .as_deref()
                .and_then(|name| tree.iter().find(|c| c.city == name));
            let Some(city) = city else {
                picker_hint(ui, "請先選擇左邊的縣市");
                return;
            };
            for town in &city.towns {
                let open = self.settings.picker_town == Some(town.code);
                let current = here_code == Some(town.code);
                let trailing = if town.ids.len() > 1 {
                    Some(format!("{} ›", town.ids.len()))
                } else {
                    None
                };
                let scroll_to = scroll_once && open;
                if picker_item(
                    ui,
                    &town.town,
                    open,
                    current,
                    trailing.as_deref(),
                    scroll_to,
                ) {
                    if town.ids.len() == 1 {
                        picked = Some(town.ids[0].clone());
                    } else {
                        self.settings.picker_town = Some(town.code);
                    }
                }
            }
        });

        // 欄 2：測站站號（同鄉鎮多站才需要選）。
        picker_list_column(ui, "picker-inline-stations", rect_at(2), "測站", |ui| {
            let (Some(city_name), Some(code)) = (
                self.settings.picker_city.as_deref(),
                self.settings.picker_town,
            ) else {
                picker_hint(ui, "同鄉鎮有多個測站時，在這裡選站號");
                return;
            };
            let town = tree
                .iter()
                .find(|c| c.city == city_name)
                .and_then(|c| c.towns.iter().find(|t| t.code == code));
            let Some(town) = town.filter(|t| t.ids.len() > 1) else {
                picker_hint(ui, "這個鄉鎮只有一個測站，點鄉鎮就選好了");
                return;
            };
            for id in &town.ids {
                let current = id == &current_id;
                let scroll_to = scroll_once && current;
                if picker_item(ui, id, false, current, None, scroll_to) {
                    picked = Some(id.clone());
                }
            }
        });

        self.settings.picker_scroll_once = false;
        if close_clicked {
            self.settings.station_picker_open = false;
        }
        if picked.is_some() {
            self.settings.station_picker_open = false;
        }
        picked
    }

    /// 左上角的主頁（房子）與設定（齒輪）圓形按鈕，以及右邊的 RTS 摘要卡。
    fn top_left(&mut self, ctx: &egui::Context) {
        egui::Area::new(egui::Id::unique("top-left"))
            .anchor(Align2::LEFT_TOP, Vec2::new(EDGE, EDGE))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(10.0, 0.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(0.0, 10.0);
                        let home = icon_button(ui);
                        paint_home_icon(ui.painter(), home.rect.center(), theme::TEXT);
                        let tip = if self.focus_locked {
                            "回到臺灣全圖並恢復自動對焦（目前手動鎖定中）"
                        } else {
                            "主頁：回到臺灣全圖"
                        };
                        if home.on_hover_text(tip).clicked() {
                            self.fit_taiwan();
                        }
                        let gear = icon_button(ui);
                        paint_gear_icon(ui.painter(), gear.rect.center(), theme::TEXT);
                        if gear.on_hover_text("設定").clicked() {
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
                    self.paint_rts_hud(ui);
                });
            });
    }

    /// 首頁／設定按鈕右邊的 RTS 摘要卡（`level` 整體搖晃程度、`trigger` 觸發測站數）。
    ///
    /// 100×80 緊湊尺寸（`ui.horizontal` 預設垂直置中對齊左側 90px 高的雙圓鈕），底色與圓鈕一致。
    /// level 高震度用明亮的珊瑚紅 `#FF6B6B` 取代純紅 `#FF0000` —— 純紅亮度低，在灰底上對比太暗。
    fn paint_rts_hud(&self, ui: &mut Ui) {
        const CARD_W: f32 = 100.0;
        const CARD_H: f32 = 80.0;
        const LEVEL_RED: Color32 = Color32::from_rgb(0xff, 0x6b, 0x6b);
        let (rect, response) = ui.allocate_exact_size(Vec2::new(CARD_W, CARD_H), Sense::hover());
        let painter = ui.painter();
        painter.rect_filled(rect, CornerRadius::same(10), theme::SURFACE);

        painter.vline(
            rect.center().x,
            (rect.min.y + 17.0)..=(rect.max.y - 17.0),
            Stroke::new(1.0, theme::fade(theme::TEXT, 0.14)),
        );

        let level_color = match self.rts_info.level {
            0..=2 => theme::TEXT,
            3..=4 => theme::EEW_WARN,
            _ => LEVEL_RED,
        };
        let trigger_color = if self.rts_info.trigger > 0 {
            theme::EEW_WARN
        } else {
            theme::TEXT
        };
        let columns = [
            ("level", self.rts_info.level.to_string(), level_color),
            ("trigger", self.rts_info.trigger.to_string(), trigger_color),
        ];
        for (index, (label, value, color)) in columns.iter().enumerate() {
            let cx = rect.min.x + 25.0 + index as f32 * 50.0;
            painter.text(
                pos2(cx, rect.min.y + 22.0),
                Align2::CENTER_CENTER,
                *label,
                theme::body(11.0),
                theme::MUTED,
            );
            let (text, font) = fit_text(painter, value, theme::bold, &[21.0, 19.0, 17.0], 42.0);
            painter.text(
                pos2(cx, rect.min.y + 52.0),
                Align2::CENTER_CENTER,
                text,
                font,
                *color,
            );
        }
        let _ =
            response.on_hover_text("level：全臺即時地動整體搖晃程度\ntrigger：目前觸發的測站數");
    }

    /// 左下角的時間面板 —— 重播時顯示重播時鐘（黃色），回到即時就恢復白字。
    ///
    /// 寬度依完整日期時間（`YYYY/MM/DD HH:MM:SS`）量測，並以全 8 的範本取上限，
    /// 避免數字每秒變動時面板忽寬忽窄，也不寫死寬度讓日期被裁掉。
    fn bottom_left(&self, ctx: &egui::Context) {
        egui::Area::new(egui::Id::unique("bottom-left"))
            .anchor(Align2::LEFT_BOTTOM, Vec2::new(EDGE, -EDGE))
            .show(ctx, |ui| {
                let (text, color) = if self.replay.is_some() {
                    (clock::format_millis(self.now_ms()), theme::EEW_WARN)
                } else {
                    (clock::now(), theme::TEXT)
                };
                let font = theme::bold(14.0);
                let text_w = ui
                    .painter()
                    .layout_no_wrap(text.clone(), font.clone(), theme::TEXT)
                    .size()
                    .x;
                // 範本寬度只與固定字級有關（DPI 由 ctx zoom factor 處理），量一次快取即可。
                static TEMPLATE_W: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
                let template_w = *TEMPLATE_W.get_or_init(|| {
                    ui.painter()
                        .layout_no_wrap(
                            "8888/88/88 88:88:88".to_string(),
                            font.clone(),
                            theme::TEXT,
                        )
                        .size()
                        .x
                });
                let width = text_w.max(template_w) + 20.0;
                let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 28.0), Sense::hover());
                let painter = ui.painter();
                painter.rect_filled(rect, theme::RADIUS_CONTROL, theme::SURFACE_VARIANT);
                painter.text(rect.center(), Align2::CENTER_CENTER, text, font, color);
            });
    }

    /// 震度圖例 —— 固定顯示。
    fn legend(&self, ctx: &egui::Context) {
        egui::Area::new(egui::Id::unique("legend"))
            .anchor(Align2::LEFT_BOTTOM, Vec2::new(EDGE, -EDGE - 36.0))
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

    /// 右上警示橫幅（對齊 TREM-Lite `WarningBanners` 的語意與版面）：
    /// 網路異常（即時串流重連中）、觀測點不穩定（5 分鐘內再次觸發）與錯誤通知（10 秒自動消退、可關閉）。
    /// 進退場以槽位高度平滑展收（150ms），下方橫幅同步滑動不跳位；退場完畢即完全不繪製。
    fn warning_banners(&mut self, ctx: &egui::Context) {
        let now_ms = clock::now_millis();
        let enabled = self.config.behavior.animations;
        if self.notice.is_some()
            && now_ms.saturating_sub(self.notice_since_ms) >= NOTICE_DURATION_MS
        {
            self.notice = None;
        }
        if let Some(text) = self.notice.as_ref() {
            self.notice_text_cache = text.clone();
        }

        let net_error =
            self.replay.is_none() && matches!(self.connection, Connection::Reconnecting { .. });
        let unstable = rts_unstable_active(self.rts_unstable_ms, self.now_ms());

        self.banner_net.update(net_error, now_ms, enabled);
        self.banner_unstable.update(unstable, now_ms, enabled);
        self.banner_notice
            .update(self.notice.is_some(), now_ms, enabled);

        let animating = self.banner_net.is_animating(now_ms, enabled)
            || self.banner_unstable.is_animating(now_ms, enabled)
            || self.banner_notice.is_animating(now_ms, enabled);
        if animating {
            ctx.request_repaint();
        } else if self.notice.is_some() {
            let remaining = NOTICE_DURATION_MS
                .saturating_sub(now_ms.saturating_sub(self.notice_since_ms))
                .max(1);
            ctx.request_repaint_after(std::time::Duration::from_millis(remaining));
        }

        let p_net = self.banner_net.progress(now_ms, enabled);
        let p_unstable = self.banner_unstable.progress(now_ms, enabled);
        let p_notice = self.banner_notice.progress(now_ms, enabled);
        if p_net <= 0.001 && p_unstable <= 0.001 && p_notice <= 0.001 {
            return;
        }

        let screen = ctx.content_rect();
        let right_edge = screen.max.x - EDGE - REPORT_DRAWER_WIDTH - 10.0;
        let area_left = (right_edge - 240.0).max(screen.min.x);
        let area_w = (right_edge - area_left).max(1.0);
        let notice_text = self.notice_text_cache.clone();
        let mut close_notice = false;

        egui::Area::new(egui::Id::unique("warning-banners"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos2(area_left, 30.0))
            .show(ctx, |ui| {
                let slot_h = |p: f32| (BANNER_H + BANNER_GAP) * p.clamp(0.0, 1.0);
                let total_h = slot_h(p_net) + slot_h(p_unstable) + slot_h(p_notice);
                let _ = ui.allocate_exact_size(
                    Vec2::new(area_w, total_h.max(1.0) + 20.0),
                    Sense::hover(),
                );
                let mut y_cursor = 30.0;

                if p_net > 0.001 {
                    let clip = Rect::from_min_max(
                        pos2(right_edge - BANNER_W - 2.0, y_cursor),
                        pos2(right_edge + 2.0, y_cursor + BANNER_H * p_net),
                    );
                    let full_rect = Rect::from_min_size(
                        pos2(right_edge - BANNER_W, y_cursor),
                        Vec2::new(BANNER_W, BANNER_H),
                    );
                    paint_banner(
                        &ui.painter().with_clip_rect(clip),
                        full_rect,
                        &BannerSpec {
                            icon: BannerIcon::WifiOff,
                            accent: theme::DANGER,
                            title: "網路異常",
                            body: BannerBody::Lines(["網路連線異常", "請待稍後重試"]),
                            closable: false,
                        },
                        false,
                    );
                    y_cursor += slot_h(p_net);
                }

                if p_unstable > 0.001 {
                    let clip = Rect::from_min_max(
                        pos2(right_edge - BANNER_W - 2.0, y_cursor),
                        pos2(right_edge + 2.0, y_cursor + BANNER_H * p_unstable),
                    );
                    let full_rect = Rect::from_min_size(
                        pos2(right_edge - BANNER_W, y_cursor),
                        Vec2::new(BANNER_W, BANNER_H),
                    );
                    paint_banner(
                        &ui.painter().with_clip_rect(clip),
                        full_rect,
                        &BannerSpec {
                            icon: BannerIcon::AlertTriangle,
                            accent: theme::EEW_WARN,
                            title: "不穩定",
                            body: BannerBody::Lines(["受地震活動的影響", "觀測點可能不穩定"]),
                            closable: false,
                        },
                        false,
                    );
                    y_cursor += slot_h(p_unstable);
                }

                if p_notice > 0.001 {
                    let full_rect = Rect::from_min_size(
                        pos2(right_edge - NOTICE_W, y_cursor),
                        Vec2::new(NOTICE_W, BANNER_H),
                    );
                    let clip = Rect::from_min_max(
                        pos2(right_edge - NOTICE_W - 2.0, y_cursor),
                        pos2(right_edge + 2.0, y_cursor + BANNER_H * p_notice),
                    );
                    let mut close_hot = false;
                    if p_notice > 0.95 {
                        let _ = ui
                            .interact(
                                full_rect.intersect(clip),
                                egui::Id::unique("warning-notice-body"),
                                Sense::hover(),
                            )
                            .on_hover_text(notice_text.as_str());
                        let close_resp = ui
                            .interact(
                                banner_close_rect(full_rect),
                                egui::Id::unique("warning-notice-close"),
                                Sense::click(),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        if close_resp.clicked() {
                            close_notice = true;
                        }
                        close_hot = close_resp.hovered();
                    }
                    paint_banner(
                        &ui.painter().with_clip_rect(clip),
                        full_rect,
                        &BannerSpec {
                            icon: BannerIcon::AlertTriangle,
                            accent: theme::DANGER,
                            title: "錯誤通知",
                            body: BannerBody::Wrapped(notice_text.as_str()),
                            closable: true,
                        },
                        close_hot,
                    );
                }
            });

        if close_notice {
            self.notice = None;
        }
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
        self.update_ui_scale(ui.ctx());
        set_ui_animations(self.config.behavior.animations);
        self.pump();
        let report_anim_on = self.config.behavior.animations && self.replay.is_none();
        self.report_highlights
            .prune(clock::now_millis(), report_anim_on);
        if self.report_highlights.animating() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(16));
        }
        let now = self.now_ms();
        self.expire_shake(now);
        let signals = self.board.expire(now);
        self.handle_signals(signals);
        // 底圖填色會隨時間改變的來源（震度速報 7.5 秒退場、多場 EEW 每 2 秒輪播）直接在此追蹤。
        // 過去靠每秒 RTS 心跳順便 bump revision 才會換色（最慢晚 1 秒，且白做工重三角化描邊）；
        // 現在只在狀態真的翻轉時重算填色，並在 7.5 秒到點時精準排程一次重繪。
        let shake_on_map = self.shake_overlay_active();
        let eew_index = self.board.current_index(now);
        if shake_on_map != self.shake_overlay_on_map || eew_index != self.map_eew_index {
            self.shake_overlay_on_map = shake_on_map;
            self.map_eew_index = eew_index;
            self.revision += 1;
        }
        if shake_on_map {
            let elapsed = clock::now_millis().saturating_sub(self.shake_shown_ms);
            let remaining = SHAKE_OVERLAY_MS.saturating_sub(elapsed).max(1);
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(remaining));
        }
        self.handle_screenshot(ui.ctx());

        // 系統匣要在事件迴圈跑起來之後建立（macOS 的限制）；截圖模式短暫開窗就結束，不需要系統匣。
        if !self.tray_checked && self.screenshot.is_none() {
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

        // 關閉按鈕：依設定縮到系統匣，而不是直接結束（截圖模式例外，存完檔要直接結束）。
        if self.screenshot.is_none()
            && self.config.behavior.close_to_tray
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
        self.right_islands(&ctx);
        self.top_left(&ctx);
        self.show_settings(&ctx);
        self.bottom_left(&ctx);
        self.legend(&ctx);
        self.warning_banners(&ctx);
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
        nw: 12,
        ne: 12,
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
    let close_hover = anim_bool(
        ui.ctx(),
        close_response.id.with("hover"),
        close_response.hovered(),
        theme::ANIM_HOVER,
    );
    if close_hover > 0.01 {
        painter.rect_filled(
            close,
            CornerRadius::same(6),
            theme::fade(foreground, 0.18 * close_hover),
        );
    }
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
    let back_hover = anim_bool(
        ui.ctx(),
        back_response.id.with("hover"),
        back_response.hovered(),
        theme::ANIM_HOVER,
    );
    if back_hover > 0.01 {
        painter.rect_filled(
            back,
            CornerRadius::same(6),
            theme::fade(foreground, 0.18 * back_hover),
        );
    }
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
        theme::MUTED,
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
            theme::MUTED,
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
    painter.rect_filled(rect, CornerRadius::same(6), theme::BACKGROUND_VARIANT);
    let level = item.level.min(9);
    let capsule = Rect::from_min_size(rect.min, Vec2::new(44.0, 24.0));
    painter.rect_filled(
        capsule,
        CornerRadius::same(6),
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

/// 卡片外框（右側資訊欄內的資訊卡）。
fn card(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui)) {
    let width = ui.available_width();
    egui::Frame::new()
        .fill(theme::CARD)
        .corner_radius(theme::RADIUS_CARD)
        .inner_margin(egui::Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(width - 28.0);
            add_contents(ui);
        });
}

/// 重播中的狀態列 —— 黃底黑字，右邊是正方形停止按鈕；按下時回傳 `true`。
fn replay_pill(ui: &mut Ui) -> bool {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 40.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, theme::RADIUS_CONTROL, theme::EEW_WARN);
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
    let (hover, press) = press_amounts(
        ui.ctx(),
        stop.id,
        stop.hovered(),
        stop.is_pointer_button_down_on(),
    );
    let fill = theme::mix(
        theme::fade(theme::BLACK, 0.08),
        theme::fade(theme::BLACK, 0.16),
        hover,
    );
    let fill = theme::mix(fill, theme::fade(theme::BLACK, 0.28), press);
    ui.painter().circle_filled(stop_rect.center(), 14.0, fill);
    ui.painter().rect_filled(
        Rect::from_center_size(stop_rect.center(), Vec2::splat(9.0)),
        CornerRadius::same(2),
        theme::BLACK,
    );
    stop.on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

/// 更新已就緒的提示列 —— 點擊立即重新啟動。
fn update_pill(ui: &mut Ui, version: &str) -> Response {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 32.0), Sense::click());
    let (hover, press) = press_amounts(
        ui.ctx(),
        response.id,
        response.hovered(),
        response.is_pointer_button_down_on(),
    );
    let fill = theme::mix(theme::BOX[0].linear_multiply(0.8), theme::BOX[0], hover);
    let fill = theme::mix(fill, theme::BOX[0].linear_multiply(0.62), press);
    ui.painter().rect_filled(rect, theme::RADIUS_CONTROL, fill);
    ui.painter().text(
        pos2(rect.min.x + 16.0, rect.center().y),
        Align2::LEFT_CENTER,
        format!("更新 {version} 已就緒，點擊重啟"),
        theme::body(13.0),
        theme::BLACK,
    );
    response
}

/// 音效試聽按鈕（圓角方形）—— 左邊是自繪的播放三角形（字型沒有 ▶ 符號），右邊是文字。
fn sound_preview_button(ui: &mut Ui, text: &str) -> Response {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), theme::bold(13.0), theme::TEXT);
    let icon_w = 8.0;
    let icon_gap = 6.0;
    let (rect, response) = ui.allocate_exact_size(
        galley.size() + Vec2::new(icon_w + icon_gap + 20.0, 10.0),
        Sense::click(),
    );
    let (hover, press) = press_amounts(
        ui.ctx(),
        response.id,
        response.hovered(),
        response.is_pointer_button_down_on(),
    );
    let fill = surface_button_fill(hover, press);
    ui.painter().rect_filled(rect, theme::RADIUS_CONTROL, fill);
    let content_w = icon_w + icon_gap + galley.size().x;
    let start_x = rect.center().x - content_w * 0.5;
    let cy = rect.center().y;
    ui.painter().add(egui::Shape::convex_polygon(
        vec![
            pos2(start_x, cy - 4.5),
            pos2(start_x + icon_w, cy),
            pos2(start_x, cy + 4.5),
        ],
        theme::TEXT,
        Stroke::NONE,
    ));
    ui.painter().galley(
        pos2(
            start_x + icon_w + icon_gap,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        theme::TEXT,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// 圖示按鈕 —— 圓角方形、統一底色，懸停提亮、按住加深（與設定按鈕同一套按壓語言）。
/// 圖示本身由呼叫端用向量筆畫繪製，這裡只畫底板與互動熱區。
fn icon_button(ui: &mut Ui) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::click());
    let (hover, press) = press_amounts(
        ui.ctx(),
        response.id,
        response.hovered(),
        response.is_pointer_button_down_on(),
    );
    let fill = surface_button_fill(hover, press);
    ui.painter().rect_filled(rect, theme::RADIUS_CONTROL, fill);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// 依序試不同字級，回傳第一個塞得進 `max_width` 的字級與文字；
/// 都塞不下才用最小字級截斷並加上「…」。
fn fit_text(
    painter: &egui::Painter,
    text: &str,
    font: fn(f32) -> FontId,
    sizes: &[f32],
    max_width: f32,
) -> (String, FontId) {
    for &size in sizes {
        let candidate = font(size);
        let width = painter
            .layout_no_wrap(text.to_string(), candidate.clone(), theme::TEXT)
            .size()
            .x;
        if width <= max_width {
            return (text.to_string(), candidate);
        }
    }
    let fallback = font(sizes.last().copied().unwrap_or(12.0));
    (
        truncate_to_width(painter, text, &fallback, max_width),
        fallback,
    )
}

/// 把文字截到指定寬度，超出時以「…」結尾。
///
/// 用 `partition_point` 找最長塞得下的字元前綴並重複使用單一緩衝字串
/// （O(log n) 次排版、每次一次配置），取代原本逐字遞減、每步三次 String 配置再排版的 O(n²) 做法。
fn truncate_to_width(painter: &egui::Painter, text: &str, font: &FontId, max_width: f32) -> String {
    let full = painter
        .layout_no_wrap(text.to_string(), font.clone(), theme::TEXT)
        .size()
        .x;
    if full <= max_width {
        return text.to_string();
    }
    // 連單獨的省略號都塞不下時，維持原本回傳省略號的行為。
    let ellipsis_w = painter
        .layout_no_wrap("…".to_string(), font.clone(), theme::TEXT)
        .size()
        .x;
    if ellipsis_w > max_width {
        return "…".to_string();
    }
    // 每個字元起始的 byte 位置（開頭是 0），不含最後的 `text.len()`——完整字串已確認超寬。
    let char_starts: Vec<usize> = text.char_indices().map(|(byte, _)| byte).collect();
    let mut buf = String::with_capacity(text.len() + 3);
    let fit = char_starts.partition_point(|&start| {
        buf.clear();
        buf.push_str(&text[..start]);
        buf.push('…');
        painter
            .layout_no_wrap(buf.clone(), font.clone(), theme::TEXT)
            .size()
            .x
            <= max_width
    });
    // `char_starts[i]` 是第 i 個字元的 byte 起點（也是前 i 個字元的終點），`partition_point`
    // 回傳塞得下的候選個數 `fit`（i = 0 是純省略號候選），故最大可行索引是 `fit - 1`。
    let prefix_end = char_starts.get(fit.saturating_sub(1)).copied().unwrap_or(0);
    buf.clear();
    buf.push_str(&text[..prefix_end]);
    buf.push('…');
    buf
}

/// 測站的（縣市, 鄉鎮）顯示字串。
fn station_place(station: &Station) -> String {
    match &station.place {
        Some((county, town)) => format!("{county}{town}"),
        None => "未知測站".to_string(),
    }
}

/// 把震度速報的鄉鎮代碼表攤平成直接索引表（`0` 代表未列名），供各鄉鎮 O(1) 查詢。
///
/// 依級數 1→9 順序寫入且只填空格，避免像 `HashMap::iter().find_map` 那樣受隨機迭代順序影響。
fn shake_area_lookup_table(area: &HashMap<u8, Vec<u32>>) -> [u8; 1024] {
    let mut table = [0u8; 1024];
    for level in 1u8..=9 {
        if let Some(codes) = area.get(&level) {
            for &code in codes {
                if let Some(slot) = table.get_mut(code as usize).filter(|slot| **slot == 0) {
                    *slot = level;
                }
            }
        }
    }
    table
}

/// TREM-Lite 的 `shakeLevel`：各測站計測震度依 0.05° 網格取最強，
/// 超過 0 的部分以 1.5 次方加總再乘 1.4 取整 —— 代表整體搖晃程度（`level`）。
///
/// 用單次配置的 `Vec` 依網格整數鍵排序後合併同格最大值，取代原本每秒配置、擴充數次的
/// `HashMap`（上千次 tuple 雜湊與桶搬移），同時讓後續浮點加總順序固定可重現。
fn shake_level(points: impl Iterator<Item = (f64, f64, f32)>) -> u32 {
    const CELL: f64 = 0.05;
    let mut cells: Vec<(i32, i32, f32)> = Vec::with_capacity(512);
    for (lon, lat, intensity) in points {
        if !intensity.is_finite() {
            continue;
        }
        let key = ((lon / CELL).floor() as i32, (lat / CELL).floor() as i32);
        cells.push((key.0, key.1, intensity));
    }
    cells.sort_unstable_by_key(|c| (c.0, c.1));
    let mut sum = 0.0_f64;
    let mut index = 0;
    while index < cells.len() {
        let mut next = index + 1;
        let mut max_intensity = cells[index].2;
        while next < cells.len()
            && cells[next].0 == cells[index].0
            && cells[next].1 == cells[index].1
        {
            if cells[next].2 > max_intensity {
                max_intensity = cells[next].2;
            }
            next += 1;
        }
        if max_intensity > 0.0 {
            sum += f64::from(max_intensity).powf(1.5);
        }
        index = next;
    }
    (sum * 1.4).round() as u32
}

/// 畫簡單的 logo —— 白色圓框加上震波折線，與 assets/logo.svg 的單色標誌一致。
fn paint_logo(painter: &egui::Painter, rect: Rect) {
    let center = rect.center();
    let side = rect.width().min(rect.height());
    let radius = (side / 2.0 - 4.0).max(6.0);
    painter.circle_stroke(center, radius, Stroke::new(2.0, theme::TEXT));
    let w = radius * 1.3;
    let h = radius * 0.58;
    let points = [
        pos2(center.x - w * 0.5, center.y),
        pos2(center.x - w * 0.28, center.y),
        pos2(center.x - w * 0.14, center.y - h),
        pos2(center.x + w * 0.08, center.y + h),
        pos2(center.x + w * 0.22, center.y),
        pos2(center.x + w * 0.5, center.y),
    ];
    for pair in points.windows(2) {
        painter.line_segment([pair[0], pair[1]], Stroke::new(2.4, theme::TEXT));
    }
}

/// 角括號箭頭，以 `angle`（弧度）旋轉：`0` 向右、`FRAC_PI_2` 向下、`π` 向左、`-FRAC_PI_2` 向上。
/// 全部用線段畫，不依賴字型符號；角度連續變化時可做出平滑翻轉。
fn paint_chevron_angle(
    painter: &egui::Painter,
    center: Pos2,
    size: f32,
    angle: f32,
    color: Color32,
) {
    let s = size * 0.5;
    let (sin, cos) = angle.sin_cos();
    let rotate = |x: f32, y: f32| pos2(center.x + x * cos - y * sin, center.y + x * sin + y * cos);
    let points = [
        rotate(-s * 0.35, -s),
        rotate(s * 0.35, 0.0),
        rotate(-s * 0.35, s),
    ];
    painter.add(egui::Shape::line(points.to_vec(), Stroke::new(2.0, color)));
}

fn paint_home_icon(painter: &egui::Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.8, color);
    let top = pos2(center.x, center.y - 9.0);
    let left_eave = pos2(center.x - 9.0, center.y - 1.0);
    let right_eave = pos2(center.x + 9.0, center.y - 1.0);
    painter.line_segment([left_eave, top], stroke);
    painter.line_segment([top, right_eave], stroke);
    let body = Rect::from_min_max(
        pos2(center.x - 6.5, center.y - 2.0),
        pos2(center.x + 6.5, center.y + 8.0),
    );
    painter.rect_stroke(
        body,
        CornerRadius::same(1),
        stroke,
        egui::StrokeKind::Inside,
    );
}

/// 設定齒輪圖示：與 TREM-Lite `NavBar` 相同的 Lucide `Settings` 平滑齒形輪廓。
/// 預先把 SVG 圓弧以端點－圓心公式展開成相對中心的折線頂點（24×24 viewBox 縮放 0.88 倍，
/// 外徑約 17.6px，與房子圖示同尺寸級距），繪製時不需每幀算三角函式。
fn paint_gear_icon(painter: &egui::Painter, center: Pos2, color: Color32) {
    const OUTLINE: [(f32, f32); 73] = [
        (-2.050, -6.920),
        (-1.714, -7.866),
        (-0.972, -8.540),
        (0.000, -8.785),
        (0.973, -8.540),
        (1.715, -7.866),
        (2.050, -6.920),
        (2.211, -6.285),
        (2.564, -5.732),
        (3.072, -5.318),
        (3.685, -5.085),
        (4.340, -5.056),
        (4.971, -5.235),
        (5.956, -5.415),
        (6.909, -5.109),
        (7.605, -4.390),
        (7.880, -3.428),
        (7.669, -2.449),
        (7.022, -1.686),
        (6.552, -1.229),
        (6.249, -0.648),
        (6.145, 0.000),
        (6.249, 0.647),
        (6.552, 1.228),
        (7.022, 1.685),
        (7.669, 2.448),
        (7.880, 3.427),
        (7.605, 4.389),
        (6.909, 5.108),
        (5.956, 5.414),
        (4.971, 5.234),
        (4.340, 5.056),
        (3.685, 5.084),
        (3.072, 5.317),
        (2.564, 5.731),
        (2.211, 6.284),
        (2.050, 6.919),
        (1.715, 7.865),
        (0.973, 8.540),
        (0.000, 8.784),
        (-0.972, 8.540),
        (-1.714, 7.865),
        (-2.050, 6.919),
        (-2.210, 6.284),
        (-2.563, 5.731),
        (-3.072, 5.317),
        (-3.685, 5.084),
        (-4.340, 5.055),
        (-4.971, 5.234),
        (-5.956, 5.414),
        (-6.909, 5.108),
        (-7.605, 4.389),
        (-7.880, 3.427),
        (-7.669, 2.448),
        (-7.022, 1.685),
        (-6.552, 1.228),
        (-6.249, 0.647),
        (-6.145, 0.000),
        (-6.249, -0.648),
        (-6.552, -1.229),
        (-7.022, -1.686),
        (-7.668, -2.449),
        (-7.879, -3.427),
        (-7.604, -4.389),
        (-6.908, -5.108),
        (-5.956, -5.414),
        (-4.972, -5.235),
        (-4.341, -5.056),
        (-3.686, -5.085),
        (-3.073, -5.318),
        (-2.565, -5.732),
        (-2.212, -6.285),
        (-2.051, -6.920),
    ];
    let stroke = Stroke::new(1.8, color);
    let points: Vec<Pos2> = OUTLINE
        .iter()
        .map(|&(dx, dy)| pos2(center.x + dx, center.y + dy))
        .collect();
    painter.add(egui::Shape::closed_line(points, stroke));
    painter.circle_stroke(center, 2.64, stroke);
}

/// 畫一段圓弧（角度制，0 度朝右、順時針為正）。
fn paint_arc(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    start_deg: f32,
    end_deg: f32,
    stroke: Stroke,
) {
    let steps = ((end_deg - start_deg).abs() * radius / 12.0)
        .ceil()
        .max(8.0) as usize;
    let mut points = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let deg = start_deg + (end_deg - start_deg) * t;
        let a = deg.to_radians();
        points.push(pos2(
            center.x + radius * a.cos(),
            center.y + radius * a.sin(),
        ));
    }
    painter.add(egui::Shape::line(points, stroke));
}

/// Wi-Fi 斷線圖示（對齊 TREM-Lite `WifiOff` 的弧線與斜線，改為粗線向量筆觸）。
fn paint_wifi_off_icon(painter: &egui::Painter, center: Pos2, color: Color32) {
    let origin = pos2(center.x, center.y + 6.5);
    let arc_stroke = Stroke::new(1.8, color);
    painter.circle_filled(origin, 1.5, color);
    paint_arc(painter, origin, 5.2, -118.0, -96.0, arc_stroke);
    paint_arc(painter, origin, 5.2, -84.0, -62.0, arc_stroke);
    paint_arc(painter, origin, 9.5, -132.0, -104.0, arc_stroke);
    paint_arc(painter, origin, 9.5, -76.0, -48.0, arc_stroke);
    paint_arc(painter, origin, 13.5, -140.0, -110.0, arc_stroke);
    paint_arc(painter, origin, 13.5, -70.0, -40.0, arc_stroke);
    painter.line_segment(
        [
            pos2(center.x - 8.5, center.y - 8.5),
            pos2(center.x + 8.5, center.y + 8.5),
        ],
        Stroke::new(2.0, color),
    );
}

/// 三角形驚嘆號圖示（對齊 TREM-Lite `AlertTriangle`）。
fn paint_alert_triangle_icon(painter: &egui::Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.9, color);
    let top = pos2(center.x, center.y - 9.5);
    let right = pos2(center.x + 10.0, center.y + 8.0);
    let left = pos2(center.x - 10.0, center.y + 8.0);
    painter.line_segment([top, right], stroke);
    painter.line_segment([right, left], stroke);
    painter.line_segment([left, top], stroke);
    for vertex in [top, right, left] {
        painter.circle_filled(vertex, 0.95, color);
    }
    painter.line_segment(
        [
            pos2(center.x, center.y - 3.2),
            pos2(center.x, center.y + 1.8),
        ],
        stroke,
    );
    painter.circle_filled(pos2(center.x, center.y + 5.0), 1.05, color);
}

/// 依比例擴張 `bounds`；單點或很小的範圍至少給約 130 公里的可見範圍。
fn expand_bounds(bounds: Rect, pad: f32) -> Rect {
    let min_side = 1.2;
    let size = Vec2::new(bounds.width().max(min_side), bounds.height().max(min_side));
    Rect::from_center_size(bounds.center(), size + size * (pad * 2.0))
}

/// 設定視窗左側選單的一項（選取與懸停底色平滑淡入）。
fn settings_tab_button(ui: &mut Ui, label: &str, selected: bool) -> Response {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 36.0), Sense::click());
    let painter = ui.painter().with_clip_rect(rect);
    let hover = anim_bool(
        ui.ctx(),
        response.id.with("hover"),
        response.hovered(),
        theme::ANIM_HOVER,
    );
    let active = anim_bool(
        ui.ctx(),
        response.id.with("selected"),
        selected,
        theme::ANIM_TOGGLE,
    );
    // 選取中的分頁是比側欄亮一階的實心灰（與內容底色同階）；懸停時淡淡浮起。
    let hover_fill = theme::mix(theme::BACKGROUND, theme::PANEL, 0.5 * hover);
    let fill = theme::mix(hover_fill, theme::PANEL, active);
    painter.rect_filled(rect, theme::RADIUS_ITEM, fill);
    let font = if selected {
        theme::bold(14.0)
    } else {
        theme::body(14.0)
    };
    let shown = truncate_to_width(&painter, label, &font, (width - 20.0).max(0.0));
    painter.text(
        pos2(rect.min.x + 10.0, rect.center().y),
        Align2::LEFT_CENTER,
        shown,
        font,
        theme::mix(theme::MUTED, theme::TEXT, active),
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// 設定頁的一個分組：小標題 + 圓角卡片（不放底部小字備註，保持介面乾淨）。
fn settings_group(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui)) {
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.add_space(4.0);
        ui.label(
            RichText::new(title)
                .font(theme::bold(13.0))
                .color(theme::MUTED),
        );
    });
    ui.add_space(8.0);
    egui::Frame::new()
        .fill(theme::CARD)
        .corner_radius(theme::RADIUS_CARD)
        .inner_margin(egui::Margin::ZERO)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            add(ui);
        });
    ui.add_space(24.0);
}

/// 卡片裡的一列：最小高度 48、左右 16 上下 8；`divider` 時在底部畫分隔線。
fn settings_row(ui: &mut Ui, divider: bool, add: impl FnOnce(&mut Ui)) {
    let response = egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(16, 8))
        .show(ui, |ui| {
            let w = ui.available_width();
            ui.set_width(w);
            add(ui);
        });
    if divider {
        let rect = response.response.rect;
        ui.painter().hline(
            rect.x_range(),
            rect.max.y,
            Stroke::new(1.0, theme::fade(theme::TEXT, 0.08)),
        );
    }
}

/// 左側標籤（可帶說明）、右側控制項的一列。
fn settings_row_split(
    ui: &mut Ui,
    divider: bool,
    label: &str,
    hint: Option<&str>,
    add_control: impl FnOnce(&mut Ui),
) {
    settings_row(ui, divider, |ui| {
        let width = ui.available_width();
        // 左側文字欄寬度：先幫右側控制項預留空間，這樣列高在配置前就能算準。
        let control_reserve = (width * 0.44).clamp(90.0, 240.0);
        let text_w = (width - control_reserve - 24.0).max(80.0);
        let label_font = theme::bold(14.0);
        let hint_font = theme::body(12.5);
        let painter = ui.painter().clone();
        let label_galley =
            painter.layout_no_wrap(label.to_string(), label_font.clone(), theme::TEXT);
        let label_h = label_galley.size().y.max(18.0);
        let hint_lines: Vec<String> = hint
            .map(|text| wrap_to_width(&painter, text, &hint_font, text_w, 3))
            .unwrap_or_default();
        let hint_line_h = painter
            .layout_no_wrap("中".to_string(), hint_font.clone(), theme::FAINT)
            .size()
            .y
            .max(16.0);
        let hint_block_h = if hint_lines.is_empty() {
            0.0
        } else {
            3.0 + hint_lines.len() as f32 * hint_line_h
        };
        let content_h = (label_h + hint_block_h).max(34.0);
        let (row_rect, _) = ui.allocate_exact_size(Vec2::new(width, content_h), Sense::hover());

        // 右側控制項：限定在固定高度的子 Ui 裡右對齊，絕不占用整頁高度。
        let controls_rect = Rect::from_min_max(
            pos2(row_rect.min.x + width - control_reserve, row_rect.min.y),
            row_rect.max,
        );
        let mut controls_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(controls_rect)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        controls_ui.spacing_mut().item_spacing.x = 8.0;
        add_control(&mut controls_ui);

        let text_x = row_rect.min.x;
        let top_y = row_rect.center().y - (label_h + hint_block_h) * 0.5;
        let label_shown = truncate_to_width(&painter, label, &label_font, text_w);
        painter.text(
            pos2(text_x, top_y + label_h * 0.5),
            Align2::LEFT_CENTER,
            label_shown,
            label_font,
            theme::TEXT,
        );
        for (index, line) in hint_lines.iter().enumerate() {
            let y = top_y + label_h + 3.0 + (index as f32 + 0.5) * hint_line_h;
            painter.text(
                pos2(text_x, y),
                Align2::LEFT_CENTER,
                line.as_str(),
                hint_font.clone(),
                theme::FAINT,
            );
        }
    });
}

/// 把一段文字依像素寬度折行（中文字寬不一，用 galley 實測最準，最多 `max_lines` 行）。
fn wrap_to_width(
    painter: &egui::Painter,
    text: &str,
    font: &FontId,
    max_width: f32,
    max_lines: usize,
) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        let mut candidate = current.clone();
        candidate.push(ch);
        let w = painter
            .layout_no_wrap(candidate.clone(), font.clone(), theme::FAINT)
            .size()
            .x;
        if w > max_width && !current.is_empty() {
            lines.push(std::mem::take(&mut current));
            current.push(ch);
            if lines.len() >= max_lines {
                break;
            }
        } else {
            current = candidate;
        }
    }
    if !current.is_empty() && lines.len() < max_lines {
        lines.push(current);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

/// 開關（42×24）—— 關閉是比卡片亮一階的實心灰、開啟是波前藍，撥桿與底色平滑滑動。
/// `salt` 是穩定的動畫識別（用設定鍵名），列增減時不會把別顆開關的動畫帶過來。
fn setting_switch(ui: &mut Ui, salt: &str, value: &mut bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(42.0, 24.0), Sense::click());
    let changed = response.clicked();
    if changed {
        *value = !*value;
    }
    let on = *value;
    let ctx = ui.ctx();
    let knob = anim_bool(
        ctx,
        egui::Id::unique(("setting-switch", salt)),
        on,
        theme::ANIM_TOGGLE,
    );
    let hover = anim_bool(
        ctx,
        egui::Id::unique(("setting-switch-hover", salt)),
        response.hovered(),
        theme::ANIM_HOVER,
    );
    let painter = ui.painter();
    let off = theme::mix(theme::SURFACE, theme::TEXT, 0.10 * hover);
    let track = theme::mix(off, theme::WAVE_P, knob);
    painter.rect_filled(rect, CornerRadius::same(12), track);
    let knob_x = rect.min.x + 3.0 + knob * (rect.width() - 6.0 - 18.0);
    painter.circle_filled(pos2(knob_x + 9.0, rect.center().y), 9.0, theme::TEXT);
    let _ = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    changed
}

/// 設定頁的按鈕（可停用、可為危險樣式）；自繪以支援平滑的懸停與按下回饋。
///
/// 實心灰底、無描邊：與主畫面的動作按鈕同一套混色（懸停變亮、按下變暗）。
fn setting_button_enabled(ui: &mut Ui, text: &str, danger: bool, enabled: bool) -> Response {
    let text_color = if danger { theme::DANGER } else { theme::TEXT };

    // 與原本 egui::Button 相同的尺寸：文字加左右各 8px 內距、最小高度 30px。
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), theme::body(13.5), text_color);
    let size = Vec2::new(galley.size().x + 16.0, 30.0);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    let (hover, press) = press_amounts(
        ui.ctx(),
        response.id,
        enabled && response.hovered(),
        enabled && response.is_pointer_button_down_on(),
    );
    let mut painter = ui.painter().with_clip_rect(rect);
    if !enabled {
        painter.multiply_opacity(ui.visuals().disabled_alpha());
    }
    let fill = surface_button_fill(hover, press);
    painter.rect_filled(rect, theme::RADIUS_CONTROL, fill);
    painter.galley(rect.center() - galley.size() / 2.0, galley, text_color);
    if enabled && response.hovered() {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

/// 設定頁的一般按鈕。
fn setting_button(ui: &mut Ui, text: &str, danger: bool) -> Response {
    setting_button_enabled(ui, text, danger, true)
}

/// 設定頁的文字連結按鈕（波前藍，與主畫面的選取框同色系）。
fn setting_link_button(ui: &mut Ui, text: &str) -> Response {
    let font = theme::bold(13.0);
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), font, theme::WAVE_P);
    let size = galley.size() + Vec2::new(8.0, 6.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let hover = anim_bool(
        ui.ctx(),
        response.id.with("hover"),
        response.hovered(),
        theme::ANIM_HOVER,
    );
    let color = theme::mix(theme::WAVE_P, theme::TEXT, 0.35 * hover);
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), theme::bold(13.0), color);
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, color);
    if hover > 0.01 {
        ui.painter().hline(
            rect.x_range(),
            rect.max.y - 3.0,
            Stroke::new(1.0, theme::fade(color, hover)),
        );
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// 「無地震時顯示」下拉選項文字。
fn idle_map_label(value: IdleMap) -> &'static str {
    match value {
        IdleMap::Report => "地震報告",
        IdleMap::Rts => "即時測站（RTS）",
    }
}

/// 「無地震時顯示」下拉選單 —— 外觀、高度（34px）與箭頭對齊上面的「測站」欄位。
fn setting_select_idle(ui: &mut Ui, value: &mut IdleMap) -> bool {
    let options = [
        (IdleMap::Report, idle_map_label(IdleMap::Report).to_string()),
        (IdleMap::Rts, idle_map_label(IdleMap::Rts).to_string()),
    ];
    setting_dropdown(
        ui,
        egui::Id::unique("settings-idle-map-popup"),
        216.0,
        &options,
        value,
    )
}

/// 「地形暈渲」選項文字。
fn hillshade_label(value: HillshadeLevel) -> &'static str {
    match value {
        HillshadeLevel::Off => "關閉",
        HillshadeLevel::Normal => "標準",
        HillshadeLevel::Strong => "明顯",
    }
}

/// 「地形暈渲」的貼圖強度倍率（0.0 代表關閉、不載入貼圖）。
fn hillshade_strength(value: HillshadeLevel) -> f32 {
    match value {
        HillshadeLevel::Off => 0.0,
        HillshadeLevel::Normal => 0.62,
        HillshadeLevel::Strong => 1.0,
    }
}

/// 「地形暈渲」下拉選單 —— 寬度與上面的「無地震時顯示」對齊。
fn setting_select_hillshade(ui: &mut Ui, value: &mut HillshadeLevel) -> bool {
    let options = [
        (
            HillshadeLevel::Off,
            hillshade_label(HillshadeLevel::Off).to_string(),
        ),
        (
            HillshadeLevel::Normal,
            hillshade_label(HillshadeLevel::Normal).to_string(),
        ),
        (
            HillshadeLevel::Strong,
            hillshade_label(HillshadeLevel::Strong).to_string(),
        ),
    ];
    setting_dropdown(
        ui,
        egui::Id::unique("settings-hillshade-popup"),
        216.0,
        &options,
        value,
    )
}

/// 更新版本選項文字（最新版加上標記）。
fn version_option_label(version: &str, latest: bool) -> String {
    if latest {
        format!("v{version}（最新）")
    } else {
        format!("v{version}")
    }
}

/// 設定頁的下拉欄位 —— 34px 高、自繪箭頭與選單，選項為（值, 顯示文字）。
/// 回傳是否變更了選取值。
fn setting_dropdown<T: Clone + PartialEq>(
    ui: &mut Ui,
    popup_id: egui::Id,
    width: f32,
    options: &[(T, String)],
    value: &mut T,
) -> bool {
    let mut changed = false;
    let is_open = egui::Popup::is_id_open(ui.ctx(), popup_id);

    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 34.0), Sense::click());
    let open_t = anim_bool(
        ui.ctx(),
        response.id.with("open"),
        is_open,
        theme::ANIM_TOGGLE,
    );
    let hover = anim_bool(
        ui.ctx(),
        response.id.with("hover"),
        response.hovered(),
        theme::ANIM_HOVER,
    );
    // 欄位是凹進卡片裡的深灰（`BACKGROUND`），懸停／展開時亮一階（`PANEL`），無描邊。
    let fill = theme::mix(theme::BACKGROUND, theme::PANEL, hover.max(open_t));
    let painter = ui.painter();
    painter.rect_filled(rect, theme::RADIUS_CONTROL, fill);
    let font = theme::body(13.5);
    let label = options
        .iter()
        .find(|entry| entry.0 == *value)
        .map(|entry| entry.1.as_str())
        .unwrap_or("");
    let shown = truncate_to_width(painter, label, &font, width - 42.0);
    painter.text(
        pos2(rect.min.x + 10.0, rect.center().y),
        Align2::LEFT_CENTER,
        shown,
        font,
        theme::TEXT,
    );
    // 收合時箭頭向下（FRAC_PI_2）、展開時向上（-FRAC_PI_2），切換時平滑旋轉。
    paint_chevron_angle(
        painter,
        pos2(rect.max.x - 16.0, rect.center().y),
        9.0,
        std::f32::consts::FRAC_PI_2 * (1.0 - open_t * 2.0),
        theme::MUTED,
    );
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);

    let frame = egui::Frame::popup(ui.style())
        .fill(theme::SURFACE)
        .corner_radius(theme::RADIUS_CONTROL)
        .inner_margin(egui::Margin::symmetric(4, 6));
    egui::Popup::menu(&response)
        .id(popup_id)
        .width(width)
        .gap(4.0)
        .frame(frame)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
        .show(|ui| {
            for (option, label) in options {
                let selected = *option == *value;
                let row_w = ui.available_width().max(width - 10.0);
                let (row, mut resp) =
                    ui.allocate_exact_size(Vec2::new(row_w, 32.0), Sense::click());
                let row_hover = anim_bool(
                    ui.ctx(),
                    resp.id.with("hover"),
                    resp.hovered(),
                    theme::ANIM_HOVER,
                );
                let bg = if selected {
                    theme::fade(theme::TEXT, 0.11)
                } else {
                    theme::mix(
                        Color32::TRANSPARENT,
                        theme::fade(theme::TEXT, 0.055),
                        row_hover,
                    )
                };
                if bg.a() > 0 {
                    ui.painter().rect_filled(
                        row.shrink2(Vec2::new(0.0, 1.0)),
                        CornerRadius::same(6),
                        bg,
                    );
                }
                ui.painter().text(
                    pos2(row.min.x + 10.0, row.center().y),
                    Align2::LEFT_CENTER,
                    label,
                    if selected {
                        theme::bold(13.5)
                    } else {
                        theme::body(13.5)
                    },
                    theme::TEXT,
                );
                if resp.clicked() {
                    if *value != *option {
                        *value = (*option).clone();
                        changed = true;
                    }
                    resp.set_close();
                }
                let _ = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            }
        });
    changed
}

/// 我的測站的級聯選單按鈕（外觀像下拉欄位：凹進卡片的深灰，無描邊）。
fn station_field_button(ui: &mut Ui, text: &str, open: bool) -> Response {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), theme::body(13.5), theme::TEXT);
    let width = (galley.size().x + 54.0).clamp(200.0, 320.0);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 34.0), Sense::click());
    let open_t = anim_bool(ui.ctx(), response.id.with("open"), open, theme::ANIM_TOGGLE);
    let hover = anim_bool(
        ui.ctx(),
        response.id.with("hover"),
        response.hovered(),
        theme::ANIM_HOVER,
    );
    let fill = theme::mix(theme::BACKGROUND, theme::PANEL, hover.max(open_t));
    let painter = ui.painter();
    painter.rect_filled(rect, theme::RADIUS_CONTROL, fill);
    let shown = truncate_to_width(painter, text, &theme::body(13.5), (width - 42.0).max(20.0));
    painter.text(
        pos2(rect.min.x + 10.0, rect.center().y),
        Align2::LEFT_CENTER,
        shown,
        theme::body(13.5),
        theme::TEXT,
    );
    paint_chevron_angle(
        painter,
        pos2(rect.max.x - 16.0, rect.center().y),
        9.0,
        std::f32::consts::FRAC_PI_2 * (1.0 - open_t * 2.0),
        theme::MUTED,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// 級聯選單的一欄：凹進卡片的深灰底 + 標題 + 明顯捲軸，全部限制在 `rect` 內。
fn picker_list_column(
    ui: &mut Ui,
    id: &'static str,
    rect: Rect,
    title: &str,
    add: impl FnOnce(&mut Ui),
) {
    let painter = ui.painter();
    painter.rect_filled(rect, theme::RADIUS_INNER, theme::BACKGROUND);
    painter.text(
        pos2(rect.min.x + 12.0, rect.min.y + 15.0),
        Align2::LEFT_CENTER,
        title,
        theme::bold(12.0),
        theme::MUTED,
    );
    painter.hline(
        (rect.min.x + 1.0)..=(rect.max.x - 1.0),
        rect.min.y + 30.0,
        Stroke::new(1.0, theme::fade(theme::TEXT, 0.08)),
    );

    let list_rect = Rect::from_min_max(
        pos2(rect.min.x, rect.min.y + 30.0),
        pos2(rect.max.x, rect.max.y - 2.0),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(list_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    let mut style = egui::style::ScrollStyle::floating();
    style.floating = false;
    style.bar_width = 6.0;
    style.dormant_handle_opacity = 0.4;
    style.active_handle_opacity = 0.65;
    style.interact_handle_opacity = 0.9;
    child.spacing_mut().scroll = style;
    child.spacing_mut().item_spacing = Vec2::new(0.0, 2.0);
    ScrollArea::vertical()
        .id_salt(id)
        .max_height(list_rect.height())
        .auto_shrink([false, false])
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
        .show(&mut child, |ui| {
            let w = (list_rect.width() - 14.0).max(40.0);
            ui.set_width(w);
            ui.add_space(3.0);
            add(ui);
            ui.add_space(3.0);
        });
}

fn picker_hint(ui: &mut Ui, text: &str) {
    ui.add_space(14.0);
    let hint_w = (ui.available_width() - 12.0).max(40.0);
    ui.add_sized(
        Vec2::new(hint_w, 40.0),
        egui::Label::new(
            RichText::new(text)
                .font(theme::body(12.0))
                .color(theme::FAINT),
        )
        .wrap(),
    );
}

/// 級聯選單的一列：`open` 為目前瀏覽路徑（淡色底＋粗體），`current` 為已選定值（右側藍點標記）。
fn picker_item(
    ui: &mut Ui,
    text: &str,
    open: bool,
    current: bool,
    trailing: Option<&str>,
    scroll_to: bool,
) -> bool {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 32.0), Sense::click());
    if scroll_to {
        response.scroll_to_me(Some(egui::Align::Center));
    }
    let anim_id = ui.make_persistent_id(("picker-item", text));
    let hover = anim_bool(
        ui.ctx(),
        anim_id.with("hover"),
        response.hovered(),
        theme::ANIM_HOVER,
    );
    let open_t = anim_bool(ui.ctx(), anim_id.with("open"), open, theme::ANIM_TOGGLE);
    let painter = ui.painter();
    let bg = Rect::from_min_max(
        pos2(rect.min.x + 2.0, rect.min.y + 1.0),
        pos2(rect.max.x - 2.0, rect.max.y - 1.0),
    );
    let bg_fill = theme::mix(
        theme::mix(Color32::TRANSPARENT, theme::fade(theme::TEXT, 0.055), hover),
        theme::fade(theme::TEXT, 0.11),
        open_t,
    );
    if bg_fill.a() > 0 {
        painter.rect_filled(bg, CornerRadius::same(6), bg_fill);
    }
    let font = if open || current {
        theme::bold(13.5)
    } else {
        theme::body(13.5)
    };
    let mut right = bg.max.x - 8.0;
    if current {
        painter.circle_filled(pos2(right - 3.0, rect.center().y), 3.0, theme::WAVE_P);
        right -= 12.0;
    }
    if let Some(trailing) = trailing {
        let trailing_font = theme::body(11.0);
        let tw = painter
            .layout_no_wrap(trailing.to_string(), trailing_font.clone(), theme::FAINT)
            .size()
            .x;
        painter.text(
            pos2(right, rect.center().y),
            Align2::RIGHT_CENTER,
            trailing,
            trailing_font,
            theme::FAINT,
        );
        right -= tw + 6.0;
    }
    let shown = truncate_to_width(painter, text, &font, (right - bg.min.x - 10.0).max(0.0));
    painter.text(
        pos2(bg.min.x + 10.0, rect.center().y),
        Align2::LEFT_CENTER,
        shown,
        font,
        theme::TEXT,
    );
    let clicked = response.clicked();
    let _ = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    clicked
}

/// 音效頁的一列：標籤、試聽按鈕與開關。
fn audio_row(
    ui: &mut Ui,
    divider: bool,
    label: &str,
    hint: Option<&str>,
    audio: &Audio,
    value: &mut bool,
    clip: Clip,
) -> bool {
    let mut changed = false;
    let mut preview = false;
    settings_row_split(ui, divider, label, hint, |ui| {
        if setting_switch(ui, label, value) {
            changed = true;
        }
        if sound_preview_button(ui, "試聽").clicked() {
            preview = true;
        }
    });
    if preview {
        audio.play(clip);
    }
    changed
}

/// 從報告 `loc` 取出「位於」後面的簡短震央地名（概念同 TREM-Lite `extractLocation`）。
///
/// 例如 `"臺東縣政府東北方 24.8 公里 (位於臺東縣近海)"` → `"臺東縣近海"`。
/// 同時相容全形括號 `（位於…）` 與冒號 `位於:xxx`／`位於：xxx`；
/// 找不到「位於」時退回 `loc` 第一個空白或右括號前的文字。
fn short_location(loc: &str) -> String {
    let raw = match loc.find("位於") {
        Some(idx) => &loc[idx + "位於".len()..],
        None => loc,
    };
    let raw = raw.trim_start_matches(|c: char| c.is_whitespace() || c == ':' || c == '：');
    let end = raw
        .find(|c: char| c.is_whitespace() || c == ')' || c == '）')
        .unwrap_or(raw.len());
    let short = raw[..end].trim();
    if short.is_empty() {
        loc.trim().to_string()
    } else {
        short.to_string()
    }
}

/// 是否為有編號的顯著有感地震報告（對齊 TREM-Lite `magnitudeStyle` 與舊版 `report.js` 的判斷）。
///
/// 報告 `id` 第一段是「民國年 3 碼＋當年序號 3 碼」（如 `115084-2026-1231-054119` 的第一段 `115084`），
/// 未編號的小區域報告第一段為 `115000`；TREM-Lite 以第一段是否包含 `"000"` 區分
/// （三位數序號中只有 `000` 會含連續三個零，`001`、`010`、`100` 皆不會誤判）。
/// 額外要求第一段非空，避免空 `id` 被當成有編號。
fn is_numbered_report(id: &str) -> bool {
    let head = id.split_once('-').map_or(id, |(head, _)| head);
    !head.is_empty() && !head.contains("000")
}

/// 右緣地震報告島的一列：最新一筆用稍大的卡片（featured），其餘用標準卡，
/// 兩者共用同一套欄位位置（左上地名、右上時間、下方規模與深度）。
/// 平時整張卡片都可點（不疊 hover 按鈕，避免誤觸報告／重播）；
/// 被選取顯示在地圖上的卡片下方會多出「報告／重播」動作列。
fn report_drawer_item(
    ui: &mut Ui,
    item: &ReportListItem,
    featured: bool,
    selected: bool,
    replaying: bool,
    now: u64,
    fx: ReportCardFx,
) -> Option<ReportRowAction> {
    let level = item.int.or(item.trem).unwrap_or(0).min(9);
    let width = ui.available_width();
    let body_h = if featured {
        REPORT_CARD_FEATURED_H
    } else {
        REPORT_CARD_STD_H
    };
    // 選取動作列高度與新卡展開高度在 150ms 內平滑變化；由佈局游標自然推擠下方卡片，
    // 任何時刻卡片之間都保持固定間距、絕不重疊。
    let card_id = ui.make_persistent_id(("report-card", &item.id));
    let footer_open = anim_bool(ui.ctx(), card_id.with("footer"), selected, theme::ANIM_CARD);
    let appear = fx.appear.clamp(0.0, 1.0);
    let alloc_h = (body_h * appear + REPORT_CARD_FOOTER_H * footer_open).max(0.5);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, alloc_h), Sense::hover());
    // 展開清單捲出可視範圍的卡只推進佈局游標（維持捲動總高度與下方卡位置），
    // 不再註冊互動熱區、配置字串或產生繪製網格。
    if !rect.intersects(ui.painter().clip_rect()) {
        return None;
    }
    let response = ui
        .interact(rect, card_id, Sense::click())
        .on_hover_text(item.loc.as_str());
    let body = Rect::from_min_size(rect.min, Vec2::new(width, body_h));
    let painter = ui.painter().with_clip_rect(rect);
    let radius = CornerRadius::same(10);
    let selected_t = anim_bool(
        ui.ctx(),
        card_id.with("selected"),
        selected,
        theme::ANIM_CARD,
    );
    let hover_t = anim_bool(
        ui.ctx(),
        card_id.with("hover"),
        response.hovered(),
        theme::ANIM_CARD,
    );
    let press_t = anim_bool(
        ui.ctx(),
        card_id.with("press"),
        response.is_pointer_button_down_on(),
        theme::ANIM_PRESS,
    );
    let fill = theme::mix(theme::CARD, theme::CARD_HOVER, hover_t * (1.0 - selected_t));
    let fill = theme::mix(fill, theme::CARD_SELECTED, selected_t);
    let hl = fx.highlight.clamp(0.0, 1.0);
    let fill = if hl > 0.0 {
        theme::mix(fill, theme::EEW_WARN, 0.13 * hl)
    } else {
        fill
    };
    // 按住卡片本體時輕微加深回饋（沿用按鈕 60ms 曲線，並受「介面動畫」開關控制）。
    let fill = theme::mix(fill, theme::DETAIL, 0.28 * press_t);
    painter.rect_filled(rect, radius, fill);
    // 平時無描邊（靠底色深淺區分），選取時淡入藍色外框、重播中閃黃框；新報告淡入暖黃內框。
    // 外框寬度固定 1.5px 只過渡顏色，避免切換選取時邊框一邊變色一邊變粗。
    let idle_border = Color32::TRANSPARENT;
    let border = if replaying {
        if (now / 700).is_multiple_of(2) {
            Stroke::new(1.5, theme::EEW_WARN)
        } else {
            Stroke::new(1.5, idle_border)
        }
    } else {
        Stroke::new(1.5, theme::mix(idle_border, theme::WAVE_P, selected_t))
    };
    let border = if hl > 0.0 && !replaying {
        Stroke::new(
            border.width.max(1.5),
            theme::mix(border.color, theme::EEW_WARN, (0.85 * hl).clamp(0.0, 1.0)),
        )
    } else {
        border
    };
    painter.rect_stroke(rect, radius, border, egui::StrokeKind::Inside);

    let (badge_side, badge_radius, badge_font, loc_sizes, time_size, mag_size, depth_size): (
        f32,
        u8,
        f32,
        &[f32],
        f32,
        f32,
        f32,
    ) = if featured {
        (
            58.0,
            13,
            32.0,
            &[19.0, 18.0, 17.0, 16.0, 15.0, 14.0],
            12.0,
            22.0,
            13.0,
        )
    } else {
        (
            46.0,
            10,
            23.0,
            &[15.5, 15.0, 14.5, 14.0, 13.0, 12.0],
            11.5,
            16.0,
            11.5,
        )
    };

    let badge = Rect::from_center_size(
        pos2(body.min.x + 12.0 + badge_side / 2.0, body.center().y),
        Vec2::splat(badge_side),
    );
    painter.rect_filled(
        badge,
        CornerRadius::same(badge_radius),
        theme::INTENSITY[level as usize],
    );
    painter.text(
        badge.center(),
        Align2::CENTER_CENTER,
        theme::intensity_label(level),
        theme::bold(badge_font),
        theme::intensity_text_color(level),
    );

    let left = badge.max.x + if featured { 13.0 } else { 11.0 };
    let right = body.max.x - 12.0;
    let content_w = (right - left).max(0.0);
    let row1_y = body.center().y - if featured { 14.0 } else { 12.0 };
    let row2_y = body.center().y + if featured { 16.0 } else { 14.0 };

    // 第一行：左邊簡短震央地名（位於…），右邊時間。
    let time_text = clock::format_short(item.time);
    let time_font = theme::body(time_size);
    let time_w = painter
        .layout_no_wrap(time_text.clone(), time_font.clone(), theme::MUTED)
        .size()
        .x;
    painter.text(
        pos2(right, row1_y),
        Align2::RIGHT_CENTER,
        time_text,
        time_font,
        theme::MUTED,
    );

    let loc_short = short_location(&item.loc);
    let (loc, loc_font) = fit_text(
        &painter,
        &loc_short,
        theme::bold,
        loc_sizes,
        (content_w - time_w - 10.0).max(0.0),
    );
    painter.text(
        pos2(left, row1_y),
        Align2::LEFT_CENTER,
        loc,
        loc_font,
        theme::TEXT,
    );

    // 第二行：左邊規模 M 與深度，依序排開。
    // 有編號（顯著有感）報告的規模用 TREM-Lite `--warning` 暖黃色，無編號維持白色。
    let mag_color = if is_numbered_report(&item.id) {
        theme::WARNING
    } else {
        theme::TEXT
    };
    let mag_font = theme::bold(mag_size);
    let mag_text = format!("M{:.1}", item.mag);
    let mag_w = painter
        .layout_no_wrap(mag_text.clone(), mag_font.clone(), mag_color)
        .size()
        .x;
    painter.text(
        pos2(left, row2_y),
        Align2::LEFT_CENTER,
        mag_text,
        mag_font,
        mag_color,
    );

    let depth_gap = if featured { 12.0 } else { 10.0 };
    let depth_min = (depth_size - 1.5).max(10.0);
    let (depth, depth_font) = fit_text(
        &painter,
        &format!("深度 {:.1} km", item.depth),
        theme::body,
        &[depth_size, depth_size - 0.75, depth_min],
        (content_w - mag_w - depth_gap).max(0.0),
    );
    painter.text(
        pos2(left + mag_w + depth_gap, row2_y),
        Align2::LEFT_CENTER,
        depth,
        depth_font,
        theme::MUTED,
    );

    let mut action: Option<ReportRowAction> = None;
    if selected && footer_open > 0.01 {
        painter.hline(
            (body.min.x + 1.0)..=(body.max.x - 1.0),
            body.max.y,
            Stroke::new(1.0, theme::fade(theme::TEXT, 0.08)),
        );
        let labels: [(&str, ReportRowAction); 2] = [
            ("報告", ReportRowAction::Web),
            (
                if replaying { "停止重播" } else { "重播" },
                ReportRowAction::Replay,
            ),
        ];
        let btn_h = 26.0;
        let gap = 8.0;
        let pad = 12.0;
        let total_w = (body.width() - pad * 2.0).max(0.0);
        let btn_w = ((total_w - gap) / 2.0).max(0.0);
        let y = body.max.y + (REPORT_CARD_FOOTER_H - btn_h) * 0.5;
        for (index, (label, kind)) in labels.iter().enumerate() {
            let x = body.min.x + pad + index as f32 * (btn_w + gap);
            let btn_rect = Rect::from_min_size(pos2(x, y), Vec2::new(btn_w, btn_h));
            let btn_id = ui.make_persistent_id(("report-action", &item.id, index));
            // 動作列完全展開後才開放點擊，避免過渡期點到被裁切的一半按鈕。
            let btn_resp = if footer_open > 0.95 {
                Some(ui.interact(btn_rect, btn_id, Sense::click()))
            } else {
                None
            };
            let (btn_hover, btn_press, clicked) =
                btn_resp.as_ref().map_or((0.0, 0.0, false), |resp| {
                    let (hover, press) = press_amounts(
                        ui.ctx(),
                        btn_id,
                        resp.hovered(),
                        resp.is_pointer_button_down_on(),
                    );
                    (hover, press, resp.clicked())
                });
            let btn_fill = surface_button_fill(btn_hover, btn_press);
            painter.rect_filled(btn_rect, CornerRadius::same(6), btn_fill);
            painter.text(
                btn_rect.center(),
                Align2::CENTER_CENTER,
                *label,
                theme::body(12.5),
                theme::TEXT,
            );
            if clicked {
                action = Some(*kind);
            }
            if let Some(resp) = btn_resp {
                let _ = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            }
        }
    }

    if action.is_none() && response.clicked() {
        action = Some(ReportRowAction::Map);
    }
    if action.is_none() {
        let _ = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    action
}

/// 資訊卡標題（`eew_header`）高度：有預警時 `pad*3 + 標題 18 + EEW_BODY_HEIGHT`，無預警時只留標題列。
fn eew_header_height(has_current: bool) -> f32 {
    if has_current {
        EEW_BODY_HEIGHT + 42.0
    } else {
        34.0
    }
}

/// 以 10% 步距調整介面縮放並收斂在合法範圍內（消除浮點誤差，避免累積出 1.2000001 這類值）。
fn step_ui_scale(current: f32, direction: i32) -> f32 {
    let base = sanitize_ui_scale(current);
    let next = ((base + direction as f32 * 0.1) * 10.0).round() / 10.0;
    sanitize_ui_scale(next)
}

/// 報告卡總高度（含選取時展開的按鈕列）。
fn report_card_height(featured: bool, selected: bool) -> f32 {
    let body_h = if featured {
        REPORT_CARD_FEATURED_H
    } else {
        REPORT_CARD_STD_H
    };
    body_h + if selected { REPORT_CARD_FOOTER_H } else { 0.0 }
}

const OBS_ROW_H: f32 = 24.0;
const OBS_ROW_GAP: f32 = 4.0;
const OBS_ROW_STRIDE: f32 = OBS_ROW_H + OBS_ROW_GAP;
const OBS_MAX_ROWS: usize = 5;
/// 「最大觀測震度」區段非列表部分高度上限：外層上下 margin 各 4（8）＋ 標題約 17 ＋ 間距 4 ＋
/// 內框 margin 上 6 下 4（10）＝ 39px，另加 2px 字體度量安全餘量。
const OBS_SECTION_CHROME_H: f32 = 41.0;

/// 指定筆數下、最多 5 整列的列表高度上限。
fn observed_list_height_cap(count: usize) -> f32 {
    let rows = count.min(OBS_MAX_ROWS) as f32;
    (rows * OBS_ROW_STRIDE - OBS_ROW_GAP).max(0.0)
}

/// 依上方事件卡總預算計算「最大觀測震度」捲動列表高度（最多 5 整列、整列向下取整）。
///
/// `before_h` 是列表之前所有固定卡片與 `eew_header` 的高度，`after_h` 是從 `eew_card`
/// 底部到最後一張後續事件卡底部的高度（含彼此間距）。若連區段標題與 1 整列都放不下，
/// 回傳 `0.0`（不畫此區段），把空間留給地震報告卡。
fn observed_list_budget(top_budget: f32, before_h: f32, after_h: f32, count: usize) -> f32 {
    if count == 0 {
        return 0.0;
    }
    let avail = top_budget - before_h - after_h - OBS_SECTION_CHROME_H;
    if avail < OBS_ROW_H {
        return 0.0;
    }
    let fit_rows = ((avail + OBS_ROW_GAP) / OBS_ROW_STRIDE).floor().max(0.0) as usize;
    let rows = fit_rows.min(count.min(OBS_MAX_ROWS));
    (rows as f32 * OBS_ROW_STRIDE - OBS_ROW_GAP).max(0.0)
}

/// 右欄垂直槽位切分（純幾何函式，供 `right_islands` 與單元測試共用）。
///
/// 回傳 `(top_max_h, bar_top, station_top, body_top, body_bottom)`：
/// - `top_max_h` 是上方事件卡群的高度上限，已先扣掉 `min_body_h`（前 3 張報告卡所需高度），
///   讓「最大觀測震度」在空間不夠時縮自己的捲動列表，不擠壓報告卡。
/// - `bar_top` 緊接上方事件卡實際下緣。
/// - `preview_h` 為 `None`（展開清單）時，報告區拿滿剩餘空間、測站島貼齊右欄底部；
///   為 `Some(h)`（收合預覽）時，報告區高度取 `min(h, 可用空間)`，測站島緊接在報告區下方
///   （空間足夠時與報告區只隔一個 `COLUMN_GAP`），剩餘空白留在測站島下方。
fn right_column_slots(
    rect_top: f32,
    rect_bottom: f32,
    station_h: f32,
    top_used: f32,
    min_body_h: f32,
    preview_h: Option<f32>,
) -> (f32, f32, f32, f32, f32) {
    let pinned_station_top = (rect_bottom - station_h).max(rect_top);
    let top_max_h =
        (pinned_station_top - rect_top - REPORT_BAR_H - 3.0 * COLUMN_GAP - min_body_h).max(0.0);
    let top_slot_h = top_used.clamp(0.0, top_max_h);
    let max_bar_top = (pinned_station_top - COLUMN_GAP - REPORT_BAR_H).max(rect_top);
    let bar_top = (rect_top + top_slot_h + COLUMN_GAP).clamp(rect_top, max_bar_top);
    let body_top = (bar_top + REPORT_BAR_H + COLUMN_GAP).min(pinned_station_top);
    let max_body_bottom = (pinned_station_top - COLUMN_GAP).max(body_top);
    let (body_bottom, station_top) = match preview_h {
        Some(h) => {
            let body_h = h.max(0.0).min(max_body_bottom - body_top);
            let bottom = body_top + body_h;
            (bottom, (bottom + COLUMN_GAP).min(pinned_station_top))
        }
        None => (max_body_bottom, pinned_station_top),
    };
    (top_max_h, bar_top, station_top, body_top, body_bottom)
}

/// 震度速報是否已超過保留時間（TREM-Lite `EXPIRY_TIME` 600 秒）。
fn shake_expired(now_ms: u64, shake_id: u64) -> bool {
    now_ms.saturating_sub(shake_id) > SHAKE_EXPIRY_MS
}

/// 震度速報的地圖覆蓋是否仍在有效期內（收到後 7.5 秒）。
fn shake_overlay_live(real_now_ms: u64, shown_ms: u64) -> bool {
    real_now_ms.saturating_sub(shown_ms) < SHAKE_OVERLAY_MS
}

/// 時間驅動的進退場狀態（0–1 線性）：支援半途反轉連續、關閉動畫立即到終值，
/// 不用 egui `animate_bool` 是因為它第一次見到新 id 會直接跳到終值（無法從 0 淡入）。
#[derive(Debug, Clone, Default)]
struct BannerSlot {
    active: bool,
    since_ms: u64,
    value: f32,
}

impl BannerSlot {
    fn update(&mut self, active: bool, now_ms: u64, enabled: bool) {
        if !enabled {
            self.active = active;
            self.since_ms = now_ms;
            self.value = if active { 1.0 } else { 0.0 };
            return;
        }
        if active != self.active {
            let prev_value = self.progress(now_ms, true);
            self.active = active;
            self.since_ms = now_ms;
            self.value = prev_value;
        }
    }

    fn progress(&self, now_ms: u64, enabled: bool) -> f32 {
        if !enabled {
            return if self.active { 1.0 } else { 0.0 };
        }
        let t =
            (now_ms.saturating_sub(self.since_ms) as f32 / BANNER_FADE_MS as f32).clamp(0.0, 1.0);
        if self.active {
            self.value + (1.0 - self.value) * t
        } else {
            self.value * (1.0 - t)
        }
    }

    fn is_animating(&self, now_ms: u64, enabled: bool) -> bool {
        enabled && now_ms.saturating_sub(self.since_ms) < BANNER_FADE_MS
    }
}

/// 顏色平滑過渡（150ms，`cubic_out`），用於預警標題底色切換。
#[derive(Debug, Clone, Copy)]
struct ColorTransition {
    from: Color32,
    to: Color32,
    since_ms: u64,
}

impl ColorTransition {
    fn new(initial: Color32) -> Self {
        Self {
            from: initial,
            to: initial,
            since_ms: 0,
        }
    }

    fn value(&self, now_ms: u64, enabled: bool) -> Color32 {
        let elapsed = now_ms.saturating_sub(self.since_ms);
        if !enabled || elapsed >= BANNER_FADE_MS {
            self.to
        } else {
            let t = (elapsed as f32 / BANNER_FADE_MS as f32).clamp(0.0, 1.0);
            theme::mix(self.from, self.to, egui::emath::easing::cubic_out(t))
        }
    }

    /// 更新目標色，回傳是否仍在過渡期（需要繼續排程重繪）。
    fn update(&mut self, target: Color32, now_ms: u64, enabled: bool) -> bool {
        if !enabled {
            self.from = target;
            self.to = target;
            self.since_ms = now_ms.saturating_sub(BANNER_FADE_MS);
            return false;
        }
        if self.to != target {
            self.from = self.value(now_ms, true);
            self.to = target;
            self.since_ms = now_ms;
        }
        now_ms.saturating_sub(self.since_ms) < BANNER_FADE_MS
    }
}

/// 新報告單次高亮與卡片插入展開追蹤（語意對齊 TREM-Lite `ReportBook`）：
/// 首份 HTTP 清單只建立基準不高亮；之後未見過且 48 小時內的報告才高亮一次；
/// `reason == 3` 且超過 48 小時的定期維護重發直接忽略；已見 ID 上限 200。
/// 不以 md5 判新（不同節點測站清單雜湊不同會誤判）；串流已標記的高亮不會被後到的首份清單抹掉。
#[derive(Debug, Default)]
struct ReportHighlights {
    seen: HashSet<String>,
    order: VecDeque<String>,
    seeded: bool,
    active: HashMap<String, u64>,
    inserted_ms: HashMap<String, u64>,
}

impl ReportHighlights {
    fn remember(&mut self, id: &str) {
        if self.seen.insert(id.to_string()) {
            self.order.push_back(id.to_string());
            while self.order.len() > REPORT_SEEN_LIMIT {
                if let Some(oldest) = self.order.pop_front() {
                    self.seen.remove(&oldest);
                }
            }
        }
    }

    fn apply_list(&mut self, rows: &[ReportListItem], now_ms: u64, enabled: bool) {
        let first = !self.seeded;
        self.seeded = true;
        for row in rows {
            let is_new = !self.seen.contains(&row.id);
            self.remember(&row.id);
            if !first && is_new && enabled {
                if now_ms.saturating_sub(row.time) < REPORT_FRESH_MS {
                    self.active.insert(row.id.clone(), now_ms);
                }
                self.inserted_ms.insert(row.id.clone(), now_ms);
            }
        }
        self.prune(now_ms, enabled);
    }

    fn apply_stream(&mut self, id: &str, time: u64, reason: i32, now_ms: u64, enabled: bool) {
        // 每月維護重發舊報告（reason 3 且超過 48 小時）不登記、不高亮。
        if reason == 3 && now_ms.saturating_sub(time) >= REPORT_FRESH_MS {
            self.prune(now_ms, enabled);
            return;
        }
        let is_new = !self.seen.contains(id);
        self.remember(id);
        if is_new && enabled {
            if now_ms.saturating_sub(time) < REPORT_FRESH_MS {
                self.active.insert(id.to_string(), now_ms);
            }
            self.inserted_ms.insert(id.to_string(), now_ms);
        }
        self.prune(now_ms, enabled);
    }

    fn clear_active(&mut self) {
        self.active.clear();
        self.inserted_ms.clear();
    }

    fn prune(&mut self, now_ms: u64, enabled: bool) {
        if !enabled {
            self.clear_active();
            return;
        }
        self.active
            .retain(|_, start| now_ms.saturating_sub(*start) < REPORT_HIGHLIGHT_MS);
        self.inserted_ms.retain(|_, start| {
            now_ms.saturating_sub(*start) < (theme::ANIM_CARD * 1000.0).round() as u64
        });
    }

    fn strength(&self, id: &str, now_ms: u64, enabled: bool) -> f32 {
        if !enabled {
            return 0.0;
        }
        self.active.get(id).map_or(0.0, |start| {
            report_highlight_envelope(now_ms.saturating_sub(*start))
        })
    }

    fn insert_progress(&self, id: &str, now_ms: u64, enabled: bool) -> f32 {
        if !enabled {
            return 1.0;
        }
        match self.inserted_ms.get(id) {
            Some(start) => {
                let dur = (theme::ANIM_CARD * 1000.0).round() as u64;
                let elapsed = now_ms.saturating_sub(*start);
                if elapsed >= dur {
                    1.0
                } else {
                    egui::emath::easing::cubic_out(elapsed as f32 / dur as f32)
                }
            }
            None => 1.0,
        }
    }

    fn animating(&self) -> bool {
        !self.active.is_empty() || !self.inserted_ms.is_empty()
    }
}

/// 報告卡的動態效果參數（避免函式參數過多）。
#[derive(Debug, Clone, Copy, Default)]
struct ReportCardFx {
    highlight: f32,
    appear: f32,
}

/// 新報告高亮包絡線：120ms 淡入至峰值，之後平滑二次方衰減至 2.4 秒歸零（單次、不循環）。
fn report_highlight_envelope(elapsed_ms: u64) -> f32 {
    if elapsed_ms >= REPORT_HIGHLIGHT_MS {
        return 0.0;
    }
    let attack = (elapsed_ms as f32 / 120.0).min(1.0);
    let rest = 1.0 - elapsed_ms as f32 / REPORT_HIGHLIGHT_MS as f32;
    (attack * rest * rest).clamp(0.0, 1.0)
}

/// RTS 觀測點不穩定判定（TREM-Lite `rts.ts`）：
/// 非觸發 → 觸發的上升沿，且上次觸發存在並在 5 分鐘內，回傳本次不穩定起始時間。
fn update_rts_unstable(
    last_alert_ms: u64,
    was_alert: bool,
    is_alert: bool,
    now_ms: u64,
) -> Option<u64> {
    if is_alert
        && !was_alert
        && last_alert_ms != 0
        && now_ms.saturating_sub(last_alert_ms) < RTS_UNSTABLE_WINDOW_MS
    {
        Some(now_ms)
    } else {
        None
    }
}

/// 不穩定橫幅是否仍在 5 分鐘有效期內。
fn rts_unstable_active(unstable_ms: u64, now_ms: u64) -> bool {
    unstable_ms != 0 && now_ms.saturating_sub(unstable_ms) < RTS_UNSTABLE_WINDOW_MS
}

/// 震度方塊單次脈動包絡線，回傳（底色提亮混合比, 外擴白框不透明度, 外擴像素）。
fn intensity_pulse(elapsed_ms: u64) -> (f32, f32, f32) {
    if elapsed_ms >= INTENSITY_PULSE_MS {
        return (0.0, 0.0, 0.0);
    }
    let t = elapsed_ms as f32 / INTENSITY_PULSE_MS as f32;
    let rest = 1.0 - t;
    (
        rest * rest * 0.14,
        rest.powf(1.4) * 0.85,
        5.0 * (1.0 - rest * rest),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BannerIcon {
    WifiOff,
    AlertTriangle,
}

#[derive(Clone, Copy, Debug)]
enum BannerBody<'a> {
    Lines([&'a str; 2]),
    Wrapped(&'a str),
}

struct BannerSpec<'a> {
    icon: BannerIcon,
    accent: Color32,
    title: &'a str,
    body: BannerBody<'a>,
    closable: bool,
}

fn banner_close_rect(rect: Rect) -> Rect {
    Rect::from_center_size(
        pos2(rect.max.x - 2.5 - 15.0, rect.min.y + 20.0),
        Vec2::splat(22.0),
    )
}

/// 畫一張右上警示橫幅：實心灰階雙層（`PANEL` 外殼＋深灰黑外框＋`DETAIL` 內底），
/// 實色不透明、無玻璃半透明、無陰影光暈；`rect` 固定 84px 高，進退場由呼叫端 clip 高度控制。
fn paint_banner(painter: &egui::Painter, rect: Rect, spec: &BannerSpec<'_>, close_hot: bool) {
    let radius = CornerRadius::same(8);
    painter.rect_filled(rect, radius, theme::PANEL);
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(1.5, theme::mix(theme::BLACK, theme::PANEL, 0.25)),
        egui::StrokeKind::Outside,
    );
    let inner = rect.shrink(2.5);
    painter.rect_filled(inner, CornerRadius::same(6), theme::DETAIL);

    let icon_rect = Rect::from_min_size(
        pos2(inner.min.x + 10.0, inner.min.y + 5.0),
        Vec2::splat(25.0),
    );
    match spec.icon {
        BannerIcon::WifiOff => paint_wifi_off_icon(painter, icon_rect.center(), spec.accent),
        BannerIcon::AlertTriangle => {
            paint_alert_triangle_icon(painter, icon_rect.center(), spec.accent);
        }
    }
    painter.text(
        pos2(icon_rect.max.x + 8.0, icon_rect.center().y),
        Align2::LEFT_CENTER,
        spec.title,
        theme::bold(15.0),
        spec.accent,
    );

    let text_x = inner.min.x + 10.0;
    let text_top = inner.min.y + 33.0;
    match spec.body {
        BannerBody::Lines(lines) => {
            for (index, line) in lines.iter().enumerate() {
                painter.text(
                    pos2(text_x, text_top + index as f32 * 21.0),
                    Align2::LEFT_TOP,
                    *line,
                    theme::body(14.0),
                    theme::TEXT,
                );
            }
        }
        BannerBody::Wrapped(text) => {
            let text_w = (inner.width() - 20.0).max(40.0);
            let mut job = egui::text::LayoutJob::simple(
                text.replace(['\n', '\r'], " "),
                theme::body(14.0),
                theme::TEXT,
                text_w,
            );
            job.wrap.max_rows = 2;
            job.wrap.break_anywhere = true;
            job.wrap.overflow_character = Some('…');
            let galley = painter.layout_job(job);
            painter.galley_with_override_text_color(pos2(text_x, text_top), galley, theme::TEXT);
        }
    }

    if spec.closable {
        let center = banner_close_rect(rect).center();
        let stroke = Stroke::new(1.6, if close_hot { theme::TEXT } else { theme::MUTED });
        painter.line_segment(
            [
                pos2(center.x - 4.0, center.y - 4.0),
                pos2(center.x + 4.0, center.y + 4.0),
            ],
            stroke,
        );
        painter.line_segment(
            [
                pos2(center.x - 4.0, center.y + 4.0),
                pos2(center.x + 4.0, center.y - 4.0),
            ],
            stroke,
        );
    }
}

/// 合併伺服器報告清單與既有清單：保留比清單最新一筆還新、且不在清單裡的暫存列
/// （`eq.report.v1` 即時推送、尚未入庫的報告）。
fn merge_report_rows(
    mut list: Vec<ReportListItem>,
    existing: &[ReportListItem],
) -> Vec<ReportListItem> {
    let newest = list.iter().map(|item| item.time).max().unwrap_or(0);
    for row in existing {
        if row.time > newest && !list.iter().any(|item| item.id == row.id) {
            list.push(row.clone());
        }
    }
    list.sort_by_key(|item| std::cmp::Reverse(item.time));
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 模擬 `right_islands` + `right_event_cards` 的純高度計算，回傳（觀測震度列數, 報告區高度）。
    #[allow(clippy::too_many_arguments)]
    fn simulate_right_column(
        col_h: f32,
        replay_pill: bool,
        has_eew: bool,
        obs_count: usize,
        wave_count: usize,
        has_clf: bool,
        has_shake: bool,
        preview_cards: &[f32],
    ) -> (usize, f32) {
        let min_body_h = if preview_cards.is_empty() {
            56.0
        } else {
            let n = preview_cards.len().min(3);
            preview_cards.iter().take(3).sum::<f32>() + (n.saturating_sub(1)) as f32 * PREVIEW_GAP
        }
        .min(320.0);
        let station_top_local = col_h - STATION_CARD_H;
        let top_max_h = (station_top_local - REPORT_BAR_H - 3.0 * COLUMN_GAP - min_body_h).max(0.0);
        let pre_h = if replay_pill { 40.0 + COLUMN_GAP } else { 0.0 };
        let before_h = pre_h + eew_header_height(has_eew);
        let mut after_cards_h = wave_count.min(2) as f32 * 80.0;
        let mut after_count = wave_count.min(2) as f32;
        if has_clf {
            after_cards_h += 110.0;
            after_count += 1.0;
        }
        if has_shake {
            after_cards_h += 120.0;
            after_count += 1.0;
        }
        let after_h = if after_count > 0.0 {
            after_cards_h + after_count * COLUMN_GAP
        } else {
            0.0
        };
        let list_h = observed_list_budget(top_max_h, before_h, after_h, obs_count);
        // 實際渲染高度只會比預算再小一點（clf 實際約 105、區段外框約 43、無列表時外框為 0）。
        let actual_after_h = if after_count > 0.0 {
            (after_cards_h - if has_clf { 2.0 } else { 0.0 }) + after_count * COLUMN_GAP
        } else {
            0.0
        };
        let obs_section_h = if list_h > 0.0 { 39.0 + list_h } else { 0.0 };
        let top_used = before_h + obs_section_h + actual_after_h;

        let (_, bar_top, station_top, body_top, body_bottom) = right_column_slots(
            0.0,
            col_h,
            STATION_CARD_H,
            top_used,
            min_body_h,
            Some(min_body_h),
        );
        assert!(bar_top >= 0.0);
        assert!(
            bar_top + REPORT_BAR_H <= station_top + 0.001,
            "bar overlaps station"
        );
        assert!(body_top >= bar_top + REPORT_BAR_H);
        assert!(body_top <= body_bottom + 0.001);
        assert!(body_bottom <= station_top + 0.001);
        assert!(station_top + STATION_CARD_H <= col_h + 0.001);
        let rows = if list_h > 0.0 {
            ((list_h + OBS_ROW_GAP) / OBS_ROW_STRIDE).round() as usize
        } else {
            0
        };
        (rows, body_bottom - body_top)
    }

    #[test]
    fn shake_expiry_and_overlay_windows() {
        // 7.5 秒覆蓋：7.499 秒仍在覆蓋中，滿 7.5 秒交還地圖。
        assert!(shake_overlay_live(1_007_499, 1_000_000));
        assert!(!shake_overlay_live(1_007_500, 1_000_000));
        // 600 秒保留：600 秒整還在，超過才清掉。
        assert!(!shake_expired(1_600_000, 1_000_000));
        assert!(shake_expired(1_600_001, 1_000_000));
        // 本機時間早於速報 id（時鐘偏差）時不能誤判成過期。
        assert!(!shake_expired(999_000, 1_000_000));
    }

    #[test]
    fn merge_reports_keeps_newer_stream_report() {
        let row = |id: &str, time: u64| ReportListItem {
            id: id.to_string(),
            lat: 23.7,
            lon: 121.4,
            depth: 10.0,
            loc: "花蓮縣".to_string(),
            mag: 3.5,
            time,
            int: Some(3),
            trem: Some(0),
            md5: None,
        };
        // 伺服器清單只有舊報告；串流剛推送、尚未入庫的新報告要保留並排在最前。
        let existing = vec![row("new", 2_000), row("old", 1_000)];
        let merged = merge_report_rows(vec![row("old", 1_000)], &existing);
        let ids: Vec<&str> = merged.iter().map(|item| item.id.as_str()).collect();
        assert_eq!(ids, vec!["new", "old"]);

        // 伺服器清單已包含新報告時以伺服器版本為準，不重複。
        let server = vec![row("new", 2_000), row("old", 1_000)];
        let merged = merge_report_rows(server, &existing);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].id, "new");
    }

    #[test]
    fn ui_scale_steps_by_ten_percent_and_stays_in_range() {
        assert!((step_ui_scale(1.0, 1) - 1.1).abs() < 1e-6);
        assert!((step_ui_scale(1.1, 1) - 1.2).abs() < 1e-6);
        assert!((step_ui_scale(1.1, -1) - 1.0).abs() < 1e-6);
        assert_eq!(step_ui_scale(UI_SCALE_MAX, 1), UI_SCALE_MAX);
        assert_eq!(step_ui_scale(UI_SCALE_MIN, -1), UI_SCALE_MIN);
        assert!((step_ui_scale(f32::NAN, 1) - 1.1).abs() < 1e-6);
    }

    #[test]
    fn right_column_slots_never_overlap_and_fit_preview_or_pin_station() {
        for col_h in [240.0_f32, 400.0, 600.0, 720.0, 967.0, 1200.0, 1600.0] {
            for top_used in [-10.0_f32, 0.0, 34.0, 200.0, 500.0, 2000.0] {
                let min_body_h = if top_used < 0.0 { 204.0 } else { 166.0 };
                for preview_h in [None, Some(52.0_f32), Some(226.0), Some(320.0)] {
                    let (top_max_h, bar_top, station_top, body_top, body_bottom) =
                        right_column_slots(
                            14.0,
                            14.0 + col_h,
                            STATION_CARD_H,
                            top_used,
                            min_body_h,
                            preview_h,
                        );
                    assert!(top_max_h >= 0.0);
                    assert!(bar_top >= 14.0);
                    assert!(bar_top + REPORT_BAR_H <= station_top + 0.001);
                    assert!(body_top >= bar_top + REPORT_BAR_H - 0.001);
                    assert!(body_top <= body_bottom);
                    assert!(body_bottom <= station_top);
                    assert!(station_top + STATION_CARD_H <= 14.0 + col_h + 0.001);
                    match preview_h {
                        None => {
                            assert!((station_top + STATION_CARD_H - (14.0 + col_h)).abs() < 0.001);
                            assert!((body_bottom - (station_top - COLUMN_GAP)).abs() < 0.001);
                        }
                        Some(h) => {
                            // 收合預覽：測站島緊接報告區下方（一個 COLUMN_GAP），其餘空白留在測站島下方。
                            assert!((station_top - (body_bottom + COLUMN_GAP)).abs() < 0.001);
                            let avail =
                                (14.0 + col_h - STATION_CARD_H - COLUMN_GAP - body_top).max(0.0);
                            assert!((body_bottom - body_top - h.min(avail)).abs() < 0.001);
                            // 標題列位置與展開時完全一致（不因預覽高度而上下跳動）。
                            let (_, expanded_bar_top, ..) = right_column_slots(
                                14.0,
                                14.0 + col_h,
                                STATION_CARD_H,
                                top_used,
                                min_body_h,
                                None,
                            );
                            assert!((bar_top - expanded_bar_top).abs() < 0.001);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn collapsed_preview_places_station_right_below_cards_on_tall_window() {
        // 使用者回報「跑到下面去了」的情境：視窗約 1009px 高、無預警無觀測震度（top_used 很小），
        // 3 張預覽卡（1 大 2 小，共 88 + 64 + 64 + 2*5 = 226px）下方應直接接測站島。
        let preview_h = REPORT_CARD_FEATURED_H + 2.0 * REPORT_CARD_STD_H + 2.0 * PREVIEW_GAP;
        assert!((preview_h - 226.0).abs() < 0.001);
        for col_h in [967.0_f32, 995.0, 1200.0] {
            for top_used in [0.0_f32, 34.0] {
                let (top_max_h, bar_top, station_top, body_top, body_bottom) = right_column_slots(
                    14.0,
                    14.0 + col_h,
                    STATION_CARD_H,
                    top_used,
                    preview_h,
                    Some(preview_h),
                );
                assert!(top_max_h >= 0.0);
                assert!((body_bottom - body_top - preview_h).abs() < 0.001);
                assert!((station_top - (body_bottom + COLUMN_GAP)).abs() < 0.001);
                assert!((body_top - (bar_top + REPORT_BAR_H + COLUMN_GAP)).abs() < 0.001);
                // 測站島明顯高於右欄底部（餘白在測站島下方而不是卡與測站之間）。
                assert!(14.0 + col_h - (station_top + STATION_CARD_H) > 200.0);
            }
        }
    }

    #[test]
    fn full_observed_rows_and_three_reports_coexist_on_typical_screens() {
        let std = REPORT_CARD_STD_H;
        let feat = REPORT_CARD_FEATURED_H;
        // 使用者截圖的 1919×1001 視窗（右欄可用高度約 973px），重播＋預警＋倒數＋ML 同時顯示：
        // 必須同時給出 5 整列觀測震度，以及完整 3 張報告卡（含首卡較大的組合）。
        for cards in [[std, std, std], [feat, std, std]] {
            let need = cards.iter().sum::<f32>() + 2.0 * PREVIEW_GAP;
            for col_h in [967.0_f32, 973.0, 1000.0] {
                let (rows, body_h) =
                    simulate_right_column(col_h, true, true, 12, 1, true, false, &cards);
                assert_eq!(rows, 5, "expected 5 observed rows at col_h={col_h}");
                assert!(
                    body_h >= need - 0.5,
                    "3 report cards squeezed: body_h={body_h}, need={need}"
                );
            }
        }
        // 一般即時（無重播膠囊）時，即使有一張報告被選取多出按鈕列也放得下。
        let selected_cards = [feat + REPORT_CARD_FOOTER_H, std, std];
        let need = selected_cards.iter().sum::<f32>() + 2.0 * PREVIEW_GAP;
        let (rows, body_h) =
            simulate_right_column(967.0, false, true, 12, 1, true, false, &selected_cards);
        assert_eq!(rows, 5);
        assert!(body_h >= need - 0.5);
    }

    #[test]
    fn observed_list_budget_stays_whole_rows_and_hides_when_no_room() {
        assert_eq!(
            observed_list_height_cap(20),
            5.0 * OBS_ROW_STRIDE - OBS_ROW_GAP
        );
        assert_eq!(
            observed_list_height_cap(2),
            2.0 * OBS_ROW_STRIDE - OBS_ROW_GAP
        );
        assert_eq!(
            observed_list_budget(1000.0, 150.0, 100.0, 20),
            5.0 * OBS_ROW_STRIDE - OBS_ROW_GAP
        );
        assert_eq!(
            observed_list_budget(1000.0, 150.0, 100.0, 2),
            2.0 * OBS_ROW_STRIDE - OBS_ROW_GAP
        );
        assert_eq!(observed_list_budget(100.0, 150.0, 100.0, 20), 0.0);
        for budget in [0.0_f32, 30.0, 80.0, 120.0, 200.0, 600.0] {
            let h = observed_list_budget(budget, 100.0, 50.0, 30);
            if h > 0.0 {
                let n = (h + OBS_ROW_GAP) / OBS_ROW_STRIDE;
                assert!((n - n.round()).abs() < 0.001);
                assert!(h <= budget - 100.0 - 50.0 - 43.0 + 0.001);
            }
        }
    }

    #[test]
    fn shake_level_matches_trem_lite() {
        // 同一 0.05° 網格只取最強（2.0 → 2^1.5 = 2.828），負值不加；
        // 另一格 1.0 再加 1；總和 3.828 × 1.4 = 5.36 → 5。
        let points = [
            (121.000, 23.000, 1.0_f32),
            (121.010, 23.010, 2.0_f32),
            (121.020, 23.020, -0.5_f32),
            (121.100, 23.100, 1.0_f32),
        ];
        assert_eq!(shake_level(points.into_iter()), 5);
        assert_eq!(shake_level([(121.0, 23.0, 0.0_f32)].into_iter()), 0);
        assert_eq!(shake_level([(121.0, 23.0, f32::NAN)].into_iter()), 0);
    }

    /// 排序合併版 `shake_level` 與原本 HashMap 參照實作在大量隨機點集下結果一致。
    #[test]
    fn shake_level_matches_hashmap_reference_random() {
        fn reference_sum(points: &[(f64, f64, f32)]) -> f64 {
            let mut grid: HashMap<(i32, i32), f32> = HashMap::new();
            for &(lon, lat, intensity) in points {
                if !intensity.is_finite() {
                    continue;
                }
                let key = ((lon / 0.05).floor() as i32, (lat / 0.05).floor() as i32);
                let cell = grid.entry(key).or_insert(f32::NEG_INFINITY);
                if intensity > *cell {
                    *cell = intensity;
                }
            }
            grid.values()
                .map(|intensity| f64::from(*intensity))
                .filter(|intensity| *intensity > 0.0)
                .map(|intensity| intensity.powf(1.5))
                .sum::<f64>()
                * 1.4
        }

        fn next_lcg(state: &mut u64) -> u64 {
            *state = (*state)
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            *state
        }

        let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
        for _ in 0..120 {
            let count = (next_lcg(&mut seed) % 1800) as usize;
            let mut points = Vec::with_capacity(count);
            for _ in 0..count {
                let r = next_lcg(&mut seed);
                let kind = r % 20;
                if kind == 0 {
                    points.push((121.0, 23.0, f32::NAN));
                    continue;
                }
                if kind == 1 {
                    points.push((121.0, 23.0, f32::INFINITY));
                    continue;
                }
                // 一半點集中在小範圍（測同格取最大），一半散佈廣泛區域（測排序合併）。
                let span = if kind < 10 { 1.0 } else { 40.0 };
                let lon = 120.0 + ((r >> 8) % 1000) as f64 / 1000.0 * span;
                let lat = 23.0 + ((r >> 20) % 1000) as f64 / 1000.0 * span;
                let intensity = match r % 7 {
                    0 => 0.0,
                    1 => -0.5,
                    // 非整數小數，避開 sum * 1.4 恰好落在 x.5 取整邊界的可能。
                    _ => (((r >> 32) % 80) as f32 - 10.0) * 0.11 + 0.37,
                };
                points.push((lon, lat, intensity));
            }
            let expected = reference_sum(&points);
            assert_eq!(shake_level(points.iter().copied()), expected.round() as u32);
        }
    }

    #[test]
    fn shake_area_lookup_table_is_deterministic_and_bounded() {
        let area: HashMap<u8, Vec<u32>> =
            HashMap::from([(4u8, vec![970, 100]), (2u8, vec![100, 1500])]);
        let table = shake_area_lookup_table(&area);
        assert_eq!(table[970], 4);
        assert_eq!(table[100], 2, "同一代碼若重複出現，取級數較早寫入者");
        assert_eq!(table[983], 0);
        assert_eq!(table[0], 0);
    }

    #[test]
    fn short_location_extracts_epicenter_name() {
        assert_eq!(
            short_location("臺東縣政府東北方 24.8 公里 (位於臺東縣近海)"),
            "臺東縣近海"
        );
        assert_eq!(
            short_location("花蓮縣政府北北東方 33.1 公里 (位於:花蓮縣近海)"),
            "花蓮縣近海"
        );
        assert_eq!(
            short_location("臺東縣太麻里鄉東方 5.2 公里 （位於：臺東縣太麻里鄉）"),
            "臺東縣太麻里鄉"
        );
        assert_eq!(short_location("臺灣東部海域"), "臺灣東部海域");
        assert_eq!(
            short_location("雲林縣政府東南東方  23.2  公里 (位於雲林縣古坑鄉)"),
            "雲林縣古坑鄉"
        );
        assert_eq!(
            short_location("臺灣東南部海域  10.0 公里"),
            "臺灣東南部海域"
        );
    }

    #[test]
    fn animation_time_snaps_to_zero_when_disabled() {
        assert_eq!(anim_time(true, theme::ANIM_HOVER), theme::ANIM_HOVER);
        assert_eq!(anim_time(false, theme::ANIM_HOVER), 0.0);
        assert_eq!(anim_time(false, theme::ANIM_TOGGLE), 0.0);
    }

    fn assert_close(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 1e-4,
            "expected {expected}, got {actual}"
        );
    }

    fn list_row(id: &str, time: u64) -> ReportListItem {
        ReportListItem {
            id: id.to_string(),
            lat: 23.5,
            lon: 121.2,
            depth: 12.0,
            loc: "臺東縣近海".to_string(),
            mag: 4.5,
            time,
            int: Some(3),
            trem: None,
            md5: None,
        }
    }

    #[test]
    fn banner_slot_fades_reverses_and_snaps_when_disabled() {
        let mut slot = BannerSlot::default();
        assert_eq!(slot.progress(0, true), 0.0);

        slot.update(true, 1_000, true);
        assert_close(slot.progress(1_000, true), 0.0);
        assert_close(slot.progress(1_075, true), 0.5);
        assert_close(slot.progress(1_150, true), 1.0);
        assert!(slot.is_animating(1_149, true));
        assert!(!slot.is_animating(1_150, true));

        // 淡入中途反轉為退場：位置必須連續，再反轉回淡入也連續。
        slot.update(false, 1_075, true);
        assert_close(slot.progress(1_075, true), 0.5);
        assert_close(slot.progress(1_150, true), 0.25);
        slot.update(true, 1_150, true);
        assert_close(slot.progress(1_150, true), 0.25);
        assert_close(slot.progress(1_225, true), 0.25 + 0.75 * 0.5);

        slot.update(false, 2_000, false);
        assert_close(slot.progress(2_000, false), 0.0);
        assert!(!slot.is_animating(2_000, false));
        slot.update(true, 2_010, false);
        assert_close(slot.progress(2_010, false), 1.0);
    }

    #[test]
    fn color_transition_blends_and_respects_switch() {
        let mut transition = ColorTransition::new(theme::SURFACE);
        assert!(transition.update(theme::EEW_WARN, 1_000, true));
        assert_eq!(transition.value(1_000, true), theme::SURFACE);
        assert_eq!(transition.value(1_150, true), theme::EEW_WARN);
        assert!(!transition.update(theme::EEW_WARN, 1_200, true));

        let animating_now = transition.update(theme::EEW_ALERT, 2_000, false);
        assert!(!animating_now);
        assert_eq!(transition.value(2_000, false), theme::EEW_ALERT);
        assert!(!transition.update(theme::EEW_ALERT, 2_050, true));
    }

    #[test]
    fn rts_unstable_triggers_on_rising_edge_within_five_minutes() {
        // 首次觸發（無上次紀錄）不算不穩定。
        assert_eq!(update_rts_unstable(0, false, true, 10_000), None);
        // 連續觸發中不觸發；非 alert 幀也不觸發。
        assert_eq!(update_rts_unstable(10_000, true, true, 11_000), None);
        assert_eq!(update_rts_unstable(10_000, false, false, 12_000), None);

        // 5 分鐘內再次由非觸發轉觸發 → 觸發不穩定。
        let edge = 10_000 + RTS_UNSTABLE_WINDOW_MS - 1;
        assert_eq!(update_rts_unstable(10_000, false, true, edge), Some(edge));
        // 剛好滿 5 分鐘 → 超過窗口。
        assert_eq!(
            update_rts_unstable(10_000, false, true, 10_000 + RTS_UNSTABLE_WINDOW_MS),
            None
        );

        assert!(!rts_unstable_active(0, 100));
        assert!(rts_unstable_active(50_000, 50_000));
        assert!(rts_unstable_active(
            50_000,
            50_000 + RTS_UNSTABLE_WINDOW_MS - 1
        ));
        assert!(!rts_unstable_active(
            50_000,
            50_000 + RTS_UNSTABLE_WINDOW_MS
        ));
    }

    #[test]
    fn report_highlights_seed_then_highlight_once_and_expire() {
        let mut h = ReportHighlights::default();
        h.apply_list(&[list_row("a", 8_000), list_row("b", 7_000)], 10_000, true);
        assert!(h.seeded);
        assert!(!h.animating(), "首份清單只建立基準，不高亮也不展開");

        // 串流新報告立即高亮與展開。
        h.apply_stream("c", 20_000, 0, 20_000, true);
        assert!(h.animating());
        assert!(h.strength("c", 20_120, true) > 0.85);
        assert_close(h.insert_progress("c", 20_000, true), 0.0);
        assert_close(h.insert_progress("c", 20_200, true), 1.0);

        // 同 ID 後續版本（reason 1）不重設開始時間。
        h.apply_stream("c", 20_000, 1, 20_500, true);
        assert_close(h.strength("c", 20_000 + REPORT_HIGHLIGHT_MS, true), 0.0);

        // 後續清單：新的且 < 48h 才高亮；超過 48h 的清單列只登記不高亮。
        let base: u64 = 1_700_000_000_000;
        let old_time = base - REPORT_FRESH_MS - 1;
        h.apply_list(
            &[
                list_row("d", base),
                list_row("stale", old_time),
                list_row("a", 8_000),
            ],
            base,
            true,
        );
        assert!(h.strength("d", base + 120, true) > 0.8);
        assert_eq!(h.strength("stale", base + 120, true), 0.0);
        assert_eq!(h.strength("a", base + 120, true), 0.0);
        assert!(h.seen.contains("stale"));
    }

    #[test]
    fn report_highlights_stream_survives_first_http_list_and_maintenance_skip() {
        let mut h = ReportHighlights::default();
        // SSE 先到、首份 HTTP 清單後到：串流高亮保留，首份清單其他舊列不高亮。
        h.apply_stream("sse1", 1_000, 0, 2_000, true);
        h.apply_list(
            &[list_row("sse1", 1_000), list_row("old", 900)],
            2_100,
            true,
        );
        assert!(h.strength("sse1", 2_120, true) > 0.8);
        assert_eq!(h.strength("old", 2_120, true), 0.0);

        // reason 3 且超過 48h 的維護重發：忽略且不佔 seen 名額；新鮮的 reason 3 正常處理。
        let now = 10 * REPORT_FRESH_MS;
        h.apply_stream("maint", now - REPORT_FRESH_MS - 1_000, 3, now, true);
        assert!(!h.seen.contains("maint"));
        assert_eq!(h.strength("maint", now + 120, true), 0.0);
        h.apply_stream("maint-fresh", now - 60_000, 3, now, true);
        assert!(h.seen.contains("maint-fresh"));

        // 關閉動畫時不高亮、不展開。
        h.apply_stream("quiet", now + 100_000, 0, now + 100_000, false);
        assert_eq!(h.strength("quiet", now + 100_120, false), 0.0);
        assert_close(h.insert_progress("quiet", now + 100_000, false), 1.0);
        assert!(!h.animating());
    }

    #[test]
    fn report_highlights_seen_cap_is_bounded() {
        let mut h = ReportHighlights::default();
        for i in 0..(REPORT_SEEN_LIMIT + 30) {
            h.remember(&format!("id{i}"));
        }
        assert_eq!(h.seen.len(), REPORT_SEEN_LIMIT);
        assert_eq!(h.order.len(), REPORT_SEEN_LIMIT);
        assert!(!h.seen.contains("id0"));
        assert!(h.seen.contains(&format!("id{}", REPORT_SEEN_LIMIT + 29)));
    }

    #[test]
    fn envelope_and_pulse_shapes_are_single_shot() {
        assert_close(report_highlight_envelope(0), 0.0);
        assert!(report_highlight_envelope(120) > 0.85);
        assert!(report_highlight_envelope(200) > report_highlight_envelope(1_000));
        assert!(report_highlight_envelope(1_000) > report_highlight_envelope(2_000));
        assert!(report_highlight_envelope(REPORT_HIGHLIGHT_MS - 1) > 0.0);
        assert_close(report_highlight_envelope(REPORT_HIGHLIGHT_MS), 0.0);
        assert_close(report_highlight_envelope(99_999), 0.0);

        let (lift0, ring0, expand0) = intensity_pulse(0);
        assert!(lift0 > 0.1 && ring0 > 0.8);
        assert_close(expand0, 0.0);
        let (lift_mid, _, expand_mid) = intensity_pulse(INTENSITY_PULSE_MS / 2);
        assert!(lift_mid > 0.0 && lift_mid < lift0);
        assert!(expand_mid > 0.0);
        assert_eq!(intensity_pulse(INTENSITY_PULSE_MS), (0.0, 0.0, 0.0));
    }

    #[test]
    fn banner_close_rect_sits_in_top_right_corner() {
        let rect = Rect::from_min_size(pos2(700.0, 30.0), Vec2::new(214.0, BANNER_H));
        let close = banner_close_rect(rect);
        assert!(close.left() > rect.left());
        assert!(close.right() < rect.right());
        assert!(close.top() > rect.top());
        assert!(close.bottom() < rect.center().y);
    }

    #[test]
    fn numbered_report_rule_matches_trem_lite() {
        // 真實 API 樣本：115084 是當年第 84 號顯著地震；115000 是小區域（無編號）報告。
        assert!(is_numbered_report("115084-2026-1231-054119"));
        assert!(!is_numbered_report("115000-2026-1231-222807"));
        // 序號 001／010／100 都不含連續三個零，不可誤判成無編號。
        assert!(is_numbered_report("115001-2026-0102-030405"));
        assert!(is_numbered_report("115010-2026-0102-030405"));
        assert!(is_numbered_report("115100-2026-0102-030405"));
        // 沒有年份分隔字元時只看第一段；空字串或空頭部不算有編號。
        assert!(is_numbered_report("115012"));
        assert!(!is_numbered_report("115000"));
        assert!(!is_numbered_report(""));
        assert!(!is_numbered_report("-2026-1231-054119"));
    }

    #[test]
    fn surface_button_fill_hover_brightens_and_press_darkens() {
        let rest = surface_button_fill(0.0, 0.0);
        assert_eq!(rest, theme::SURFACE);
        let hovered = surface_button_fill(1.0, 0.0);
        assert!(hovered.r() > rest.r() && hovered.g() > rest.g() && hovered.b() > rest.b());
        let pressed_from_rest = surface_button_fill(0.0, 1.0);
        assert!(
            pressed_from_rest.r() < rest.r()
                && pressed_from_rest.g() < rest.g()
                && pressed_from_rest.b() < rest.b()
        );
        let pressed_from_hover = surface_button_fill(1.0, 1.0);
        assert!(pressed_from_hover.r() < hovered.r());
        let half_hover = surface_button_fill(0.5, 0.0);
        assert!(half_hover.r() > rest.r() && half_hover.r() < hovered.r());
    }
}
