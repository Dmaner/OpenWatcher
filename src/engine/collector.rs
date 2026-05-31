use chrono::{DateTime, Utc};
use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::Path;

use crate::config::atomic_write;
use crate::data::github::GitHubClient;
use crate::models::{GitHubIssue, GitHubPullRequest, NormalizedEvent, WatcherError};

pub struct Collector {
    client: GitHubClient,
}

#[derive(Debug)]
pub struct CollectionResult {
    pub events: Vec<NormalizedEvent>,
    pub issues_etag: Option<String>,
    pub pulls_etag: Option<String>,
    pub raw_issues: Vec<GitHubIssue>,
    pub raw_prs: Vec<GitHubPullRequest>,
}

impl Collector {
    pub fn new(client: GitHubClient) -> Self {
        Self { client }
    }

    pub async fn collect(
        &self,
        owner: &str,
        repo: &str,
        window_start: DateTime<Utc>,
        window_end: DateTime<Utc>,
        issues_etag: Option<&str>,
        pulls_etag: Option<&str>,
    ) -> Result<CollectionResult, WatcherError> {
        let since = window_start.format("%Y-%m-%dT%H:%M:%SZ").to_string();

        println!("    - Requesting GitHub issues endpoint...");
        let (issues, new_issues_etag) = self
            .client
            .fetch_issues(owner, repo, &since, issues_etag)
            .await?;
        println!("    - Issues response: {} raw item(s).", issues.len());

        println!("    - Requesting GitHub pull requests endpoint...");
        let (prs, new_pulls_etag) = self
            .client
            .fetch_pull_requests(owner, repo, window_start, pulls_etag)
            .await?;
        println!("    - Pull requests response: {} raw item(s).", prs.len());

        let filtered_issues: Vec<GitHubIssue> = issues
            .into_iter()
            .filter(|i| i.pull_request.is_none())
            .filter(|i| opened_in_window(&i.created_at, window_start, window_end))
            .collect();

        let filtered_prs: Vec<GitHubPullRequest> = prs
            .into_iter()
            .filter(|pr| pr_opened_or_merged_in_window(pr, window_start, window_end))
            .collect();

        let issue_events: Vec<NormalizedEvent> = filtered_issues
            .iter()
            .map(NormalizedEvent::from_issue)
            .collect();

        let pr_events: Vec<NormalizedEvent> =
            filtered_prs.iter().map(NormalizedEvent::from_pr).collect();

        let mut events = issue_events;
        events.extend(pr_events);

        println!(
            "    - Window filter complete: {} issue(s), {} pull request(s), {} normalized event(s).",
            filtered_issues.len(),
            filtered_prs.len(),
            events.len()
        );

        Ok(CollectionResult {
            events,
            issues_etag: new_issues_etag,
            pulls_etag: new_pulls_etag,
            raw_issues: filtered_issues,
            raw_prs: filtered_prs,
        })
    }

    pub fn save_raw(
        &self,
        source_dir: &Path,
        date_str: &str,
        issues: &[GitHubIssue],
        prs: &[GitHubPullRequest],
    ) -> Result<(), WatcherError> {
        let raw_dir = source_dir.join("raw");
        fs::create_dir_all(&raw_dir)
            .map_err(|e| WatcherError::Config(format!("Failed to create raw directory: {}", e)))?;
        let path = raw_dir.join(format!("{}.json", date_str));

        let mut seen_ids = read_existing_raw_node_ids(&path);
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|e| WatcherError::Config(format!("Failed to open raw file: {}", e)))?;

