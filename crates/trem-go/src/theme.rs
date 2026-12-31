//! 配色與字體 —— 沿用 TREM-Tauri 舊版的平面灰階設計系統，並參考 TREM-Lite 的實心面板層次。
//!
//! 不用半透明玻璃、模糊或陰影：所有面板都是不透明的中性灰，靠深淺層次、
//! 圓角與文字粗細堆出階層。海域 `BACKGROUND` → 右側面板 `PANEL` → 卡片 `CARD` →
//! 事件卡 `SURFACE`，一層比一層亮。

use egui::{Color32, CornerRadius, FontFamily, FontId, Stroke, Visuals};

/// 應用程式背景（地圖的海域）。
pub const BACKGROUND: Color32 = Color32::from_rgb(0x24, 0x24, 0x24);
/// 背景變體 —— 周邊國家的陸地、卡片內層區塊。
pub const BACKGROUND_VARIANT: Color32 = Color32::from_rgb(0x2e, 0x2e, 0x2e);
/// 卡片底色 —— 臺灣陸地、EEW 卡片內層區塊。
pub const SURFACE_VARIANT: Color32 = Color32::from_rgb(0x38, 0x38, 0x38);
/// 表面 —— 事件卡（EEW、所在地預估）、按鈕、工具列。
pub const SURFACE: Color32 = Color32::from_rgb(0x4d, 0x4d, 0x4d);
/// 右側資訊欄的實心底板。
pub const PANEL: Color32 = Color32::from_rgb(0x2e, 0x2e, 0x2e);
/// 資訊欄內的卡片（地震報告、即時地動資料、ML 機率、震度速報）。
pub const CARD: Color32 = Color32::from_rgb(0x3a, 0x3a, 0x3a);
/// 卡片懸停底色。
pub const CARD_HOVER: Color32 = Color32::from_rgb(0x42, 0x42, 0x42);
/// 卡片選取底色。
pub const CARD_SELECTED: Color32 = Color32::from_rgb(0x46, 0x46, 0x46);

/// 主要文字。
pub const TEXT: Color32 = Color32::from_rgb(0xff, 0xff, 0xff);
/// 次要文字（時間、單位、說明）。
pub const MUTED: Color32 = Color32::from_rgb(0xc2, 0xc2, 0xc2);
/// 更弱的文字（編號、註記）。
pub const FAINT: Color32 = Color32::from_rgb(0x9e, 0x9e, 0x9e);

/// 縣市邊界線。
pub const BORDER: Color32 = Color32::from_rgb(0x6e, 0x6e, 0x6e);
/// 鄉鎮邊界線（比縣市淡）。
pub const BORDER_TOWN: Color32 = Color32::from_rgb(0x52, 0x52, 0x52);
/// EEW 時的鄉鎮邊框色（舊版 `fill-outline-color` 的 `#8691a4`）。
pub const TOWN_OUTLINE: Color32 = Color32::from_rgb(0x86, 0x91, 0xa4);

/// 警報紅 —— EEW 卡片外框與波前圓。
pub const ALERT: Color32 = Color32::from_rgb(0xff, 0x00, 0x00);
/// 危險與失敗提示 —— 比純紅亮，在灰底上才看得清（設定頁的還原按鈕、更新失敗訊息）。
pub const DANGER: Color32 = Color32::from_rgb(0xff, 0x6b, 0x6b);
/// 測站平常的藍點。
pub const STATION: Color32 = Color32::from_rgb(0x00, 0x2b, 0xff);
/// 沒在運作的測站。
pub const STATION_OFF: Color32 = Color32::from_rgb(0x6b, 0x6b, 0x6b);

/// P 波波前圓（舊版 `#6bf`）。
pub const WAVE_P: Color32 = Color32::from_rgb(0x66, 0xbb, 0xff);
/// S 波波前圓 —— 注意報（舊版 `#ffa500`）。
pub const WAVE_S_WARN: Color32 = Color32::from_rgb(0xff, 0xa5, 0x00);
/// S 波波前圓 —— 警報，也是震央叉叉的顏色（舊版 `#f22`）。
pub const WAVE_S_ALERT: Color32 = Color32::from_rgb(0xff, 0x22, 0x22);

