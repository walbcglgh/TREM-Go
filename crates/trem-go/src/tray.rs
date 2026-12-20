//! 系統匣圖示 —— 舊版 `closeToTray` 的行為。
//!
//! 點圖示或選單的「顯示／隱藏」可以收起或叫回視窗；選「結束 TREM-Go」
//! 才真正離開。事件用輪詢的方式在每個 UI 幀處理，不需要額外的事件迴圈。

use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

/// 從系統匣收到的動作。
pub enum TrayAction {
    /// 顯示或隱藏主視窗。
    ToggleVisible,
    /// 結束程式。
    Quit,
}

/// 系統匣圖示與選單。
pub struct Tray {
    // 圖示要活到程式結束，否則會被作業系統移除。
    _icon: TrayIcon,
    show_id: MenuId,
    quit_id: MenuId,
}

impl Tray {
    pub fn new() -> Result<Self, String> {
        let menu = Menu::new();
        let show = MenuItem::new("顯示／隱藏", true, None);
        let quit = MenuItem::new("結束 TREM-Go", true, None);
        menu.append(&show).map_err(|error| error.to_string())?;
        menu.append(&quit).map_err(|error| error.to_string())?;

        let icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("TREM-Go 地震監測")
            .with_icon(make_icon())
            .build()
            .map_err(|error| error.to_string())?;

        Ok(Self {
            _icon: icon,
            show_id: show.id().clone(),
            quit_id: quit.id().clone(),
        })
    }

    /// 取出一個待處理的事件。
    pub fn poll(&self) -> Option<TrayAction> {
        if let Ok(event) = MenuEvent::receiver().try_recv() {
            if event.id == self.show_id {
                return Some(TrayAction::ToggleVisible);
            }
            if event.id == self.quit_id {
                return Some(TrayAction::Quit);
            }
        }
        if let Ok(TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        }) = TrayIconEvent::receiver().try_recv()
        {
            return Some(TrayAction::ToggleVisible);
        }
        None
    }
}

/// 32×32 的內建圖示 —— 深底紅色十字，跟震央叉叉同一套視覺。
fn make_icon() -> Icon {
    const SIZE: usize = 32;
    let mut rgba = Vec::with_capacity(SIZE * SIZE * 4);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let dx = x as f32 - 15.5;
            let dy = y as f32 - 15.5;
            let radius = (dx * dx + dy * dy).sqrt();
            let pixel: [u8; 4] = if radius > 15.0 {
                [0, 0, 0, 0]
            } else if (dx.abs() < 2.5 || dy.abs() < 2.5) && radius < 12.0 {
                [0xff, 0x22, 0x22, 0xff]
            } else {
                [0x24, 0x24, 0x24, 0xff]
            };
            rgba.extend_from_slice(&pixel);
        }
    }
    Icon::from_rgba(rgba, SIZE as u32, SIZE as u32).expect("內建圖示應該合法")
}
