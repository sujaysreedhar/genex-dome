use anyhow::{Context, Result};
use image::RgbaImage;
use rodio::Source;
use std::{
    io::{BufReader, Read},
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};

#[derive(Clone)]
pub(crate) struct LoadControl {
    cancelled: Arc<AtomicBool>,
    deadline: Instant,
    child: Arc<Mutex<Option<Child>>>,
    /// The active child starts helpers of its own, so stopping it must stop its whole tree.
    tree: Arc<AtomicBool>,
}
/// Stop a subprocess. `tree` also stops its descendants: yt-dlp's single-file build runs
/// the real resolver (and a JavaScript runtime) as children that outlive the parent on Windows.
fn kill_child(child: &mut Child, tree: bool) {
    #[cfg(windows)]
    if tree {
        use std::os::windows::process::CommandExt;
        let system = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        let _ = Command::new(system.join("System32").join("taskkill.exe"))
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x08000000)
            .status();
    }
    #[cfg(not(windows))]
    let _ = tree;
    let _ = child.kill();
}
impl LoadControl {
    fn new(timeout: Duration) -> Self {
        Self {
            cancelled: Arc::new(AtomicBool::new(false)),
            deadline: Instant::now() + timeout,
            child: Arc::new(Mutex::new(None)),
            tree: Arc::new(AtomicBool::new(false)),
        }
    }
    fn check(&self) -> Result<()> {
        anyhow::ensure!(
            !self.cancelled.load(Ordering::Acquire),
            "Media load cancelled"
        );
        anyhow::ensure!(
            Instant::now() < self.deadline,
            "Media load timed out. Check the source and retry."
        );
        Ok(())
    }
    pub(crate) fn output(&self, cmd: &mut Command) -> Result<Output> {
        self.run(cmd, false)
    }
    /// As `output`, for tools that start helper processes of their own.
    pub(crate) fn output_tree(&self, cmd: &mut Command) -> Result<Output> {
        self.run(cmd, true)
    }
    fn run(&self, cmd: &mut Command, tree: bool) -> Result<Output> {
        let mut active = self.child.lock().unwrap();
        self.check()?;
        self.tree.store(tree, Ordering::Release);
        // Only a failed start means the tool is absent; timeouts and cancels keep their own text.
        let mut child = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| {
                format!(
                    "Could not start {}. Run scripts/install-media.ps1, or put the media tools beside the application or in PATH.",
                    Path::new(cmd.get_program())
                        .file_stem()
                        .unwrap_or(cmd.get_program())
                        .to_string_lossy()
                )
            })?;
        let mut stdout = child.stdout.take().context("No subprocess stdout")?;
        let mut stderr = child.stderr.take().context("No subprocess stderr")?;
        *active = Some(child);
        drop(active);
        // Drain both pipes while polling, so a full pipe cannot hide cancellation.
        let out = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            stdout.read_to_end(&mut bytes).map(|_| bytes)
        });
        let err = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            stderr.read_to_end(&mut bytes).map(|_| bytes)
        });
        let status = loop {
            if let Err(error) = self.check() {
                break Err(error);
            }
            let waited = self
                .child
                .lock()
                .unwrap()
                .as_mut()
                .context("Media process disappeared")?
                .try_wait();
            match waited {
                Ok(Some(status)) => break Ok(status),
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                Err(error) => break Err(error.into()),
            }
        };
        let mut active = self.child.lock().unwrap();
        if let Some(child) = active.as_mut() {
            if status.is_err() {
                kill_child(child, tree);
            }
            let _ = child.wait();
        }
        *active = None;
        drop(active);
        // On cancel or timeout the readers are left to finish on their own: a surviving
        // helper could hold the pipes open and would otherwise delay the error indefinitely.
        let status = status?;
        let stdout = out
            .join()
            .map_err(|_| anyhow::anyhow!("Media output reader failed"))?;
        let stderr = err
            .join()
            .map_err(|_| anyhow::anyhow!("Media error reader failed"))?;
        Ok(Output {
            status,
            stdout: stdout?,
            stderr: stderr?,
        })
    }
}

