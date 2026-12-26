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
mod png;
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
const LOGO_PNG: &[u8] = include_bytes!("../assets/logo.png");

/// 截圖模式的預設等待時間（毫秒）：讓字型、地圖圖磚與報告有時間畫出來。
const SCREENSHOT_DELAY_MS: u64 = 1500;

/// 截圖模式參數（`--screenshot <檔案>`，可搭配 `--screenshot-delay <毫秒>`）。
struct ScreenshotArgs {
    path: std::path::PathBuf,
    delay: std::time::Duration,
}

/// 在命令列參數中找 `--flag 值` 或 `--flag=值`；重複指定視為錯誤。
fn arg_value<'a>(args: &'a [String], flag: &str) -> Result<Option<&'a str>, String> {
    let prefix = format!("{flag}=");
    let mut found = None;
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        let value = if arg == flag {
            let Some(value) = args.get(index + 1) else {
                return Err(format!("{flag} 缺少參數值"));
            };
            index += 2;
            Some(value.as_str())
        } else if let Some(value) = arg.strip_prefix(&prefix) {
            index += 1;
            Some(value)
        } else {
            index += 1;
            None
        };
        let Some(value) = value else {
            continue;
        };
        if found.replace(value).is_some() {
            return Err(format!("{flag} 重複指定"));
        }
    }
    Ok(found)
}

/// 解析截圖模式參數；沒給 `--screenshot` 時回傳 `None`（一般啟動）。
fn parse_screenshot_args(args: &[String]) -> Result<Option<ScreenshotArgs>, String> {
    let Some(path) = arg_value(args, "--screenshot")? else {
        return Ok(None);
    };
    if path.is_empty() {
        return Err("--screenshot 需要檔案路徑".to_string());
    }
    let delay_ms = match arg_value(args, "--screenshot-delay")? {
        Some(text) => text
            .parse::<u64>()
            .map_err(|_| format!("--screenshot-delay 需要非負整數毫秒，收到「{text}」"))?,
        None => SCREENSHOT_DELAY_MS,
    };
    Ok(Some(ScreenshotArgs {
        path: std::path::PathBuf::from(path),
        delay: std::time::Duration::from_millis(delay_ms),
    }))
}

fn main() -> eframe::Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let args: Vec<String> = std::env::args().collect();
    let screenshot = match parse_screenshot_args(&args) {
        Ok(screenshot) => screenshot,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(2);
        }
    };
    let screenshot_mode = screenshot.is_some();

    // 只允許一個實例：Linux 用 abstract unix socket、Windows 用 mutex、
    // macOS 用 flock。guard 要留到程式結束。截圖模式短暫開窗、不寫設定，
    // 不搶單一實例鎖，可以邊開著 TREM-Go 邊截圖。
    let _instance: Option<SingleInstance> = if screenshot_mode {
        None
    } else {
        acquire_instance()
    };
    if !screenshot_mode && _instance.is_none() {
        eprintln!("TREM-Go 已經在執行了。");
        return Ok(());
    }

    let config = config::Config::load();
    // 截圖模式只讀設定、不改系統狀態：不套用更新、不重啟、不動開機自啟。
    if !screenshot_mode {
        // 先記住執行檔路徑，再套用先前下載好的更新（驗簽、解壓、換執行檔）。
        // 換成功後立刻重新啟動，讓新版執行檔真正生效。
        update::remember_current_exe();
        if update::apply_staged(&config.update) {
            update::restart();
        }
        apply_autostart(config.behavior.start_with_system);
    }

    // 從登入啟動項目（帶 `--start`）且沒開「開機啟動時顯示主視窗」時，
    // 先在背景縮到系統匣；更新重啟（`--restarted`）不算登入啟動。
    let initial_hidden = !screenshot_mode
        && args.iter().any(|arg| arg == "--start")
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
            let mut app = app::TremGo::new(&cc.egui_ctx, config, initial_hidden)?;
            if let Some(screenshot) = screenshot {
                app.schedule_screenshot(screenshot.path, screenshot.delay);
            }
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

/// 限制字型 atlas 寬度上限為 2048（無論用哪種字型都保留）。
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

