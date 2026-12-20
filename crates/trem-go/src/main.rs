//! TREM-Go —— 桌面應用程式進入點。
//!
//! 資料來源：ExpTech Studio TREM（exptech.dev）。非官方資訊，
//! 以中央氣象署發布為準。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio;
mod clock;
mod eew;
mod estimate;
mod feed;
mod geo;
mod map;
mod theme;
mod travel;
mod triangulate;
mod wavefront;

use egui::{FontData, FontDefinitions, FontFamily};
use std::sync::Arc;

const LATO_REGULAR: &[u8] = include_bytes!("../assets/fonts/Lato-Regular.ttf");
const LATO_BOLD: &[u8] = include_bytes!("../assets/fonts/Lato-Bold.ttf");
const NOTO_SANS_TC: &[u8] = include_bytes!("../assets/fonts/NotoSansTC.ttf");

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("TREM-Go")
            .with_app_id("dev.exptech.trem-go")
            .with_inner_size([1280.0, 720.0])
            .with_min_inner_size([960.0, 600.0]),
        ..Default::default()
    };

    eframe::run_native(
        "TREM-Go",
        options,
        Box::new(|cc| {
            install_fonts(&cc.egui_ctx);
            cc.egui_ctx.set_visuals(theme::visuals());
            let app = app::TremGo::new(&cc.egui_ctx)?;
            Ok(Box::new(app) as Box<dyn eframe::App>)
        }),
    )
}

/// 註冊字型。
///
/// Lato 排拉丁字母與數字，Noto Sans TC 補中文 —— 與 TREM-Tauri 舊版的字體組合一致。
/// 兩者都編譯進執行檔，不依賴系統字型。
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        theme::FONT_LATO.to_string(),
        Arc::new(FontData::from_static(LATO_REGULAR)),
    );
    fonts.font_data.insert(
        theme::FONT_LATO_BOLD.to_string(),
        Arc::new(FontData::from_static(LATO_BOLD)),
    );
    fonts.font_data.insert(
        theme::FONT_NOTO.to_string(),
        Arc::new(FontData::from_static(NOTO_SANS_TC)),
    );

    // Lato 優先，Noto 當 fallback，最後才是 egui 內建字型。
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        let chain = fonts.families.entry(family).or_default();
        chain.insert(0, theme::FONT_NOTO.to_string());
        chain.insert(0, theme::FONT_LATO.to_string());
    }
    fonts.families.insert(
        FontFamily::Name(theme::FONT_LATO_BOLD.into()),
        vec![
            theme::FONT_LATO_BOLD.to_string(),
            theme::FONT_NOTO.to_string(),
        ],
    );

    ctx.set_fonts(fonts);
}
