#[cfg(test)]
mod tests {
    use std::fs;
    use tempfile::TempDir;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn mock_issue_json(id: u64, node_id: &str, number: u64, title: &str, updated_at: &str, has_pr: bool) -> serde_json::Value {
        let mut issue = serde_json::json!({
            "id": id,
            "node_id": node_id,
            "number": number,
            "title": title,
            "state": "open",
            "labels": [],
            "updated_at": updated_at,
            "html_url": format!("https://github.com/test/repo/issues/{}", number),
        });
        if has_pr {
            issue["pull_request"] = serde_json::json!({});
        }
        issue
    }

    fn mock_pr_json(id: u64, node_id: &str, number: u64, title: &str, updated_at: &str) -> serde_json::Value {
        serde_json::json!({
            "id": id,
            "node_id": node_id,
            "number": number,
            "title": title,
            "state": "open",
            "labels": [],
            "updated_at": updated_at,
            "html_url": format!("https://github.com/test/repo/pull/{}", number),
        })
    }

    fn setup_project(dir: &TempDir) -> std::path::PathBuf {
        let proj = dir.path().join("proj");
        fs::create_dir_all(proj.join("sources")).unwrap();
        fs::create_dir_all(proj.join("reports")).unwrap();
        let config = r#"
name = "testproj"
schema_version = "0.1"
timezone = "UTC"
"#;
        fs::write(proj.join("watcher.toml"), config).unwrap();

        // Create source config
        let source_dir = proj.join("sources").join("test-repo");
        fs::create_dir_all(&source_dir).unwrap();
        fs::create_dir_all(source_dir.join("raw")).unwrap();
        fs::create_dir_all(source_dir.join("logs")).unwrap();
        let src_config = r#"
name = "test/repo"
type = "github"
url = "https://github.com/test/repo"
owner = "test"
repo = "repo"
"#;
        fs::write(source_dir.join("config.toml"), src_config).unwrap();

        proj
    }

    #[tokio::test]
    async fn test_github_normal_collection() {
        let server = MockServer::start().await;
        let dir = TempDir::new().unwrap();
        let _proj = setup_project(&dir);

        let updated = "2026-05-31T10:00:00Z";

        Mock::given(method("GET"))
            .and(path("/repos/test/repo/issues"))
            .respond_with(ResponseTemplate::new(200).set_body_json(vec![
                mock_issue_json(1, "N_issue_1", 1, "Fix bug", updated, false),
            ]))
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/repos/test/repo/pulls"))
            .respond_with(ResponseTemplate::new(200).set_body_json(vec![
                mock_pr_json(100, "N_pr_100", 100, "Add feature", updated),
            ]))
            .mount(&server)
            .await;

        let client = watcher::github::GitHubClient::with_base_url("test-token".to_string(), server.uri()).unwrap();
        let collector = watcher::collector::Collector::new(client);

        use chrono::{DateTime, Utc};
        let start = DateTime::parse_from_rfc3339("2026-05-31T00:00:00Z").unwrap().with_timezone(&Utc);
        let end = DateTime::parse_from_rfc3339("2026-05-31T23:59:59Z").unwrap().with_timezone(&Utc);

        let result = collector.collect("test", "repo", start, end, None, None).await.unwrap();

        assert_eq!(result.events.len(), 2);
        assert!(result.events.iter().any(|e| e.event_type == "issue"));
        assert!(result.events.iter().any(|e| e.event_type == "pull_request"));
        // Raw must be filtered to window
        assert_eq!(result.raw_issues.len(), 1);
        assert_eq!(result.raw_prs.len(), 1);
    }

    #[tokio::test]
    async fn test_github_pr_in_issues_filtered() {
        let server = MockServer::start().await;
        let dir = TempDir::new().unwrap();
        let _proj = setup_project(&dir);

        let updated = "2026-05-31T10:00:00Z";

        Mock::given(method("GET"))
            .and(path("/repos/test/repo/issues"))
            .respond_with(ResponseTemplate::new(200).set_body_json(vec![
                mock_issue_json(1, "N_issue_1", 1, "Real issue", updated, false),
                mock_issue_json(2, "N_pr_as_issue", 2, "Actually a PR", updated, true),
            ]))
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/repos/test/repo/pulls"))
            .respond_with(ResponseTemplate::new(200).set_body_json(vec![
                mock_pr_json(100, "N_pr_100", 2, "Actually a PR", updated),
            ]))
            .mount(&server)
            .await;

        let client = watcher::github::GitHubClient::with_base_url("test-token".to_string(), server.uri()).unwrap();
        let collector = watcher::collector::Collector::new(client);

        use chrono::{DateTime, Utc};
        let start = DateTime::parse_from_rfc3339("2026-05-31T00:00:00Z").unwrap().with_timezone(&Utc);
        let end = DateTime::parse_from_rfc3339("2026-05-31T23:59:59Z").unwrap().with_timezone(&Utc);

        let result = collector.collect("test", "repo", start, end, None, None).await.unwrap();

        // PR-shaped item in /issues should be filtered from events
        let issue_events: Vec<_> = result.events.iter().filter(|e| e.event_type == "issue").collect();
        assert_eq!(issue_events.len(), 1);
        assert_eq!(issue_events[0].number, 1);
        // Raw issues should also have PR-shaped items filtered
        assert_eq!(result.raw_issues.len(), 1);
        assert_eq!(result.raw_issues[0].number, 1);
    }