/// 系統中文字型檔與挑選字臉（face）的偏好。
struct CjkCandidate {
    path: std::path::PathBuf,
    /// 偏好的字族名稱，順序即優先順序（例如先挑 `Noto Sans CJK TC` 再考慮 `JP`）。
    families: &'static [&'static str],
    /// fontconfig 直接給的字臉索引（若有），優先於名稱比對。
    face_hint: Option<u32>,
}

impl CjkCandidate {
    fn new(path: impl Into<std::path::PathBuf>, families: &'static [&'static str]) -> Self {
        Self {
            path: path.into(),
            families,
            face_hint: None,
        }
    }
}

type MappedFont = (Arc<memmap2::Mmap>, u32);

/// 註冊字型：拉丁字母與數字用 Lato，中文用系統中文字型。
///
/// 系統字型檔用唯讀 memory-map 映射，不整份讀進私有堆：頁面按需載入、可與其他使用
/// 同字型的程式共用，記憶體吃緊時 OS 也能直接回收檔案頁。粗體若找不到獨立檔案會直接
/// 共用正規字重的映射（不額外多映射一份）。找不到系統中文字型時退回 egui 內建字型。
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

    let cjk_regular = load_system_cjk(false);
    let cjk_bold = load_system_cjk(true).or_else(|| cjk_regular.clone());

    if let Some((mmap, index)) = &cjk_regular {
        let blob: Arc<dyn AsRef<[u8]> + Send + Sync> = mmap.clone();
        fonts.font_data.insert(
            theme::FONT_SYSTEM_CJK.to_string(),
            Arc::new(FontData::from_blob(blob, *index)),
        );
    }
    if let Some((mmap, index)) = &cjk_bold {
        let blob: Arc<dyn AsRef<[u8]> + Send + Sync> = mmap.clone();
        fonts.font_data.insert(
            theme::FONT_SYSTEM_CJK_BOLD.to_string(),
            Arc::new(FontData::from_blob(blob, *index)),
        );
    }

    // Lato 優先排拉丁字母與數字，系統中文字型接在第二位，最後才是 egui 內建字型。
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        let chain = fonts.families.entry(family).or_default();
        if cjk_regular.is_some() {
            let pos = chain.len().min(1);
            chain.insert(pos, theme::FONT_SYSTEM_CJK.to_string());
        }
        chain.insert(0, theme::FONT_LATO.to_string());
    }

    let mut bold_chain = vec![theme::FONT_LATO_BOLD.to_string()];
    if cjk_bold.is_some() {
        bold_chain.push(theme::FONT_SYSTEM_CJK_BOLD.to_string());
    }
    // 補上 egui 內建備援（例如 emoji），略過已經在鏈裡的 Lato 與系統中文字型。
    if let Some(defaults) = fonts.families.get(&FontFamily::Proportional) {
        for name in defaults {
            if !bold_chain.contains(name) && name.as_str() != theme::FONT_SYSTEM_CJK {
                bold_chain.push(name.clone());
            }
        }
    }
    fonts
        .families
        .insert(FontFamily::Name(theme::FONT_LATO_BOLD.into()), bold_chain);

    ctx.set_fonts(fonts);
}

fn load_system_cjk(bold: bool) -> Option<MappedFont> {
    cjk_candidates(bold)
        .iter()
        .find_map(|candidate| map_cjk_candidate(candidate, bold))
}

fn map_cjk_candidate(candidate: &CjkCandidate, bold: bool) -> Option<MappedFont> {
    let file = std::fs::File::open(&candidate.path).ok()?;
    // SAFETY: 只建立唯讀映射且不寫回；系統字型檔在系統運作期間不會被截斷或覆寫。
    let mmap = unsafe { memmap2::MmapOptions::new().map(&file) }.ok()?;
    let index = pick_face_index(&mmap, candidate.families, bold, candidate.face_hint)?;
    Some((Arc::new(mmap), index))
}

