use chrono::{DateTime, Utc};
use reqwest::header::{
    HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, ETAG, IF_NONE_MATCH, LINK, USER_AGENT,
};
use reqwest::{Client, Response, StatusCode};
use serde::de::DeserializeOwned;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::models::{
    GitHubIssue, GitHubIssueComment, GitHubPullRequest, GitHubPullRequestFile,
    GitHubPullRequestReview, WatcherError,
};

const DEFAULT_GITHUB_API_BASE: &str = "https://api.github.com";
const GITHUB_PRIMARY_RATE_LIMIT_AUTHENTICATED_PER_HOUR: u32 = 5_000;
const GITHUB_SECONDARY_REST_POINTS_PER_MINUTE: u32 = 900;
const MAX_RETRY_ATTEMPTS: u32 = 3;
const SECONDARY_RATE_LIMIT_DEFAULT_WAIT_SECONDS: u64 = 60;
const RATE_LIMIT_RESET_SKEW_SECONDS: u64 = 1;

pub struct GitHubClient {
    client: Client,
    token: String,
    base_url: String,
}

impl GitHubClient {
    pub fn new(token: String) -> Result<Self, WatcherError> {
        Self::with_base_url(token, DEFAULT_GITHUB_API_BASE.to_string())
    }

    pub fn with_base_url(token: String, base_url: String) -> Result<Self, WatcherError> {
        let client = Client::builder()
            .timeout(Duration::from_secs(30))
            .user_agent("watcher-cli/0.1.0")
            .build()
            .map_err(|e| WatcherError::Network(format!("Failed to create HTTP client: {}", e)))?;
        Ok(Self {
            client,
            token,
            base_url,
        })
    }

