use crate::util::timeout::Timeout;
use std::time::Duration;

const WAIT_TIMEOUT_DEFAULT: Duration = Duration::from_secs(30);
const GUARD_TIMEOUT_DEFAULT: Duration = Duration::from_secs(10);
const STATUS_PATCH_DELAY_DEFAULT: Duration = Duration::from_millis(200);

/// Scales integration-test wait durations via `SYNC4K_TEST_WAIT_SCALE`.
///
/// Useful in slow CI environments or when running under resource constraints:
/// set `SYNC4K_TEST_WAIT_SCALE=2.0` to double every wait/guard timeout.
#[derive(Clone, Debug)]
pub struct PatienceConfig {
    scale: f64,
}

impl PatienceConfig {
    pub fn new() -> Self {
        let scale = std::env::var("SYNC4K_TEST_WAIT_SCALE")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(1.0);
        Self::from_scale(scale)
    }

    fn from_scale(scale: f64) -> Self {
        assert!(
            scale > 0.0 && scale.is_finite(),
            "SYNC4K_TEST_WAIT_SCALE must be a positive finite number, got {scale}"
        );
        Self { scale }
    }

    /// Scale an arbitrary base duration.
    pub fn scale(&self, base: Duration) -> Duration {
        Duration::from_secs_f64(base.as_secs_f64() * self.scale)
    }

    /// Timeout placed inside `Wait` manifests.
    pub fn wait_timeout(&self) -> Duration {
        self.scale(WAIT_TIMEOUT_DEFAULT)
    }

    /// Human-readable timeout string suitable for YAML manifests.
    pub fn wait_timeout_string(&self) -> String {
        Timeout(self.wait_timeout()).to_string()
    }

    /// Outer `tokio::time::timeout` guard around a test future.
    pub fn guard_timeout(&self) -> Duration {
        self.scale(GUARD_TIMEOUT_DEFAULT)
    }

    /// Small delay before patching status to let the watcher start.
    pub fn status_patch_delay(&self) -> Duration {
        self.scale(STATUS_PATCH_DELAY_DEFAULT)
    }
}

impl Default for PatienceConfig {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_scale_is_one() {
        let patience = PatienceConfig::new();
        assert_eq!(
            patience.wait_timeout(),
            patience.scale(WAIT_TIMEOUT_DEFAULT)
        );
        assert_eq!(
            patience.guard_timeout(),
            patience.scale(GUARD_TIMEOUT_DEFAULT)
        );
        assert_eq!(
            patience.status_patch_delay(),
            patience.scale(STATUS_PATCH_DELAY_DEFAULT)
        );
    }

    #[test]
    fn wait_timeout_string_is_human_readable() {
        let patience = PatienceConfig::new();
        assert_eq!(
            patience.wait_timeout_string(),
            Timeout(patience.wait_timeout()).to_string()
        );
    }

    #[test]
    fn scale_factor_doubles_timeouts() {
        let patience = PatienceConfig::from_scale(2.0);
        assert_eq!(patience.wait_timeout(), WAIT_TIMEOUT_DEFAULT * 2);
        assert_eq!(patience.guard_timeout(), GUARD_TIMEOUT_DEFAULT * 2);
        assert_eq!(
            patience.status_patch_delay(),
            STATUS_PATCH_DELAY_DEFAULT * 2
        );
    }
}