#[cfg(windows)]
fn cjk_candidates(bold: bool) -> Vec<CjkCandidate> {
    let fonts_dir = std::env::var_os("WINDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"))
        .join("Fonts");
    if bold {
        vec![
            CjkCandidate::new(
                fonts_dir.join("msjhbd.ttc"),
                &["Microsoft JhengHei", "微軟正黑體"],
            ),
            CjkCandidate::new(
                fonts_dir.join("msyhbd.ttc"),
                &["Microsoft YaHei", "微軟雅黑"],
            ),
        ]
    } else {
        vec![
            CjkCandidate::new(
                fonts_dir.join("msjh.ttc"),
                &["Microsoft JhengHei", "微軟正黑體"],
            ),
            CjkCandidate::new(fonts_dir.join("msyh.ttc"), &["Microsoft YaHei", "微軟雅黑"]),
            CjkCandidate::new(
                fonts_dir.join("mingliu.ttc"),
                &["PMingLiU", "MingLiU", "細明體"],
            ),
        ]
    }
}

#[cfg(target_os = "macos")]
fn cjk_candidates(bold: bool) -> Vec<CjkCandidate> {
    // PingFang 的粗體（Semibold 600）與 Regular 在同一個 .ttc，靠 usWeightClass 挑。
    let mut list = vec![CjkCandidate::new(
        "/System/Library/Fonts/PingFang.ttc",
        &["PingFang TC"],
    )];
    list.push(CjkCandidate::new(
        "/System/Library/Fonts/STHeiti Medium.ttc",
        &["Heiti TC", "STHeiti"],
    ));
    if !bold {
        list.push(CjkCandidate::new(
            "/System/Library/Fonts/STHeiti Light.ttc",
            &["Heiti TC", "STHeiti"],
        ));
    }
    list
}

#[cfg(target_os = "linux")]
fn cjk_candidates(bold: bool) -> Vec<CjkCandidate> {
    let pattern = if bold {
        "sans-serif:lang=zh-tw:weight=bold"
    } else {
        "sans-serif:lang=zh-tw:weight=regular"
    };
    let mut list: Vec<CjkCandidate> = fc_match_candidate(pattern).into_iter().collect();
    let file_name = if bold {
        "NotoSansCJK-Bold.ttc"
    } else {
        "NotoSansCJK-Regular.ttc"
    };
    let noto_families: &[&str] = &["Noto Sans CJK TC", "Noto Sans CJK", "Noto Sans CJK JP"];
    for dir in [
        "/usr/share/fonts/opentype/noto",
        "/usr/share/fonts/noto-cjk",
        "/usr/share/fonts/truetype/noto",
    ] {
        list.push(CjkCandidate::new(
            std::path::Path::new(dir).join(file_name),
            noto_families,
        ));
    }
    if !bold {
        list.push(CjkCandidate::new(
            "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
            &["WenQuanYi Micro Hei", "WenQuanYi Zen Hei"],
        ));
        list.push(CjkCandidate::new(
            "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
            &["Droid Sans Fallback"],
        ));
    }
    list
}

#[cfg(target_os = "linux")]
fn fc_match_candidate(pattern: &str) -> Option<CjkCandidate> {
    let output = std::process::Command::new("fc-match")
        .arg("-f")
        .arg("%{file}\n%{index}\n")
        .arg(pattern)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let mut lines = text.lines();
    let path = std::path::PathBuf::from(lines.next()?.trim());
    let index = lines
        .next()
        .and_then(|line| line.trim().parse::<u32>().ok());
    (path.is_absolute() && path.is_file()).then_some(CjkCandidate {
        path,
        families: &[],
        face_hint: index,
    })
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn cjk_candidates(_bold: bool) -> Vec<CjkCandidate> {
    Vec::new()
}

/// 在字型檔（支援 `.ttf`／`.otf`／`.ttc`）裡挑出最合適的字臉索引。
///
/// 只考慮的確涵蓋常用繁中字（`地`、`震`）的字臉，避免 `fc-match` 在沒裝中文字型時
/// 退回拉丁字型。比對順序：fontconfig 索引 → 偏好字族名稱順序 → 字重接近程度 → 索引。
fn pick_face_index(
    bytes: &[u8],
    families: &[&str],
    bold: bool,
    face_hint: Option<u32>,
) -> Option<u32> {
    if let Some(hint) = face_hint {
        if sfnt_offset(bytes, hint).is_some() && covers_traditional_chinese(bytes, hint) {
            return Some(hint);
        }
    }
    let count = face_count(bytes)?;
    let target_weight: u32 = if bold { 700 } else { 400 };
    (0..count)
        .filter_map(|index| {
            let index_u32 = u32::try_from(index).ok()?;
            if !covers_traditional_chinese(bytes, index_u32) {
                return None;
            }
            let rank = family_rank(bytes, index_u32, families).unwrap_or(families.len());
            let weight = u32::from(us_weight_class(bytes, index_u32).unwrap_or(400));
            let weight_diff = weight.abs_diff(target_weight);
            Some(((rank, weight_diff, index), index_u32))
        })
        .min_by_key(|(score, _)| *score)
        .map(|(_, index)| index)
}

fn covers_traditional_chinese(bytes: &[u8], index: u32) -> bool {
    cmap_glyph(bytes, index, u32::from('地')).is_some()
        && cmap_glyph(bytes, index, u32::from('震')).is_some()
}

fn be_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    let end = offset.checked_add(2)?;
    let slice = bytes.get(offset..end)?;
    Some(u16::from_be_bytes(slice.try_into().ok()?))
}

