//! TOML 設定檔 —— 設定項目與預設值對齊 TREM-Lite 的設定視窗。
//!
//! 路徑是各平台的設定目錄下的 `TREM-Go/config.toml`；第一次啟動時會建立
//! 一份預設檔。讀不到的話就用預設值繼續執行，不讓設定檔擋住地震資訊。

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// TREM-Lite `default.yml` 的預設測站（臺南市仁德區）。
pub const DEFAULT_STATION_ID: &str = "1C10848";
/// 預設測站的鄉鎮代碼（`region.json` 的臺南市仁德區）。
pub const DEFAULT_STATION_AREA: &str = "717";

fn default_true() -> bool {
    true
}

fn default_ui_scale() -> f32 {
    1.0
}

/// 介面字體縮放比例下限與上限（1.0 = 100%）。
pub const UI_SCALE_MIN: f32 = 0.8;
pub const UI_SCALE_MAX: f32 = 2.0;

/// 把介面縮放比例收斂到合法範圍（0.8–2.0），非數值退回 1.0。
pub fn sanitize_ui_scale(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(UI_SCALE_MIN, UI_SCALE_MAX)
    } else {
        1.0
    }
}

/// 沒有地震事件佔據地圖時，地圖上顯示的內容（TREM-Lite `idle-map`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum IdleMap {
    /// 最新地震報告的震央與鄉鎮震度。
    #[default]
    #[serde(rename = "report")]
    Report,
    /// 即時測站圓點。
    #[serde(rename = "rts")]
    Rts,
}

/// 地圖上的地形暈渲（疊在臺灣陸地上的離線山脈陰影）。
///
/// 貼圖只有一張，三檔差異只是疊加強度；關閉時完全不載入貼圖。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum HillshadeLevel {
    /// 關閉：不載入也不顯示。
    #[serde(rename = "off")]
    Off,
    /// 標準：自然呈現山脈起伏（預設）。
    #[default]
    #[serde(rename = "normal")]
    Normal,
    /// 明顯：加強陰影與亮面對比。
    #[serde(rename = "strong")]
    Strong,
}

/// 整體設定。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub audio: AudioConfig,
    pub behavior: BehaviorConfig,
    pub location: LocationConfig,
    pub update: UpdateConfig,
}

/// 音效設定 —— 對應 TREM-Lite 音效頁的十個獨立開關。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioConfig {
    /// 音效總開關（舊設定檔沿用；設定視窗以個別音效開關為主）。
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// 音效主題（目前只有 `trem_default`）。
    pub theme: String,
    /// 地震預警：收到地震預警時。
    #[serde(default = "default_true")]
    pub sound_eew: bool,
    /// 緊急地震速報：預警升級為警報時。
    #[serde(default = "default_true")]
    pub sound_eew2: bool,
    /// 預警更新：預警內容更新時。
    #[serde(default = "default_true")]
    pub sound_update: bool,
    /// 檢知・弱：測站偵測到搖晃。
    #[serde(default = "default_true")]
    pub sound_shindo0: bool,
    /// 檢知・中：測站震度 2 以上。
    #[serde(default = "default_true")]
    pub sound_shindo1: bool,
    /// 檢知・強：測站震度 4 以上。
    #[serde(default = "default_true")]
    pub sound_shindo2: bool,
    /// 加速度・中：測站加速度超過 8 gal。
    #[serde(default = "default_true")]
    pub sound_pga1: bool,
    /// 加速度・強：測站加速度超過 200 gal。
    #[serde(default = "default_true")]
    pub sound_pga2: bool,
    /// 震度速報：收到震度速報時。
    #[serde(default = "default_true")]
    pub sound_palert: bool,
    /// 地震報告：收到地震報告時。
    #[serde(default = "default_true")]
    pub sound_report: bool,
}

