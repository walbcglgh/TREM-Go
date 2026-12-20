//! 主畫面 —— 版面對齊 TREM-Tauri 舊版。
//!
//! 舊版的結構是：整個視窗鋪滿地圖，右側浮著卡片（狀態膠囊、近期地震報告、
//! 即時地震資料），左上角是「主頁」膠囊與圓形圖示按鈕，左下角是時間。
//! 這裡用 egui 的 `CentralPanel` 畫地圖、`Area` 疊浮動層，重現同一個版面。

use crate::clock;
use crate::eew::{EewBoard, Signal, Status};
use crate::feed::{Feed, FeedMessage};
use crate::geo::{project, region_names, region_towns, MapView, RegionTown};
use crate::map::{Map, MapStyle, TOWN_ZOOM_THRESHOLD};
use crate::theme;
use crate::travel::TravelTable;
use crate::wavefront;
use egui::{
    Align2, Color32, CornerRadius, FontFamily, FontId, Pos2, Rect, Response, RichText, ScrollArea,
    Sense, Stroke, Ui, Vec2,
};
use std::collections::HashMap;
use trem_core::client::{Event, Mode};
use trem_core::intensity::level_from_float;
use trem_core::model::{ReportListItem, RtsStationRaw, StationRecord};

/// 右側面板的寬度。
const SIDE_WIDTH: f32 = 280.0;
/// 浮動層與視窗邊緣的距離。
const EDGE: f32 = 14.0;
/// 測站圓點的基準半徑。
const STATION_RADIUS: f32 = 4.5;
/// 測站可點擊的範圍（半徑）。
const STATION_HIT: f32 = 12.0;

/// 連線狀態。
#[derive(Debug, Clone, PartialEq)]
enum Connection {
    Connecting,
    Connected { host: String, mode: Mode },
    Reconnecting { reason: String, delay_secs: f32 },
}

impl Connection {
    fn label(&self) -> String {
        match self {
            Self::Connecting => "連線中…".to_string(),
            Self::Connected { host, mode } => {
                let node = host
                    .trim_start_matches("https://")
                    .trim_end_matches(".exptech.dev");
                format!("已連線 {node}（{}）", mode.as_str())
            }
            Self::Reconnecting { reason, delay_secs } => {
                format!("{reason}；{delay_secs:.0} 秒後重連")
            }
        }
    }

    fn color(&self) -> Color32 {
        match self {
            Self::Connecting => theme::SURFACE,
            Self::Connected { .. } => theme::SURFACE_VARIANT,
            Self::Reconnecting { .. } => theme::ALERT.linear_multiply(0.7),
        }
    }
}

/// 一個測站。
struct Station {
    id: String,
    plane: Vec2,
    working: bool,
    /// 鄉鎮代碼對應的（縣市, 鄉鎮）。
    place: Option<(String, String)>,
}

/// 主應用程式。
pub struct TremGo {
    map: Map,
    view: MapView,
    feed: Feed,
    /// 鄉鎮代碼 →（縣市, 鄉鎮）。
    names: HashMap<u32, (String, String)>,
    /// 攤平的鄉鎮清單 —— 地震學計算用。
    towns: Vec<RegionTown>,
    /// P/S 走時表。
    travel: TravelTable,
    /// 生效中的強震即時警報。
    board: EewBoard,
    stations: Vec<Station>,
    /// 各測站的即時讀數，鍵為裝置 ID。
    reading: HashMap<String, RtsStationRaw>,
    reports: Vec<ReportListItem>,
    connection: Connection,
    /// 選中的測站索引。
    selected: Option<usize>,
    /// 滑鼠懸停的測站索引。
    hovered: Option<usize>,
    /// 滑鼠懸停的鄉鎮（`map.towns` 的索引）與畫面座標。
    hovered_town: Option<(usize, Pos2)>,
    /// 地圖的畫面範圍。
    map_rect: Rect,
    /// 底圖著色版本 —— 變動時才重算 mesh。
    revision: u64,
    /// 是否已經依實際視窗大小調整過預設視角。
    fitted: bool,
    notice: Option<String>,
    show_legend: bool,
}

