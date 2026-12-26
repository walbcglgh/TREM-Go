//! TREM-Go —— 桌面應用程式進入點。
//!
//! 資料來源：ExpTech Studio TREM（exptech.dev）。非官方資訊，
//! 以中央氣象署發布為準。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio;
mod boxes;
mod clf;
mod clock;
mod config;
mod eew;
mod estimate;
mod feed;
mod geo;
mod map;
mod ml;
mod rts_audio;
mod theme;
mod travel;
mod tray;
mod triangulate;
mod update;
mod wavefront;

use auto_launch::{AutoLaunchBuilder, LinuxLaunchMode, MacOSLaunchMode, WindowsEnableMode};
use egui::{FontData, FontDefinitions, FontFamily};
use single_instance::SingleInstance;
use std::sync::Arc;

const LATO_REGULAR: &[u8] = include_bytes!("../assets/fonts/Lato-Regular.ttf");
const LATO_BOLD: &[u8] = include_bytes!("../assets/fonts/Lato-Bold.ttf");
const HUNINN: &[u8] = include_bytes!("../assets/fonts/jf-openhuninn-2.1.ttf");
const LOGO_PNG: &[u8] = include_bytes!("../assets/logo.png");

fn main() -> eframe::Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    // 只允許一個實例：Linux 用 abstract unix socket、Windows 用 mutex、
    // macOS 用 flock。guard 要留到程式結束。
    let Some(_instance) = acquire_instance() else {
        eprintln!("TREM-Go 已經在執行了。");
        return Ok(());
    };

    let config = config::Config::load();
    // 先記住執行檔路徑，再套用先前下載好的更新（驗簽、解壓、換執行檔）。
    // 換成功後立刻重新啟動，讓新版執行檔真正生效。
    update::remember_current_exe();
    if update::apply_staged(&config.update) {
        update::restart();
    }
    apply_autostart(config.behavior.start_with_system);

    // 從登入啟動項目（帶 `--start`）且沒開「開機啟動時顯示主視窗」時，
    // 先在背景縮到系統匣；更新重啟（`--restarted`）不算登入啟動。
    let args: Vec<String> = std::env::args().collect();
    let initial_hidden = args.iter().any(|arg| arg == "--start")
        && !args.iter().any(|arg| arg == update::RESTART_ARG)
        && !config.behavior.autostart_show_window;

    // 與 SVG 標誌同款的視窗／工作列圖示。
    let icon = eframe::icon_data::from_png_bytes(LOGO_PNG).expect("內建圖示解碼失敗");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("TREM-Go")
            .with_app_id("dev.exptech.trem-go")
            .with_icon(icon)
            .with_inner_size([1280.0, 720.0])
            .with_min_inner_size([960.0, 600.0]),
        ..Default::default()
    };

    eframe::run_native(
        "TREM-Go",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.add_plugin(FontAtlasWidthPlugin);
            install_fonts(&cc.egui_ctx);
            // 明確鎖定深色主題，否則系統是淺色時 egui 的視窗會用淺色 widgets。
            cc.egui_ctx.set_theme(egui::Theme::Dark);
            cc.egui_ctx.set_visuals(theme::visuals());
            cc.egui_ctx.style_mut_of(egui::Theme::Dark, |style| {
                style
                    .text_styles
                    .insert(egui::TextStyle::Heading, theme::bold(18.0));
                style
                    .text_styles
                    .insert(egui::TextStyle::Body, theme::body(15.0));
                style
                    .text_styles
                    .insert(egui::TextStyle::Button, theme::bold(14.0));
                style
                    .text_styles
                    .insert(egui::TextStyle::Small, theme::body(12.0));
            });
            let app = app::TremGo::new(&cc.egui_ctx, config, initial_hidden)?;
            Ok(Box::new(app) as Box<dyn eframe::App>)
        }),
    )
}

