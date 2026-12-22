//! 更新 —— 對齊 TREM-Lite 的更新流程，但改成手動檢查。
//!
//! 不在背景自動檢查或下載：使用者在「設定 → 更新」按「檢查更新」才會去抓
//! GitHub Releases 的 `latest.json`（Tauri updater 格式）；有新版本時先問要不要
//! 下載，確認後才下載對應平台的壓縮檔、驗 minisign 簽章、解壓並寫下版本檔，
//! 下次啟動或重新啟動前由 [`apply_staged`] 換掉目前的執行檔。
//!
//! 下載完成後，UI 在「安靜」時（沒有預警、測站觸發、重播，且最後事件已過
//! 5 分鐘）自動重新啟動；或由使用者按提示立即重啟。

use crate::config::UpdateConfig;
use base64::Engine as _;
use semver::Version;
use serde::Deserialize;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::OnceLock;
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

/// 最後事件過多久才算安靜。
pub const QUIET_MS: u64 = 5 * 60 * 1_000;

/// `latest.json` 的內容（Tauri updater 格式）。
#[derive(Debug, Clone, Deserialize)]
pub struct Manifest {
    pub version: String,
    #[serde(default)]
    pub platforms: HashMap<String, PlatformRelease>,
}

/// 某個平台的更新檔。
#[derive(Debug, Clone, Deserialize)]
pub struct PlatformRelease {
    pub signature: String,
    pub url: String,
}

/// 更新器傳給 UI 的狀態。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateEvent {
    /// 開始檢查有沒有新版本。
    Checking,
    /// 已經是最新版。
    UpToDate { current: String },
    /// 有新版本可以下載 —— 等使用者確認後才下載。
    Available { version: String },
    /// 開始下載更新。
    Downloading { version: String },
    /// 下載完成、驗簽通過，下次啟動會套用。
    Staged { version: String },
    /// 檢查或下載失敗。
    Failed { what: &'static str, reason: String },
}

/// UI 傳給更新執行緒的命令。
enum UpdateCommand {
    /// 只檢查有沒有新版本（抓 `latest.json`，不下載）。
    Check,
    /// 下載上次檢查到的新版本。
    Download,
}

/// 更新執行緒 —— 只在 UI 要求時才動作。
pub struct Updater {
    commands: UnboundedSender<UpdateCommand>,
    rx: Receiver<UpdateEvent>,
}

impl Updater {
    /// 啟動更新執行緒（閒置等待命令，不會自己連網）。
    pub fn spawn(config: UpdateConfig, wake: impl Fn() + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel();
        let (commands, command_rx) = unbounded_channel();
        std::thread::Builder::new()
            .name("trem-update".to_string())
            .spawn(move || {
                let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    return;
                };
                runtime.block_on(run(&config, &tx, &wake, command_rx));
            })
            .expect("無法啟動更新執行緒");
        Self { commands, rx }
    }

    /// 請更新執行緒檢查有沒有新版本。
    pub fn check(&self) {
        let _ = self.commands.send(UpdateCommand::Check);
    }

    /// 請更新執行緒下載上次檢查到的新版本。
    pub fn download(&self) {
        let _ = self.commands.send(UpdateCommand::Download);
    }

    /// 把目前為止收到的更新狀態全部取出。
    pub fn drain(&self) -> Vec<UpdateEvent> {
        self.rx.try_iter().collect()
    }
}

/// 目前平台的更新鍵（Tauri updater 的命名）。
pub fn platform_key() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some("windows-x86_64"),
        ("windows", "aarch64") => Some("windows-aarch64"),
        ("macos", "x86_64") => Some("darwin-x86_64"),
        ("macos", "aarch64") => Some("darwin-aarch64"),
        ("linux", "x86_64") => Some("linux-x86_64"),
        ("linux", "aarch64") => Some("linux-aarch64"),
        _ => None,
    }
}

/// 啟動時的執行檔路徑。
///
/// Unix 上覆蓋執行檔後 `/proc/self/exe` 會指向 `(deleted)`，所以先記下來給
/// [`restart`] 用。
static EXE_PATH: OnceLock<PathBuf> = OnceLock::new();

/// 記住目前的執行檔路徑；應在 [`apply_staged`] 之前呼叫。
pub fn remember_current_exe() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = EXE_PATH.set(exe);
    }
}