/// 視窗與地圖行為設定。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BehaviorConfig {
    /// 跳出主視窗：地震預警（對應 `show-window-eew`）。
    #[serde(default = "default_true")]
    pub focus_window_when_eew: bool,
    /// 跳出主視窗：地震檢知（對應 `show-window-detect`）。
    #[serde(default = "default_true")]
    pub focus_window_when_detect: bool,
    /// 跳出主視窗：震度速報（對應 `show-window-rts-intensity`）。
    #[serde(default = "default_true")]
    pub focus_window_when_shake: bool,
    /// 跳出主視窗：地震報告（對應 `show-window-report`）。
    #[serde(default = "default_true")]
    pub focus_window_when_report: bool,
    /// 自動縮放到事件（對應 `!graphics-block-auto-zoom`）。
    #[serde(default = "default_true")]
    pub focus_map_when_eew: bool,
    /// 無地震時顯示（對應 `idle-map`）。
    pub idle_map: IdleMap,
    /// 新預警與更新時 requesting attention（工作列閃爍）。
    #[serde(default = "default_true")]
    pub flash_window_when_eew: bool,
    /// 預警時把視窗置頂。
    pub always_on_top_when_eew: bool,
    /// 平常就把視窗置頂。
    pub always_on_top: bool,
    /// 主視窗隱藏或最小化時，用子母畫面顯示預警（對應 `show-pip`）。
    #[serde(default = "default_true")]
    pub show_pip: bool,
    /// 按關閉時縮到系統匣而不是結束。
    #[serde(default = "default_true")]
    pub close_to_tray: bool,
    /// 開機時自動啟動（對應 `other-auto-start`）。
    #[serde(default = "default_true")]
    pub start_with_system: bool,
    /// 開機啟動時顯示主視窗（對應 `autostart-show-window`）。
    pub autostart_show_window: bool,
    /// 字體與介面整體縮放比例（1.0 = 100%，範圍 0.8–2.0）。
    #[serde(default = "default_ui_scale")]
    pub ui_scale: f32,
    /// 介面動畫：按鈕與卡片過渡、新報告高亮、震度脈動與警示橫幅進退場（關閉後直接切換）。
    #[serde(default = "default_true")]
    pub animations: bool,
    /// 地圖地形暈渲（預設標準；關閉時不載入貼圖、釋放顯示記憶體）。
    #[serde(default)]
    pub map_hillshade: HillshadeLevel,
}

/// 更新用的 minisign 公鑰（base64）。
///
/// 對應 GitHub Actions 的 `TAURI_SIGNING_PRIVATE_KEY`。公鑰可以公開，
/// 直接內建讓更新功能開箱可用；換金鑰時要同步更新這裡。
pub const UPDATE_PUBKEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IEZBQkYyMUM4RkJDQkRBQ0MKUldUTTJzdjd5Q0cvK2xuOHFmbmZpVTRJd0lxcFZITy90QWRIRXozeXJkQzhqRGNMTzZEaU9oMUIK";

/// 更新設定。
///
/// 更新只在使用者到「設定 → 更新」按「檢查更新」並確認下載後才會動作，
/// 不會在背景自動檢查或下載。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateConfig {
    /// 下載完成後，安靜時自動重新啟動以套用更新。
    pub auto_restart: bool,
    /// 更新清單網址（Tauri updater 格式的 `latest.json`）。
    pub endpoint: String,
    /// minisign 公鑰（base64）；預設是內建的專案公鑰，空字串會回退到它。
    pub pubkey: String,
}

/// 我的測站設定（對應 TREM-Lite `realtime-station-id`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocationConfig {
    /// 我的測站所在鄉鎮代碼 —— 由選定的測站自動同步，用來算當地預估震度與機率。
    pub area: String,
    /// 我的測站裝置 ID —— 主畫面的「即時地動資料」固定顯示這個測站。
    pub station: String,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            theme: "trem_default".to_string(),
            sound_eew: true,
            sound_eew2: true,
            sound_update: true,
            sound_shindo0: true,
            sound_shindo1: true,
            sound_shindo2: true,
            sound_pga1: true,
            sound_pga2: true,
            sound_palert: true,
            sound_report: true,
        }
    }
}

impl Default for BehaviorConfig {
    fn default() -> Self {
        Self {
            focus_window_when_eew: true,
            focus_window_when_detect: true,
            focus_window_when_shake: true,
            focus_window_when_report: true,
            focus_map_when_eew: true,
            idle_map: IdleMap::default(),
            flash_window_when_eew: true,
            always_on_top_when_eew: false,
            always_on_top: false,
            show_pip: true,
            close_to_tray: true,
            start_with_system: true,
            autostart_show_window: false,
            ui_scale: 1.0,
            animations: true,
            map_hillshade: HillshadeLevel::Normal,
        }
    }
}

impl Default for UpdateConfig {
    fn default() -> Self {
        Self {
            auto_restart: true,
            endpoint: "https://github.com/walbcglgh/TREM-Go/releases/latest/download/latest.json"
                .to_string(),
            pubkey: UPDATE_PUBKEY.to_string(),
        }
    }
}

impl Default for LocationConfig {
    fn default() -> Self {
        Self {
            area: DEFAULT_STATION_AREA.to_string(),
            station: DEFAULT_STATION_ID.to_string(),
        }
    }
}

impl Config {
    /// 設定檔路徑。
    pub fn path() -> Option<PathBuf> {
        dirs::config_dir().map(|dir| dir.join("TREM-Go").join("config.toml"))
    }

    /// 檔案重播的影格資料夾（與設定檔同一個 `TREM-Go` 目錄下的 `replay`）。
    pub fn replay_dir() -> Option<PathBuf> {
        dirs::config_dir().map(|dir| dir.join("TREM-Go").join("replay"))
    }

