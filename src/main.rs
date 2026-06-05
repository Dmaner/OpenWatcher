use chrono::{DateTime, Utc};
use clap::Parser;
use std::fs;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process;
use std::time::{Duration, Instant};

use watcher::config::{
    read_global_config, read_project_config, read_source_config, read_source_state, redact_secret,
    update_global_config, write_project_config, write_source_state,
};
use watcher::data::github::GitHubClient;
use watcher::data::source::{add_source, list_sources, remove_source};
use watcher::engine::collector::Collector;
use watcher::engine::cursor::{advance_cursor, evaluate_cursor, CursorAction};
use watcher::engine::metrics::{
    peak_rss_kb, write_run_metrics, RunMetricsManifest, SourceRunMetrics,
};
use watcher::engine::report::{
    copy_default_templates, generate_report, write_backfill_report, ReportOptions,
};
use watcher::interface::cli::{Cli, Command, ConfigAction, ConfigTarget, SourceAction};
use watcher::lock::LockFile;
use watcher::models::{
    ExitCode, FeishuNotifyConfig, LlmConfig, NotifyConfig, ProjectConfig, SourceState, WatcherError,
};

#[tokio::main]
async fn main() {
    let _ = watcher::logging::init_terminal_logger();
    let cli = Cli::parse();
    let exit_code = match run_command(cli).await {
        Ok(code) => code,
        Err(e) => {
            log::error!("Error: {}", e);
            e.exit_code()
        }
    };
    process::exit(i32::from(exit_code));
}

async fn run_command(cli: Cli) -> Result<ExitCode, WatcherError> {
    match cli.command {
        Command::Init { name } => cmd_init(&name),
        Command::Config { action } => cmd_config(action).await,
        Command::Source { action } => cmd_source(action),
        Command::Run {
            project_path,
            since,
            time,
            reset_today,
            zh,
            noti,
            cron,
        } => {
            cmd_run(
                &project_path,
                since.as_deref(),
                time.as_deref(),
                reset_today,
                zh,
                noti.as_deref(),
                cron.as_deref(),
            )
            .await
        }
        Command::Doctor { project_path } => cmd_doctor(project_path.as_deref()).await,
    }
}

fn cmd_init(name: &str) -> Result<ExitCode, WatcherError> {
    if name.is_empty() {
        return Err(WatcherError::Usage(
            "Project name cannot be empty.".to_string(),
        ));
    }

    // Reject path traversal patterns
    if name.contains("..") {
        return Err(WatcherError::Usage(
            "Project name must not contain '..' (path traversal).".to_string(),
        ));
    }

    // Reject shell metacharacters
    for ch in name.chars() {
        if matches!(
            ch,
            ';' | '&' | '|' | '$' | '`' | '<' | '>' | '\'' | '"' | '\\'
        ) {
            return Err(WatcherError::Usage(format!(
                "Project name contains invalid character: '{}'",
                ch
            )));
        }
    }

    let project_path = Path::new(name);
    if project_path.exists() {
        return Err(WatcherError::Usage(format!(
            "Directory '{}' already exists. Choose a different name.",
            name
        )));
    }

    fs::create_dir_all(project_path.join("sources"))
        .map_err(|e| WatcherError::Config(format!("Failed to create sources directory: {}", e)))?;
    fs::create_dir_all(project_path.join("reports"))
        .map_err(|e| WatcherError::Config(format!("Failed to create reports directory: {}", e)))?;
    copy_default_templates(project_path)?;

    let project_name = project_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(name)
        .to_string();
    let config = ProjectConfig {
        name: project_name,
        ..Default::default()
    };
    write_project_config(project_path, &config)?;

    log::info!("Initialized watcher project '{}'", config.name);
    log::info!("  {}/watcher.toml", name);
    log::info!("  {}/sources/", name);
    log::info!("  {}/reports/", name);
    log::info!("  {}/templates/", name);
    log::info!("\nNext steps:");
    log::info!("  cd {}", shell_word(name));
    if !github_token_available() {
        log::info!("  watcher config set github-token <token>");
    }
    log::info!("  watcher source add <github-url>");
    log::info!("  watcher run");
    Ok(ExitCode::Success)
}

fn github_token_available() -> bool {
    std::env::var("WATCHER_GITHUB_TOKEN")
        .ok()
        .is_some_and(|token| !token.trim().is_empty())
        || read_global_config()
            .ok()
            .and_then(|config| config.github_token)
            .is_some_and(|token| !token.trim().is_empty())
}

fn shell_word(value: &str) -> String {
    if value
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '/' | '.' | '_' | '-'))
    {
        value.to_string()
    } else {
        format!("'{}'", value)
    }
}

