//! Orchestration: watcher events -> geo -> snapshot -> apply, and restore
//! on disconnect / exit. Generic over the apply seams; the snapshot
//! [Engine] stays concrete (the store dir is the test seam).

use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use apply::error::ApplyError;
use apply::locale::{LocaleApplier, LocaleValue};
use apply::timezone::{TimezoneApplier, TimezoneValue};
use apply::traits::{
    AdminCheck, Applier, LocaleRegistry, ServiceController, SettingChangeBroadcast,
    TzAutoUpdateState, TzRegistry, WinTzSetter,
};
use geo::{GeoInfo, GeoProvider};
use shared::IpEvent;
use snapshot::engine::RestoreItem;
use snapshot::traits::StateReader;
use snapshot::{Clock, Engine, FieldId, FieldValue, ProcessLiveness, TzServiceState};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio::sync::{Mutex as AsyncMutex, MutexGuard as AsyncMutexGuard};

pub const HEARTBEAT_INTERVAL_SECS: u64 = 15;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Native,
    Connected { country: String },
    Busy,
    Error(String),
    DetectionUnavailable { streak: u32 },
    Degraded(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayCommand {
    RestoreNow,
    ToggleAutoApply(bool),
    Exit { restore: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupOutcome {
    Clean,
    Restored,
    LockHeld,
}

// NOTE: This is a temporary bootstrap. Full file follows in next commit via include.
include!("orchestrator_body.inc.rs");
