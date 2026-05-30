use clap::Parser;
use chrono::{DateTime, Utc};
use std::fs;
use std::path::Path;
use std::process;

use watcher::cli::{Cli, Command, ConfigAction, ConfigTarget, SourceAction};
use watcher::collector::Collector;
use watcher::config::{read_global_config, read_project_config, read_source_config, read_source_state, redact_secret, update_global_config, write_project_config};
use watcher::cursor::{advance_cursor, evaluate_cursor, CursorAction};
use watcher::github::GitHubClient;
use watcher::lock::LockFile;
use watcher::models::{ExitCode, LlmConfig, ProjectConfig, WatcherError};
use watcher::report::{generate_report, write_backfill_report};
use watcher::source::{add_source, list_sources, remove_source};

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    let exit_code = match run_command(cli).await {
        Ok(code) => code,
        Err(e) => {
            eprintln!("Error: {}", e);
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
        Command::Run { project_path, since } => cmd_run(&project_path, since.as_deref()).await,
        Command::Doctor { project_path } => cmd_doctor(project_path.as_deref()).await,
    }
}

fn cmd_init(name: &str) -> Result<ExitCode, WatcherError> {
    if name.is_empty() {
        return Err(WatcherError::Usage("Project name cannot be empty.".to_string()));
    }

    // Reject path traversal patterns
    if name.contains("..") {
        return Err(WatcherError::Usage(
            "Project name must not contain '..' (path traversal).".to_string(),
        ));
    }

    // Reject shell metacharacters
    for ch in name.chars() {
        if matches!(ch, ';' | '&' | '|' | '$' | '`' | '<' | '>' | '\'' | '"' | '\\') {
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

    println!("Initialized watcher project '{}'", config.name);
    println!("  {}/watcher.toml", name);
    println!("  {}/sources/", name);
    println!("  {}/reports/", name);
    println!("\nNext steps:");
    println!("  watcher config set github-token <token>");
    println!("  watcher source add <github-url>");
    println!("  watcher run {}", name);
    Ok(ExitCode::Success)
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
            println!("Configuration updated.");
        }
        ConfigAction::Get { key } => {
            let config = read_global_config()?;
            match key.as_str() {
                "github_token" | "github-token" => {
                    let token = std::env::var("WATCHER_GITHUB_TOKEN")
                        .ok()
                        .or_else(|| config.github_token.clone());
                    println!("github_token: {}", redact_secret(&token));
                }
                "llm.api_key" | "llm.api-key" => {
                    let api_key = std::env::var("WATCHER_LLM_API_KEY")
                        .ok()
                        .or_else(|| config.llm.as_ref().map(|l| l.api_key.clone()));
                    println!("llm.api_key: {}", redact_secret(&api_key));
                }
                "llm.base_url" | "llm.base-url" => {
                    let val = config
                        .llm
                        .as_ref()
                        .map(|l| l.base_url.as_str())
                        .unwrap_or("[not set]");
                    println!("llm.base_url: {}", val);
                }
                "llm.model" => {
                    let val = config
                        .llm
                        .as_ref()
                        .map(|l| l.model.as_str())
                        .unwrap_or("[not set]");
                    println!("llm.model: {}", val);
                }
                "llm.provider" => {
                    let val = config
                        .llm
                        .as_ref()
                        .map(|l| l.provider.as_str())
                        .unwrap_or("[not set]");
                    println!("llm.provider: {}", val);
                }
                _ => {
                    eprintln!("Unknown config key: {}. Supported: github_token, llm.provider, llm.base_url, llm.api_key, llm.model", key);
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
                println!("Not in a watcher project directory.");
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

async fn cmd_run(project_path: &Path, since: Option<&str>) -> Result<ExitCode, WatcherError> {
    if !project_path.join("watcher.toml").exists() {
        return Err(WatcherError::Usage(
            "Not a watcher project. Run 'watcher init' first.".to_string(),
        ));
    }

    let _lock = LockFile::acquire(project_path)?;
    setup_run_signal_handler(project_path);

    let project_config = read_project_config(project_path)?;
    let tz = watcher::timewindow::resolve_timezone(&project_config.timezone)?;
    let run_started_at = Utc::now();
    let run_id = uuid::Uuid::new_v4().to_string();
    let is_backfill = since.is_some();

    let global_config = read_global_config()?;
    let llm_configured = global_config.llm.is_some();

    let token = std::env::var("WATCHER_GITHUB_TOKEN")
        .ok()
        .or_else(|| global_config.github_token.clone())
        .ok_or_else(|| {
            WatcherError::Auth(
                "GitHub token not configured. Run 'watcher config set github-token <token>' or set WATCHER_GITHUB_TOKEN env var.".to_string(),
            )
        })?;

    let client = GitHubClient::new(token)?;
    let collector = Collector::new(client);

    let sources_dir = project_path.join("sources");
    if !sources_dir.exists() {
        println!("No sources configured. Add one with 'watcher source add <github-url>'.");
        return Ok(ExitCode::Success);
    }

    // Validate backfill cursor before API calls
    if is_backfill {
        validate_backfill_cursor(&sources_dir, tz, since.unwrap())?;
    }

    if is_backfill {
        run_backfill(project_path, &sources_dir, &collector, &project_config, tz, since.unwrap(), &run_id, llm_configured, run_started_at).await
    } else {
        run_normal(project_path, &sources_dir, &collector, &project_config, tz, run_started_at, &run_id, llm_configured).await
    }
}

fn validate_backfill_cursor(sources_dir: &Path, tz: chrono_tz::Tz, since_str: &str) -> Result<(), WatcherError> {
    let since_date = watcher::timewindow::parse_date(since_str)?;
    let since_start = since_date
        .and_hms_opt(0, 0, 0)
        .ok_or_else(|| WatcherError::Usage("Failed to compute since start".to_string()))?;
    let since_start_dt = since_start
        .and_local_timezone(tz)
        .single()
        .ok_or_else(|| WatcherError::Usage("Ambiguous local time for since date".to_string()))?;
    let since_utc = since_start_dt.with_timezone(&Utc);

    for entry in fs::read_dir(sources_dir).map_err(|e| WatcherError::Config(format!("Failed to read sources dir: {}", e)))? {
        let entry = entry.map_err(|e| WatcherError::Config(format!("Failed to read dir entry: {}", e)))?;
        if !entry.file_type().map_err(|e| WatcherError::Config(format!("Failed to get file type: {}", e)))?.is_dir() {
            continue;
        }
        if let Ok(Some(state)) = read_source_state(&entry.path()) {
            if let Ok(cursor) = chrono::DateTime::parse_from_rfc3339(&state.last_successful_run_at) {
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

async fn run_normal(
    project_path: &Path,
    sources_dir: &Path,
    collector: &Collector,
    project_config: &ProjectConfig,
    tz: chrono_tz::Tz,
    run_started_at: DateTime<Utc>,
    run_id: &str,
    llm_configured: bool,
) -> Result<ExitCode, WatcherError> {
    let mut overall_collection_success = true;
    let mut auth_error_occurred = false;
    let mut all_events: Vec<watcher::models::NormalizedEvent> = Vec::new();
    let mut source_results: Vec<(std::path::PathBuf, bool, Option<String>, Option<String>)> = Vec::new();
    let date_str = watcher::timewindow::date_str_for(run_started_at, tz);

    for entry in fs::read_dir(sources_dir).map_err(|e| WatcherError::Config(format!("Failed to read sources dir: {}", e)))? {
        let entry = entry.map_err(|e| WatcherError::Config(format!("Failed to read dir entry: {}", e)))?;
        if !entry.file_type().map_err(|e| WatcherError::Config(format!("Failed to get file type: {}", e)))?.is_dir() {
            continue;
        }
        let source_dir = entry.path();
        let source_config = match read_source_config(&source_dir) {
            Ok(c) => c,
            Err(_) => continue,
        };

        let (window_start, window_end) = match read_source_state(&source_dir)? {
            None => watcher::timewindow::bootstrap_window(tz, run_started_at)?,
            Some(state) => {
                let last = chrono::DateTime::parse_from_rfc3339(&state.last_successful_run_at)
                    .map_err(|e| WatcherError::Config(format!("Failed to parse cursor timestamp: {}", e)))?
                    .with_timezone(&Utc);
                watcher::timewindow::incremental_window(last, run_started_at)?
            }
        };

        // Load persisted ETags
        let (issues_etag, pulls_etag) = match read_source_state(&source_dir)? {
            Some(state) => (state.issues_etag, state.pulls_etag),
            None => (None, None),
        };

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
                collector.save_raw(&source_dir, &date_str, &result.raw_issues, &result.raw_prs)?;
                collector.save_delta_log(&source_dir, &date_str, &result.events)?;
                all_events.extend(result.events);

                source_results.push((source_dir.clone(), true, result.issues_etag, result.pulls_etag));
            }
            Err(WatcherError::Auth(_)) => {
                eprintln!("Auth error for {}: check your GitHub token.", source_config.name);
                auth_error_occurred = true;
                overall_collection_success = false;
                source_results.push((source_dir.clone(), false, None, None));
            }
            Err(e) => {
                eprintln!("Failed to collect for {}: {}", source_config.name, e);
                overall_collection_success = false;
                source_results.push((source_dir.clone(), false, None, None));
            }
        }
    }

    // Report generation
    let mut report_success = false;
    if llm_configured && overall_collection_success {
        let llm_config = global_config_llm()?;
        let llm_client = watcher::llm::LlmClient::new(llm_config)?;
        match generate_report(project_path, &date_str, &llm_client, &project_config.topics, &all_events).await {
            Ok(()) => {
                println!("Report generated: reports/{}.md", date_str);
                report_success = true;
            }
            Err(e) => {
                eprintln!("Failed to generate report: {}", e);
            }
        }
    } else if !llm_configured {
        eprintln!("LLM not configured — reports disabled. Run 'watcher config set llm ...' to enable.");
    }

    // Cursor advancement per source
    for (source_dir, source_success, issues_etag, pulls_etag) in &source_results {
        if !source_success {
            continue;
        }
        let action = evaluate_cursor(*source_success, llm_configured, report_success);
        if matches!(action, CursorAction::Advance) {
            advance_cursor(source_dir, run_id, run_started_at, issues_etag.clone(), pulls_etag.clone())?;
        }
    }

    println!("Run complete. {} items collected.", all_events.len());

    if auth_error_occurred {
        Ok(ExitCode::AuthError)
    } else if !overall_collection_success {
        Ok(ExitCode::NetworkError)
    } else if llm_configured && !report_success {
        Ok(ExitCode::PartialSuccess)
    } else {
        Ok(ExitCode::Success)
    }
}

async fn run_backfill(
    project_path: &Path,
    sources_dir: &Path,
    collector: &Collector,
    project_config: &ProjectConfig,
    tz: chrono_tz::Tz,
    since_str: &str,
    run_id: &str,
    llm_configured: bool,
    run_started_at: DateTime<Utc>,
) -> Result<ExitCode, WatcherError> {
    let since_date = watcher::timewindow::parse_date(since_str)?;
    let days = watcher::timewindow::backfill_days(since_date, tz, run_started_at)?;

    let llm_client = if llm_configured {
        Some(watcher::llm::LlmClient::new(global_config_llm()?)?)
    } else {
        None
    };

    let mut total_items = 0usize;
    let mut report_failed = false;
    let mut auth_err = false;
    let mut network_err = false;

    for (day, is_today) in &days {
        let date_str = day.format("%Y-%m-%d").to_string();
        let (window_start, window_end) = if *is_today {
            watcher::timewindow::today_partial_window(tz, run_started_at)?
        } else {
            watcher::timewindow::day_window(*day, tz)?
        };
        let mut day_events: Vec<watcher::models::NormalizedEvent> = Vec::new();

        for entry in fs::read_dir(sources_dir).map_err(|e| WatcherError::Config(format!("Failed to read sources dir: {}", e)))? {
            let entry = entry.map_err(|e| WatcherError::Config(format!("Failed to read dir entry: {}", e)))?;
            if !entry.file_type().map_err(|e| WatcherError::Config(format!("Failed to get file type: {}", e)))?.is_dir() {
                continue;
            }
            let source_dir = entry.path();
            let source_config = match read_source_config(&source_dir) {
                Ok(c) => c,
                Err(_) => continue,
            };

            match collector
                .collect(&source_config.owner, &source_config.repo, window_start, window_end, None, None)
                .await
            {
                Ok(result) => {
                    collector.save_raw(&source_dir, &date_str, &result.raw_issues, &result.raw_prs)?;
                    collector.save_delta_log(&source_dir, &date_str, &result.events)?;
                    day_events.extend(result.events);
                }
                Err(WatcherError::Auth(e)) => {
                    eprintln!("Backfill auth error for {} on {}: {}", source_config.name, date_str, e);
                    auth_err = true;
                }
                Err(e) => {
                    eprintln!("Backfill error for {} on {}: {}", source_config.name, date_str, e);
                    network_err = true;
                }
            }
        }

        total_items += day_events.len();

        if let Some(ref client) = llm_client {
            if !day_events.is_empty() {
                match write_backfill_report(project_path, &date_str, run_id, &day_events, client, &project_config.topics).await {
                    Ok(()) => println!("Backfill report appended: reports/{}.md", date_str),
                    Err(e) => {
                        eprintln!("Backfill report failed for {}: {}", date_str, e);
                        report_failed = true;
                    }
                }
            }
        }
    }

    println!("Backfill complete. {} items collected across {} day(s).", total_items, days.len());

    if auth_err {
        Ok(ExitCode::AuthError)
    } else if network_err {
        Ok(ExitCode::NetworkError)
    } else if report_failed {
        Ok(ExitCode::PartialSuccess)
    } else {
        Ok(ExitCode::Success)
    }
}

fn global_config_llm() -> Result<watcher::models::LlmConfig, WatcherError> {
    let config = read_global_config()?;
    config.llm.ok_or_else(|| WatcherError::Config("LLM not configured.".to_string()))
}

async fn cmd_doctor(project_path: Option<&Path>) -> Result<ExitCode, WatcherError> {
    watcher::doctor::run_doctor(project_path).await
}
