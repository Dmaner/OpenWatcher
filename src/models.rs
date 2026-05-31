use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GlobalConfig {
    pub github_token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub huggingface_token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub llm: Option<LlmConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmConfig {
    pub provider: String,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectConfig {
    pub name: String,
    pub schema_version: String,
    #[serde(default = "default_timezone")]
    pub timezone: String,
    #[serde(default)]
    pub topics: Vec<String>,
    #[serde(default)]
    pub sources: Vec<String>,
}

fn default_timezone() -> String {
    "UTC".to_string()
}

impl Default for ProjectConfig {
    fn default() -> Self {
        Self {
            name: String::new(),
            schema_version: "0.1".to_string(),
            timezone: "UTC".to_string(),
            topics: default_topics(),
            sources: Vec::new(),
        }
    }
}

fn default_topics() -> Vec<String> {
    vec![
        "project_updates".to_string(),
        "architecture_changes".to_string(),
        "community_signals".to_string(),
    ]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceConfig {
    pub name: String,
    #[serde(rename = "type")]
    pub source_type: String,
    pub url: String,
    pub owner: String,
    pub repo: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceState {
    pub last_successful_run_at: String,
    pub last_run_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issues_etag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pulls_etag: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunManifest {
    pub run_id: String,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub window_start: String,
    pub window_end: String,
    pub sources_processed: Vec<String>,
    pub total_items: usize,
    pub report_generated: bool,
    pub success: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NormalizedEvent {
    pub node_id: String,
    pub event_type: String,
    pub number: u64,
    pub title: String,
    pub state: String,
    pub labels: Vec<String>,
    pub updated_at: String,
    pub html_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitHubIssue {
    pub id: u64,
    pub node_id: String,
    pub number: u64,
    pub title: String,
    pub state: String,
    #[serde(default)]
    pub labels: Vec<GitHubLabel>,
    pub created_at: String,
    pub updated_at: String,
    pub html_url: String,
    #[serde(default)]
    pub pull_request: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitHubPullRequest {
    pub id: u64,
    pub node_id: String,
    pub number: u64,
    pub title: String,
    pub state: String,
    #[serde(default)]
    pub labels: Vec<GitHubLabel>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub merged_at: Option<String>,
    pub html_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitHubLabel {
    pub name: String,
}

impl NormalizedEvent {
    pub fn from_issue(issue: &GitHubIssue) -> Self {
        Self {
            node_id: issue.node_id.clone(),
            event_type: "issue".to_string(),
            number: issue.number,
            title: issue.title.clone(),
            state: issue.state.clone(),
            labels: issue.labels.iter().map(|l| l.name.clone()).collect(),
            updated_at: issue.updated_at.clone(),
            html_url: issue.html_url.clone(),
        }
    }

    pub fn from_pr(pr: &GitHubPullRequest) -> Self {
        Self {
            node_id: pr.node_id.clone(),
            event_type: "pull_request".to_string(),
            number: pr.number,
            title: pr.title.clone(),
            state: pr.state.clone(),
            labels: pr.labels.iter().map(|l| l.name.clone()).collect(),
            updated_at: pr.updated_at.clone(),
            html_url: pr.html_url.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitCode {
    Success = 0,
    UsageError = 1,
    ConfigError = 2,
    AuthError = 3,
    NetworkError = 4,
    PartialSuccess = 5,
}

impl From<ExitCode> for i32 {
    fn from(code: ExitCode) -> i32 {
        code as i32
    }
}

#[derive(Debug, thiserror::Error)]
pub enum WatcherError {
    #[error("Usage: {0}")]
    Usage(String),
    #[error("Config: {0}")]
    Config(String),
    #[error("Auth: {0}")]
    Auth(String),
    #[error("Network: {0}")]
    Network(String),
    #[error("Partial success: {0}")]
    PartialSuccess(String),
}

impl WatcherError {
    pub fn exit_code(&self) -> ExitCode {
        match self {
            WatcherError::Usage(_) => ExitCode::UsageError,
            WatcherError::Config(_) => ExitCode::ConfigError,
            WatcherError::Auth(_) => ExitCode::AuthError,
            WatcherError::Network(_) => ExitCode::NetworkError,
            WatcherError::PartialSuccess(_) => ExitCode::PartialSuccess,
        }
    }
}