    /// 讀取設定檔；不存在就建立預設檔。
    pub fn load() -> Self {
        let Some(path) = Self::path() else {
            return Self::default();
        };
        match std::fs::read_to_string(&path) {
            Ok(text) => match toml::from_str::<Self>(&text) {
                Ok(config) => config.normalize(),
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

    /// 修正舊設定檔：空的公鑰回退到內建公鑰；空的測站或鄉鎮代碼補上預設測站。
    fn normalize(mut self) -> Self {
        if self.update.pubkey.trim().is_empty() {
            self.update.pubkey = UPDATE_PUBKEY.to_string();
        }
        if self.location.station.trim().is_empty() {
            self.location.station = DEFAULT_STATION_ID.to_string();
        }
        if self.location.area.trim().is_empty() {
            self.location.area = DEFAULT_STATION_AREA.to_string();
        }
        self.behavior.ui_scale = sanitize_ui_scale(self.behavior.ui_scale);
        self
    }

    /// 我的測站所在的鄉鎮代碼。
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
    fn defaults_follow_trem_lite_config() {
        let config = Config::default();
        assert!(config.audio.enabled);
        assert_eq!(config.audio.theme, "trem_default");
        assert!(config.audio.sound_eew);
        assert!(config.audio.sound_eew2);
        assert!(config.audio.sound_palert);
        assert!(config.audio.sound_report);
        assert!(config.behavior.focus_window_when_eew);
        assert!(config.behavior.focus_window_when_detect);
        assert!(config.behavior.focus_window_when_shake);
        assert!(config.behavior.focus_window_when_report);
        assert!(config.behavior.focus_map_when_eew);
        assert_eq!(config.behavior.idle_map, IdleMap::Report);
        assert!(!config.behavior.always_on_top_when_eew);
        assert!(!config.behavior.always_on_top);
        assert!(config.behavior.show_pip);
        assert!(config.behavior.close_to_tray);
        assert!(config.behavior.start_with_system);
        assert!(!config.behavior.autostart_show_window);
        assert!(config.behavior.animations);
        assert!(config.update.auto_restart);
        assert!(config.update.endpoint.ends_with("/latest.json"));
        assert_eq!(config.update.pubkey, UPDATE_PUBKEY);
        assert_eq!(config.location.station, DEFAULT_STATION_ID);
        assert_eq!(config.location_code(), Some(717));
    }

    #[test]
    fn empty_pubkey_falls_back_to_builtin() {
        let parsed: Config = toml::from_str("[update]\npubkey = ''\n").expect("應該能解析");
        assert_eq!(parsed.normalize().update.pubkey, UPDATE_PUBKEY);
    }

    #[test]
    fn config_round_trips_toml() {
        let text = toml::to_string_pretty(&Config::default()).expect("應該能序列化");
        let parsed: Config = toml::from_str(&text).expect("應該能反序列化");
        assert_eq!(parsed, Config::default());
    }

    #[test]
    fn missing_fields_use_defaults() {
        let parsed: Config =
            toml::from_str("[behavior]\nfocus_window_when_eew = true\n[audio]\ntheme = 'x'\n")
                .expect("應該能解析");
        assert!(parsed.audio.enabled, "缺少的總開關要用預設 true");
        assert!(parsed.audio.sound_shindo2, "新增的音效開關預設要是 true");
        assert!(
            parsed.behavior.focus_window_when_report,
            "新增跳出視窗預設 true"
        );
        assert_eq!(parsed.location.station, DEFAULT_STATION_ID);
        assert_eq!(parsed.location_code(), Some(717));
    }

    #[test]
    fn empty_station_and_area_are_filled() {
        let parsed = toml::from_str::<Config>("[location]\nstation = ''\narea = ''\n")
            .expect("應該能解析")
            .normalize();
        assert_eq!(parsed.location.station, DEFAULT_STATION_ID);
        assert_eq!(parsed.location_code(), Some(717));
    }

    #[test]
    fn ui_scale_defaults_and_clamps() {
        assert_eq!(Config::default().behavior.ui_scale, 1.0);
        let parsed: Config = toml::from_str("[behavior]\n").expect("應該能解析");
        assert_eq!(parsed.behavior.ui_scale, 1.0);
        assert_eq!(sanitize_ui_scale(0.3), UI_SCALE_MIN);
        assert_eq!(sanitize_ui_scale(9.0), UI_SCALE_MAX);
        assert_eq!(sanitize_ui_scale(f32::NAN), 1.0);
        assert_eq!(sanitize_ui_scale(f32::INFINITY), 1.0);
    }

    #[test]
    fn animations_default_on_and_can_be_disabled() {
        assert!(Config::default().behavior.animations);
        let parsed: Config =
            toml::from_str("[behavior]\nanimations = false\n").expect("應該能解析");
        assert!(!parsed.behavior.animations);
        let missing: Config = toml::from_str("[behavior]\n").expect("應該能解析");
        assert!(missing.behavior.animations, "舊設定檔缺少時預設開啟");
    }
}
