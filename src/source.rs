use anyhow::{Context, Result};
use std::fs;
use std::path::Path;

use crate::config::{read_source_config, write_source_config};
use crate::github;
use crate::models::SourceConfig;

pub fn generate_source_id(owner: &str, repo: &str) -> String {
    slug::slugify(format!("{}-{}", owner, repo))
}

pub fn add_source(project_path: &Path, github_url: &str) -> Result<()> {
    let (owner, repo) = github::extract_owner_repo(github_url)?;
    let source_id = generate_source_id(&owner, &repo);
    let source_dir = project_path.join("sources").join(&source_id);

    if source_dir.exists() {
        return Err(anyhow::anyhow!(
            "Source '{}' already exists. Remove it first if you want to re-add.",
            source_id
        ));
    }

    let config = SourceConfig {
        name: format!("{}/{}", owner, repo),
        source_type: "github".to_string(),
        url: github::canonical_url(&owner, &repo),
        owner,
        repo,
    };

    write_source_config(&source_dir, &config)?;
    println!("Added source: {} ({})", source_id, config.url);
    Ok(())
}

pub fn list_sources(project_path: &Path) -> Result<()> {
    let sources_dir = project_path.join("sources");
    if !sources_dir.exists() {
        println!("No sources configured.");
        return Ok(());
    }

    let entries = fs::read_dir(&sources_dir)
        .with_context(|| format!("Failed to read sources directory: {}", sources_dir.display()))?;

    println!("Sources:");
    for entry in entries {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            let source_id = entry.file_name().to_string_lossy().to_string();
            match read_source_config(&entry.path()) {
                Ok(config) => {
                    let has_state = entry.path().join("state.toml").exists();
                    let status = if has_state { "has been run" } else { "not yet run" };
                    println!("  {} - {} ({})", source_id, config.url, status);
                }
                Err(_) => {
                    println!("  {} - [invalid config]", source_id);
                }
            }
        }
    }
    Ok(())
}

pub fn remove_source(project_path: &Path, source_id: &str, confirm: bool) -> Result<()> {
    let source_dir = project_path.join("sources").join(source_id);

    if !source_dir.exists() {
        return Err(anyhow::anyhow!("Source '{}' not found.", source_id));
    }

    if !confirm {
        println!("This will remove source '{}' and all its data. Use --yes to confirm.", source_id);
        return Ok(());
    }

    fs::remove_dir_all(&source_dir)
        .with_context(|| format!("Failed to remove source: {}", source_dir.display()))?;
    println!("Removed source: {}", source_id);
    Ok(())
}
