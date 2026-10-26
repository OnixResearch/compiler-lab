//! Narrow observation points for bounded native cache schedules.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::Path;

pub trait CacheProbe {
    const ENABLED: bool = true;
    fn observe(&self, event: CacheEvent, path: &Path) -> Result<()>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CacheEvent {
    KeyBlocked,
    GlobalBlocked,
    TemporaryWritten,
    Sealed,
    Published,
    CopyValidated,
    BinaryCopied,
    Evicted,
    Recovered,
}