fn be_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let end = offset.checked_add(4)?;
    let slice = bytes.get(offset..end)?;
    Some(u32::from_be_bytes(slice.try_into().ok()?))
}

fn is_sfnt_version(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x00\x01\x00\x00")
        || bytes.starts_with(b"OTTO")
        || bytes.starts_with(b"true")
        || bytes.starts_with(b"typ1")
}

fn face_count(bytes: &[u8]) -> Option<usize> {
    if bytes.starts_with(b"ttcf") {
        let count = usize::try_from(be_u32(bytes, 8)?).ok()?;
        let dir_end = count.checked_mul(4)?.checked_add(12)?;
        (count > 0 && dir_end <= bytes.len()).then_some(count)
    } else {
        sfnt_offset(bytes, 0).map(|_| 1)
    }
}

fn sfnt_offset(bytes: &[u8], index: u32) -> Option<usize> {
    if bytes.starts_with(b"ttcf") {
        if index >= be_u32(bytes, 8)? {
            return None;
        }
        let pos = usize::try_from(index)
            .ok()?
            .checked_mul(4)?
            .checked_add(12)?;
        let offset = usize::try_from(be_u32(bytes, pos)?).ok()?;
        (offset.checked_add(12)? <= bytes.len()).then_some(offset)
    } else if index == 0 && bytes.len() >= 12 && is_sfnt_version(bytes) {
        Some(0)
    } else {
        None
    }
}

fn table_range(bytes: &[u8], sfnt: usize, tag: &[u8; 4]) -> Option<(usize, usize)> {
    let count = usize::from(be_u16(bytes, sfnt.checked_add(4)?)?);
    (0..count).find_map(|i| {
        let rec = sfnt.checked_add(12)?.checked_add(i.checked_mul(16)?)?;
        let tag_end = rec.checked_add(4)?;
        if bytes.get(rec..tag_end)? != tag.as_slice() {
            return None;
        }
        let offset = usize::try_from(be_u32(bytes, rec.checked_add(8)?)?).ok()?;
        let len = usize::try_from(be_u32(bytes, rec.checked_add(12)?)?).ok()?;
        (offset.checked_add(len)? <= bytes.len()).then_some((offset, len))
    })
}

fn us_weight_class(bytes: &[u8], index: u32) -> Option<u16> {
    let sfnt = sfnt_offset(bytes, index)?;
    let (os2, len) = table_range(bytes, sfnt, b"OS/2")?;
    if len < 6 {
        return None;
    }
    be_u16(bytes, os2.checked_add(4)?)
}

fn family_rank(bytes: &[u8], index: u32, families: &[&str]) -> Option<usize> {
    if families.is_empty() {
        return Some(0);
    }
    let sfnt = sfnt_offset(bytes, index)?;
    let (name, name_len) = table_range(bytes, sfnt, b"name")?;
    let table_end = name.checked_add(name_len)?;
    let count = usize::from(be_u16(bytes, name.checked_add(2)?)?);
    let str_off = usize::from(be_u16(bytes, name.checked_add(4)?)?);
    let strings = name.checked_add(str_off)?;
    let records = name.checked_add(6)?;
    families.iter().position(|target| {
        (0..count).any(|i| name_record_matches(bytes, records, strings, table_end, i, target))
    })
}