async fn cmd_config(action: ConfigAction) -> Result<ExitCode, WatcherError> {
    match action {
        ConfigAction::Set { target } => {
            match target {
                ConfigTarget::GithubToken { token } => {
                    update_global_config(|config| {
                        config.github_token = Some(token);
                    })?;
                }
                ConfigTarget::Llm {
                    provider,
                    base_url,
                    api_key,
                    model,
                } => {
                    update_global_config(|config| {
                        config.llm = Some(LlmConfig {
                            provider,
                            base_url,
                            api_key,
                            model,
                        });
                    })?;
                }
                ConfigTarget::Feishu {
                    chat_id,
                    user_id,
                    as_identity,
                } => {
                    validate_feishu_identity(&as_identity)?;
                    validate_feishu_target(chat_id.as_deref(), user_id.as_deref())?;
                    update_global_config(|config| {
                        let mut notify = config
                            .notify
                            .clone()
                            .unwrap_or(NotifyConfig { feishu: None });
                        notify.feishu = Some(FeishuNotifyConfig {
                            chat_id,
                            user_id,
                            as_identity,
                        });
                        config.notify = Some(notify);
                    })?;
                }
            }
            log::info!("Configuration updated.");
        }
        ConfigAction::Get { key } => {
            let config = read_global_config()?;
            match key.as_str() {
                "github_token" | "github-token" => {
                    let token = std::env::var("WATCHER_GITHUB_TOKEN")
                        .ok()
                        .or_else(|| config.github_token.clone());
                    log::info!("github_token: {}", redact_secret(&token));
                }
                "llm.api_key" | "llm.api-key" => {
                    let api_key = std::env::var("WATCHER_LLM_API_KEY")
                        .ok()
                        .or_else(|| config.llm.as_ref().map(|l| l.api_key.clone()));
                    log::info!("llm.api_key: {}", redact_secret(&api_key));
                }
                "llm.base_url" | "llm.base-url" => {
                    let val = config
                        .llm
                        .as_ref()
                        .map(|l| l.base_url.as_str())
                        .unwrap_or("[not set]");
                    log::info!("llm.base_url: {}", val);
                }
                "llm.model" => {
                    let val = config
                        .llm
                        .as_ref()
                        .map(|l| l.model.as_str())
                        .unwrap_or("[not set]");
                    log::info!("llm.model: {}", val);
                }
                "llm.provider" => {
                    let val = config
                        .llm
                        .as_ref()
                        .map(|l| l.provider.as_str())
                        .unwrap_or("[not set]");
                    log::info!("llm.provider: {}", val);
                }
                "notify.feishu.chat_id" | "notify.feishu.chat-id" => {
                    let val = config
                        .notify
                        .as_ref()
                        .and_then(|n| n.feishu.as_ref())
                        .and_then(|f| f.chat_id.as_deref())
                        .unwrap_or("[not set]");
                    log::info!("notify.feishu.chat_id: {}", val);
                }
                "notify.feishu.user_id" | "notify.feishu.user-id" => {
                    let val = config
                        .notify
                        .as_ref()
                        .and_then(|n| n.feishu.as_ref())
                        .and_then(|f| f.user_id.as_deref())
                        .unwrap_or("[not set]");
                    log::info!("notify.feishu.user_id: {}", val);
                }
                "notify.feishu.as" => {
                    let val = config
                        .notify
                        .as_ref()
                        .and_then(|n| n.feishu.as_ref())
                        .map(|f| f.as_identity.as_str())
                        .unwrap_or("[not set]");
                    log::info!("notify.feishu.as: {}", val);
                }
                _ => {
                    log::error!("Unknown config key: {}. Supported: github_token, llm.provider, llm.base_url, llm.api_key, llm.model, notify.feishu.chat_id, notify.feishu.user_id, notify.feishu.as", key);
                }
            }
        }
    }
    Ok(ExitCode::Success)
}

fn validate_feishu_identity(value: &str) -> Result<(), WatcherError> {
    match value {
        "bot" | "user" => Ok(()),
        other => Err(WatcherError::Usage(format!(
            "Invalid Feishu identity '{}'. Use --as bot or --as user.",
            other
        ))),
    }
}

fn validate_feishu_target(
    chat_id: Option<&str>,
    user_id: Option<&str>,
) -> Result<(), WatcherError> {
    match (
        chat_id.filter(|value| !value.trim().is_empty()),
        user_id.filter(|value| !value.trim().is_empty()),
    ) {
        (Some(_), None) | (None, Some(_)) => Ok(()),
        (None, None) => Err(WatcherError::Usage(
            "Set exactly one Feishu target: --chat-id oc_xxx for a chat or --user-id ou_xxx for a direct message."
                .to_string(),
        )),
        (Some(_), Some(_)) => Err(WatcherError::Usage(
            "Set exactly one Feishu target; --chat-id and --user-id cannot be used together."
                .to_string(),
        )),
    }
}

fn cmd_source(action: SourceAction) -> Result<ExitCode, WatcherError> {
    let project_path = Path::new(".");
    match action {
        SourceAction::Add { url } => {
            if !project_path.join("watcher.toml").exists() {
                return Err(WatcherError::Usage(
                    "Not in a watcher project directory. Run 'watcher init' first.".to_string(),
                ));
            }
            add_source(project_path, &url)?;
        }
        SourceAction::List => {
            if !project_path.join("watcher.toml").exists() {
                log::info!("Not in a watcher project directory.");
                return Ok(ExitCode::Success);
            }
            list_sources(project_path)?;
        }
        SourceAction::Remove { source_id, yes } => {
            if !project_path.join("watcher.toml").exists() {
                return Err(WatcherError::Usage(
                    "Not in a watcher project directory. Run 'watcher init' first.".to_string(),
                ));
            }
            remove_source(project_path, &source_id, yes)?;
        }
    }
    Ok(ExitCode::Success)
}

fn ensure_llm_configured_for_run(already_configured: bool) -> Result<bool, WatcherError> {
    if already_configured {
        return Ok(true);
    }

    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Ok(false);
    }

    log::info!("LLM is not configured. Watcher can still collect GitHub data without reports.");
    if !prompt_yes_no("Configure LLM now?", true)? {
        return Ok(false);
    }

    log::info!("Configure an OpenAI-compatible chat completions provider.");
    let provider = prompt_with_default("Provider", "openai")?;
    let provider_lower = provider.to_lowercase();
    let default_base_url = match provider_lower.as_str() {
        p if p.contains("deepseek") => "https://api.deepseek.com/anthropic",
        _ => "https://api.openai.com",
    };
    let default_model = match provider_lower.as_str() {
        p if p.contains("deepseek") => "deepseek-v4-pro",
        _ => "gpt-4o",
    };

    let base_url = prompt_llm_base_url(default_base_url)?;
    let model = prompt_with_default("Model", default_model)?;
    let api_key = prompt_api_key()?;

    update_global_config(|config| {
        config.llm = Some(LlmConfig {
            provider,
            base_url,
            api_key,
            model,
        });
    })?;

    log::info!("LLM configuration saved to ~/.watcher/config.toml.");
    log::info!("Note: the MVP stores API keys in plaintext with file permission 600 on Unix.");
    Ok(true)
}

fn prompt_llm_base_url(default: &str) -> Result<String, WatcherError> {
    loop {
        let base_url = prompt_with_default("Base URL", default)?;
        match watcher::engine::runner::llm::validate_base_url(&base_url) {
            Ok(()) => return Ok(base_url.trim_end_matches('/').to_string()),
            Err(e) => {
                log::info!("{}", e);
                log::info!("Use an API root, for example: https://api.openai.com or https://api.deepseek.com/anthropic");
            }
        }
    }
}