        for issue in issues {
            if !seen_ids.insert(issue.node_id.clone()) {
                continue;
            }
            let line = serde_json::to_string(issue)
                .map_err(|e| WatcherError::Config(format!("Failed to serialize issue: {}", e)))?;
            writeln!(file, "{}", line)
                .map_err(|e| WatcherError::Config(format!("Failed to write raw data: {}", e)))?;
        }
        for pr in prs {
            if !seen_ids.insert(pr.node_id.clone()) {
                continue;
            }
            let line = serde_json::to_string(pr)
                .map_err(|e| WatcherError::Config(format!("Failed to serialize PR: {}", e)))?;
            writeln!(file, "{}", line)
                .map_err(|e| WatcherError::Config(format!("Failed to write raw data: {}", e)))?;
        }
        Ok(())
    }

    pub fn save_delta_log(
        &self,
        source_dir: &Path,
        date_str: &str,
        events: &[NormalizedEvent],
    ) -> Result<(), WatcherError> {
        let logs_dir = source_dir.join("logs");
        fs::create_dir_all(&logs_dir)
            .map_err(|e| WatcherError::Config(format!("Failed to create logs directory: {}", e)))?;
        let path = logs_dir.join(format!("{}.md", date_str));

        let mut seen_ids = read_existing_node_ids(&path);
        let new_events: Vec<&NormalizedEvent> = events
            .iter()
            .filter(|e| seen_ids.insert(e.node_id.clone()))
            .collect();

        if new_events.is_empty() {
            if !path.exists() {
                atomic_write(
                    &path,
                    &format!(
                        "# {} - No Activity\n\nNo updates found for this period.\n",
                        date_str
                    ),
                )
                .map_err(|e| WatcherError::Config(format!("Failed to write log: {}", e)))?;
            }
            return Ok(());
        }

        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|e| WatcherError::Config(format!("Failed to open log file: {}", e)))?;

        for event in &new_events {
            writeln!(
                file,
                "## {} #{} {}",
                event.event_type, event.number, event.title
            )
            .map_err(|e| WatcherError::Config(format!("Failed to write log: {}", e)))?;
            writeln!(file, "<!-- node_id: {} -->", event.node_id)
                .map_err(|e| WatcherError::Config(format!("Failed to write log: {}", e)))?;
            writeln!(file, "- State: {}", event.state)
                .map_err(|e| WatcherError::Config(format!("Failed to write log: {}", e)))?;
            if !event.labels.is_empty() {
                writeln!(file, "- Labels: {}", event.labels.join(", "))
                    .map_err(|e| WatcherError::Config(format!("Failed to write log: {}", e)))?;
            }
            writeln!(file, "- Updated: {}", event.updated_at)
                .map_err(|e| WatcherError::Config(format!("Failed to write log: {}", e)))?;
            writeln!(file, "- URL: {}", event.html_url)
                .map_err(|e| WatcherError::Config(format!("Failed to write log: {}", e)))?;
            writeln!(file)
                .map_err(|e| WatcherError::Config(format!("Failed to write log: {}", e)))?;
        }

        Ok(())
    }
}

fn in_window(updated_at: &str, window_start: DateTime<Utc>, window_end: DateTime<Utc>) -> bool {
    if let Ok(updated) = chrono::DateTime::parse_from_rfc3339(updated_at) {
        let updated_utc = updated.with_timezone(&Utc);
        updated_utc >= window_start && updated_utc < window_end
    } else {
        false
    }
}

fn opened_in_window(
    created_at: &str,
    window_start: DateTime<Utc>,
    window_end: DateTime<Utc>,
) -> bool {
    in_window(created_at, window_start, window_end)
}

fn pr_opened_or_merged_in_window(
    pr: &GitHubPullRequest,
    window_start: DateTime<Utc>,
    window_end: DateTime<Utc>,
) -> bool {
    opened_in_window(&pr.created_at, window_start, window_end)
        || pr
            .merged_at
            .as_deref()
            .map(|merged_at| in_window(merged_at, window_start, window_end))
            .unwrap_or(false)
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
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("<!-- node_id: ") {
            if let Some(end) = rest.find(" -->") {
                ids.insert(rest[..end].to_string());
            }
        }
    }
    ids
}

