use crate::config::{CookieBrowser, MediaFormat};
use eframe::egui;
use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Duration;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone)]
pub struct PlaylistVideo {
    pub title: String,
    pub url: String,
    pub duration: String,
    pub selected: bool,
}

#[derive(Debug, Clone)]
pub enum MediaInfo {
    Video {
        url: String,
        title: String,
        duration: String,
    },
    Playlist {
        title: String,
        entries: Vec<PlaylistVideo>,
    },
}

#[derive(Debug, Clone)]
pub struct DownloadRequest {
    pub url: String,
    pub output_dir: String,
    pub format: MediaFormat,
    pub cookie_browser: CookieBrowser,
    pub yt_dlp_path: String,
}

#[derive(Debug, Clone)]
pub enum EngineEvent {
    Inspected {
        url: String,
        result: Result<MediaInfo, String>,
    },
    ItemProgress {
        id: u64,
        percent: f32,
        speed: String,
        eta: String,
    },
    ItemFinished {
        id: u64,
        result: Result<(), String>,
    },
    PlaylistItemStarted {
        batch_id: u64,
        index: usize,
    },
    PlaylistItemProgress {
        batch_id: u64,
        index: usize,
        percent: f32,
    },
    PlaylistItemFinished {
        batch_id: u64,
        index: usize,
        result: Result<(), String>,
    },
    PlaylistFinished {
        batch_id: u64,
        cancelled: bool,
    },
}

#[derive(Debug, Clone, Default)]
pub struct DependencyStatus {
    pub yt_dlp: Option<PathBuf>,
    pub ffmpeg: Option<PathBuf>,
}

pub fn check_dependencies(yt_dlp_override: &str) -> DependencyStatus {
    let yt_dlp = resolve_binary("yt-dlp", yt_dlp_override);
    let ffmpeg = which::which("ffmpeg").ok();
    DependencyStatus { yt_dlp, ffmpeg }
}

pub fn resolve_binary(default_name: &str, custom_path: &str) -> Option<PathBuf> {
    let trimmed = custom_path.trim();
    if !trimmed.is_empty() {
        let p = PathBuf::from(trimmed);
        if p.exists() {
            return Some(p);
        }
        return which::which(trimmed).ok();
    }
    which::which(default_name).ok()
}

pub fn build_args(req: &DownloadRequest) -> Vec<String> {
    let output_template = Path::new(&req.output_dir)
        .join("%(title)s.%(ext)s")
        .to_string_lossy()
        .into_owned();

    let mut args = vec![
        "--no-part".to_string(),
        "--no-playlist".to_string(),
        "--newline".to_string(),
        "--progress".to_string(),
        "--progress-template".to_string(),
        "download:%(progress._percent_str)s|%(progress._speed_str)s|%(progress._eta_str)s"
            .to_string(),
        "-o".to_string(),
        output_template,
    ];

    if let Some(browser) = req.cookie_browser.yt_dlp_arg() {
        args.push("--cookies-from-browser".to_string());
        args.push(browser.to_string());
    }

    if req.format.is_audio() {
        args.push("-x".to_string());
        args.push("--audio-format".to_string());
        args.push("mp3".to_string());
    } else {
        args.push("-f".to_string());
        args.push(req.format.yt_dlp_format().to_string());
        args.push("--merge-output-format".to_string());
        args.push("mp4".to_string());
    }

    args.push(req.url.trim().to_string());
    args
}