fn exe_path() -> Option<PathBuf> {
    EXE_PATH
        .get()
        .cloned()
        .or_else(|| std::env::current_exe().ok())
}

/// 遠端版本是否比目前版本新。
pub fn is_newer(remote: &str, current: &str) -> bool {
    match (
        Version::parse(remote.trim()),
        Version::parse(current.trim()),
    ) {
        (Ok(remote), Ok(current)) => remote > current,
        _ => false,
    }
}

/// 更新檔的暫存目錄。
pub fn staging_dir() -> Option<PathBuf> {
    dirs::cache_dir().map(|dir| dir.join("TREM-Go").join("update"))
}

/// 已下載完成的版本（`version` 檔存在才算）。
pub fn staged_version() -> Option<String> {
    staged_version_in(&staging_dir()?)
}

fn staged_version_in(dir: &Path) -> Option<String> {
    std::fs::read_to_string(dir.join("version"))
        .ok()
        .map(|version| version.trim().to_string())
        .filter(|version| !version.is_empty())
}

/// 驗 minisign 簽章；`pubkey` 與 `signature` 都是 base64 的 minisign 文字格式。
pub fn verify(pubkey: &str, bytes: &[u8], signature: &str) -> Result<(), String> {
    let decode = |b64: &str| -> Result<String, String> {
        let raw = base64::engine::general_purpose::STANDARD
            .decode(b64.trim())
            .map_err(|error| error.to_string())?;
        String::from_utf8(raw).map_err(|error| error.to_string())
    };
    let key = minisign_verify::PublicKey::decode(&decode(pubkey)?).map_err(|e| e.to_string())?;
    let sig = minisign_verify::Signature::decode(&decode(signature)?).map_err(|e| e.to_string())?;
    key.verify(bytes, &sig, true).map_err(|e| e.to_string())
}

/// 寫入下載的執行檔與簽章；版本檔最後寫，中斷時不會被當成完成。
fn stage(dir: &Path, version: &str, signature: &str, bytes: &[u8]) -> Result<(), String> {
    let _ = std::fs::remove_file(dir.join("version"));
    std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    std::fs::write(dir.join("package"), bytes).map_err(|error| error.to_string())?;
    std::fs::write(dir.join("signature"), signature).map_err(|error| error.to_string())?;
    std::fs::write(dir.join("version"), version).map_err(|error| error.to_string())?;
    Ok(())
}

/// 更新檔是壓縮檔（Windows 是 zip，其他平台是 tar.gz），取出裡面的執行檔。
pub fn extract_binary(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let binary = if bytes.starts_with(b"PK\x03\x04") {
        extract_zip(bytes)?
    } else if bytes.starts_with(&[0x1f, 0x8b]) {
        extract_tar_gz(bytes)?
    } else {
        return Err("更新檔不是可辨識的壓縮格式".to_string());
    };
    if !looks_like_executable(&binary) {
        return Err("更新檔裡不是這個平台的可執行檔".to_string());
    }
    Ok(binary)
}

fn looks_like_executable(bytes: &[u8]) -> bool {
    if cfg!(windows) {
        bytes.starts_with(b"MZ")
    } else if cfg!(target_os = "macos") {
        bytes.starts_with(&[0xcf, 0xfa, 0xed, 0xfe])
            || bytes.starts_with(&[0xce, 0xfa, 0xed, 0xfe])
            || bytes.starts_with(&[0xca, 0xfe, 0xba, 0xbe])
    } else {
        bytes.starts_with(b"\x7fELF")
    }
}

fn extract_zip(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|error| format!("更新壓縮檔解析失敗：{error}"))?;
    for index in 0..archive.len() {
        let mut file = archive.by_index(index).map_err(|error| error.to_string())?;
        if file.is_dir() {
            continue;
        }
        let name = file
            .name()
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_string();
        if name == "trem-go.exe" || name == "trem-go" {
            let mut out = Vec::new();
            file.read_to_end(&mut out)
                .map_err(|error| error.to_string())?;
            return Ok(out);
        }
    }
    Err("更新壓縮檔裡找不到執行檔".to_string())
}

