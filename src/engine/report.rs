use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use regex::Regex;

use crate::config::atomic_write;
use crate::engine::runner::TextGenerationRunner;
use crate::models::{NormalizedEvent, WatcherError};

const ITEM_SUMMARY_TEMPLATE_FILE: &str = "item_summary_prompt.md";
const SYSTEM_TEMPLATE_FILE: &str = "system_prompt.md";
const TRANSLATION_ZH_TEMPLATE_FILE: &str = "translation_prompt.zh.md";
const DAILY_REPORT_REDUCE_TEMPLATE_FILE: &str = "daily_report_reduce_prompt.md";

const DEFAULT_ITEM_SUMMARY_PROMPT: &str = include_str!("../../templates/item_summary_prompt.md");
const DEFAULT_SYSTEM_PROMPT: &str = include_str!("../../templates/system_prompt.md");
const DEFAULT_TRANSLATION_PROMPT_ZH: &str =
    include_str!("../../templates/translation_prompt.zh.md");
const DEFAULT_DAILY_REPORT_REDUCE_PROMPT: &str =
    include_str!("../../templates/daily_report_reduce_prompt.md");
const ITEM_SUMMARY_CHUNK_SIZE: usize = 20;
const DAILY_REPORT_DIRECT_CHAR_LIMIT: usize = 18_000;
const DAILY_REPORT_REDUCE_CHUNK_CHAR_LIMIT: usize = 4_500;
const DAILY_REPORT_MAX_REDUCE_ROUNDS: usize = 3;