    fn auth_headers(&self) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {}", self.token)).unwrap(),
        );
        headers.insert(
            ACCEPT,
            HeaderValue::from_static("application/vnd.github.v3+json"),
        );
        headers.insert(USER_AGENT, HeaderValue::from_static("watcher-cli/0.1.0"));
        headers
    }

    pub async fn get_repo(&self, owner: &str, repo: &str) -> Result<Response, WatcherError> {
        let url = format!("{}/repos/{}/{}", self.base_url, owner, repo);
        let resp = self
            .client
            .get(&url)
            .headers(self.auth_headers())
            .send()
            .await
            .map_err(|e| {
                WatcherError::Network(format!("Failed to fetch repo {}/{}: {}", owner, repo, e))
            })?;
        Ok(resp)
    }

    pub async fn fetch_issues(
        &self,
        owner: &str,
        repo: &str,
        since: &str,
        etag: Option<&str>,
    ) -> Result<(Vec<GitHubIssue>, Option<String>), WatcherError> {
        let url = format!(
            "{}/repos/{}/{}/issues?state=all&sort=updated&direction=asc&per_page=100&since={}",
            self.base_url, owner, repo, since
        );
        self.fetch_paginated::<GitHubIssue, _>(&url, etag, |_| false)
            .await
    }

    pub async fn fetch_pull_requests(
        &self,
        owner: &str,
        repo: &str,
        window_start: DateTime<Utc>,
        etag: Option<&str>,
    ) -> Result<(Vec<GitHubPullRequest>, Option<String>), WatcherError> {
        let url = format!(
            "{}/repos/{}/{}/pulls?state=all&sort=updated&direction=desc&per_page=100",
            self.base_url, owner, repo
        );
        self.fetch_paginated::<GitHubPullRequest, _>(&url, etag, move |items| {
            items.iter().any(|pr| {
                chrono::DateTime::parse_from_rfc3339(&pr.updated_at)
                    .map(|updated| updated.with_timezone(&Utc) < window_start)
                    .unwrap_or(false)
            })
        })
        .await
    }

    pub async fn fetch_issue_comments(
        &self,
        owner: &str,
        repo: &str,
        issue_number: u64,
    ) -> Result<Vec<GitHubIssueComment>, WatcherError> {
        let url = format!(
            "{}/repos/{}/{}/issues/{}/comments?per_page=100",
            self.base_url, owner, repo, issue_number
        );
        self.fetch_paginated::<GitHubIssueComment, _>(&url, None, |_| false)
            .await
            .map(|(items, _)| items)
    }

    pub async fn fetch_pull_request_reviews(
        &self,
        owner: &str,
        repo: &str,
        pull_number: u64,
    ) -> Result<Vec<GitHubPullRequestReview>, WatcherError> {
        let url = format!(
            "{}/repos/{}/{}/pulls/{}/reviews?per_page=100",
            self.base_url, owner, repo, pull_number
        );
        self.fetch_paginated::<GitHubPullRequestReview, _>(&url, None, |_| false)
            .await
            .map(|(items, _)| items)
    }

    pub async fn fetch_pull_request_files(
        &self,
        owner: &str,
        repo: &str,
        pull_number: u64,
    ) -> Result<Vec<GitHubPullRequestFile>, WatcherError> {
        let url = format!(
            "{}/repos/{}/{}/pulls/{}/files?per_page=100",
            self.base_url, owner, repo, pull_number
        );
        self.fetch_paginated::<GitHubPullRequestFile, _>(&url, None, |_| false)
            .await
            .map(|(items, _)| items)
    }

    async fn fetch_paginated<T, F>(
        &self,
        start_url: &str,
        etag: Option<&str>,
        mut should_stop_after_page: F,
    ) -> Result<(Vec<T>, Option<String>), WatcherError>
    where
        T: DeserializeOwned,
        F: FnMut(&[T]) -> bool,
    {
        let mut all_items = Vec::new();
        let mut next_url = Some(start_url.to_string());
        let mut new_etag: Option<String> = None;
        let mut retry_count = 0u32;
        let mut page = 1usize;

        let mut headers = self.auth_headers();
        if let Some(tag) = etag {
            headers.insert(IF_NONE_MATCH, HeaderValue::from_str(tag).unwrap());
        }

        while let Some(url) = next_url.take() {
            let attempt = self
                .client
                .get(&url)
                .headers(headers.clone())
                .send()
                .await
                .map_err(|e| WatcherError::Network(format!("Failed to fetch {}: {}", url, e)))?;

            let status = attempt.status();
            log::info!("      page {}: HTTP {}", page, status);

            if status == StatusCode::NOT_MODIFIED {
                return Ok((all_items, etag.map(String::from)));
            }

            if status == StatusCode::UNAUTHORIZED {
                return Err(WatcherError::Auth(
                    "GitHub authentication failed (HTTP 401). Check your token with 'watcher config set github-token <token>' or the WATCHER_GITHUB_TOKEN env var.".to_string(),
                ));
            }

            if status == StatusCode::FORBIDDEN || status == StatusCode::TOO_MANY_REQUESTS {
                if let Some(delay) = rate_limit_retry_delay(
                    status,
                    attempt.headers(),
                    retry_count + 1,
                    now_epoch_seconds(),
                ) {
                    retry_count += 1;
                    if retry_count > MAX_RETRY_ATTEMPTS {
                        return Err(WatcherError::Network(format!(
                            "GitHub rate limit exhausted after {} retry attempt(s). Authenticated REST primary limit is {} requests/hour; secondary REST limit is {} points/minute. Try again after the retry-after or x-ratelimit-reset window.",
                            MAX_RETRY_ATTEMPTS,
                            GITHUB_PRIMARY_RATE_LIMIT_AUTHENTICATED_PER_HOUR,
                            GITHUB_SECONDARY_REST_POINTS_PER_MINUTE
                        )));
                    }
                    log::info!(
                        "      page {}: rate limited (HTTP {}); retrying after {} second(s).",
                        page,
                        status,
                        delay.as_secs()
                    );
                    tokio::time::sleep(delay).await;
                    next_url = Some(url);
                    continue;
                }
            }

            if status == StatusCode::FORBIDDEN {
                return Err(WatcherError::Auth(
                    "GitHub access forbidden (HTTP 403). Your token may not have access to this repository or may have exceeded rate limits.".to_string(),
                ));
            }

            if !status.is_success() {
                return Err(WatcherError::Network(format!(
                    "GitHub API error: HTTP {} for repository. Response body redacted to avoid leaking auth data.",
                    status
                )));
            }

            if new_etag.is_none() {
                new_etag = attempt
                    .headers()
                    .get(ETAG)
                    .and_then(|v| v.to_str().ok())
                    .map(String::from);
            }

            let link_headers = attempt.headers().clone();
            let body = attempt.text().await.map_err(|e| {
                WatcherError::Network(format!(
                    "Failed to read GitHub response body for {} (HTTP {}): {}. This usually means a transient network, proxy, or compression failure; retry the command.",
                    url, status, e
                ))
            })?;
            let items: Vec<T> = serde_json::from_str(&body).map_err(|e| {
                let github_message = extract_github_message(&body)
                    .map(|m| format!(" GitHub message: {}.", m))
                    .unwrap_or_default();
                WatcherError::Network(format!(
                    "Failed to parse GitHub JSON response for {} (HTTP {}, expected array): {}.{} Response preview: {}",
                    url,
                    status,
                    e,
                    github_message,
                    response_preview(&body)
                ))
            })?;
            let stop_after_page = should_stop_after_page(&items);
            log::info!("      page {}: parsed {} item(s).", page, items.len());
            all_items.extend(items);

            if stop_after_page {
                log::info!(
                    "      stopping pagination after page {}; remaining items are older than the run window.",
                    page
                );
                break;
            }

            next_url = parse_next_link(&link_headers);
            if next_url.is_some() {
                if let Some(delay) =
                    primary_rate_limit_reset_delay(&link_headers, now_epoch_seconds())
                {
                    log::info!(
                        "      primary rate limit exhausted after page {}; waiting {} second(s) before next page.",
                        page,
                        delay.as_secs()
                    );
                    tokio::time::sleep(delay).await;
                }
            }
            page += 1;
        }

        Ok((all_items, new_etag))
    }
}

