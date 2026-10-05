use std::{
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

/// Remembers (on disk, across runs) until when the primary model should be skipped.
pub(crate) struct Cooldown {
    pub(crate) path: PathBuf,
}

impl Cooldown {
    pub(crate) fn is_active(&self, now: u64) -> bool {
        fs::read_to_string(&self.path)
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .is_some_and(|until| now < until)
    }

    /// Best effort: a state-file write failure must not fail the hook.
    pub(crate) fn start(&self, now: u64, duration_secs: u64) {
        let _ = fs::write(&self.path, now.saturating_add(duration_secs).to_string());
    }
}

pub(crate) fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests;
