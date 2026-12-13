use anyhow::{Context, bail};
use std::path::PathBuf;
use std::time::Duration;
use tokio::process::Command;
use url::Url;

pub const MAX_FRAMES: usize = 120;
pub const MAX_READ_FRAMES: usize = 40;
const FRAME_WIDTH: u32 = 640;
const YT_DLP_TIMEOUT: Duration = Duration::from_secs(45);
const FFMPEG_TIMEOUT: Duration = Duration::from_secs(120);
const FORMAT_SELECTOR: &str = "bestvideo[width<=640][ext=mp4]/best[width<=640][ext=mp4]/bestvideo[width<=640]/best[width<=640]/worstvideo[ext=mp4]/worst[ext=mp4]/worstvideo/worst";
const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Debug, Clone)]
pub struct VideoFrame {
    pub mime: String,
    pub data: Vec<u8>,
    pub second: u64,
}

#[derive(Debug)]
pub struct VideoSample {
    pub duration_secs: Option<u64>,
    pub frame_count: usize,
    pub source_frame_count: usize,
    pub frames: Vec<VideoFrame>,
    pub truncated: bool,
    pub downsampled: bool,
}

impl VideoSample {
    pub fn note(&self) -> String {
        let seconds = self
            .frames
            .iter()
            .map(|frame| frame.second.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        let mut out = if self.downsampled {
            format!(
                "The video was sampled at one frame per second from the start, producing {} candidate frames. To stay within the {MAX_READ_FRAMES}-frame reading budget, {} frames were selected at seconds {}.",
                self.source_frame_count, self.frame_count, seconds
            )
        } else {
            format!(
                "The video was sampled at one frame per second from the start. All {} sampled frames were read at seconds {}.",
                self.frame_count, seconds
            )
        };
        if let Some(duration) = self.duration_secs {
            out.push_str(&format!(" The video duration is about {duration} seconds."));
        }
        if self.truncated {
            out.push_str(&format!(
                " Only the first {} seconds were sampled; later video was truncated by the {MAX_FRAMES}-frame capture cap.",
                self.source_frame_count
            ));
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
    let duration_secs = metadata(url).await.unwrap_or_default();
    let mut last_error = None;
    let mut raw_frames = None;
    for _ in 0..5 {
        match stream_url(url).await {
            Ok(stream) => match extract_frames(url, &stream).await {
                Ok(frames) if !frames.is_empty() => {
                    raw_frames = Some(frames);
                    break;
                }
                Ok(_) => last_error = Some(anyhow::anyhow!("ffmpeg produced no frames for {url}")),
                Err(e) => last_error = Some(e),
            },
            Err(e) => last_error = Some(e),
        }
    }
    let Some(raw_frames) = raw_frames else {
        return Err(
            last_error.unwrap_or_else(|| anyhow::anyhow!("ffmpeg produced no frames for {url}"))
        );
    };
    let source_frame_count = raw_frames.len();
    let frames = select_frames(raw_frames);
    let downsampled = frames.len() != source_frame_count;
    let truncated = duration_secs
        .map(|duration| source_frame_count >= MAX_FRAMES && duration > MAX_FRAMES as u64)
        .unwrap_or(source_frame_count >= MAX_FRAMES);
    let frame_count = frames.len();
    Ok(VideoSample {
        duration_secs,
        frame_count,
        source_frame_count,
        frames,
        truncated,
        downsampled,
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

async fn stream_url(url: &str) -> anyhow::Result<String> {
    let output = run(
        Command::new("yt-dlp").args([
            "--no-playlist",
            "--no-progress",
            "-f",
            FORMAT_SELECTOR,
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

fn select_frames(frames: Vec<(String, Vec<u8>)>) -> Vec<VideoFrame> {
    let len = frames.len();
    if len <= MAX_READ_FRAMES {
        return frames
            .into_iter()
            .enumerate()
            .map(|(index, (mime, data))| VideoFrame {
                mime,
                data,
                second: index as u64,
            })
            .collect();
    }
    let last = len - 1;
    let intervals = MAX_READ_FRAMES - 1;
    (0..MAX_READ_FRAMES)
        .map(|pick| {
            let index = if pick == intervals {
                last
            } else {
                (pick * last + intervals / 2) / intervals
            };
            let (mime, data) = frames[index].clone();
            VideoFrame {
                mime,
                data,
                second: index as u64,
            }
        })
        .collect()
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
    if sample.downsampled {
        out.push_str(&format!(
            " {} one-second candidate frames were downsampled to {} evenly spaced readings.",
            sample.source_frame_count, sample.frame_count
        ));
    }
    if sample.truncated {
        out.push_str(&format!(
            " Only the first {} seconds were captured; later video was not read.",
            sample.source_frame_count
        ));
    }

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
    fn format_selector_uses_width_and_keeps_video_fallbacks() {
        assert!(FORMAT_SELECTOR.contains("width<=640"));
        assert!(FORMAT_SELECTOR.contains("worstvideo"));
    }

    #[test]
    fn long_samples_are_evenly_downsampled_to_the_reading_budget() {
        let raw = (0..63)
            .map(|_| ("image/jpeg".to_string(), vec![1]))
            .collect::<Vec<_>>();
        let picked = select_frames(raw);
        assert_eq!(picked.len(), MAX_READ_FRAMES);
        assert_eq!(picked.first().unwrap().second, 0);
        assert_eq!(picked.last().unwrap().second, 62);
        assert!(
            picked
                .windows(2)
                .all(|pair| pair[0].second < pair[1].second)
        );
    }

    #[test]
    fn the_sample_note_states_seconds_and_truncation() {
        let sample = VideoSample {
            duration_secs: Some(600),
            frame_count: MAX_READ_FRAMES,
            source_frame_count: MAX_FRAMES,
            frames: (0..MAX_READ_FRAMES).map(|i| frame(i as u64)).collect(),
            truncated: true,
            downsampled: true,
        };
        let note = sample.note();
        assert!(note.contains("one frame per second"));
        assert!(note.contains("seconds 0, 1, 2"));
        assert!(note.contains("truncated"));
        assert!(note.contains("120-frame capture cap"));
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
            duration_secs: Some(6),
            frame_count: 5,
            source_frame_count: 5,
            frames: (0..5).map(frame).collect(),
            truncated: false,
            downsampled: false,
        };
        let readings = "second 0: A red alarm clock with number 5.\nsecond 1: A red alarm clock with number 4.\nsecond 2: A red alarm clock with number 3.\nsecond 3: A red alarm clock with number 2.\nsecond 4: A red alarm clock with number 1.";
        let answer = grounded_video_answer(&sample, readings);
        assert!(answer.contains("seconds 0, 1, 2, 3, 4"));
        assert!(answer.contains("5, 4, 3, 2, 1"));
        assert!(answer.contains("second 4"));
    }
}
