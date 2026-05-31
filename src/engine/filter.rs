use chrono::{DateTime, Utc};

use crate::models::{GitHubIssue, GitHubPullRequest};

pub trait EventFilter<T> {
    fn matches(&self, item: &T) -> bool;
}

pub struct WindowActivityFilter {
    window_start: DateTime<Utc>,
    window_end: DateTime<Utc>,
}

impl WindowActivityFilter {
    pub fn new(window_start: DateTime<Utc>, window_end: DateTime<Utc>) -> Self {
        Self {
            window_start,
            window_end,
        }
    }

    fn timestamp_in_window(&self, timestamp: &str) -> bool {
        chrono::DateTime::parse_from_rfc3339(timestamp)
            .map(|dt| {
                let dt_utc = dt.with_timezone(&Utc);
                dt_utc >= self.window_start && dt_utc < self.window_end
            })
            .unwrap_or(false)
    }
}

impl EventFilter<GitHubIssue> for WindowActivityFilter {
    fn matches(&self, issue: &GitHubIssue) -> bool {
        issue.pull_request.is_none() && self.timestamp_in_window(&issue.created_at)
    }
}

impl EventFilter<GitHubPullRequest> for WindowActivityFilter {
    fn matches(&self, pr: &GitHubPullRequest) -> bool {
        self.timestamp_in_window(&pr.created_at)
            || pr
                .merged_at
                .as_deref()
                .map(|merged_at| self.timestamp_in_window(merged_at))
                .unwrap_or(false)
    }
}