#[derive(Debug, Clone)]
pub struct ReportTemplates {
    pub item_summary_prompt: String,
    pub system_prompt: String,
    pub translation_prompt_zh: String,
    pub daily_report_reduce_prompt: String,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ReportOptions {
    pub include_zh: bool,
}

#[derive(Debug, Clone)]
pub struct ReportOutput {
    pub path: PathBuf,
    pub english_report: String,
    pub chinese_report: Option<String>,
    pub notification_body: String,
}

pub fn build_system_prompt(topics: &[String]) -> String {
    render_system_prompt(DEFAULT_SYSTEM_PROMPT, topics)
}

fn format_topic_descriptions(topics: &[String]) -> String {
    let topic_descriptions: Vec<String> = topics
        .iter()
        .map(|t| match t.as_str() {
            "project_updates" => "## project_updates\nWhat important changes happened in the project?",
            "architecture_changes" => "## architecture_changes\nAre there architecture, module boundary, or core code path changes?",
            "community_signals" => "## community_signals\nWhich PRs/Issues reflect community attention and direction?",
            other => other,
        })
        .map(|d| d.to_string())
        .collect();

    topic_descriptions.join("\n\n")
}

fn render_system_prompt(template: &str, topics: &[String]) -> String {
    template.replace("{{topics}}", &format_topic_descriptions(topics))
}

pub fn load_report_templates(project_path: &Path) -> Result<ReportTemplates, WatcherError> {
    Ok(ReportTemplates {
        item_summary_prompt: load_template(
            project_path,
            ITEM_SUMMARY_TEMPLATE_FILE,
            DEFAULT_ITEM_SUMMARY_PROMPT,
        )?,
        system_prompt: load_template(project_path, SYSTEM_TEMPLATE_FILE, DEFAULT_SYSTEM_PROMPT)?,
        translation_prompt_zh: load_template(
            project_path,
            TRANSLATION_ZH_TEMPLATE_FILE,
            DEFAULT_TRANSLATION_PROMPT_ZH,
        )?,
        daily_report_reduce_prompt: load_template(
            project_path,
            DAILY_REPORT_REDUCE_TEMPLATE_FILE,
            DEFAULT_DAILY_REPORT_REDUCE_PROMPT,
        )?,
    })
}

pub fn copy_default_templates(project_path: &Path) -> Result<(), WatcherError> {
    let templates_dir = project_path.join("templates");
    fs::create_dir_all(&templates_dir).map_err(|e| {
        WatcherError::Config(format!(
            "Failed to create templates directory {}: {}",
            templates_dir.display(),
            e
        ))
    })?;

    write_template_if_missing(
        &templates_dir.join(ITEM_SUMMARY_TEMPLATE_FILE),
        DEFAULT_ITEM_SUMMARY_PROMPT,
    )?;
    write_template_if_missing(
        &templates_dir.join(SYSTEM_TEMPLATE_FILE),
        DEFAULT_SYSTEM_PROMPT,
    )?;
    write_template_if_missing(
        &templates_dir.join(TRANSLATION_ZH_TEMPLATE_FILE),
        DEFAULT_TRANSLATION_PROMPT_ZH,
    )?;
    write_template_if_missing(
        &templates_dir.join(DAILY_REPORT_REDUCE_TEMPLATE_FILE),
        DEFAULT_DAILY_REPORT_REDUCE_PROMPT,
    )?;

    Ok(())
}

fn load_template(
    project_path: &Path,
    file_name: &str,
    default_content: &str,
) -> Result<String, WatcherError> {
    let path = project_path.join("templates").join(file_name);
    if path.exists() {
        fs::read_to_string(&path).map_err(|e| {
            WatcherError::Config(format!("Failed to read template {}: {}", path.display(), e))
        })
    } else {
        Ok(default_content.to_string())
    }
}

fn write_template_if_missing(path: &Path, content: &str) -> Result<(), WatcherError> {
    if path.exists() {
        return Ok(());
    }
    atomic_write(path, content)
}

pub fn build_item_summary_input(events: &[NormalizedEvent]) -> String {
    let mut content = String::new();
    content.push_str("# Watcher Event Metadata\n\n");
    content.push_str("Input contains GitHub metadata and human-readable URLs only.\n\n");

    if events.is_empty() {
        content.push_str("No activity detected.\n");
        return content;
    }

    for event in events {
        content.push_str(&format!(
            "## {} #{}\n\n- Title: {}\n- State: {}\n- Labels: [{}]\n- Updated: {}\n- URL: {}\n",
            event.event_type,
            event.number,
            event.title,
            event.state,
            event.labels.join(", "),
            event.updated_at,
            event.html_url,
        ));
        if event.signal.participant_count > 0 {
            content.push_str(&format!(
                "- Participants: {} [{}]\n",
                event.signal.participant_count,
                event.signal.participants.join(", ")
            ));
        }
        if event.signal.changed_files_count > 0 {
            content.push_str(&format!(
                "- PR file scope: {} file(s), +{}, -{}\n",
                event.signal.changed_files_count, event.signal.additions, event.signal.deletions
            ));
            content.push_str(&format!(
                "- Changed file paths: [{}]\n",
                event.signal.changed_files.join(", ")
            ));
        }
        if event.signal.review_count > 0 {
            content.push_str(&format!(
                "- PR review count: {}\n",
                event.signal.review_count
            ));
        }
        content.push('\n');
    }

    content
}

pub fn build_user_content(events: &[NormalizedEvent]) -> String {
    let mut content = String::new();

    content.push_str("## project_updates\n\n");
    let updates: Vec<&NormalizedEvent> = events.iter().collect();
    if updates.is_empty() {
        content.push_str("No activity detected.\n");
    } else {
        for event in &updates {
            content.push_str(&format!(
                "- **{} #{}**: {} (state: {}, labels: [{}], updated: {})\n",
                event.event_type,
                event.number,
                event.title,
                event.state,
                event.labels.join(", "),
                event.updated_at,
            ));
        }
    }

    content.push_str("\n## architecture_changes\n\n");
    let arch_items: Vec<&NormalizedEvent> = events
        .iter()
        .filter(|e| {
            e.labels
                .iter()
                .any(|l| l.contains("arch") || l.contains("refactor") || l.contains("breaking"))
        })
        .collect();
    if arch_items.is_empty() {
        content.push_str("No architecture-related changes detected.\n");
    } else {
        for event in &arch_items {
            content.push_str(&format!(
                "- **{} #{}**: {} (state: {})\n",
                event.event_type, event.number, event.title, event.state
            ));
        }
    }

    content.push_str("\n## community_signals\n\n");
    let signal_items: Vec<&NormalizedEvent> = events
        .iter()
        .filter(|e| {
            e.labels.iter().any(|l| {
                l.contains("discussion") || l.contains("question") || l.contains("feature")
            })
        })
        .collect();
    if signal_items.is_empty() {
        content.push_str("No community signal items detected.\n");
    } else {
        for event in &signal_items {
            content.push_str(&format!(
                "- **{} #{}**: {} (state: {}, labels: [{}])\n",
                event.event_type,
                event.number,
                event.title,
                event.state,
                event.labels.join(", ")
            ));
        }
    }

    content
}

pub fn build_user_content_simple(events: &[NormalizedEvent]) -> String {
    let mut content = String::new();
    for event in events {
        content.push_str(&format!(
            "- **{} #{}**: {} (state: {}, labels: [{}], updated: {})\n",
            event.event_type,
            event.number,
            event.title,
            event.state,
            event.labels.join(", "),
            event.updated_at,
        ));
    }
    content
}

pub async fn generate_report(
    project_path: &Path,
    date_str: &str,
    runner: &dyn TextGenerationRunner,
    topics: &[String],
    events: &[NormalizedEvent],
    options: ReportOptions,
) -> Result<ReportOutput, WatcherError> {
    let templates = load_report_templates(project_path)?;
    let total_stages = if options.include_zh { 3 } else { 2 };
    log::info!("  - LLM stage 1/{}: generating item notes...", total_stages);
    let item_notes = generate_item_notes(runner, &templates, events).await?;
    log::info!(
        "  - LLM stage 2/{}: generating daily report...",
        total_stages
    );
    let summary = generate_daily_report(runner, &templates, topics, &item_notes)
        .await
        .map_err(|e| with_report_stage("stage 2 daily report", e))?;

    if options.include_zh {
        log::info!(
            "  - LLM stage 3/{}: translating report to Chinese...",
            total_stages
        );
    }
    let (report, chinese_report, notification_body) =
        build_report_content(runner, &templates, date_str, &summary, options)
            .await
            .map_err(|e| with_report_stage("stage 3 Chinese translation", e))?;

    let path = write_report(project_path, date_str, &report, false)?;
    Ok(ReportOutput {
        path,
        english_report: summary,
        chinese_report,
        notification_body,
    })
}

pub async fn write_backfill_report(
    project_path: &Path,
    date_str: &str,
    run_id: &str,
    events: &[NormalizedEvent],
    runner: &dyn TextGenerationRunner,
    topics: &[String],
    options: ReportOptions,
) -> Result<ReportOutput, WatcherError> {
    let templates = load_report_templates(project_path)?;
    let total_stages = if options.include_zh { 3 } else { 2 };
    log::info!("  - LLM stage 1/{}: generating item notes...", total_stages);
    let item_notes = generate_item_notes(runner, &templates, events).await?;
    log::info!(
        "  - LLM stage 2/{}: generating daily report...",
        total_stages
    );
    let summary = generate_daily_report(runner, &templates, topics, &item_notes)
        .await
        .map_err(|e| with_report_stage("stage 2 daily report", e))?;
    let summary = sanitize_report_output(&summary);

    let mut chinese_report = None;
    let mut notification_body = summary.clone();
    let mut section = format!("\n## Backfill (run {})\n\n{}\n", run_id, summary);
    if options.include_zh {
        log::info!(
            "  - LLM stage 3/{}: translating report to Chinese...",
            total_stages
        );
        let translated = translate_report_zh(runner, &templates, &summary)
            .await
            .map_err(|e| with_report_stage("stage 3 Chinese translation", e))?;
        let translated = sanitize_report_output(&translated);
        notification_body = translated.clone();
        chinese_report = Some(translated.clone());
        section.push_str(&format!(
            "\n## Backfill 中文版 (run {})\n\n{}\n",
            run_id, translated
        ));
    }
    let path = write_report(project_path, date_str, &section, true)?;
    Ok(ReportOutput {
        path,
        english_report: summary,
        chinese_report,
        notification_body,
    })
}

pub async fn generate_item_notes(
    runner: &dyn TextGenerationRunner,
    templates: &ReportTemplates,
    events: &[NormalizedEvent],
) -> Result<String, WatcherError> {
    if events.len() <= ITEM_SUMMARY_CHUNK_SIZE {
        let item_input = build_item_summary_input(events);
        return runner
            .generate_summary(&templates.item_summary_prompt, &item_input)
            .await
            .map_err(|e| with_report_stage("stage 1 item notes", e));
    }

    let total_chunks = events.len().div_ceil(ITEM_SUMMARY_CHUNK_SIZE);
    let mut notes = String::new();
    for (idx, chunk) in events.chunks(ITEM_SUMMARY_CHUNK_SIZE).enumerate() {
        log::info!(
            "    - item notes chunk {}/{} ({} event(s))",
            idx + 1,
            total_chunks,
            chunk.len()
        );
        let item_input = build_item_summary_input(chunk);
        let chunk_notes = runner
            .generate_summary(&templates.item_summary_prompt, &item_input)
            .await
            .map_err(|e| {
                with_report_stage(
                    &format!("stage 1 item notes chunk {}/{}", idx + 1, total_chunks),
                    e,
                )
            })?;
        notes.push_str(&format!(
            "\n\n<!-- item notes chunk {}/{} -->\n\n{}",
            idx + 1,
            total_chunks,
            chunk_notes
        ));
    }

    Ok(notes)
}

pub async fn generate_daily_report(
    runner: &dyn TextGenerationRunner,
    templates: &ReportTemplates,
    topics: &[String],
    item_notes: &str,
) -> Result<String, WatcherError> {
    let system_prompt = render_system_prompt(&templates.system_prompt, topics);
    let daily_input = prepare_daily_report_input(runner, templates, topics, item_notes).await?;
    let user_content = format!("## Item Notes\n\n{}", daily_input);
    runner.generate_summary(&system_prompt, &user_content).await
}

async fn prepare_daily_report_input(
    runner: &dyn TextGenerationRunner,
    templates: &ReportTemplates,
    topics: &[String],
    item_notes: &str,
) -> Result<String, WatcherError> {
    if item_notes.len() <= DAILY_REPORT_DIRECT_CHAR_LIMIT {
        return Ok(item_notes.to_string());
    }

    let reduce_prompt =
        build_daily_report_reduce_prompt(&templates.daily_report_reduce_prompt, topics);
    let mut current = item_notes.to_string();

    for round in 1..=DAILY_REPORT_MAX_REDUCE_ROUNDS {
        if current.len() <= DAILY_REPORT_DIRECT_CHAR_LIMIT {
            return Ok(format!("## Reduced Item Notes\n\n{}", current));
        }

        let chunks = split_text_by_line_budget(&current, DAILY_REPORT_REDUCE_CHUNK_CHAR_LIMIT);
        if chunks.len() <= 1 {
            return Ok(format!("## Reduced Item Notes\n\n{}", current));
        }

        log::info!(
            "    - daily report input is large ({} chars); reducing round {} in {} chunk(s)",
            current.len(),
            round,
            chunks.len()
        );

        let mut reduced = String::new();
        for (idx, chunk) in chunks.iter().enumerate() {
            log::info!(
                "    - daily report reducer chunk {}/{} ({} chars)",
                idx + 1,
                chunks.len(),
                chunk.len()
            );
            let user_content = format!(
                "## Item Notes Segment {}/{}\n\n{}",
                idx + 1,
                chunks.len(),
                chunk
            );
            let digest = runner
                .generate_summary(&reduce_prompt, &user_content)
                .await
                .map_err(|e| {
                    with_report_stage(
                        &format!(
                            "stage 2 daily report reducer chunk {}/{}",
                            idx + 1,
                            chunks.len()
                        ),
                        e,
                    )
                })?;

            reduced.push_str(&format!(
                "\n\n<!-- daily report digest {}/{} round {} -->\n\n{}",
                idx + 1,
                chunks.len(),
                round,
                digest
            ));
        }
        current = reduced;
    }

    log::warn!(
        "    - daily report input remains large after {} reduce round(s): {} chars",
        DAILY_REPORT_MAX_REDUCE_ROUNDS,
        current.len()
    );
    Ok(format!("## Reduced Item Notes\n\n{}", current))
}

fn build_daily_report_reduce_prompt(template: &str, topics: &[String]) -> String {
    render_system_prompt(template, topics)
}

fn split_text_by_line_budget(text: &str, max_chars: usize) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut current = String::new();

