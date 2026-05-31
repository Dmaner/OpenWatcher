use std::fs;
use std::path::Path;

use crate::config::{global_config_path, read_global_config, read_project_config};
use crate::data::github::GitHubClient;
use crate::models::{ExitCode, WatcherError};

pub async fn run_doctor(project_path: Option<&Path>) -> Result<ExitCode, WatcherError> {
    let mut issues = Vec::new();
    let mut warnings = Vec::new();

    let config_path = global_config_path();
    match read_global_config() {
        Ok(config) => {
            log::info!("[OK] Global config: {}", config_path.display());

            let has_env_token = std::env::var("WATCHER_GITHUB_TOKEN").is_ok();
            let has_file_token = config.github_token.is_some();

            if has_env_token {
                log::info!("  GitHub token: [set via WATCHER_GITHUB_TOKEN env var]");
            } else if has_file_token {
                log::info!("  GitHub token: [set]");
            } else {
                issues.push("GitHub token not configured. Run 'watcher config set github-token <token>' or set WATCHER_GITHUB_TOKEN env var.".to_string());
            }

            match &config.llm {
                Some(llm) => {
                    let has_env_key = std::env::var("WATCHER_LLM_API_KEY").is_ok();
                    let key_status = if has_env_key {
                        "[set via env]"
                    } else {
                        "[set]"
                    };
                    log::info!(
                        "  LLM: configured (provider: {}, model: {}, api_key: {})",
                        llm.provider,
                        llm.model,
                        key_status
                    );
                }
                None => {
                    warnings.push("LLM not configured (reports disabled). Run 'watcher config set llm ...' to enable.".to_string());
                }
            }
        }
        Err(e) => {
            if config_path.exists() {
                issues.push(format!("Global config parse error: {}", e));
            } else {
                log::info!(
                    "[INFO] Global config not found at {}. Run 'watcher config set' to create it.",
                    config_path.display()
                );
            }
        }
    }

    if let Some(proj_path) = project_path {
        let watcher_toml = proj_path.join("watcher.toml");
        match read_project_config(proj_path) {
            Ok(config) => {
                log::info!("[OK] Project config: {}", watcher_toml.display());
                log::info!("  Name: {}", config.name);
                log::info!("  Timezone: {}", config.timezone);

                let sources_dir = proj_path.join("sources");
                if sources_dir.exists() {
                    let has_token = std::env::var("WATCHER_GITHUB_TOKEN").is_ok()
                        || read_global_config()
                            .map(|c| c.github_token.is_some())
                            .unwrap_or(false);

                    if has_token {
                        let token = std::env::var("WATCHER_GITHUB_TOKEN")
                            .ok()
                            .or_else(|| read_global_config().ok().and_then(|c| c.github_token))
                            .unwrap_or_default();
                        let client = GitHubClient::new(token)?;
                        for entry in fs::read_dir(&sources_dir).map_err(|e| {
                            WatcherError::Config(format!("Failed to read sources dir: {}", e))
                        })? {
                            let entry = entry.map_err(|e| {
                                WatcherError::Config(format!("Failed to read dir entry: {}", e))
                            })?;
                            if entry
                                .file_type()
                                .map_err(|e| {
                                    WatcherError::Config(format!("Failed to get file type: {}", e))
                                })?
                                .is_dir()
                            {
                                let source_id = entry.file_name().to_string_lossy().to_string();
                                match crate::config::read_source_config(&entry.path()) {
                                    Ok(source_config) => {
                                        match client
                                            .get_repo(&source_config.owner, &source_config.repo)
                                            .await
                                        {
                                            Ok(resp) if resp.status().is_success() => {
                                                log::info!("  Source {}: accessible", source_id);
                                            }
                                            Ok(resp) => {
                                                warnings.push(format!(
                                                    "Source {}: unreachable (HTTP {})",
                                                    source_id,
                                                    resp.status()
                                                ));
                                            }
                                            Err(e) => {
                                                warnings.push(format!(
                                                    "Source {}: error checking - {}",
                                                    source_id, e
                                                ));
                                            }
                                        }
                                    }
                                    Err(_) => {
                                        warnings
                                            .push(format!("Source {}: invalid config", source_id));
                                    }
                                }
                            }
                        }
                    } else {
                        warnings
                            .push("Cannot check sources: no GitHub token configured.".to_string());
                    }
                } else {
                    log::info!("  Sources: none configured");
                }

                // Check sources/ writability
                match fs::create_dir_all(&sources_dir) {
                    Ok(_) => {
                        log::info!("[OK] Sources directory writable: {}", sources_dir.display())
                    }
                    Err(_) => issues.push(format!(
                        "Sources directory not writable: {}",
                        sources_dir.display()
                    )),
                }

                // Check reports/ writability
                let reports_dir = proj_path.join("reports");
                match fs::create_dir_all(&reports_dir) {
                    Ok(_) => {
                        log::info!("[OK] Reports directory writable: {}", reports_dir.display())
                    }
                    Err(_) => issues.push(format!(
                        "Reports directory not writable: {}",
                        reports_dir.display()
                    )),
                }
            }
            Err(e) => {
                issues.push(format!("Project config error: {}", e));
            }
        }
    }

    for w in &warnings {
        log::warn!("[WARN] {}", w);
    }

    if !issues.is_empty() {
        for issue in &issues {
            log::error!("[FAIL] {}", issue);
        }
        Ok(ExitCode::ConfigError)
    } else {
        if !warnings.is_empty() {
            log::info!(
                "\nDoctor found {} warning(s) but no blocking issues.",
                warnings.len()
            );
        } else {
            log::info!("\nAll checks passed.");
        }
        Ok(ExitCode::Success)
    }
}
