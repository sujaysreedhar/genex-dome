//! Per-user console preferences. These describe the operator's habits, not a
//! show, so they live outside session files and never block startup.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const RECENT_LIMIT: usize = 8;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// Most recent first.
    pub recent_sessions: Vec<PathBuf>,
    /// Inspector panel that was open last.
    pub panel: Option<String>,
    /// Show time remaining instead of total duration beside the timeline.
    pub show_remaining: bool,
}
impl Prefs {
    /// `%APPDATA%\GenexDome` on Windows, the XDG config directory elsewhere.
    pub fn default_path() -> Option<PathBuf> {
        let base = if cfg!(windows) {
            std::env::var_os("APPDATA").map(PathBuf::from)
        } else {
            std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .or_else(|| {
                    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config"))
                })
        }?;
        Some(base.join("GenexDome").join("prefs.json"))
    }
    /// A missing or damaged file yields defaults: preferences are never worth an error.
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let staged = path.with_extension("json.tmp");
        std::fs::write(&staged, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(&staged, path)?;
        Ok(())
    }
    /// Move `path` to the front of the recent list, without duplicates.
    pub fn remember(&mut self, path: &Path) {
        // `absolute` rather than `canonicalize`: no `\\?\` prefix in menus on Windows.
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        self.recent_sessions
            .retain(|known| !same_file(known, &path));
        self.recent_sessions.insert(0, path);
        self.recent_sessions.truncate(RECENT_LIMIT);
    }
    pub fn forget(&mut self, path: &Path) {
        self.recent_sessions.retain(|known| !same_file(known, path));
    }
}
fn same_file(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
    } else {
        a == b
    }
}