    for line in text.lines() {
        let line_len = line.len() + 1;
        if !current.is_empty() && current.len() + line_len > max_chars {
            chunks.push(current.trim().to_string());
            current.clear();
        }

        if line_len > max_chars {
            for part in split_long_line(line, max_chars) {
                if !current.is_empty() {
                    chunks.push(current.trim().to_string());
                    current.clear();
                }
                chunks.push(part);
            }
            continue;
        }

        current.push_str(line);
        current.push('\n');
    }

    if !current.trim().is_empty() {
        chunks.push(current.trim().to_string());
    }

    chunks
}

fn split_long_line(line: &str, max_chars: usize) -> Vec<String> {
    let mut parts = Vec::new();
    let mut start = 0;
    while start < line.len() {
        let mut end = (start + max_chars).min(line.len());
        while !line.is_char_boundary(end) {
            end -= 1;
        }
        parts.push(line[start..end].to_string());
        start = end;
    }
    parts
}

pub async fn translate_report_zh(
    runner: &dyn TextGenerationRunner,
    templates: &ReportTemplates,
    english_report: &str,
) -> Result<String, WatcherError> {
    runner
        .generate_summary(&templates.translation_prompt_zh, english_report)
        .await
}

async fn build_report_content(
    runner: &dyn TextGenerationRunner,
    templates: &ReportTemplates,
    date_str: &str,
    english_report: &str,
    options: ReportOptions,
) -> Result<(String, Option<String>, String), WatcherError> {
    let english_report = sanitize_report_output(english_report);
    let mut report = format!("# Report {}\n\n{}", date_str, english_report);
    let mut chinese_report = None;
    let mut notification_body = english_report.clone();
    if options.include_zh {
        let translated = translate_report_zh(runner, templates, &english_report).await?;
        let translated = sanitize_report_output(&translated);
        notification_body = translated.clone();
        chinese_report = Some(translated.clone());
        report.push_str(&format!("\n\n---\n\n# 中文版\n\n{}", translated));
    }
    report.push_str("\n\n---\n*Generated by Watcher*\n");
    Ok((report, chinese_report, notification_body))
}

