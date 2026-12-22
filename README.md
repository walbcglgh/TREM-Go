# TREM-Go

以 Rust 重寫的臺灣即時地震監測桌面軟體。介面與音效沿用 [TREM-Tauri](https://github.com/ExpTechTW/TREM-Tauri)（舊版、已停止維護）的設計，
資料邏輯與功能對齊 [TREM-Lite](https://github.com/ExpTechTW/TREM-Lite)。

> [!NOTE]
> 早期開發階段（目前版本 v0.1.6），功能與設定可能變動。

## 功能

- **即時地震資訊**：測站即時震動、震度速報、強震即時警報、地震報告
- **強震即時警報**：只收 CWA、報數遞增才更新、240 秒逾時、取消 60 秒結束、多場輪播
- **地圖**：自繪向量地圖、測站震度、波前圓、S 波影響範圍、震央叉叉、偵測框、RTS 地震波前、所在地標記
- **地震學運算**：P/S 走時表、衰減預估、ML 震度預估（TDN-IntensityGMM）、ML 震度機率（TDN-IntensityCLF）
- **音效與通知**：舊版 Tauri 音效、RTS 測站音效（PGA／震度門檻）、桌面通知、視窗焦點／置頂／閃爍
- **地震報告**：近期報告（預設三筆，可向下展開並捲動）、明細、縣市震度與地圖點位、HTTP 重播（最長 600 秒）、網頁連結、複製摘要
- **檔案重播**：讀取本機 `replay/` 影格檔（每秒一格，播完自動回到即時）
- **介面**：左上角房子按鈕回到臺灣全圖、固定顯示震度分級、所在地以定位圖釘標記、內建 SVG 標誌
- **設定視窗**：獨立視窗，一般／警報／音效／狀態／關於五頁；所在地以搜尋下拉式選擇，狀態頁以綠／紅小圓顯示連線情形
- **桌面整合**：子母畫面（PiP）、系統匣、開機自啟、單一實例
- **自動更新**：`latest.json` + minisign 驗簽、背景下載壓縮檔並解壓替換執行檔、安靜時自動重啟
- **headless CLI**：`trem-cli`

## 下載

從 [Releases](https://github.com/walbcglgh/TREM-Go/releases) 下載對應平台的檔案：

| 平台 | 檔案 |
|---|---|
| Windows x86_64（安裝程式） | `TREM-Go-<版本>-windows-x86_64-setup.exe` |
| Windows x86_64（免安裝） | `TREM-Go-windows-x86_64.zip` |
| macOS arm64 | `TREM-Go-darwin-aarch64.tar.gz` |
| Linux x86_64 | `TREM-Go-linux-x86_64.tar.gz` |

Windows 安裝程式不需要管理員權限，預設裝到 `%LOCALAPPDATA%\Programs\TREM-Go`，會建立開始功能表與桌面捷徑並附解除安裝。
免安裝版解壓縮後直接執行 `trem-go.exe` 即可。macOS 沒有 `.dmg`，解壓縮後執行 `trem-go`。

## 設定檔

第一次啟動會在平台設定目錄建立 `config.toml`：

| 平台 | 路徑 |
|---|---|
| Windows | `%APPDATA%\TREM-Go\config.toml` |
| macOS | `~/Library/Application Support/TREM-Go/config.toml` |
| Linux | `$XDG_CONFIG_HOME/TREM-Go/config.toml`（通常是 `~/.config/TREM-Go/config.toml`） |

分成 `audio`、`behavior`、`location`、`update` 四節，也可以在程式內按左上角齒輪開啟設定視窗修改。
「一般」頁可設定所在地（另開視窗搜尋鄉鎮）與即時地動資料測站；「狀態」頁顯示連線情形。常見設定：

| 設定 | 說明 | 預設 |
|---|---|---|
| `audio.enabled` | 音效開關 | `true` |
| `behavior.focus_window_when_eew` | 第一報自動聚焦視窗 | `true` |
| `behavior.focus_map_when_eew` | 第一報自動把地圖移到受影響範圍 | `true` |
| `behavior.flash_window_when_eew` | 預警時閃爍視窗 | `true` |
| `behavior.always_on_top_when_eew` | 預警時暫時置頂 | `false` |
| `behavior.always_on_top` | 視窗總是置頂 | `false` |
| `behavior.show_pip` | 主視窗隱藏或最小化時以子母畫面顯示預警 | `true` |
| `behavior.close_to_tray` | 關閉視窗時縮到系統匣 | `true` |
| `behavior.start_with_system` | 開機自動啟動 | `false` |
| `location.area` | 所在地鄉鎮代碼（`region.json`）；空字串關閉所在地標記與預估卡 | `100`（臺北市中正區） |
| `location.station` | 即時地動資料測站 ID；空字串不顯示該卡片 | 空字串 |
| `update.enabled` | 背景檢查並下載更新 | `true` |
| `update.auto_restart` | 下載完成後安靜時自動重啟 | `true` |
| `update.endpoint` | 更新清單網址（`latest.json`） | GitHub Releases |
| `update.pubkey` | minisign 公鑰；已內建專案公鑰，空字串會回退到它 | 內建 |

## 重播

### 地震報告重播

在報告明細按「重播」會從發震前 5 秒開始，依重播時鐘取得資料，最長 600 秒；右側黃色膠囊顯示「重播中…」，按右邊的正方形停止按鈕可隨時結束，或切換到另一份報告。重播時左下角時間會改成重播時鐘並以黃色顯示；重播中的預警不會移動地圖，若中途真的發生地震（收到即時新預警），會自動停止重播、切回即時時間與真實預警。

### 檔案重播

把影格檔放進 `TREM-Go/replay/`，啟動時會自動依檔名時間排序播放，每秒一格，播完回到即時模式。右側膠囊會顯示「重播中…」與進度，按右邊的正方形停止按鈕可結束。重播時左下角時間為黃色的重播時鐘，期間真的發生地震也會自動切回即時。之後才加入的影格要重新啟動程式才會偵測到。

| 平台 | 資料夾 |
|---|---|
| Windows | `%APPDATA%\TREM-Go\replay\` |
| macOS | `~/Library/Application Support/TREM-Go/replay/` |
| Linux | `$XDG_CONFIG_HOME/TREM-Go/replay/`（通常是 `~/.config/TREM-Go/replay/`） |

- 檔名：`<Unix 毫秒>.json`（例如 `1797756260000.json`）
- 內容：`{ "rts": ..., "eew": [...], "intensity": [...] }`，與 TREM-Lite 的影格格式相同
- `rts` 同時接受 TREM-Lite 內部格式（`station` / `time` / `eq`）與原始測站影格格式（`stations` / `ts` / `eq`）；`null` 代表該秒沒有測站資料

## 架構

| crate | 用途 |
|---|---|
| `trem-core` | 資料層：即時資料串流、震度換算、地震學工具（不含 UI 依賴） |
| `trem-cli` | headless CLI |
| `trem-go` | egui/eframe 桌面程式 |

## 開發與發佈

CI（[`.github/workflows/ci.yml`](.github/workflows/ci.yml)）在 Linux、macOS、Windows 執行：

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

另有 live smoke job 直接連線資料服務，確認即時串流可正常解碼。

發佈新版本：改 `Cargo.toml` 的 `workspace.package.version` → commit → 推 `v*` 標籤。
[`.github/workflows/release.yml`](.github/workflows/release.yml) 會建置三平台、簽章、產生 `latest.json` 並發佈 GitHub Release；
Windows 另以 Inno Setup（[`packaging/windows/trem-go.iss`](packaging/windows/trem-go.iss)）產出安裝程式。
簽章金鑰與 Tauri 相同（`npx @tauri-apps/cli@2 signer generate -w ~/.tauri/trem-go.key`）：公鑰內建在
`crates/trem-go/src/config.rs` 的 `UPDATE_PUBKEY`，私鑰設為 Actions secret `TAURI_SIGNING_PRIVATE_KEY`
（有密碼再加 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`）。

## 資料授權與來源標示

**資料來源：ExpTech Studio TREM（<https://exptech.dev>）**

資料來源與格式以[官方文件](https://exptech.dev/docs/api/start)與 TREM-Lite 最新版實作為準。

- 本專案為非官方軟體，顯示的資訊**以中央氣象署發布為準**
- TREM-net 資料**不可商用**；商業使用需另行向 ExpTech 申請
- 請勿經由伺服器轉發資料 —— 讓使用者直接連線 API

## 第三方資產

| 資產 | 來源 | 授權 |
|---|---|---|
| 介面設計、震度色票、音效、地圖邊界資料 | [TREM-Tauri](https://github.com/ExpTechTW/TREM-Tauri) | AGPL-3.0 |
| RTS 測站音效 | [TREM-Lite](https://github.com/ExpTechTW/TREM-Lite) | AGPL-3.0 |
| 震度預估模型（TDN-IntensityGMM） | [TDN-IntensityGMM-TW](https://huggingface.co/walbcglgh/TDN-IntensityGMM-TW) | Apache-2.0 |
| 震度分類模型（TDN-IntensityCLF） | [TDN-IntensityGMM-TW](https://huggingface.co/walbcglgh/TDN-IntensityGMM-TW) | Apache-2.0 |

## 目前限制

- LPGM（長週期地震動）圖層無法加入：資料服務已下線相關端點，現行介面沒有替代來源
- 自動更新僅支援 Linux x86_64、Windows x86_64 與 macOS arm64
- macOS 沒有 `.dmg` 安裝程式，執行檔未簽章（沒有 Apple 開發者憑證），首次開啟需手動允許

## 授權

[AGPL-3.0-only](LICENSE)
