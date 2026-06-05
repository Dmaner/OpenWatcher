#[cfg(test)]
mod tests {
    use std::fs;
    use tempfile::TempDir;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn mock_issue_json(
        id: u64,
        node_id: &str,
        number: u64,
        title: &str,
        updated_at: &str,
        has_pr: bool,
    ) -> serde_json::Value {
        mock_issue_json_with_created_at(id, node_id, number, title, updated_at, updated_at, has_pr)
    }

    fn mock_issue_json_with_created_at(
        id: u64,
        node_id: &str,
        number: u64,
        title: &str,
        created_at: &str,
        updated_at: &str,
        has_pr: bool,
    ) -> serde_json::Value {
        let mut issue = serde_json::json!({
            "id": id,
            "node_id": node_id,
            "number": number,
            "title": title,
            "state": "open",
            "labels": [],
            "created_at": created_at,
            "updated_at": updated_at,
            "html_url": format!("https://github.com/test/repo/issues/{}", number),
        });
        if has_pr {
            issue["pull_request"] = serde_json::json!({});
        }
        issue
    }

    fn mock_issue_comment(login: &str) -> serde_json::Value {
        serde_json::json!({
            "id": 1,
            "node_id": format!("comment_{}", login),
            "body": "secret comment body that must not be stored",
            "user": { "login": login }
        })
    }

    fn mock_pr_json(
        id: u64,
        node_id: &str,
        number: u64,
        title: &str,
        updated_at: &str,
    ) -> serde_json::Value {
        mock_pr_json_with_dates(id, node_id, number, title, updated_at, updated_at, None)
    }

    fn mock_pr_json_with_dates(
        id: u64,
        node_id: &str,
        number: u64,
        title: &str,
        created_at: &str,
        updated_at: &str,
        merged_at: Option<&str>,
    ) -> serde_json::Value {
        serde_json::json!({
            "id": id,
            "node_id": node_id,
            "number": number,
            "title": title,
            "state": "open",
            "labels": [],
            "created_at": created_at,
            "updated_at": updated_at,
            "merged_at": merged_at,
            "html_url": format!("https://github.com/test/repo/pull/{}", number),
        })
    }

    fn mock_pr_review(login: &str) -> serde_json::Value {
        serde_json::json!({
            "id": 10,
            "node_id": format!("review_{}", login),
            "body": "secret review body that must not be stored",
            "state": "APPROVED",
            "user": { "login": login }
        })
    }

    fn mock_pr_file(filename: &str) -> serde_json::Value {
        serde_json::json!({
            "sha": "abc",
            "filename": filename,
            "status": "modified",
            "additions": 12,
            "deletions": 3,
            "changes": 15,
            "patch": "@@ secret diff patch that must not be stored"
        })
    }