fn sanitize_report_output(input: &str) -> String {
    let mut output = input.to_string();

    let replacements = [
        (r"(?m)^# 摘要\s*$", "# Summary"),
        (r"(?m)^# (详情|详细情况)\s*$", "# Detail"),
        (r"(?m)^# (问题|议题)\s*$", "# Issue"),
        (r"(?m)^# (PR 列表|拉取请求)\s*$", "# PR"),
        (r"\[问题 #([0-9]+)\]\(", "[Issue #$1]("),
        (r"\[议题 #([0-9]+)\]\(", "[Issue #$1]("),
        (r"\[拉取请求 #([0-9]+)\]\(", "[PR #$1]("),
    ];
    for (pattern, replacement) in replacements {
        let re = Regex::new(pattern).expect("valid report sanitization regex");
        output = re.replace_all(&output, replacement).to_string();
    }

    let metadata_patterns = [
        r"(?i),?\s*with broad review\s*\(\d+\s+reviews?,\s*\d+\s+participants?\)",
        r"(?i),?\s*\(\d+\s+reviews?,\s*\d+\s+participants?\)",
        r"(?i),?\s*drawing interest from\s+\d+\s+participants?",
        r"(?i);\s*\d+\s+participants?\s+are involved",
        r"(?i),?\s*currently a single-author PR",
        r"(?i),?\s*touching\s+\d+\s+files?",
        r"(?i),?\s*changing\s+\d+\s+files?",
        r"(?i),?\s*across\s+\d+\s+changed files?",
        r"(?i),?\s*modifies\s+\d+\s+files?",
        r"(?i),?\s*classified as a large feature",
        r"(?i),?\s*with a large code addition",
        r"(?i),?\s*with a very large code addition",
        r"(?i),?\s*involving a large code addition",
        r"(?i),?\s*with high review volume",
        r"(?i),?\s*with high review activity",
        r"(?i),?\s*and high review volume",
        r"(?i),?\s*described as involving extensive changes and high review volume",
        r"(?i),?\s*involving extensive changes",
        r"(?i),?\s*extensive changes",
        r"(?i),?\s*with broad changes",
        r"(?i),?\s*with broad project impact",
        r"(?i);\s*described as an epic with broad project impact",
        r"(?i);\s*touches[^.]*",
        r"(?i)\bThis is a large code addition,?\s*",
        r"(?i)\s+and likely touches[^.]*\.?",
        r"(?i)\s+This [^.]*\b(?:could|may|might|likely)\b[^.]*\.",
        r"(?i)\s+The change would [^.]*\.",
        r"(?i),?\s*large scope",
        r"(?i),?\s*high confidence",
        r"(?i),?\s*low confidence",
        r"(?i),?\s*track later",
        r"，?评审范围广（\d+\s*条评审，\d+\s*位参与者）",
        r"，?吸引了\s*\d+\s*位参与者关注",
        r"；有\s*\d+\s*位参与者",
        r"，?目前为单人\s*PR",
        r"，?涉及\s*\d+\s*个文件变更",
        r"，?涉及\s*\d+\s*个文件",
        r"，?归类为大型功能",
        r"这是一个较大的代码新增，?",
        r"，?代码新增量非常大",
        r"，?改动范围广泛",
        r"，?审查工作量很高",
        r"，?评审活跃度高",
        r"，?包含大量代码增加",
        r"；涉及核心[^。]*",
        r"；描述为一个具有广泛项目影响的史诗级任务",
        r"，?据描述涉及大量改动，审查工作量很高",
        r"这一[^。]*(可能|也许)[^。]*。",
        r"可能涉及[^。]*。?",
        r"，?范围大且置信度高",
        r"，?范围大",
        r"，?置信度高",
        r"，?置信度低",
        r"，?稍后追踪",
    ];
    for pattern in metadata_patterns {
        let re = Regex::new(pattern).expect("valid report sanitization regex");
        output = re.replace_all(&output, "").to_string();
    }

    output
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
}

