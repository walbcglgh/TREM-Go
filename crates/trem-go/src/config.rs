//! TOML 設定檔 —— 欄位對齊 TREM-Tauri 舊版的 `default_config.json`。
//!
//! 路徑是各平台的設定目錄下的 `TREM-Go/config.toml`；第一次啟動時會建立
//! 一份預設檔。讀不到的話就用預設值繼續執行，不讓設定檔擋住地震資訊。

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// 整體設定。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub audio: AudioConfig,
    pub behavior: BehaviorConfig,
    pub location: LocationConfig,
    pub update: UpdateConfig,
}

/// 音效設定。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioConfig {
    /// 是否播放音效。
    pub enabled: bool,
    /// 音效主題（目前只有 `trem_default`）。
    pub theme: String,
}

/// 視窗行為設定。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BehaviorConfig {
    /// 第一報時把視窗叫到前面。
    pub focus_window_when_eew: bool,
    /// 第一報時把地圖移到受影響範圍（舊版 `focusEew`）。
    pub focus_map_when_eew: bool,
    /// 新預警與更新時 requesting attention（工作列閃爍）。
    pub flash_window_when_eew: bool,
    /// 預警時把視窗置頂。
    pub always_on_top_when_eew: bool,
    /// 平常就把視窗置頂。
    pub always_on_top: bool,
    /// 主視窗隱藏或最小化時，用子母畫面顯示預警（舊版 `show-pip`）。
    pub show_pip: bool,
    /// 按關閉時縮到系統匣而不是結束。
    pub close_to_tray: bool,
    /// 開機時自動啟動。
    pub start_with_system: bool,
}

/// 自動更新設定。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateConfig {
    /// 背景檢查並下載更新。
    pub enabled: bool,
    /// 下載完成後，安靜時自動重新啟動以套用更新。
    pub auto_restart: bool,
    /// 更新清單網址（Tauri updater 格式的 `latest.json`）。
    pub endpoint: String,
    /// minisign 公鑰（base64）；空字串表示尚未設定，只檢查不下載。
    pub pubkey: String,
}

/// 所在地設定。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocationConfig {
    /// 鄉鎮代碼（`region.json` 的 code）；空字串表示不顯示所在地預估卡。
    pub area: String,
    /// 所在地測站 ID（保留欄位，目前沒用到）。
    pub station: String,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            theme: "trem_default".to_string(),
        }
    }
}

impl Default for BehaviorConfig {
    fn default() -> Self {
        Self {
            focus_window_when_eew: true,
            focus_map_when_eew: true,
            flash_window_when_eew: true,
            always_on_top_when_eew: false,
            always_on_top: false,
            show_pip: true,
            close_to_tray: true,
            start_with_system: false,
        }
    }
}

impl Default for UpdateConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            auto_restart: true,
            endpoint: "https://github.com/walbcglgh/TREM-Go/releases/latest/download/latest.json"
                .to_string(),
            pubkey: String::new(),
        }
    }
}

impl Default for LocationConfig {
    fn default() -> Self {
        // 舊版預設是空字串；我們沒有設定介面，先用臺北市中正區讓
        // 「所在地預估」卡可以直接使用（P4 的設定檔可改）。
        Self {
            area: "100".to_string(),
            station: String::new(),
        }
    }
}

impl Config {
    /// 設定檔路徑。
    pub fn path() -> Option<PathBuf> {
        dirs::config_dir().map(|dir| dir.join("TREM-Go").join("config.toml"))
    }

    /// 讀取設定檔；不存在就建立預設檔。
    pub fn load() -> Self {
        let Some(path) = Self::path() else {
            return Self::default();
        };
        match std::fs::read_to_string(&path) {
            Ok(text) => match toml::from_str(&text) {
                Ok(config) => config,
                Err(error) => {
                    log::warn!("設定檔解析失敗，改用預設值：{error}");
                    Self::default()
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let config = Self::default();
                if let Err(error) = config.save() {
                    log::warn!("預設設定檔寫入失敗：{error}");
                }
                config
            }
            Err(error) => {
                log::warn!("設定檔讀取失敗，改用預設值：{error}");
                Self::default()
            }
        }
    }

    /// 寫回設定檔。
    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::path().ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotFound, "找不到平台設定目錄")
        })?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = toml::to_string_pretty(self)
            .map_err(|error| std::io::Error::other(error.to_string()))?;
        std::fs::write(path, text)
    }

    /// 所在地的鄉鎮代碼。
    pub fn location_code(&self) -> Option<u32> {
        self.location
            .area
            .parse::<u32>()
            .ok()
            .filter(|code| *code > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_follow_the_old_tauri_config() {
        let config = Config::default();
        assert!(config.audio.enabled);
        assert_eq!(config.audio.theme, "trem_default");
        assert!(config.behavior.focus_window_when_eew);
        assert!(config.behavior.focus_map_when_eew);
        assert!(config.behavior.flash_window_when_eew);
        assert!(!config.behavior.always_on_top_when_eew);
        assert!(!config.behavior.always_on_top);
        assert!(config.behavior.show_pip);
        assert!(config.behavior.close_to_tray);
        assert!(!config.behavior.start_with_system);
        assert!(config.update.enabled);
        assert!(config.update.auto_restart);
        assert!(config.update.endpoint.ends_with("/latest.json"));
        assert!(config.update.pubkey.is_empty());
        assert_eq!(config.location_code(), Some(100));
    }

    #[test]
    fn config_round_trips_toml() {
        let text = toml::to_string_pretty(&Config::default()).expect("應該能序列化");
        let parsed: Config = toml::from_str(&text).expect("應該能反序列化");
        assert_eq!(parsed, Config::default());
    }

    #[test]
    fn missing_fields_use_defaults() {
        let parsed: Config = toml::from_str("[location]\narea = '970'\n").expect("應該能解析");
        assert_eq!(parsed.location_code(), Some(970));
        assert!(parsed.audio.enabled, "缺少的欄位要用預設值");
        assert_eq!(parsed.audio.theme, "trem_default");
    }

    #[test]
    fn empty_or_invalid_location_is_none() {
        let mut config = Config::default();
        config.location.area = String::new();
        assert_eq!(config.location_code(), None);
        config.location.area = "abc".to_string();
        assert_eq!(config.location_code(), None);
    }
}
