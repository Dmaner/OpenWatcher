use chrono::{DateTime, Duration, NaiveDate, Utc};
use chrono_tz::Tz;

use crate::models::WatcherError;

pub fn resolve_timezone(tz_name: &str) -> Result<Tz, WatcherError> {
    let trimmed = tz_name.trim();
    let lower = trimmed.to_lowercase();
    let iana_name = match lower.as_str() {
        "beijing" | "china" | "cst" => "Asia/Shanghai",
        "us eastern" | "eastern" | "est" => "US/Eastern",
        "us pacific" | "pacific" | "pst" => "US/Pacific",
        "utc" | "gmt" => "UTC",
        _ => trimmed,
    };
    iana_name
        .parse::<Tz>()
        .map_err(|_| WatcherError::Usage(format!("Unknown timezone: {}. Use IANA timezone names (e.g., 'UTC', 'US/Eastern', 'Asia/Shanghai')", tz_name)))
}

pub fn bootstrap_window(
    tz: Tz,
    run_started_at: DateTime<Utc>,
) -> Result<(DateTime<Utc>, DateTime<Utc>), WatcherError> {
    let local_now = run_started_at.with_timezone(&tz);
    let today_start = local_now
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .ok_or_else(|| WatcherError::Usage("Failed to compute today start".to_string()))?;
    let today_start_local = today_start
        .and_local_timezone(tz)
        .single()
        .ok_or_else(|| WatcherError::Usage("Ambiguous local time for today start".to_string()))?;
    let start_utc = today_start_local.with_timezone(&Utc);
    Ok((start_utc, run_started_at))
}

pub fn incremental_window(
    last_successful_run_at: DateTime<Utc>,
    run_started_at: DateTime<Utc>,
) -> Result<(DateTime<Utc>, DateTime<Utc>), WatcherError> {
    if last_successful_run_at >= run_started_at {
        return Err(WatcherError::Usage(
            "No new updates since last successful run. Use --since to backfill an earlier period."
                .to_string(),
        ));
    }
    Ok((last_successful_run_at, run_started_at))
}

pub fn custom_time_window(
    duration: Duration,
    run_started_at: DateTime<Utc>,
) -> Result<(DateTime<Utc>, DateTime<Utc>), WatcherError> {
    let start = run_started_at.checked_sub_signed(duration).ok_or_else(|| {
        WatcherError::Usage("The --time duration is too large to compute safely.".to_string())
    })?;
    Ok((start, run_started_at))
}

pub fn backfill_days(
    since_date: NaiveDate,
    tz: Tz,
    run_started_at: DateTime<Utc>,
) -> Result<Vec<(NaiveDate, bool)>, WatcherError> {
    let today = run_started_at.with_timezone(&tz).date_naive();
    if since_date > today {
        return Err(WatcherError::Usage(
            "The --since date must not be in the future. Use YYYY-MM-DD format.".to_string(),
        ));
    }
    let mut days = Vec::new();
    let mut current = since_date;
    while current <= today {
        let is_today = current == today;
        days.push((current, is_today));
        current = current
            .succ_opt()
            .ok_or_else(|| WatcherError::Usage("Date overflow".to_string()))?;
    }
    Ok(days)
}

pub fn day_window(date: NaiveDate, tz: Tz) -> Result<(DateTime<Utc>, DateTime<Utc>), WatcherError> {
    let start_local = date
        .and_hms_opt(0, 0, 0)
        .ok_or_else(|| WatcherError::Usage("Failed to compute day start".to_string()))?;
    let start_local_dt = start_local
        .and_local_timezone(tz)
        .single()
        .ok_or_else(|| WatcherError::Usage("Ambiguous local time for date".to_string()))?;
    let start_utc = start_local_dt.with_timezone(&Utc);
    let end_local = date
        .succ_opt()
        .ok_or_else(|| WatcherError::Usage("Date overflow".to_string()))?
        .and_hms_opt(0, 0, 0)
        .ok_or_else(|| WatcherError::Usage("Failed to compute next day".to_string()))?;
    let end_local_dt = end_local
        .and_local_timezone(tz)
        .single()
        .ok_or_else(|| WatcherError::Usage("Ambiguous local time for next day".to_string()))?;
    let end_utc = end_local_dt.with_timezone(&Utc);
    Ok((start_utc, end_utc))
}

pub fn today_partial_window(
    tz: Tz,
    run_started_at: DateTime<Utc>,
) -> Result<(DateTime<Utc>, DateTime<Utc>), WatcherError> {
    let today = run_started_at.with_timezone(&tz).date_naive();
    let today_start = today
        .and_hms_opt(0, 0, 0)
        .ok_or_else(|| WatcherError::Usage("Failed to compute today start".to_string()))?;
    let today_start_dt = today_start
        .and_local_timezone(tz)
        .single()
        .ok_or_else(|| WatcherError::Usage("Ambiguous local time for today start".to_string()))?;
    let start_utc = today_start_dt.with_timezone(&Utc);
    Ok((start_utc, run_started_at))
}

