//! 建置腳本 —— 在 Windows 上把黑白圖示嵌入執行檔，
//! 讓檔案總管、工作列與捷徑都顯示 TREM-Go 的標誌。

fn main() {
    println!("cargo:rerun-if-changed=assets/logo.ico");
    #[cfg(windows)]
    embed_icon();
}

#[cfg(windows)]
fn embed_icon() {
    let manifest_dir = std::path::PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").expect("缺少 CARGO_MANIFEST_DIR"),
    );
    let icon = manifest_dir.join("assets").join("logo.ico");
    let mut resource = winresource::WindowsResource::new();
    resource
        .set_icon(icon.to_str().expect("圖示路徑含有無效的 UTF-8"))
        .set("ProductName", "TREM-Go")
        .set("FileDescription", "TREM-Go");
    if let Err(error) = resource.compile() {
        panic!("無法嵌入 Windows 圖示：{error}");
    }
}