    #[test]
    fn test_window_activity_filter_matches_issue_and_pr_activity() {
        use chrono::{DateTime, Utc};
        use watcher::engine::filter::{EventFilter, WindowActivityFilter};

        let start = DateTime::parse_from_rfc3339("2026-05-31T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let end = DateTime::parse_from_rfc3339("2026-06-01T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let filter = WindowActivityFilter::new(start, end);

        let issue: watcher::models::GitHubIssue =
            serde_json::from_value(mock_issue_json_with_created_at(
                1,
                "N_issue_today",
                1,
                "Opened today",
                "2026-05-31T10:00:00Z",
                "2026-05-31T11:00:00Z",
                false,
            ))
            .unwrap();
        let pr_shaped_issue: watcher::models::GitHubIssue =
            serde_json::from_value(mock_issue_json_with_created_at(
                2,
                "N_pr_as_issue",
                2,
                "Actually a PR",
                "2026-05-31T10:00:00Z",
                "2026-05-31T11:00:00Z",
                true,
            ))
            .unwrap();
        let merged_pr: watcher::models::GitHubPullRequest =
            serde_json::from_value(mock_pr_json_with_dates(
                3,
                "N_pr_merged_today",
                3,
                "Merged today",
                "2026-05-20T10:00:00Z",
                "2026-05-31T12:00:00Z",
                Some("2026-05-31T12:00:00Z"),
            ))
            .unwrap();

        assert!(filter.matches(&issue));
        assert!(!filter.matches(&pr_shaped_issue));
        assert!(filter.matches(&merged_pr));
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
            .respond_with(
                ResponseTemplate::new(200).set_body_json(vec![mock_issue_json(
                    1,
                    "N_issue_1",
                    1,
                    "Fix bug",
                    updated,
                    false,
                )]),
            )
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/repos/test/repo/pulls"))
            .respond_with(ResponseTemplate::new(200).set_body_json(vec![mock_pr_json(
                100,
                "N_pr_100",
                100,
                "Add feature",
                updated,
            )]))
            .mount(&server)
            .await;

        let client = watcher::data::github::GitHubClient::with_base_url(
            "test-token".to_string(),
            server.uri(),
        )
        .unwrap();
        let collector = watcher::engine::collector::Collector::new(client);

        use chrono::{DateTime, Utc};
        let start = DateTime::parse_from_rfc3339("2026-05-31T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let end = DateTime::parse_from_rfc3339("2026-05-31T23:59:59Z")
            .unwrap()
            .with_timezone(&Utc);

        let result = collector
            .collect("test", "repo", start, end, None, None)
            .await
            .unwrap();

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
            .respond_with(ResponseTemplate::new(200).set_body_json(vec![mock_pr_json(
                100,
                "N_pr_100",
                2,
                "Actually a PR",
                updated,
            )]))
            .mount(&server)
            .await;

        let client = watcher::data::github::GitHubClient::with_base_url(
            "test-token".to_string(),
            server.uri(),
        )
        .unwrap();
        let collector = watcher::engine::collector::Collector::new(client);

        use chrono::{DateTime, Utc};
        let start = DateTime::parse_from_rfc3339("2026-05-31T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let end = DateTime::parse_from_rfc3339("2026-05-31T23:59:59Z")
            .unwrap()
            .with_timezone(&Utc);

        let result = collector
            .collect("test", "repo", start, end, None, None)
            .await
            .unwrap();

        // PR-shaped item in /issues should be filtered from events
        let issue_events: Vec<_> = result
            .events
            .iter()
            .filter(|e| e.event_type == "issue")
            .collect();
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

        let client = watcher::data::github::GitHubClient::with_base_url(
            "bad-token".to_string(),
            server.uri(),
        )
        .unwrap();
        let collector = watcher::engine::collector::Collector::new(client);

        use chrono::{DateTime, Utc};
        let start = DateTime::parse_from_rfc3339("2026-05-31T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let end = DateTime::parse_from_rfc3339("2026-05-31T23:59:59Z")
            .unwrap()
            .with_timezone(&Utc);

        let result = collector
            .collect("test", "repo", start, end, None, None)
            .await;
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

        let client = watcher::data::github::GitHubClient::with_base_url(
            "bad-token".to_string(),
            server.uri(),
        )
        .unwrap();
        let collector = watcher::engine::collector::Collector::new(client);

        use chrono::{DateTime, Utc};
        let start = DateTime::parse_from_rfc3339("2026-05-31T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let end = DateTime::parse_from_rfc3339("2026-05-31T23:59:59Z")
            .unwrap()
            .with_timezone(&Utc);

        let result = collector
            .collect("test", "repo", start, end, None, None)
            .await;
        assert!(result.is_err());
        match result.unwrap_err() {
            watcher::models::WatcherError::Auth(_) => {}
            other => panic!("Expected Auth error, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn test_github_retries_429_with_retry_after() {
        let server = MockServer::start().await;
        let updated = "2026-05-31T10:00:00Z";

        Mock::given(method("GET"))
            .and(path("/repos/test/repo/issues"))
            .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "1"))
            .up_to_n_times(1)
            .expect(1)
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/repos/test/repo/issues"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(vec![mock_issue_json(
                    1,
                    "N_issue_after_retry",
                    1,
                    "Retry succeeds",
                    updated,
                    false,
                )]),
            )
            .expect(1)
            .mount(&server)
            .await;

        let client = watcher::data::github::GitHubClient::with_base_url(
            "test-token".to_string(),
            server.uri(),
        )
        .unwrap();

        let (issues, _) = client
            .fetch_issues("test", "repo", "2026-05-31T00:00:00Z", None)
            .await
            .unwrap();

        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].node_id, "N_issue_after_retry");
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

        let client = watcher::data::github::GitHubClient::with_base_url(
            "test-token".to_string(),
            server.uri(),
        )
        .unwrap();
        let collector = watcher::engine::collector::Collector::new(client);

        use chrono::{DateTime, Utc};
        let start = DateTime::parse_from_rfc3339("2026-05-31T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let end = DateTime::parse_from_rfc3339("2026-05-31T23:59:59Z")
            .unwrap()
            .with_timezone(&Utc);

        let result = collector
            .collect("test", "repo", start, end, None, None)
            .await
            .unwrap();
        assert_eq!(result.events.len(), 0);
        assert_eq!(result.raw_issues.len(), 0);
        assert_eq!(result.raw_prs.len(), 0);
    }

