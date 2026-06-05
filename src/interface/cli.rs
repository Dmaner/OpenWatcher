use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "watcher",
    version = "0.1.0",
    about = "Open-source project intelligence CLI"
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
pub enum Command {
    /// Initialize a new watcher project
    Init {
        /// Project name or path
        name: String,
    },

    /// Manage global configuration
    Config {
        #[command(subcommand)]
        action: ConfigAction,
    },

    /// Manage project sources
    Source {
        #[command(subcommand)]
        action: SourceAction,
    },

    /// Run collection and report generation
    Run {
        /// Project path (defaults to current directory)
        #[arg(default_value = ".")]
        project_path: PathBuf,

        /// Backfill from a specific date (YYYY-MM-DD)
        #[arg(long)]
        since: Option<String>,

        /// Collect a relative time range ending now (examples: 30m, 12h, 2d, 1w)
        #[arg(long, value_name = "DURATION")]
        time: Option<String>,

        /// Clear today's local data and reset cursors to today's start before running
        #[arg(long)]
        reset_today: bool,

        /// Append a Chinese translation to the generated report
        #[arg(long)]
        zh: bool,

        /// Notify the generated report through a provider (currently: feishu)
        #[arg(long, value_name = "PROVIDER")]
        noti: Option<String>,

        /// Keep the process running and execute normal runs on a cron schedule
        #[arg(long, value_name = "EXPR")]
        cron: Option<String>,
    },

    /// Validate configuration and connectivity
    Doctor {
        /// Project path (defaults to current directory)
        #[arg(default_value = ".")]
        project_path: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
pub enum ConfigAction {
    /// Set a configuration value
    Set {
        #[command(subcommand)]
        target: ConfigTarget,
    },
    /// Get a configuration value
    Get {
        /// Configuration key
        key: String,
    },
}

#[derive(Subcommand)]
pub enum ConfigTarget {
    /// Set GitHub token
    GithubToken { token: String },
    /// Set LLM provider configuration
    Llm {
        #[arg(long)]
        provider: String,
        #[arg(long)]
        base_url: String,
        #[arg(long)]
        api_key: String,
        #[arg(long)]
        model: String,
    },
    /// Set Feishu notification configuration
    Feishu {
        #[arg(long)]
        chat_id: Option<String>,
        #[arg(long)]
        user_id: Option<String>,
        #[arg(long = "as", default_value = "bot")]
        as_identity: String,
    },
}

#[derive(Subcommand)]
pub enum SourceAction {
    /// Add a GitHub source
    Add {
        /// GitHub repository URL
        url: String,
    },
    /// List all sources
    List,
    /// Remove a source
    Remove {
        /// Source ID to remove
        source_id: String,
        /// Skip confirmation prompt
        #[arg(long)]
        yes: bool,
    },
}