fn prompt_yes_no(label: &str, default_yes: bool) -> Result<bool, WatcherError> {
    let suffix = if default_yes { "[Y/n]" } else { "[y/N]" };
    loop {
        let answer = prompt(&format!("{} {}", label, suffix))?;
        let trimmed = answer.trim().to_lowercase();
        if trimmed.is_empty() {
            return Ok(default_yes);
        }
        match trimmed.as_str() {
            "y" | "yes" => return Ok(true),
            "n" | "no" => return Ok(false),
            _ => log::info!("Please answer y or n."),
        }
    }
}

fn prompt_with_default(label: &str, default: &str) -> Result<String, WatcherError> {
    let answer = prompt(&format!("{} [{}]", label, default))?;
    let trimmed = answer.trim();
    if trimmed.is_empty() {
        Ok(default.to_string())
    } else {
        Ok(trimmed.to_string())
    }
}

fn prompt_api_key() -> Result<String, WatcherError> {
    if let Ok(env_key) = std::env::var("WATCHER_LLM_API_KEY") {
        let answer = prompt("API key [press Enter to use WATCHER_LLM_API_KEY]")?;
        let trimmed = answer.trim();
        if trimmed.is_empty() {
            return Ok(env_key);
        }
        return Ok(trimmed.to_string());
    }

    log::info!("API key input is visible. Set WATCHER_LLM_API_KEY first if you do not want to type it here.");
    loop {
        let answer = prompt("API key")?;
        let trimmed = answer.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
        }
        log::info!("API key is required to save LLM configuration.");
    }
}

fn prompt(label: &str) -> Result<String, WatcherError> {
    print!("{}: ", label);
    io::stdout()
        .flush()
        .map_err(|e| WatcherError::Config(format!("Failed to flush prompt: {}", e)))?;

    let mut value = String::new();
    io::stdin()
        .read_line(&mut value)
        .map_err(|e| WatcherError::Config(format!("Failed to read prompt input: {}", e)))?;
    Ok(value)
}

async fn cmd_run(
    project_path: &Path,
    since: Option<&str>,
    time: Option<&str>,
    reset_today: bool,
    include_zh: bool,
    notify_provider: Option<&str>,
    cron: Option<&str>,
) -> Result<ExitCode, WatcherError> {
    validate_run_options(since, time, reset_today, notify_provider, cron)?;

    if let Some(expr) = cron {
        return cmd_run_cron(project_path, expr, include_zh, notify_provider).await;
    }

    cmd_run_once(
        project_path,
        since,
        time,
        reset_today,
        include_zh,
        notify_provider,
    )
    .await
}

fn validate_run_options(
    since: Option<&str>,
    time: Option<&str>,
    reset_today: bool,
    notify_provider: Option<&str>,
    cron: Option<&str>,
) -> Result<(), WatcherError> {
    if notify_provider.is_some() && since.is_some() {
        return Err(WatcherError::Usage(
            "--noti cannot be combined with --since in v1; run normal mode to avoid backfill notification spam.".to_string(),
        ));
    }

    if let Some(provider) = notify_provider {
        if provider != "feishu" {
            return Err(WatcherError::Usage(format!(
                "Unsupported notification provider '{}'. Supported: feishu.",
                provider
            )));
        }
    }

    if cron.is_some() {
        if since.is_some() {
            return Err(WatcherError::Usage(
                "--cron cannot be combined with --since.".to_string(),
            ));
        }
        if time.is_some() {
            return Err(WatcherError::Usage(
                "--cron cannot be combined with --time.".to_string(),
            ));
        }
        if reset_today {
            return Err(WatcherError::Usage(
                "--cron cannot be combined with --reset-today.".to_string(),
            ));
        }
    }

    Ok(())
}

async fn cmd_run_cron(
    project_path: &Path,
    cron: &str,
    include_zh: bool,
    notify_provider: Option<&str>,
) -> Result<ExitCode, WatcherError> {
    if !project_path.join("watcher.toml").exists() {
        return Err(WatcherError::Usage(
            "Not a watcher project. Run 'watcher init' first.".to_string(),
        ));
    }

    let project_config = read_project_config(project_path)?;
    let tz = watcher::data::timewindow::resolve_timezone(&project_config.timezone)?;
    watcher::engine::scheduler::validate_cron(cron, tz)?;

    log::info!("Starting watcher cron scheduler.");
    log::info!(
        "  Project: {}",
        project_log_label(project_path, &project_config)
    );
    log::info!("  Cron: {}", cron);
    log::info!("  Timezone: {}", project_config.timezone);

    loop {
        let now = Utc::now();
        let next = watcher::engine::scheduler::next_fire_time(cron, tz, now)?;
        let delay = watcher::engine::scheduler::delay_until(now, next);
        log::info!("Next scheduled run: {} (in {:?}).", next, delay);
        sleep_or_shutdown(delay).await?;

        log::info!("Scheduled run started at {}.", Utc::now());
        match cmd_run_once(project_path, None, None, false, include_zh, notify_provider).await {
            Ok(code) => {
                log::info!("Scheduled run finished with exit code {}.", i32::from(code));
            }
            Err(e) => {
                log::error!("Scheduled run failed: {}", e);
            }
        }
    }
}

async fn sleep_or_shutdown(delay: Duration) -> Result<(), WatcherError> {
    tokio::select! {
        _ = tokio::time::sleep(delay) => Ok(()),
        _ = tokio::signal::ctrl_c() => {
            log::info!("Cron scheduler stopped by signal.");
            process::exit(0);
        }
    }
}

