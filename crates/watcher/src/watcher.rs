//! IpWatcher: async external-IP polling with provider consensus and debounce.
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use crate::providers::{IpProvider, ProviderError};
use shared::{DetectionConfidence, IpEvent};
use tokio::sync::broadcast;
use tokio::time::{interval, MissedTickBehavior};
use tracing::{debug, info, warn};

/// Default seconds between polls of the external IP.
pub const DEFAULT_INTERVAL: Duration = Duration::from_secs(3);
/// Default number of consecutive agreeing polls required to accept a new IP.
pub const DEFAULT_CONFIRMATIONS: usize = 1;
/// Default consecutive all-failed polls before ProvidersUnreachable.
pub const DEFAULT_FAILURES_FOR_UNREACHABLE: usize = 3;

#[derive(Debug, Clone)]
pub struct IpWatcherConfig {
    pub interval: Duration,
    pub confirmations: usize,
    pub failures_for_unreachable: usize,
}

impl Default for IpWatcherConfig {
    fn default() -> Self {
        Self {
            interval: DEFAULT_INTERVAL,
            confirmations: DEFAULT_CONFIRMATIONS,
            failures_for_unreachable: DEFAULT_FAILURES_FOR_UNREACHABLE,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum WatcherError {
    #[error("invalid watcher config: {0}")]
    InvalidConfig(String),
}

/// Asynchronous external-IP watcher (Stage 6.1 safe detection).
pub struct IpWatcher {
    config: IpWatcherConfig,
    providers: Vec<Arc<dyn IpProvider>>,
    tx: broadcast::Sender<IpEvent>,
}

impl IpWatcher {
    const EVENT_CHANNEL_CAPACITY: usize = 64;

    pub fn new(
        config: IpWatcherConfig,
        providers: Vec<Arc<dyn IpProvider>>,
    ) -> Result<(Self, broadcast::Receiver<IpEvent>), WatcherError> {
        if providers.is_empty() {
            return Err(WatcherError::InvalidConfig(
                "at least one provider is required".to_string(),
            ));
        }
        if config.confirmations == 0 {
            return Err(WatcherError::InvalidConfig(
                "confirmations must be at least 1".to_string(),
            ));
        }
        let (tx, rx) = broadcast::channel(Self::EVENT_CHANNEL_CAPACITY);
        Ok((
            Self {
                config,
                providers,
                tx,
            },
            rx,
        ))
    }

    pub fn subscribe(&self) -> broadcast::Receiver<IpEvent> {
        self.tx.subscribe()
    }

    pub async fn run(&self) {
        let mut ticker = interval(self.config.interval);
        ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut state = WatchState::new(&self.config);
        loop {
            ticker.tick().await;
            let results = fetch_all(&self.providers).await;
            let ok: Vec<&IpAddr> = results.iter().filter_map(|r| r.as_ref().ok()).collect();
            debug!(ok = ok.len(), total = results.len(), ips = ?ok, "ip poll");
            if let Some(event) = state.apply(&results) {
                info!(?event, "ip event");
                let _ = self.tx.send(event);
            }
        }
    }
}

async fn fetch_all(providers: &[Arc<dyn IpProvider>]) -> Vec<Result<IpAddr, ProviderError>> {
    let futs: Vec<_> = providers.iter().map(|p| p.fetch_ip()).collect();
    futures::future::join_all(futs).await
}

struct WatchState {
    confirmations: usize,
    failures_for_unreachable: usize,
    current: Option<IpAddr>,
    candidate: Option<(IpAddr, usize)>,
    consecutive_failures: usize,
}

impl WatchState {
    fn new(config: &IpWatcherConfig) -> Self {
        Self {
            confirmations: config.confirmations,
            failures_for_unreachable: config.failures_for_unreachable,
            current: None,
            candidate: None,
            consecutive_failures: 0,
        }
    }

    fn apply(&mut self, results: &[Result<IpAddr, ProviderError>]) -> Option<IpEvent> {
        let total = results.len();
        let successes: Vec<IpAddr> = results
            .iter()
            .filter_map(|r| r.as_ref().ok().copied())
            .collect();
        let failures = total - successes.len();
        let responder_count = successes.len();

        if successes.is_empty() {
            self.consecutive_failures += 1;
            debug!(
                consecutive_failures = self.consecutive_failures,
                "all providers failed this poll"
            );
            if self.consecutive_failures >= self.failures_for_unreachable && self.current.is_some()
            {
                self.candidate = None;
                return Some(IpEvent::ProvidersUnreachable {
                    streak: self.consecutive_failures as u32,
                });
            }
            return None;
        }

        self.consecutive_failures = 0;

        let observed = majority_of(&successes);
        let Some(observed) = observed else {
            warn!(
                successes = successes.len(),
                failures, "providers disagree; keeping previous IP"
            );
            self.candidate = None;
            return None;
        };

        let confidence = if responder_count >= 2 {
            DetectionConfidence::High
        } else {
            DetectionConfidence::Low
        };

        match self.current {
            Some(cur) if cur == observed => {
                let _ = self.candidate.take();
                None
            }
            Some(cur) => {
                if confidence == DetectionConfidence::Low {
                    debug!(observed = %observed, "degraded single-provider candidate ignored");
                    self.candidate = None;
                    return None;
                }
                let count = match self.candidate {
                    Some((cand, n)) if cand == observed => n + 1,
                    _ => 1,
                };
                debug!(observed = %observed, confirmations = count, "candidate seen");
                if count >= self.confirmations {
                    self.current = Some(observed);
                    self.candidate = None;
                    Some(IpEvent::Changed {
                        previous: cur,
                        current: observed,
                        confidence,
                    })
                } else {
                    self.candidate = Some((observed, count));
                    None
                }
            }
            None => {
                self.current = Some(observed);
                Some(IpEvent::Connected {
                    ip: observed,
                    confidence,
                })
            }
        }
    }
}

fn majority_of(successes: &[IpAddr]) -> Option<IpAddr> {
    if successes.is_empty() {
        return None;
    }
    let mut unique: Vec<IpAddr> = successes.to_vec();
    unique.sort();
    unique.dedup();
    unique
        .into_iter()
        .find(|ip| successes.iter().filter(|a| a == &ip).count() * 2 > successes.len())
}
