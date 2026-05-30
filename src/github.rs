use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, ETAG, IF_NONE_MATCH, LINK, USER_AGENT};
use reqwest::{Client, Response, StatusCode};
use serde::de::DeserializeOwned;
use std::time::Duration;

use crate::models::{GitHubIssue, GitHubPullRequest, WatcherError};

const DEFAULT_GITHUB_API_BASE: &str = "https://api.github.com";
const MAX_RETRY_ATTEMPTS: u32 = 3;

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
        Ok(Self { client, token, base_url })
    }

    fn auth_headers(&self) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {}", self.token)).unwrap(),
        );
        headers.insert(ACCEPT, HeaderValue::from_static("application/vnd.github.v3+json"));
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
            .map_err(|e| WatcherError::Network(format!("Failed to fetch repo {}/{}: {}", owner, repo, e)))?;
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
        self.fetch_paginated::<GitHubIssue>(&url, etag).await
    }

    pub async fn fetch_pull_requests(
        &self,
        owner: &str,
        repo: &str,
        etag: Option<&str>,
    ) -> Result<(Vec<GitHubPullRequest>, Option<String>), WatcherError> {
        let url = format!(
            "{}/repos/{}/{}/pulls?state=all&sort=updated&direction=asc&per_page=100",
            self.base_url, owner, repo
        );
        self.fetch_paginated::<GitHubPullRequest>(&url, etag).await
    }

    async fn fetch_paginated<T: DeserializeOwned>(
        &self,
        start_url: &str,
        etag: Option<&str>,
    ) -> Result<(Vec<T>, Option<String>), WatcherError> {
        let mut all_items = Vec::new();
        let mut next_url = Some(start_url.to_string());
        let mut new_etag: Option<String> = None;
        let mut retry_count = 0u32;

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

            if status == StatusCode::NOT_MODIFIED {
                return Ok((all_items, etag.map(String::from)));
            }

            if status == StatusCode::UNAUTHORIZED {
                return Err(WatcherError::Auth(
                    "GitHub authentication failed (HTTP 401). Check your token with 'watcher config set github-token <token>' or the WATCHER_GITHUB_TOKEN env var.".to_string(),
                ));
            }

            if status == StatusCode::FORBIDDEN {
                return Err(WatcherError::Auth(
                    "GitHub access forbidden (HTTP 403). Your token may not have access to this repository or may have exceeded rate limits.".to_string(),
                ));
            }

            if status == StatusCode::TOO_MANY_REQUESTS {
                retry_count += 1;
                if retry_count > MAX_RETRY_ATTEMPTS {
                    return Err(WatcherError::Network(
                        "GitHub rate limit exhausted after retries. Try again later.".to_string(),
                    ));
                }
                let retry_after = attempt
                    .headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(60);
                tokio::time::sleep(Duration::from_secs(retry_after.max(1))).await;
                next_url = Some(url);
                continue;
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
            let items: Vec<T> = attempt
                .json()
                .await
                .map_err(|e| WatcherError::Network(format!("Failed to parse GitHub response: {}", e)))?;
            all_items.extend(items);

            next_url = parse_next_link(&link_headers);
        }

        Ok((all_items, new_etag))
    }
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

pub fn extract_owner_repo(input: &str) -> Result<(String, String), WatcherError> {
    let parsed = url::Url::parse(input)
        .map_err(|_| WatcherError::Usage(format!("Not a valid URL: {}", input)))?;

    if parsed.scheme() != "https" && parsed.scheme() != "http" {
        return Err(WatcherError::Usage("Only https:// GitHub URLs are supported.".to_string()));
    }
    if parsed.host_str() != Some("github.com") {
        return Err(WatcherError::Usage(format!(
            "Not a GitHub URL: {}. Only github.com repositories are supported.",
            input
        )));
    }
    if parsed.username() != "" || parsed.password().is_some() {
        return Err(WatcherError::Usage("GitHub URLs must not contain credentials.".to_string()));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(WatcherError::Usage("GitHub URLs must not contain query strings or fragments.".to_string()));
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
        return Err(WatcherError::Usage("Repository owner and name must not be empty.".to_string()));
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
}
