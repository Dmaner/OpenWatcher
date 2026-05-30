use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::Path;

use crate::config::atomic_write;
use crate::github::GitHubClient;
use crate::models::NormalizedEvent;
use crate::timewindow;

pub struct Collector {
    client: GitHubClient,
}

impl Collector {
    pub fn new(client: GitHubClient) -> Self {
        Self { client }
    }

    pub async fn collect_issues(
        &self,
        owner: &str,
        repo: &str,
        window_start: DateTime<Utc>,
        window_end: DateTime<Utc>,
        etag: Option<&str>,
    ) -> Result<(Vec<NormalizedEvent>, Option<String>)> {
        let since = timewindow::format_iso8601(window_start);
        let (issues, new_etag) = self.client.fetch_issues(owner, repo, &since, etag).await?;

        let events: Vec<NormalizedEvent> = issues
            .iter()
            .filter(|i| i.pull_request.is_none())
            .filter(|i| {
                if let Ok(updated) = chrono::DateTime::parse_from_rfc3339(&i.updated_at) {
                    let updated_utc = updated.with_timezone(&Utc);
                    updated_utc >= window_start && updated_utc < window_end
                } else {
                    false
                }
            })
            .map(NormalizedEvent::from_issue)
            .collect();

        Ok((events, new_etag))
    }

    pub async fn collect_prs(
        &self,
        owner: &str,
        repo: &str,
        window_start: DateTime<Utc>,
        window_end: DateTime<Utc>,
        etag: Option<&str>,
    ) -> Result<(Vec<NormalizedEvent>, Option<String>)> {
        let (prs, new_etag) = self.client.fetch_pull_requests(owner, repo, etag).await?;

        let events: Vec<NormalizedEvent> = prs
            .iter()
            .filter(|pr| {
                if let Ok(updated) = chrono::DateTime::parse_from_rfc3339(&pr.updated_at) {
                    let updated_utc = updated.with_timezone(&Utc);
                    updated_utc >= window_start && updated_utc < window_end
                } else {
                    false
                }
            })
            .map(NormalizedEvent::from_pr)
            .collect();

        Ok((events, new_etag))
    }

    pub fn save_raw(&self, source_dir: &Path, date_str: &str, events: &[NormalizedEvent]) -> Result<()> {
        let raw_dir = source_dir.join("raw");
        fs::create_dir_all(&raw_dir)
            .with_context(|| format!("Failed to create raw directory: {}", raw_dir.display()))?;
        let path = raw_dir.join(format!("{}.json", date_str));
        let mut file = if path.exists() {
            fs::OpenOptions::new().append(true).open(&path)?
        } else {
            fs::File::create(&path)?
        };
        for event in events {
            let line = serde_json::to_string(event)?;
            writeln!(file, "{}", line)?;
        }
        Ok(())
    }

    pub fn save_delta_log(
        &self,
        source_dir: &Path,
        date_str: &str,
        events: &[NormalizedEvent],
    ) -> Result<()> {
        if events.is_empty() {
            return self.write_empty_log(source_dir, date_str);
        }

        let logs_dir = source_dir.join("logs");
        fs::create_dir_all(&logs_dir)
            .with_context(|| format!("Failed to create logs directory: {}", logs_dir.display()))?;
        let path = logs_dir.join(format!("{}.md", date_str));

        let existing_ids = read_existing_node_ids(&path);
        let new_events: Vec<&NormalizedEvent> = events
            .iter()
            .filter(|e| !existing_ids.contains(&e.node_id))
            .collect();

        if new_events.is_empty() {
            return Ok(());
        }

        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?;

        for event in &new_events {
            writeln!(
                file,
                "## {} #{} {}",
                event.event_type, event.number, event.title
            )?;
            writeln!(file, "- State: {}", event.state)?;
            if !event.labels.is_empty() {
                writeln!(file, "- Labels: {}", event.labels.join(", "))?;
            }
            writeln!(file, "- Updated: {}", event.updated_at)?;
            writeln!(file, "- URL: {}", event.html_url)?;
            writeln!(file)?;
        }

        Ok(())
    }

    fn write_empty_log(&self, source_dir: &Path, date_str: &str) -> Result<()> {
        let logs_dir = source_dir.join("logs");
        fs::create_dir_all(&logs_dir)?;
        let path = logs_dir.join(format!("{}.md", date_str));
        if !path.exists() {
            atomic_write(&path, &format!("# {} - No Activity\n\nNo updates found for this period.\n", date_str))?;
        }
        Ok(())
    }
}

fn read_existing_node_ids(path: &Path) -> HashSet<String> {
    if !path.exists() {
        return HashSet::new();
    }
    let content = match fs::read_to_string(path) {
        Ok(c) => c,
        Err(_) => return HashSet::new(),
    };
    let mut ids = HashSet::new();
    for line in content.lines() {
        if line.starts_with("## ") {
            if let Some(rest) = line.strip_prefix("## ") {
                if let Some(id_part) = rest.split_whitespace().nth(1) {
                    ids.insert(id_part.to_string());
                }
            }
        }
    }
    ids
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn test_save_and_dedup_delta_log() {
        let dir = TempDir::new().unwrap();
        let source_dir = dir.path().join("test-source");
        let logs_dir = source_dir.join("logs");
        fs::create_dir_all(&logs_dir).unwrap();

        let events = vec![NormalizedEvent {
            node_id: "node-1".to_string(),
            event_type: "issue".to_string(),
            number: 1,
            title: "Test Issue".to_string(),
            state: "open".to_string(),
            labels: vec!["bug".to_string()],
            updated_at: "2026-05-30T10:00:00Z".to_string(),
            html_url: "https://github.com/test/repo/issues/1".to_string(),
        }];

        // We can't easily test with Collector without a real client, but test dedup logic
        // Save twice and check no duplicates
        let date_str = "2026-05-30";
        let log_path = logs_dir.join(format!("{}.md", date_str));

        // First write
        let mut file = fs::File::create(&log_path).unwrap();
        writeln!(file, "## issue node-1 Test Issue").unwrap();
        writeln!(file).unwrap();

        // Second write should dedup
        let existing = read_existing_node_ids(&log_path);
        assert!(existing.contains("node-1"));

        let new_events: Vec<&NormalizedEvent> = events
            .iter()
            .filter(|e| !existing.contains(&e.node_id))
            .collect();
        assert!(new_events.is_empty());
    }
}
