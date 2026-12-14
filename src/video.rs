use anyhow::{Context, bail};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use url::Url;

pub const MIN_CAPTURE_FRAMES: usize = 1;
pub const MAX_CAPTURE_FRAMES: usize = 120;
pub const DEFAULT_CAPTURE_FRAMES: usize = 40;
const FRAME_WIDTH: u32 = 640;
const YT_DLP_TIMEOUT: Duration = Duration::from_secs(45);
const FFMPEG_TIMEOUT_MARGIN: Duration = Duration::from_secs(120);
const FORMAT_SELECTOR: &str = "bestvideo[width<=640][ext=mp4]/best[width<=640][ext=mp4]/bestvideo[width<=640]/best[width<=640]/worstvideo[ext=mp4]/worst[ext=mp4]/worstvideo/worst";

#[derive(Debug, Clone)]
pub struct VideoFrame {
    pub mime: String,
    pub data: Vec<u8>,
    pub second: u64,
}

#[derive(Debug)]
pub struct VideoSample {
    pub duration_secs: u64,
    pub frame_count: usize,
    pub timeout_secs: u64,
    pub frames: Vec<VideoFrame>,
}

impl VideoSample {
    pub fn note(&self) -> String {
        let seconds = self
            .frames
            .iter()
            .map(|frame| frame.second.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "The video was sampled at {} evenly spaced positions across its full duration. Frames were read at seconds {}. The video duration is about {} seconds, and the extraction timeout was {} seconds, longer than the video duration.",
            self.frame_count, seconds, self.duration_secs, self.timeout_secs
        )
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

pub fn capture_frame_count(requested: u64) -> usize {
    requested.clamp(MIN_CAPTURE_FRAMES as u64, MAX_CAPTURE_FRAMES as u64) as usize
}

pub async fn duration(url: &str) -> anyhow::Result<u64> {
    metadata(url)
        .await?
        .filter(|duration| *duration > 0)
        .context("yt-dlp did not report a positive video duration")
}

pub async fn sample(
    url: &str,
    requested_frame_count: usize,
    duration_secs: u64,
) -> anyhow::Result<VideoSample> {
    let frame_count = capture_frame_count(requested_frame_count as u64);
    let timeout = ffmpeg_timeout(duration_secs);
    let mut last_error = None;
    let mut frames = None;
    for _ in 0..5 {
        match extract_frames(url, frame_count, duration_secs, timeout).await {
            Ok(found) if !found.is_empty() => {
                frames = Some(found);
                break;
            }
            Ok(_) => last_error = Some(anyhow::anyhow!("ffmpeg produced no frames for {url}")),
            Err(e) => last_error = Some(e),
        }
    }
    let Some(frames) = frames else {
        return Err(
            last_error.unwrap_or_else(|| anyhow::anyhow!("ffmpeg produced no frames for {url}"))
        );
    };
    let frame_count = frames.len();
    Ok(VideoSample {
        duration_secs,
        frame_count,
        timeout_secs: timeout.as_secs(),
        frames,
    })
}

async fn metadata(url: &str) -> anyhow::Result<Option<u64>> {
    let output = run(
        Command::new("yt-dlp").args([
            "--no-playlist",
            "--no-progress",
            "--print",
            "%(duration)s",
            "--",
            url,
        ]),
        YT_DLP_TIMEOUT,
        "yt-dlp",
    )
    .await?;
    let duration = output.lines().next().and_then(|s| s.parse::<f64>().ok());
    Ok(duration.map(|d| d.max(0.0).round() as u64))
}

async fn extract_frames(
    page_url: &str,
    frame_count: usize,
    duration_secs: u64,
    timeout: Duration,
) -> anyhow::Result<Vec<VideoFrame>> {
    let dir = FrameDir::new()?;
    let pattern = dir.path.join("frame-%03d.jpg");
    let pattern = pattern.to_string_lossy().replace('\\', "/");
    match tokio::time::timeout(
        timeout,
        pipe_frames(
            page_url,
            &pattern,
            "yt-dlp",
            "ffmpeg",
            frame_count,
            duration_secs,
        ),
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
    for (index, path) in files.into_iter().take(frame_count).enumerate() {
        frames.push(VideoFrame {
            mime: "image/jpeg".to_string(),
            data: std::fs::read(path)?,
            second: frame_second(index, frame_count, duration_secs),
        });
    }
    Ok(frames)
}

fn download_args(url: &str) -> Vec<String> {
    [
        "--no-playlist",
        "--no-progress",
        "--quiet",
        "-f",
        FORMAT_SELECTOR,
        "-o",
        "-",
        "--",
        url,
    ]
    .into_iter()
    .map(str::to_string)
    .collect()
}

async fn pipe_frames(
    page_url: &str,
    pattern: &str,
    yt_dlp: &str,
    ffmpeg: &str,
    frame_count: usize,
    duration_secs: u64,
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
        .args(ffmpeg_args(pattern, frame_count, duration_secs))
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

fn frame_second(index: usize, frame_count: usize, duration_secs: u64) -> u64 {
    if frame_count <= 1 {
        return 0;
    }
    let count = frame_count as u128;
    ((index as u128 * duration_secs as u128 + count / 2) / count) as u64
}

fn ffmpeg_timeout(duration_secs: u64) -> Duration {
    Duration::from_secs(duration_secs.saturating_add(FFMPEG_TIMEOUT_MARGIN.as_secs()))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameReading {
    pub second: u64,
    pub text: String,
}

pub fn parse_frame_readings(readings: &str) -> Vec<FrameReading> {
    readings
        .lines()
        .filter_map(|line| {
            let rest = line.trim().strip_prefix("second ")?;
            let (second, text) = rest.split_once(':')?;
            Some(FrameReading {
                second: second.trim().parse().ok()?,
                text: text.trim().to_string(),
            })
        })
        .collect()
}

fn tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            current.extend(ch.to_lowercase());
        } else if !current.is_empty() {
            out.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

fn contains_token_phrase(haystack: &str, phrase: &str) -> bool {
    let haystack = tokens(haystack);
    let needle = tokens(phrase);
    !needle.is_empty()
        && haystack
            .windows(needle.len())
            .any(|window| window == needle.as_slice())
}

fn normalized_number(token: &str) -> Option<String> {
    let lower = token.to_ascii_lowercase();
    if lower.chars().all(|c| c.is_ascii_digit()) {
        return lower.parse::<u64>().ok().map(|n| n.to_string());
    }
    Some(
        match lower.as_str() {
            "zero" => "0",
            "one" => "1",
            "two" => "2",
            "three" => "3",
            "four" => "4",
            "five" => "5",
            "six" => "6",
            "seven" => "7",
            "eight" => "8",
            "nine" => "9",
            "ten" => "10",
            _ => return None,
        }
        .to_string(),
    )
}

fn number_word(number: &str) -> Option<&'static str> {
    Some(match number {
        "0" => "zero",
        "1" => "one",
        "2" => "two",
        "3" => "three",
        "4" => "four",
        "5" => "five",
        "6" => "six",
        "7" => "seven",
        "8" => "eight",
        "9" => "nine",
        "10" => "ten",
        _ => return None,
    })
}

pub fn visible_numbers(readings: &str) -> Vec<(u64, String)> {
    let re = regex::Regex::new(
        r"(?i)\b(?:number|digit)\s+(\d+|zero|one|two|three|four|five|six|seven|eight|nine|ten)\b",
    )
    .expect("number regex");
    parse_frame_readings(readings)
        .into_iter()
        .flat_map(|frame| {
            re.captures_iter(&frame.text)
                .filter_map(|cap| {
                    normalized_number(cap.get(1)?.as_str()).map(|n| (frame.second, n))
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

pub fn quoted_labels(readings: &str) -> Vec<String> {
    let re = regex::Regex::new(r#"["“]([^"”\n]{2,80})["”]"#).expect("quote regex");
    let mut labels = Vec::<String>::new();
    for cap in re.captures_iter(readings) {
        let label = cap[1].trim().trim_matches('.').to_string();
        if label.is_empty() {
            continue;
        }
        let key = tokens(&label).join(" ");
        if !labels.iter().any(|old| tokens(old).join(" ") == key) {
            labels.push(label);
        }
    }
    labels
}

fn answer_has_number(answer: &str, number: &str) -> bool {
    contains_token_phrase(answer, number)
        || number_word(number).is_some_and(|word| contains_token_phrase(answer, word))
}

pub fn video_answer_is_grounded(answer: &str, readings: &str) -> bool {
    if answer.trim().is_empty() {
        return false;
    }
    let numbers = visible_numbers(readings);
    if numbers.len() >= 3
        && numbers
            .iter()
            .any(|(_, number)| !answer_has_number(answer, number))
    {
        return false;
    }

    let labels = quoted_labels(readings);
    if labels.len() >= 3 {
        let hits = labels
            .iter()
            .filter(|label| contains_token_phrase(answer, label))
            .count();
        if hits < 2 {
            return false;
        }
    }

    let visible_text = labels.join(" ");
    for media_type in [
        "video game",
        "game",
        "poster",
        "advertisement",
        "anime",
        "anime series",
        "tv show",
    ] {
        if contains_token_phrase(answer, media_type)
            && !contains_token_phrase(&visible_text, media_type)
        {
            return false;
        }
    }
    true
}

fn truncate_chars(text: &str, limit: usize) -> String {
    let mut out = text.chars().take(limit).collect::<String>();
    if text.chars().count() > limit {
        out.push('…');
    }
    out
}

pub fn grounded_video_answer(sample: &VideoSample, readings: &str) -> String {
    let frames = parse_frame_readings(readings);
    let seconds = sample
        .frames
        .iter()
        .map(|frame| frame.second.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    let mut out = format!(
        "I read {} video frames at seconds {}.",
        sample.frame_count, seconds
    );

    let numbers = visible_numbers(readings);
    if numbers.len() >= 2 {
        let sequence = numbers
            .iter()
            .take(24)
            .map(|(_, number)| number.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        out.push_str(&format!("\n\nVisible numbers in time order: {sequence}."));
    }

    let labels = quoted_labels(readings);
    if !labels.is_empty() {
        out.push_str(&format!(
            "\n\nReadable text or labels include: {}.",
            labels
                .iter()
                .take(10)
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join("; ")
        ));
    }

    if !frames.is_empty() {
        out.push_str("\n\nRepresentative frame readings:");
        let count = frames.len().min(5);
        for pick in 0..count {
            let index = if count == 1 {
                0
            } else {
                (pick * (frames.len() - 1) + (count - 1) / 2) / (count - 1)
            };
            let frame = &frames[index];
            out.push_str(&format!(
                "\n- second {}: {}",
                frame.second,
                truncate_chars(&frame.text, 180)
            ));
        }
    }
    out
}

fn ffmpeg_args(pattern: &str, frame_count: usize, duration_secs: u64) -> Vec<String> {
    let fps = frame_count.max(1) as f64 / duration_secs.max(1) as f64;
    vec![
        "-hide_banner".to_string(),
        "-loglevel".to_string(),
        "error".to_string(),
        "-i".to_string(),
        "pipe:0".to_string(),
        "-vf".to_string(),
        format!("fps={fps:.8},scale={FRAME_WIDTH}:-2"),
        "-frames:v".to_string(),
        frame_count.to_string(),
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

    fn frame(second: u64) -> VideoFrame {
        VideoFrame {
            mime: "image/jpeg".into(),
            data: vec![1],
            second,
        }
    }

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
    fn ffmpeg_command_spaces_the_chosen_frames_across_the_video() {
        let args = ffmpeg_args("out-%03d.jpg", 40, 240);
        let joined = args.join(" ");
        assert!(joined.contains("fps=0.16666667"));
        assert!(joined.contains("-frames:v 40"));
        assert!(!joined.contains("-frames:v 120"));
    }

    #[test]
    fn ffmpeg_reads_media_from_stdin_not_a_signed_remote_url() {
        let args = ffmpeg_args("out-%03d.jpg", 40, 240);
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
        assert!(format.starts_with("bestvideo[width<=640][ext=mp4]"));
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
                1,
                1,
            ),
        )
        .await
        .expect("pipeline timed out")
        .unwrap();
        assert_eq!(std::fs::read(root.join("frame-001.jpg")).unwrap(), b"jpg");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn format_selector_uses_width_and_keeps_video_fallbacks() {
        assert!(FORMAT_SELECTOR.contains("width<=640"));
        assert!(FORMAT_SELECTOR.contains("worstvideo"));
    }

    #[test]
    fn frame_positions_cover_the_full_video_duration() {
        assert_eq!(frame_second(0, 40, 240), 0);
        assert!(frame_second(21, 40, 240) > 120);
        assert_eq!(frame_second(39, 40, 240), 234);
    }

    #[test]
    fn capture_frame_count_is_model_bounded_not_time_bounded() {
        assert_eq!(capture_frame_count(0), MIN_CAPTURE_FRAMES);
        assert_eq!(capture_frame_count(40), 40);
        assert_eq!(capture_frame_count(500), MAX_CAPTURE_FRAMES);
    }

    #[test]
    fn ffmpeg_timeout_is_longer_than_the_video_duration() {
        assert!(ffmpeg_timeout(240) > Duration::from_secs(240));
        assert_eq!(ffmpeg_timeout(240), Duration::from_secs(360));
    }

    #[tokio::test]
    #[ignore = "hits YouTube and needs yt-dlp and ffmpeg on PATH"]
    async fn youtube_sample_reads_frames_after_second_120() {
        let url = "https://www.youtube.com/watch?v=TX9JYzt_PhM";
        let duration = duration(url).await.unwrap();
        assert!(duration > 120, "test video is only {duration} seconds");
        let sample = sample(url, DEFAULT_CAPTURE_FRAMES, duration).await.unwrap();
        let seconds = sample
            .frames
            .iter()
            .map(|frame| frame.second.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        println!(
            "duration_secs={} frame_count={} timeout_secs={} seconds={}",
            sample.duration_secs, sample.frame_count, sample.timeout_secs, seconds
        );
        assert!(sample.frames.iter().any(|frame| frame.second > 120));
        assert!(sample.timeout_secs > sample.duration_secs);
    }

    #[test]
    fn the_sample_note_states_full_coverage_and_timeout() {
        let sample = VideoSample {
            duration_secs: 240,
            frame_count: 40,
            timeout_secs: 360,
            frames: (0..40).map(|i| frame(i as u64)).collect(),
        };
        let note = sample.note();
        assert!(note.contains("evenly spaced positions across its full duration"));
        assert!(note.contains("seconds 0, 1, 2"));
        assert!(note.contains("duration is about 240 seconds"));
        assert!(note.contains("timeout was 360 seconds"));
    }

    #[test]
    fn visible_numbers_normalize_digits_and_number_words() {
        let readings = "second 0: A red clock with number 5.\nsecond 1: A red clock with a large number three.";
        assert_eq!(
            visible_numbers(readings),
            vec![(0, "5".to_string()), (1, "3".to_string())]
        );
    }

    #[test]
    fn a_countdown_answer_must_keep_every_visible_digit() {
        let readings = "second 0: A red alarm clock with number 5.\nsecond 1: A red alarm clock with number 4.\nsecond 2: A red alarm clock with number 3.\nsecond 3: A red alarm clock with number 2.\nsecond 4: A red alarm clock with number 1.";
        assert!(!video_answer_is_grounded(
            "The clock shows 5 and then 4.",
            readings
        ));
        assert!(video_answer_is_grounded(
            "The red clock visibly counts down 5, 4, 3, 2, 1.",
            readings
        ));
    }

    #[test]
    fn ungrounded_media_type_labels_are_rejected() {
        let readings = "second 0: An illustrated character with the text \"ULTRAMAN BELIAL\".\nsecond 1: An illustrated character with the text \"ULTRAMAN GAIA\".\nsecond 2: An illustrated character with the text \"ULTRAMAN TOREGIA\".";
        assert!(!video_answer_is_grounded(
            "This is a promotional poster for a video game.",
            readings
        ));
        assert!(video_answer_is_grounded(
            "The frames show illustrated character cards labelled ULTRAMAN BELIAL, ULTRAMAN GAIA, and ULTRAMAN TOREGIA.",
            readings
        ));
    }

    #[test]
    fn the_grounded_fallback_reports_sequence_labels_and_seconds() {
        let sample = VideoSample {
            duration_secs: 6,
            frame_count: 5,
            timeout_secs: 126,
            frames: (0..5).map(frame).collect(),
        };
        let readings = "second 0: A red alarm clock with number 5.\nsecond 1: A red alarm clock with number 4.\nsecond 2: A red alarm clock with number 3.\nsecond 3: A red alarm clock with number 2.\nsecond 4: A red alarm clock with number 1.";
        let answer = grounded_video_answer(&sample, readings);
        assert!(answer.contains("seconds 0, 1, 2, 3, 4"));
        assert!(answer.contains("5, 4, 3, 2, 1"));
        assert!(answer.contains("second 4"));
    }
}
