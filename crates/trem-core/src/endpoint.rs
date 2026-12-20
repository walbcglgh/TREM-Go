//! Host 清單與故障轉移。
//!
//! 依官方建議分組（<https://exptech.dev/docs/api/start/hosts/>）：
//! 資料 API 用 Auto → TNN-1 → TYO-1、核心節點靜態檔用 TNN-1 → TYO-1、
//! SSE 串流與時間同步用 Auto → TPE-1 → KHH-1。
//!
//! **只有**連線錯誤、逾時或 5xx 才換 host。4xx 是參數、路徑或帳號的問題，
//! 換到哪個節點結果都一樣。

use std::time::{Duration, Instant};

/// 資料 API：地震報告、測站重播、氣象。
pub const CORE_HOSTS: [&str; 3] = [
    "https://api.core.exptech.dev",
    "https://api.core-tnn1.exptech.dev",
    "https://api.core-tyo1.exptech.dev",
];

/// 核心節點靜態檔：TREM 測站清單。沒有 Auto 名稱。
pub const CORE_STATIC_HOSTS: [&str; 2] = [
    "https://static.core-tnn1.exptech.dev",
    "https://static.core-tyo1.exptech.dev",
];

/// SSE 即時串流與時間同步。Core 節點不提供串流。
pub const LB_HOSTS: [&str; 3] = [
    "https://api.lb.exptech.dev",
    "https://api.lb-tpe1.exptech.dev",
    "https://api.lb-khh1.exptech.dev",
];

/// 偏好的 host 用了多久後回頭嘗試第一順位。
pub const PREFERRED_RESET: Duration = Duration::from_secs(600);

/// 這個 HTTP 狀態碼是否值得換 host。
///
/// 只有 5xx 是節點的問題；4xx 換了也一樣。
pub fn should_failover(status: u16) -> bool {
    status >= 500
}

/// 一組 host 的輪替狀態。
#[derive(Debug)]
pub struct HostPool {
    hosts: &'static [&'static str],
    /// 目前偏好的 host 索引。
    preferred: usize,
    /// 開始偏好非第一順位的時刻。
    since: Option<Instant>,
}

impl HostPool {
    pub fn new(hosts: &'static [&'static str]) -> Self {
        Self {
            hosts,
            preferred: 0,
            since: None,
        }
    }

    /// 這次請求該用哪個 host。
    ///
    /// 偏好的不是第一順位、且已經過了 [`PREFERRED_RESET`]，就回頭試第一順位。
    pub fn current(&mut self) -> &'static str {
        if self.preferred != 0 && self.since.is_some_and(|t| t.elapsed() >= PREFERRED_RESET) {
            self.preferred = 0;
            self.since = None;
        }
        self.hosts[self.preferred]
    }

    /// 換到下一個 host。
    pub fn advance(&mut self) -> &'static str {
        self.preferred = (self.preferred + 1) % self.hosts.len();
        self.since = Some(Instant::now());
        self.hosts[self.preferred]
    }

    pub fn hosts(&self) -> &'static [&'static str] {
        self.hosts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_server_errors_trigger_failover() {
        for status in [200, 301, 400, 401, 403, 404, 429] {
            assert!(!should_failover(status), "HTTP {status} 不該換 host");
        }
        for status in [500, 502, 503] {
            assert!(should_failover(status), "HTTP {status} 該換 host");
        }
    }

    #[test]
    fn pool_advances_and_wraps() {
        let mut pool = HostPool::new(&LB_HOSTS);
        assert_eq!(pool.current(), LB_HOSTS[0]);
        assert_eq!(pool.advance(), LB_HOSTS[1]);
        assert_eq!(pool.advance(), LB_HOSTS[2]);
        assert_eq!(pool.advance(), LB_HOSTS[0]);
    }

    #[test]
    fn pool_stays_on_preferred_until_reset() {
        let mut pool = HostPool::new(&CORE_HOSTS);
        pool.advance();
        assert_eq!(pool.current(), CORE_HOSTS[1]);
        assert_eq!(pool.current(), CORE_HOSTS[1], "未逾時前不回頭");
    }
}
