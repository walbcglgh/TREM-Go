# TREM-Go

以 Rust 重寫的臺灣即時地震監測桌面軟體。

> [!IMPORTANT]
> 開發中，尚未可用。

## 這是什麼

TREM-Go 從 [ExpTechTW/TREM-Tauri](https://github.com/ExpTechTW/TREM-Tauri)（舊版、已停止維護）出發，
以 Rust 重新實作 [ExpTechTW/TREM-Lite](https://github.com/ExpTechTW/TREM-Lite) 的各項功能：

- 即時測站震度（RTS）
- 強震即時警報（EEW）
- 震度速報
- 地震報告

介面與音效沿用 TREM-Tauri 舊版的設計。

## 進度

- [x] P0 專案骨架與 CI
- [ ] P1 資料層與 headless CLI
- [ ] P2 介面
- [ ] P3 警報體驗
- [ ] P4 桌面整合
- [ ] P5 進階功能

## 架構

| crate | 用途 |
|---|---|
| `trem-core` | 資料層：SSE 串流、API 客戶端、震度換算。不含 UI 依賴 |
| `trem-cli` | headless CLI |

## 資料授權與來源標示

**資料來源：ExpTech Studio TREM（<https://exptech.dev>）**

- 本專案為非官方軟體，顯示的資訊**以中央氣象署發布為準**
- TREM-net 資料**不可商用**；商業使用需另行向 ExpTech 申請
- 請勿經由伺服器轉發資料 —— 讓使用者直接連線 API

## 第三方資產（規劃沿用）

| 資產 | 來源 | 授權 |
|---|---|---|
| 介面設計、震度色票 | TREM-Tauri | AGPL-3.0 |
| 音效 | TREM-Tauri | AGPL-3.0 |
| 地圖邊界資料 | TREM-Tauri | AGPL-3.0 |
| 震度預估模型 | [TDN-IntensityGMM-TW](https://huggingface.co/walbcglgh/TDN-IntensityGMM-TW) | Apache-2.0 |

## 開發

編譯與測試一律在 GitHub Actions 進行，不需在本機安裝 Rust 工具鏈：

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## 授權

AGPL-3.0-only。見 [LICENSE](LICENSE)。
