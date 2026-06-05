use serde::Serialize;
use std::fs;
use std::path::Path;

use crate::config::atomic_write;
use crate::models::WatcherError;

#[derive(Debug, Clone, Serialize)]
pub struct SourceRunMetrics {
    pub source_id: String,
    pub name: String,
    pub success: bool,
    pub issue_count: usize,
    pub pull_request_count: usize,
    pub event_count: usize,
    pub fetch_duration_ms: u128,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RunMetricsManifest {
    pub run_id: String,
    pub started_at: String,
    pub ended_at: String,
    pub project: String,
    pub mode: String,
    pub source_count: usize,
    pub total_items: usize,
    pub sources: Vec<SourceRunMetrics>,
    pub github_fetch_duration_ms: u128,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub report_duration_ms: Option<u128>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notification_duration_ms: Option<u128>,
    pub notification_chunks: usize,
    pub total_duration_ms: u128,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub peak_rss_kb: Option<u64>,
    pub success: bool,
    pub exit_code: i32,
}

/// Writes the per-run manifest used for server smoke tests and capacity checks.
pub fn write_run_metrics(
    project_path: &Path,
    manifest: &RunMetricsManifest,
) -> Result<(), WatcherError> {
    let runs_dir = project_path.join("runs");
    fs::create_dir_all(&runs_dir)
        .map_err(|e| WatcherError::Config(format!("Failed to create runs directory: {}", e)))?;
    let path = runs_dir.join(format!("{}.json", manifest.run_id));
    let content = serde_json::to_string_pretty(manifest)
        .map_err(|e| WatcherError::Config(format!("Failed to serialize run metrics: {}", e)))?;
    atomic_write(&path, &content)
}

#[cfg(unix)]
pub fn peak_rss_kb() -> Option<u64> {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
    let result = unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) };
    if result != 0 {
        return None;
    }

    let rss = unsafe { usage.assume_init().ru_maxrss };
    if rss < 0 {
        return None;
    }

    #[cfg(target_os = "macos")]
    {
        Some((rss as u64).div_ceil(1024))
    }
    #[cfg(not(target_os = "macos"))]
    {
        Some(rss as u64)
    }
}

#[cfg(not(unix))]
pub fn peak_rss_kb() -> Option<u64> {
    None
}