impl TremGo {
    /// 建立應用程式並啟動背景饋送。
    pub fn new(ctx: &egui::Context) -> Result<Self, String> {
        let map = Map::load()?;
        let regions = crate::geo::load_regions()?;
        let names = region_names(&regions);
        let towns = region_towns(&regions);
        let travel = TravelTable::builtin()?;

        let wake = ctx.clone();
        let feed = Feed::spawn(move || wake.request_repaint());

        Ok(Self {
            map,
            view: MapView::taiwan(),
            feed,
            names,
            towns,
            travel,
            board: EewBoard::default(),
            stations: Vec::new(),
            reading: HashMap::new(),
            reports: Vec::new(),
            connection: Connection::Connecting,
            selected: None,
            hovered: None,
            hovered_town: None,
            map_rect: Rect::NOTHING,
            revision: 0,
            fitted: false,
            notice: None,
            show_legend: true,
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
        self.view.fit(self.map.counties.bounds, visible, 16.0);
    }

    /// 把饋送佇列清空。
    fn pump(&mut self) {
        for message in self.feed.drain() {
            match message {
                FeedMessage::Connected { host, mode } => {
                    self.connection = Connection::Connected { host, mode };
                }
                FeedMessage::Reconnecting { reason, delay } => {
                    self.connection = Connection::Reconnecting {
                        reason,
                        delay_secs: delay.as_secs_f32(),
                    };
                }
                FeedMessage::Stations(records) => self.set_stations(records),
                FeedMessage::Reports(list) => self.reports = list,
                FeedMessage::Failed { what, reason } => {
                    self.notice = Some(format!("{what}載入失敗：{reason}"));
                }
                FeedMessage::Event(event) => self.on_event(event),
            }
        }
    }

    fn set_stations(&mut self, records: Vec<StationRecord>) {
        self.stations = records
            .into_iter()
            .map(|record| Station {
                id: record.id,
                plane: project(record.lon, record.lat),
                working: record.work == 1,
                place: self.names.get(&record.code).cloned(),
            })
            .collect();
        self.revision += 1;
    }

    fn on_event(&mut self, event: Event) {
        match event {
            Event::Rts(frame) => {
                self.reading = frame.stations;
                self.revision += 1;
            }
            Event::Eew(list) => {
                let signals = self.board.apply(&list, clock::now_millis(), &self.towns);
                self.handle_signals(signals);
                self.revision += 1;
            }
            // 震度速報留到後面的階段才接上。
            Event::IntensityXml(_) | Event::Report(_) | Event::Info(_) | Event::Ping(_) => {}
            Event::Unknown(_) => {}
            Event::Unsubscribed { topic, reason } => {
                let topic = topic.as_deref().unwrap_or("未知的 topic");
                self.notice = Some(format!("訂閱 {topic} 被拒：{reason}"));
            }
            Event::Close(reason) => self.notice = Some(format!("伺服器關閉連線：{reason}")),
            Event::Bad { event, error } => {
                self.notice = Some(format!("事件 {event} 解析失敗：{error}"));
            }
        }
    }

    /// 處理預警生命週期的訊號 —— 音效、通知與視窗行為在 P3-4 接上。
    fn handle_signals(&mut self, signals: Vec<Signal>) {
        if signals.is_empty() {
            return;
        }
        self.revision += 1;
        let _ = signals;
    }

    /// 測站的震度級數（沒有讀數回傳 `None`）。
    fn station_level(&self, id: &str) -> Option<u8> {
        self.reading.get(id).map(|raw| level_from_float(raw.i))
    }

    fn county_colors(&self) -> Vec<Color32> {
        vec![theme::SURFACE_VARIANT; self.map.counties.districts.len()]
    }

    /// 鄉鎮的填色與邊框色 —— 有 EEW 時依預估震度上色，CWA 公布的區域加白框。
    fn town_style(&self) -> (Vec<Color32>, Option<Vec<Color32>>) {
        let count = self.map.towns.districts.len();
        let Some(eew) = self.board.current(clock::now_millis()) else {
            return (vec![theme::SURFACE_VARIANT; count], None);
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
        self.paint_stations(&painter, rect);
    }

    /// S 波的徑向漸層（底圖之前）。
    fn paint_wave_fills(&self, painter: &egui::Painter, rect: Rect) {
        let now = clock::now_millis();
        for eew in self.board.active() {
            let wave = self.travel.ps_wave_dist(eew.depth, eew.origin_ms, now);
            wavefront::paint_s_fill(painter, eew, &wave, self.view, rect);
        }
    }

    /// P/S 波前圓與震央叉叉（底圖之後）。
    fn paint_waves(&self, painter: &egui::Painter, rect: Rect) {
        let now = clock::now_millis();
        // 舊版的叉叉每 500 毫秒閃一次。
        let blink = (now / 500) % 2 == 0;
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

        self.hovered = response
            .hover_pos()
            .and_then(|pos| self.station_near(pos, rect));

        // 放大到看得出鄉鎮時，滑鼠停在哪個鄉鎮就提示它的名字。
        self.hovered_town = response
            .hover_pos()
            .filter(|_| self.view.zoom >= TOWN_ZOOM_THRESHOLD)
            .and_then(|pos| {
                self.map
                    .town_at(pos, self.view, rect)
                    .map(|index| (index, pos))
            });

        if response.clicked() {
            self.selected = self.hovered;
        }
        if response.double_clicked() {
            self.fit_taiwan();
        }
    }

    /// 螢幕座標 `pos` 附近最近的測站。
    fn station_near(&self, pos: Pos2, rect: Rect) -> Option<usize> {
        let mut best: Option<(usize, f32)> = None;
        for (index, station) in self.stations.iter().enumerate() {
            let distance = self.view.to_screen(station.plane, rect).distance(pos);
            if distance <= STATION_HIT && best.is_none_or(|(_, d)| distance < d) {
                best = Some((index, distance));
            }
        }
        best.map(|(index, _)| index)
    }

    /// 畫測站圓點。
    fn paint_stations(&self, painter: &egui::Painter, rect: Rect) {
        let radius = (STATION_RADIUS * (self.view.zoom / 190.0).sqrt()).clamp(3.0, 9.0);
        let cull = rect.expand(radius * 4.0);
        let eew_active = !self.board.active().is_empty();
        for (index, station) in self.stations.iter().enumerate() {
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

            if self.selected == Some(index) || self.hovered == Some(index) {
                painter.circle_stroke(center, radius + 4.0, Stroke::new(2.0, theme::STATION_RING));
            }
        }
    }

    /// 右側浮動面板。
    fn side_panel(&mut self, ctx: &egui::Context) {
        egui::Area::new(egui::Id::unique("side"))
            .anchor(Align2::RIGHT_TOP, Vec2::new(-EDGE, EDGE))
            .show(ctx, |ui| {
                ui.set_width(SIDE_WIDTH);
                ui.vertical(|ui| {
                    status_pill(ui, &self.connection);
                    ui.add_space(10.0);
                    self.reports_card(ui);
                    ui.add_space(10.0);
                    self.station_card(ui);
                });
            });
    }

    /// 「近期地震報告」卡片。
    fn reports_card(&self, ui: &mut Ui) {
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("近期地震報告")
                        .font(theme::body(15.0))
                        .color(theme::TEXT),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    pill_button(ui, "顯示更多 →");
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

            ScrollArea::vertical()
                .max_height(300.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for item in self.reports.iter().take(12) {
                        report_row(ui, item);
                        ui.add_space(6.0);
                    }
                });
        });
    }