fn extract_github_message(body: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    let message = value.get("message")?.as_str()?;
    Some(sanitize_preview(message, 240))
}

fn response_preview(body: &str) -> String {
    sanitize_preview(body, 500)
}

fn sanitize_preview(input: &str, max_chars: usize) -> String {
    let mut preview = String::new();
    for ch in input.chars().take(max_chars) {
        match ch {
            '\n' => preview.push_str("\\n"),
            '\r' => preview.push_str("\\r"),
            '\t' => preview.push_str("\\t"),
            c if c.is_control() => preview.push(' '),
            c => preview.push(c),
        }
    }
    if input.chars().count() > max_chars {
        preview.push_str("...");
    }
    preview
}

fn parse_next_link(headers: &HeaderMap) -> Option<String> {
    let link_header = headers.get(LINK)?.to_str().ok()?;
    for part in link_header.split(',') {
        let trimmed = part.trim();
        if trimmed.contains("rel=\"next\"") {
            if let Some(start) = trimmed.find('<') {
                if let Some(end) = trimmed.find('>') {
                    return Some(trimmed[start + 1..end].to_string());
                }
            }
        }
    }
    None
}

fn rate_limit_retry_delay(
    status: StatusCode,
    headers: &HeaderMap,
    retry_attempt: u32,
    now_epoch_seconds: u64,
) -> Option<Duration> {
    retry_after_delay(headers)
        .or_else(|| primary_rate_limit_reset_delay(headers, now_epoch_seconds))
        .or_else(|| {
            if status == StatusCode::TOO_MANY_REQUESTS {
                Some(secondary_rate_limit_backoff(retry_attempt))
            } else {
                None
            }
        })
}

fn retry_after_delay(headers: &HeaderMap) -> Option<Duration> {
    header_u64(headers, "retry-after").map(|seconds| Duration::from_secs(seconds.max(1)))
}

fn primary_rate_limit_reset_delay(headers: &HeaderMap, now_epoch_seconds: u64) -> Option<Duration> {
    let remaining = header_u64(headers, "x-ratelimit-remaining")?;
    if remaining != 0 {
        return None;
    }
    let reset_at = header_u64(headers, "x-ratelimit-reset")?;
    let wait_seconds = reset_at
        .saturating_sub(now_epoch_seconds)
        .saturating_add(RATE_LIMIT_RESET_SKEW_SECONDS)
        .max(1);
    Some(Duration::from_secs(wait_seconds))
}

fn secondary_rate_limit_backoff(retry_attempt: u32) -> Duration {
    let exponent = retry_attempt.saturating_sub(1).min(5);
    let multiplier = 2_u64.saturating_pow(exponent);
    Duration::from_secs(SECONDARY_RATE_LIMIT_DEFAULT_WAIT_SECONDS.saturating_mul(multiplier))
}

fn header_u64(headers: &HeaderMap, name: &str) -> Option<u64> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u64>().ok())
}

