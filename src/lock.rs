use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::models::WatcherError;

static SHUTDOWN_FLAG: AtomicBool = AtomicBool::new(false);

pub fn shutdown_requested() -> bool {
    SHUTDOWN_FLAG.load(Ordering::SeqCst)
}

pub fn setup_signal_handler() {
    let _running = Arc::new(AtomicBool::new(false));

    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut sigint = signal(SignalKind::interrupt()).expect("Failed to set up SIGINT handler");
        let mut sigterm = signal(SignalKind::terminate()).expect("Failed to set up SIGTERM handler");

        tokio::spawn(async move {
            tokio::select! {
                _ = sigint.recv() => {
                    SHUTDOWN_FLAG.store(true, Ordering::SeqCst);
                }
                _ = sigterm.recv() => {
                    SHUTDOWN_FLAG.store(true, Ordering::SeqCst);
                }
            }
        });
    }

    #[cfg(not(unix))]
    {
        tokio::spawn(async move {
            tokio::signal::ctrl_c().await.ok();
            SHUTDOWN_FLAG.store(true, Ordering::SeqCst);
        });
    }
}

pub struct LockFile {
    path: std::path::PathBuf,
}

impl LockFile {
    pub fn acquire(project_path: &Path) -> Result<Self, WatcherError> {
        let lock_path = project_path.join(".watcher.lock");
        if lock_path.exists() {
            match fs::read_to_string(&lock_path) {
                Ok(content) => {
                    if let Ok(pid) = content.trim().parse::<u32>() {
                        if pid_alive(pid) {
                            return Err(WatcherError::Usage(
                                format!(
                                    "Another watcher run is in progress (PID: {}). \
                                     If you are sure no other run is active, delete {} and try again.",
                                    pid,
                                    lock_path.display()
                                )
                            ));
                        }
                    }
                }
                Err(_) => {}
            }
            fs::remove_file(&lock_path).ok();
        }

        let pid = std::process::id();
        fs::write(&lock_path, pid.to_string())
            .map_err(|e| WatcherError::Config(format!("Failed to create lock file: {}", e)))?;

        Ok(Self { path: lock_path })
    }

    pub fn release(&self) {
        fs::remove_file(&self.path).ok();
    }
}

impl Drop for LockFile {
    fn drop(&mut self) {
        self.release();
    }
}

#[cfg(unix)]
fn pid_alive(pid: u32) -> bool {
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

#[cfg(not(unix))]
fn pid_alive(_pid: u32) -> bool {
    true
}
