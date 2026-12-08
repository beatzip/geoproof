use std::net::IpAddr;

/// Confidence in an observed external IP (Stage 6.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetectionConfidence {
    /// At least two providers answered and agreed on the same IP.
    High,
    /// Only one provider answered (degraded quorum).
    Low,
}

/// Events emitted by the IP watcher as the observed external IP changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IpEvent {
    /// An external IP appeared (initial detection or recovery after being offline).
    Connected {
        ip: IpAddr,
        confidence: DetectionConfidence,
    },
    /// The external IP changed from one address to another.
    Changed {
        previous: IpAddr,
        current: IpAddr,
        confidence: DetectionConfidence,
    },
    /// All IP providers failed for `streak` consecutive polls.
    ///
    /// This is **not** a confirmed VPN disconnect. Orchestration must keep
    /// the last applied region and surface DetectionUnavailable.
    ProvidersUnreachable {
        streak: u32,
    },
}