pub struct LoadJob {
    control: LoadControl,
    receiver: mpsc::Receiver<Result<(MediaInfo, RgbaImage)>>,
}
impl LoadJob {
    pub fn start(target: String, seek: f64, max_height: u32) -> Self {
        let control = LoadControl::new(Duration::from_secs(30));
        let worker = control.clone();
        let (tx, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(load_controlled(&target, seek, max_height, &worker));
        });
        Self { control, receiver }
    }
    pub fn poll(&self) -> Option<Result<(MediaInfo, RgbaImage)>> {
        match self.receiver.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err(anyhow::anyhow!(
                "Media loader stopped unexpectedly. Retry loading the source."
            ))),
        }
    }
}
impl Drop for LoadJob {
    fn drop(&mut self) {
        self.control.cancelled.store(true, Ordering::Release);
        // Kill synchronously as well: application exit must not outrun the worker's poll.
        if let Some(child) = self.control.child.lock().unwrap().as_mut() {
            kill_child(child, self.control.tree.load(Ordering::Acquire));
            let _ = child.wait();
        }
    }
}

/// Largest texture side the renderer accepts; stills beyond it are scaled down on load.
static MAX_TEXTURE_SIZE: AtomicU32 = AtomicU32::new(16384);
pub fn set_max_texture_size(size: u32) {
    MAX_TEXTURE_SIZE.store(size.clamp(1024, 16384), Ordering::Relaxed);
}