/// 警示黃（TREM-Lite `theme.css` `--warning`）—— 有編號（顯著有感）地震報告的規模色。
pub const WARNING: Color32 = Color32::from_rgb(0xff, 0xca, 0x00);
/// EEW 資訊卡的標題底色：注意報（舊版 `#fb0`，黑字）。
pub const EEW_WARN: Color32 = Color32::from_rgb(0xff, 0xbb, 0x00);
/// EEW 資訊卡的標題底色：警報（舊版 `#f22`）。
pub const EEW_ALERT: Color32 = Color32::from_rgb(0xff, 0x22, 0x22);
/// EEW 資訊卡的標題底色：取消（舊版 `#505050`）。
pub const EEW_CANCEL: Color32 = Color32::from_rgb(0x50, 0x50, 0x50);
/// EEW 卡片內層的深色區塊（舊版 `#222`）。
pub const DETAIL: Color32 = Color32::from_rgb(0x22, 0x22, 0x22);
/// 規模色條（舊版 `#c800c0`）。
pub const MAG_BAR: Color32 = Color32::from_rgb(0xc8, 0x00, 0xc0);
/// 深度色條（舊版 `#ff1f00`）。
pub const DEPTH_BAR: Color32 = Color32::from_rgb(0xff, 0x1f, 0x00);
/// 純黑 —— 注意報標題的黑字與取消遮罩的文字陰影。
pub const BLACK: Color32 = Color32::from_rgb(0x00, 0x00, 0x00);
/// 所在地預估卡右上角的編號徽章（舊版 `#ccc`）。
pub const BADGE: Color32 = Color32::from_rgb(0xcc, 0xcc, 0xcc);

/// 震度 10 級色票，索引即級數（0–9）。
///
/// 與 TREM-Tauri 舊版、TREM-Lite 的 `intensity` 色票一致。
pub const INTENSITY: [Color32; 10] = [
    Color32::from_rgb(0x20, 0x20, 0x20), // 0
    Color32::from_rgb(0x00, 0x40, 0x80), // 1
    Color32::from_rgb(0x00, 0x70, 0xe0), // 2
    Color32::from_rgb(0x1e, 0x96, 0x32), // 3
    Color32::from_rgb(0xff, 0xc8, 0x00), // 4
    Color32::from_rgb(0xff, 0x96, 0x00), // 5 弱
    Color32::from_rgb(0xff, 0x64, 0x00), // 5 強
    Color32::from_rgb(0xff, 0x00, 0x00), // 6 弱
    Color32::from_rgb(0xc0, 0x00, 0x00), // 6 強
    Color32::from_rgb(0x96, 0x00, 0xc8), // 7
];

/// 偵測框與 RTS 地震波的顏色（TREM-Lite `COLOR.BOX`）：綠、黃、紅。
pub const BOX: [Color32; 3] = [
    Color32::from_rgb(0x00, 0xdb, 0x00),
    Color32::from_rgb(0xea, 0xc1, 0x00),
    Color32::from_rgb(0xff, 0x00, 0x00),
];

/// 偵測框的顏色：1 級以下綠、2–3 級黃、4 級以上紅（TREM-Lite `LEVEL_COLOR`）。
pub fn box_color(level: u8) -> Color32 {
    match level {
        0..=1 => BOX[0],
        2..=3 => BOX[1],
        _ => BOX[2],
    }
}

/// 震度色塊上的文字色。
///
/// 4 級與 5 弱是亮黃／亮橘，白字看不清，改用黑字。
pub fn intensity_text_color(level: u8) -> Color32 {
    if matches!(level, 4 | 5) {
        Color32::from_rgb(0x1a, 0x1a, 0x1a)
    } else {
        TEXT
    }
}

/// 震度級數的短標籤。
///
/// 5 弱／5 強／6 弱／6 強用上下標符號，與舊版顯示一致。
pub fn intensity_label(level: u8) -> &'static str {
    match level {
        0 => "0",
        1 => "1",
        2 => "2",
        3 => "3",
        4 => "4",
        5 => "5⁻",
        6 => "5⁺",
        7 => "6⁻",
        8 => "6⁺",
        _ => "7",
    }
}

/// 把顏色加上透明度（`opacity` 0–1）。
pub fn fade(color: Color32, opacity: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(
        color.r(),
        color.g(),
        color.b(),
        (opacity.clamp(0.0, 1.0) * 255.0).round() as u8,
    )
}

/// 依 `t`（0–1）在 `from` 與 `to` 之間內插（預乘 alpha，從透明色淡入也正確）。
pub fn mix(from: Color32, to: Color32, t: f32) -> Color32 {
    from.lerp_to_gamma(to, t.clamp(0.0, 1.0))
}