/// Probes a URL with `yt-dlp --dump-single-json --flat-playlist` to detect single video vs playlist.
/// Supports YouTube, Facebook (videos, Reels, fb.watch), and other yt-dlp sites.
pub fn spawn_inspect(
    url: String,
    cookie_browser: CookieBrowser,
    yt_dlp_path: String,
    tx: mpsc::Sender<EngineEvent>,
    ctx: egui::Context,
) {
    thread::spawn(move || {
        let send = |result: Result<MediaInfo, String>| {
            let _ = tx.send(EngineEvent::Inspected {
                url: url.clone(),
                result,
            });
            ctx.request_repaint();
        };

        let Some(bin) = resolve_binary("yt-dlp", &yt_dlp_path) else {
            send(Err(
                "yt-dlp was not found. Install yt-dlp or set its path in Settings.".to_string(),
            ));
            return;
        };

        let mut args = vec![
            "--dump-single-json".to_string(),
            "--flat-playlist".to_string(),
            "--no-warnings".to_string(),
        ];
        if let Some(browser) = cookie_browser.yt_dlp_arg() {
            args.push("--cookies-from-browser".to_string());
            args.push(browser.to_string());
        }
        args.push(url.trim().to_string());

        let mut cmd = Command::new(&bin);
        cmd.args(&args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let output = match cmd.output() {
            Ok(out) => out,
            Err(e) => {
                send(Err(format!("Failed to launch yt-dlp: {e}")));
                return;
            }
        };

        if !output.status.success() {
            let err_text = String::from_utf8_lossy(&output.stderr).trim().to_string();
            let msg = if err_text.is_empty() {
                "Could not fetch video information. Check the link and your connection.".to_string()
            } else {
                err_text.lines().last().unwrap_or(&err_text).to_string()
            };
            send(Err(msg));
            return;
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        match parse_media_json(&stdout, &url) {
            Ok(info) => send(Ok(info)),
            Err(e) => send(Err(e)),
        }
    });
}

pub fn parse_media_json(raw_json: &str, fallback_url: &str) -> Result<MediaInfo, String> {
    let val: Value = serde_json::from_str(raw_json)
        .map_err(|e| format!("Could not read video metadata: {e}"))?;

    if let Some(entries_arr) = val.get("entries").and_then(|e| e.as_array()) {
        if !entries_arr.is_empty() {
            let playlist_title = val
                .get("title")
                .and_then(|t| t.as_str())
                .unwrap_or("Playlist")
                .to_string();

            let mut entries = Vec::with_capacity(entries_arr.len());
            for (i, item) in entries_arr.iter().enumerate() {
                let title = item
                    .get("title")
                    .and_then(|t| t.as_str())
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| format!("Video {}", i + 1));

                let item_url = item
                    .get("webpage_url")
                    .or_else(|| item.get("url"))
                    .and_then(|u| u.as_str())
                    .map(|u| {
                        if u.starts_with("http://") || u.starts_with("https://") {
                            u.to_string()
                        } else if fallback_url.contains("youtube.com") || fallback_url.contains("youtu.be") {
                            format!("https://www.youtube.com/watch?v={u}")
                        } else {
                            u.to_string()
                        }
                    })
                    .unwrap_or_else(|| fallback_url.to_string());

                let duration = item
                    .get("duration_string")
                    .and_then(|d| d.as_str())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| {
                        format_duration(item.get("duration").and_then(|d| d.as_f64()))
                    });

                entries.push(PlaylistVideo {
                    title,
                    url: item_url,
                    duration,
                    selected: true,
                });
            }

            return Ok(MediaInfo::Playlist {
                title: playlist_title,
                entries,
            });
        }
    }

    let title = val
        .get("title")
        .and_then(|t| t.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_url)
        .to_string();

    let duration = val
        .get("duration_string")
        .and_then(|d| d.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format_duration(val.get("duration").and_then(|d| d.as_f64())));

    let url = val
        .get("webpage_url")
        .and_then(|u| u.as_str())
        .unwrap_or(fallback_url)
        .to_string();

    Ok(MediaInfo::Video {
        url,
        title,
        duration,
    })
}

