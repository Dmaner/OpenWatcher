use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use std::time::Duration;

use crate::models::WatcherError;

/// Cron parsing and next-fire calculations for the in-process run scheduler.
pub fn validate_cron(expression: &str, tz: Tz) -> Result<(), WatcherError> {
    next_fire_time(expression, tz, Utc::now()).map(|_| ())
}

pub fn next_fire_time(
    expression: &str,
    tz: Tz,
    now_utc: DateTime<Utc>,
) -> Result<DateTime<Utc>, WatcherError> {
    let schedule = cron_lite::Schedule::new(expression).map_err(|e| {
        WatcherError::Usage(format!("Invalid --cron expression '{}': {}", expression, e))
    })?;
    let now_local = now_utc.with_timezone(&tz);
    let next = schedule.upcoming(&now_local).ok_or_else(|| {
        WatcherError::Usage(format!(
            "Invalid --cron expression '{}': no upcoming fire time",
            expression
        ))
    })?;
    Ok(next.with_timezone(&Utc))
}

pub fn delay_until(now_utc: DateTime<Utc>, next_utc: DateTime<Utc>) -> Duration {
    next_utc
        .signed_duration_since(now_utc)
        .to_std()
        .unwrap_or_else(|_| Duration::from_secs(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_next_fire_time_accepts_five_field_cron() {
        let now = DateTime::parse_from_rfc3339("2026-06-03T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let next = next_fire_time("0 0 * * *", chrono_tz::UTC, now).unwrap();

        assert_eq!(next.to_rfc3339(), "2026-06-04T00:00:00+00:00");
    }

    #[test]
    fn test_next_fire_time_accepts_seconds_cron() {
        let now = DateTime::parse_from_rfc3339("2026-06-03T12:00:01Z")
            .unwrap()
            .with_timezone(&Utc);
        let next = next_fire_time("*/30 * * * * *", chrono_tz::UTC, now).unwrap();

        assert_eq!(next.to_rfc3339(), "2026-06-03T12:00:30+00:00");
    }

    #[test]
    fn test_next_fire_time_rejects_invalid_zero_day_month() {
        let now = DateTime::parse_from_rfc3339("2026-06-03T12:00:01Z")
            .unwrap()
            .with_timezone(&Utc);

        assert!(next_fire_time("0 0 0 0 0", chrono_tz::UTC, now).is_err());
    }
}