/// 取得單一實例鎖。
///
/// 由更新重啟時（帶 [`update::RESTART_ARG`]）舊實例可能還沒完全結束，
/// 這裡重試幾秒等它放掉鎖，避免新實例一起來就以為已經有別人在跑而退出。
fn acquire_instance() -> Option<SingleInstance> {
    let restarted = std::env::args().any(|arg| arg == update::RESTART_ARG);
    let attempts = if restarted { 50 } else { 1 };
    for attempt in 0..attempts {
        match SingleInstance::new("trem-go") {
            Ok(instance) if instance.is_single() => return Some(instance),
            Ok(_) => {}
            Err(error) => {
                eprintln!("單一實例檢查失敗：{error}");
                return None;
            }
        }
        if attempt + 1 < attempts {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    None
}

/// 依設定檔啟用或關閉開機自啟（寫入目前使用者的設定，不需要系統管理員）。
fn apply_autostart(enabled: bool) {
    let Ok(exe) = std::env::current_exe() else {
        log::warn!("抓不到執行檔路徑，略過開機自啟設定");
        return;
    };
    let Some(path) = exe.to_str() else {
        log::warn!("執行檔路徑不是 UTF-8，略過開機自啟設定");
        return;
    };
    let auto = AutoLaunchBuilder::new()
        .set_app_name("TREM-Go")
        .set_app_path(path)
        .set_linux_launch_mode(LinuxLaunchMode::XdgAutostart)
        .set_macos_launch_mode(MacOSLaunchMode::LaunchAgent)
        .set_windows_enable_mode(WindowsEnableMode::CurrentUser)
        .set_args(&["--start"])
        .build();
    let auto = match auto {
        Ok(auto) => auto,
        Err(error) => {
            log::warn!("開機自啟初始化失敗：{error}");
            return;
        }
    };
    let result = if enabled {
        auto.enable()
    } else {
        auto.disable()
    };
    if let Err(error) = result {
        log::warn!("開機自啟設定失敗：{error}");
    }
}

/// 註冊字型。
///
/// Lato 排拉丁字母與數字，jf open 粉圓（open huninn 2.1）補中文 ——
/// 限制字型 atlas 寬度上限為 2048。
///
/// epaint 預設直接拿後端的 `max_texture_side` 當 atlas 寬度（OpenGL `GL_MAX_TEXTURE_SIZE`
/// 在桌面顯卡常見 16384），而 atlas 在 CPU 端用 RGBA `ColorImage` 保存、驅動端還有一份
/// 系統記憶體備份：寬度 16384 時高度只要長到 256–512 就會多吃 30–60 MB 記憶體。
/// 2048 寬的容量（最高 2048×2048）對介面字數綽綽有餘，能省下大量記憶體與上傳頻寬。
struct FontAtlasWidthPlugin;

impl egui::plugin::Plugin for FontAtlasWidthPlugin {
    fn debug_name(&self) -> &'static str {
        "font-atlas-width"
    }

    fn input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        const CAP: usize = 2048;
        input.max_texture_side = Some(input.max_texture_side.unwrap_or(CAP).min(CAP));
    }
}

/// 粉圓是圓體、只有單一字重，中文粗體沿用同一字重（拉丁與數字仍用 Lato Bold）。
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
        theme::FONT_HUNINN.to_string(),
        Arc::new(FontData::from_static(HUNINN)),
    );

    // Lato 優先，粉圓當 fallback，最後才是 egui 內建字型。
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        let chain = fonts.families.entry(family).or_default();
        chain.insert(0, theme::FONT_HUNINN.to_string());
        chain.insert(0, theme::FONT_LATO.to_string());
    }
    fonts.families.insert(
        FontFamily::Name(theme::FONT_LATO_BOLD.into()),
        vec![
            theme::FONT_LATO_BOLD.to_string(),
            theme::FONT_HUNINN.to_string(),
        ],
    );

    ctx.set_fonts(fonts);
}
