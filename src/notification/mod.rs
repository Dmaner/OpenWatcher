use std::process::Stdio;

use tokio::process::Command;

use crate::models::{FeishuNotifyConfig, GlobalConfig, WatcherError};

const FEISHU_MARKDOWN_CHUNK_LIMIT: usize = 3_500;

pub struct NotificationRequest {
    pub date: String,
    pub run_id: String,
    pub markdown: String,
}

#[derive(Debug)]
pub struct NotificationResult {
    pub chunks_sent: usize,
}

/// Dispatches report notifications while keeping provider-specific CLI details isolated.
pub async fn notify(
    provider: &str,
    global_config: &GlobalConfig,
    request: &NotificationRequest,
) -> Result<NotificationResult, WatcherError> {
    match provider {
        "feishu" => notify_feishu(global_config, request).await,
        other => Err(WatcherError::Usage(format!(
            "Unsupported notification provider '{}'. Supported: feishu.",
            other
        ))),
    }
}

async fn notify_feishu(
    global_config: &GlobalConfig,
    request: &NotificationRequest,
) -> Result<NotificationResult, WatcherError> {
    let config = global_config
        .notify
        .as_ref()
        .and_then(|notify| notify.feishu.as_ref())
        .ok_or_else(|| {
            WatcherError::Config(
                "Feishu notification is not configured. Run 'watcher config set feishu --chat-id oc_xxx --as bot' for a chat or 'watcher config set feishu --user-id ou_xxx --as bot' for a direct message."
                    .to_string(),
            )
        })?;

    let payloads = split_feishu_markdown_payloads(
        &request.date,
        &request.markdown,
        FEISHU_MARKDOWN_CHUNK_LIMIT,
    );
    let total = payloads.len();
    for (idx, markdown) in payloads.iter().enumerate() {
        let idempotency_key = feishu_idempotency_key(&request.run_id, idx + 1);
        send_feishu_markdown(config, markdown, &idempotency_key).await?;
    }

    Ok(NotificationResult { chunks_sent: total })
}

async fn send_feishu_markdown(
    config: &FeishuNotifyConfig,
    markdown: &str,
    idempotency_key: &str,
) -> Result<(), WatcherError> {
    let args = build_feishu_command_args(config, markdown, idempotency_key)?;
    let output = Command::new("lark-cli")
        .args(&args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .await
        .map_err(|e| {
            WatcherError::Config(format!(
                "Failed to execute lark-cli. Install and configure lark-cli before using --noti feishu: {}",
                e
            ))
        })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(WatcherError::Network(format!(
            "lark-cli im +messages-send failed with status {}: {}",
            output.status,
            preview(&stderr, 600)
        )));
    }

    Ok(())
}

pub(crate) fn build_feishu_command_args(
    config: &FeishuNotifyConfig,
    markdown: &str,
    idempotency_key: &str,
) -> Result<Vec<String>, WatcherError> {
    let mut args = vec![
        "im".to_string(),
        "+messages-send".to_string(),
        "--as".to_string(),
        config.as_identity.clone(),
    ];

    if let Some(chat_id) = config
        .chat_id
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        args.push("--chat-id".to_string());
        args.push(chat_id.to_string());
    } else if let Some(user_id) = config
        .user_id
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        args.push("--user-id".to_string());
        args.push(user_id.to_string());
    } else {
        return Err(WatcherError::Config(
            "Feishu notification target is missing. Configure --chat-id oc_xxx or --user-id ou_xxx."
                .to_string(),
        ));
    }

    args.extend([
        "--markdown".to_string(),
        markdown.to_string(),
        "--idempotency-key".to_string(),
        idempotency_key.to_string(),
    ]);
    Ok(args)
}

pub(crate) fn split_markdown_for_feishu(text: &str, limit: usize) -> Vec<String> {
    if text.trim().is_empty() {
        return vec!["No report content.".to_string()];
    }

    let blocks = split_into_readable_blocks(text);
    let mut chunks = Vec::new();
    let mut current = String::new();

    for block in blocks {
        if block.len() > limit {
            if !current.trim().is_empty() {
                chunks.push(current.trim().to_string());
                current.clear();
            }
            chunks.extend(split_long_block(&block, limit));
            continue;
        }

        let separator_len = if current.is_empty() { 0 } else { 2 };
        if !current.is_empty() && current.len() + separator_len + block.len() > limit {
            chunks.push(current.trim().to_string());
            current.clear();
        }

        if !current.is_empty() {
            current.push_str("\n\n");
        }
        current.push_str(block.trim());
    }

    if !current.trim().is_empty() {
        chunks.push(current.trim().to_string());
    }

    chunks
}