pub fn format_duration(seconds: Option<f64>) -> String {
    let Some(secs) = seconds else {
        return "--:--".to_string();
    };
    let total = secs.round().max(0.0) as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

pub fn spawn_single_download(
    id: u64,
    req: DownloadRequest,
    tx: mpsc::Sender<EngineEvent>,
    cancel: Arc<AtomicBool>,
    ctx: egui::Context,
) {
    thread::spawn(move || {
        let tx_prog = tx.clone();
        let ctx_prog = ctx.clone();
        let result = run_yt_dlp(&req, &cancel, None, move |percent, speed, eta| {
            let _ = tx_prog.send(EngineEvent::ItemProgress {
                id,
                percent,
                speed,
                eta,
            });
            ctx_prog.request_repaint();
        });

        let _ = tx.send(EngineEvent::ItemFinished { id, result });
        ctx.request_repaint();
    });
}

pub fn spawn_playlist_download(
    batch_id: u64,
    items: Vec<PlaylistVideo>,
    format: MediaFormat,
    cookie_browser: CookieBrowser,
    output_dir: String,
    yt_dlp_path: String,
    tx: mpsc::Sender<EngineEvent>,
    pause: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    ctx: egui::Context,
) {
    thread::spawn(move || {
        for (index, item) in items.into_iter().enumerate() {
            while pause.load(Ordering::Relaxed) && !cancel.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(120));
            }
            if cancel.load(Ordering::Relaxed) {
                let _ = tx.send(EngineEvent::PlaylistFinished {
                    batch_id,
                    cancelled: true,
                });
                ctx.request_repaint();
                return;
            }

            let _ = tx.send(EngineEvent::PlaylistItemStarted { batch_id, index });
            ctx.request_repaint();

            let req = DownloadRequest {
                url: item.url,
                output_dir: output_dir.clone(),
                format,
                cookie_browser,
                yt_dlp_path: yt_dlp_path.clone(),
            };

            let tx_prog = tx.clone();
            let ctx_prog = ctx.clone();
            let result = run_yt_dlp(&req, &cancel, Some(&pause), move |percent, _, _| {
                let _ = tx_prog.send(EngineEvent::PlaylistItemProgress {
                    batch_id,
                    index,
                    percent,
                });
                ctx_prog.request_repaint();
            });

            if cancel.load(Ordering::Relaxed) {
                let _ = tx.send(EngineEvent::PlaylistFinished {
                    batch_id,
                    cancelled: true,
                });
                ctx.request_repaint();
                return;
            }

            let _ = tx.send(EngineEvent::PlaylistItemFinished {
                batch_id,
                index,
                result,
            });
            ctx.request_repaint();
        }

        let _ = tx.send(EngineEvent::PlaylistFinished {
            batch_id,
            cancelled: false,
        });
        ctx.request_repaint();
    });
}

fn run_yt_dlp<F>(
    req: &DownloadRequest,
    cancel: &Arc<AtomicBool>,
    _pause: Option<&Arc<AtomicBool>>,
    on_progress: F,
) -> Result<(), String>
where
    F: Fn(f32, String, String) + Send + Sync + 'static,
{
    let bin = resolve_binary("yt-dlp", &req.yt_dlp_path).ok_or_else(|| {
        "yt-dlp was not found. Install yt-dlp or set its path in Settings.".to_string()
    })?;

    std::fs::create_dir_all(&req.output_dir)
        .map_err(|e| format!("Could not create save folder `{}`: {e}", req.output_dir))?;

    let args = build_args(req);
    let mut cmd = Command::new(&bin);
    cmd.args(&args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to launch yt-dlp: {e}"))?;

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let on_progress = Arc::new(on_progress);

    let prog_out = Arc::clone(&on_progress);
    let out_handle = stdout.map(|pipe| {
        thread::spawn(move || {
            let reader = BufReader::new(pipe);
            for line in reader.lines().map_while(Result::ok) {
                if let Some((pct, speed, eta)) = parse_progress(line.trim()) {
                    prog_out(pct, speed, eta);
                }
            }
        })
    });

    let err_handle = stderr.map(|pipe| {
        thread::spawn(move || {
            let reader = BufReader::new(pipe);
            let mut last_err = String::new();
            for line in reader.lines().map_while(Result::ok) {
                let trimmed = line.trim();
                if let Some((pct, speed, eta)) = parse_progress(trimmed) {
                    on_progress(pct, speed, eta);
                } else if !trimmed.is_empty() {
                    last_err = trimmed.to_string();
                }
            }
            last_err
        })
    });

    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            if let Some(h) = out_handle {
                let _ = h.join();
            }
            if let Some(h) = err_handle {
                let _ = h.join();
            }
            return Err("Download cancelled.".to_string());
        }
        match child.try_wait() {
            Ok(Some(s)) => break Ok(s),
            Ok(None) => thread::sleep(Duration::from_millis(80)),
            Err(e) => break Err(e),
        }
    };

    if let Some(h) = out_handle {
        let _ = h.join();
    }
    let last_err = err_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();

    match status {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => {
            if !last_err.is_empty() {
                Err(last_err)
            } else {
                Err(format!(
                    "Download failed (exit code {}). Check your internet connection and try again.",
                    s.code()
                        .map(|c| c.to_string())
                        .unwrap_or_else(|| "unknown".to_string())
                ))
            }
        }
        Err(e) => Err(format!("Error waiting for download: {e}")),
    }
}

