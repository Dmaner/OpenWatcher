use chrono::{DateTime, Utc};
use clap::Parser;
use std::fs;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process;

use watcher::config::{
    read_global_config, read_project_config, read_source_config, read_source_state, redact_secret,
    update_global_config, write_project_config, write_source_state,
};
use watcher::data::github::GitHubClient;
use watcher::data::source::{add_source, list_sources, remove_source};
use watcher::engine::collector::Collector;
use watcher::engine::cursor::{advance_cursor, evaluate_cursor, CursorAction};
use watcher::engine::report::{
    copy_default_templates, generate_report, write_backfill_report, ReportOptions,
};
use watcher::interface::cli::{Cli, Command, ConfigAction, ConfigTarget, SourceAction};
use watcher::lock::LockFile;
use watcher::models::{ExitCode, LlmConfig, ProjectConfig, SourceState, WatcherError};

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
        } => {
            cmd_run(
                &project_path,
                since.as_deref(),
                time.as_deref(),
                reset_today,
                zh,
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
                _ => {
                    log::error!("Unknown config key: {}. Supported: github_token, llm.provider, llm.base_url, llm.api_key, llm.model", key);
                }
            }
        }
    }
    Ok(ExitCode::Success)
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
    custom_time_window: Option<CustomTimeWindow>,
}

struct CustomTimeWindow {
    label: String,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
}

async fn run_normal(ctx: &RunContext<'_>) -> Result<ExitCode, WatcherError> {
    let project_path = ctx.project_path;
    let sources_dir = ctx.sources_dir;
    let collector = ctx.collector;
    let project_config = ctx.project_config;
    let tz = ctx.tz;
    let run_started_at = ctx.run_started_at;
    let run_id = ctx.run_id;
    let llm_configured = ctx.llm_configured;
    let report_options = ctx.report_options;
    let custom_time_window = ctx.custom_time_window.as_ref();

    let mut overall_collection_success = true;
    let mut auth_error_occurred = false;
    let mut all_events: Vec<watcher::models::NormalizedEvent> = Vec::new();
    let mut source_results: Vec<(PathBuf, bool, Option<String>, Option<String>)> = Vec::new();
    let date_str = watcher::data::timewindow::date_str_for(run_started_at, tz);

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
            }
            Err(e @ WatcherError::Auth(_)) => {
                log::error!("  [ERROR] Auth error for {}: {}", source_config.name, e);
                log::error!("  [HINT] Check your GitHub token with 'watcher config get github_token' or WATCHER_GITHUB_TOKEN.");
                auth_error_occurred = true;
                overall_collection_success = false;
                source_results.push((source_dir.clone(), false, None, None));
            }
            Err(e) => {
                log::error!(
                    "  [ERROR] Failed to collect for {}: {}",
                    source_config.name,
                    e
                );
                overall_collection_success = false;
                source_results.push((source_dir.clone(), false, None, None));
            }
        }
    }

    let mut report_success = false;
    if llm_configured && overall_collection_success {
        log::info!("");
        log::info!(
            "Generating LLM report from {} event(s)...",
            all_events.len()
        );
        log::info!("  - Calling configured LLM provider...");
        let llm_config = global_config_llm()?;
        let llm_client = watcher::engine::runner::llm::LlmClient::new(llm_config)?;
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
            Ok(()) => {
                log::info!("  [OK] Report generated: reports/{}.md", date_str);
                report_success = true;
            }
            Err(e) => {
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

    log::info!("");
    log::info!("Updating cursors...");
    for (source_dir, source_success, issues_etag, pulls_etag) in &source_results {
        let source_id = source_id_for(source_dir);
        if !source_success {
            log::info!("  - {}: held because collection failed.", source_id);
            continue;
        }
        let action = evaluate_cursor(*source_success, llm_configured, report_success);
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

    if auth_error_occurred {
        log::error!(
            "Run finished with authentication errors. Exit code: {}.",
            i32::from(ExitCode::AuthError)
        );
        Ok(ExitCode::AuthError)
    } else if !overall_collection_success {
        log::error!(
            "Run finished with GitHub/network errors. Exit code: {}.",
            i32::from(ExitCode::NetworkError)
        );
        Ok(ExitCode::NetworkError)
    } else if llm_configured && !report_success {
        log::error!("Run finished with partial success: data was collected, but report generation failed. Exit code: {}.", i32::from(ExitCode::PartialSuccess));
        Ok(ExitCode::PartialSuccess)
    } else {
        Ok(ExitCode::Success)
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
                    Ok(()) => {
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
}