async fn cmd_run_once(
    project_path: &Path,
    since: Option<&str>,
    time: Option<&str>,
    reset_today: bool,
    include_zh: bool,
    notify_provider: Option<&str>,
) -> Result<ExitCode, WatcherError> {
    if !project_path.join("watcher.toml").exists() {
        return Err(WatcherError::Usage(
            "Not a watcher project. Run 'watcher init' first.".to_string(),
        ));
    }

    if reset_today && since.is_some() {
        return Err(WatcherError::Usage(
            "--reset-today cannot be combined with --since. Use normal 'watcher run --reset-today' to rebuild today's data.".to_string(),
        ));
    }
    if time.is_some() && since.is_some() {
        return Err(WatcherError::Usage(
            "--time cannot be combined with --since. Use one time range selector.".to_string(),
        ));
    }
    if time.is_some() && reset_today {
        return Err(WatcherError::Usage(
            "--time cannot be combined with --reset-today. Use one reset/range mode.".to_string(),
        ));
    }

    let _lock = LockFile::acquire(project_path)?;
    setup_run_signal_handler(project_path);

    let project_config = read_project_config(project_path)?;
    let tz = watcher::data::timewindow::resolve_timezone(&project_config.timezone)?;
    let run_started_at = Utc::now();
    let run_id = uuid::Uuid::new_v4().to_string();
    let is_backfill = since.is_some();
    let custom_time_window = time
        .map(|value| {
            watcher::data::timewindow::parse_relative_duration(value)
                .and_then(|duration| {
                    watcher::data::timewindow::custom_time_window(duration, run_started_at)
                })
                .map(|(start, end)| CustomTimeWindow {
                    label: value.to_string(),
                    start,
                    end,
                })
        })
        .transpose()?;

    let global_config = read_global_config()?;

    let token = std::env::var("WATCHER_GITHUB_TOKEN")
        .ok()
        .or_else(|| global_config.github_token.clone())
        .ok_or_else(|| {
            WatcherError::Auth(
                "GitHub token not configured. Run 'watcher config set github-token <token>' or set WATCHER_GITHUB_TOKEN env var.".to_string(),
            )
        })?;
    let llm_configured = ensure_llm_configured_for_run(global_config.llm.is_some())?;
    if notify_provider.is_some() && !llm_configured {
        return Err(WatcherError::Config(
            "--noti requires LLM configuration because notifications send the generated report."
                .to_string(),
        ));
    }

    let client = GitHubClient::new(token)?;
    let collector = Collector::new(client);

    let sources_dir = project_path.join("sources");
    if !sources_dir.exists() {
        log::info!("No sources configured. Add one with 'watcher source add <github-url>'.");
        return Ok(ExitCode::Success);
    }

    if reset_today {
        reset_today_run(project_path, &sources_dir, tz, run_started_at)?;
    }

    // Validate backfill cursor before API calls
    if is_backfill {
        validate_backfill_cursor(&sources_dir, tz, since.unwrap())?;
    }

    let run_context = RunContext {
        project_path,
        sources_dir: &sources_dir,
        collector: &collector,
        project_config: &project_config,
        tz,
        run_started_at,
        run_id: &run_id,
        llm_configured,
        report_options: ReportOptions { include_zh },
        notify_provider,
        custom_time_window,
    };

    if is_backfill {
        run_backfill(&run_context, since.unwrap()).await
    } else {
        run_normal(&run_context).await
    }
}

fn validate_backfill_cursor(
    sources_dir: &Path,
    tz: chrono_tz::Tz,
    since_str: &str,
) -> Result<(), WatcherError> {
    let since_date = watcher::data::timewindow::parse_date(since_str)?;
    let since_start = since_date
        .and_hms_opt(0, 0, 0)
        .ok_or_else(|| WatcherError::Usage("Failed to compute since start".to_string()))?;
    let since_start_dt = since_start
        .and_local_timezone(tz)
        .single()
        .ok_or_else(|| WatcherError::Usage("Ambiguous local time for since date".to_string()))?;
    let since_utc = since_start_dt.with_timezone(&Utc);

    for entry in fs::read_dir(sources_dir)
        .map_err(|e| WatcherError::Config(format!("Failed to read sources dir: {}", e)))?
    {
        let entry =
            entry.map_err(|e| WatcherError::Config(format!("Failed to read dir entry: {}", e)))?;
        if !entry
            .file_type()
            .map_err(|e| WatcherError::Config(format!("Failed to get file type: {}", e)))?
            .is_dir()
        {
            continue;
        }
        if let Ok(Some(state)) = read_source_state(&entry.path()) {
            if let Ok(cursor) = chrono::DateTime::parse_from_rfc3339(&state.last_successful_run_at)
            {
                let cursor_utc = cursor.with_timezone(&Utc);
                if since_utc >= cursor_utc {
                    return Err(WatcherError::Usage(format!(
                        "The --since date must be before the last successful run ({}). Use normal 'watcher run' for incremental updates.",
                        state.last_successful_run_at
                    )));
                }
            }
        }
    }
    Ok(())
}

fn reset_today_run(
    project_path: &Path,
    sources_dir: &Path,
    tz: chrono_tz::Tz,
    run_started_at: DateTime<Utc>,
) -> Result<(), WatcherError> {
    let date_str = watcher::data::timewindow::date_str_for(run_started_at, tz);
    let (today_start, _) = watcher::data::timewindow::bootstrap_window(tz, run_started_at)?;
    let reset_run_id = format!("reset-today-{}", uuid::Uuid::new_v4());

    log::info!("Resetting today's local data before run.");
    log::info!("  Date: {}", date_str);
    log::info!("  Cursor reset target: {}", today_start);

    let report_path = project_path
        .join("reports")
        .join(format!("{}.md", date_str));
    remove_file_if_exists(&report_path, "report")?;

    for source_dir in load_source_dirs(sources_dir)? {
        let source_id = source_id_for(&source_dir);
        log::info!("  Source {}:", source_id);

        let raw_path = source_dir.join("raw").join(format!("{}.json", date_str));
        remove_file_if_exists(&raw_path, "raw")?;

        let log_path = source_dir.join("logs").join(format!("{}.md", date_str));
        remove_file_if_exists(&log_path, "log")?;

        let state = SourceState {
            last_successful_run_at: today_start.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
            last_run_id: reset_run_id.clone(),
            issues_etag: None,
            pulls_etag: None,
        };
        write_source_state(&source_dir, &state)?;
        log::info!("    reset cursor to today's start and cleared ETags.");
    }

    Ok(())
}

fn remove_file_if_exists(path: &Path, label: &str) -> Result<(), WatcherError> {
    if path.exists() {
        fs::remove_file(path).map_err(|e| {
            WatcherError::Config(format!(
                "Failed to remove {} file {}: {}",
                label,
                path.display(),
                e
            ))
        })?;
        log::info!("    removed {} file: {}", label, path.display());
    }
    Ok(())
}