fn read_existing_raw_node_ids(path: &Path) -> HashSet<String> {
    if !path.exists() {
        return HashSet::new();
    }
    let content = match fs::read_to_string(path) {
        Ok(c) => c,
        Err(_) => return HashSet::new(),
    };
    let mut ids = HashSet::new();
    for line in content.lines() {
        if line.trim().is_empty() {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(line) {
            if let Some(node_id) = val.get("node_id").and_then(|v| v.as_str()) {
                ids.insert(node_id.to_string());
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
    fn test_dedup_by_node_id_metadata() {
        let dir = TempDir::new().unwrap();
        let source_dir = dir.path().join("test-source");
        let logs_dir = source_dir.join("logs");
        fs::create_dir_all(&logs_dir).unwrap();
        let date_str = "2026-05-31";
        let log_path = logs_dir.join(format!("{}.md", date_str));

        // Write a log entry with the production format including node_id metadata
        let mut file = fs::File::create(&log_path).unwrap();
        writeln!(file, "## pull_request #42 Some Feature").unwrap();
        writeln!(file, "<!-- node_id: N_pr_abc123 -->").unwrap();
        writeln!(file, "- State: open").unwrap();
        writeln!(file, "- Updated: 2026-05-31T10:00:00Z").unwrap();
        writeln!(file, "- URL: https://github.com/test/repo/pull/42").unwrap();
        writeln!(file).unwrap();

        // Write same event again
        let mut file2 = fs::OpenOptions::new().append(true).open(&log_path).unwrap();
        writeln!(file2, "## pull_request #42 Some Feature").unwrap();
        writeln!(file2, "<!-- node_id: N_pr_abc123 -->").unwrap();
        writeln!(file2, "- State: open").unwrap();
        writeln!(file2, "- Updated: 2026-05-31T10:00:00Z").unwrap();
        writeln!(file2, "- URL: https://github.com/test/repo/pull/42").unwrap();
        writeln!(file2).unwrap();

        // The dedup function should find the existing node_id
        let existing = read_existing_node_ids(&log_path);
        assert!(
            existing.contains("N_pr_abc123"),
            "node_id should be extracted from metadata comment"
        );

        // Verify a second write would be deduplicated
        let events = [NormalizedEvent {
            node_id: "N_pr_abc123".to_string(),
            event_type: "pull_request".to_string(),
            number: 42,
            title: "Some Feature".to_string(),
            state: "open".to_string(),
            labels: vec![],
            updated_at: "2026-05-31T10:00:00Z".to_string(),
            html_url: "https://github.com/test/repo/pull/42".to_string(),
        }];
        let new_events: Vec<&NormalizedEvent> = events
            .iter()
            .filter(|e| !existing.contains(&e.node_id))
            .collect();
        assert!(new_events.is_empty(), "existing node_id should cause dedup");
    }

    #[test]
    fn test_new_node_ids_pass_dedup() {
        let dir = TempDir::new().unwrap();
        let source_dir = dir.path().join("test-source");
        let logs_dir = source_dir.join("logs");
        fs::create_dir_all(&logs_dir).unwrap();
        let log_path = logs_dir.join("2026-05-31.md");

        // Write one entry
        let mut file = fs::File::create(&log_path).unwrap();
        writeln!(file, "## issue #1 First Bug").unwrap();
        writeln!(file, "<!-- node_id: N_issue_1 -->").unwrap();
        writeln!(file, "- State: open").unwrap();
        writeln!(file).unwrap();

        let existing = read_existing_node_ids(&log_path);
        assert!(existing.contains("N_issue_1"));

        // New event with different node_id should NOT be filtered out
        let events = [NormalizedEvent {
            node_id: "N_issue_2".to_string(),
            event_type: "issue".to_string(),
            number: 2,
            title: "Second Bug".to_string(),
            state: "open".to_string(),
            labels: vec![],
            updated_at: "2026-05-31T11:00:00Z".to_string(),
            html_url: "https://github.com/test/repo/issues/2".to_string(),
        }];
        let new_events: Vec<&NormalizedEvent> = events
            .iter()
            .filter(|e| !existing.contains(&e.node_id))
            .collect();
        assert_eq!(new_events.len(), 1);
        assert_eq!(new_events[0].node_id, "N_issue_2");
    }

    #[test]
    fn test_in_batch_dedup() {
        // When the same node_id appears twice in a single batch, only one should pass
        let events = [
            NormalizedEvent {
                node_id: "N_dup".to_string(),
                event_type: "issue".to_string(),
                number: 1,
                title: "First".to_string(),
                state: "open".to_string(),
                labels: vec![],
                updated_at: "2026-05-31T10:00:00Z".to_string(),
                html_url: "https://github.com/test/repo/issues/1".to_string(),
            },
            NormalizedEvent {
                node_id: "N_dup".to_string(),
                event_type: "issue".to_string(),
                number: 1,
                title: "First (dup)".to_string(),
                state: "open".to_string(),
                labels: vec![],
                updated_at: "2026-05-31T10:00:00Z".to_string(),
                html_url: "https://github.com/test/repo/issues/1".to_string(),
            },
            NormalizedEvent {
                node_id: "N_unique".to_string(),
                event_type: "issue".to_string(),
                number: 2,
                title: "Second".to_string(),
                state: "open".to_string(),
                labels: vec![],
                updated_at: "2026-05-31T11:00:00Z".to_string(),
                html_url: "https://github.com/test/repo/issues/2".to_string(),
            },
        ];

        let mut seen = HashSet::new();
        let deduped: Vec<&NormalizedEvent> = events
            .iter()
            .filter(|e| seen.insert(e.node_id.clone()))
            .collect();

        assert_eq!(deduped.len(), 2);
        assert_eq!(deduped[0].title, "First");
        assert_eq!(deduped[1].title, "Second");
    }
}