fn extract_tar_gz(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let decoder = flate2::read::GzDecoder::new(std::io::Cursor::new(bytes));
    let mut archive = tar::Archive::new(decoder);
    let entries = archive.entries().map_err(|error| error.to_string())?;
    for entry in entries {
        let mut entry = entry.map_err(|error| error.to_string())?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let path = entry.path().map_err(|error| error.to_string())?;
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        if name == "trem-go" || name == "trem-go.exe" {
            let mut out = Vec::new();
            entry
                .read_to_end(&mut out)
                .map_err(|error| error.to_string())?;
            return Ok(out);
        }
    }
    Err("更新壓縮檔裡找不到執行檔".to_string())
}

/// 清掉快取裡的更新檔。
fn clear_staged(dir: &Path) {
    let _ = std::fs::remove_file(dir.join("package"));
    let _ = std::fs::remove_file(dir.join("signature"));
    let _ = std::fs::remove_file(dir.join("version"));
}

async fn run<F: Fn() + Send>(
    config: &UpdateConfig,
    tx: &Sender<UpdateEvent>,
    wake: &F,
    mut commands: UnboundedReceiver<UpdateCommand>,
) {
    let client = |timeout: Duration| reqwest::Client::builder().timeout(timeout).build();
    let (Ok(http), Ok(download)) = (
        client(Duration::from_secs(15)),
        client(Duration::from_secs(30)),
    ) else {
        let _ = tx.send(UpdateEvent::Failed {
            what: "檢查更新",
            reason: "無法建立 HTTP 客戶端".to_string(),
        });
        wake();
        return;
    };
    let mut pending: Option<(String, PlatformRelease)> = None;
    while let Some(command) = commands.recv().await {
        match command {
            UpdateCommand::Check => {
                let _ = tx.send(UpdateEvent::Checking);
                wake();
                match check_once(&http, config).await {
                    Ok(CheckOutcome::UpToDate { current }) => {
                        pending = None;
                        let _ = tx.send(UpdateEvent::UpToDate { current });
                    }
                    Ok(CheckOutcome::Available { version, release }) => {
                        pending = Some((version.clone(), release));
                        let _ = tx.send(UpdateEvent::Available { version });
                    }
                    Ok(CheckOutcome::Staged { version }) => {
                        pending = None;
                        let _ = tx.send(UpdateEvent::Staged { version });
                    }
                    Err(reason) => {
                        pending = None;
                        log::warn!("檢查更新失敗：{reason}");
                        let _ = tx.send(UpdateEvent::Failed {
                            what: "檢查更新",
                            reason,
                        });
                    }
                }
                wake();
            }
            UpdateCommand::Download => {
                let Some((version, release)) = pending.take() else {
                    continue;
                };
                let _ = tx.send(UpdateEvent::Downloading {
                    version: version.clone(),
                });
                wake();
                match download_once(&download, config, &version, &release).await {
                    Ok(()) => {
                        log::info!("更新 {version} 已下載並驗簽完成，下次啟動時套用");
                        let _ = tx.send(UpdateEvent::Staged { version });
                    }
                    Err(reason) => {
                        log::warn!("下載更新失敗：{reason}");
                        let _ = tx.send(UpdateEvent::Failed {
                            what: "下載更新",
                            reason,
                        });
                    }
                }
                wake();
            }
        }
    }
}

/// 檢查的結果。
enum CheckOutcome {
    /// 已經是最新版。
    UpToDate { current: String },
    /// 有新版本可以下載。
    Available {
        version: String,
        release: PlatformRelease,
    },
    /// 這個版本先前已經下載好了，等重新啟動。
    Staged { version: String },
}

/// 只抓更新清單比對版本，不下載任何檔案。
async fn check_once(http: &reqwest::Client, config: &UpdateConfig) -> Result<CheckOutcome, String> {
    let text = http
        .get(&config.endpoint)
        .send()
        .await
        .map_err(|error| error.to_string())?
        .error_for_status()
        .map_err(|error| error.to_string())?
        .text()
        .await
        .map_err(|error| error.to_string())?;
    let manifest: Manifest = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    let current = env!("CARGO_PKG_VERSION").to_string();
    if !is_newer(&manifest.version, &current) {
        return Ok(CheckOutcome::UpToDate { current });
    }
    let Some(key) = platform_key() else {
        return Err("這個平台沒有對應的更新檔".to_string());
    };
    let Some(release) = manifest.platforms.get(key).cloned() else {
        return Err(format!("新版本 {} 沒有這個平台的檔案", manifest.version));
    };
    if config.pubkey.trim().is_empty() {
        return Err("沒有設定更新用的公鑰，無法驗證更新檔".to_string());
    }
    if staged_version().as_deref() == Some(manifest.version.as_str()) {
        return Ok(CheckOutcome::Staged {
            version: manifest.version,
        });
    }
    Ok(CheckOutcome::Available {
        version: manifest.version,
        release,
    })
}