fn split_feishu_markdown_payloads(date: &str, text: &str, limit: usize) -> Vec<String> {
    let mut total_hint = 1usize;
    for _ in 0..8 {
        let header_len = format_feishu_chunk_markdown(date, total_hint, total_hint, "").len();
        let body_limit = limit.saturating_sub(header_len).max(1);
        let chunks = split_markdown_for_feishu(text, body_limit);
        let total = chunks.len().max(1);
        let payloads = chunks
            .iter()
            .enumerate()
            .map(|(idx, chunk)| {
                let chunk = normalize_bold_wrapped_links(chunk);
                format_feishu_chunk_markdown(date, idx + 1, total, &chunk)
            })
            .collect::<Vec<_>>();

        if payloads.iter().all(|payload| payload.len() <= limit) || total == total_hint {
            return payloads;
        }
        total_hint = total;
    }

    let header_len = format_feishu_chunk_markdown(date, total_hint, total_hint, "").len();
    let body_limit = limit.saturating_sub(header_len).max(1);
    split_markdown_for_feishu(text, body_limit)
        .iter()
        .enumerate()
        .map(|(idx, chunk)| {
            let chunk = normalize_bold_wrapped_links(chunk);
            format_feishu_chunk_markdown(date, idx + 1, total_hint, &chunk)
        })
        .collect()
}

fn format_feishu_chunk_markdown(
    date: &str,
    chunk_index: usize,
    total_chunks: usize,
    chunk: &str,
) -> String {
    let title = if total_chunks == 1 {
        format!("Report {}", date)
    } else {
        format!("Report {} (part {}/{})", date, chunk_index, total_chunks)
    };
    format!("## {}\n\n{}", title, chunk)
}

fn normalize_bold_wrapped_links(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut rest = input;

    while let Some(start) = rest.find("**[") {
        output.push_str(&rest[..start]);
        let candidate = &rest[start + 2..];
        if let Some(link_text_end) = candidate.find("](") {
            let after_link_text = &candidate[link_text_end + 2..];
            if let Some(url_end) = after_link_text.find(')') {
                let after_url = &after_link_text[url_end + 1..];
                if let Some(remaining) = after_url.strip_prefix("**") {
                    let link_end = link_text_end + 2 + url_end + 1;
                    output.push_str(&candidate[..link_end]);
                    rest = remaining;
                    continue;
                }
            }
        }

        output.push_str("**[");
        rest = &candidate[1..];
    }

    output.push_str(rest);
    output
}

fn split_into_readable_blocks(text: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut current = String::new();

    for line in text.lines() {
        let starts_heading = line.starts_with('#');
        let starts_list = line.starts_with("- ") || line.starts_with("* ");
        if (starts_heading || starts_list) && !current.trim().is_empty() {
            blocks.push(current.trim().to_string());
            current.clear();
        }

        if line.trim().is_empty() {
            if !current.trim().is_empty() {
                blocks.push(current.trim().to_string());
                current.clear();
            }
            continue;
        }

        if !current.is_empty() {
            current.push('\n');
        }
        current.push_str(line);
    }

    if !current.trim().is_empty() {
        blocks.push(current.trim().to_string());
    }

    blocks
}

