//! 配色與字體 —— TREM-Go 的設計系統。
//!
//! 深色藍灰底、玻璃卡片、單一強調色；顏色只用來表達資料（震度、警報、測站），
//! 介面本體保持中性。表面、邊框、圓角都集中在這裡，元件不再各自手寫色值。

use egui::{Color32, CornerRadius, FontFamily, FontId, Stroke, Visuals};

/// 應用程式背景（地圖的海域）。
pub const BACKGROUND: Color32 = Color32::from_rgb(0x0f, 0x13, 0x19);
/// 背景變體 —— 周邊國家的陸地。
pub const BACKGROUND_VARIANT: Color32 = Color32::from_rgb(0x16, 0x1b, 0x22);
/// 臺灣陸地的預設填色。
pub const LAND: Color32 = Color32::from_rgb(0x25, 0x2b, 0x34);
/// 玻璃卡片底色 —— 半透明，浮在地圖上會透出一點底圖。
pub const CARD: Color32 = Color32::from_rgba_unmultiplied_const(0x18, 0x1c, 0x23, 226);
/// 卡片懸停底色。
pub const CARD_HOVER: Color32 = Color32::from_rgba_unmultiplied_const(0x1f, 0x24, 0x2d, 236);
/// 卡片選取底色。
pub const CARD_SELECTED: Color32 = Color32::from_rgba_unmultiplied_const(0x20, 0x26, 0x31, 242);
/// 卡片邊框 —— 極淡的白色細線。
pub const CARD_BORDER: Color32 = Color32::from_rgba_unmultiplied_const(255, 255, 255, 22);
/// 表面 —— 卡片內的按鈕、膠囊、列表項。
pub const SURFACE: Color32 = Color32::from_rgb(0x2a, 0x31, 0x3b);
/// 卡片內層區塊（比卡片深一階的面板底色）。
pub const SURFACE_VARIANT: Color32 = Color32::from_rgb(0x1d, 0x22, 0x2a);

/// 主要文字。
pub const TEXT: Color32 = Color32::from_rgb(0xf4, 0xf6, 0xfa);
/// 次要文字（時間、單位、說明）。
pub const MUTED: Color32 = Color32::from_rgb(0xb7, 0xbf, 0xcc);
/// 更弱的文字（編號、註記）。
pub const FAINT: Color32 = Color32::from_rgb(0x7e, 0x87, 0x96);

/// 縣市邊界線。
pub const BORDER: Color32 = Color32::from_rgb(0x3a, 0x43, 0x50);
/// 鄉鎮邊界線（比縣市淡）。
pub const BORDER_TOWN: Color32 = Color32::from_rgb(0x2d, 0x35, 0x41);
/// EEW 時的鄉鎮邊框色。
pub const TOWN_OUTLINE: Color32 = Color32::from_rgb(0x8f, 0x9b, 0xb0);

/// 強調色 —— 選取、聚焦等互動狀態。
pub const ACCENT: Color32 = Color32::from_rgb(0x6f, 0xb7, 0xff);

/// 警報紅 —— EEW 卡片外框與波前圓。
pub const ALERT: Color32 = Color32::from_rgb(0xff, 0x2d, 0x2d);
/// 測站平常的藍點。
pub const STATION: Color32 = Color32::from_rgb(0x4c, 0x78, 0xff);
/// 沒在運作的測站。
pub const STATION_OFF: Color32 = Color32::from_rgb(0x4a, 0x51, 0x5d);

/// P 波波前圓（舊版 `#6bf`）。
pub const WAVE_P: Color32 = Color32::from_rgb(0x66, 0xbb, 0xff);
/// S 波波前圓 —— 注意報（舊版 `#ffa500`）。
pub const WAVE_S_WARN: Color32 = Color32::from_rgb(0xff, 0xa5, 0x00);
/// S 波波前圓 —— 警報，也是震央叉叉的顏色（舊版 `#f22`）。
pub const WAVE_S_ALERT: Color32 = Color32::from_rgb(0xff, 0x22, 0x22);

/// EEW 資訊卡的標題底色：注意報（舊版 `#fb0`，黑字）。
pub const EEW_WARN: Color32 = Color32::from_rgb(0xff, 0xbb, 0x00);
/// EEW 資訊卡的標題底色：警報（舊版 `#f22`）。
pub const EEW_ALERT: Color32 = Color32::from_rgb(0xff, 0x22, 0x22);
/// EEW 資訊卡的標題底色：取消。
pub const EEW_CANCEL: Color32 = Color32::from_rgb(0x4b, 0x55, 0x63);
/// EEW 卡片內層的深色區塊。
pub const DETAIL: Color32 = Color32::from_rgb(0x12, 0x16, 0x1c);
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

/// 卡片圓角。
pub const RADIUS_CARD: CornerRadius = CornerRadius::same(12);
/// EEW 資訊卡外框圓角。
pub const RADIUS_BOX: CornerRadius = CornerRadius::same(18);
/// EEW 資訊卡標題內層圓角。
pub const RADIUS_INNER: CornerRadius = CornerRadius::same(14);
/// EEW 震度方塊圓角（72px 方塊的 25%）。
pub const RADIUS_INTENSITY_BOX: CornerRadius = CornerRadius::same(18);
/// 膠囊按鈕圓角。
pub const RADIUS_PILL: CornerRadius = CornerRadius::same(18);
/// 列表項圓角。
pub const RADIUS_ITEM: CornerRadius = CornerRadius::same(10);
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

/// 建立與設計系統一致的深色 Visuals。
pub fn visuals() -> Visuals {
    let mut visuals = Visuals::dark();
    visuals.panel_fill = BACKGROUND;
    visuals.window_fill = SURFACE_VARIANT;
    visuals.extreme_bg_color = BACKGROUND;
    visuals.faint_bg_color = BACKGROUND_VARIANT;
    visuals.override_text_color = Some(TEXT);
    visuals.window_stroke = Stroke::new(1.0, CARD_BORDER);
    visuals.window_corner_radius = RADIUS_CARD;
    visuals.selection.bg_fill = ACCENT.linear_multiply(0.4);
    visuals.selection.stroke = Stroke::new(1.0, ACCENT);

    // 扁平設計：所有狀態的陰影都關掉。
    for widget in [
        &mut visuals.widgets.noninteractive,
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.open,
    ] {
        widget.corner_radius = RADIUS_PILL;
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
