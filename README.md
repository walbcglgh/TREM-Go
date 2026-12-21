# TREM-Go

以 Rust 重寫的臺灣即時地震監測桌面軟體。

> [!IMPORTANT]
> 開發中，尚未可用。

## 這是什麼

TREM-Go 從 [ExpTechTW/TREM-Tauri](https://github.com/ExpTechTW/TREM-Tauri)（舊版、已停止維護）出發，
以 Rust 重新實作 [ExpTechTW/TREM-Lite](https://github.com/ExpTechTW/TREM-Lite) 的資料邏輯與功能，
介面與音效則盡量沿用 TREM-Tauri 舊版的設計。

目前已完成的項目：

- 新版 API 資料層與 headless CLI：`/api/v1/sse` 四個 topic、base64+gzip payload、震度換算
- egui 桌面介面：自繪向量地圖、測站震度、EEW 資訊卡、最大觀測震度列表、所在地預估卡
- TREM-Lite EEW 生命週期：只收 CWA、serial 遞增才更新、逾時與取消、多場輪播
- 地震學運算：P/S 走時表、衰減預估、ML 震度預估、波前圓、S 波影響範圍、震央叉叉
- 震度速報 XML 解析、地圖著色與右側資訊卡
- RTS 測站音效（PGA／震度門檻）與地震報告明細（點選報告可看縣市震度並在地圖標出點位）
- 地震報告重播（HTTP archive 每秒輪詢，最長 600 秒自動結束）
- 子母畫面（主視窗隱藏或最小化時以置頂小視窗顯示預警）
- 自動更新：背景下載、minisign 驗簽（公鑰已內建）、安靜時自動重啟（下次啟動套用）
- 報告明細：重播、報告網頁連結、複製摘要、縣市震度列表與地圖點位
- ML 震度機率（TDN-IntensityCLF 分類器）顯示
- 舊版 Tauri 音效（含地震報告）、桌面通知、視窗焦點／置頂／閃爍行為
- TOML 設定檔、日誌、單一實例、開機自啟、系統匣

`box.json` 偵測框已載入；推送 `v*` 標籤即由 Release workflow 建置三平台執行檔、
簽章並產生 `latest.json`（見「發佈與自動更新」）。

## 進度

- [x] P0 專案骨架與 CI
- [x] P1 資料層與 headless CLI
- [x] P2 介面
- [x] P3 警報體驗
- [x] P4 桌面整合
- [x] P5 進階功能（LPGM 端點已下線、資料夾重播未實作，見「目前限制」）

## 架構

| crate | 用途 |
|---|---|
| `trem-core` | 資料層：新版 SSE 串流、API 客戶端、震度換算、地震學工具。不含 UI 依賴 |
| `trem-cli` | headless CLI |
| `trem-go` | egui/eframe 桌面程式：地圖、EEW 卡片、音效、通知、系統匣、設定檔 |

## 桌面功能與設定檔

第一次啟動會在平台設定目錄建立 `TREM-Go/config.toml`：

- Windows：`%APPDATA%\TREM-Go\config.toml`
- macOS：`~/Library/Application Support/TREM-Go/config.toml`
- Linux：`$XDG_CONFIG_HOME/TREM-Go/config.toml`（通常是 `~/.config/TREM-Go/config.toml`）

設定檔分成 `audio`、`behavior`、`location`、`update` 四節。預設所在地是鄉鎮代碼 `100`（臺北市中正區），
可在 `[location]` 改成 `region.json` 的鄉鎮代碼；空字串會關閉所在地預估卡。

其他行為包含：

- 第一報時自動聚焦視窗並把地圖移到受影響範圍（可關）
- 預警時閃爍視窗（可關）
- 預警時暫時置頂（可關）
- 主視窗隱藏或最小化時，以子母畫面顯示預警（`behavior.show_pip`，預設開啟）
- 背景檢查並下載更新（`update.enabled`，預設開啟）；下載完成後安靜時自動重啟
  （`update.auto_restart`），或在側欄點「更新已就緒」立即重啟。`update.pubkey`
  已內建專案公鑰（base64，空字串會回退到它）；`update.endpoint` 預設為 GitHub Releases 的 `latest.json`
- 關閉視窗時縮到系統匣而不是結束（預設開啟）
- 開機自動啟動（預設關閉）
- 系統匣支援「顯示／隱藏」與「結束 TREM-Go」

音效直接嵌入執行檔，沿用 TREM-Tauri 舊版 `trem_default` 的 `cwa.wav`、`update.wav`、
`report.wav` 與 `cancel.wav`，以及 TREM-Lite 的 RTS 測站音效
`PGA1.mp3`、`PGA2.mp3`、`SHINDO0.mp3`、`SHINDO1.mp3`、`SHINDO2.mp3`；
`update.wav` 音量為 0.6，其餘為 1.0。

## 資料授權與來源標示

**資料來源：ExpTech Studio TREM（<https://exptech.dev>）**

API 以 [官方文件](https://exptech.dev/docs/api/start) 與 TREM-Lite 最新版實作為準，不使用舊版 API。

- 本專案為非官方軟體，顯示的資訊**以中央氣象署發布為準**
- TREM-net 資料**不可商用**；商業使用需另行向 ExpTech 申請
- 請勿經由伺服器轉發資料 —— 讓使用者直接連線 API

## 第三方資產

| 資產 | 來源 | 授權 |
|---|---|---|
| 介面設計、震度色票 | TREM-Tauri | AGPL-3.0 |
| 音效 | TREM-Tauri | AGPL-3.0 |
| RTS 測站音效 | TREM-Lite | AGPL-3.0 |
| 地圖邊界資料 | TREM-Tauri | AGPL-3.0 |
| 震度預估模型 | [TDN-IntensityGMM-TW](https://huggingface.co/walbcglgh/TDN-IntensityGMM-TW) | Apache-2.0 |
| 震度分類模型 | [TDN-IntensityGMM-TW](https://huggingface.co/walbcglgh/TDN-IntensityGMM-TW) | Apache-2.0 |

## 開發與 CI

編譯、格式化檢查、Clippy 與測試**一律在 GitHub Actions 進行**，請不要在本機跑 `cargo build/test`。
CI 會在 Linux、macOS、Windows 三個平台執行：

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

另外還有一個 live API smoke job，直接連線新版 SSE 確認四個 topic 仍可正常解碼。

## 發佈與自動更新

自動更新沿用 Tauri updater 的 `latest.json` 格式與 minisign 簽章。
[`.github/workflows/release.yml`](.github/workflows/release.yml) 在推送 `v*` 標籤
（或手動觸發 `Release` workflow 並輸入標籤）時：

1. 檢查標籤與 `Cargo.toml` 的 `workspace.package.version` 一致
2. 在 Linux、Windows、macOS（arm64）建置 `trem-go` 並打包
3. 有設定簽章金鑰時對壓縮檔簽章，並產生含 `windows-x86_64`、`darwin-aarch64`、
   `linux-x86_64` 三個平台的 `latest.json`
4. 建立 GitHub Release 並上傳所有檔案

專案的簽章公鑰已內建在 `crates/trem-go/src/config.rs` 的 `UPDATE_PUBKEY`，對應的私鑰
已設為 GitHub Actions secret `TAURI_SIGNING_PRIVATE_KEY`。換金鑰或 fork 時才需要重新產生
（與 Tauri 相同）：

```sh
npx @tauri-apps/cli@2 signer generate -w ~/.tauri/trem-go.key
```

- 輸出的**公鑰**（base64 字串）填進 `config.rs` 的 `UPDATE_PUBKEY`（或設定檔 `[update] pubkey`）
- `~/.tauri/trem-go.key` 的內容設為 GitHub Actions secret `TAURI_SIGNING_PRIVATE_KEY`
- 若產生金鑰時設了密碼，再設 secret `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`；沒設密碼可留空

沒設 `TAURI_SIGNING_PRIVATE_KEY` 時 workflow 仍會發佈執行檔，但不簽章、不產生 `latest.json`，
用戶端的自動更新也就不會動作。發佈新版本的流程：

1. 修改 `Cargo.toml` 的 `workspace.package.version` 並提交
2. `git tag v0.1.1 && git push origin v0.1.1`

## 目前限制

- 自動更新網址指向 GitHub Releases；倉庫目前是私有的，`releases/latest/download/latest.json`
  對未登入的用戶端會回 404，需將倉庫設為公開（或改用其他可公開讀取的網址）自動更新才會生效
- 自動更新的簽章需要 Release workflow 的 `TAURI_SIGNING_PRIVATE_KEY` secret；公鑰已內建在
  `config.rs` 的 `UPDATE_PUBKEY`，換金鑰時要同步更新
- LPGM（長週期地震動）圖層無法加入：TREM-Lite 使用的
  `api-1.exptech.dev/api/v2/trem/lpgm/{unix_s}` 與舊版測站清單 `api/v1/trem/station`
  已下線（實測 `api-1.exptech.dev` 與 core 節點皆回 404），現行 API 沒有替代來源
- 僅提供 HTTP 重播；TREM-Lite 的資料夾重播（讀取本機影格檔）未實作
- 自動更新僅支援 Linux、Windows x86_64 與 macOS arm64 的建置產物

## 授權

AGPL-3.0-only。見 [LICENSE](LICENSE)。
