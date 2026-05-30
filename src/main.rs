mod cli;
mod collector;
mod config;
mod cursor;
mod doctor;
mod github;
mod llm;
mod lock;
mod models;
mod report;
mod source;
mod timewindow;

use clap::Parser;
use chrono::{DateTime, Utc};
use std::fs;
use std::path::Path;
use std::process;

use crate::cli::{Cli, Command, ConfigAction, ConfigTarget, SourceAction};
use crate::collector::Collector;
use crate::config::{read_global_config, read_project_config, redact_secret, update_global_config, write_project_config};
use crate::cursor::{advance_cursor, evaluate_cursor, CursorAction};
use crate::github::GitHubClient;
use crate::lock::LockFile;
use crate::models::{ExitCode, LlmConfig, ProjectConfig, WatcherError};
use crate::report::{generate_report, write_backfill_report, write_no_llm_report};
use crate::source::{add_source, list_sources, remove_source};

#[tokio::main]
async fn main() {
    lock::setup_signal_handler();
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

    let config = ProjectConfig {
        name: name.to_string(),
        ..Default::default()
    };
    write_project_config(project_path, &config)?;

    println!("Initialized watcher project '{}'", name);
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

    let project_config = read_project_config(project_path)?;
    let tz = timewindow::resolve_timezone(&project_config.timezone)?;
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

    if is_backfill {
        run_backfill(project_path, &sources_dir, &collector, &project_config, tz, since.unwrap(), &run_id, llm_configured).await
    } else {
        run_normal(project_path, &sources_dir, &collector, &project_config, tz, run_started_at, &run_id, llm_configured).await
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
    let mut all_events: Vec<crate::models::NormalizedEvent> = Vec::new();
    let mut source_results: Vec<(std::path::PathBuf, bool)> = Vec::new();
    let date_str = timewindow::date_str_for(run_started_at, tz);

    for entry in fs::read_dir(sources_dir).map_err(|e| WatcherError::Config(format!("Failed to read sources dir: {}", e)))? {
        let entry = entry.map_err(|e| WatcherError::Config(format!("Failed to read dir entry: {}", e)))?;
        if !entry.file_type().map_err(|e| WatcherError::Config(format!("Failed to get file type: {}", e)))?.is_dir() {
            continue;
        }
        let source_dir = entry.path();
        let source_config = match config::read_source_config(&source_dir) {
            Ok(c) => c,
            Err(_) => continue,
        };

        let (window_start, window_end) = match crate::config::read_source_state(&source_dir)? {
            None => timewindow::bootstrap_window(tz, run_started_at)?,
            Some(state) => {
                let last = chrono::DateTime::parse_from_rfc3339(&state.last_successful_run_at)
                    .map_err(|e| WatcherError::Config(format!("Failed to parse cursor timestamp: {}", e)))?
                    .with_timezone(&Utc);
                timewindow::incremental_window(last, run_started_at)?
            }
        };

        match collector
            .collect(&source_config.owner, &source_config.repo, window_start, window_end, None)
            .await
        {
            Ok(result) => {
                collector.save_raw(&source_dir, &date_str, &result.raw_issues, &result.raw_prs)?;
                collector.save_delta_log(&source_dir, &date_str, &result.events)?;
                all_events.extend(result.events);
                source_results.push((source_dir.clone(), true));
            }
            Err(e) => {
                eprintln!("Failed to collect for {}: {}", source_config.name, e);
                overall_collection_success = false;
                source_results.push((source_dir.clone(), false));
            }
        }
    }

    // Report generation
    let mut report_success = false;
    if llm_configured && overall_collection_success {
        let llm_config = global_config_llm()?;
        let llm_client = llm::LlmClient::new(llm_config)?;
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
        write_no_llm_report(project_path, &date_str)?;
        eprintln!("LLM not configured — reports disabled. Run 'watcher config set llm ...' to enable.");
    }

    // Cursor advancement per source
    for (source_dir, source_success) in &source_results {
        if !source_success {
            continue;
        }
        let action = evaluate_cursor(*source_success, llm_configured, report_success);
        if matches!(action, CursorAction::Advance) {
            advance_cursor(source_dir, run_id, run_started_at)?;
        }
    }

    println!("Run complete. {} items collected.", all_events.len());

    if !overall_collection_success {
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
) -> Result<ExitCode, WatcherError> {
    let since_date = timewindow::parse_date(since_str)?;
    let days = timewindow::backfill_days(since_date, tz)?;

    let llm_client = if llm_configured {
        Some(llm::LlmClient::new(global_config_llm()?)?)
    } else {
        None
    };

    let mut total_items = 0usize;

    for day in &days {
        let date_str = day.format("%Y-%m-%d").to_string();
        let (window_start, window_end) = timewindow::day_window(*day, tz)?;
        let mut day_events: Vec<crate::models::NormalizedEvent> = Vec::new();

        for entry in fs::read_dir(sources_dir).map_err(|e| WatcherError::Config(format!("Failed to read sources dir: {}", e)))? {
            let entry = entry.map_err(|e| WatcherError::Config(format!("Failed to read dir entry: {}", e)))?;
            if !entry.file_type().map_err(|e| WatcherError::Config(format!("Failed to get file type: {}", e)))?.is_dir() {
                continue;
            }
            let source_dir = entry.path();
            let source_config = match config::read_source_config(&source_dir) {
                Ok(c) => c,
                Err(_) => continue,
            };

            match collector
                .collect(&source_config.owner, &source_config.repo, window_start, window_end, None)
                .await
            {
                Ok(result) => {
                    collector.save_raw(&source_dir, &date_str, &result.raw_issues, &result.raw_prs)?;
                    collector.save_delta_log(&source_dir, &date_str, &result.events)?;
                    day_events.extend(result.events);
                }
                Err(e) => {
                    eprintln!("Backfill warning for {} on {}: {}", source_config.name, date_str, e);
                }
            }
        }

        total_items += day_events.len();

        if let Some(ref client) = llm_client {
            if !day_events.is_empty() {
                match write_backfill_report(project_path, &date_str, run_id, &day_events, client, &project_config.topics).await {
                    Ok(()) => println!("Backfill report appended: reports/{}.md", date_str),
                    Err(e) => eprintln!("Backfill report failed for {}: {}", date_str, e),
                }
            }
        }
    }

    println!("Backfill complete. {} items collected across {} day(s).", total_items, days.len());
    Ok(ExitCode::Success)
}

fn global_config_llm() -> Result<crate::models::LlmConfig, WatcherError> {
    let config = read_global_config()?;
    config.llm.ok_or_else(|| WatcherError::Config("LLM not configured.".to_string()))
}

async fn cmd_doctor(project_path: Option<&Path>) -> Result<ExitCode, WatcherError> {
    doctor::run_doctor(project_path).await
}
