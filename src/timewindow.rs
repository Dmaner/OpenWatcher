use anyhow::Result;
use chrono::{DateTime, NaiveDate, Utc};
use chrono_tz::Tz;

pub fn resolve_timezone(tz_name: &str) -> Result<Tz> {
    let lower = tz_name.to_lowercase();
    let iana_name = match lower.as_str() {
        "beijing" | "china" | "cst" => "Asia/Shanghai",
        "us eastern" | "eastern" | "est" => "US/Eastern",
        "us pacific" | "pacific" | "pst" => "US/Pacific",
        "utc" | "gmt" => "UTC",
        other => other,
    };
    iana_name
        .parse::<Tz>()
        .map_err(|_| anyhow::anyhow!("Unknown timezone: {}. Use IANA timezone names (e.g., 'UTC', 'US/Eastern', 'Asia/Shanghai')", tz_name))
}

pub fn bootstrap_window(tz: Tz, run_started_at: DateTime<Utc>) -> Result<(DateTime<Utc>, DateTime<Utc>)> {
    let local_now = run_started_at.with_timezone(&tz);
    let today_start = local_now
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .ok_or_else(|| anyhow::anyhow!("Failed to compute today start"))?;
    let today_start_local = today_start
        .and_local_timezone(tz)
        .single()
        .ok_or_else(|| anyhow::anyhow!("Ambiguous local time for today start"))?;
    let start_utc = today_start_local.with_timezone(&Utc);
    Ok((start_utc, run_started_at))
}

pub fn incremental_window(
    last_successful_run_at: DateTime<Utc>,
    run_started_at: DateTime<Utc>,
) -> Result<(DateTime<Utc>, DateTime<Utc>)> {
    Ok((last_successful_run_at, run_started_at))
}

pub fn backfill_window(
    since_date: NaiveDate,
    tz: Tz,
) -> Result<(DateTime<Utc>, DateTime<Utc>)> {
    let since_local = since_date
        .and_hms_opt(0, 0, 0)
        .ok_or_else(|| anyhow::anyhow!("Failed to compute since datetime"))?;
    let since_local_dt = since_local
        .and_local_timezone(tz)
        .single()
        .ok_or_else(|| anyhow::anyhow!("Ambiguous local time for since date"))?;
    let start_utc = since_local_dt.with_timezone(&Utc);
    let end_utc = Utc::now();
    Ok((start_utc, end_utc))
}

pub fn parse_date(date_str: &str) -> Result<NaiveDate> {
    NaiveDate::parse_from_str(date_str, "%Y-%m-%d")
        .map_err(|_| anyhow::anyhow!("Invalid date format: '{}'. Use YYYY-MM-DD.", date_str))
}

pub fn format_iso8601(dt: DateTime<Utc>) -> String {
    dt.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

pub fn today_date_str(tz: Tz) -> String {
    Utc::now().with_timezone(&tz).format("%Y-%m-%d").to_string()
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
        // Start should be today 00:00 UTC
        let today_start = Utc::now()
            .date_naive()
            .and_hms_opt(0, 0, 0)
            .unwrap()
            .and_utc();
        assert_eq!(window.0, today_start);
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
    fn test_resolve_timezone_unknown() {
        assert!(resolve_timezone("Mars/Olympus").is_err());
    }
}