fn with_report_stage(stage: &str, err: WatcherError) -> WatcherError {
    let prefix = format!("LLM report {} failed", stage);
    match err {
        WatcherError::Usage(msg) => WatcherError::Usage(format!("{}: {}", prefix, msg)),
        WatcherError::Config(msg) => WatcherError::Config(format!("{}: {}", prefix, msg)),
        WatcherError::Auth(msg) => WatcherError::Auth(format!("{}: {}", prefix, msg)),
        WatcherError::Network(msg) => WatcherError::Network(format!("{}: {}", prefix, msg)),
        WatcherError::PartialSuccess(msg) => {
            WatcherError::PartialSuccess(format!("{}: {}", prefix, msg))
        }
    }
}

fn write_report(
    project_path: &Path,
    date_str: &str,
    content: &str,
    append: bool,
) -> Result<PathBuf, WatcherError> {
    let reports_dir = project_path.join("reports");
    fs::create_dir_all(&reports_dir)
        .map_err(|e| WatcherError::Config(format!("Failed to create reports directory: {}", e)))?;

    let path = reports_dir.join(format!("{}.md", date_str));

    if append && path.exists() {
        let mut file = fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .map_err(|e| {
                WatcherError::Config(format!("Failed to open report for append: {}", e))
            })?;
        write!(file, "{}", content)
            .map_err(|e| WatcherError::Config(format!("Failed to write report: {}", e)))?;
    } else {
        atomic_write(&path, content)?;
    }

    Ok(path)
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::fs;
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::Mutex;

    use tempfile::TempDir;

    use super::*;

    fn event() -> NormalizedEvent {
        NormalizedEvent {
            node_id: "PR_kwDOExample".to_string(),
            event_type: "pull_request".to_string(),
            number: 42,
            title: "Improve runtime scheduler".to_string(),
            state: "open".to_string(),
            labels: vec!["runtime".to_string(), "performance".to_string()],
            updated_at: "2026-05-31T10:00:00Z".to_string(),
            html_url: "https://github.com/example/repo/pull/42".to_string(),
            signal: crate::models::EventSignalMetadata {
                participant_count: 3,
                participants: vec!["alice".to_string(), "bob".to_string(), "carol".to_string()],
                changed_files_count: 2,
                changed_files: vec![
                    "src/runtime/scheduler.rs".to_string(),
                    "src/api/mod.rs".to_string(),
                ],
                additions: 120,
                deletions: 12,
                review_count: 1,
            },
        }
    }

    struct FakeRunner {
        outputs: Mutex<VecDeque<String>>,
        calls: Mutex<Vec<(String, String)>>,
    }

    impl FakeRunner {
        fn new(outputs: Vec<&str>) -> Self {
            Self {
                outputs: Mutex::new(outputs.into_iter().map(String::from).collect()),
                calls: Mutex::new(Vec::new()),
            }
        }

        fn calls(&self) -> Vec<(String, String)> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl TextGenerationRunner for FakeRunner {
        fn generate_summary<'a>(
            &'a self,
            system_prompt: &'a str,
            user_content: &'a str,
        ) -> Pin<Box<dyn Future<Output = Result<String, WatcherError>> + Send + 'a>> {
            self.calls
                .lock()
                .unwrap()
                .push((system_prompt.to_string(), user_content.to_string()));
            let output = self.outputs.lock().unwrap().pop_front().unwrap();
            Box::pin(async move { Ok(output) })
        }
    }

    #[test]
    fn test_load_report_templates_prefers_project_override_and_falls_back_to_defaults() {
        let dir = TempDir::new().unwrap();
        let templates_dir = dir.path().join("templates");
        fs::create_dir_all(&templates_dir).unwrap();
        fs::write(
            templates_dir.join("system_prompt.md"),
            "custom system prompt",
        )
        .unwrap();

        let templates = load_report_templates(dir.path()).unwrap();

        assert_eq!(templates.system_prompt, "custom system prompt");
        assert!(templates.item_summary_prompt.contains("Item Notes"));
        assert!(templates.translation_prompt_zh.contains("Chinese"));
        assert!(templates
            .daily_report_reduce_prompt
            .contains("evidence digest"));
    }

    #[test]
    fn test_build_item_summary_input_uses_metadata_and_url_only() {
        let input = build_item_summary_input(&[event()]);

        assert!(input.contains("pull_request #42"));
        assert!(input.contains("Improve runtime scheduler"));
        assert!(input.contains("https://github.com/example/repo/pull/42"));
        assert!(input.contains("runtime, performance"));
        assert!(input.contains("Participants: 3"));
        assert!(input.contains("src/runtime/scheduler.rs"));
        assert!(!input.contains("body"));
        assert!(!input.contains("diff"));
        assert!(!input.contains("comment"));
    }

    #[test]
    fn test_default_prompts_require_markdown_issue_pr_links() {
        let dir = TempDir::new().unwrap();
        let templates = load_report_templates(dir.path()).unwrap();

        assert!(templates
            .system_prompt
            .contains("compact linked reference plus a short title"));
        assert!(templates
            .system_prompt
            .contains("Do not add scope, confidence, action labels"));
        assert!(templates
            .system_prompt
            .contains("use those metadata signals only for ranking"));
        assert!(templates
            .system_prompt
            .contains("Do not mention them in the report text"));
        assert!(templates
            .system_prompt
            .contains("Do not write meta-judgments"));
        assert!(templates
            .system_prompt
            .contains("Do not output bare `#123`"));
        assert!(templates
            .system_prompt
            .contains("Do not wrap Markdown links in bold"));
        assert!(templates.item_summary_prompt.contains(
            "[Original pull request title #123](https://github.com/owner/repo/pull/123)"
        ));
        assert!(templates
            .daily_report_reduce_prompt
            .contains("compact linked reference"));
        assert!(templates
            .daily_report_reduce_prompt
            .contains("Use participant counts"));
        assert!(templates
            .daily_report_reduce_prompt
            .contains("Do not output bare `#123`"));
        assert!(templates
            .translation_prompt_zh
            .contains("Markdown links exactly"));
        assert!(templates
            .translation_prompt_zh
            .contains("do not add bold or italic markers"));
        assert!(templates
            .translation_prompt_zh
            .contains("translate the short title/description after the dash"));
        assert!(templates
            .translation_prompt_zh
            .contains("do not translate these headings"));
        assert!(templates
            .translation_prompt_zh
            .contains("preserve terms such as TTS, RL, API, WebSocket"));
    }

    #[test]
    fn test_sanitize_report_output_removes_metadata_leaks() {
        let input = "\
# 摘要
[PR #659](https://github.com/o/r/pull/659) – API change
Implements TTS API with broad review (30 reviews, 8 participants), touching 29 files, classified as a large feature, described as involving extensive changes and high review volume.
This core dependency change could affect model runners.
[PR #674](https://github.com/o/r/pull/674) – Streaming
This is a large code addition, affecting TTS. The change expands the TTS feature set and likely touches routing. It adds API support with a very large code addition, involving a large code addition, with high review activity; touches core serving paths.
[Issue #661](https://github.com/o/r/issues/661) – Refactor
Refactor; described as an epic with broad project impact.
[Issue #663](https://github.com/o/r/issues/663) – RFC
Proposes RL, drawing interest from 9 participants.
# 问题
[问题 #672](https://github.com/o/r/issues/672) – RFC，范围大且置信度高，稍后追踪
这是一个较大的代码新增，影响 TTS。该 PR 改动范围广泛，审查工作量很高，评审活跃度高，代码新增量非常大，包含大量代码增加；涉及核心服务与 TTS 模型路径；描述为一个具有广泛项目影响的史诗级任务。可能涉及请求路由。
";

        let output = sanitize_report_output(input);

        assert!(output.contains("# Summary"));
        assert!(output.contains("# Issue"));
        assert!(output.contains("[Issue #672](https://github.com/o/r/issues/672)"));
        assert!(!output.contains("participants"));
        assert!(!output.contains("reviews"));
        assert!(!output.contains("touching 29 files"));
        assert!(!output.contains("large feature"));
        assert!(!output.contains("large code addition"));
        assert!(!output.contains("high review volume"));
        assert!(!output.contains("high review activity"));
        assert!(!output.contains("extensive changes"));
        assert!(!output.contains("broad project impact"));
        assert!(!output.contains("touches core"));
        assert!(!output.contains("likely touches"));
        assert!(!output.contains("could affect"));
        assert!(!output.contains("范围大"));
        assert!(!output.contains("置信度"));
        assert!(!output.contains("稍后"));
        assert!(!output.contains("较大的代码新增"));
        assert!(!output.contains("代码新增量非常大"));
        assert!(!output.contains("改动范围广泛"));
        assert!(!output.contains("审查工作量"));
        assert!(!output.contains("评审活跃"));
        assert!(!output.contains("大量代码增加"));
        assert!(!output.contains("涉及核心"));
        assert!(!output.contains("广泛项目影响"));
        assert!(!output.contains("可能涉及"));
    }

    #[tokio::test]
    async fn test_generate_report_runs_item_notes_then_daily_report() {
        let dir = TempDir::new().unwrap();
        let runner = FakeRunner::new(vec!["item notes", "english report"]);

        let output = generate_report(
            dir.path(),
            "2026-05-31",
            &runner,
            &["project_updates".to_string()],
            &[event()],
            ReportOptions { include_zh: false },
        )
        .await
        .unwrap();

        let calls = runner.calls();
        assert_eq!(calls.len(), 2);
        assert!(calls[0].0.contains("Item Notes"));
        assert!(calls[0].1.contains("pull_request #42"));
        assert!(calls[1].0.contains("Report"));
        assert!(calls[1].1.contains("item notes"));
        assert_eq!(output.notification_body, "english report");
        assert_eq!(output.english_report, "english report");
        assert!(output.chinese_report.is_none());

        let report = fs::read_to_string(dir.path().join("reports/2026-05-31.md")).unwrap();
        assert!(report.contains("english report"));
        assert!(!report.contains("# 中文版"));
    }

    #[tokio::test]
    async fn test_generate_report_with_zh_appends_translation_stage() {
        let dir = TempDir::new().unwrap();
        let runner = FakeRunner::new(vec!["item notes", "english report", "中文报告"]);

        let output = generate_report(
            dir.path(),
            "2026-05-31",
            &runner,
            &["project_updates".to_string()],
            &[event()],
            ReportOptions { include_zh: true },
        )
        .await
        .unwrap();

        let calls = runner.calls();
        assert_eq!(calls.len(), 3);
        assert!(calls[2].0.contains("Chinese"));
        assert!(calls[2].1.contains("english report"));
        assert_eq!(output.english_report, "english report");
        assert_eq!(output.chinese_report.as_deref(), Some("中文报告"));
        assert_eq!(output.notification_body, "中文报告");

        let report = fs::read_to_string(dir.path().join("reports/2026-05-31.md")).unwrap();
        assert!(report.contains("english report"));
        assert!(report.contains("# 中文版"));
        assert!(report.contains("中文报告"));
    }

    #[tokio::test]
    async fn test_generate_item_notes_chunks_large_event_sets() {
        let dir = TempDir::new().unwrap();
        let templates = load_report_templates(dir.path()).unwrap();
        let events = (0..45)
            .map(|idx| NormalizedEvent {
                number: idx,
                title: format!("Event {}", idx),
                html_url: format!("https://github.com/example/repo/issues/{}", idx),
                ..event()
            })
            .collect::<Vec<_>>();
        let runner = FakeRunner::new(vec!["chunk 1", "chunk 2", "chunk 3"]);

        let notes = generate_item_notes(&runner, &templates, &events)
            .await
            .unwrap();

        assert!(notes.contains("chunk 1"));
        assert!(notes.contains("chunk 2"));
        assert!(notes.contains("chunk 3"));
        assert_eq!(runner.calls().len(), 3);
    }

    #[tokio::test]
    async fn test_generate_daily_report_reduces_large_item_notes_before_final_report() {
        let dir = TempDir::new().unwrap();
        let templates = load_report_templates(dir.path()).unwrap();
        let item_notes = (0..140)
            .map(|idx| {
                format!(
                    "| [PR #{}](https://github.com/example/repo/pull/{}) | open | runtime scheduling signal with broad impact and low metadata confidence | medium | low | candidate for deeper source review |\n",
                    idx, idx
                )
            })
            .collect::<String>();
        assert!(item_notes.len() > DAILY_REPORT_DIRECT_CHAR_LIMIT);

        let runner = FakeRunner::new(vec!["generated"; 10]);
        let report = generate_daily_report(
            &runner,
            &templates,
            &["project_updates".to_string()],
            &item_notes,
        )
        .await
        .unwrap();

        let calls = runner.calls();
        assert_eq!(report, "generated");
        assert!(calls.len() > 2);
        assert!(calls[0].0.contains("evidence digest"));
        assert!(calls[0].0.contains("# Summary"));
        assert!(calls[0].0.contains("# Detail"));
        assert!(calls[0].0.contains("# Issue"));
        assert!(calls[0].0.contains("# PR"));
        assert!(calls
            .last()
            .unwrap()
            .0
            .contains("Generate an English Report"));
        assert!(calls.last().unwrap().1.contains("## Reduced Item Notes"));
    }

    #[tokio::test]
    async fn test_daily_report_reducer_uses_project_template_override() {
        let dir = TempDir::new().unwrap();
        let templates_dir = dir.path().join("templates");
        fs::create_dir_all(&templates_dir).unwrap();
        fs::write(
            templates_dir.join("daily_report_reduce_prompt.md"),
            "custom reducer template\n\nProject topics:\n{{topics}}",
        )
        .unwrap();
        let templates = load_report_templates(dir.path()).unwrap();
        let item_notes = (0..260)
            .map(|idx| {
                format!(
                    "| [PR #{}](https://github.com/example/repo/pull/{}) | open | custom reducer override check for project template selection and long input reduction |\n",
                    idx, idx
                )
            })
            .collect::<String>();
        assert!(item_notes.len() > DAILY_REPORT_DIRECT_CHAR_LIMIT);

        let runner = FakeRunner::new(vec!["generated"; 10]);
        generate_daily_report(
            &runner,
            &templates,
            &["project_updates".to_string()],
            &item_notes,
        )
        .await
        .unwrap();

        let calls = runner.calls();
        assert!(calls[0].0.contains("custom reducer template"));
        assert!(calls[0].0.contains("## project_updates"));
        assert!(!calls[0].0.contains("evidence digest"));
    }

    #[tokio::test]
    async fn test_generate_report_error_includes_stage_name() {
        struct FailingRunner;

        impl TextGenerationRunner for FailingRunner {
            fn generate_summary<'a>(
                &'a self,
                _system_prompt: &'a str,
                _user_content: &'a str,
            ) -> Pin<Box<dyn Future<Output = Result<String, WatcherError>> + Send + 'a>>
            {
                Box::pin(async move {
                    Err(WatcherError::Network(
                        "LLM returned an empty text response".to_string(),
                    ))
                })
            }
        }

        let dir = TempDir::new().unwrap();
        let err = generate_report(
            dir.path(),
            "2026-05-31",
            &FailingRunner,
            &["project_updates".to_string()],
            &[event()],
            ReportOptions { include_zh: false },
        )
        .await
        .unwrap_err();

        assert!(err
            .to_string()
            .contains("LLM report stage 1 item notes failed"));
    }

    #[test]
    fn test_default_system_prompt_uses_summary_detail_sections() {
        let prompt = build_system_prompt(&["project_updates".to_string()]);

        assert!(prompt.contains("# Summary"));
        assert!(prompt.contains("# Detail"));
        assert!(prompt.contains("# Issue"));
        assert!(prompt.contains("# PR"));
        assert!(!prompt.contains("## Important"));
        assert!(!prompt.contains("Executive Summary"));
        assert!(!prompt.contains("High-Signal Changes"));
        assert!(!prompt.contains("Watchlist"));
        assert!(!prompt.contains("Low-Signal / Routine Changes"));
    }
}
