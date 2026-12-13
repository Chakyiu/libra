use anyhow::{Context, bail};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use url::Url;

pub const MAX_FRAMES: usize = 120;
const FRAME_WIDTH: u32 = 640;
const YT_DLP_TIMEOUT: Duration = Duration::from_secs(45);
const FFMPEG_TIMEOUT: Duration = Duration::from_secs(120);
const STREAM_FORMAT: &str = "bestvideo[height<=480][ext=webm]/bestvideo[height<=480][ext=mp4]/best[height<=480][ext=webm]/best[height<=480][ext=mp4]/bestvideo[height<=480]/best[height<=480]/worst";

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
    let frames = extract_frames(url).await?;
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

fn download_args(url: &str) -> Vec<String> {
    [
        "--no-playlist",
        "--no-progress",
        "--quiet",
        "-f",
        STREAM_FORMAT,
        "-o",
        "-",
        "--",
        url,
    ]
    .into_iter()
    .map(str::to_string)
    .collect()
}

async fn extract_frames(page_url: &str) -> anyhow::Result<Vec<(String, Vec<u8>)>> {
    let dir = FrameDir::new()?;
    let pattern = dir.path.join("frame-%03d.jpg");
    let pattern = pattern.to_string_lossy().replace('\\', "/");
    match tokio::time::timeout(
        FFMPEG_TIMEOUT,
        pipe_frames(page_url, &pattern, "yt-dlp", "ffmpeg"),
    )
    .await
    {
        Ok(result) => result?,
        Err(_) => bail!("ffmpeg timed out while reading the video"),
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

async fn pipe_frames(
    page_url: &str,
    pattern: &str,
    yt_dlp: &str,
    ffmpeg: &str,
) -> anyhow::Result<()> {
    let mut download_command = Command::new(yt_dlp);
    download_command
        .args(download_args(page_url))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    download_command.kill_on_drop(true);
    let mut downloader = download_command
        .spawn()
        .with_context(|| missing_tool("yt-dlp"))?;
    let downloader_stdout = downloader
        .stdout
        .take()
        .context("yt-dlp stdout was not piped")?;
    let downloader_error = read_pipe(
        downloader
            .stderr
            .take()
            .context("yt-dlp stderr was not piped")?,
    );

    let mut converter_command = Command::new(ffmpeg);
    converter_command
        .args(ffmpeg_args(pattern))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    converter_command.kill_on_drop(true);
    let mut converter = converter_command
        .spawn()
        .with_context(|| missing_tool("ffmpeg"))?;
    let converter_stdin = converter
        .stdin
        .take()
        .context("ffmpeg stdin was not piped")?;
    let converter_error = read_pipe(
        converter
            .stderr
            .take()
            .context("ffmpeg stderr was not piped")?,
    );

    let copy_task = tokio::spawn(async move {
        let mut input = downloader_stdout;
        let mut output = converter_stdin;
        tokio::io::copy(&mut input, &mut output).await
    });
    let converter_status = converter.wait().await?;
    let downloader_exited = downloader.try_wait()?.is_some();
    if !downloader_exited {
        let _ = downloader.start_kill();
    }
    let _ = copy_task.await;
    let downloader_status = downloader.wait().await?;
    let converter_error = converter_error.await.unwrap_or_default();
    let downloader_error = downloader_error.await.unwrap_or_default();

    if !converter_status.success() {
        if downloader_exited && !downloader_status.success() {
            bail!("yt-dlp failed: {}", process_error(&downloader_error));
        }
        bail!("ffmpeg failed: {}", process_error(&converter_error));
    }
    Ok(())
}

fn read_pipe<R>(mut pipe: R) -> tokio::task::JoinHandle<Vec<u8>>
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut output = Vec::new();
        let _ = pipe.read_to_end(&mut output).await;
        output
    })
}

fn process_error(output: &[u8]) -> String {
    let detail = String::from_utf8_lossy(output)
        .trim()
        .chars()
        .take(500)
        .collect::<String>();
    if detail.is_empty() {
        "no error output".to_string()
    } else {
        detail
    }
}

fn ffmpeg_args(pattern: &str) -> Vec<String> {
    vec![
        "-hide_banner".to_string(),
        "-loglevel".to_string(),
        "error".to_string(),
        "-i".to_string(),
        "pipe:0".to_string(),
        "-vf".to_string(),
        format!("fps=1,scale={FRAME_WIDTH}:-2"),
        "-frames:v".to_string(),
        MAX_FRAMES.to_string(),
        "-q:v".to_string(),
        "5".to_string(),
        pattern.to_string(),
    ]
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
        let args = ffmpeg_args("out-%03d.jpg");
        let joined = args.join(" ");
        assert!(joined.contains("fps=1"));
        assert!(joined.contains(format!("-frames:v {MAX_FRAMES}").as_str()));
    }

    #[test]
    fn ffmpeg_reads_media_from_stdin_not_a_signed_remote_url() {
        let args = ffmpeg_args("out-%03d.jpg");
        let input = args
            .windows(2)
            .find(|pair| pair[0] == "-i")
            .map(|pair| pair[1].as_str());
        assert_eq!(input, Some("pipe:0"));
        assert!(!args.iter().any(|arg| arg.contains("videoplayback")));
    }

    #[test]
    fn yt_dlp_pipes_the_video_without_resolving_a_signed_url() {
        let url = "https://www.youtube.com/watch?v=TX9JYzt_PhM";
        let args = download_args(url);
        assert!(
            args.windows(2)
                .any(|pair| pair[0] == "-o" && pair[1] == "-")
        );
        assert!(!args.iter().any(|arg| arg == "-g"));
        assert!(args.iter().any(|arg| arg == "--quiet"));
        let format = args
            .windows(2)
            .find(|pair| pair[0] == "-f")
            .map(|pair| pair[1].as_str())
            .unwrap();
        assert!(format.starts_with("bestvideo[height<=480][ext=webm]"));
        assert_eq!(args.last().map(String::as_str), Some(url));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn piped_frames_stop_an_unfinished_download() {
        use std::os::unix::fs::PermissionsExt;

        let root = std::env::temp_dir().join(format!("libra-video-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let yt_dlp = root.join("yt-dlp");
        let ffmpeg = root.join("ffmpeg");
        std::fs::write(
            &yt_dlp,
            "#!/bin/sh\nwhile true; do printf '0123456789abcdef0123456789abcdef\\n'; done\n",
        )
        .unwrap();
        std::fs::write(
            &ffmpeg,
            "#!/bin/sh\nhead -c 128 >/dev/null || exit 1\nfor last do :; done\nout=$(printf '%s' \"$last\" | sed 's/%03d/001/')\nprintf 'jpg' > \"$out\" || exit 1\n",
        )
        .unwrap();
        for path in [&yt_dlp, &ffmpeg] {
            let mut permissions = std::fs::metadata(path).unwrap().permissions();
            permissions.set_mode(0o755);
            std::fs::set_permissions(path, permissions).unwrap();
        }

        let pattern = root.join("frame-%03d.jpg").to_string_lossy().into_owned();
        tokio::time::timeout(
            Duration::from_secs(5),
            pipe_frames(
                "https://www.youtube.com/watch?v=TX9JYzt_PhM",
                &pattern,
                yt_dlp.to_str().unwrap(),
                ffmpeg.to_str().unwrap(),
            ),
        )
        .await
        .expect("pipeline timed out")
        .unwrap();
        assert_eq!(std::fs::read(root.join("frame-001.jpg")).unwrap(), b"jpg");
        let _ = std::fs::remove_dir_all(&root);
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
