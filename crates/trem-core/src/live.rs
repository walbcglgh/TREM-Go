//! 即時串流的連線管理。
//!
//! 封裝重連、退避、host 輪替與模式切換，讓呼叫端只要 [`LiveStream::next`]。
//!
//! - 斷線後退避重連：3 秒起、每次加倍、上限 60 秒，外加隨機延遲
//! - 連續失敗 [`FAILURES_BEFORE_FAILOVER`] 次就換下一個 host
//! - 切換模式採 make-before-break：新連線收到 `info` 問候才關舊的

use crate::client::{Error, Event, Mode, Stream, StreamClient};
use crate::endpoint::{HostPool, LB_HOSTS};
use std::time::Duration;

/// 連續失敗這麼多次就換 host。
pub const FAILURES_BEFORE_FAILOVER: u32 = 3;

/// 退避重連。
#[derive(Debug, Clone)]
pub struct Backoff {
    base: Duration,
    max: Duration,
    attempt: u32,
}

impl Backoff {
    pub fn new(base: Duration, max: Duration) -> Self {
        Self {
            base,
            max,
            attempt: 0,
        }
    }

    /// 下一次該等多久（不含隨機延遲）。
    pub fn next_delay(&mut self) -> Duration {
        let factor = 1u32 << self.attempt.min(16);
        let delay = self.base.saturating_mul(factor).min(self.max);
        self.attempt = self.attempt.saturating_add(1);
        delay
    }

    /// 連線成功後歸零。
    pub fn reset(&mut self) {
        self.attempt = 0;
    }
}

/// 0–999 毫秒的隨機延遲，避免所有客戶端同時重連。
pub fn jitter() -> Duration {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    Duration::from_millis(u64::from(nanos % 1_000))
}

/// 連線管理層的事件。
#[derive(Debug)]
pub enum LiveEvent {
    /// 串流上的事件。
    Event(Event),
    /// 連線建立（首次、重連或模式切換）。
    Connected { host: &'static str, mode: Mode },
    /// 連線中斷，準備重連。
    ///
    /// 呼叫端應等 `delay` 後再呼叫 [`LiveStream::next`] —— 等待期間控制權交回，
    /// UI 才能保持響應。
    Reconnecting {
        reason: String,
        delay: Duration,
        host: &'static str,
    },
}

/// 一條會自己重連的即時串流。
pub struct LiveStream {
    client: StreamClient,
    pool: HostPool,
    backoff: Backoff,
    topics: Vec<&'static str>,
    mode: Mode,
    stream: Option<Stream>,
    failures: u32,
}

impl LiveStream {
    pub fn new(topics: Vec<&'static str>, mode: Mode) -> Result<Self, reqwest::Error> {
        Ok(Self {
            client: StreamClient::new()?,
            pool: HostPool::new(&LB_HOSTS),
            backoff: Backoff::new(Duration::from_secs(3), Duration::from_secs(60)),
            topics,
            mode,
            stream: None,
            failures: 0,
        })
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// 下一個事件。
    ///
    /// 沒有連線時先建立；斷線時回傳 [`LiveEvent::Reconnecting`] 並交回控制權。
    pub async fn next(&mut self) -> LiveEvent {
        if self.stream.is_none() {
            let host = self.pool.current();
            return match self.client.connect(host, &self.topics, self.mode).await {
                Ok(stream) => {
                    self.stream = Some(stream);
                    self.failures = 0;
                    self.backoff.reset();
                    LiveEvent::Connected {
                        host,
                        mode: self.mode,
                    }
                }
                Err(error) => {
                    self.pool.advance();
                    self.reconnecting(error.to_string())
                }
            };
        }

        let Some(stream) = self.stream.as_mut() else {
            return self.reconnecting("連線不存在".to_string());
        };

        match stream.next_event().await {
            Ok(event) => LiveEvent::Event(event),
            Err(error) => {
                self.stream = None;
                self.failures += 1;
                if self.failures >= FAILURES_BEFORE_FAILOVER {
                    self.pool.advance();
                    self.failures = 0;
                }
                self.reconnecting(error.to_string())
            }
        }
    }

    /// 切換模式。
    ///
    /// make-before-break：新連線收到 `info` 問候才關掉舊的，切換期間不漏事件。
    pub async fn set_mode(&mut self, mode: Mode) -> Result<(), Error> {
        if self.mode == mode {
            return Ok(());
        }
        let host = self.pool.current();
        let mut stream = self.client.connect(host, &self.topics, mode).await?;
        loop {
            match stream.next_event().await {
                Ok(Event::Info(_)) => break,
                Ok(_) => continue,
                Err(error) => return Err(error),
            }
        }
        self.stream = Some(stream);
        self.mode = mode;
        Ok(())
    }

    fn reconnecting(&mut self, reason: String) -> LiveEvent {
        LiveEvent::Reconnecting {
            reason,
            delay: self.backoff.next_delay() + jitter(),
            host: self.pool.current(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_doubles_then_caps() {
        let mut backoff = Backoff::new(Duration::from_secs(3), Duration::from_secs(60));
        assert_eq!(backoff.next_delay(), Duration::from_secs(3));
        assert_eq!(backoff.next_delay(), Duration::from_secs(6));
        assert_eq!(backoff.next_delay(), Duration::from_secs(12));
        assert_eq!(backoff.next_delay(), Duration::from_secs(24));
        assert_eq!(backoff.next_delay(), Duration::from_secs(48));
        assert_eq!(backoff.next_delay(), Duration::from_secs(60));
        assert_eq!(backoff.next_delay(), Duration::from_secs(60), "上限 60 秒");
    }

    #[test]
    fn backoff_resets_after_success() {
        let mut backoff = Backoff::new(Duration::from_secs(3), Duration::from_secs(60));
        backoff.next_delay();
        backoff.next_delay();
        backoff.reset();
        assert_eq!(backoff.next_delay(), Duration::from_secs(3));
    }

    #[test]
    fn jitter_stays_under_a_second() {
        assert!(jitter() < Duration::from_secs(1));
    }
}
