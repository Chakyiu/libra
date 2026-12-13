use anyhow::{Context, bail};
use std::path::PathBuf;
use std::time::Duration;
use tokio::process::Command;
use url::Url;

pub const MAX_FRAMES: usize = 120;
const FRAME_WIDTH: u32 = 640;
const YT_DLP_TIMEOUT: Duration = Duration::from_secs(45);
const FFMPEG_TIMEOUT: Duration = Duration::from_secs(120);
const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Debug)]
pub struct VideoSample {
    pub title: String,
    pub duration_secs: Option<u64>,
    pub frame_count: usize,
    pub frames: Vec<(String, Vec<u8>)>,
    pub truncated: bool,
}

impl VideoSample {
    pub fn note(&self) -> String {
        let mut out = format!(
            "The attached images are {} frames sampled from the video at one frame per second, in time order from the start.",
            self.frame_count
        );
        if let Some(duration) = self.duration_secs {
            out.push_str(&format!(" The video duration is about {duration} seconds."));
        }
        if self.truncated {
            out.push_str(&format!(
                " Only the first {} frames were processed; video after about {} seconds was truncated by the {MAX_FRAMES}-frame cap.",
                self.frame_count,
                self.frame_count
            ));
        }
        if !self.title.is_empty() {
            out.push_str(&format!(" Video title: {}.", self.title));
        }
        out
    }
}

pub fn first_supported_url(text: &str) -> Option<String> {
    crate::fetch::user_urls(&[text])
        .into_iter()
        .find(|url| is_supported_video_url(url))
}

pub fn is_supported_video_url(raw: &str) -> bool {
    let Ok(parsed) = Url::parse(raw) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    host == "youtu.be"
        || host.ends_with(".youtu.be")
        || host == "youtube.com"
        || host.ends_with(".youtube.com")
        || host == "bilibili.com"
        || host.ends_with(".bilibili.com")
        || host == "b23.tv"
        || host.ends_with(".b23.tv")
}

pub async fn sample(url: &str) -> anyhow::Result<VideoSample> {
    let (duration_secs, title) = metadata(url).await.unwrap_or((None, String::new()));
    let stream = stream_url(url).await?;
    let frames = extract_frames(url, &stream).await?;
    if frames.is_empty() {
        bail!("ffmpeg produced no frames for {url}");
    }
    let truncated = duration_secs
        .map(|duration| duration > frames.len() as u64)
        .unwrap_or(frames.len() >= MAX_FRAMES);
    let frame_count = frames.len();
    Ok(VideoSample {
        title,
        duration_secs,
        frame_count,
        frames,
        truncated,
    })
}

async fn metadata(url: &str) -> anyhow::Result<(Option<u64>, String)> {
    let output = run(
        Command::new("yt-dlp").args([
            "--no-playlist",
            "--no-progress",
            "--print",
            "%(duration)s|%(title)s",
            "--",
            url,
        ]),
        YT_DLP_TIMEOUT,
        "yt-dlp",
    )
    .await?;
    let line = output.lines().next().unwrap_or_default();
    let mut parts = line.splitn(2, '|');
    let duration = parts.next().and_then(|s| s.parse::<f64>().ok());
    let title = parts.next().unwrap_or_default().trim().to_string();
    Ok((duration.map(|d| d.max(0.0).round() as u64), title))
}

async fn stream_url(url: &str) -> anyhow::Result<String> {
    let output = run(
        Command::new("yt-dlp").args([
            "--no-playlist",
            "--no-progress",
            "-f",
            "bestvideo[height<=480][ext=mp4]/best[height<=480][ext=mp4]/bestvideo[height<=480]/best[height<=480]/worst",
            "-g",
            "--",
            url,
        ]),
        YT_DLP_TIMEOUT,
        "yt-dlp",
    )
    .await?;
    output
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("http://") || line.starts_with("https://"))
        .map(str::to_string)
        .context("yt-dlp did not return a video stream URL")
}

async fn extract_frames(page_url: &str, stream: &str) -> anyhow::Result<Vec<(String, Vec<u8>)>> {
    let dir = FrameDir::new()?;
    let pattern = dir.path.join("frame-%03d.jpg");
    let pattern = pattern.to_string_lossy().replace('\\', "/");
    let args = ffmpeg_args(stream, &pattern, referer(page_url));
    let mut command = Command::new("ffmpeg");
    command.args(args);
    let output = run(&mut command, FFMPEG_TIMEOUT, "ffmpeg").await?;
    if !output.trim().is_empty() {
        tracing::debug!(output = %output.trim(), "ffmpeg frame extraction");
    }
    let mut files = std::fs::read_dir(&dir.path)?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "jpg"))
        .collect::<Vec<_>>();
    files.sort();
    let mut frames = Vec::new();
    for path in files.into_iter().take(MAX_FRAMES) {
        frames.push(("image/jpeg".to_string(), std::fs::read(path)?));
    }
    Ok(frames)
}