/// 下載、驗簽並暫存更新檔；失敗時不留下半套檔案。
async fn download_once(
    download: &reqwest::Client,
    config: &UpdateConfig,
    version: &str,
    release: &PlatformRelease,
) -> Result<(), String> {
    let bytes = download
        .get(&release.url)
        .send()
        .await
        .map_err(|error| error.to_string())?
        .error_for_status()
        .map_err(|error| error.to_string())?
        .bytes()
        .await
        .map_err(|error| error.to_string())?;
    verify(&config.pubkey, &bytes, &release.signature)?;
    // 先確認壓縮檔裡真的有可執行檔，壞檔不要留在快取裡。
    extract_binary(&bytes)?;
    let dir = staging_dir().ok_or("找不到快取目錄")?;
    stage(&dir, version, &release.signature, &bytes)
}

/// 啟動時套用已下載的更新：驗簽、解壓、換掉目前的執行檔，失敗就照常啟動舊版。
///
/// 回傳 `true` 代表執行檔已換成新版，呼叫端應立刻重新啟動讓新版本生效。
pub fn apply_staged(config: &UpdateConfig) -> bool {
    // 清掉上次更新留下的舊執行檔（Windows 改名後當下刪不掉）。
    if let Some(exe) = exe_path() {
        let _ = std::fs::remove_file(exe.with_extension("old"));
    }
    let Some(dir) = staging_dir() else {
        return false;
    };
    let Some(version) = staged_version_in(&dir) else {
        return false;
    };
    if !is_newer(&version, env!("CARGO_PKG_VERSION")) {
        clear_staged(&dir);
        return false;
    }
    if config.pubkey.trim().is_empty() {
        log::warn!("更新 {version} 已下載，但 [update] pubkey 未設定，略過套用");
        return false;
    }
    let Ok(bytes) = std::fs::read(dir.join("package")) else {
        log::warn!("更新檔讀取失敗，略過套用");
        return false;
    };
    let Ok(signature) = std::fs::read_to_string(dir.join("signature")) else {
        log::warn!("更新簽章讀取失敗，略過套用");
        return false;
    };
    // 下載時已驗過一次；檔案在快取放了一段時間，套用前再驗一次。
    if let Err(error) = verify(&config.pubkey, &bytes, &signature) {
        log::warn!("更新簽章驗證失敗，略過套用：{error}");
        clear_staged(&dir);
        return false;
    }
    let binary = match extract_binary(&bytes) {
        Ok(binary) => binary,
        Err(error) => {
            log::warn!("更新檔解壓失敗，略過套用：{error}");
            clear_staged(&dir);
            return false;
        }
    };
    let Some(exe) = exe_path() else {
        log::warn!("抓不到執行檔路徑，略過套用更新");
        return false;
    };
    let new_path = exe.with_extension("new");
    if let Err(error) = std::fs::write(&new_path, &binary) {
        log::warn!("更新檔寫入失敗：{error}");
        return false;
    }

    #[cfg(windows)]
    {
        // Windows 不能覆蓋執行中的執行檔，但可以把它改名。重新啟動時
        // 舊行程可能還沒完全結束，重試幾次。
        let old = exe.with_extension("old");
        let _ = std::fs::remove_file(&old);
        let mut renamed = false;
        for _ in 0..10 {
            if std::fs::rename(&exe, &old).is_ok() {
                renamed = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        if !renamed {
            log::warn!("舊執行檔改名失敗，這次先不套用更新");
            let _ = std::fs::remove_file(&new_path);
            return false;
        }
        if let Err(error) = std::fs::rename(&new_path, &exe) {
            log::warn!("新執行檔替換失敗：{error}");
            let _ = std::fs::rename(&old, &exe);
            return false;
        }
        let _ = std::fs::remove_file(&old);
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&new_path, std::fs::Permissions::from_mode(0o755));
        if let Err(error) = std::fs::rename(&new_path, &exe) {
            log::warn!("新執行檔替換失敗：{error}");
            let _ = std::fs::remove_file(&new_path);
            return false;
        }
    }
    log::info!("已套用更新 {version}");
    clear_staged(&dir);
    true
}

/// 重啟時傳給新實例的參數 —— 讓它等舊實例結束再搶單一實例鎖。
pub const RESTART_ARG: &str = "--restarted";

/// 重新啟動目前程式以套用已下載的更新。
pub fn restart() {
    let Some(exe) = exe_path() else {
        log::warn!("抓不到執行檔路徑，無法重新啟動");
        return;
    };
    let args: Vec<String> = std::env::args().skip(1).collect();
    match std::process::Command::new(exe)
        .args(args)
        .arg(RESTART_ARG)
        .spawn()
    {
        Ok(_) => std::process::exit(0),
        Err(error) => log::warn!("重新啟動失敗：{error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions() {
        assert!(is_newer("0.2.0", "0.1.0"));
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(is_newer("1.0.0", "0.1.0"));
        assert!(is_newer("0.2.0-beta.1", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.2.0"));
        assert!(!is_newer("0.1.0-beta.1", "0.1.0"));
        assert!(!is_newer("不是版本", "0.1.0"));
    }

    #[test]
    fn parses_manifest() {
        let raw = r#"{
            "version": "0.2.0",
            "notes": "測試",
            "pub_date": "2026-12-21T00:00:00Z",
            "platforms": {
                "windows-x86_64": {"signature": "sig", "url": "https://example.com/trem-go.exe"},
                "linux-x86_64": {"signature": "sig2", "url": "https://example.com/trem-go"}
            }
        }"#;
        let manifest: Manifest = serde_json::from_str(raw).unwrap();
        assert_eq!(manifest.version, "0.2.0");
        assert_eq!(manifest.platforms.len(), 2);
        assert_eq!(
            manifest.platforms["windows-x86_64"].url,
            "https://example.com/trem-go.exe"
        );
    }

    #[test]
    fn platform_key_is_known() {
        assert!(platform_key().is_some(), "CI 的三個平台都該有對應鍵");
    }

    #[test]
    fn rejects_bad_signature() {
        assert!(verify("not-base64", b"data", "sig").is_err());
        assert!(verify("", b"data", "").is_err());
    }

    #[test]
    fn extracts_zip_update() {
        use std::io::Write as _;
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        writer
            .start_file("trem-go.exe", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"MZ-test").unwrap();
        let bytes = writer.finish().unwrap().into_inner();
        assert_eq!(extract_zip(&bytes).unwrap(), b"MZ-test");
    }

    #[test]
    fn extracts_tar_gz_update() {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        {
            let mut builder = tar::Builder::new(&mut encoder);
            let mut header = tar::Header::new_gnu();
            header.set_size(4);
            header.set_mode(0o755);
            header.set_entry_type(tar::EntryType::Regular);
            builder
                .append_data(&mut header, "trem-go", &b"\x7fELF"[..])
                .unwrap();
            builder.finish().unwrap();
        }
        let bytes = encoder.finish().unwrap();
        assert_eq!(extract_tar_gz(&bytes).unwrap(), b"\x7fELF");
    }

    #[test]
    fn rejects_unknown_archive() {
        assert!(extract_binary(b"not an archive").is_err());
        assert!(extract_binary(b"").is_err());
    }

    #[test]
    fn stages_and_reads_version() {
        let dir = std::env::temp_dir().join(format!("trem-go-update-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(staged_version_in(&dir).is_none());
        stage(&dir, "9.9.9", "sig", b"bytes").unwrap();
        assert_eq!(staged_version_in(&dir).as_deref(), Some("9.9.9"));
        assert_eq!(std::fs::read(dir.join("package")).unwrap(), b"bytes");
        assert_eq!(
            std::fs::read_to_string(dir.join("signature")).unwrap(),
            "sig"
        );
        clear_staged(&dir);
        assert!(staged_version_in(&dir).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