fn load_source_dirs(sources_dir: &Path) -> Result<Vec<PathBuf>, WatcherError> {
    let mut dirs = Vec::new();
    for entry in fs::read_dir(sources_dir)
        .map_err(|e| WatcherError::Config(format!("Failed to read sources dir: {}", e)))?
    {
        let entry =
            entry.map_err(|e| WatcherError::Config(format!("Failed to read dir entry: {}", e)))?;
        if entry
            .file_type()
            .map_err(|e| WatcherError::Config(format!("Failed to get file type: {}", e)))?
            .is_dir()
        {
            dirs.push(entry.path());
        }
    }
    dirs.sort();
    Ok(dirs)
}

fn source_id_for(source_dir: &Path) -> String {
    source_dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("[unknown-source]")
        .to_string()
}

fn project_log_label(project_path: &Path, project_config: &ProjectConfig) -> String {
    let name = project_config.name.trim();
    if name.is_empty() {
        project_path.display().to_string()
    } else {
        name.to_string()
    }
}

fn setup_run_signal_handler(project_path: &Path) {
    let lock_path = project_path.join(".watcher.lock");
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut sigint = signal(SignalKind::interrupt()).ok();
        let mut sigterm = signal(SignalKind::terminate()).ok();
        tokio::spawn(async move {
            tokio::select! {
                _ = async { if let Some(s) = &mut sigint { s.recv().await; } } => {}
                _ = async { if let Some(s) = &mut sigterm { s.recv().await; } } => {}
            }
            fs::remove_file(&lock_path).ok();
            process::exit(1);
        });
    }
    #[cfg(not(unix))]
    {
        let lock_path_clone = lock_path.clone();
        tokio::spawn(async move {
            tokio::signal::ctrl_c().await.ok();
            fs::remove_file(&lock_path_clone).ok();
            process::exit(1);
        });
    }
}

struct RunContext<'a> {
    project_path: &'a Path,
    sources_dir: &'a Path,
    collector: &'a Collector,
    project_config: &'a ProjectConfig,
    tz: chrono_tz::Tz,
    run_started_at: DateTime<Utc>,
    run_id: &'a str,
    llm_configured: bool,
    report_options: ReportOptions,
    notify_provider: Option<&'a str>,
    custom_time_window: Option<CustomTimeWindow>,
}

struct CustomTimeWindow {
    label: String,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
}