fn ffmpeg_args(stream: &str, pattern: &str, referer: Option<&str>) -> Vec<String> {
    let mut args = vec![
        "-hide_banner".to_string(),
        "-loglevel".to_string(),
        "error".to_string(),
        "-user_agent".to_string(),
        BROWSER_UA.to_string(),
    ];
    if let Some(referer) = referer {
        args.push("-headers".to_string());
        args.push(format!("Referer: {referer}\r\n"));
    }
    args.extend([
        "-i".to_string(),
        stream.to_string(),
        "-vf".to_string(),
        format!("fps=1,scale={FRAME_WIDTH}:-2"),
        "-frames:v".to_string(),
        MAX_FRAMES.to_string(),
        "-q:v".to_string(),
        "5".to_string(),
        pattern.to_string(),
    ]);
    args
}

fn referer(url: &str) -> Option<&'static str> {
    let host = Url::parse(url).ok()?.host_str()?.to_ascii_lowercase();
    if host.contains("bilibili.com") || host.contains("b23.tv") {
        Some("https://www.bilibili.com/")
    } else if host.contains("youtube.com") || host.contains("youtu.be") {
        Some("https://www.youtube.com/")
    } else {
        None
    }
}

async fn run(command: &mut Command, timeout: Duration, tool: &str) -> anyhow::Result<String> {
    command.kill_on_drop(true);
    let output = match tokio::time::timeout(timeout, command.output()).await {
        Ok(output) => output.with_context(|| missing_tool(tool))?,
        Err(_) => bail!("{tool} timed out while reading the video"),
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let detail = if stderr.is_empty() { stdout } else { stderr };
        bail!(
            "{tool} failed: {}",
            detail.chars().take(500).collect::<String>()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn missing_tool(tool: &str) -> String {
    format!("{tool} is not on PATH; install yt-dlp and ffmpeg to read video links")
}

struct FrameDir {
    path: PathBuf,
}

impl FrameDir {
    fn new() -> anyhow::Result<Self> {
        let path = std::env::temp_dir().join(format!("libra-video-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&path)?;
        Ok(Self { path })
    }
}

impl Drop for FrameDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supported_video_hosts_are_detected() {
        for url in [
            "https://www.youtube.com/watch?v=aqz-KE-bpKQ",
            "https://youtu.be/aqz-KE-bpKQ",
            "https://www.bilibili.com/video/BV1xx411c7mD",
            "https://b23.tv/abc123",
        ] {
            assert!(is_supported_video_url(url), "{url}");
        }
        for url in [
            "https://example.com/watch?v=aqz-KE-bpKQ",
            "https://youtube.com.evil.example/watch",
            "https://vimeo.com/1",
        ] {
            assert!(!is_supported_video_url(url), "{url}");
        }
    }

    #[test]
    fn first_supported_url_uses_the_question_link() {
        let url =
            first_supported_url("please summarize https://youtu.be/aqz-KE-bpKQ for me").unwrap();
        assert_eq!(url, "https://youtu.be/aqz-KE-bpKQ");
        assert!(first_supported_url("please summarize https://example.com/video").is_none());
    }

    #[test]
    fn ffmpeg_command_samples_one_frame_per_second_up_to_the_cap() {
        let args = ffmpeg_args(
            "https://stream.example/video",
            "out-%03d.jpg",
            Some("https://www.youtube.com/"),
        );
        let joined = args.join(" ");
        assert!(joined.contains("fps=1"));
        assert!(joined.contains(format!("-frames:v {MAX_FRAMES}").as_str()));
        assert!(joined.contains("Referer: https://www.youtube.com/"));
    }

    #[test]
    fn the_sample_note_states_truncation() {
        let sample = VideoSample {
            title: "Big Buck Bunny".into(),
            duration_secs: Some(600),
            frame_count: MAX_FRAMES,
            frames: vec![("image/jpeg".into(), vec![1]); MAX_FRAMES],
            truncated: true,
        };
        let note = sample.note();
        assert!(note.contains("one frame per second"));
        assert!(note.contains("truncated"));
        assert!(note.contains("120-frame cap"));
    }
}
