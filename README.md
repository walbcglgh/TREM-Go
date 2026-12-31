<p align="center">
  <img src="crates/trem-go/assets/logo.png" width="112" alt="TREM-Go 標誌">
</p>

<h1 align="center">TREM-Go</h1>

<p align="center">
  以 Rust 重寫的臺灣即時地震監測桌面軟體。<br>
  介面與音效沿用 <a href="https://github.com/ExpTechTW/TREM-Tauri">TREM-Tauri</a>，資料邏輯與功能對齊 <a href="https://github.com/ExpTechTW/TREM-Lite">TREM-Lite</a>。
</p>

<p align="center">
  <a href="https://github.com/walbcglgh/TREM-Go/actions/workflows/ci.yml"><img src="https://github.com/walbcglgh/TREM-Go/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/walbcglgh/TREM-Go/releases"><img src="https://img.shields.io/github/v/release/walbcglgh/TREM-Go?label=release&color=2f6f9f" alt="Release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/walbcglgh/TREM-Go?color=2f6f9f" alt="License"></a>
  <img src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux-2f6f9f" alt="Platform">
</p>

> [!NOTE]
> 目前版本 **v0.1.34**，仍在早期開發階段，功能與設定可能變動。

## 為什麼是 TREM-Go

- **原生桌面程式**：以 egui／eframe 自繪介面，不用 WebView、不需要 Node.js 或瀏覽器引擎，啟動快、單一執行檔即可執行。
- **完整的地震監測功能**：測站即時震動、震度速報、強震即時警報、地震報告、P／S 波走時與震度預估一應俱全。
- **自繪向量地圖**：測站震度、波前圓、S 波影響範圍、震央標記、偵測框與 RTS 地震波前都直接畫在向量地圖上，縮放不失真。
- **本地機器學習**：震度預估（GMM）與震度分類（CLF）兩個 ONNX 模型以純 Rust 在本地推論，資料不離機、不需額外執行環境。
- **可重播**：地震報告可依重播時鐘重新取得資料重播，也支援把影格檔放進資料夾逐秒播放，方便檢討與教學。
- **簽章驗證的更新**：到「設定 → 更新」按「檢查更新」，有多個新版本時可從下拉選單改選想安裝的版本（預設最新版），確認後才下載；更新檔以 minisign 驗簽、解壓替換執行檔，可選擇安靜時自動重新啟動。
- **開源**：AGPL-3.0-only，資料層（`trem-core`）與 headless CLI（`trem-cli`）可單獨使用。

## 功能