pub fn parse_date(date_str: &str) -> Result<NaiveDate, WatcherError> {
    NaiveDate::parse_from_str(date_str, "%Y-%m-%d").map_err(|_| {
        WatcherError::Usage(format!(
            "Invalid date format: '{}'. Use YYYY-MM-DD.",
            date_str
        ))
    })
}

pub fn parse_relative_duration(value: &str) -> Result<Duration, WatcherError> {
    let trimmed = value.trim();
    if trimmed.len() < 2 {
        return Err(invalid_relative_duration(value));
    }

    let (amount, unit) = trimmed.split_at(trimmed.len() - 1);
    let amount: i64 = amount
        .parse()
        .map_err(|_| invalid_relative_duration(value))?;
    if amount <= 0 {
        return Err(invalid_relative_duration(value));
    }

    match unit {
        "m" => Ok(Duration::minutes(amount)),
        "h" => Ok(Duration::hours(amount)),
        "d" => Ok(Duration::days(amount)),
        "w" => Ok(Duration::weeks(amount)),
        _ => Err(invalid_relative_duration(value)),
    }
}

fn invalid_relative_duration(value: &str) -> WatcherError {
    WatcherError::Usage(format!(
        "Invalid --time value: '{}'. Use a positive duration like 30m, 12h, 2d, or 1w.",
        value
    ))
}

pub fn format_iso8601(dt: DateTime<Utc>) -> String {
    dt.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

pub fn date_str_for(dt: DateTime<Utc>, tz: Tz) -> String {
    dt.with_timezone(&tz).format("%Y-%m-%d").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_bootstrap_window_utc() {
        let run_time = Utc::now();
        let window = bootstrap_window(Tz::UTC, run_time).unwrap();
        assert!(window.0 <= window.1);
        let today_start = Utc::now()
            .date_naive()
            .and_hms_opt(0, 0, 0)
            .unwrap()
            .and_utc();
        assert_eq!(window.0, today_start);
        assert_eq!(window.1, run_time);
    }

    #[test]
    fn test_parse_date_valid() {
        use chrono::Datelike;
        let d = parse_date("2026-05-01").unwrap();
        assert_eq!(d.year(), 2026);
        assert_eq!(d.month(), 5);
        assert_eq!(d.day(), 1);
    }

    #[test]
    fn test_parse_date_invalid() {
        assert!(parse_date("2026-13-01").is_err());
        assert!(parse_date("not-a-date").is_err());
        assert!(parse_date("2026/05/01").is_err());
    }

    #[test]
    fn test_resolve_timezone_utc() {
        let tz = resolve_timezone("UTC").unwrap();
        assert_eq!(tz, Tz::UTC);
    }

    #[test]
    fn test_resolve_timezone_accepts_iana_name() {
        let tz = resolve_timezone("Asia/Shanghai").unwrap();
        assert_eq!(tz, Tz::Asia__Shanghai);
    }

    #[test]
    fn test_resolve_timezone_accepts_alias() {
        let tz = resolve_timezone("china").unwrap();
        assert_eq!(tz, Tz::Asia__Shanghai);
    }

    #[test]
    fn test_resolve_timezone_unknown() {
        assert!(resolve_timezone("Mars/Olympus").is_err());
    }

    #[test]
    fn test_backfill_days_rejects_future() {
        let future = NaiveDate::from_ymd_opt(2099, 1, 1).unwrap();
        let now = Utc::now();
        assert!(backfill_days(future, Tz::UTC, now).is_err());
    }

    #[test]
    fn test_incremental_window_rejects_since_at_or_after_cursor() {
        let cursor = DateTime::parse_from_rfc3339("2026-05-31T10:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let same = cursor;
        assert!(incremental_window(cursor, same).is_err());
        let after = DateTime::parse_from_rfc3339("2026-05-31T11:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        assert!(incremental_window(cursor, after).is_ok());
    }

    #[test]
    fn test_parse_relative_duration_accepts_supported_units() {
        assert_eq!(
            parse_relative_duration("30m").unwrap(),
            Duration::minutes(30)
        );
        assert_eq!(parse_relative_duration("12h").unwrap(), Duration::hours(12));
        assert_eq!(parse_relative_duration("2d").unwrap(), Duration::days(2));
        assert_eq!(parse_relative_duration("1w").unwrap(), Duration::weeks(1));
    }

    #[test]
    fn test_parse_relative_duration_rejects_invalid_values() {
        assert!(parse_relative_duration("0d").is_err());
        assert!(parse_relative_duration("-1d").is_err());
        assert!(parse_relative_duration("2x").is_err());
        assert!(parse_relative_duration("d").is_err());
        assert!(parse_relative_duration("").is_err());
    }

    #[test]
    fn test_custom_time_window_uses_duration_before_run_start() {
        let run_time = DateTime::parse_from_rfc3339("2026-06-01T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let (start, end) = custom_time_window(Duration::days(2), run_time).unwrap();

        assert_eq!(
            start,
            DateTime::parse_from_rfc3339("2026-05-30T12:00:00Z")
                .unwrap()
                .with_timezone(&Utc)
        );
        assert_eq!(end, run_time);
    }
}