pub fn parse_progress(line: &str) -> Option<(f32, String, String)> {
    if let Some(rest) = line.strip_prefix("download:") {
        let mut parts = rest.splitn(3, '|');
        let pct_str = parts.next()?;
        let speed = parts.next()?.trim().to_string();
        let eta = parts.next()?.trim().to_string();
        let pct = parse_percent(pct_str)?;
        return Some((pct.clamp(0.0, 100.0), speed, eta));
    }

    if line.starts_with("[download]") && line.contains('%') {
        let pct = parse_percent(line)?;
        let mut speed = String::new();
        let mut eta = String::new();
        if let Some(idx) = line.find(" at ") {
            let after_at = &line[idx + 4..];
            if let Some(eta_idx) = after_at.find(" ETA ") {
                speed = after_at[..eta_idx].trim().to_string();
                eta = after_at[eta_idx + 5..].trim().to_string();
            } else {
                speed = after_at.trim().to_string();
            }
        }
        return Some((pct.clamp(0.0, 100.0), speed, eta));
    }

    None
}

fn parse_percent(s: &str) -> Option<f32> {
    let pct_pos = s.find('%')?;
    let before = &s[..pct_pos];
    let num_start = before
        .rfind(|c: char| !c.is_ascii_digit() && c != '.')
        .map(|i| i + 1)
        .unwrap_or(0);
    before[num_start..].parse::<f32>().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_template_progress() {
        let (pct, speed, eta) =
            parse_progress("download: 42.5%| 5.2MiB/s| 00:12").expect("should parse");
        assert!((pct - 42.5).abs() < 0.01);
        assert_eq!(speed, "5.2MiB/s");
        assert_eq!(eta, "00:12");
    }

    #[test]
    fn parses_standard_download_line() {
        let (pct, speed, eta) =
            parse_progress("[download]  75.0% of 10.00MiB at  2.50MiB/s ETA 00:01")
                .expect("should parse");
        assert!((pct - 75.0).abs() < 0.01);
        assert_eq!(speed, "2.50MiB/s");
        assert_eq!(eta, "00:01");
    }

    #[test]
    fn builds_audio_args() {
        let req = DownloadRequest {
            url: "https://youtu.be/test".to_string(),
            output_dir: "C:\\Videos\\Stash".to_string(),
            format: MediaFormat::Mp3Audio,
            cookie_browser: CookieBrowser::None,
            yt_dlp_path: String::new(),
        };
        let args = build_args(&req);
        assert!(args.contains(&"--no-playlist".to_string()));
        assert!(args.contains(&"-x".to_string()));
        assert!(args.contains(&"mp3".to_string()));
        assert_eq!(args.last().unwrap(), "https://youtu.be/test");
    }

    #[test]
    fn builds_facebook_args_with_cookies() {
        let req = DownloadRequest {
            url: "https://www.facebook.com/watch/?v=123456789".to_string(),
            output_dir: "C:\\Videos\\Stash".to_string(),
            format: MediaFormat::Mp41080p,
            cookie_browser: CookieBrowser::Chrome,
            yt_dlp_path: String::new(),
        };
        let args = build_args(&req);
        assert!(args.contains(&"--cookies-from-browser".to_string()));
        assert!(args.contains(&"chrome".to_string()));
        assert_eq!(args.last().unwrap(), "https://www.facebook.com/watch/?v=123456789");
    }

    #[test]
    fn parses_single_video_json() {
        let json = r#"{"title": "Sample lecture", "duration": 2530, "webpage_url": "https://youtu.be/abc"}"#;
        let info = parse_media_json(json, "https://youtu.be/abc").expect("parse video");
        match info {
            MediaInfo::Video {
                title, duration, ..
            } => {
                assert_eq!(title, "Sample lecture");
                assert_eq!(duration, "42:10");
            }
            _ => panic!("expected video"),
        }
    }

    #[test]
    fn parses_playlist_json() {
        let json = r#"{"title": "Course", "entries": [{"title": "Part 1", "id": "aaa", "url": "aaa", "duration": 724}, {"title": "Part 2", "url": "https://youtu.be/bbb", "duration": 1110}]}"#;
        let info = parse_media_json(json, "https://youtu.be/list").expect("parse playlist");
        match info {
            MediaInfo::Playlist { title, entries } => {
                assert_eq!(title, "Course");
                assert_eq!(entries.len(), 2);
                assert_eq!(entries[0].duration, "12:04");
                assert_eq!(entries[1].duration, "18:30");
            }
            _ => panic!("expected playlist"),
        }
    }
}