/// 介面動畫時間（秒）。只在狀態切換後的過渡期間要求重繪，結束即停止，不影響待機耗用。
pub const ANIM_HOVER: f32 = 0.12;
/// 按下按鈕的加深回饋。
pub const ANIM_PRESS: f32 = 0.06;
/// 開關撥桿、分頁選取、箭頭方向等狀態切換。
pub const ANIM_TOGGLE: f32 = 0.16;
/// 卡片底色與位置過渡（報告卡選取、新卡插入讓位、事件卡標題換色）。
pub const ANIM_CARD: f32 = 0.15;

/// 右側資訊欄底板圓角。
pub const RADIUS_PANEL: CornerRadius = CornerRadius::same(14);
/// 卡片圓角。
pub const RADIUS_CARD: CornerRadius = CornerRadius::same(12);
/// 事件卡外框圓角（EEW、所在地預估）。
pub const RADIUS_BOX: CornerRadius = CornerRadius::same(12);
/// 卡片內層區塊圓角。
pub const RADIUS_INNER: CornerRadius = CornerRadius::same(10);
/// 震度方塊圓角（72px 方塊）。
pub const RADIUS_INTENSITY_BOX: CornerRadius = CornerRadius::same(12);
/// 按鈕、提示列等控制項圓角。
pub const RADIUS_CONTROL: CornerRadius = CornerRadius::same(8);
/// 列表項、小區塊圓角。
pub const RADIUS_ITEM: CornerRadius = CornerRadius::same(8);
/// 震度色塊圓角。
pub const RADIUS_BADGE: CornerRadius = CornerRadius::same(10);

/// 字體名稱 —— 對應 `main.rs` 的 `install_fonts` 註冊的字型。
pub const FONT_LATO: &str = "lato";
pub const FONT_LATO_BOLD: &str = "lato-bold";
pub const FONT_SYSTEM_CJK: &str = "system-cjk";
pub const FONT_SYSTEM_CJK_BOLD: &str = "system-cjk-bold";

/// 內文用 Lato（拉丁字母與數字），中文自動 fallback 到系統中文字型。
pub fn body(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

/// 粗體 —— 拉丁字母與數字用 Lato Bold，中文 fallback 到系統中文字型（粗體）。
pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(FONT_LATO_BOLD.into()))
}

/// 建立與舊版一致的深色 Visuals。
pub fn visuals() -> Visuals {
    let mut visuals = Visuals::dark();
    visuals.panel_fill = BACKGROUND;
    // 工具提示與彈出選單是比卡片再亮一階的實心灰（與 `town_tooltip` 一致）。
    visuals.window_fill = SURFACE;
    visuals.extreme_bg_color = BACKGROUND;
    visuals.faint_bg_color = BACKGROUND_VARIANT;
    visuals.override_text_color = Some(TEXT);
    visuals.window_stroke = Stroke::NONE;
    visuals.window_shadow = egui::epaint::Shadow::NONE;
    visuals.popup_shadow = egui::epaint::Shadow::NONE;
    visuals.window_corner_radius = RADIUS_CARD;
    visuals.selection.bg_fill = STATION.linear_multiply(0.6);
    visuals.selection.stroke = Stroke::new(1.0, Color32::from_rgb(0x8f, 0xd3, 0xff));

    // 舊版是扁平設計：所有狀態的陰影都關掉。
    for widget in [
        &mut visuals.widgets.noninteractive,
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.open,
    ] {
        widget.corner_radius = RADIUS_CONTROL;
        widget.bg_stroke = Stroke::NONE;
        widget.expansion = 0.0;
    }
    visuals.widgets.noninteractive.bg_fill = SURFACE_VARIANT;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, MUTED);
    visuals.widgets.inactive.bg_fill = SURFACE;
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    visuals.widgets.hovered.bg_fill = SURFACE.linear_multiply(1.25);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, TEXT);
    visuals.widgets.active.bg_fill = SURFACE.linear_multiply(1.5);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, TEXT);
    visuals
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mix_interpolates_endpoints_and_clamps() {
        let a = Color32::from_rgb(0x20, 0x40, 0x60);
        let b = Color32::from_rgb(0x80, 0xa0, 0xc0);
        assert_eq!(mix(a, b, 0.0), a);
        assert_eq!(mix(a, b, 1.0), b);
        assert_eq!(mix(a, b, -1.0), a);
        assert_eq!(mix(a, b, 2.0), b);
        // 從透明淡入時，alpha 也要跟著過渡（預乘 alpha 的線性內插）。
        let clear = Color32::TRANSPARENT;
        let solid = Color32::from_rgba_unmultiplied(255, 255, 255, 0x20);
        assert_eq!(mix(clear, solid, 0.5).a(), 0x10);
    }
}