fn split_long_block(block: &str, limit: usize) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut current = String::new();

    for line in block.lines() {
        let line_len = line.len() + 1;
        if !current.is_empty() && current.len() + line_len > limit {
            chunks.push(current.trim().to_string());
            current.clear();
        }

        if line_len > limit {
            for part in split_long_line(line, limit) {
                if !current.trim().is_empty() {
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

fn split_long_line(line: &str, limit: usize) -> Vec<String> {
    let mut parts = Vec::new();
    let mut start = 0;
    while start < line.len() {
        let mut end = (start + limit).min(line.len());
        while !line.is_char_boundary(end) {
            end -= 1;
        }
        parts.push(line[start..end].to_string());
        start = end;
    }
    parts
}

fn preview(input: &str, max_chars: usize) -> String {
    let mut output = String::new();
    for ch in input.chars().take(max_chars) {
        if ch.is_control() && ch != '\n' && ch != '\t' {
            output.push(' ');
        } else {
            output.push(ch);
        }
    }
    if input.chars().count() > max_chars {
        output.push_str("...");
    }
    output
}

fn feishu_idempotency_key(run_id: &str, chunk_index: usize) -> String {
    let compact_run_id = run_id
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .take(32)
        .collect::<String>();
    let suffix = if compact_run_id.is_empty() {
        "run".to_string()
    } else {
        compact_run_id
    };
    format!("w-{}-{}", suffix, chunk_index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::FeishuNotifyConfig;

    #[test]
    fn test_split_markdown_keeps_chunks_under_limit() {
        let text = (0..40)
            .map(|idx| format!("## Item {}\n\n- {}\n", idx, "a".repeat(120)))
            .collect::<String>();

        let chunks = split_markdown_for_feishu(&text, 700);

        assert!(chunks.len() > 1);
        assert!(chunks.iter().all(|chunk| chunk.len() <= 700));
        assert!(chunks[0].starts_with("## Item 0"));
    }

    #[test]
    fn test_split_feishu_markdown_payloads_keeps_final_messages_under_limit() {
        let text = (0..40)
            .map(|idx| format!("## Item {}\n\n- {}\n", idx, "a".repeat(120)))
            .collect::<String>();

        let payloads = split_feishu_markdown_payloads("2026-06-03", &text, 700);

        assert!(payloads.len() > 1);
        assert!(payloads.iter().all(|payload| payload.len() <= 700));
        assert!(payloads[0].starts_with("## Report 2026-06-03 (part 1/"));
    }

    #[test]
    fn test_format_feishu_chunk_markdown_omits_part_label_for_single_chunk() {
        let markdown = format_feishu_chunk_markdown("2026-06-03", 1, 1, "body");

        assert_eq!(markdown, "## Report 2026-06-03\n\nbody");
        assert!(!markdown.contains("part 1/1"));
    }

    #[test]
    fn test_format_feishu_chunk_markdown_keeps_part_label_for_multiple_chunks() {
        let markdown = format_feishu_chunk_markdown("2026-06-03", 2, 3, "body");

        assert_eq!(markdown, "## Report 2026-06-03 (part 2/3)\n\nbody");
    }

    #[test]
    fn test_normalize_bold_wrapped_links_for_feishu() {
        let input = "**[PR #659](https://github.com/o/r/pull/659)** – **important** change";

        let normalized = normalize_bold_wrapped_links(input);

        assert_eq!(
            normalized,
            "[PR #659](https://github.com/o/r/pull/659) – **important** change"
        );
    }

    #[test]
    fn test_build_feishu_command_args_uses_markdown_and_idempotency() {
        let config = FeishuNotifyConfig {
            chat_id: Some("oc_test".to_string()),
            user_id: None,
            as_identity: "bot".to_string(),
        };

        let args = build_feishu_command_args(&config, "## Report", "idem-1").unwrap();

        assert_eq!(
            args,
            vec![
                "im",
                "+messages-send",
                "--as",
                "bot",
                "--chat-id",
                "oc_test",
                "--markdown",
                "## Report",
                "--idempotency-key",
                "idem-1",
            ]
        );
    }

    #[test]
    fn test_build_feishu_command_args_supports_direct_user_target() {
        let config = FeishuNotifyConfig {
            chat_id: None,
            user_id: Some("ou_test".to_string()),
            as_identity: "bot".to_string(),
        };

        let args = build_feishu_command_args(&config, "## Report", "idem-1").unwrap();

        assert_eq!(
            args,
            vec![
                "im",
                "+messages-send",
                "--as",
                "bot",
                "--user-id",
                "ou_test",
                "--markdown",
                "## Report",
                "--idempotency-key",
                "idem-1",
            ]
        );
    }

    #[test]
    fn test_build_feishu_command_args_requires_target() {
        let config = FeishuNotifyConfig {
            chat_id: None,
            user_id: None,
            as_identity: "bot".to_string(),
        };

        let err = build_feishu_command_args(&config, "## Report", "idem-1").unwrap_err();

        assert!(err
            .to_string()
            .contains("Feishu notification target is missing"));
    }

    #[test]
    fn test_feishu_idempotency_key_is_short_and_run_derived() {
        let key = feishu_idempotency_key("279e120f-2233-450c-9591-c1badda5ee9b", 12);

        assert_eq!(key, "w-279e120f2233450c9591c1badda5ee9b-12");
        assert!(key.len() <= 40);
    }

    #[tokio::test]
    async fn test_notify_feishu_requires_config() {
        let config = GlobalConfig {
            github_token: None,
            huggingface_token: None,
            llm: None,
            notify: None,
        };
        let request = NotificationRequest {
            date: "2026-06-03".to_string(),
            run_id: "run-1".to_string(),
            markdown: "report".to_string(),
        };

        let err = notify("feishu", &config, &request).await.unwrap_err();

        assert!(err
            .to_string()
            .contains("Feishu notification is not configured"));
    }
}