async fn run_normal(ctx: &RunContext<'_>) -> Result<ExitCode, WatcherError> {
    let run_started_instant = Instant::now();
    let project_path = ctx.project_path;
    let sources_dir = ctx.sources_dir;
    let collector = ctx.collector;
    let project_config = ctx.project_config;
    let tz = ctx.tz;
    let run_started_at = ctx.run_started_at;
    let run_id = ctx.run_id;
    let llm_configured = ctx.llm_configured;
    let report_options = ctx.report_options;
    let notify_provider = ctx.notify_provider;
    let custom_time_window = ctx.custom_time_window.as_ref();

    let mut overall_collection_success = true;
    let mut auth_error_occurred = false;
    let mut all_events: Vec<watcher::models::NormalizedEvent> = Vec::new();
    let mut source_results: Vec<(PathBuf, bool, Option<String>, Option<String>)> = Vec::new();
    let mut source_metrics: Vec<SourceRunMetrics> = Vec::new();
    let date_str = watcher::data::timewindow::date_str_for(run_started_at, tz);
    let mut report_duration_ms: Option<u128> = None;
    let mut notification_duration_ms: Option<u128> = None;
    let mut notification_chunks = 0usize;
    let mut notification_failed = false;

    let source_dirs = load_source_dirs(sources_dir)?;
    if source_dirs.is_empty() {
        log::info!("No sources configured. Add one with 'watcher source add <github-url>'.");
        write_zero_source_run_metrics(
            project_path,
            project_config,
            run_id,
            run_started_at,
            "normal",
            run_started_instant,
            ExitCode::Success,
        );
        return Ok(ExitCode::Success);
    }

    log::info!("Starting watcher run.");
    log::info!(
        "  Project: {}",
        project_log_label(project_path, project_config)
    );
    log::info!("  Date: {}", date_str);
    if let Some(window) = custom_time_window {
        log::info!("  Mode: normal (--time {})", window.label);
    } else {
        log::info!("  Mode: normal");
    }
    log::info!("  Sources: {}", source_dirs.len());
    if llm_configured {
        log::info!("  LLM: configured; report generation enabled.");
    } else {
        log::info!("  LLM: not configured; report generation will be skipped.");
    }

    for (idx, source_dir) in source_dirs.iter().enumerate() {
        let source_id = source_id_for(source_dir);
        let source_config = match read_source_config(source_dir) {
            Ok(c) => c,
            Err(e) => {
                log::error!(
                    "[{}/{}] Source {} skipped: failed to read source config: {}",
                    idx + 1,
                    source_dirs.len(),
                    source_id,
                    e
                );
                continue;
            }
        };

        log::info!("");
        log::info!(
            "[{}/{}] Source: {} ({})",
            idx + 1,
            source_dirs.len(),
            source_config.name,
            source_config.url
        );

        let source_state = read_source_state(source_dir)?;
        let (window_start, window_end, mode) = if let Some(window) = custom_time_window {
            (
                window.start,
                window.end,
                format!("custom --time {}", window.label),
            )
        } else {
            match &source_state {
                None => {
                    let (start, end) =
                        watcher::data::timewindow::bootstrap_window(tz, run_started_at)?;
                    (start, end, "bootstrap".to_string())
                }
                Some(state) => {
                    let last = chrono::DateTime::parse_from_rfc3339(&state.last_successful_run_at)
                        .map_err(|e| {
                            WatcherError::Config(format!("Failed to parse cursor timestamp: {}", e))
                        })?
                        .with_timezone(&Utc);
                    let (start, end) =
                        watcher::data::timewindow::incremental_window(last, run_started_at)?;
                    (start, end, "incremental".to_string())
                }
            }
        };
        log::info!("  - Window: {} to {} ({})", window_start, window_end, mode);

        let (issues_etag, pulls_etag) = match source_state {
            Some(state) => (state.issues_etag, state.pulls_etag),
            None => (None, None),
        };

        log::info!(
            "  - Fetching GitHub data for {}/{}...",
            source_config.owner,
            source_config.repo
        );
        let source_fetch_started = Instant::now();
        match collector
            .collect(
                &source_config.owner,
                &source_config.repo,
                window_start,
                window_end,
                issues_etag.as_deref(),
                pulls_etag.as_deref(),
            )
            .await
        {
            Ok(result) => {
                let fetch_duration_ms = source_fetch_started.elapsed().as_millis();
                let issue_count = result.raw_issues.len();
                let pr_count = result.raw_prs.len();
                let event_count = result.events.len();

                log::info!(
                    "  - Writing local files: sources/{}/raw/{}.json and sources/{}/logs/{}.md",
                    source_id,
                    date_str,
                    source_id,
                    date_str
                );
                collector
                    .save_raw(source_dir, &date_str, &result.raw_issues, &result.raw_prs)
                    .map_err(|e| {
                        log::error!(
                            "  [ERROR] Failed to save raw GitHub data for {}: {}",
                            source_config.name,
                            e
                        );
                        e
                    })?;
                collector
                    .save_delta_log(source_dir, &date_str, &result.events)
                    .map_err(|e| {
                        log::error!(
                            "  [ERROR] Failed to save delta log for {}: {}",
                            source_config.name,
                            e
                        );
                        e
                    })?;
                log::info!(
                    "  [OK] Source complete: {} issue(s), {} pull request(s), {} event(s).",
                    issue_count,
                    pr_count,
                    event_count
                );
                all_events.extend(result.events);

                source_results.push((
                    source_dir.clone(),
                    true,
                    result.issues_etag,
                    result.pulls_etag,
                ));
                source_metrics.push(SourceRunMetrics {
                    source_id: source_id.clone(),
                    name: source_config.name.clone(),
                    success: true,
                    issue_count,
                    pull_request_count: pr_count,
                    event_count,
                    fetch_duration_ms,
                    error: None,
                });
            }
            Err(e @ WatcherError::Auth(_)) => {
                let fetch_duration_ms = source_fetch_started.elapsed().as_millis();
                log::error!("  [ERROR] Auth error for {}: {}", source_config.name, e);
                log::error!("  [HINT] Check your GitHub token with 'watcher config get github_token' or WATCHER_GITHUB_TOKEN.");
                auth_error_occurred = true;
                overall_collection_success = false;
                source_results.push((source_dir.clone(), false, None, None));
                source_metrics.push(SourceRunMetrics {
                    source_id: source_id.clone(),
                    name: source_config.name.clone(),
                    success: false,
                    issue_count: 0,
                    pull_request_count: 0,
                    event_count: 0,
                    fetch_duration_ms,
                    error: Some(e.to_string()),
                });
            }
            Err(e) => {
                let fetch_duration_ms = source_fetch_started.elapsed().as_millis();
                log::error!(
                    "  [ERROR] Failed to collect for {}: {}",
                    source_config.name,
                    e
                );
                overall_collection_success = false;
                source_results.push((source_dir.clone(), false, None, None));
                source_metrics.push(SourceRunMetrics {
                    source_id: source_id.clone(),
                    name: source_config.name.clone(),
                    success: false,
                    issue_count: 0,
                    pull_request_count: 0,
                    event_count: 0,
                    fetch_duration_ms,
                    error: Some(e.to_string()),
                });
            }
        }
    }

    let mut report_success = false;
    let mut report_output = None;
    if llm_configured && overall_collection_success {
        log::info!("");
        log::info!(
            "Generating LLM report from {} event(s)...",
            all_events.len()
        );
        log::info!("  - Calling configured LLM provider...");
        let llm_config = global_config_llm()?;
        let llm_client = watcher::engine::runner::llm::LlmClient::new(llm_config)?;
        let report_started = Instant::now();
        match generate_report(
            project_path,
            &date_str,
            &llm_client,
            &project_config.topics,
            &all_events,
            report_options,
        )
        .await
        {
            Ok(output) => {
                report_duration_ms = Some(report_started.elapsed().as_millis());
                log::info!("  [OK] Report generated: reports/{}.md", date_str);
                report_success = true;
                report_output = Some(output);
            }
            Err(e) => {
                report_duration_ms = Some(report_started.elapsed().as_millis());
                log::error!("  [ERROR] Failed to generate report: {}", e);
            }
        }
    } else if !llm_configured {
        log::info!("");
        log::info!("[SKIP] LLM not configured; reports disabled. Run 'watcher config set llm ...' to enable.");
    } else {
        log::info!("");
        log::info!("[SKIP] LLM report skipped because one or more sources failed.");
    }

    if let (Some(provider), Some(output)) = (notify_provider, report_output.as_ref()) {
        log::info!("");
        log::info!("Sending notification through {}...", provider);
        let notification_started = Instant::now();
        let global_config = read_global_config()?;
        let request = watcher::notification::NotificationRequest {
            date: date_str.clone(),
            run_id: run_id.to_string(),
            markdown: output.notification_body.clone(),
        };
        match watcher::notification::notify(provider, &global_config, &request).await {
            Ok(result) => {
                notification_duration_ms = Some(notification_started.elapsed().as_millis());
                notification_chunks = result.chunks_sent;
                log::info!(
                    "  [OK] Notification sent in {} chunk(s).",
                    result.chunks_sent
                );
            }
            Err(e) => {
                notification_duration_ms = Some(notification_started.elapsed().as_millis());
                notification_failed = true;
                log::error!("  [ERROR] Notification failed: {}", e);
            }
        }
    }

    log::info!("");
    log::info!("Updating cursors...");
    for (source_dir, source_success, issues_etag, pulls_etag) in &source_results {
        let source_id = source_id_for(source_dir);
        if !source_success {
            log::info!("  - {}: held because collection failed.", source_id);
            continue;
        }
        let action = cursor_action_after_report(*source_success, llm_configured, report_success);
        if matches!(action, CursorAction::Advance) {
            advance_cursor(
                source_dir,
                run_id,
                run_started_at,
                issues_etag.clone(),
                pulls_etag.clone(),
            )?;
            log::info!("  - {}: advanced to {}.", source_id, run_started_at);
        } else {
            log::info!(
                "  - {}: held because report generation did not complete.",
                source_id
            );
        }
    }

    log::info!("");
    log::info!(
        "Run complete. {} item(s) collected across {} source(s).",
        all_events.len(),
        source_results.len()
    );

    let exit_code = normal_run_exit_code(
        auth_error_occurred,
        overall_collection_success,
        llm_configured,
        report_success,
        notification_failed,
    );
    log_run_exit_code(exit_code, notification_failed);

    let ended_at = Utc::now();
    let total_fetch_duration_ms = source_metrics
        .iter()
        .map(|source| source.fetch_duration_ms)
        .sum();
    let metrics = RunMetricsManifest {
        run_id: run_id.to_string(),
        started_at: run_started_at.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        ended_at: ended_at.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        project: project_log_label(project_path, project_config),
        mode: custom_time_window
            .map(|window| format!("normal --time {}", window.label))
            .unwrap_or_else(|| "normal".to_string()),
        source_count: source_dirs.len(),
        total_items: all_events.len(),
        sources: source_metrics,
        github_fetch_duration_ms: total_fetch_duration_ms,
        report_duration_ms,
        notification_duration_ms,
        notification_chunks,
        total_duration_ms: run_started_instant.elapsed().as_millis(),
        peak_rss_kb: peak_rss_kb(),
        success: matches!(exit_code, ExitCode::Success),
        exit_code: i32::from(exit_code),
    };
    if let Err(e) = write_run_metrics(project_path, &metrics) {
        log::warn!("Failed to write run metrics: {}", e);
    }

    Ok(exit_code)
}