| 類別 | 內容 |
|---|---|
| 即時資訊 | 測站即時震動、震度速報、強震即時警報、地震報告 |
| 強震即時警報 | 只收 CWA、報數遞增才更新、240 秒逾時、取消 60 秒結束、多場輪播 |
| 地圖 | 自繪向量地圖、離線地形暈渲（疊在臺灣陸地上的山脈陰影，可選關閉／標準／明顯）、測站震度、波前圓、S 波影響範圍、震央叉叉、偵測框、RTS 推估地震波前（細黃實線、每秒閃爍，畫在官方 P／S 波下方）、地震報告震央與鄉鎮震度圓角方塊標記；視角在事件觸發或新報告出現時平滑移到相關區域（對焦震度速報鄉鎮、預警震央與觸發測站、報告震央），事件結束回臺灣全圖，手動拖曳或縮放即鎖定，按小房子或雙擊恢復 |
| 地震學運算 | P／S 走時表、衰減預估、ML 震度預估（TDN-IntensityGMM）、ML 震度機率（TDN-IntensityCLF） |
| 音效與通知 | 舊版 Tauri 音效、RTS 測站音效（PGA／震度門檻）、十個獨立音效開關與試聽、桌面通知、預警／檢知／震度速報／報告各自決定是否跳出主視窗、子母畫面、置頂／閃爍 |
| 地震報告 | 右側資訊欄的「地震報告」區段：標題列固定顯示標題與右側上下箭頭（收合時向下、展開時向上），預設預覽最近 3 筆卡片（不顯示筆數），點箭頭或標題列往下展開完整可捲動清單；卡片依時間新到舊排列，最新一筆用稍大卡片；地點顯示 API `loc` 中「位於」後面的簡短震央地名（如「臺東縣近海」，滑鼠停留卡片可見完整方向與距離），大卡與一般卡一致採左上地名、右上時間、下方規模與深度的兩行排版（放不下時自動縮字；有編號的顯著有感報告規模以暖黃色 `#ffca00` 標示、無編號報告維持白色，對齊 TREM-Lite 的 `--warning` 配色）；點卡片直接把該筆報告震央與鄉鎮震度顯示到地圖上，選取中的卡片下方才會展開「報告／重播（停止重播）」動作列（平時無 hover 按鈕、無教學提示，避免誤觸）；再點一次卡片、雙擊地圖或按小房子還原；重播（最長 600 秒）、背景補抓舊報告明細 |
| 檔案重播 | 讀取本機 `replay/` 影格檔，每秒一格，播完自動回到即時 |
| 介面 | 平面灰階設計：右側為實心圓角資訊欄（事件卡、地震報告、即時地動資料；無預警時只顯示一行狀態文字，事件卡與卡片以深淺層次區分、無玻璃半透明與陰影）、左上角圓角方形圖示按鈕（房子回到臺灣全圖並恢復自動對焦、齒輪開設定）與 100×80 `level`／`trigger` 雙欄摘要卡、左下角時間面板（依完整日期時間量測寬度，不跳寬）與震度圖例、資訊欄底部「即時地動資料」卡固定顯示我的測站（震度、加速度與測站 ID）、字體大小調整（80%–200%，文字與介面等比例縮放）、介面動畫（按鈕與卡片過渡、新報告單次淡出高亮與展開讓位、預警與震度速報震度方塊單次脈動、警示橫幅進退場，可於設定關閉）、右上方實心灰階警示橫幅（網路異常、觀測點不穩定、錯誤通知，不遮擋右欄）、向量圖示（不仰賴特殊字型符號；設定齒輪為與 TREM-Lite 同源的平滑圓角齒形）、介面字型系統中文字型（記憶體映射載入）＋ Lato（拉丁字母與數字） |
| 設定視窗 | 獨立視窗，一般／警報／音效／更新／關於五頁；配色沿用主畫面的平面灰階（較深的側欄、分組卡片、凹入式深灰欄位、實心開關與按鈕，無玻璃半透明、細亮描邊與陰影）；我的測站以縣市 → 鄉鎮市區 → 測站級聯選單選擇；設定項目以 TREM-Lite 為基礎，另提供地形暈渲強度選項 |
| 桌面整合 | 子母畫面（PiP）、系統匣、開機自啟、單一實例 |
| 更新 | 在「設定 → 更新」手動檢查，可從下拉選單選擇想安裝的新版本（預設最新版）、確認後才下載；簽章驗證、解壓替換執行檔、安靜時可自動重啟 |
| 命令列工具 | `trem-cli`：連線串流、測站清單、地震報告、震度換算 |

## 下載