fn now_epoch_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn extract_owner_repo(input: &str) -> Result<(String, String), WatcherError> {
    let parsed = url::Url::parse(input)
        .map_err(|_| WatcherError::Usage(format!("Not a valid URL: {}", input)))?;

    if parsed.scheme() != "https" && parsed.scheme() != "http" {
        return Err(WatcherError::Usage(
            "Only https:// GitHub URLs are supported.".to_string(),
        ));
    }
    if parsed.host_str() != Some("github.com") {
        return Err(WatcherError::Usage(format!(
            "Not a GitHub URL: {}. Only github.com repositories are supported.",
            input
        )));
    }
    if parsed.username() != "" || parsed.password().is_some() {
        return Err(WatcherError::Usage(
            "GitHub URLs must not contain credentials.".to_string(),
        ));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(WatcherError::Usage(
            "GitHub URLs must not contain query strings or fragments.".to_string(),
        ));
    }

    let raw_path = parsed.path().trim_end_matches('/');
    let path = raw_path.trim_end_matches(".git").trim_end_matches('/');
    let parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();

    if parts.len() != 2 {
        return Err(WatcherError::Usage(format!(
            "Not a valid GitHub repository URL: {}. Expected format: https://github.com/owner/repo",
            input
        )));
    }
    if parts[0].is_empty() || parts[1].is_empty() {
        return Err(WatcherError::Usage(
            "Repository owner and name must not be empty.".to_string(),
        ));
    }

    Ok((parts[0].to_string(), parts[1].to_string()))
}

pub fn canonical_url(owner: &str, repo: &str) -> String {
    format!("https://github.com/{}/{}", owner, repo)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_owner_repo() {
        assert_eq!(
            extract_owner_repo("https://github.com/owner/repo").unwrap(),
            ("owner".to_string(), "repo".to_string())
        );
        assert_eq!(
            extract_owner_repo("https://github.com/owner/repo/").unwrap(),
            ("owner".to_string(), "repo".to_string())
        );
        assert_eq!(
            extract_owner_repo("https://github.com/owner/repo.git").unwrap(),
            ("owner".to_string(), "repo".to_string())
        );
    }

    #[test]
    fn test_extract_owner_repo_rejects_extra_segments() {
        assert!(extract_owner_repo("https://github.com/owner/repo/settings").is_err());
        assert!(extract_owner_repo("https://github.com/owner/repo/issues/1").is_err());
    }

    #[test]
    fn test_extract_owner_repo_invalid() {
        assert!(extract_owner_repo("https://gitlab.com/owner/repo").is_err());
        assert!(extract_owner_repo("https://github.com/settings").is_err());
        assert!(extract_owner_repo("not-a-url").is_err());
    }

    #[test]
    fn test_canonical_url() {
        assert_eq!(
            canonical_url("owner", "repo"),
            "https://github.com/owner/repo"
        );
    }

    #[test]
    fn test_rate_limit_retry_delay_prefers_retry_after() {
        let mut headers = HeaderMap::new();
        headers.insert("retry-after", HeaderValue::from_static("2"));
        headers.insert("x-ratelimit-remaining", HeaderValue::from_static("0"));
        headers.insert("x-ratelimit-reset", HeaderValue::from_static("100"));

        let delay = rate_limit_retry_delay(StatusCode::TOO_MANY_REQUESTS, &headers, 1, 95)
            .expect("429 should produce a retry delay");

        assert_eq!(delay, Duration::from_secs(2));
    }

    #[test]
    fn test_rate_limit_retry_delay_uses_primary_reset_when_remaining_is_zero() {
        let mut headers = HeaderMap::new();
        headers.insert("x-ratelimit-remaining", HeaderValue::from_static("0"));
        headers.insert("x-ratelimit-reset", HeaderValue::from_static("100"));

        let delay = rate_limit_retry_delay(StatusCode::FORBIDDEN, &headers, 1, 95)
            .expect("primary rate limit exhaustion should produce a retry delay");

        assert_eq!(delay, Duration::from_secs(6));
    }

    #[test]
    fn test_rate_limit_retry_delay_uses_exponential_secondary_backoff() {
        let headers = HeaderMap::new();

        let delay = rate_limit_retry_delay(StatusCode::TOO_MANY_REQUESTS, &headers, 2, 95)
            .expect("429 without headers should still back off");

        assert_eq!(delay, Duration::from_secs(120));
    }
}
