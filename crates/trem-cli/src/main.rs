//! trem-cli —— TREM-Go 的 headless 命令列介面。
//!
//! 資料來源：ExpTech Studio TREM（exptech.dev）。非官方資訊，
//! 以中央氣象署發布為準。

use clap::{Parser, Subcommand};
use std::error::Error;
use std::time::Duration;
use trem_core::client::{Event, Mode, StreamClient};
use trem_core::endpoint::{HostPool, CORE_STATIC_HOSTS, LB_HOSTS};
use trem_core::intensity::{level_from_float, level_from_pga_pgv, level_name};
use trem_core::sse::LIVE_TOPICS;
use trem_core::station::parse_stations;

/// 斷線後等這麼久再重連（伺服器建議的 `retry: 3000`）。
const RECONNECT_DELAY: Duration = Duration::from_secs(3);

#[derive(Debug, Parser)]
#[command(name = "trem-cli", version, about = "TREM-Go headless CLI")]
struct Args {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// 印出設定摘要與震度換算範例。
    Info,
    /// 訂閱即時串流並印出事件。
    Stream {
        /// 連線模式：live 持續推送、sleep 只在測站觸發時推送。
        #[arg(long, default_value = "live")]
        mode: String,
        /// 收到這麼多個事件後結束；0 表示不限制。
        #[arg(long, default_value_t = 0)]
        limit: usize,
    },
    /// 下載並列出 TREM 測站清單。
    Stations,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let args = Args::parse();
    match args.command.unwrap_or(Command::Info) {
        Command::Info => info(),
        Command::Stream { mode, limit } => stream(&mode, limit).await?,
        Command::Stations => stations().await?,
    }
    Ok(())
}

fn info() {
    println!("trem-cli {}", env!("CARGO_PKG_VERSION"));
    println!("SSE topics: {}", LIVE_TOPICS.join(", "));
    println!(
        "PGA 100 gal / PGV 3 cm/s → {}",
        level_name(level_from_pga_pgv(100.0, 3.0))
    );
    println!("rts i = 5.5 → {}", level_name(level_from_float(5.5)));
}

async fn stream(mode: &str, limit: usize) -> Result<(), Box<dyn Error>> {
    let mode = match mode {
        "sleep" => Mode::Sleep,
        _ => Mode::Live,
    };
    let client = StreamClient::new()?;
    let mut pool = HostPool::new(&LB_HOSTS);
    let mut seen = 0usize;

    loop {
        let host = pool.current();
        println!("[stream] 連線 {host}（mode={}）", mode.as_str());

        match client.connect(host, &LIVE_TOPICS, mode).await {
            Ok(mut stream) => loop {
                match stream.next_event().await {
                    Ok(event) => {
                        print_event(&event);
                        seen += 1;
                        if limit != 0 && seen >= limit {
                            return Ok(());
                        }
                    }
                    Err(error) => {
                        println!("[stream] {error}");
                        break;
                    }
                }
            },
            Err(error) => {
                println!("[stream] 連線失敗：{error}");
                pool.advance();
            }
        }

        tokio::time::sleep(RECONNECT_DELAY).await;
    }
}

async fn stations() -> Result<(), Box<dyn Error>> {
    let mut pool = HostPool::new(&CORE_STATIC_HOSTS);
    let host = pool.current();
    let url = format!("{host}/resource/station");

    let body = reqwest::get(&url).await?.error_for_status()?.text().await?;
    let records = parse_stations(&body)?;

    println!("{} 個測站（{host}）", records.len());
    for record in records.iter().take(10) {
        println!(
            "  {} ({:.4}, {:.4}) 鄉鎮代碼 {} 運作={}",
            record.id, record.lat, record.lon, record.code, record.work
        );
    }
    Ok(())
}

fn print_event(event: &Event) {
    match event {
        Event::Info(greeting) => println!(
            "[info] 節點 {:?}，獲准 topic {:?}，被拒 {:?}",
            greeting.location, greeting.topics, greeting.denied
        ),
        Event::Rts(frame) => {
            let alerting = frame.stations.values().filter(|s| s.is_alert()).count();
            println!(
                "[rts] ts={} 測站={} 觸發={} 追蹤地震={}",
                frame.ts,
                frame.stations.len(),
                alerting,
                frame.eq.len()
            );
        }
        Event::IntensityXml(xml) => println!("[intensity] {} bytes 的 XML", xml.len()),
        Event::Eew(list) if list.is_empty() => println!("[eew] 無生效中的預警"),
        Event::Eew(list) => {
            for eew in list {
                println!(
                    "[eew] {} 第 {} 報 {} M{:.1} 深度 {:.1}km status={} 位置={}",
                    eew.id,
                    eew.serial,
                    eew.author,
                    eew.eq.mag,
                    eew.eq.depth,
                    eew.status,
                    eew.eq.loc
                );
            }
        }
        Event::Report(message) => println!("[report] reason={}", message.reason),
        Event::Unsubscribed { topic, reason } => println!("[unsubscribed] {topic:?}：{reason}"),
        Event::Close(reason) => println!("[close] {reason}"),
        Event::Ping(text) => println!("[ping] {text}"),
        Event::Unknown(name) => println!("[unknown] {name}"),
        Event::Bad { event, error } => println!("[bad] {event}：{error}"),
    }
}