從 [Releases](https://github.com/walbcglgh/TREM-Go/releases) 下載對應平台的檔案：

| 平台 | 檔案 |
|---|---|
| Windows x86_64（安裝程式） | `TREM-Go-<版本>-windows-x86_64-setup.exe` |
| Windows x86_64（免安裝） | `TREM-Go-windows-x86_64.zip` |
| macOS arm64 | `TREM-Go-darwin-aarch64.tar.gz` |
| Linux x86_64 | `TREM-Go-linux-x86_64.tar.gz` |

Windows 安裝程式不需要管理員權限，預設裝到 `%LOCALAPPDATA%\Programs\TREM-Go`，會建立開始功能表與桌面捷徑並附解除安裝。
免安裝版解壓縮後直接執行 `trem-go.exe` 即可。macOS 沒有 `.dmg`，解壓縮後執行 `trem-go`（首次開啟需手動允許，見[目前限制](#目前限制)）。

每個平台的壓縮檔都附有 `.sig` 簽章檔，Release 也提供 `latest.json` 更新清單。

## 快速開始

第一次啟動就會連上資料服務並開始顯示即時資訊，不需要任何設定。常用操作：

- **左上角房子按鈕**：把地圖歸位到臺灣全圖並解除手動鎖定；手動拖曳或縮放過地圖時，按一下（或在地圖上雙擊）即可恢復跟隨事件。
- **左上角齒輪按鈕**：開啟設定視窗（介面字體大小與動畫、我的測站、地圖、系統、警報、音效、更新與關於）。
- **字體大小調整**：在「設定 → 一般 → 介面」按 `－`／`＋` 以 10% 步距調整（80%–200%，非 100% 時會出現「標準」按鈕一鍵還原），文字、卡片與間距會等比例放大；任何畫面下也可按 `Ctrl`＋`+`（或 `=`）放大、`Ctrl`＋`-` 縮小、`Ctrl`＋`0` 回到 100%，調整後自動存入 `config.toml` 並即時套用。
- **介面動畫**：按鈕懸停、按下、開關撥桿、分頁選取與下拉箭頭切換都有短暫的平滑過渡（實心按鈕與報告卡本體統一為「懸停提亮／淡入、按下加深」回饋，報告卡選取藍框寬度固定、只淡入顏色）；報告卡底色、選取動作列展收與預警標題換色為 150ms 過渡，新報告插入時卡片在 150ms 內平滑展開、下方卡片同步讓位不重疊；未見過且在發震 48 小時內的新報告（非定期維護重發、重播除外）會有單次約 2.4 秒的暖黃底色與內框高亮淡出（不循環閃爍）；強震預警發布／更新與新震度速報報數到達時（與音效同步），最大震度方塊有一次約 0.65 秒的提亮與細白框外擴收束。動畫只在切換或觸發後的短暫期間排程重繪（高亮／展開進行中最長約 2.4 秒，結束後即停止額外重繪），待機時仍維持原本每秒一次左右的更新節奏。若不需要，可在「設定 → 一般 → 介面」關閉「介面動畫」，所有效果立即切換且不再高亮或脈動。
- **右上警示橫幅**：即時串流斷線重連（非重播）時，在右欄左上方顯示「網路異常」（連線恢復後自動收起）；觀測點在 5 分鐘內由觸發轉為未觸發後再次觸發時顯示「不穩定」（維持 5 分鐘，語意對齊 TREM-Lite）；資料載入失敗、訂閱被拒、伺服器關閉連線或事件解析失敗時顯示「錯誤通知」（10 秒後自動收起，按右上角叉叉立即收起，滑鼠停留卡片可見完整訊息）。橫幅進出以 150ms 高度平滑展收，下方橫幅不跳位；全部消退後完全不繪製也不攔截滑鼠。
- **資源占用與換色即時性**：地圖填色與行政區邊界線分開快取（邊界折線清理與接縫在載入時一次算好），即時震動讀數、報告清單或報告明細更新都不再重建底圖網格；預警或震度更新只重算填色，描邊網格直接沿用（只有視角、DPI、縣市層開關或預警白框改變時才重三角化描邊）。震度速報地圖覆蓋色在 7.5 秒到期當下準時恢復（不再靠每秒即時讀數順帶刷新而最慢晚 1 秒），多場預警每 2 秒輪播時地圖底色也在切換當下同步更新。展開的報告清單只繪製捲動可視範圍內的卡片（畫面外的卡片只保留排版高度，不配置字串、不註冊點擊熱區）；文字超長時的「…」截斷改用二分搜尋並重複使用單一緩衝，減少每幀字串配置與排版次數；左下角時鐘的寬度上限範本寬度只量一次。全臺即時搖晃程度 `level` 的 0.05° 網格取最大計算改用單次配置的陣列排序合併，不再每秒建立並擴充雜湊表（同時讓加總順序固定可重現）；地圖測站圓點每幀重用已取得的讀數，不再重複查兩次測站對照表；縣市與鄉鎮填色改寫入預建緩衝重用、不每幀配置新陣列，震度速報地圖覆蓋時的鄉鎮震度改用直接索引表查詢，取代逐鄉鎮線性掃描各級鄉鎮清單。
- **左上角 `level`／`trigger` 摘要卡**：在首頁（房子）與設定（齒輪）圓鈕右邊，兩欄置中顯示全臺即時地動整體搖晃程度 `level` 與觸發測站數 `trigger`（有觸發時數字轉黃）。
- **右欄「即時地動資料」島卡**：顯示「我的測站」的即時震度、加速度與測站 ID；收合預覽時緊接在地震報告預覽卡下方，展開地震報告清單時清單往下撐開、此島卡隨之移到右欄底部。預警卡下方的「最大觀測震度」清單高度會依右欄剩餘空間自動縮放（上限約 5 列，超出可捲動），不會把地震報告或即時地動資料往下擠。
- **右側「地震報告」島**：標題列左邊寫「地震報告」，右邊是上下小箭頭（收合時向下、展開時向上）。平時預覽最近 3 筆報告卡片（直接浮在地圖上、無底板），下方緊接「即時地動資料」島卡；點箭頭（或標題列）往下展開完整清單，再點一次往上收回預覽。點任一報告卡片會把該筆報告的震央與鄉鎮震度（圓角方塊數字）顯示到地圖上並平滑移動視角過去；被選取的卡片下方會展開「報告」「重播／停止重播」按鈕，平時卡片上沒有按鈕所以不會誤按。再點一次選取卡片本體、雙擊地圖或按左上角小房子即可回到臺灣全圖並恢復自動對焦。
- **右側黃色膠囊**：重播中時顯示「重播中…」，右邊的正方形按鈕可隨時停止；時間看左下角的黃色重播時鐘。
- **截圖模式**：在終端機執行 `trem-go --screenshot out.png`（可加 `--screenshot-delay 毫秒`，預設 1500）會開啟視窗、等畫面出來後擷取整個視窗存成 PNG 並自動關閉，適合檢查版面或回報問題；截圖模式不套用更新、不改開機自啟、不搶單一實例鎖，也不會縮到系統匣。

## 更新

更新不會在背景自動檢查或下載，全部由使用者手動操作：

1. 按左上角齒輪開啟設定視窗，左側選「更新」。
2. 按「檢查更新」：沒有新版本會顯示「已經是最新版了」。
3. 有新版本時會先問要不要下載；若比目前版本新的版本不只一個，會多出「下載版本」下拉選單（預設最新版），可改選想安裝的版本。按「下載」才會下載所選版本、驗簽並暫存更新檔。
4. 下載完成後可按「立即重新啟動」套用；若開啟「下載完成後自動重新啟動」，會在沒有預警、測站觸發或重播時自動重啟。

## 設定檔

第一次啟動會在平台設定目錄建立 `config.toml`：

| 平台 | 路徑 |
|---|---|
| Windows | `%APPDATA%\TREM-Go\config.toml` |
| macOS | `~/Library/Application Support/TREM-Go/config.toml` |
| Linux | `$XDG_CONFIG_HOME/TREM-Go/config.toml`（通常是 `~/.config/TREM-Go/config.toml`） |

分成 `audio`、`behavior`、`location`、`update` 四節（字體大小 `ui_scale` 放在 `behavior` 節），也可以在程式內按左上角齒輪開啟設定視窗修改。

設定頁介面保持精簡，觸發規則集中在此說明：

- **跳出主視窗**：「地震預警」開關涵蓋強震即時警報與緊急地震速報；主視窗縮到系統匣或隱藏時，有開對應開關的事件會把主視窗叫回前景。
- **子母畫面**：主視窗隱藏或最小化且正在地震預警或檢知時顯示置頂小視窗；關閉子母畫面後，若「跳出主視窗」有開則改為叫回主視窗。
- **音效觸發門檻與去重**：「檢知・弱／中／強」分別對應測站偵測到搖晃／測站震度 2 以上／測站震度 4 以上；「加速度・中／強」分別對應測站加速度超過 8 gal／200 gal。「緊急地震速報」音效在預警升級為警報時播放。地震檢知音效依全臺測站即時讀數觸發，同一場地震每個門檻只播一次。
- **開機啟動**：關閉「開機啟動時顯示主視窗」時會在背景啟動（不顯示主視窗，可從系統匣開啟），手動雙擊程式啟動不受影響。
「一般」頁以縣市 → 鄉鎮市區 → 測站級聯選單選擇「我的測站」（同時作為所在地預估使用），並可設定無地震時地圖顯示內容、自動縮放與地形暈渲；「警報」頁控制四種事件是否跳出主視窗、子母畫面與視窗行為；「音效」頁有十個獨立音效開關與試聽；「關於」頁顯示版本、連線狀態、資料來源與還原預設。常見設定：

| 設定 | 說明 | 預設 |
|---|---|---|
| `audio.enabled` | 音效總開關 | `true` |
| `audio.sound_eew` / `sound_eew2` / `sound_update` | 地震預警／緊急地震速報／預警更新音效 | `true` |
| `audio.sound_shindo0` / `1` / `2` | 測站檢知（弱／中／強）音效：搖晃／震度 ≥2／震度 ≥4，同場地震每門檻只播一次 | `true` |
| `audio.sound_pga1` / `pga2` | 測站加速度（中／強）音效：>8 gal／>200 gal，同場地震每門檻只播一次 | `true` |
| `audio.sound_palert` / `sound_report` | 震度速報／地震報告音效 | `true` |
| `behavior.focus_window_when_eew` / `_detect` / `_shake` / `_report` | 地震預警／地震檢知／震度速報／地震報告跳出主視窗 | `true` |
| `behavior.focus_map_when_eew` | 地圖自動縮放並跟隨事件 | `true` |
| `behavior.idle_map` | 無地震時地圖顯示：`report`（地震報告）或 `rts`（即時測站） | `report` |
| `behavior.map_hillshade` | 地形暈渲：`off`（關閉，不載入貼圖）／`normal`（標準）／`strong`（明顯） | `normal` |
| `behavior.flash_window_when_eew` | 預警時閃爍工作列圖示 | `true` |
| `behavior.always_on_top_when_eew` | 預警時暫時置頂 | `false` |
| `behavior.always_on_top` | 視窗總是置頂 | `false` |
| `behavior.show_pip` | 主視窗隱藏或最小化時以子母畫面顯示預警 | `true` |
| `behavior.close_to_tray` | 關閉視窗時縮到系統匣 | `true` |
| `behavior.start_with_system` | 開機自動啟動 | `true` |
| `behavior.autostart_show_window` | 開機啟動時顯示主視窗（關閉則在背景啟動） | `false` |
| `behavior.ui_scale` | 字體大小（介面整體縮放比例，範圍 `0.8`–`2.0`） | `1.0` |
| `behavior.animations` | 介面動畫（按鈕與卡片過渡、新報告單次高亮與展開讓位、震度方塊脈動、橫幅進退場；關閉後直接切換） | `true` |
| `location.area` | 我的測站所在鄉鎮代碼（由選定測站自動同步，供所在地預估與 CLF 使用） | `717`（臺南市仁德區） |
| `location.station` | 我的測站 ID（主畫面右側「即時地動資料」島卡固定顯示） | `1C10848` |
| `update.auto_restart` | 下載完成後安靜時自動重啟 | `true` |
| `update.endpoint` | 更新清單網址（`latest.json`） | GitHub Releases |
| `update.pubkey` | minisign 公鑰；已內建專案公鑰，空字串會回退到它 | 內建 |

## 重播

### 地震報告重播

點選報告卡片後在卡片下方動作列按「重播」會從發震前 5 秒開始，依重播時鐘取得資料，最長 600 秒。重播中的報告列會閃爍黃框，右側黃色膠囊顯示「重播中…」，按右邊的正方形停止按鈕可隨時結束，或切換到另一份報告。

- 重播時左下角時間會改成重播時鐘，並以黃色顯示。
- 重播中的預警不會移動地圖，避免畫面突然被縮放到預警範圍。
- 重播期間仍會在背景監聽即時預警：若中途真的發生地震，會自動停止重播、切回即時時間（白字）與真實預警。
- 重播結束（播滿 600 秒、手動停止或播完）直接回到待機狀態，不另跳提示。

### 檔案重播

把影格檔放進 `TREM-Go/replay/`，啟動時會自動依檔名時間排序播放，每秒一格，播完回到即時模式。右側膠囊會顯示「重播中…」，按右邊的正方形停止按鈕可結束。重播時左下角時間為黃色的重播時鐘，期間真的發生地震也會自動切回即時。之後才加入的影格要重新啟動程式才會偵測到。

| 平台 | 資料夾 |
|---|---|
| Windows | `%APPDATA%\TREM-Go\replay\` |
| macOS | `~/Library/Application Support/TREM-Go/replay/` |
| Linux | `$XDG_CONFIG_HOME/TREM-Go/replay/`（通常是 `~/.config/TREM-Go/replay/`） |

- 檔名：`<Unix 毫秒>.json`（例如 `1797756260000.json`）
- 內容：`{ "rts": ..., "eew": [...], "intensity": [...] }`，與 TREM-Lite 的影格格式相同
- `rts` 同時接受 TREM-Lite 內部格式（`station` / `time` / `eq`）與原始測站影格格式（`stations` / `ts` / `eq`）；`null` 代表該秒沒有測站資料

## 架構

```text
crates/
├── trem-core/   資料層：即時資料串流、震度換算、地震學工具（不含 UI 依賴）
├── trem-cli/    headless 命令列工具
└── trem-go/     egui／eframe 桌面程式（地圖、卡片、音效、設定視窗、更新）
```

| crate | 用途 |
|---|---|
| `trem-core` | 資料層：即時資料串流、震度換算、地震學工具（不含 UI 依賴） |
| `trem-cli` | headless CLI |
| `trem-go` | egui／eframe 桌面程式 |

## 從原始碼建置

需要 Rust 1.95 以上（專案以 `stable` 工具鏈開發與測試）。

```sh
git clone https://github.com/walbcglgh/TREM-Go.git
cd TREM-Go
cargo build --release -p trem-go
```

Linux 需要 X11／Wayland、OpenGL 與 ALSA 的開發套件，例如 Debian／Ubuntu：

```sh
sudo apt-get install -y --no-install-recommends \
  libxkbcommon-dev libwayland-dev \
  libx11-dev libxi-dev libxcursor-dev libxrandr-dev \
  libgl1-mesa-dev libegl1-mesa-dev \
  libasound2-dev
```

建置完成的執行檔位於 `target/release/`。命令列工具 `trem-cli` 可以這樣用：

```sh
cargo run -p trem-cli -- stream --limit 5   # 訂閱即時串流，收 5 個事件後結束
cargo run -p trem-cli -- reports --limit 3  # 列出最近的地震報告
cargo run -p trem-cli -- stations           # 列出測站清單
cargo run -p trem-cli -- info               # 版本、震度換算範例
```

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

## 資料來源與授權

**資料來源：ExpTech Studio TREM（<https://exptech.dev>）**

資料來源與格式以[官方文件](https://exptech.dev/docs/api/start)與 TREM-Lite 最新版實作為準。

- 本專案為非官方軟體，顯示的資訊**以中央氣象署發布為準**
- TREM-net 資料**不可商用**；商業使用需另行向 ExpTech 申請
- 請勿經由伺服器轉發資料 —— 讓使用者直接連線 API

## 第三方資產

| 資產 | 來源 | 授權 |
|---|---|---|
| 介面設計、震度色票、音效、地圖邊界資料 | [TREM-Tauri](https://github.com/ExpTechTW/TREM-Tauri) | AGPL-3.0 |
| 預警與 RTS 測站音效（含緊急地震速報、震度速報） | [TREM-Lite](https://github.com/ExpTechTW/TREM-Lite) | AGPL-3.0 |
| 介面字型 Lato（拉丁字母與數字；中文使用系統字型） | [Lato](https://www.latofonts.com) | OFL-1.1 |

## 目前限制

- LPGM（長週期地震動）圖層無法加入：資料服務已下線相關端點，現行介面沒有替代來源
- 更新僅支援 Linux x86_64、Windows x86_64 與 macOS arm64
- macOS 沒有 `.dmg` 安裝程式，執行檔未簽章（沒有 Apple 開發者憑證），首次開啟需手動允許

## 授權

[AGPL-3.0-only](LICENSE)
