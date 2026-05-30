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

use anyhow::{Context, Result};
use clap::Parser;
use std::fs;
use std::path::Path;
use std::process;

use crate::cli::{Cli, Command, ConfigAction, ConfigTarget, SourceAction};
use crate::collector::Collector;
use crate::config::{read_global_config, read_project_config, redact_secret, write_global_config, write_project_config};
use crate::cursor::advance_cursor;
use crate::github::GitHubClient;
use crate::lock::LockFile;
use crate::models::{ExitCode, GlobalConfig, LlmConfig, ProjectConfig};
use crate::report::generate_report;
use crate::source::{add_source, list_sources, remove_source};

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    let result = run_command(cli).await;
    match result {
        Ok(code) => process::exit(i32::from(code)),
        Err(e) => {
            eprintln!("Error: {:#}", e);
            process::exit(i32::from(ExitCode::UsageError));
        }
    }
}

async fn run_command(cli: Cli) -> Result<ExitCode> {
    match cli.command {
        Command::Init { name } => cmd_init(&name),
        Command::Config { action } => cmd_config(action).await,
        Command::Source { action } => cmd_source(action),
        Command::Run { project_path, since } => cmd_run(&project_path, since.as_deref()).await,
        Command::Doctor { project_path } => cmd_doctor(project_path.as_deref()).await,
    }
}