fn name_record_matches(
    bytes: &[u8],
    records: usize,
    strings: usize,
    table_end: usize,
    i: usize,
    target: &str,
) -> bool {
    let Some(rec) = i.checked_mul(12).and_then(|o| records.checked_add(o)) else {
        return false;
    };
    if rec.checked_add(12).is_none_or(|end| end > table_end) {
        return false;
    }
    let (Some(platform), Some(name_id), Some(len), Some(off)) = (
        be_u16(bytes, rec),
        be_u16(bytes, rec + 6),
        be_u16(bytes, rec + 8),
        be_u16(bytes, rec + 10),
    ) else {
        return false;
    };
    if name_id != 1 && name_id != 16 {
        return false;
    }
    let Some(start) = usize::from(off).checked_add(strings) else {
        return false;
    };
    let Some(end) = start.checked_add(usize::from(len)) else {
        return false;
    };
    if end > table_end {
        return false;
    }
    let Some(raw) = bytes.get(start..end) else {
        return false;
    };
    if platform == 1 {
        return std::str::from_utf8(raw).is_ok_and(|s| s == target);
    }
    if platform != 0 && platform != 3 {
        return false;
    }
    let (pairs, _) = raw.as_chunks::<2>();
    let units: Vec<u16> = pairs.iter().map(|pair| u16::from_be_bytes(*pair)).collect();
    String::from_utf16(&units).is_ok_and(|s| s == target)
}

/// 回傳非零 glyph id；`.notdef`（0）與未對應的字元一律回傳 `None`。
fn cmap_glyph(bytes: &[u8], index: u32, code: u32) -> Option<u32> {
    let sfnt = sfnt_offset(bytes, index)?;
    let (cmap, cmap_len) = table_range(bytes, sfnt, b"cmap")?;
    let cmap_end = cmap.checked_add(cmap_len)?;
    let count = usize::from(be_u16(bytes, cmap.checked_add(2)?)?);
    (0..count).find_map(|i| {
        let rec = i
            .checked_mul(8)
            .and_then(|o| cmap.checked_add(4)?.checked_add(o))?;
        if rec.checked_add(8)? > cmap_end {
            return None;
        }
        let sub_rel = usize::try_from(be_u32(bytes, rec.checked_add(4)?)?).ok()?;
        let sub = cmap.checked_add(sub_rel)?;
        subtable_glyph(bytes, sub, cmap_end, code)
    })
}

