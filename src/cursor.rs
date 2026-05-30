use chrono::{DateTime, Utc};
use std::path::Path;

use crate::config::{read_source_state, write_source_state};
use crate::models::{SourceState, WatcherError};

pub fn advance_cursor(source_dir: &Path, run_id: &str, window_end: DateTime<Utc>) -> Result<(), WatcherError> {
    let state = SourceState {
        last_successful_run_at: window_end.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        last_run_id: run_id.to_string(),
        issues_etag: None,
        pulls_etag: None,
    };
    write_source_state(source_dir, &state)
}

pub fn current_cursor(source_dir: &Path) -> Result<Option<SourceState>, WatcherError> {
    read_source_state(source_dir)
}

pub fn evaluate_cursor(
    collection_success: bool,
    llm_configured: bool,
    report_success: bool,
) -> CursorAction {
    match (collection_success, llm_configured, report_success) {
        (true, _, true) => CursorAction::Advance,
        (true, false, false) => CursorAction::Advance,
        (true, true, false) => CursorAction::Hold,
        (false, _, _) => CursorAction::Hold,
    }
}

pub enum CursorAction {
    Advance,
    Hold,
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn test_advance_cursor_writes_window_end() {
        let dir = TempDir::new().unwrap();
        let source_dir = dir.path().join("test-source");
        std::fs::create_dir_all(&source_dir).unwrap();

        let window_end = DateTime::parse_from_rfc3339("2026-05-31T10:30:00Z")
            .unwrap()
            .with_timezone(&Utc);
        advance_cursor(&source_dir, "test-run-id", window_end).unwrap();

        let state = current_cursor(&source_dir).unwrap().unwrap();
        assert_eq!(state.last_successful_run_at, "2026-05-31T10:30:00Z");
        assert_eq!(state.last_run_id, "test-run-id");
    }

    #[test]
    fn test_case_a_all_success() {
        assert!(matches!(
            evaluate_cursor(true, true, true),
            CursorAction::Advance
        ));
    }

    #[test]
    fn test_case_b_no_llm() {
        assert!(matches!(
            evaluate_cursor(true, false, false),
            CursorAction::Advance
        ));
    }

    #[test]
    fn test_case_c_llm_fail() {
        assert!(matches!(
            evaluate_cursor(true, true, false),
            CursorAction::Hold
        ));
    }

    #[test]
    fn test_case_d_collection_fail() {
        assert!(matches!(
            evaluate_cursor(false, true, false),
            CursorAction::Hold
        ));
        assert!(matches!(
            evaluate_cursor(false, false, false),
            CursorAction::Hold
        ));
    }
}
