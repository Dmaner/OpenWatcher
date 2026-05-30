use anyhow::Result;
use std::fs;
use std::path::Path;

use crate::config::{global_config_dir, global_config_path, read_global_config, read_project_config};
use crate::github::GitHubClient;
use crate::models::ExitCode;

pub async fn run_doctor(project_path: Option<&Path>) -> Result<ExitCode> {
    let mut issues = Vec::new();
    let mut warnings = Vec::new();

    // Check global config
    let config_path = global_config_path();
    match read_global_config() {
        Ok(config) => {
            println!("[OK] Global config: {}", config_path.display());

            match &config.github_token {
                Some(_) => println!("  GitHub token: [set]"),
                None => {
                    let has_env = std::env::var("WATCHER_GITHUB_TOKEN").is_ok();
                    if has_env {
                        println!("  GitHub token: [set via WATCHER_GITHUB_TOKEN env var]");
                    } else {
                        issues.push("GitHub token not configured. Run 'watcher config set github-token <token>' or set WATCHER_GITHUB_TOKEN env var.".to_string());
                    }
                }
            }

            match &config.llm {
                Some(llm) => {
                    println!("  LLM: configured (provider: {}, model: {})", llm.provider, llm.model);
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
                println!("[INFO] Global config not found at {}. Run 'watcher config set' to create it.", config_path.display());
            }
        }
    }

    // Check global config dir writability
    let global_dir = global_config_dir();
    if !global_dir.exists() {
        match fs::create_dir_all(&global_dir) {
            Ok(_) => println!("[OK] Config directory created: {}", global_dir.display()),
            Err(_) => issues.push(format!("Cannot create config directory: {}", global_dir.display())),
        }
    }

    // Check project config
    if let Some(proj_path) = project_path {
        let watcher_toml = proj_path.join("watcher.toml");
        match read_project_config(proj_path) {
            Ok(config) => {
                println!("[OK] Project config: {}", watcher_toml.display());
                println!("  Name: {}", config.name);
                println!("  Timezone: {}", config.timezone);

                // Check sources
                let sources_dir = proj_path.join("sources");
                if sources_dir.exists() {
                    if let Some(token) = get_effective_token() {
                        let client = GitHubClient::new(token)?;
                        for entry in fs::read_dir(&sources_dir)? {
                            let entry = entry?;
                            if entry.file_type()?.is_dir() {
                                let source_id = entry.file_name().to_string_lossy().to_string();
                                match crate::config::read_source_config(&entry.path()) {
                                    Ok(source_config) => {
                                        match client.get_repo(&source_config.owner, &source_config.repo).await {
                                            Ok(resp) if resp.status().is_success() => {
                                                println!("  Source {}: accessible", source_id);
                                            }
                                            Ok(resp) => {
                                                warnings.push(format!(
                                                    "Source {}: unreachable (HTTP {})",
                                                    source_id,
                                                    resp.status()
                                                ));
                                            }
                                            Err(e) => {
                                                warnings.push(format!("Source {}: error checking - {}", source_id, e));
                                            }
                                        }
                                    }
                                    Err(_) => {
                                        warnings.push(format!("Source {}: invalid config", source_id));
                                    }
                                }
                            }
                        }
                    } else {
                        warnings.push("Cannot check sources: no GitHub token configured.".to_string());
                    }
                } else {
                    println!("  Sources: none configured");
                }

                // Check reports dir writability
                let reports_dir = proj_path.join("reports");
                match fs::create_dir_all(&reports_dir) {
                    Ok(_) => println!("[OK] Reports directory writable: {}", reports_dir.display()),
                    Err(_) => issues.push(format!("Reports directory not writable: {}", reports_dir.display())),
                }
            }
            Err(e) => {
                issues.push(format!("Project config error: {}", e));
            }
        }
    }

    // Print warnings
    for w in &warnings {
        println!("[WARN] {}", w);
    }

    // Determine exit code
    if !issues.is_empty() {
        for issue in &issues {
            println!("[FAIL] {}", issue);
        }
        Ok(ExitCode::ConfigError)
    } else {
        if !warnings.is_empty() {
            println!("\nDoctor found {} warning(s) but no blocking issues.", warnings.len());
        } else {
            println!("\nAll checks passed.");
        }
        Ok(ExitCode::Success)
    }
}

fn get_effective_token() -> Option<String> {
    std::env::var("WATCHER_GITHUB_TOKEN").ok().or_else(|| {
        read_global_config()
            .ok()
            .and_then(|c| c.github_token)
    })
}
