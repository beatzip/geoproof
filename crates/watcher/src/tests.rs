//! Unit tests. All provider behaviour is scripted with MockProvider, so no
//! network access happens. Time is controlled with tokio::time::pause.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::Duration;

use crate::providers::{IpProvider, MockProvider, ProviderError};
use crate::watcher::{IpWatcher, IpWatcherConfig};
use shared::{DetectionConfidence, IpEvent};

fn ip(octets: [u8; 4]) -> IpAddr {
    IpAddr::V4(Ipv4Addr::from(octets))
}

fn ok(ip: [u8; 4]) -> Result<IpAddr, ProviderError> {
    Ok(IpAddr::V4(Ipv4Addr::from(ip)))
}

fn err() -> Result<IpAddr, ProviderError> {
    Err(ProviderError::Unparseable("x".to_string()))
}

fn config(confirmations: usize) -> IpWatcherConfig {
    IpWatcherConfig {
        interval: Duration::from_secs(1),
        confirmations,
        failures_for_unreachable: 3,
    }
}

fn conn(addr: IpAddr, conf: DetectionConfidence) -> IpEvent {
    IpEvent::Connected {
        ip: addr,
        confidence: conf,
    }
}

fn chg(prev: IpAddr, cur: IpAddr, conf: DetectionConfidence) -> IpEvent {
    IpEvent::Changed {
        previous: prev,
        current: cur,
        confidence: conf,
    }
}

async fn run_polls(
    config: IpWatcherConfig,
    providers: Vec<Arc<dyn IpProvider>>,
    ticks: usize,
) -> Vec<IpEvent> {
    let (watcher, mut rx) = IpWatcher::new(config, providers).unwrap();
    let handle = tokio::spawn(async move { watcher.run().await });
    tokio::time::pause();
    for _ in 0..5 {
        tokio::time::advance(Duration::ZERO).await;
        tokio::task::yield_now().await;
    }
    let mut events = Vec::new();
    for _ in 0..ticks {
        while let Ok(ev) = rx.try_recv() {
            events.push(ev);
        }
        tokio::time::advance(Duration::from_secs(1)).await;
        for _ in 0..3 {
            tokio::time::advance(Duration::ZERO).await;
            tokio::task::yield_now().await;
        }
        tokio::time::advance(Duration::from_secs(1)).await;
        for _ in 0..3 {
            tokio::time::advance(Duration::ZERO).await;
            tokio::task::yield_now().await;
        }
        while let Ok(ev) = rx.try_recv() {
            events.push(ev);
        }
    }
    handle.abort();
    events
}

#[tokio::test]
async fn debounce_sequence_emits_only_stable_changes() {
    let p1 = MockProvider::new(vec![
        ok([1, 1, 1, 1]),
        ok([1, 1, 1, 1]),
        ok([1, 1, 1, 1]),
        ok([2, 2, 2, 2]),
        ok([2, 2, 2, 2]),
        ok([2, 2, 2, 2]),
        ok([3, 3, 3, 3]),
        ok([3, 3, 3, 3]),
    ]);
    let p2 = MockProvider::new(vec![
        ok([1, 1, 1, 1]),
        ok([1, 1, 1, 1]),
        ok([1, 1, 1, 1]),
        ok([2, 2, 2, 2]),
        ok([2, 2, 2, 2]),
        ok([2, 2, 2, 2]),
        ok([3, 3, 3, 3]),
        ok([3, 3, 3, 3]),
    ]);
    let providers: Vec<Arc<dyn IpProvider>> = vec![Arc::new(p1), Arc::new(p2)];
    let events = run_polls(config(2), providers, 8).await;
    assert_eq!(
        events,
        vec![
            conn(ip([1, 1, 1, 1]), DetectionConfidence::High),
            chg(ip([1, 1, 1, 1]), ip([2, 2, 2, 2]), DetectionConfidence::High),
            chg(ip([2, 2, 2, 2]), ip([3, 3, 3, 3]), DetectionConfidence::High),
        ]
    );
}