    #[tokio::test]
    async fn test_collection_keeps_only_opened_issues_and_opened_or_merged_prs_in_window() {
        let server = MockServer::start().await;
        let dir = TempDir::new().unwrap();
        let _proj = setup_project(&dir);

        Mock::given(method("GET"))
            .and(path("/repos/test/repo/issues"))
            .respond_with(ResponseTemplate::new(200).set_body_json(vec![
                mock_issue_json_with_created_at(
                    1,
                    "N_issue_today",
                    1,
                    "Opened today",
                    "2026-05-31T10:00:00Z",
                    "2026-05-31T10:00:00Z",
                    false,
                ),
                mock_issue_json_with_created_at(
                    2,
                    "N_issue_old_updated_today",
                    2,
                    "Old issue updated today",
                    "2026-05-30T10:00:00Z",
                    "2026-05-31T11:00:00Z",
                    false,
                ),
            ]))
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/repos/test/repo/pulls"))
            .respond_with(ResponseTemplate::new(200).set_body_json(vec![
                mock_pr_json_with_dates(
                    100,
                    "N_pr_opened_today",
                    100,
                    "Opened today",
                    "2026-05-31T09:00:00Z",
                    "2026-05-31T09:00:00Z",
                    None,
                ),
                mock_pr_json_with_dates(
                    101,
                    "N_pr_merged_today",
                    101,
                    "Merged today",
                    "2026-05-20T09:00:00Z",
                    "2026-05-31T12:00:00Z",
                    Some("2026-05-31T12:00:00Z"),
                ),
                mock_pr_json_with_dates(
                    102,
                    "N_pr_old_updated_today",
                    102,
                    "Old PR updated today",
                    "2026-05-20T09:00:00Z",
                    "2026-05-31T13:00:00Z",
                    None,
                ),
            ]))
            .mount(&server)
            .await;

        let client = watcher::data::github::GitHubClient::with_base_url(
            "test-token".to_string(),
            server.uri(),
        )
        .unwrap();
        let collector = watcher::engine::collector::Collector::new(client);

        use chrono::{DateTime, Utc};
        let start = DateTime::parse_from_rfc3339("2026-05-31T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let end = DateTime::parse_from_rfc3339("2026-06-01T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);

        let result = collector
            .collect("test", "repo", start, end, None, None)
            .await
            .unwrap();

        assert_eq!(result.raw_issues.len(), 1);
        assert_eq!(result.raw_issues[0].node_id, "N_issue_today");

        let pr_node_ids: Vec<&str> = result
            .raw_prs
            .iter()
            .map(|pr| pr.node_id.as_str())
            .collect();
        assert_eq!(pr_node_ids, vec!["N_pr_opened_today", "N_pr_merged_today"]);
    }

    #[tokio::test]
    async fn test_collection_enriches_metadata_without_bodies_or_patches() {
        let server = MockServer::start().await;
        let dir = TempDir::new().unwrap();
        let _proj = setup_project(&dir);

        let updated = "2026-05-31T10:00:00Z";

        Mock::given(method("GET"))
            .and(path("/repos/test/repo/issues"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(vec![mock_issue_json(
                    1,
                    "N_issue_1",
                    1,
                    "Important issue",
                    updated,
                    false,
                )]),
            )
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/repos/test/repo/pulls"))
            .respond_with(ResponseTemplate::new(200).set_body_json(vec![mock_pr_json(
                100,
                "N_pr_100",
                100,
                "Runtime PR",
                updated,
            )]))
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/repos/test/repo/issues/1/comments"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(vec![mock_issue_comment("issue-commenter")]),
            )
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/repos/test/repo/issues/100/comments"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(vec![mock_issue_comment("pr-commenter")]),
            )
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/repos/test/repo/pulls/100/reviews"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(vec![mock_pr_review("reviewer")]),
            )
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/repos/test/repo/pulls/100/files"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(vec![mock_pr_file("src/runtime/core.rs")]),
            )
            .mount(&server)
            .await;

        let client = watcher::data::github::GitHubClient::with_base_url(
            "test-token".to_string(),
            server.uri(),
        )
        .unwrap();
        let collector = watcher::engine::collector::Collector::new(client);

        use chrono::{DateTime, Utc};
        let start = DateTime::parse_from_rfc3339("2026-05-31T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let end = DateTime::parse_from_rfc3339("2026-05-31T23:59:59Z")
            .unwrap()
            .with_timezone(&Utc);

        let result = collector
            .collect("test", "repo", start, end, None, None)
            .await
            .unwrap();

        let issue = result
            .events
            .iter()
            .find(|event| event.event_type == "issue")
            .unwrap();
        assert_eq!(issue.signal.participant_count, 1);
        assert_eq!(issue.signal.participants, vec!["issue-commenter"]);

        let pr = result
            .events
            .iter()
            .find(|event| event.event_type == "pull_request")
            .unwrap();
        assert_eq!(pr.signal.participant_count, 2);
        assert_eq!(pr.signal.changed_files_count, 1);
        assert_eq!(pr.signal.changed_files, vec!["src/runtime/core.rs"]);
        assert_eq!(pr.signal.additions, 12);
        assert_eq!(pr.signal.deletions, 3);
        assert_eq!(pr.signal.review_count, 1);

        let serialized_events = serde_json::to_string(&result.events).unwrap();
        assert!(!serialized_events.contains("secret comment body"));
        assert!(!serialized_events.contains("secret review body"));
        assert!(!serialized_events.contains("secret diff patch"));
    }
}
