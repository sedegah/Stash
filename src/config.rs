use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CookieBrowser {
    None,
    Chrome,
    Edge,
    Firefox,
    Brave,
}

impl CookieBrowser {
    pub const ALL: [CookieBrowser; 5] = [
        CookieBrowser::None,
        CookieBrowser::Chrome,
        CookieBrowser::Edge,
        CookieBrowser::Firefox,
        CookieBrowser::Brave,
    ];

    pub fn label(self) -> &'static str {
        match self {
            CookieBrowser::None => "Off (public videos)",
            CookieBrowser::Chrome => "Chrome",
            CookieBrowser::Edge => "Edge",
            CookieBrowser::Firefox => "Firefox",
            CookieBrowser::Brave => "Brave",
        }
    }

    pub fn yt_dlp_arg(self) -> Option<&'static str> {
        match self {
            CookieBrowser::None => None,
            CookieBrowser::Chrome => Some("chrome"),
            CookieBrowser::Edge => Some("edge"),
            CookieBrowser::Firefox => Some("firefox"),
            CookieBrowser::Brave => Some("brave"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaFormat {
    Mp41080p,
    Mp4720p,
    Mp3Audio,
}

impl MediaFormat {
    pub const ALL: [MediaFormat; 3] = [
        MediaFormat::Mp41080p,
        MediaFormat::Mp4720p,
        MediaFormat::Mp3Audio,
    ];

    pub fn label(self) -> &'static str {
        match self {
            MediaFormat::Mp41080p => "MP4 1080p",
            MediaFormat::Mp4720p => "MP4 720p",
            MediaFormat::Mp3Audio => "MP3 audio",
        }
    }

    pub fn short_title(self) -> &'static str {
        match self {
            MediaFormat::Mp41080p => "1080p",
            MediaFormat::Mp4720p => "720p",
            MediaFormat::Mp3Audio => "MP3",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            MediaFormat::Mp41080p => "MP4 video",
            MediaFormat::Mp4720p => "MP4, smaller",
            MediaFormat::Mp3Audio => "Audio only",
        }
    }

    pub fn is_audio(self) -> bool {
        matches!(self, MediaFormat::Mp3Audio)
    }

    pub fn yt_dlp_format(self) -> &'static str {
        match self {
            MediaFormat::Mp41080p => {
                "bestvideo[height<=1080][ext=mp4]+bestaudio[ext=m4a]/bestvideo[height<=1080]+bestaudio/best[height<=1080]/best"
            }
            MediaFormat::Mp4720p => {
                "bestvideo[height<=720][ext=mp4]+bestaudio[ext=m4a]/bestvideo[height<=720]+bestaudio/best[height<=720]/best"
            }
            MediaFormat::Mp3Audio => "bestaudio/best",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub save_folder: String,
    pub notify_when_done: bool,
    pub default_format: MediaFormat,
    pub cookie_browser: CookieBrowser,
    pub yt_dlp_path: String,
    pub onboarded: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            save_folder: default_save_folder().to_string_lossy().into_owned(),
            notify_when_done: true,
            default_format: MediaFormat::Mp41080p,
            cookie_browser: CookieBrowser::None,
            yt_dlp_path: String::new(),
            onboarded: false,
        }
    }
}

impl AppConfig {
    pub fn config_dir() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("stash"))
    }

    pub fn config_path() -> Option<PathBuf> {
        Self::config_dir().map(|d| d.join("config.json"))
    }

    pub fn library_path() -> Option<PathBuf> {
        Self::config_dir().map(|d| d.join("library.json"))
    }

    pub fn load() -> Self {
        let Some(path) = Self::config_path() else {
            return Self::default();
        };
        match fs::read_to_string(path) {
            Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let path =
            Self::config_path().ok_or_else(|| "Unable to locate config directory".to_string())?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Failed to create config dir: {e}"))?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| format!("Failed to serialize config: {e}"))?;
        fs::write(path, json).map_err(|e| format!("Failed to write config: {e}"))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LibraryEntry {
    pub id: u64,
    pub title: String,
    pub url: String,
    pub format: MediaFormat,
    pub save_folder: String,
}

pub fn load_library() -> Vec<LibraryEntry> {
    let Some(path) = AppConfig::library_path() else {
        return Vec::new();
    };
    match fs::read_to_string(path) {
        Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
        Err(_) => Vec::new(),
    }
}

pub fn save_library(entries: &[LibraryEntry]) {
    let Some(path) = AppConfig::library_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(entries) {
        let _ = fs::write(path, json);
    }
}

pub fn default_save_folder() -> PathBuf {
    if let Some(vids) = dirs::video_dir() {
        return vids.join("Stash");
    }
    if let Some(dl) = dirs::download_dir() {
        return dl.join("Stash");
    }
    if let Some(home) = dirs::home_dir() {
        return home.join("Videos").join("Stash");
    }
    PathBuf::from("Videos").join("Stash")
}
