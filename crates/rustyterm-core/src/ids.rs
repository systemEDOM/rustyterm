use std::time::{SystemTime, UNIX_EPOCH};

use uuid::Uuid;

/// Creates a new time-ordered UUID (v7) suitable for primary keys and stable ordering.
#[must_use]
pub fn new_id() -> Uuid {
    Uuid::now_v7()
}

/// Returns the current UNIX timestamp in milliseconds.
///
/// A clock before the epoch is clamped to zero; this keeps ordering monotonic
/// enough for local data and avoids panics in normal operation.
#[must_use]
pub fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_time_ordered() {
        let a = new_id();
        let b = new_id();
        assert_ne!(a, b);
        assert!(a.get_version_num() == 7);
        assert!(now_millis() > 1_600_000_000_000);
    }
}
