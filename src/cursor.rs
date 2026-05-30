use anyhow::Result;
use std::path::Path;

use crate::config::{read_source_state, write_source_state};
use crate::models::SourceState;
use crate::timewindow;

pub enum CursorAction {
    Advance,
    Hold,
}

pub fn evaluate_cursor(
    collection_success: bool,
    llm_configured: bool,
    report_success: bool,
) -> CursorAction {
    match (collection_success, llm_configured, report_success) {
        (true, _, true) => CursorAction::Advance,   // Case A
        (true, false, false) => CursorAction::Advance, // Case B: no LLM, advance anyway
        (true, true, false) => CursorAction::Hold,   // Case C: LLM failed
        (false, _, _) => CursorAction::Hold,         // Case D: collection failed
    }
}

pub fn advance_cursor(source_dir: &Path, run_id: &str) -> Result<()> {
    let now = timewindow::format_iso8601(chrono::Utc::now());
    let state = SourceState {
        last_successful_run_at: now,
        last_run_id: run_id.to_string(),
    };
    write_source_state(source_dir, &state)
}

pub fn current_cursor(source_dir: &Path) -> Result<Option<SourceState>> {
    read_source_state(source_dir)
}

#[cfg(test)]
mod tests {
    use super::*;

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