fn cursor_action_after_report(
    source_success: bool,
    llm_configured: bool,
    report_success: bool,
) -> CursorAction {
    evaluate_cursor(source_success, llm_configured, report_success)
}

fn normal_run_exit_code(
    auth_error_occurred: bool,
    overall_collection_success: bool,
    llm_configured: bool,
    report_success: bool,
    notification_failed: bool,
) -> ExitCode {
    if auth_error_occurred {
        ExitCode::AuthError
    } else if !overall_collection_success {
        ExitCode::NetworkError
    } else if (llm_configured && !report_success) || notification_failed {
        ExitCode::PartialSuccess
    } else {
        ExitCode::Success
    }
}

fn log_run_exit_code(exit_code: ExitCode, notification_failed: bool) {
    match exit_code {
        ExitCode::AuthError => {
            log::error!(
                "Run finished with authentication errors. Exit code: {}.",
                i32::from(ExitCode::AuthError)
            );
        }
        ExitCode::NetworkError => {
            log::error!(
                "Run finished with GitHub/network errors. Exit code: {}.",
                i32::from(ExitCode::NetworkError)
            );
        }
        ExitCode::PartialSuccess if notification_failed => {
            log::error!(
                "Run finished with partial success: report generated, but notification failed. Exit code: {}.",
                i32::from(ExitCode::PartialSuccess)
            );
        }
        ExitCode::PartialSuccess => {
            log::error!("Run finished with partial success: data was collected, but report generation failed. Exit code: {}.", i32::from(ExitCode::PartialSuccess));
        }
        _ => {}
    }
}

fn write_zero_source_run_metrics(
    project_path: &Path,
    project_config: &ProjectConfig,
    run_id: &str,
    run_started_at: DateTime<Utc>,
    mode: &str,
    run_started_instant: Instant,
    exit_code: ExitCode,
) {
    let ended_at = Utc::now();
    let metrics = RunMetricsManifest {
        run_id: run_id.to_string(),
        started_at: run_started_at.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        ended_at: ended_at.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        project: project_log_label(project_path, project_config),
        mode: mode.to_string(),
        source_count: 0,
        total_items: 0,
        sources: Vec::new(),
        github_fetch_duration_ms: 0,
        report_duration_ms: None,
        notification_duration_ms: None,
        notification_chunks: 0,
        total_duration_ms: run_started_instant.elapsed().as_millis(),
        peak_rss_kb: peak_rss_kb(),
        success: matches!(exit_code, ExitCode::Success),
        exit_code: i32::from(exit_code),
    };
    if let Err(e) = write_run_metrics(project_path, &metrics) {
        log::warn!("Failed to write run metrics: {}", e);
    }
}

