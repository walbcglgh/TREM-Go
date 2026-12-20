//! trem-cli —— TREM-Go 的 headless 命令列介面。
//!
//! 資料層核心已就緒；SSE 客戶端與即時輸出見後續階段。

use clap::Parser;
use trem_core::intensity::{level_from_float, level_from_pga_pgv, level_name};
use trem_core::sse::LIVE_TOPICS;

#[derive(Debug, Parser)]
#[command(name = "trem-cli", version, about = "TREM-Go headless CLI")]
struct Args {
    /// 印出設定摘要與震度換算範例後結束。
    #[arg(long)]
    info: bool,
}

fn main() {
    let args = Args::parse();

    if args.info {
        println!("trem-cli {}", env!("CARGO_PKG_VERSION"));
        println!("SSE topics: {}", LIVE_TOPICS.join(", "));
        println!(
            "PGA 100 gal / PGV 3 cm/s → {}",
            level_name(level_from_pga_pgv(100.0, 3.0))
        );
        println!("rts i = 5.5 → {}", level_name(level_from_float(5.5)));
        return;
    }

    println!(
        "trem-cli {} —— 資料層核心已就緒，SSE 客戶端尚未接上。",
        env!("CARGO_PKG_VERSION")
    );
}
