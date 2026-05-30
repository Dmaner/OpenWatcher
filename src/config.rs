use anyhow::{Context, Result};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::models::{GlobalConfig, ProjectConfig, SourceConfig, SourceState};

pub fn global_config_dir() -> PathBuf {
    dirs_home().join(".watcher")
}

pub fn global_config_path() -> PathBuf {
    global_config_dir().join("config.toml")
}

fn dirs_home() -> PathBuf {
    std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."))
}

pub fn read_global_config() -> Result<GlobalConfig> {
    let path = global_config_path();
    if !path.exists() {
        return Ok(GlobalConfig {
            github_token: None,
            huggingface_token: None,
            llm: None,
        });
    }
    let content = fs::read_to_string(&path)
        .with_context(|| format!("Failed to read global config: {}", path.display()))?;
    let config: GlobalConfig = toml::from_str(&content)
        .with_context(|| format!("Failed to parse global config: {}", path.display()))?;
    Ok(config)
}

pub fn write_global_config(config: &GlobalConfig) -> Result<()> {
    let dir = global_config_dir();
    fs::create_dir_all(&dir)
        .with_context(|| format!("Failed to create config directory: {}", dir.display()))?;
    let path = global_config_path();
    let content = toml::to_string_pretty(config).context("Failed to serialize global config")?;
    atomic_write(&path, &content)?;
    set_file_permissions(&path)?;
    Ok(())
}

pub fn read_project_config(project_path: &Path) -> Result<ProjectConfig> {
    let path = project_path.join("watcher.toml");
    let content = fs::read_to_string(&path)
        .with_context(|| format!("Failed to read project config: {}", path.display()))?;
    let config: ProjectConfig = toml::from_str(&content)
        .with_context(|| format!("Failed to parse project config: {}", path.display()))?;
    Ok(config)
}

pub fn write_project_config(project_path: &Path, config: &ProjectConfig) -> Result<()> {
    let path = project_path.join("watcher.toml");
    let content = toml::to_string_pretty(config).context("Failed to serialize project config")?;
    atomic_write(&path, &content)?;
    Ok(())
}

pub fn read_source_config(source_dir: &Path) -> Result<SourceConfig> {
    let path = source_dir.join("config.toml");
    let content = fs::read_to_string(&path)
        .with_context(|| format!("Failed to read source config: {}", path.display()))?;
    toml::from_str(&content).with_context(|| format!("Failed to parse source config: {}", path.display()))
}

pub fn write_source_config(source_dir: &Path, config: &SourceConfig) -> Result<()> {
    fs::create_dir_all(source_dir)
        .with_context(|| format!("Failed to create source directory: {}", source_dir.display()))?;
    let path = source_dir.join("config.toml");
    let content = toml::to_string_pretty(config).context("Failed to serialize source config")?;
    atomic_write(&path, &content)?;
    Ok(())
}

pub fn read_source_state(source_dir: &Path) -> Result<Option<SourceState>> {
    let path = source_dir.join("state.toml");
    if !path.exists() {
        return Ok(None);
    }
    let content = fs::read_to_string(&path)
        .with_context(|| format!("Failed to read source state: {}", path.display()))?;
    let state: SourceState = toml::from_str(&content)
        .with_context(|| format!("Failed to parse source state: {}", path.display()))?;
    Ok(Some(state))
}

pub fn write_source_state(source_dir: &Path, state: &SourceState) -> Result<()> {
    let path = source_dir.join("state.toml");
    let content = toml::to_string_pretty(state).context("Failed to serialize source state")?;
    atomic_write(&path, &content)?;
    Ok(())
}

pub fn atomic_write(path: &Path, content: &str) -> Result<()> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let temp_path = dir.join(format!(
        ".{}.tmp",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("temp")
    ));
    let mut file = fs::File::create(&temp_path)
        .with_context(|| format!("Failed to create temp file: {}", temp_path.display()))?;
    file.write_all(content.as_bytes())
        .with_context(|| format!("Failed to write temp file: {}", temp_path.display()))?;
    file.flush()
        .with_context(|| format!("Failed to flush temp file: {}", temp_path.display()))?;
    fs::rename(&temp_path, path)
        .with_context(|| format!("Failed to rename {} to {}", temp_path.display(), path.display()))?;
    Ok(())
}

#[cfg(unix)]
fn set_file_permissions(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = fs::metadata(path)?.permissions();
    perms.set_mode(0o600);
    fs::set_permissions(path, perms)?;
    Ok(())
}

#[cfg(not(unix))]
fn set_file_permissions(_path: &Path) -> Result<()> {
    Ok(())
}

pub fn get_config_value(config: &GlobalConfig, key: &str) -> Option<String> {
    match key {
        "github_token" => {
            let token = std::env::var("WATCHER_GITHUB_TOKEN").ok();
            token.or_else(|| config.github_token.clone())
        }
        "llm.api_key" => {
            let key = std::env::var("WATCHER_LLM_API_KEY").ok();
            key.or_else(|| config.llm.as_ref().map(|l| l.api_key.clone()))
        }
        "llm.base_url" => config.llm.as_ref().map(|l| l.base_url.clone()),
        "llm.model" => config.llm.as_ref().map(|l| l.model.clone()),
        "llm.provider" => config.llm.as_ref().map(|l| l.provider.clone()),
        _ => None,
    }
}

pub fn redact_secret(value: &Option<String>) -> String {
    match value {
        Some(_) => "[set]".to_string(),
        None => "[not set]".to_string(),
    }
}