fn cmd_init(name: &str) -> Result<ExitCode> {
    if name.is_empty() {
        return Err(anyhow::anyhow!("Project name cannot be empty."));
    }

    let project_path = Path::new(name);
    let file_name = project_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(name);

    if file_name.is_empty() || file_name == "." || file_name == ".." {
        return Err(anyhow::anyhow!("Invalid project name."));
    }
    if file_name.contains("..") || file_name.contains('\\') {
        return Err(anyhow::anyhow!("Project name contains invalid characters."));
    }
    if project_path.exists() {
        return Err(anyhow::anyhow!(
            "Directory '{}' already exists. Choose a different name.",
            name
        ));
    }

    fs::create_dir_all(project_path.join("sources"))?;
    fs::create_dir_all(project_path.join("reports"))?;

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

async fn cmd_config(action: ConfigAction) -> Result<ExitCode> {
    match action {
        ConfigAction::Set { target } => {
            let mut config = read_global_config().unwrap_or(GlobalConfig {
                github_token: None,
                huggingface_token: None,
                llm: None,
            });

            match target {
                ConfigTarget::GithubToken { token } => {
                    config.github_token = Some(token);
                }
                ConfigTarget::Llm {
                    provider,
                    base_url,
                    api_key,
                    model,
                } => {
                    config.llm = Some(LlmConfig {
                        provider,
                        base_url,
                        api_key,
                        model,
                    });
                }
            }
            write_global_config(&config)?;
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

fn cmd_source(action: SourceAction) -> Result<ExitCode> {
    let project_path = Path::new(".");
    match action {
        SourceAction::Add { url } => {
            if !project_path.join("watcher.toml").exists() {
                return Err(anyhow::anyhow!(
                    "Not in a watcher project directory. Run 'watcher init' first."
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
                return Err(anyhow::anyhow!(
                    "Not in a watcher project directory. Run 'watcher init' first."
                ));
            }
            remove_source(project_path, &source_id, yes)?;
        }
    }
    Ok(ExitCode::Success)
}

async fn cmd_run(project_path: &Path, since: Option<&str>) -> Result<ExitCode> {
    if !project_path.join("watcher.toml").exists() {
        return Err(anyhow::anyhow!(
            "Not a watcher project. Run 'watcher init' first."
        ));
    }

    let _lock = match LockFile::acquire(project_path) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("{}", e);
            return Ok(ExitCode::Success);
        }
    };

    let project_config = read_project_config(project_path)?;
    let tz = timewindow::resolve_timezone(&project_config.timezone)?;
    let run_started_at = chrono::Utc::now();
    let run_id = uuid::Uuid::new_v4().to_string();
    let is_backfill = since.is_some();

    let global_config = read_global_config()?;
    let llm_configured = global_config.llm.is_some();

    let token = std::env::var("WATCHER_GITHUB_TOKEN")
        .ok()
        .or_else(|| global_config.github_token.clone())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "GitHub token not configured. Run 'watcher config set github-token <token>' or set WATCHER_GITHUB_TOKEN env var."
            )
        })?;

    let client = GitHubClient::new(token)
        .map_err(|e| anyhow::anyhow!("Failed to create GitHub client: {}", e))?;
    let collector = Collector::new(client);

    let sources_dir = project_path.join("sources");
    if !sources_dir.exists() {
        println!("No sources configured. Add one with 'watcher source add <github-url>'.");
        return Ok(ExitCode::Success);
    }

    let mut overall_collection_success = true;
    let mut total_items = 0usize;

    for entry in fs::read_dir(&sources_dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let source_dir = entry.path();
        let source_config = match config::read_source_config(&source_dir) {
            Ok(c) => c,
            Err(_) => continue,
        };

        let (window_start, window_end) = if is_backfill {
            let since_date = timewindow::parse_date(since.unwrap())?;
            timewindow::backfill_window(since_date, tz)?
        } else {
            match crate::config::read_source_state(&source_dir)? {
                None => timewindow::bootstrap_window(tz, run_started_at)?,
                Some(state) => {
                    let last = chrono::DateTime::parse_from_rfc3339(&state.last_successful_run_at)
                        .context("Failed to parse last_successful_run_at")?
                        .with_timezone(&chrono::Utc);
                    timewindow::incremental_window(last, run_started_at)?
                }
            }
        };

        let date_str = timewindow::date_str_for(run_started_at, tz);

        match collector
            .collect_issues(
                &source_config.owner,
                &source_config.repo,
                window_start,
                window_end,
                None,
            )
            .await
        {
            Ok((events, _)) => {
                collector.save_raw(&source_dir, &date_str, &events)?;
                collector.save_delta_log(&source_dir, &date_str, &events)?;
                total_items += events.len();
            }
            Err(e) => {
                eprintln!("Failed to collect issues for {}: {}", source_config.name, e);
                overall_collection_success = false;
            }
        }

        match collector
            .collect_prs(
                &source_config.owner,
                &source_config.repo,
                window_start,
                window_end,
                None,
            )
            .await
        {
            Ok((events, _)) => {
                collector.save_raw(&source_dir, &date_str, &events)?;
                collector.save_delta_log(&source_dir, &date_str, &events)?;
                total_items += events.len();
            }
            Err(e) => {
                eprintln!("Failed to collect PRs for {}: {}", source_config.name, e);
                overall_collection_success = false;
            }
        }

        if !is_backfill {
            if !overall_collection_success {
                continue;
            }
            if !llm_configured {
                advance_cursor(&source_dir, &run_id)?;
            }
        }
    }

    let mut report_success = false;
    if llm_configured {
        let llm_config = global_config.llm.as_ref().unwrap();
        let llm_client = llm::LlmClient::new(llm_config.clone())?;
        let date_str = timewindow::date_str_for(run_started_at, tz);

        match generate_report(
            project_path,
            &date_str,
            &llm_client,
            &project_config.topics,
            if is_backfill { Some(run_id.as_str()) } else { None },
        )
        .await
        {
            Ok(()) => {
                println!("Report generated: reports/{}.md", date_str);
                report_success = true;
            }
            Err(e) => {
                eprintln!("Failed to generate report: {}", e);
            }
        }

        if !is_backfill && overall_collection_success {
            for entry in fs::read_dir(&sources_dir)? {
                let entry = entry?;
                if !entry.file_type()?.is_dir() {
                    continue;
                }
                if report_success {
                    advance_cursor(&entry.path(), &run_id)?;
                }
            }
        }
    } else if !llm_configured {
        eprintln!("LLM not configured — reports disabled. Run 'watcher config set llm ...' to enable.");
    }

    println!(
        "Run complete. {} items collected across sources.",
        total_items
    );

    if !overall_collection_success {
        Ok(ExitCode::NetworkError)
    } else if llm_configured && !report_success {
        Ok(ExitCode::PartialSuccess)
    } else {
        Ok(ExitCode::Success)
    }
}

async fn cmd_doctor(project_path: Option<&Path>) -> Result<ExitCode> {
    doctor::run_doctor(project_path).await
}
