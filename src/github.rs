use anyhow::{Context, Result};
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, ETAG, IF_NONE_MATCH, LINK, USER_AGENT};
use reqwest::{Client, Response, StatusCode};
use serde::de::DeserializeOwned;
use std::time::Duration;

use crate::models::{GitHubIssue, GitHubPullRequest};

const GITHUB_API_BASE: &str = "https://api.github.com";

pub struct GitHubClient {
    client: Client,
    token: String,
}

impl GitHubClient {
    pub fn new(token: String) -> Result<Self> {
        let client = Client::builder()
            .timeout(Duration::from_secs(30))
            .user_agent("watcher-cli/0.1.0")
            .build()
            .context("Failed to create HTTP client")?;
        Ok(Self { client, token })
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

    pub async fn get_repo(&self, owner: &str, repo: &str) -> Result<Response> {
        let url = format!("{}/repos/{}/{}", GITHUB_API_BASE, owner, repo);
        let resp = self
            .client
            .get(&url)
            .headers(self.auth_headers())
            .send()
            .await
            .with_context(|| format!("Failed to fetch repo {}/{}", owner, repo))?;
        Ok(resp)
    }

    pub async fn fetch_issues(
        &self,
        owner: &str,
        repo: &str,
        since: &str,
        etag: Option<&str>,
    ) -> Result<(Vec<GitHubIssue>, Option<String>)> {
        let url = format!(
            "{}/repos/{}/{}/issues?state=all&sort=updated&direction=asc&per_page=100&since={}",
            GITHUB_API_BASE, owner, repo, since
        );
        self.fetch_paginated::<GitHubIssue>(&url, etag).await
    }

    pub async fn fetch_pull_requests(
        &self,
        owner: &str,
        repo: &str,
        etag: Option<&str>,
    ) -> Result<(Vec<GitHubPullRequest>, Option<String>)> {
        let url = format!(
            "{}/repos/{}/{}/pulls?state=all&sort=updated&direction=asc&per_page=100",
            GITHUB_API_BASE, owner, repo
        );
        self.fetch_paginated::<GitHubPullRequest>(&url, etag).await
    }

    async fn fetch_paginated<T: DeserializeOwned>(
        &self,
        start_url: &str,
        etag: Option<&str>,
    ) -> Result<(Vec<T>, Option<String>)> {
        let mut all_items = Vec::new();
        let mut next_url = Some(start_url.to_string());
        let mut new_etag: Option<String> = None;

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
                .with_context(|| format!("Failed to fetch {}", url))?;

            if attempt.status() == StatusCode::NOT_MODIFIED {
                return Ok((all_items, etag.map(String::from)));
            }

            if attempt.status() == StatusCode::FORBIDDEN
                || attempt.status() == StatusCode::TOO_MANY_REQUESTS
            {
                let retry_after = attempt
                    .headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(60);
                if retry_after > 300 {
                    return Err(anyhow::anyhow!(
                        "GitHub rate limit exceeded. Retry after {} seconds.",
                        retry_after
                    ));
                }
                tokio::time::sleep(Duration::from_secs(retry_after.max(1))).await;
                next_url = Some(url);
                continue;
            }

            if !attempt.status().is_success() {
                let status = attempt.status();
                let _body = attempt.text().await.unwrap_or_default();
                return Err(anyhow::anyhow!(
                    "GitHub API error: HTTP {} for {}. Response body redacted to avoid leaking auth data.",
                    status,
                    start_url
                ));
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
                .with_context(|| format!("Failed to parse JSON from {}", url))?;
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

pub fn extract_owner_repo(url: &str) -> Result<(String, String)> {
    let cleaned = url
        .trim_end_matches('/')
        .trim_end_matches(".git")
        .to_string();

    let path = if let Some(idx) = cleaned.find("github.com/") {
        &cleaned[idx + "github.com/".len()..]
    } else {
        return Err(anyhow::anyhow!("Not a valid GitHub URL: {}", url));
    };

    let parts: Vec<&str> = path.split('/').collect();
    if parts.len() < 2 || parts[0].is_empty() || parts[1].is_empty() {
        return Err(anyhow::anyhow!("Not a valid GitHub repository URL: {}", url));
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