    /// 「即時地震資料」卡片 —— 顯示選中測站的讀數。
    fn station_card(&self, ui: &mut Ui) {
        card(ui, |ui| {
            ui.label(
                RichText::new("即時地震資料")
                    .font(theme::body(15.0))
                    .color(theme::TEXT),
            );
            ui.add_space(8.0);

            let Some(station) = self.selected.and_then(|index| self.stations.get(index)) else {
                ui.label(
                    RichText::new("點選地圖上的測站")
                        .font(theme::body(13.0))
                        .color(theme::MUTED),
                );
                return;
            };

            let place = match &station.place {
                Some((county, town)) => format!("{county}{town}"),
                None => "未知測站".to_string(),
            };
            let reading = self.reading.get(&station.id);
            let intensity = reading
                .map(|raw| format!("{:.1}", raw.i))
                .unwrap_or_else(|| "—".to_string());
            let pga = reading
                .map(|raw| format!("{:.2}", raw.pga))
                .unwrap_or_else(|| "—".to_string());

            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(place)
                            .font(theme::bold(19.0))
                            .color(theme::TEXT),
                    );
                    ui.label(
                        RichText::new(format!("SE-Net {}", station.id))
                            .font(theme::body(12.0))
                            .color(theme::MUTED),
                    );
                });
                ui.add_space(12.0);
                ui.vertical(|ui| {
                    // rts.v1 只送連續震度與 PGA，沒有 PGV —— 舊版的三列在這裡是兩列。
                    reading_row(ui, "計測震度", &intensity);
                    reading_row(ui, "PGA gal", &pga);
                });
            });
        });
    }

    /// 左上角的「主頁」膠囊與圓形圖示按鈕。
    fn top_left(&mut self, ctx: &egui::Context) {
        egui::Area::new(egui::Id::unique("top-left"))
            .anchor(Align2::LEFT_TOP, Vec2::new(EDGE, EDGE))
            .show(ctx, |ui| {
                ui.vertical(|ui| {
                    home_pill(ui);
                    ui.add_space(10.0);
                    if circle_button(ui, "≡").clicked() {
                        self.show_legend = !self.show_legend;
                    }
                    ui.add_space(10.0);
                    circle_button(ui, "⌂");
                });
            });
    }

    /// 左下角的時間。
    fn bottom_left(&self, ctx: &egui::Context) {
        egui::Area::new(egui::Id::unique("bottom-left"))
            .anchor(Align2::LEFT_BOTTOM, Vec2::new(EDGE, -EDGE))
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(clock::now())
                        .font(theme::body(15.0))
                        .color(theme::TEXT),
                );
            });
    }

    /// 震度圖例。
    fn legend(&self, ctx: &egui::Context) {
        if !self.show_legend {
            return;
        }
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
        let signals = self.board.expire(clock::now_millis());
        self.handle_signals(signals);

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
        self.bottom_left(&ctx);
        self.legend(&ctx);
        self.notice_bar(&ctx);
        self.town_tooltip(&ctx);
    }
}