#[tokio::test]
async fn flap_produces_no_changed_events() {
    let p1 = MockProvider::new(vec![
        ok([1, 1, 1, 1]),
        ok([2, 2, 2, 2]),
        ok([1, 1, 1, 1]),
        ok([1, 1, 1, 1]),
    ]);
    let p2 = MockProvider::new(vec![
        ok([1, 1, 1, 1]),
        ok([2, 2, 2, 2]),
        ok([1, 1, 1, 1]),
        ok([1, 1, 1, 1]),
    ]);
    let providers: Vec<Arc<dyn IpProvider>> = vec![Arc::new(p1), Arc::new(p2)];
    let events = run_polls(config(2), providers, 4).await;
    assert_eq!(
        events,
        vec![conn(ip([1, 1, 1, 1]), DetectionConfidence::High)]
    );
}

#[tokio::test]
async fn unreachable_after_three_failures_keeps_current_ip() {
    let providers: Vec<Arc<dyn IpProvider>> = vec![Arc::new(MockProvider::new(vec![
        ok([1, 1, 1, 1]),
        err(),
        err(),
        err(),
        ok([1, 1, 1, 1]),
        ok([1, 1, 1, 1]),
    ]))];
    let events = run_polls(config(2), providers, 6).await;
    assert_eq!(
        events,
        vec![
            conn(ip([1, 1, 1, 1]), DetectionConfidence::Low),
            IpEvent::ProvidersUnreachable { streak: 3 },
        ]
    );
}

#[tokio::test]
async fn provider_disagreement_keeps_previous_ip() {
    let p1 = MockProvider::new(vec![ok([1, 1, 1, 1]), ok([2, 2, 2, 2]), ok([1, 1, 1, 1])]);
    let p2 = MockProvider::new(vec![ok([1, 1, 1, 1]), ok([1, 1, 1, 1]), ok([1, 1, 1, 1])]);
    let providers: Vec<Arc<dyn IpProvider>> = vec![Arc::new(p1), Arc::new(p2)];
    let events = run_polls(config(2), providers, 3).await;
    assert_eq!(
        events,
        vec![conn(ip([1, 1, 1, 1]), DetectionConfidence::High)]
    );
}

#[tokio::test]
async fn single_responder_change_is_ignored() {
    let p1 = MockProvider::new(vec![ok([1, 1, 1, 1]), ok([2, 2, 2, 2]), ok([2, 2, 2, 2])]);
    let p2 = MockProvider::new(vec![ok([1, 1, 1, 1]), err(), err()]);
    let providers: Vec<Arc<dyn IpProvider>> = vec![Arc::new(p1), Arc::new(p2)];
    let events = run_polls(config(2), providers, 3).await;
    assert_eq!(
        events,
        vec![conn(ip([1, 1, 1, 1]), DetectionConfidence::High)]
    );
}

#[tokio::test]
async fn two_agreeing_one_failing_is_consensus() {
    let p1 = MockProvider::new(vec![ok([7, 7, 7, 7])]);
    let p2 = MockProvider::new(vec![ok([7, 7, 7, 7])]);
    let p3 = MockProvider::new(vec![err()]);
    let providers: Vec<Arc<dyn IpProvider>> = vec![Arc::new(p1), Arc::new(p2), Arc::new(p3)];
    let events = run_polls(config(2), providers, 1).await;
    assert_eq!(
        events,
        vec![conn(ip([7, 7, 7, 7]), DetectionConfidence::High)]
    );
}

#[tokio::test]
async fn empty_provider_list_is_rejected() {
    let result = IpWatcher::new(config(2), vec![]);
    assert!(result.is_err());
}

#[tokio::test]
async fn cold_start_single_provider_is_low_connected() {
    let providers: Vec<Arc<dyn IpProvider>> =
        vec![Arc::new(MockProvider::new(vec![ok([9, 9, 9, 9])]))];
    let events = run_polls(config(1), providers, 1).await;
    assert_eq!(
        events,
        vec![conn(ip([9, 9, 9, 9]), DetectionConfidence::Low)]
    );
}