pub(crate) fn tool_path(tool: &str) -> Option<PathBuf> {
    let exe = if cfg!(windows) {
        format!("{tool}.exe")
    } else {
        tool.to_owned()
    };
    // Tools are looked up beside the application, never in the working directory:
    // a show folder must not be able to supply its own ffmpeg.exe.
    let mut locations = Vec::new();
    if let Ok(p) = std::env::current_exe() {
        if let Some(parent) = p.parent() {
            locations.push(parent.join(&exe));
            locations.push(parent.join("tools").join(&exe));
            // A development build runs from target/<profile>; its tools are in the checkout.
            locations.extend(
                parent
                    .ancestors()
                    .skip(1)
                    .take(3)
                    .map(|folder| folder.join(".tools").join("media").join(&exe)),
            );
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        locations.extend(std::env::split_paths(&path).map(|folder| folder.join(&exe)));
    }
    let base = std::env::current_dir().ok()?;
    locations
        .into_iter()
        .find(|path| path.is_file())
        .map(|path| {
            if path.is_relative() {
                base.join(path)
            } else {
                path
            }
        })
}
pub fn command(tool: &str) -> Command {
    let exe = if cfg!(windows) {
        format!("{tool}.exe")
    } else {
        tool.to_owned()
    };
    let mut cmd = Command::new(tool_path(tool).unwrap_or_else(|| PathBuf::from(exe)));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd
}
pub fn is_image(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        [
            "png", "jpg", "jpeg", "tga", "bmp", "tif", "tiff", "webp", "gif",
        ]
        .contains(&e.to_lowercase().as_str())
    })
}
pub fn is_media(path: &Path) -> bool {
    is_image(path)
        || path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
            ["mp4", "mov", "mkv", "avi", "webm", "m4v", "mpg", "mpeg"]
                .contains(&e.to_lowercase().as_str())
        })
}
pub fn runtime_status() -> String {
    let ffmpeg = match command("ffmpeg").arg("-version").output() {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
            .lines()
            .next()
            .unwrap_or("FFmpeg available")
            .to_string(),
        _ => "FFmpeg missing · images and calibration work; install runtime for movies".into(),
    };
    let resolver = if tool_path("yt-dlp").is_some() {
        "yt-dlp available"
    } else {
        "yt-dlp missing"
    };
    let runtimes: Vec<_> = ["deno", "node"]
        .into_iter()
        .filter(|name| tool_path(name).is_some())
        .collect();
    let javascript = if runtimes.is_empty() {
        "JavaScript runtime missing; run scripts/install-media.ps1 -YouTubeOnly".into()
    } else {
        format!("JavaScript runtimes: {}", runtimes.join(", "))
    };
    format!("{ffmpeg}\n{resolver}\n{javascript}")
}
#[derive(Clone, Debug)]
pub struct MediaInfo {
    /// Original input, retained so paused seeks can resolve fresh video/audio URLs together.
    pub source: String,
    pub target: String,
    pub headers: Vec<(String, String)>,
    pub audio_source: Option<crate::youtube::MediaInput>,
    pub width: u32,
    pub height: u32,
    pub duration: f64,
    pub frame_rate: f64,
    pub is_video: bool,
    pub has_audio: bool,
}
impl MediaInfo {
    pub fn video_input(&self, cmd: &mut Command) {
        crate::youtube::configure_input(cmd, &self.target, &self.headers);
    }
    pub fn audio_input(&self, cmd: &mut Command) {
        if let Some(audio) = &self.audio_source {
            audio.configure(cmd);
        } else {
            self.video_input(cmd);
        }
    }
}
pub fn probe(target: &str) -> Result<MediaInfo> {
    probe_controlled(target, &LoadControl::new(Duration::from_secs(30)))
}
fn probe_controlled(target: &str, control: &LoadControl) -> Result<MediaInfo> {
    let resolved = if crate::youtube::is_youtube_url(target) {
        crate::youtube::resolve(target, control)?
    } else {
        crate::youtube::ResolvedMedia {
            video: crate::youtube::MediaInput {
                target: target.into(),
                headers: vec![],
            },
            audio: None,
        }
    };
    let mut cmd = command("ffprobe");
    cmd.args([
        "-v",
        "error",
        "-show_entries",
        "stream=codec_type,width,height,avg_frame_rate:stream_side_data=rotation:format=duration",
        "-of",
        "json",
    ]);
    resolved.video.configure(&mut cmd);
    let out = control.output(&mut cmd)?;
    anyhow::ensure!(
        out.status.success(),
        "Cannot open media: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&out.stdout)?;
    let streams = json["streams"].as_array().context("Media has no streams")?;
    let video = streams
        .iter()
        .find(|s| s["codec_type"] == "video")
        .context("Media has no video track")?;
    let mut width = video["width"].as_u64().context("No video width")? as u32;
    let mut height = video["height"].as_u64().context("No video height")? as u32;
    // FFmpeg applies display rotation while decoding, so a quarter turn swaps the frame size.
    let rotation = video["side_data_list"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(|side| {
            side["rotation"]
                .as_f64()
                .or_else(|| side["rotation"].as_str()?.parse().ok())
        })
        .unwrap_or(0.);
    if rotation.is_finite() && (rotation.round() as i64).rem_euclid(180) == 90 {
        std::mem::swap(&mut width, &mut height);
    }
    anyhow::ensure!(
        width > 0 && height > 0 && width <= 16384 && height <= 16384,
        "Unsupported video dimensions"
    );
    let duration = json["format"]["duration"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0.);
    Ok(MediaInfo {
        source: target.into(),
        target: resolved.video.target,
        headers: resolved.video.headers,
        width,
        height,
        duration,
        frame_rate: parse_frame_rate(video["avg_frame_rate"].as_str().unwrap_or("")),
        is_video: true,
        has_audio: resolved.audio.is_some() || streams.iter().any(|s| s["codec_type"] == "audio"),
        audio_source: resolved.audio,
    })
}
pub fn load(target: &str, seek: f64, max_height: u32) -> Result<(MediaInfo, RgbaImage)> {
    load_controlled(
        target,
        seek,
        max_height,
        &LoadControl::new(Duration::from_secs(30)),
    )
}
fn load_controlled(
    target: &str,
    seek: f64,
    max_height: u32,
    control: &LoadControl,
) -> Result<(MediaInfo, RgbaImage)> {
    control.check()?;
    let network = crate::bundle::is_network(Path::new(target));
    // A network still is fetched through FFmpeg; its extension sits before any query string.
    let still = is_image(Path::new(target.split(['?', '#']).next().unwrap_or(target)));
    if still && !network {
        let mut image = image::ImageReader::open(target)?
            .with_guessed_format()?
            .decode()?
            .to_rgba8();
        control.check()?;
        let limit = MAX_TEXTURE_SIZE.load(Ordering::Relaxed);
        let longest = image.width().max(image.height());
        if longest > limit {
            // The GPU would reject the upload and keep showing the previous source.
            let scale = limit as f64 / longest as f64;
            image = image::imageops::resize(
                &image,
                ((image.width() as f64 * scale) as u32).max(1),
                ((image.height() as f64 * scale) as u32).max(1),
                image::imageops::FilterType::Triangle,
            );
        }
        let info = MediaInfo {
            source: target.into(),
            target: target.into(),
            headers: vec![],
            audio_source: None,
            width: image.width(),
            height: image.height(),
            duration: 0.,
            frame_rate: 0.,
            is_video: false,
            has_audio: false,
        };
        control.check()?;
        return Ok((info, image));
    }
    let mut info = probe_controlled(target, control)?;
    if still {
        info.is_video = false;
        info.has_audio = false;
        info.audio_source = None;
        info.duration = 0.;
        info.frame_rate = 0.;
    }
    let (w, h) = decode_size(&info, max_height);
    let mut cmd = command("ffmpeg");
    cmd.args(["-v", "error", "-ss", &seek.to_string()]);
    info.video_input(&mut cmd);
    let out = control.output(cmd.args([
        "-map",
        "0:v:0",
        "-frames:v",
        "1",
        "-vf",
        &scale_filter(&info, w, h),
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgba",
        "pipe:1",
    ]))?;
    anyhow::ensure!(
        out.status.success(),
        "Video preview: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let image =
        RgbaImage::from_raw(w, h, out.stdout).context("Video preview was empty or truncated")?;
    Ok((info, image))
}
pub fn decode_size(info: &MediaInfo, max_height: u32) -> (u32, u32) {
    let h = info.height.min(max_height.max(64));
    let w = ((info.width as f64 * h as f64 / info.height as f64).round() as u32).max(1);
    (w, h)
}
/// Bilinear is enough when shrinking for playback and costs about half of the default bicubic.
fn scale_filter(info: &MediaInfo, w: u32, h: u32) -> String {
    if w < info.width || h < info.height {
        format!("scale={w}:{h}:flags=bilinear")
    } else {
        format!("scale={w}:{h}")
    }
}
pub fn parse_frame_rate(value: &str) -> f64 {
    let rate = value
        .split_once('/')
        .and_then(|(n, d)| Some(n.parse::<f64>().ok()? / d.parse::<f64>().ok()?))
        .or_else(|| value.parse::<f64>().ok())
        .unwrap_or(30.);
    if rate.is_finite() && (1. ..=240.).contains(&rate) {
        rate
    } else {
        30.
    }
}
#[derive(Default)]
struct FrameCounters {
    decoded: AtomicU64,
    presented: AtomicU64,
    late: AtomicU64,
    overwritten: AtomicU64,
}
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct DecoderStats {
    pub width: u32,
    pub height: u32,
    pub source_fps: f64,
    pub elapsed_seconds: f64,
    pub decoded: u64,
    pub presented: u64,
    pub dropped_late: u64,
    pub dropped_unpresented: u64,
}
impl DecoderStats {
    pub fn decoded_fps(&self) -> f64 {
        self.decoded as f64 / self.elapsed_seconds.max(0.001)
    }
    pub fn presented_fps(&self) -> f64 {
        self.presented as f64 / self.elapsed_seconds.max(0.001)
    }
}

/// Called from the decode thread whenever there is something new for the UI to pick up.
pub type Waker = Arc<dyn Fn() + Send + Sync>;

pub struct Decoder {
    child: Arc<Mutex<Child>>,
    cancel: Arc<AtomicBool>,
    pub latest: Arc<Mutex<Option<RgbaImage>>>,
    pub ended: Arc<AtomicBool>,
    pub position: Arc<AtomicU64>,
    pub error: Arc<Mutex<Option<String>>>,
    clock: Arc<Mutex<Option<(f64, Instant)>>>,
    counters: Arc<FrameCounters>,
    first_frame: Arc<Mutex<Option<Instant>>>,
    /// Frame buffers handed back by the consumer, so steady playback allocates nothing.
    pool: Arc<Mutex<Vec<Vec<u8>>>>,
    waker: Arc<Mutex<Option<Waker>>>,
    size: [u32; 2],
    frame_rate: f64,
    speed: f32,
}
/// Buffers kept for reuse: one being filled, one in the mailbox, one on screen.
const POOL_LIMIT: usize = 3;
/// A decoder that cannot keep up still shows a frame at least this often.
const MAX_FRAME_GAP: Duration = Duration::from_millis(100);
/// Clock corrections beyond this are jumps (seeks); smaller ones are audio-callback jitter.
const CLOCK_JUMP_SECONDS: f64 = 0.05;

impl Decoder {
    pub fn video(info: &MediaInfo, start: f64, speed: f32, max_height: u32) -> Result<Self> {
        let (w, h) = decode_size(info, max_height);
        let fps = if info.frame_rate.is_finite() && (1. ..=240.).contains(&info.frame_rate) {
            info.frame_rate
        } else {
            30.
        };
        let mut cmd = command("ffmpeg");
        cmd.args(["-v", "error", "-ss", &start.to_string()]);
        info.video_input(&mut cmd);
        cmd.args([
            "-map",
            "0:v:0",
            "-an",
            "-vf",
            &format!("fps={fps},{}", scale_filter(info, w, h)),
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "pipe:1",
        ]);
        Self::spawn(cmd, [w, h], start, speed, fps, false)
    }
    pub fn capture(rect: [i32; 4], fps: u32) -> Result<Self> {
        anyhow::ensure!(
            rect[2] > 0 && rect[3] > 0 && rect[2] <= 8192 && rect[3] <= 8192,
            "Capture width and height must be 1–8192"
        );
        anyhow::ensure!((1..=240).contains(&fps), "Capture FPS must be 1–240");
        let mut cmd = command("ffmpeg");
        cmd.args(["-v", "error"]);
        #[cfg(windows)]
        cmd.args([
            "-f",
            "gdigrab",
            "-framerate",
            &fps.to_string(),
            "-offset_x",
            &rect[0].to_string(),
            "-offset_y",
            &rect[1].to_string(),
            "-video_size",
            &format!("{}x{}", rect[2], rect[3]),
            "-draw_mouse",
            "0",
            "-i",
            "desktop",
        ]);
        #[cfg(target_os = "linux")]
        cmd.args([
            "-f",
            "x11grab",
            "-framerate",
            &fps.to_string(),
            "-video_size",
            &format!("{}x{}", rect[2], rect[3]),
            "-i",
            &format!(
                "{}+{},{}",
                std::env::var("DISPLAY").unwrap_or_else(|_| ":0.0".into()),
                rect[0],
                rect[1]
            ),
        ]);
        #[cfg(target_os = "macos")]
        anyhow::bail!(
            "macOS capture requires a platform capture provider; not enabled in this build"
        );
        cmd.args(["-an", "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"]);
        Self::spawn(
            cmd,
            [rect[2] as u32, rect[3] as u32],
            0.,
            1.,
            fps as f64,
            true,
        )
    }
    fn spawn(
        mut cmd: Command,
        size: [u32; 2],
        start: f64,
        speed: f32,
        frame_rate: f64,
        live: bool,
    ) -> Result<Self> {
        let [w, h] = size;
        anyhow::ensure!(
            speed.is_finite() && speed > 0.,
            "Playback speed must be positive"
        );
        let mut child = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .stdin(Stdio::null())
            .spawn()
            .context("Could not start FFmpeg decoder")?;
        let mut stdout = child.stdout.take().context("No decoder output")?;
        let mut stderr = child.stderr.take().context("No decoder log")?;
        let child = Arc::new(Mutex::new(child));
        let cancel = Arc::new(AtomicBool::new(false));
        let latest = Arc::new(Mutex::new(None));
        let ended = Arc::new(AtomicBool::new(false));
        let position = Arc::new(AtomicU64::new(start.to_bits()));
        let error = Arc::new(Mutex::new(None));
        let clock = Arc::new(Mutex::new(None));
        let counters = Arc::new(FrameCounters::default());
        let first_frame = Arc::new(Mutex::new(None));
        let pool = Arc::new(Mutex::new(Vec::new()));
        let waker: Arc<Mutex<Option<Waker>>> = Arc::new(Mutex::new(None));
        // FFmpeg also logs recoverable stream warnings here; whether they matter is decided
        // by its exit status once the stream ends.
        let error_reader = std::thread::spawn(move || {
            let mut log = String::new();
            let _ = stderr.read_to_string(&mut log);
            log
        });
        let shared = (
            child.clone(),
            cancel.clone(),
            latest.clone(),
            ended.clone(),
            position.clone(),
            error.clone(),
            clock.clone(),
            counters.clone(),
            first_frame.clone(),
            pool.clone(),
            waker.clone(),
        );
        std::thread::spawn(move || {
            let (
                child,
                cancel,
                latest,
                ended,
                position,
                error,
                clock,
                counters,
                first_frame,
                pool,
                waker,
            ) = shared;
            let wake = || {
                // Clone out of the lock: the callback may itself take locks.
                let waker = waker.lock().unwrap().clone();
                if let Some(waker) = waker {
                    waker();
                }
            };
            let bytes = w as usize * h as usize * 4;
            let mut frame = vec![0u8; bytes];
            let mut frame_index = 0u64;
            let mut last_presented = Instant::now();
            while !cancel.load(Ordering::Relaxed) {
                if stdout.read_exact(&mut frame).is_err() {
                    break;
                }
                first_frame.lock().unwrap().get_or_insert_with(Instant::now);
                counters.decoded.fetch_add(1, Ordering::Relaxed);
                let pts = start + frame_index as f64 / frame_rate;
                frame_index += 1;
                let current_time = || {
                    let mut clock = clock.lock().unwrap();
                    let (position, epoch) = *clock.get_or_insert_with(|| (start, Instant::now()));
                    position + epoch.elapsed().as_secs_f64() * speed as f64
                };
                // Sleep until the frame is due, in slices short enough to notice a cancel or
                // a master-clock correction.
                while !live && !cancel.load(Ordering::Relaxed) {
                    let ahead = (pts - current_time()) / speed as f64;
                    if ahead <= 0. {
                        break;
                    }
                    std::thread::sleep(Duration::from_secs_f64(ahead.clamp(0.0005, 0.010)));
                }
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                // Catch up to the master clock without displaying a burst of late frames, but
                // never starve the output: a decoder slower than real time is late on every
                // frame and would otherwise freeze the picture for good.
                if !live
                    && current_time() - pts > 1. / frame_rate
                    && last_presented.elapsed() < MAX_FRAME_GAP
                {
                    counters.late.fetch_add(1, Ordering::Relaxed);
                    position.store(pts.to_bits(), Ordering::Relaxed);
                    continue;
                }
                // Hand the frame over and continue into a recycled buffer; `read_exact`
                // overwrites every byte, so a reused buffer needs no clearing.
                let next = pool
                    .lock()
                    .unwrap()
                    .pop()
                    .filter(|buffer: &Vec<u8>| buffer.len() == bytes)
                    .unwrap_or_else(|| vec![0; bytes]);
                let image = RgbaImage::from_raw(w, h, std::mem::replace(&mut frame, next));
                let replaced = std::mem::replace(&mut *latest.lock().unwrap(), image);
                if let Some(unseen) = replaced {
                    counters.overwritten.fetch_add(1, Ordering::Relaxed);
                    let mut pool = pool.lock().unwrap();
                    if pool.len() < POOL_LIMIT {
                        pool.push(unseen.into_raw());
                    }
                }
                position.store(pts.to_bits(), Ordering::Relaxed);
                last_presented = Instant::now();
                wake();
            }
            let log = error_reader.join().unwrap_or_default();
            if !cancel.load(Ordering::Relaxed) {
                // The stream closed by itself. Wait briefly for the exit status.
                let deadline = Instant::now() + Duration::from_secs(1);
                let status = loop {
                    match child.lock().unwrap().try_wait() {
                        Ok(Some(status)) => break Some(status),
                        Ok(None) if Instant::now() < deadline => {}
                        _ => break None,
                    }
                    std::thread::sleep(Duration::from_millis(10));
                };
                let failed = status.is_some_and(|status| !status.success());
                let silent_failure = frame_index == 0 && !log.trim().is_empty();
                if (failed || silent_failure) && !cancel.load(Ordering::Relaxed) {
                    let detail = log_tail(&log);
                    *error.lock().unwrap() = Some(if detail.is_empty() {
                        "The FFmpeg decoder stopped unexpectedly.".into()
                    } else {
                        detail
                    });
                }
            }
            ended.store(true, Ordering::Relaxed);
            wake();
        });
        Ok(Self {
            child,
            cancel,
            latest,
            ended,
            position,
            error,
            clock,
            counters,
            first_frame,
            pool,
            waker,
            size,
            frame_rate,
            speed,
        })
    }
    pub fn position(&self) -> f64 {
        f64::from_bits(self.position.load(Ordering::Relaxed))
    }
    pub fn take_frame(&self) -> Option<RgbaImage> {
        let frame = self.latest.lock().unwrap().take();
        if frame.is_some() {
            self.counters.presented.fetch_add(1, Ordering::Relaxed);
        }
        frame
    }
    /// Return a displayed frame's buffer for reuse by the decode thread.
    pub fn recycle(&self, frame: RgbaImage) {
        if frame.dimensions() == (self.size[0], self.size[1]) {
            let mut pool = self.pool.lock().unwrap();
            if pool.len() < POOL_LIMIT {
                pool.push(frame.into_raw());
            }
        }
    }
    /// Ask to be told when a frame is ready or the stream ends, instead of polling.
    pub fn set_waker(&self, waker: Waker) {
        *self.waker.lock().unwrap() = Some(waker);
    }
    pub fn stats(&self) -> DecoderStats {
        DecoderStats {
            width: self.size[0],
            height: self.size[1],
            source_fps: self.frame_rate,
            elapsed_seconds: self
                .first_frame
                .lock()
                .unwrap()
                .map_or(0., |start| start.elapsed().as_secs_f64()),
            decoded: self.counters.decoded.load(Ordering::Relaxed),
            presented: self.counters.presented.load(Ordering::Relaxed),
            dropped_late: self.counters.late.load(Ordering::Relaxed),
            dropped_unpresented: self.counters.overwritten.load(Ordering::Relaxed),
        }
    }
    /// Follow the audio clock. Its position advances in device-buffer steps, so small
    /// differences are eased in rather than copied, which would jitter the frame cadence.
    pub fn sync_to_audio(&self, position: f64) {
        if !position.is_finite() {
            return;
        }
        let mut clock = self.clock.lock().unwrap();
        let now = Instant::now();
        *clock = Some(match *clock {
            Some((base, epoch)) => {
                let current = base + epoch.elapsed().as_secs_f64() * self.speed as f64;
                let error = position - current;
                if error.abs() > CLOCK_JUMP_SECONDS {
                    (position, now)
                } else {
                    (current + error * 0.1, now)
                }
            }
            None => (position, now),
        });
    }
}
/// The last few lines of a subprocess log: enough to act on, short enough to display.
fn log_tail(log: &str) -> String {
    let lines: Vec<_> = log
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let mut tail = lines[lines.len().saturating_sub(3)..].join("\n");
    if tail.len() > 400 {
        let cut = (0..=400)
            .rev()
            .find(|i| tail.is_char_boundary(*i))
            .unwrap_or(0);
        tail.truncate(cut);
        tail.push('…');
    }
    tail
}
impl Drop for Decoder {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

pub struct Audio {
    pub stream: rodio::OutputStream,
    pub sink: rodio::Sink,
    child: Child,
    start_position: f64,
    speed: f32,
}
struct PcmSource {
    reader: BufReader<std::process::ChildStdout>,
}
impl Iterator for PcmSource {
    type Item = i16;
    fn next(&mut self) -> Option<i16> {
        let mut bytes = [0; 2];
        self.reader.read_exact(&mut bytes).ok()?;
        Some(i16::from_le_bytes(bytes))
    }
}
impl Source for PcmSource {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> u16 {
        2
    }
    fn sample_rate(&self) -> u32 {
        48000
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}
impl Audio {
    pub fn start(info: &MediaInfo, position: f64, speed: f32, volume: f32) -> Result<Self> {
        let (stream, handle) =
            rodio::OutputStream::try_default().context("No audio output device")?;
        let sink = rodio::Sink::try_new(&handle)?;
        let mut cmd = command("ffmpeg");
        cmd.args(["-v", "error", "-ss", &position.to_string()]);
        info.audio_input(&mut cmd);
        let mut child = cmd
            .args([
                "-map", "0:a:0", "-vn", "-f", "s16le", "-ac", "2", "-ar", "48000", "pipe:1",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        sink.set_volume(volume);
        sink.set_speed(speed);
        sink.append(PcmSource {
            reader: BufReader::with_capacity(65536, child.stdout.take().unwrap()),
        });
        Ok(Self {
            stream,
            sink,
            child,
            start_position: position,
            speed,
        })
    }
    pub fn position(&self) -> f64 {
        self.start_position + self.sink.get_pos().as_secs_f64() * self.speed as f64
    }
}
impl Drop for Audio {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.sink.stop();
    }
}

#[cfg(test)]
mod process_tests {
    use super::*;
    #[test]
    fn audio_decode_uses_the_resolved_audio_input_and_its_headers() {
        let mut info = MediaInfo {
            source: "https://www.youtube.com/watch?v=test".into(),
            target: "https://cdn.example/video".into(),
            headers: vec![("User-Agent".into(), "video-agent".into())],
            audio_source: Some(crate::youtube::MediaInput {
                target: "https://cdn.example/audio".into(),
                headers: vec![("User-Agent".into(), "audio-agent".into())],
            }),
            width: 128,
            height: 64,
            duration: 1.,
            frame_rate: 30.,
            is_video: true,
            has_audio: true,
        };
        let args = |cmd: &Command| {
            cmd.get_args()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        let mut video = Command::new("ffmpeg");
        info.video_input(&mut video);
        assert!(args(&video).contains(&"https://cdn.example/video".into()));
        let mut audio = Command::new("ffmpeg");
        info.audio_input(&mut audio);
        let audio_args = args(&audio);
        assert!(audio_args.contains(&"https://cdn.example/audio".into()));
        assert!(audio_args.contains(&"User-Agent: audio-agent\r\n".into()));
        assert!(!audio_args.contains(&info.target));
        info.audio_source = None;
        let mut combined = Command::new("ffmpeg");
        info.audio_input(&mut combined);
        assert_eq!(args(&combined), args(&video));
    }
    #[test]
    fn child_waits() {
        if std::env::var_os("GENEX_TEST_WAIT_CHILD").is_some() {
            std::thread::sleep(Duration::from_secs(30));
        }
    }
    fn waiting_child() -> Command {
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args([
            "--exact",
            "media::process_tests::child_waits",
            "--nocapture",
        ])
        .env("GENEX_TEST_WAIT_CHILD", "1");
        cmd
    }
    #[test]
    fn subprocess_timeout_is_bounded_and_reaped() {
        let control = LoadControl::new(Duration::from_millis(150));
        let start = Instant::now();
        let error = control.output(&mut waiting_child()).unwrap_err();
        assert!(error.to_string().contains("timed out"));
        assert!(start.elapsed() < Duration::from_secs(3));
    }
    #[test]
    fn subprocess_cancellation_is_bounded_and_reaped() {
        let control = LoadControl::new(Duration::from_secs(10));
        let token = control.cancelled.clone();
        let cancel = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            token.store(true, Ordering::Release);
        });
        let start = Instant::now();
        let error = control.output(&mut waiting_child()).unwrap_err();
        cancel.join().unwrap();
        assert!(error.to_string().contains("cancelled"));
        assert!(start.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn dropping_load_job_reaps_its_active_process_before_returning() {
        let control = LoadControl::new(Duration::from_secs(5));
        let worker_control = control.clone();
        let worker = std::thread::spawn(move || worker_control.output(&mut waiting_child()));
        let deadline = Instant::now() + Duration::from_secs(3);
        while control.child.lock().unwrap().is_none() {
            assert!(Instant::now() < deadline, "Child did not start");
            std::thread::sleep(Duration::from_millis(5));
        }
        let (_tx, receiver) = mpsc::channel();
        let job = LoadJob {
            control: control.clone(),
            receiver,
        };
        drop(job);
        if let Some(child) = control.child.lock().unwrap().as_mut() {
            assert!(
                child.try_wait().unwrap().is_some(),
                "Drop returned with a running subprocess"
            );
        }
        assert!(worker.join().unwrap().is_err());
    }
}