// ---- 小元件 --------------------------------------------------------------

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

/// 頂端的狀態膠囊。
fn status_pill(ui: &mut Ui, connection: &Connection) {
    egui::Frame::new()
        .fill(connection.color())
        .corner_radius(theme::RADIUS_PILL)
        .inner_margin(egui::Margin::symmetric(16, 10))
        .show(ui, |ui| {
            ui.set_width(SIDE_WIDTH - 32.0);
            ui.label(
                RichText::new(connection.label())
                    .font(theme::body(14.0))
                    .color(theme::TEXT),
            );
        });
}

/// 膠囊按鈕。
fn pill_button(ui: &mut Ui, text: &str) -> Response {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), theme::body(12.0), theme::TEXT);
    let (rect, response) =
        ui.allocate_exact_size(galley.size() + Vec2::new(20.0, 10.0), Sense::click());
    let fill = if response.hovered() {
        theme::SURFACE.linear_multiply(1.25)
    } else {
        theme::SURFACE
    };
    ui.painter().rect_filled(rect, theme::RADIUS_PILL, fill);
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, theme::TEXT);
    response
}

/// 左上角的「主頁」膠囊 —— 白底深色字，與舊版一致。
fn home_pill(ui: &mut Ui) -> Response {
    let galley =
        ui.painter()
            .layout_no_wrap("主頁".to_string(), theme::body(14.0), theme::BACKGROUND);
    let (rect, response) =
        ui.allocate_exact_size(galley.size() + Vec2::new(30.0, 14.0), Sense::click());
    ui.painter()
        .rect_filled(rect, theme::RADIUS_PILL, theme::TEXT);
    ui.painter().galley(
        rect.center() - galley.size() / 2.0,
        galley,
        theme::BACKGROUND,
    );
    response
}

/// 圓形圖示按鈕。
fn circle_button(ui: &mut Ui, glyph: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::click());
    let fill = if response.hovered() {
        theme::SURFACE
    } else {
        theme::SURFACE_VARIANT
    };
    ui.painter().circle_filled(rect.center(), 20.0, fill);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        glyph,
        theme::body(18.0),
        theme::TEXT,
    );
    response
}

/// 報告清單的一列。
fn report_row(ui: &mut Ui, item: &ReportListItem) {
    let level = item.int.or(item.trem).unwrap_or(0).min(9);
    egui::Frame::new()
        .fill(theme::SURFACE)
        .corner_radius(theme::RADIUS_ITEM)
        .inner_margin(egui::Margin::same(8))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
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
                    FontId::new(22.0, FontFamily::Proportional),
                    theme::intensity_text_color(level),
                );

                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(format!("編號 {}", item.id))
                            .font(theme::body(11.0))
                            .color(theme::FAINT),
                    );
                    ui.label(
                        RichText::new(item.loc.clone())
                            .font(theme::bold(15.0))
                            .color(theme::TEXT),
                    );
                    ui.label(
                        RichText::new(clock::format_millis(item.time))
                            .font(theme::body(11.0))
                            .color(theme::MUTED),
                    );
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(format!("M{:.1}", item.mag))
                                .font(theme::body(14.0))
                                .color(theme::TEXT),
                        );
                        ui.label(
                            RichText::new(format!("{:.1} km", item.depth))
                                .font(theme::body(11.0))
                                .color(theme::MUTED),
                        );
                    });
                });
            });
        });
}

/// 測站卡片裡的一列讀數。
fn reading_row(ui: &mut Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(label)
                .font(theme::body(11.0))
                .color(theme::MUTED),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(value)
                    .font(theme::body(12.0))
                    .color(theme::TEXT),
            );
        });
    });
}