async fn run_backfill(ctx: &RunContext<'_>, since_str: &str) -> Result<ExitCode, WatcherError> {
    let project_path = ctx.project_path;
    let sources_dir = ctx.sources_dir;
    let collector = ctx.collector;
    let project_config = ctx.project_config;
    let tz = ctx.tz;
    let run_started_at = ctx.run_started_at;
    let run_id = ctx.run_id;
    let llm_configured = ctx.llm_configured;
    let report_options = ctx.report_options;

    let since_date = watcher::data::timewindow::parse_date(since_str)?;
    let days = watcher::data::timewindow::backfill_days(since_date, tz, run_started_at)?;
    let source_dirs = load_source_dirs(sources_dir)?;

    if source_dirs.is_empty() {
        log::info!("No sources configured. Add one with 'watcher source add <github-url>'.");
        return Ok(ExitCode::Success);
    }

    log::info!("Starting watcher run.");
    log::info!(
        "  Project: {}",
        project_log_label(project_path, project_config)
    );
    log::info!("  Mode: backfill from {}", since_str);
    log::info!("  Days: {}", days.len());
    log::info!("  Sources: {}", source_dirs.len());
    if llm_configured {
        log::info!("  LLM: configured; backfill report generation enabled.");
    } else {
        log::info!("  LLM: not configured; reports will be skipped.");
    }

    let llm_client = if llm_configured {
        Some(watcher::engine::runner::llm::LlmClient::new(
            global_config_llm()?,
        )?)
    } else {
        None
    };

    let mut total_items = 0usize;
    let mut report_failed = false;
    let mut auth_err = false;
    let mut network_err = false;

    for (day_idx, (day, is_today)) in days.iter().enumerate() {
        let date_str = day.format("%Y-%m-%d").to_string();
        let (window_start, window_end) = if *is_today {
            watcher::data::timewindow::today_partial_window(tz, run_started_at)?
        } else {
            watcher::data::timewindow::day_window(*day, tz)?
        };
        let mut day_events: Vec<watcher::models::NormalizedEvent> = Vec::new();

        log::info!("");
        log::info!(
            "[day {}/{}] Backfill date: {}",
            day_idx + 1,
            days.len(),
            date_str
        );
        log::info!("  - Window: {} to {}", window_start, window_end);

        for (source_idx, source_dir) in source_dirs.iter().enumerate() {
            let source_id = source_id_for(source_dir);
            let source_config = match read_source_config(source_dir) {
                Ok(c) => c,
                Err(e) => {
                    log::error!(
                        "  [{}/{}] Source {} skipped: failed to read source config: {}",
                        source_idx + 1,
                        source_dirs.len(),
                        source_id,
                        e
                    );
                    continue;
                }
            };

            log::info!(
                "  [{}/{}] Fetching GitHub data for {} ({})...",
                source_idx + 1,
                source_dirs.len(),
                source_config.name,
                source_config.url
            );
            match collector
                .collect(
                    &source_config.owner,
                    &source_config.repo,
                    window_start,
                    window_end,
                    None,
                    None,
                )
                .await
            {
                Ok(result) => {
                    let issue_count = result.raw_issues.len();
                    let pr_count = result.raw_prs.len();
                    let event_count = result.events.len();

                    log::info!(
                        "    - Writing local files: sources/{}/raw/{}.json and sources/{}/logs/{}.md",
                        source_id, date_str, source_id, date_str
                    );
                    collector
                        .save_raw(source_dir, &date_str, &result.raw_issues, &result.raw_prs)
                        .map_err(|e| {
                            log::error!(
                                "    [ERROR] Failed to save raw GitHub data for {}: {}",
                                source_config.name,
                                e
                            );
                            e
                        })?;
                    collector
                        .save_delta_log(source_dir, &date_str, &result.events)
                        .map_err(|e| {
                            log::error!(
                                "    [ERROR] Failed to save delta log for {}: {}",
                                source_config.name,
                                e
                            );
                            e
                        })?;
                    log::info!(
                        "    [OK] Source complete: {} issue(s), {} pull request(s), {} event(s).",
                        issue_count,
                        pr_count,
                        event_count
                    );
                    day_events.extend(result.events);
                }
                Err(WatcherError::Auth(e)) => {
                    log::error!(
                        "    [ERROR] Backfill auth error for {} on {}: {}",
                        source_config.name,
                        date_str,
                        e
                    );
                    auth_err = true;
                }
                Err(e) => {
                    log::error!(
                        "    [ERROR] Backfill error for {} on {}: {}",
                        source_config.name,
                        date_str,
                        e
                    );
                    network_err = true;
                }
            }
        }

        total_items += day_events.len();

        if let Some(ref client) = llm_client {
            if !day_events.is_empty() {
                log::info!(
                    "  - Calling LLM provider for {} event(s)...",
                    day_events.len()
                );
                match write_backfill_report(
                    project_path,
                    &date_str,
                    run_id,
                    &day_events,
                    client,
                    &project_config.topics,
                    report_options,
                )
                .await
                {
                    Ok(_) => {
                        log::info!("  [OK] Backfill report appended: reports/{}.md", date_str)
                    }
                    Err(e) => {
                        log::error!("  [ERROR] Backfill report failed for {}: {}", date_str, e);
                        report_failed = true;
                    }
                }
            } else {
                log::info!("  [SKIP] No events for {}; LLM report skipped.", date_str);
            }
        } else {
            log::info!(
                "  [SKIP] LLM not configured; report skipped for {}.",
                date_str
            );
        }
    }

    log::info!("");
    log::info!(
        "Backfill complete. {} item(s) collected across {} day(s).",
        total_items,
        days.len()
    );

    if auth_err {
        log::error!(
            "Backfill finished with authentication errors. Exit code: {}.",
            i32::from(ExitCode::AuthError)
        );
        Ok(ExitCode::AuthError)
    } else if network_err {
        log::error!(
            "Backfill finished with GitHub/network errors. Exit code: {}.",
            i32::from(ExitCode::NetworkError)
        );
        Ok(ExitCode::NetworkError)
    } else if report_failed {
        log::error!("Backfill finished with partial success: data was collected, but report generation failed. Exit code: {}.", i32::from(ExitCode::PartialSuccess));
        Ok(ExitCode::PartialSuccess)
    } else {
        Ok(ExitCode::Success)
    }
}

fn global_config_llm() -> Result<watcher::models::LlmConfig, WatcherError> {
    let config = read_global_config()?;
    config
        .llm
        .ok_or_else(|| WatcherError::Config("LLM not configured.".to_string()))
}

async fn cmd_doctor(project_path: Option<&Path>) -> Result<ExitCode, WatcherError> {
    watcher::engine::doctor::run_doctor(project_path).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_project_log_label_prefers_project_name() {
        let config = ProjectConfig {
            name: "sgl-project-sglang".to_string(),
            ..Default::default()
        };

        assert_eq!(
            project_log_label(Path::new("."), &config),
            "sgl-project-sglang"
        );
    }

    #[test]
    fn test_project_log_label_falls_back_to_path() {
        let config = ProjectConfig {
            name: "  ".to_string(),
            ..Default::default()
        };

        assert_eq!(project_log_label(Path::new("."), &config), ".");
    }

    #[test]
    fn test_notification_failure_is_partial_success_without_cursor_hold() {
        let cursor_action = cursor_action_after_report(true, true, true);
        let exit_code = normal_run_exit_code(false, true, true, true, true);

        assert!(matches!(cursor_action, CursorAction::Advance));
        assert_eq!(exit_code, ExitCode::PartialSuccess);
    }

    #[test]
    fn test_zero_source_run_writes_metrics() {
        let dir = tempfile::TempDir::new().unwrap();
        let config = ProjectConfig {
            name: "empty-project".to_string(),
            ..Default::default()
        };

        write_zero_source_run_metrics(
            dir.path(),
            &config,
            "run-empty",
            Utc::now(),
            "normal",
            Instant::now(),
            ExitCode::Success,
        );

        let metrics_path = dir.path().join("runs/run-empty.json");
        let metrics = fs::read_to_string(metrics_path).unwrap();

        assert!(metrics.contains("\"source_count\": 0"));
        assert!(metrics.contains("\"total_items\": 0"));
        assert!(metrics.contains("\"exit_code\": 0"));
    }
}