fn subtable_glyph(bytes: &[u8], sub: usize, limit: usize, code: u32) -> Option<u32> {
    match be_u16(bytes, sub)? {
        12 => {
            let len = usize::try_from(be_u32(bytes, sub.checked_add(4)?)?).ok()?;
            if sub.checked_add(len)? > limit || code > 0x10_FFFF {
                return None;
            }
            let groups = usize::try_from(be_u32(bytes, sub.checked_add(12)?)?).ok()?;
            if groups.checked_mul(12)?.checked_add(16)? > len {
                return None;
            }
            let (mut lo, mut hi) = (0usize, groups);
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                let g = mid.checked_mul(12)?.checked_add(sub)?.checked_add(16)?;
                let start = be_u32(bytes, g)?;
                let end = be_u32(bytes, g.checked_add(4)?)?;
                if code < start {
                    hi = mid;
                } else if code > end {
                    lo = mid + 1;
                } else {
                    let gid = be_u32(bytes, g.checked_add(8)?)?.checked_add(code - start)?;
                    return (gid != 0).then_some(gid);
                }
            }
            None
        }
        4 => {
            let code_u16 = u16::try_from(code).ok()?;
            let len = usize::from(be_u16(bytes, sub.checked_add(2)?)?);
            if sub.checked_add(len)? > limit {
                return None;
            }
            let table_end = sub.checked_add(len)?;
            let seg_count = usize::from(be_u16(bytes, sub.checked_add(6)?)?) / 2;
            if seg_count == 0 {
                return None;
            }
            let end_code = sub.checked_add(14)?;
            let start_code = end_code
                .checked_add(seg_count.checked_mul(2)?)?
                .checked_add(2)?;
            let id_delta = start_code.checked_add(seg_count.checked_mul(2)?)?;
            let id_range = id_delta.checked_add(seg_count.checked_mul(2)?)?;
            if id_range.checked_add(seg_count.checked_mul(2)?)? > table_end {
                return None;
            }
            // endCode 遞增排序，找第一個 endCode >= code 的區段。
            let (mut lo, mut hi) = (0usize, seg_count);
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                let pos = mid.checked_mul(2)?.checked_add(end_code)?;
                if code_u16 <= be_u16(bytes, pos)? {
                    hi = mid;
                } else {
                    lo = mid + 1;
                }
            }
            if lo >= seg_count {
                return None;
            }
            let offset2 = lo.checked_mul(2)?;
            let start = be_u16(bytes, start_code.checked_add(offset2)?)?;
            if code_u16 < start {
                return None;
            }
            let delta = be_u16(bytes, id_delta.checked_add(offset2)?)?;
            let ro_pos = id_range.checked_add(offset2)?;
            let ro = be_u16(bytes, ro_pos)?;
            if ro == 0 {
                let gid = code_u16.wrapping_add(delta);
                return (gid != 0).then_some(u32::from(gid));
            }
            let span = usize::from(code_u16 - start).checked_mul(2)?;
            let gid_addr = ro_pos.checked_add(usize::from(ro))?.checked_add(span)?;
            if gid_addr.checked_add(2)? > table_end {
                return None;
            }
            let stored = be_u16(bytes, gid_addr)?;
            if stored == 0 {
                return None;
            }
            let gid = stored.wrapping_add(delta);
            (gid != 0).then_some(u32::from(gid))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_u16(out: &mut Vec<u8>, value: u16) {
        out.extend_from_slice(&value.to_be_bytes());
    }

    fn push_u32(out: &mut Vec<u8>, value: u32) {
        out.extend_from_slice(&value.to_be_bytes());
    }

    fn build_sfnt(base: usize, tables: &[([u8; 4], Vec<u8>)]) -> Vec<u8> {
        let header_len = 12 + 16 * tables.len();
        let mut records = Vec::new();
        let mut body = Vec::new();
        for (tag, data) in tables {
            while body.len() % 4 != 0 {
                body.push(0);
            }
            let offset = base + header_len + body.len();
            records.extend_from_slice(tag);
            push_u32(&mut records, 0); // checkSum：測試字型不需要校驗和，但欄位必須佔滿 16 bytes
            push_u32(&mut records, u32::try_from(offset).unwrap());
            push_u32(&mut records, u32::try_from(data.len()).unwrap());
            body.extend_from_slice(data);
            while body.len() % 4 != 0 {
                body.push(0);
            }
        }
        let mut out = Vec::new();
        out.extend_from_slice(b"\x00\x01\x00\x00");
        push_u16(&mut out, u16::try_from(tables.len()).unwrap());
        out.extend_from_slice(&[0u8; 6]);
        out.extend_from_slice(&records);
        out.extend_from_slice(&body);
        out
    }

    fn cmap_format12_table(glyphs: &[(u32, u32)]) -> Vec<u8> {
        let mut sorted = glyphs.to_vec();
        sorted.sort_by_key(|(code, _)| *code);
        let mut sub = Vec::new();
        push_u16(&mut sub, 12);
        push_u16(&mut sub, 0);
        push_u32(&mut sub, u32::try_from(16 + 12 * sorted.len()).unwrap());
        push_u32(&mut sub, 0);
        push_u32(&mut sub, u32::try_from(sorted.len()).unwrap());
        for (code, gid) in sorted {
            push_u32(&mut sub, code);
            push_u32(&mut sub, code);
            push_u32(&mut sub, gid);
        }
        let mut table = Vec::new();
        push_u16(&mut table, 0);
        push_u16(&mut table, 1);
        push_u16(&mut table, 3);
        push_u16(&mut table, 10);
        push_u32(&mut table, 12);
        table.extend_from_slice(&sub);
        table
    }

    fn face_sfnt(base: usize, weight: u16, family: &str, glyphs: &[(u32, u32)]) -> Vec<u8> {
        let mut os2 = vec![0u8; 8];
        os2[4..6].copy_from_slice(&weight.to_be_bytes());
        let units: Vec<u16> = family.encode_utf16().collect();
        let mut name = Vec::new();
        push_u16(&mut name, 0);
        push_u16(&mut name, 1);
        push_u16(&mut name, 18);
        push_u16(&mut name, 3);
        push_u16(&mut name, 1);
        push_u16(&mut name, 0x0409);
        push_u16(&mut name, 1);
        push_u16(&mut name, u16::try_from(units.len() * 2).unwrap());
        push_u16(&mut name, 0);
        for unit in units {
            push_u16(&mut name, unit);
        }
        build_sfnt(
            base,
            &[
                (*b"OS/2", os2),
                (*b"name", name),
                (*b"cmap", cmap_format12_table(glyphs)),
            ],
        )
    }

    type TestFace<'a> = (u16, &'a str, &'a [(u32, u32)]);

    fn build_ttc(faces: &[TestFace<'_>]) -> Vec<u8> {
        let mut base = 12 + 4 * faces.len();
        let mut offsets = Vec::new();
        let mut sfnts = Vec::new();
        for (weight, family, glyphs) in faces {
            if base % 4 != 0 {
                base += 4 - (base % 4);
            }
            offsets.push(u32::try_from(base).unwrap());
            let sfnt = face_sfnt(base, *weight, family, glyphs);
            base += sfnt.len();
            sfnts.push(sfnt);
        }
        let mut out = Vec::new();
        out.extend_from_slice(b"ttcf");
        push_u32(&mut out, 0x0001_0000);
        push_u32(&mut out, u32::try_from(faces.len()).unwrap());
        for off in offsets {
            push_u32(&mut out, off);
        }
        for sfnt in sfnts {
            while out.len() % 4 != 0 {
                out.push(0);
            }
            out.extend_from_slice(&sfnt);
        }
        out
    }

    #[test]
    fn cmap_format4_handles_segments_ranges_and_notdef() {
        let seg_count: u16 = 3;
        let mut sub = Vec::new();
        push_u16(&mut sub, 4);
        push_u16(&mut sub, 42);
        push_u16(&mut sub, 0);
        push_u16(&mut sub, seg_count * 2);
        push_u16(&mut sub, 4);
        push_u16(&mut sub, 1);
        push_u16(&mut sub, 2);
        // endCode: A..C、地、0xFFFF 哨兵
        push_u16(&mut sub, 0x0043);
        push_u16(&mut sub, '地' as u16);
        push_u16(&mut sub, 0xFFFF);
        push_u16(&mut sub, 0);
        // startCode
        push_u16(&mut sub, 0x0041);
        push_u16(&mut sub, '地' as u16);
        push_u16(&mut sub, 0xFFFF);
        // idDelta: 'A' -> glyph 10；'地' -> glyph 5 + 100 = 105；哨兵回繞成 0
        push_u16(&mut sub, 10u16.wrapping_sub(0x0041));
        push_u16(&mut sub, 100);
        push_u16(&mut sub, 1);
        // idRangeOffset: 第 1 段為 0（用 delta），第 2 段跳 4 bytes 到 glyphIdArray
        push_u16(&mut sub, 0);
        push_u16(&mut sub, 4);
        push_u16(&mut sub, 0);
        // glyphIdArray
        push_u16(&mut sub, 5);
        assert_eq!(sub.len(), 42);

        let mut cmap = Vec::new();
        push_u16(&mut cmap, 0);
        push_u16(&mut cmap, 1);
        push_u16(&mut cmap, 3);
        push_u16(&mut cmap, 1);
        push_u32(&mut cmap, 12);
        cmap.extend_from_slice(&sub);
        let font = build_sfnt(0, &[(*b"cmap", cmap)]);

        assert_eq!(cmap_glyph(&font, 0, 0x41), Some(10));
        assert_eq!(cmap_glyph(&font, 0, 0x43), Some(12));
        assert_eq!(cmap_glyph(&font, 0, u32::from('地')), Some(105));
        assert_eq!(cmap_glyph(&font, 0, 0x44), None);
        assert_eq!(cmap_glyph(&font, 0, 0xFFFF), None);
        assert_eq!(cmap_glyph(&font, 0, 0x20_000), None);
    }

    #[test]
    fn embedded_lato_is_valid_sfnt_without_cjk() {
        assert_eq!(face_count(LATO_REGULAR), Some(1));
        assert!(cmap_glyph(LATO_REGULAR, 0, u32::from('A')).is_some());
        assert!(cmap_glyph(LATO_REGULAR, 0, u32::from('1')).is_some());
        assert_eq!(cmap_glyph(LATO_REGULAR, 0, u32::from('地')), None);
        assert!(!covers_traditional_chinese(LATO_REGULAR, 0));
        assert_eq!(pick_face_index(LATO_REGULAR, &["Lato"], false, None), None);
    }

    #[test]
    fn ttc_prefers_traditional_chinese_family_and_weight() {
        let jp_glyphs = [(u32::from('地'), 3), (u32::from('震'), 4)];
        let tc_glyphs = [(u32::from('地'), 5), (u32::from('震'), 6)];
        let ttc = build_ttc(&[
            (400, "Noto Sans CJK JP", &jp_glyphs),
            (400, "Noto Sans CJK TC", &tc_glyphs),
            (700, "Noto Sans CJK TC", &tc_glyphs),
        ]);
        let families = ["Noto Sans CJK TC", "Noto Sans CJK"];
        assert_eq!(pick_face_index(&ttc, &families, false, None), Some(1));
        assert_eq!(pick_face_index(&ttc, &families, true, None), Some(2));
        // fontconfig 明確指定的 face_hint 優先，但仍須涵蓋中文。
        assert_eq!(pick_face_index(&ttc, &[], false, Some(0)), Some(0));
        assert_eq!(pick_face_index(&ttc, &families, false, Some(9)), Some(1));
        assert_eq!(cmap_glyph(&ttc, 2, u32::from('地')), Some(5));
        assert_eq!(cmap_glyph(&ttc, 3, u32::from('地')), None);
    }

    #[test]
    fn ttc_skips_font_without_traditional_chinese() {
        let partial = [(u32::from('地'), 3)];
        let ttc = build_ttc(&[(400, "Latin Only", &partial)]);
        assert_eq!(pick_face_index(&ttc, &["Latin Only"], false, None), None);
    }

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_string()).collect()
    }

    #[test]
    fn screenshot_args_parse_path_and_delay() {
        let parsed = parse_screenshot_args(&args(&["trem-go", "--screenshot", "out.png"]))
            .unwrap()
            .unwrap();
        assert_eq!(parsed.path, std::path::PathBuf::from("out.png"));
        assert_eq!(
            parsed.delay,
            std::time::Duration::from_millis(SCREENSHOT_DELAY_MS)
        );

        let parsed = parse_screenshot_args(&args(&[
            "trem-go",
            "--screenshot=shot.png",
            "--screenshot-delay=250",
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(parsed.path, std::path::PathBuf::from("shot.png"));
        assert_eq!(parsed.delay, std::time::Duration::from_millis(250));

        assert!(parse_screenshot_args(&args(&["trem-go", "--start"]))
            .unwrap()
            .is_none());
    }

    #[test]
    fn screenshot_args_reject_missing_or_invalid_values() {
        assert!(parse_screenshot_args(&args(&["trem-go", "--screenshot"])).is_err());
        assert!(parse_screenshot_args(&args(&["trem-go", "--screenshot="])).is_err());
        assert!(parse_screenshot_args(&args(&[
            "trem-go",
            "--screenshot",
            "out.png",
            "--screenshot-delay",
            "abc",
        ]))
        .is_err());
        assert!(parse_screenshot_args(&args(&[
            "trem-go",
            "--screenshot",
            "a.png",
            "--screenshot",
            "b.png",
        ]))
        .is_err());
    }

    #[test]
    fn mapped_candidate_feeds_font_data_without_copy() {
        let glyphs = [(u32::from('地'), 5), (u32::from('震'), 6)];
        let bytes = build_ttc(&[(400, "Other Font", &glyphs), (400, "Test TC", &glyphs)]);
        let path = std::env::temp_dir().join(format!(
            "trem-go-font-test-{}-{}.ttc",
            std::process::id(),
            bytes.len()
        ));
        std::fs::write(&path, &bytes).unwrap();
        {
            let candidate = CjkCandidate::new(&path, &["Test TC"]);
            let (mmap, index) = map_cjk_candidate(&candidate, false).expect("應能映射測試字型");
            assert_eq!(index, 1);
            assert_eq!(mmap.len(), bytes.len());
            let data = FontData::from_blob(mmap, index);
            assert_eq!(data.index, 1);
            assert_eq!(data.bytes(), bytes.as_slice());
        }
        std::fs::remove_file(&path).unwrap();
    }
}
