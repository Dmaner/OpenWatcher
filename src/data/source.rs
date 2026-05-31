use std::fs;
use std::path::Path;

use crate::config::{read_source_config, write_source_config};
use crate::data::github;
use crate::models::{SourceConfig, WatcherError};

pub fn generate_source_id(owner: &str, repo: &str) -> String {
    slug::slugify(format!("{}-{}", owner, repo))
}

pub fn add_source(project_path: &Path, github_url: &str) -> Result<(), WatcherError> {
    let (owner, repo) = github::extract_owner_repo(github_url)?;
    let source_id = generate_source_id(&owner, &repo);
    let source_dir = project_path.join("sources").join(&source_id);

    if source_dir.exists() {
        return Err(WatcherError::Usage(format!(
            "Source '{}' already exists. Remove it first with 'watcher source remove {} --yes' if you want to re-add.",
            source_id, source_id
        )));
    }

    let config = SourceConfig {
        name: format!("{}/{}", owner, repo),
        source_type: "github".to_string(),
        url: github::canonical_url(&owner, &repo),
        owner,
        repo,
    };

    write_source_config(&source_dir, &config)?;
    log::info!("Added source: {} ({})", source_id, config.url);
    Ok(())
}

pub fn list_sources(project_path: &Path) -> Result<(), WatcherError> {
    let sources_dir = project_path.join("sources");
    if !sources_dir.exists() {
        log::info!("No sources configured.");
        return Ok(());
    }

    let entries = fs::read_dir(&sources_dir)
        .map_err(|e| WatcherError::Config(format!("Failed to read sources directory: {}", e)))?;

    log::info!("Sources:");
    for entry in entries {
        let entry =
            entry.map_err(|e| WatcherError::Config(format!("Failed to read dir entry: {}", e)))?;
        if entry
            .file_type()
            .map_err(|e| WatcherError::Config(format!("Failed to get file type: {}", e)))?
            .is_dir()
        {
            let source_id = entry.file_name().to_string_lossy().to_string();
            match read_source_config(&entry.path()) {
                Ok(config) => {
                    let has_state = entry.path().join("state.toml").exists();
                    let status = if has_state {
                        "has been run"
                    } else {
                        "not yet run"
                    };
                    log::info!("  {} - {} ({})", source_id, config.url, status);
                }
                Err(_) => {
                    log::info!("  {} - [invalid config]", source_id);
                }
            }
        }
    }
    Ok(())
}

pub fn remove_source(
    project_path: &Path,
    source_id: &str,
    confirm: bool,
) -> Result<(), WatcherError> {
    let source_dir = project_path.join("sources").join(source_id);

    if !source_dir.exists() {
        return Err(WatcherError::Usage(format!(
            "Source '{}' not found.",
            source_id
        )));
    }

    if !confirm {
        log::info!(
            "This will remove source '{}' and all its data. Use --yes to confirm.",
            source_id
        );
        return Ok(());
    }

    fs::remove_dir_all(&source_dir)
        .map_err(|e| WatcherError::Config(format!("Failed to remove source directory: {}", e)))?;
    log::info!("Removed source: {}", source_id);
    Ok(())
}