    #[tokio::test]
    async fn test_github_auth_error_401() {
        let server = MockServer::start().await;
        let dir = TempDir::new().unwrap();
        let _proj = setup_project(&dir);

        Mock::given(method("GET"))
            .and(path("/repos/test/repo/issues"))
            .respond_with(ResponseTemplate::new(401))
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/repos/test/repo/pulls"))
            .respond_with(ResponseTemplate::new(200).set_body_json(Vec::<serde_json::Value>::new()))
            .mount(&server)
            .await;

        let client = watcher::github::GitHubClient::with_base_url("bad-token".to_string(), server.uri()).unwrap();
        let collector = watcher::collector::Collector::new(client);

        use chrono::{DateTime, Utc};
        let start = DateTime::parse_from_rfc3339("2026-05-31T00:00:00Z").unwrap().with_timezone(&Utc);
        let end = DateTime::parse_from_rfc3339("2026-05-31T23:59:59Z").unwrap().with_timezone(&Utc);

        let result = collector.collect("test", "repo", start, end, None, None).await;
        assert!(result.is_err());
        match result.unwrap_err() {
            watcher::models::WatcherError::Auth(_) => {}
            other => panic!("Expected Auth error, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn test_github_auth_error_403() {
        let server = MockServer::start().await;
        let dir = TempDir::new().unwrap();
        let _proj = setup_project(&dir);

        Mock::given(method("GET"))
            .and(path("/repos/test/repo/issues"))
            .respond_with(ResponseTemplate::new(403))
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/repos/test/repo/pulls"))
            .respond_with(ResponseTemplate::new(200).set_body_json(Vec::<serde_json::Value>::new()))
            .mount(&server)
            .await;

        let client = watcher::github::GitHubClient::with_base_url("bad-token".to_string(), server.uri()).unwrap();
        let collector = watcher::collector::Collector::new(client);

        use chrono::{DateTime, Utc};
        let start = DateTime::parse_from_rfc3339("2026-05-31T00:00:00Z").unwrap().with_timezone(&Utc);
        let end = DateTime::parse_from_rfc3339("2026-05-31T23:59:59Z").unwrap().with_timezone(&Utc);

        let result = collector.collect("test", "repo", start, end, None, None).await;
        assert!(result.is_err());
        match result.unwrap_err() {
            watcher::models::WatcherError::Auth(_) => {}
            other => panic!("Expected Auth error, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn test_github_empty_window() {
        let server = MockServer::start().await;
        let dir = TempDir::new().unwrap();
        let _proj = setup_project(&dir);

        Mock::given(method("GET"))
            .and(path("/repos/test/repo/issues"))
            .respond_with(ResponseTemplate::new(200).set_body_json(Vec::<serde_json::Value>::new()))
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/repos/test/repo/pulls"))
            .respond_with(ResponseTemplate::new(200).set_body_json(Vec::<serde_json::Value>::new()))
            .mount(&server)
            .await;

        let client = watcher::github::GitHubClient::with_base_url("test-token".to_string(), server.uri()).unwrap();
        let collector = watcher::collector::Collector::new(client);

        use chrono::{DateTime, Utc};
        let start = DateTime::parse_from_rfc3339("2026-05-31T00:00:00Z").unwrap().with_timezone(&Utc);
        let end = DateTime::parse_from_rfc3339("2026-05-31T23:59:59Z").unwrap().with_timezone(&Utc);

        let result = collector.collect("test", "repo", start, end, None, None).await.unwrap();
        assert_eq!(result.events.len(), 0);
        assert_eq!(result.raw_issues.len(), 0);
        assert_eq!(result.raw_prs.len(), 0);
    }
}
