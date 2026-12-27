mod inspector;
mod show_ui;
mod theme;

use crate::{
    calibration::MeshHistory,
    media::{self, Decoder},
    mesh::WarpMesh,
    playback::{Playback, Preloader},
    prefs::Prefs,
    projection::{self, Pattern},
    renderer::{self, Renderer},
    show::{self, Sequencer},
    state::{Output, PlaylistItem, Projection, Session, Stereo, View},
};
use eframe::{
    egui::{self, Color32, RichText, Vec2},
    glow,
};
use image::RgbaImage;
use std::{
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Mutex},
    time::{Duration, Instant},
};
use theme::{Icon, Tone, ACCENT};

#[derive(Default)]
pub struct Launch {
    pub session: Session,
    pub session_path: Option<PathBuf>,
    pub autoplay: bool,
    pub projector: bool,
    pub fullscreen: bool,
    pub projector_windowed: bool,
    pub screenshot: Option<PathBuf>,
    pub screenshot_on_show_end: bool,
    pub gpu_check: Option<PathBuf>,
    pub panel: Option<String>,
    /// Startup detail worth stating once, such as an automatically loaded calibration.
    pub notice: Option<String>,
    /// Non-fatal startup problem, shown as a dismissible banner.
    pub warning: Option<String>,
}
#[derive(PartialEq, Eq, Clone, Copy)]
enum Tab {
    Projection,
    Calibration,
    Output,
    Show,
}
impl Tab {
    fn from_name(name: Option<&str>) -> Self {
        match name {
            Some("calibration") => Self::Calibration,
            Some("output") => Self::Output,
            Some("show") => Self::Show,
            _ => Self::Projection,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Projection => "projection",
            Self::Calibration => "calibration",
            Self::Output => "output",
            Self::Show => "show",
        }
    }
}
/// Playlist edits are collected while the list is drawn and applied afterwards.
enum LibraryAction {
    Choose(usize),
    Move(usize, usize),
    Duplicate(usize),
    Replace(usize),
    Remove(usize),
}
enum SessionAction {
    Open,
    OpenRecent(PathBuf),
    Save,
    SaveAs,
}
/// Which local assets are present, refreshed off the per-frame path.
#[derive(Default)]
struct Assets {
    missing: Vec<bool>,
    report: crate::bundle::AssetReport,
    checked: Option<Instant>,
    dirty: bool,
}

const MEDIA_EXTENSIONS: [&str; 17] = [
    "png", "jpg", "jpeg", "tga", "bmp", "webp", "tif", "tiff", "gif", "mp4", "mov", "mkv", "avi",
    "webm", "m4v", "mpg", "mpeg",
];
const PATTERNS: [(Pattern, &str); 4] = [
    (Pattern::Panorama, "Night horizon"),
    (Pattern::PolarGrid, "Polar grid"),
    (Pattern::CartesianGrid, "Cartesian grid"),
    (Pattern::ColourBars, "Colour bars"),
];

pub struct DomeApp {
    pub session: Session,
    session_path: Option<PathBuf>,
    prefs: Prefs,
    /// `None` during automated captures, which must not read or change user preferences.
    prefs_path: Option<PathBuf>,
    renderer: Arc<Mutex<Renderer>>,
    gl: Arc<glow::Context>,
    frame: RgbaImage,
    playback: Playback,
    preloader: Preloader,
    sequencer: Sequencer,
    last_tick: Instant,
    cue_base: crate::state::CueView,
    bundle_job: Option<mpsc::Receiver<anyhow::Result<crate::bundle::BundleReport>>>,
    bundle_name: String,
    diagnostics: crate::diagnostics::Diagnostics,
    mesh_history: MeshHistory,
    candidate_mesh: Option<WarpMesh>,
    assets: Assets,
    preview_source: bool,
    status: String,
    status_seen: String,
    status_changed: Instant,
    error: Option<String>,
    /// Startup notice held back until the first media load reports, which rewrites `status`.
    startup_notice: Option<String>,
    tab: Tab,
    projector: bool,
    projector_fullscreen: bool,
    displays: Vec<crate::displays::Display>,
    output_placed: bool,
    display_check: Instant,
    identify_until: Option<Instant>,
    /// Whether the output window was open before Identify opened it.
    identify_restore: Option<bool>,
    fullscreen: bool,
    edit_mesh: bool,
    node: usize,
    mesh_revision: bool,
    capture_rect: [i32; 4],
    url: String,
    filter: String,
    muted: bool,
    /// 1 is full output; the Blackout control animates this towards 0.
    blackout_gain: f32,
    confirm_clear: bool,
    scroll_to_selected: bool,
    export_size: [u32; 2],
    exporting: Option<mpsc::Receiver<anyhow::Result<()>>>,
    screenshot: Option<PathBuf>,
    frame_count: u32,
    screenshot_requested: bool,
    screenshot_on_show_end: bool,
    show_complete: bool,
    help: bool,
}
impl DomeApp {
    pub fn new(cc: &eframe::CreationContext<'_>, launch: Launch) -> anyhow::Result<Self> {
        let gl = cc
            .gl
            .clone()
            .ok_or_else(|| anyhow::anyhow!("OpenGL 3.3 is required"))?;
        theme::apply(&cc.egui_ctx);
        let mut renderer = Renderer::new(&gl)?;
        let frame = session_frame(&launch.session)?;
        if let Some(path) = &launch.gpu_check {
            renderer.check_gpu(&gl, path)?;
        }
        renderer.upload(&gl, &frame);
        renderer.set_mesh(launch.session.mesh.clone());
        // A missing backdrop must not prevent startup: the operator needs the UI to relink it.
        let mut startup_error = None;
        if let Some(path) = &launch.session.view.background {
            match image::open(path) {
                Ok(image) => renderer.upload_background(&gl, Some(&image.to_rgba8()))?,
                Err(error) => startup_error = Some(format!("Backdrop {}: {error}", path.display())),
            }
        }
        let automated = launch.screenshot.is_some() || launch.gpu_check.is_some();
        let prefs_path = if automated {
            None
        } else {
            Prefs::default_path()
        };
        let mut prefs = prefs_path.as_deref().map(Prefs::load).unwrap_or_default();
        if let Some(path) = &launch.session_path {
            prefs.remember(path);
        }
        let mesh_history = MeshHistory::new(&launch.session.mesh);
        let cue_base = crate::state::CueView::capture(&launch.session.view);
        let mut playback = Playback::default();
        let repaint = cc.egui_ctx.clone();
        playback.waker = Some(Arc::new(move || repaint.request_repaint()));
        let mut app = Self {
            session: launch.session,
            session_path: launch.session_path,
            tab: Tab::from_name(launch.panel.as_deref().or(prefs.panel.as_deref())),
            prefs,
            prefs_path,
            renderer: Arc::new(Mutex::new(renderer)),
            gl,
            frame,
            playback,
            preloader: Preloader::default(),
            sequencer: Sequencer::default(),
            last_tick: Instant::now(),
            cue_base,
            bundle_job: None,
            bundle_name: "show-bundle".into(),
            diagnostics: crate::diagnostics::Diagnostics::default(),
            mesh_history,
            candidate_mesh: None,
            assets: Assets::default(),
            preview_source: false,
            status: "Built-in 360° scene · drag the preview to look around".into(),
            status_seen: String::new(),
            status_changed: Instant::now(),
            error: startup_error,
            startup_notice: None,
            projector: launch.projector,
            projector_fullscreen: !launch.projector_windowed,
            displays: crate::displays::list(),
            output_placed: false,
            display_check: Instant::now(),
            identify_until: None,
            identify_restore: None,
            fullscreen: launch.fullscreen,
            edit_mesh: false,
            node: 0,
            mesh_revision: false,
            capture_rect: [0, 0, 1024, 1024],
            url: String::new(),
            filter: String::new(),
            muted: false,
            blackout_gain: 1.,
            confirm_clear: false,
            scroll_to_selected: false,
            export_size: [1920, 1080],
            exporting: None,
            screenshot: launch.screenshot,
            frame_count: 0,
            screenshot_requested: false,
            screenshot_on_show_end: launch.screenshot_on_show_end,
            show_complete: false,
            help: false,
        };
        app.playback.title = built_in_title(app.session.built_in_source.as_deref());
        if !app.session.playlist.is_empty() && app.session.built_in_source.is_none() {
            let error = app.error.take();
            app.select(0);
            app.error = app.error.take().or(error);
            app.playback.startup_autoplay = launch.autoplay;
        } else if app.session.built_in_source.is_some() {
            app.status = "Built-in presentation source".into();
        }
        // Both are set after the source branches above: selecting a cue clears `error` and
        // writes its own status line. While media is still loading, the notice waits for the
        // load result, which would otherwise replace it within a few frames.
        if app.playback.selected.is_some() {
            app.startup_notice = launch.notice;
        } else if let Some(message) = launch.notice {
            app.status = message;
        }
        if launch.warning.is_some() {
            app.error = launch.warning;
        }
        if launch.fullscreen {
            cc.egui_ctx
                .send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
        }
        app.update_title(&cc.egui_ctx);
        app.persist_prefs();
        Ok(app)
    }
    fn set_frame(&mut self, image: RgbaImage) {
        let start = Instant::now();
        self.renderer.lock().unwrap().upload(&self.gl, &image);
        self.diagnostics
            .upload(start.elapsed().as_secs_f64() * 1000.);
        let previous = std::mem::replace(&mut self.frame, image);
        if let Some(decoder) = &self.playback.decoder {
            decoder.recycle(previous);
        }
    }
    fn volume(&self) -> f32 {
        if self.muted {
            0.
        } else {
            self.session.volume
        }
    }
    fn stop(&mut self) {
        self.playback.pause();
    }
    fn select(&mut self, index: usize) {
        self.sequencer.reset();
        self.select_cue(index);
    }
    fn select_cue(&mut self, index: usize) {
        self.show_complete = false;
        let Some(item) = self.session.playlist.get(index) else {
            return;
        };
        let path = item.path.to_string_lossy().to_string();
        let title = item.label();
        let preset = item
            .cue
            .view
            .clone()
            .unwrap_or_else(|| self.cue_base.clone());
        let projection = item.projection;
        let cached = self.preloader.take(&path, self.playback.max_height);
        self.playback.reset_source(title);
        self.diagnostics = crate::diagnostics::Diagnostics::default();
        self.sequencer.reset_cue();
        self.playback.selected = Some(index);
        self.scroll_to_selected = true;
        self.session.built_in_source = None;
        preset.apply(&mut self.session.view);
        self.session.view.input = projection;
        self.session.view.normalize_source_fov();
        self.error = None;
        match cached {
            Some(Ok((info, frame))) => {
                self.playback.info = Some(info);
                self.set_frame(frame);
                self.sequencer.loaded();
                self.status = "Preloaded cue ready".into();
            }
            // A preload that failed earlier (a network blip, say) gets a fresh attempt now.
            Some(Err(_)) | None => {
                self.playback.load(path, 0.);
                self.status = "Loading media…".into();
            }
        }
    }
    fn add_paths(&mut self, paths: Vec<PathBuf>) {
        let old_len = self.session.playlist.len();
        let mut rejected = Vec::new();
        self.add_paths_into(paths, &mut rejected);
        if !rejected.is_empty() {
            self.error = Some(format!(
                "Not added (unsupported type): {}",
                rejected.join(", ")
            ));
        }
        self.assets.dirty = true;
        if self.playback.selected.is_none() && self.session.playlist.len() > old_len {
            self.select(old_len);
        }
    }
    fn add_paths_into(&mut self, paths: Vec<PathBuf>, rejected: &mut Vec<String>) {
        for path in paths {
            if path.is_dir() {
                match std::fs::read_dir(&path) {
                    Ok(entries) => {
                        let mut files: Vec<_> = entries
                            .flatten()
                            .map(|e| e.path())
                            .filter(|p| media::is_media(p))
                            .collect();
                        files.sort();
                        self.add_paths_into(files, rejected);
                    }
                    Err(error) => self.error = Some(format!("Cannot read folder: {error}")),
                }
            } else if media::is_media(&path) || crate::bundle::is_network(&path) {
                self.session
                    .playlist
                    .push(PlaylistItem::new(path, self.session.view.input));
            } else if path.extension().is_some_and(|e| e == "data") {
                self.load_mesh(path);
            } else if path.to_string_lossy().ends_with(".genexdomplayer.json")
                || path.to_string_lossy().ends_with(".idome.json")
            {
                self.load_session(path);
            } else {
                rejected.push(
                    path.file_name()
                        .unwrap_or(path.as_os_str())
                        .to_string_lossy()
                        .into_owned(),
                );
            }
        }
    }
    fn can_play(&self) -> bool {
        self.playback.pending.is_none()
            && (self.playback.playing
                || (self.playback.selected.is_some() && self.playback.info.is_some()))
    }
    fn toggle_play(&mut self) {
        if !self.can_play() {
            return;
        }
        if self.playback.playing {
            self.stop();
            return;
        }
        if self.sequencer.holding_outgoing()
            || (self.sequencer.transitioning() && self.playback.ended)
        {
            self.playback.playing = true;
            return;
        }
        if let Some(item) = self
            .playback
            .selected
            .and_then(|index| self.session.playlist.get(index))
        {
            let video = self
                .playback
                .info
                .as_ref()
                .is_some_and(|info| info.is_video);
            let at_end = show::duration_reached(
                &item.cue,
                video,
                self.playback.position,
                self.sequencer.elapsed,
                self.session.slide_seconds,
            );
            if at_end && !self.sequencer.transitioning() {
                self.playback.position = 0.;
                self.sequencer.reset_cue();
            }
        }
        match self.playback.play(self.volume()) {
            Ok(warning) => self.error = warning,
            Err(error) => self.error = Some(error.to_string()),
        }
    }
    fn seek(&mut self, to: f64) {
        // Live capture has no timeline; seeking would silently end it.
        if self.playback.capture_active {
            return;
        }
        self.sequencer.reset();
        match self.playback.seek(to, self.volume()) {
            Ok(warning) => {
                if warning.is_some() {
                    self.error = warning;
                }
            }
            Err(error) => self.error = Some(error.to_string()),
        }
    }
    /// Step one frame while paused, for lining up a still from a movie.
    fn step_frame(&mut self, frames: f64) {
        if let Some(rate) = self
            .playback
            .info
            .as_ref()
            .filter(|info| info.is_video && info.frame_rate > 0.)
            .map(|info| info.frame_rate)
        {
            if !self.playback.playing {
                self.seek(self.playback.position + frames / rate);
            }
        }
    }
    fn advance(&mut self, delta: i32) {
        let len = self.session.playlist.len();
        if len == 0 {
            return;
        }
        let next = match self.playback.selected {
            // Nothing is selected after a test pattern or capture: start from an end.
            None if delta > 0 => 0,
            None => len - 1,
            Some(index) => {
                let target = index as i64 + delta as i64;
                let target = if self.session.looping {
                    target.rem_euclid(len as i64)
                } else {
                    target.clamp(0, len as i64 - 1)
                } as usize;
                // With Loop off the ends are hard stops, so Next cannot restart a show.
                if target == index && !self.session.looping {
                    return;
                }
                target
            }
        };
        let was = self.playback.playing;
        if was && delta > 0 && !self.sequencer.transitioning() {
            self.request_cue(next);
        } else {
            self.select(next);
            self.resume_after_select(was);
        }
    }
    fn resume_after_select(&mut self, playing: bool) {
        if !playing || self.error.is_some() {
            return;
        }
        if self.playback.pending.is_some() {
            self.playback.startup_autoplay = true;
        } else {
            self.toggle_play();
        }
    }
    fn request_cue(&mut self, next: usize) {
        let seconds = self.session.playlist[next].cue.fade_seconds;
        if let Some(index) = self.sequencer.request(next, seconds) {
            self.select_cue(index);
            self.resume_after_select(true);
        }
    }
    fn cue_finished(&mut self) {
        let Some(index) = self.playback.selected else {
            self.stop();
            return;
        };
        let next = if self.session.auto_advance {
            show::next_index(index, self.session.playlist.len(), self.session.looping)
        } else if self.session.looping {
            Some(index)
        } else {
            None
        };
        match next {
            // Repeating the cue that is already loaded needs no reload, and so no black gap.
            Some(next)
                if next == index
                    && self.playback.info.is_some()
                    && self.session.playlist[next].cue.fade_seconds <= 0. =>
            {
                self.playback.position = 0.;
                self.playback.ended = false;
                self.sequencer.reset_cue();
                match self.playback.play(self.volume()) {
                    Ok(warning) => {
                        if warning.is_some() {
                            self.error = warning;
                        }
                    }
                    Err(error) => {
                        self.stop();
                        self.error = Some(error.to_string());
                    }
                }
            }
            Some(next) => self.request_cue(next),
            None => {
                self.stop();
                self.show_complete = true;
                self.status = "Show complete".into();
            }
        }
    }
    fn output_view(&self) -> View {
        let mut view = self.session.view.clone();
        let gain = self.sequencer.gain() * self.blackout_gain;
        view.brightness *= gain;
        // A cue that is loading (or failed to) has no picture. A paused seek keeps the
        // current frame on the dome until its replacement arrives.
        view.blackout =
            gain <= 0. || (self.playback.selected.is_some() && self.playback.info.is_none());
        view
    }
    /// The output state as the audience sees it, for the header and the preview.
    fn output_state(&self) -> (&'static str, Color32, bool) {
        if self.session.view.blackout {
            ("BLACKOUT", theme::DANGER, true)
        } else if self.playback.selected.is_some() && self.playback.info.is_none() {
            if self.playback.pending.is_some() {
                ("LOADING", theme::INFO, false)
            } else {
                ("NO PICTURE", theme::DANGER, false)
            }
        } else if self.sequencer.transitioning() || self.blackout_gain < 1. {
            ("FADING", theme::INFO, false)
        } else if self.projector {
            ("LIVE", theme::OK, false)
        } else {
            ("OUTPUT CLOSED", theme::TEXT_MUTE, false)
        }
    }
    fn apply_mesh(&mut self, mesh: WarpMesh) -> bool {
        match self.mesh_history.apply(&mut self.session.mesh, mesh) {
            Ok(()) => {
                self.mesh_revision = true;
                self.node = 0;
                self.session.view.output = Output::Mirror;
                self.error = None;
                true
            }
            Err(error) => {
                self.error = Some(error.to_string());
                false
            }
        }
    }
    fn load_mesh(&mut self, path: PathBuf) {
        match WarpMesh::load(&path) {
            Ok(mesh) => {
                if self.apply_mesh(mesh) {
                    self.mesh_history.mark_saved(&self.session.mesh);
                    self.candidate_mesh = None;
                    self.status = format!("Loaded warp mesh: {}", path.display());
                }
            }
            Err(error) => self.error = Some(error.to_string()),
        }
    }
    fn load_session(&mut self, path: PathBuf) {
        match Session::load(&path).and_then(|session| Ok((session_frame(&session)?, session))) {
            Ok((frame, session)) => {
                self.playback
                    .reset_source(built_in_title(session.built_in_source.as_deref()));
                self.error = None;
                self.mesh_history = MeshHistory::new(&session.mesh);
                self.candidate_mesh = None;
                self.session = session;
                self.cue_base = crate::state::CueView::capture(&self.session.view);
                self.sequencer.reset();
                self.preloader.clear();
                self.output_placed = false;
                self.blackout_gain = 1.;
                self.filter.clear();
                self.assets.dirty = true;
                self.refresh_background();
                self.set_frame(frame);
                self.mesh_revision = true;
                self.node = 0;
                if !self.session.playlist.is_empty() && self.session.built_in_source.is_none() {
                    self.select(0);
                }
                self.status = format!("Opened session: {}", path.display());
                self.prefs.remember(&path);
                self.persist_prefs();
                self.session_path = Some(path);
            }
            Err(error) => {
                self.error = Some(format!("{}: {error:#}", path.display()));
                // A recent entry that no longer opens is only clutter.
                if !path.is_file() {
                    self.prefs.forget(&path);
                    self.persist_prefs();
                }
            }
        }
    }
    fn open_session_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("GenexDome session", &["json"])
            .pick_file()
        {
            self.load_session(path);
        }
    }
    fn save_session_to(&mut self, path: PathBuf) {
        match self.session_for_save().save(&path) {
            Ok(()) => {
                self.mesh_history.mark_saved(&self.session.mesh);
                self.status = format!("Session saved: {}", path.display());
                self.prefs.remember(&path);
                self.persist_prefs();
                self.session_path = Some(path);
            }
            Err(error) => self.error = Some(format!("Could not save the session: {error:#}")),
        }
    }
    fn save_session_dialog(&mut self) {
        let mut dialog = rfd::FileDialog::new().add_filter("GenexDome session", &["json"]);
        dialog = match &self.session_path {
            Some(path) => {
                let dialog = dialog.set_file_name(
                    path.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                );
                match path.parent().filter(|parent| parent.is_dir()) {
                    Some(parent) => dialog.set_directory(parent),
                    None => dialog,
                }
            }
            None => dialog.set_file_name("show.genexdomplayer.json"),
        };
        if let Some(path) = dialog.save_file() {
            self.save_session_to(path);
        }
    }
    /// Save to the open session file, or ask where when there is none yet.
    fn save_session(&mut self) {
        match self.session_path.clone() {
            Some(path) => self.save_session_to(path),
            None => self.save_session_dialog(),
        }
    }
    fn session_name(&self) -> String {
        self.session_path
            .as_deref()
            .and_then(Path::file_name)
            .map_or_else(
                || "Untitled session".into(),
                |name| {
                    let name = name.to_string_lossy();
                    name.strip_suffix(".genexdomplayer.json")
                        .or_else(|| name.strip_suffix(".idome.json"))
                        .or_else(|| name.strip_suffix(".json"))
                        .unwrap_or(&name)
                        .to_owned()
                },
            )
    }
    fn update_title(&self, ctx: &egui::Context) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(format!(
            "GenexDome · {}",
            self.session_name()
        )));
    }
    fn persist_prefs(&mut self) {
        self.prefs.panel = Some(self.tab.name().into());
        if let Some(path) = &self.prefs_path {
            // Preferences are a convenience; failing to store them is not worth an alert.
            let _ = self.prefs.save(path);
        }
    }
    fn show_pattern(&mut self, pattern: Pattern) {
        self.sequencer.reset();
        self.preloader.clear();
        let (name, title) = match pattern {
            Pattern::Panorama => ("panorama", "Night horizon"),
            Pattern::PolarGrid => ("polar", "Polar calibration grid"),
            Pattern::CartesianGrid => ("cartesian", "Cartesian grid"),
            Pattern::ColourBars => ("bars", "Colour bars"),
        };
        self.playback.reset_source(title.into());
        self.error = None;
        self.session.built_in_source = Some(name.into());
        self.session.view.input = match pattern {
            Pattern::Panorama => Projection::Equirectangular,
            Pattern::PolarGrid => Projection::Fisheye,
            _ => Projection::Perspective,
        };
        self.session.view.source_fov = if self.session.view.input == Projection::Perspective {
            90.
        } else {
            180.
        };
        self.set_frame(projection::pattern(pattern, 1024));
        self.status = "Calibration / demo source".into();
    }
    fn refresh_background(&mut self) {
        let result = self
            .session
            .view
            .background
            .as_ref()
            .map(|p| image::open(p).map(|i| i.to_rgba8()))
            .transpose();
        match result {
            Ok(image) => {
                if let Err(error) = self
                    .renderer
                    .lock()
                    .unwrap()
                    .upload_background(&self.gl, image.as_ref())
                {
                    self.error = Some(error.to_string());
                }
            }
            Err(error) => self.error = Some(format!("Backdrop: {error}")),
        }
        self.assets.dirty = true;
    }
    /// Stat the playlist's files at most every two seconds, never once per frame:
    /// a sleeping disk or network share would stall the thread that presents video.
    fn refresh_assets(&mut self) {
        let stale = self
            .assets
            .checked
            .is_none_or(|at| at.elapsed() >= Duration::from_secs(2));
        if !(self.assets.dirty || stale || self.assets.missing.len() != self.session.playlist.len())
        {
            return;
        }
        let mut report = crate::bundle::AssetReport::default();
        self.assets.missing = self
            .session
            .playlist
            .iter()
            .map(|item| {
                if crate::bundle::is_network(&item.path) {
                    report.network_cues += 1;
                    return false;
                }
                report.local_cues += 1;
                let missing = !item.path.is_file();
                if missing {
                    report.missing.push(item.path.clone());
                }
                missing
            })
            .collect();
        if let Some(path) = &self.session.view.background {
            if !path.is_file() {
                report.missing.push(path.clone());
            }
        }
        self.assets.report = report;
        self.assets.checked = Some(Instant::now());
        self.assets.dirty = false;
    }
    fn export(&mut self, path: PathBuf) {
        let frame = self.frame.clone();
        let view = self.session.view.clone();
        let mesh = self.session.mesh.clone();
        let [width, height] = self.export_size;
        let (tx, rx) = mpsc::channel();
        self.exporting = Some(rx);
        std::thread::spawn(move || {
            let result = projection::render_cpu(&frame, &view, mesh.as_ref(), width, height)
                .and_then(|image| {
                    image.save(path)?;
                    Ok(())
                });
            let _ = tx.send(result);
        });
    }
    /// Progress of the current cue as (elapsed, total) seconds, when it has an end.
    fn cue_progress(&self) -> Option<(f64, f64)> {
        let item = self.session.playlist.get(self.playback.selected?)?;
        let info = self.playback.info.as_ref()?;
        show::cue_progress(
            &item.cue,
            info.is_video,
            self.playback.position,
            self.sequencer.elapsed,
            self.session.slide_seconds,
            info.duration,
        )
    }
    fn next_cue(&self) -> Option<usize> {
        let index = self.playback.selected?;
        if self.session.auto_advance {
            show::next_index(index, self.session.playlist.len(), self.session.looping)
        } else {
            None
        }
    }
    fn tick(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        let delta = now.duration_since(self.last_tick).as_secs_f64();
        self.last_tick = now;
        if let Some(index) = self.sequencer.tick(delta, self.playback.playing) {
            self.select_cue(index);
            self.resume_after_select(true);
        }
        // Ease the Blackout control over its configured time; zero seconds is a cut.
        let target = if self.session.view.blackout { 0. } else { 1. };
        if self.blackout_gain != target {
            let seconds = self.session.blackout_fade;
            self.blackout_gain = if seconds > 0.01 {
                let step = delta as f32 / seconds;
                if target > self.blackout_gain {
                    (self.blackout_gain + step).min(1.)
                } else {
                    (self.blackout_gain - step).max(0.)
                }
            } else {
                target
            };
            ctx.request_repaint();
        }
        if self.projector && self.display_check.elapsed() >= Duration::from_secs(2) {
            self.displays = crate::displays::list();
            self.display_check = Instant::now();
        }
        if self.projector {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
        if self
            .identify_until
            .is_some_and(|until| Instant::now() >= until)
        {
            self.identify_until = None;
            // Identify only borrows the output window; put it back as it was.
            if let Some(open) = self.identify_restore.take() {
                self.projector = open;
            }
        }
        self.refresh_assets();
        if let Some(result) = self.playback.poll_load() {
            match result {
                Ok(frame) => {
                    if let Some(info) = &self.playback.info {
                        self.status = format!(
                            "{} × {} · {}",
                            info.width,
                            info.height,
                            if info.is_video { "video" } else { "image" }
                        );
                    }
                    self.set_frame(frame);
                    self.sequencer.loaded();
                    if self.playback.startup_autoplay {
                        self.playback.startup_autoplay = false;
                        self.toggle_play();
                    }
                }
                Err(error) => {
                    self.sequencer.reset();
                    self.status = "Media could not be loaded".into();
                    self.error = Some(format!("{error:#}"));
                }
            }
            if let Some(notice) = self.startup_notice.take() {
                self.status = format!("{} · {notice}", self.status);
            }
        }
        let mut finished = self.playback.ended;
        let mut decoded = None;
        let mut decoder_failed = false;
        if let Some(decoder) = &self.playback.decoder {
            if let Some(audio) = &self.playback.audio {
                if !audio.sink.empty() {
                    decoder.sync_to_audio(audio.position());
                }
            }
            decoded = decoder.take_frame();
            self.playback.position = decoder.position();
            finished = decoder.ended.load(std::sync::atomic::Ordering::Relaxed);
            self.playback.ended = finished;
            if let Some(error) = decoder.error.lock().unwrap().take() {
                self.error = Some(error);
                decoder_failed = true;
            }
            self.diagnostics.video = Some(decoder.stats());
            self.diagnostics.av_offset_ms = self
                .playback
                .audio
                .as_ref()
                .filter(|audio| !audio.sink.empty())
                .map(|audio| (self.playback.position - audio.position()) * 1000.);
        }
        if let Some(frame) = decoded {
            self.set_frame(frame);
        }
        if decoder_failed || (finished && self.playback.capture_active) {
            self.stop();
            self.sequencer.reset();
        }
        let cue_due = self
            .playback
            .selected
            .and_then(|index| self.session.playlist.get(index))
            .is_some_and(|item| {
                show::duration_reached(
                    &item.cue,
                    self.playback
                        .info
                        .as_ref()
                        .is_some_and(|info| info.is_video),
                    self.playback.position,
                    self.sequencer.elapsed,
                    self.session.slide_seconds,
                )
            });
        if self.playback.playing && !self.sequencer.transitioning() && (finished || cue_due) {
            self.playback.pause();
            self.playback.playing = true; // Keep the outgoing fade clock running on the final frame.
            self.cue_finished();
        } else if finished && self.sequencer.transitioning() {
            let playing = self.playback.playing;
            self.playback.pause();
            self.playback.playing = playing;
        }
        let next = self.next_cue();
        self.preloader.ensure(
            next.map(|index| {
                self.session.playlist[index]
                    .path
                    .to_string_lossy()
                    .into_owned()
            }),
            self.playback.max_height,
        );
        self.preloader.poll();
        if let Some(audio) = &self.playback.audio {
            audio.sink.set_volume(self.volume() * self.sequencer.gain());
        }
        if let Some(result) = self.bundle_job.as_ref().and_then(|rx| match rx.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Disconnected) => {
                Some(Err(anyhow::anyhow!("Bundle worker stopped unexpectedly")))
            }
            Err(mpsc::TryRecvError::Empty) => None,
        }) {
            self.bundle_job = None;
            match result {
                Ok(report) => {
                    self.status = format!(
                        "Bundle saved · {} local assets · {} network cues",
                        report.copied_files, report.network_cues
                    )
                }
                Err(error) => self.error = Some(format!("{error:#}")),
            }
        }
        if let Some(rx) = &self.exporting {
            match rx.try_recv() {
                Ok(result) => {
                    self.exporting = None;
                    match result {
                        Ok(()) => self.status = "Export saved".into(),
                        Err(error) => self.error = Some(error.to_string()),
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.exporting = None;
                    self.error = Some("Export worker stopped unexpectedly".into());
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let drops = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|file| file.path.clone())
                .collect::<Vec<_>>()
        });
        if !drops.is_empty() {
            self.add_paths(drops);
        }
        self.shortcuts(ctx);
        self.schedule_repaint(ctx);
    }
    /// Decoded frames wake the UI themselves, so timers only cover what has no other
    /// trigger: fades, background jobs and the slide clock.
    fn schedule_repaint(&self, ctx: &egui::Context) {
        let busy = self.playback.pending.is_some()
            || self.exporting.is_some()
            || self.screenshot.is_some()
            || self.bundle_job.is_some()
            || self.preloader.busy()
            || self.sequencer.transitioning();
        if busy {
            ctx.request_repaint_after(Duration::from_millis(16));
        } else if self.playback.playing {
            let wait = if self.playback.decoder.is_some() {
                // A safety net behind the decoder's own wake-ups.
                0.1
            } else {
                // A still: wake for its countdown and exactly at its end.
                self.cue_progress()
                    .map_or(0.1, |(at, total)| (total - at).clamp(0.005, 0.1))
            };
            ctx.request_repaint_after(Duration::from_secs_f64(wait));
        }
    }
    fn shortcuts(&mut self, ctx: &egui::Context) {
        // Command shortcuts work even while a text field has focus.
        let command = |key| key_hit(ctx, key).is_some_and(|modifiers| modifiers.command);
        if command(egui::Key::B) {
            self.session.view.blackout = !self.session.view.blackout;
        }
        if command(egui::Key::S) {
            if ctx.input(|i| i.modifiers.shift) {
                self.save_session_dialog();
            } else {
                self.save_session();
            }
            self.update_title(ctx);
        }
        if command(egui::Key::O) {
            self.open_session_dialog();
            self.update_title(ctx);
        }
        if key_hit(ctx, egui::Key::F1).is_some() {
            self.help = !self.help;
        }
        if ctx.wants_keyboard_input() {
            return;
        }
        // Held keys must not repeat: a repeating B would strobe the dome.
        let plain = |key| {
            key_hit(ctx, key)
                .is_some_and(|modifiers| !modifiers.command && !modifiers.ctrl && !modifiers.alt)
        };
        if plain(egui::Key::Space) {
            self.toggle_play();
        }
        if plain(egui::Key::B) {
            self.session.view.blackout = !self.session.view.blackout;
        }
        if plain(egui::Key::M) {
            self.muted = !self.muted;
        }
        if plain(egui::Key::PageDown) {
            self.advance(1);
        }
        if plain(egui::Key::PageUp) {
            self.advance(-1);
        }
        if plain(egui::Key::Questionmark) {
            self.help = !self.help;
        }
        if plain(egui::Key::F11) {
            self.fullscreen = !self.fullscreen;
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
        }
        if plain(egui::Key::Escape) {
            // Only the console leaves fullscreen here. Escape also closes menus, so it
            // must never be able to expose the desktop on the dome.
            if self.help {
                self.help = false;
            } else {
                self.fullscreen = false;
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            }
        }
        if plain(egui::Key::Home) {
            self.reset_orientation();
        }
        let step = ctx.input(|i| i.stable_dt.min(0.1)) * 35.;
        for (key, yaw, pitch) in [
            (egui::Key::ArrowLeft, -step, 0.),
            (egui::Key::ArrowRight, step, 0.),
            (egui::Key::ArrowUp, 0., step),
            (egui::Key::ArrowDown, 0., -step),
        ] {
            if ctx.input(|i| i.key_down(key)) {
                let view = &mut self.session.view;
                view.yaw = wrap_degrees(view.yaw + yaw);
                view.pitch = (view.pitch + pitch).clamp(-90., 90.);
                ctx.request_repaint();
            }
        }
        let video = self
            .playback
            .info
            .as_ref()
            .is_some_and(|info| info.is_video);
        if video {
            if plain(egui::Key::Comma) {
                self.seek(self.playback.position - 10.);
            }
            if plain(egui::Key::Period) {
                self.seek(self.playback.position + 10.);
            }
        }
    }
    fn reset_orientation(&mut self) {
        self.session.view.yaw = 0.;
        self.session.view.pitch = 0.;
        self.session.view.roll = 0.;
    }
    fn header(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("header")
            .exact_height(56.)
            .frame(theme::panel_frame(
                theme::BG_PANEL,
                egui::Margin::symmetric(14, 0),
            ))
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    theme::logo(ui);
                    ui.label(
                        RichText::new("GenexDome")
                            .size(18.)
                            .strong()
                            .color(theme::TEXT),
                    );
                    ui.add_space(10.);
                    self.session_menu(ui);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let size = Vec2::new(124., 30.);
                        let output = if self.projector {
                            theme::ghost("Close output")
                        } else {
                            theme::primary("Open projector")
                        };
                        if ui
                            .add(output.min_size(size))
                            .on_hover_text(if self.projector {
                                "Close the projector output window"
                            } else {
                                "Open the projector output window on the display chosen in Output"
                            })
                            .clicked()
                        {
                            self.projector = !self.projector;
                        }
                        let blackout = self.session.view.blackout;
                        if ui
                            .add(
                                theme::danger(
                                    if blackout {
                                        "Restore output"
                                    } else {
                                        "Blackout"
                                    },
                                    blackout,
                                )
                                .min_size(size),
                            )
                            .on_hover_text("Cut the projector to black · B, or Ctrl+B while typing")
                            .clicked()
                        {
                            self.session.view.blackout = !blackout;
                        }
                        ui.add_space(6.);
                        let (label, color, solid) = self.output_state();
                        theme::pill(ui, label, color, solid);
                        let (label, color) = if self.playback.capture_active {
                            ("CAPTURE", theme::INFO)
                        } else if self.playback.playing {
                            ("PLAYING", theme::OK)
                        } else {
                            ("PAUSED", theme::TEXT_MUTE)
                        };
                        theme::pill(ui, label, color, false);
                        ui.add_space(6.);
                        if ui
                            .add(theme::ghost("Shortcuts"))
                            .on_hover_text("Keyboard shortcuts · F1")
                            .clicked()
                        {
                            self.help = !self.help;
                        }
                    });
                });
            });
    }
    fn session_menu(&mut self, ui: &mut egui::Ui) {
        let mut action = None;
        let name = self.session_name();
        ui.menu_button(RichText::new(name).color(theme::TEXT_DIM), |ui| {
            ui.set_min_width(250.);
            if ui
                .add(egui::Button::new("Open session…").shortcut_text("Ctrl+O"))
                .clicked()
            {
                action = Some(SessionAction::Open);
                ui.close_menu();
            }
            ui.menu_button("Open recent", |ui| {
                ui.set_min_width(260.);
                if self.prefs.recent_sessions.is_empty() {
                    ui.label(RichText::new("No recent sessions").color(theme::TEXT_MUTE));
                }
                for path in &self.prefs.recent_sessions {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    if ui
                        .button(name)
                        .on_hover_text(path.display().to_string())
                        .clicked()
                    {
                        action = Some(SessionAction::OpenRecent(path.clone()));
                        ui.close_menu();
                    }
                }
            });
            ui.separator();
            if ui
                .add(egui::Button::new("Save").shortcut_text("Ctrl+S"))
                .clicked()
            {
                action = Some(SessionAction::Save);
                ui.close_menu();
            }
            if ui
                .add(egui::Button::new("Save as…").shortcut_text("Ctrl+Shift+S"))
                .clicked()
            {
                action = Some(SessionAction::SaveAs);
                ui.close_menu();
            }
        })
        .response
        .on_hover_text("Session: open, recent, save");
        if let Some(action) = action {
            match action {
                SessionAction::Open => self.open_session_dialog(),
                SessionAction::OpenRecent(path) => self.load_session(path),
                SessionAction::Save => self.save_session(),
                SessionAction::SaveAs => self.save_session_dialog(),
            }
            self.update_title(ui.ctx());
        }
    }
    fn library(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("library")
            .default_width(250.)
            .width_range(210. ..=420.)
            .resizable(true)
            .frame(theme::panel_frame(
                theme::BG_PANEL,
                egui::Margin::symmetric(12, 12),
            ))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Library").heading());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let count = self.session.playlist.len();
                        ui.label(theme::caption(&format!(
                            "{count} cue{}",
                            if count == 1 { "" } else { "s" }
                        )));
                    });
                });
                ui.add_space(4.);
                ui.horizontal(|ui| {
                    if ui.add(theme::primary("Add media")).clicked() {
                        if let Some(paths) = rfd::FileDialog::new()
                            .add_filter("Images and movies", &MEDIA_EXTENSIONS)
                            .pick_files()
                        {
                            self.add_paths(paths);
                        }
                    }
                    if ui
                        .button("Folder")
                        .on_hover_text("Add every image and movie in a folder")
                        .clicked()
                    {
                        if let Some(path) = rfd::FileDialog::new().pick_folder() {
                            self.add_paths(vec![path]);
                        }
                    }
                    if ui
                        .add_enabled(!self.session.playlist.is_empty(), theme::ghost("Clear"))
                        .on_hover_text("Remove every cue from the library")
                        .clicked()
                    {
                        self.confirm_clear = true;
                    }
                });
                if self.session.playlist.len() > 5 || !self.filter.is_empty() {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.filter)
                            .hint_text("Filter cues")
                            .desired_width(f32::INFINITY),
                    );
                }
                ui.add_space(2.);
                egui::TopBottomPanel::bottom("library-sources")
                    .frame(egui::Frame::NONE.inner_margin(egui::Margin {
                        top: 10,
                        ..Default::default()
                    }))
                    .show_inside(ui, |ui| self.library_sources(ui));
                let action = self.playlist(ui);
                self.apply_library_action(action);
            });
    }
    /// Built-in and network sources, pinned under the playlist.
    fn library_sources(&mut self, ui: &mut egui::Ui) {
        ui.label(theme::caption("Test sources"));
        let mut chosen = None;
        ui.columns(2, |columns| {
            for (index, (pattern, label)) in PATTERNS.iter().enumerate() {
                let column = &mut columns[index % 2];
                let width = column.available_width();
                if column
                    .add_sized([width, 26.], egui::Button::new(*label))
                    .clicked()
                {
                    chosen = Some(*pattern);
                }
            }
        });
        if let Some(pattern) = chosen {
            self.show_pattern(pattern);
        }
        ui.add_space(6.);
        ui.label(theme::caption("Network source"));
        let mut submit = false;
        ui.horizontal(|ui| {
            let response = ui.add(
                egui::TextEdit::singleline(&mut self.url)
                    .hint_text("https://… or a YouTube link")
                    .desired_width(ui.available_width() - 66.),
            );
            submit |= response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            submit |= ui
                .add_enabled(!self.url.trim().is_empty(), egui::Button::new("Add"))
                .clicked();
        });
        if submit && !self.url.trim().is_empty() {
            let url = PathBuf::from(self.url.trim());
            if crate::bundle::is_network(&url) {
                self.add_paths(vec![url]);
                self.url.clear();
            } else {
                self.error = Some("A network source must start with http:// or https://".into());
            }
        }
    }
    fn playlist(&mut self, ui: &mut egui::Ui) -> Option<LibraryAction> {
        let mut action = None;
        let needle = self.filter.trim().to_lowercase();
        let last = self.session.playlist.len().saturating_sub(1);
        egui::ScrollArea::vertical()
            .id_salt("playlist")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if self.session.playlist.is_empty() {
                    ui.add_space(18.);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new("No media yet").color(theme::TEXT_DIM));
                        theme::hint(
                            ui,
                            "Drop images, movies or a folder here, or use Add media.",
                        );
                    });
                    return;
                }
                let mut shown = 0;
                for (index, item) in self.session.playlist.iter().enumerate() {
                    let name = item.label();
                    if !needle.is_empty()
                        && !name.to_lowercase().contains(&needle)
                        && !item.path.to_string_lossy().to_lowercase().contains(&needle)
                    {
                        continue;
                    }
                    shown += 1;
                    let selected = self.playback.selected == Some(index);
                    let missing = self.assets.missing.get(index).copied().unwrap_or(false);
                    let detail = if missing {
                        "Missing file".to_owned()
                    } else {
                        let duration = self
                            .playback
                            .info
                            .as_ref()
                            .filter(|info| selected && info.duration > 0.)
                            .map(|info| timecode(info.duration));
                        match duration {
                            Some(duration) => format!("{duration} · {}", item.projection.label()),
                            None => item.projection.label().to_owned(),
                        }
                    };
                    // The row background is drawn under its contents once hover is known.
                    let background = ui.painter().add(egui::Shape::Noop);
                    let row = ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.;
                        // The row must never be wider than its column: a side panel takes its
                        // width from its content, so any overflow would grow it every frame.
                        let width = (ui.available_width() - 34.).max(60.);
                        let (rect, response) =
                            ui.allocate_exact_size(Vec2::new(width, 42.), egui::Sense::click());
                        let painter = ui.painter();
                        let live = selected && self.playback.playing;
                        if live {
                            painter.add(egui::Shape::convex_polygon(
                                vec![
                                    rect.left_center() + Vec2::new(9., -5.),
                                    rect.left_center() + Vec2::new(18., 0.),
                                    rect.left_center() + Vec2::new(9., 5.),
                                ],
                                ACCENT,
                                egui::Stroke::NONE,
                            ));
                        } else {
                            painter.text(
                                rect.left_center() + Vec2::new(8., 0.),
                                egui::Align2::LEFT_CENTER,
                                format!("{:02}", index + 1),
                                egui::FontId::monospace(11.),
                                if selected { ACCENT } else { theme::TEXT_MUTE },
                            );
                        }
                        let text_width = rect.width() - 34.;
                        painter.galley(
                            rect.left_top() + Vec2::new(30., 5.),
                            theme::truncated(
                                ui,
                                &name,
                                egui::FontId::proportional(13.5),
                                if selected {
                                    theme::TEXT
                                } else {
                                    theme::TEXT_DIM
                                },
                                text_width,
                            ),
                            theme::TEXT,
                        );
                        painter.galley(
                            rect.left_top() + Vec2::new(30., 23.),
                            theme::truncated(
                                ui,
                                &detail,
                                egui::FontId::proportional(11.),
                                if missing {
                                    theme::DANGER
                                } else {
                                    theme::TEXT_MUTE
                                },
                                text_width,
                            ),
                            theme::TEXT_MUTE,
                        );
                        ui.scope(|ui| {
                            let widgets = &mut ui.visuals_mut().widgets;
                            widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
                            widgets.inactive.bg_stroke = egui::Stroke::NONE;
                            ui.spacing_mut().button_padding.x = 6.;
                            ui.menu_button(RichText::new("···").color(theme::TEXT_DIM), |ui| {
                                if ui
                                    .add_enabled(index > 0, egui::Button::new("Move up"))
                                    .clicked()
                                {
                                    action = Some(LibraryAction::Move(index, index - 1));
                                    ui.close_menu();
                                }
                                if ui
                                    .add_enabled(index < last, egui::Button::new("Move down"))
                                    .clicked()
                                {
                                    action = Some(LibraryAction::Move(index, index + 1));
                                    ui.close_menu();
                                }
                                if ui.button("Duplicate").clicked() {
                                    action = Some(LibraryAction::Duplicate(index));
                                    ui.close_menu();
                                }
                                if ui.button("Replace / relink file…").clicked() {
                                    action = Some(LibraryAction::Replace(index));
                                    ui.close_menu();
                                }
                                ui.separator();
                                if ui
                                    .button(RichText::new("Remove").color(theme::DANGER))
                                    .clicked()
                                {
                                    action = Some(LibraryAction::Remove(index));
                                    ui.close_menu();
                                }
                            })
                            .response
                            .on_hover_text("Cue actions");
                        });
                        response
                    });
                    let area = row.response.rect.expand2(Vec2::new(4., 0.));
                    if selected || ui.rect_contains_pointer(area) {
                        ui.painter().set(
                            background,
                            egui::Shape::rect_filled(
                                area,
                                egui::CornerRadius::same(6),
                                if selected {
                                    theme::BG_CARD
                                } else {
                                    theme::BG_WIDGET.gamma_multiply(0.6)
                                },
                            ),
                        );
                    }
                    if selected {
                        ui.painter().rect_filled(
                            egui::Rect::from_min_size(
                                area.left_top(),
                                Vec2::new(3., area.height()),
                            ),
                            egui::CornerRadius::same(2),
                            ACCENT,
                        );
                        if self.scroll_to_selected {
                            row.inner.scroll_to_me(None);
                        }
                    }
                    if row.inner.clicked() {
                        action = Some(LibraryAction::Choose(index));
                    }
                    row.inner.on_hover_ui(|ui| {
                        ui.label(item.path.display().to_string());
                    });
                }
                if shown == 0 {
                    theme::hint(ui, "No cue matches the filter.");
                }
            });
        self.scroll_to_selected = false;
        action
    }
    fn apply_library_action(&mut self, action: Option<LibraryAction>) {
        let Some(action) = action else {
            return;
        };
        self.assets.dirty = true;
        match action {
            LibraryAction::Choose(index) => {
                // Re-clicking the cue on air must not cut and reload it. A cue whose load
                // failed can still be retried this way.
                if self.playback.selected != Some(index) || self.playback.info.is_none() {
                    self.select(index);
                }
            }
            LibraryAction::Replace(index) => {
                if let Some(path) = rfd::FileDialog::new().pick_file() {
                    self.session.playlist[index].path = path;
                    self.preloader.clear();
                    self.select(index);
                }
            }
            LibraryAction::Move(a, b) => {
                self.session.playlist.swap(a, b);
                self.sequencer.reset();
                self.preloader.clear();
                self.playback.selected = self.playback.selected.map(|index| {
                    if index == a {
                        b
                    } else if index == b {
                        a
                    } else {
                        index
                    }
                });
            }
            LibraryAction::Duplicate(index) => {
                let copy = self.session.playlist[index].clone();
                self.session.playlist.insert(index + 1, copy);
                self.sequencer.reset();
                self.preloader.clear();
                if let Some(selected) = self.playback.selected.filter(|selected| *selected > index)
                {
                    self.playback.selected = Some(selected + 1);
                }
            }
            LibraryAction::Remove(index) => {
                self.session.playlist.remove(index);
                self.sequencer.reset();
                self.preloader.clear();
                match self.playback.selected {
                    // The removed cue's picture must not stay on the dome under another name.
                    Some(selected) if selected == index => {
                        if self.session.playlist.is_empty() {
                            self.show_pattern(Pattern::Panorama);
                        } else {
                            self.select(index.min(self.session.playlist.len() - 1));
                        }
                    }
                    Some(selected) if selected > index => {
                        self.playback.selected = Some(selected - 1);
                    }
                    _ => {}
                }
            }
        }
    }
    fn clear_dialog(&mut self, ctx: &egui::Context) {
        if !self.confirm_clear {
            return;
        }
        let mut open = true;
        let mut clear = false;
        let mut cancel = false;
        egui::Window::new("Clear the library?")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.label(format!(
                    "This removes all {} cues and their settings from this session. Media files are not deleted.",
                    self.session.playlist.len()
                ));
                ui.add_space(8.);
                ui.horizontal(|ui| {
                    clear = ui.add(theme::danger("Remove all cues", true)).clicked();
                    cancel = ui.button("Cancel").clicked();
                });
            });
        if clear {
            self.session.playlist.clear();
            self.sequencer.reset();
            self.preloader.clear();
            self.filter.clear();
            self.assets.dirty = true;
            self.show_pattern(Pattern::Panorama);
            self.status = "Library cleared".into();
        }
        if clear || cancel || !open {
            self.confirm_clear = false;
        }
    }
    fn transport(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("transport")
            .exact_height(104.)
            .frame(theme::panel_frame(
                theme::BG_PANEL,
                egui::Margin::symmetric(14, 8),
            ))
            .show(ctx, |ui| {
                self.timeline(ui);
                ui.add_space(2.);
                ui.horizontal(|ui| {
                    ui.set_height(48.);
                    self.transport_buttons(ui);
                    ui.add_space(10.);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        self.transport_options(ui);
                        ui.add_space(10.);
                        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                            self.now_playing(ui);
                        });
                    });
                });
            });
    }
    /// Scrub bar for movies, countdown for timed stills; the same height either way.
    fn timeline(&mut self, ui: &mut egui::Ui) {
        const TIME_WIDTH: f32 = 62.;
        // One height for the scrub bar and the countdown, so the transport never shifts.
        const ROW_HEIGHT: f32 = 24.;
        let time = |ui: &mut egui::Ui, text: String, align: egui::Align2| {
            let (rect, response) =
                ui.allocate_exact_size(Vec2::new(TIME_WIDTH, ROW_HEIGHT), egui::Sense::click());
            let anchor = if align == egui::Align2::LEFT_CENTER {
                rect.left_center()
            } else {
                rect.right_center()
            };
            ui.painter().text(
                anchor,
                align,
                text,
                egui::FontId::monospace(12.5),
                theme::TEXT_DIM,
            );
            response
        };
        let remaining = self.prefs.show_remaining;
        let end_label = |at: f64, total: f64| {
            if remaining {
                format!("-{}", timecode(total - at))
            } else {
                timecode(total)
            }
        };
        let mut toggle = false;
        ui.horizontal(|ui| {
            ui.set_height(ROW_HEIGHT);
            ui.spacing_mut().interact_size.y = ROW_HEIGHT;
            ui.visuals_mut().selection.bg_fill = ACCENT;
            let rail =
                (ui.available_width() - 2. * (TIME_WIDTH + ui.spacing().item_spacing.x)).max(80.);
            let video = self
                .playback
                .info
                .as_ref()
                .filter(|info| info.is_video && info.duration > 0.)
                .map(|info| info.duration);
            if let Some(duration) = video {
                // While scrubbing, the read-out follows the handle rather than the picture.
                let mut seek = self.playback.scrub.unwrap_or(self.playback.position);
                time(ui, timecode(seek), egui::Align2::LEFT_CENTER);
                ui.spacing_mut().slider_width = rail;
                let response = ui.add_enabled(
                    !self.playback.capture_active,
                    egui::Slider::new(&mut seek, 0. ..=duration).show_value(false),
                );
                toggle = time(ui, end_label(seek, duration), egui::Align2::RIGHT_CENTER)
                    .on_hover_text("Click to switch between total and remaining time")
                    .clicked();
                if response.changed() {
                    self.playback.scrub = Some(seek);
                }
                if response.drag_stopped() || response.changed() && !response.dragged() {
                    self.seek(seek);
                }
            } else if let Some((at, total)) = self.cue_progress() {
                time(ui, timecode(at), egui::Align2::LEFT_CENTER);
                theme::progress(ui, rail, (at / total) as f32, ACCENT);
                toggle = time(ui, end_label(at, total), egui::Align2::RIGHT_CENTER)
                    .on_hover_text("Click to switch between total and remaining time")
                    .clicked();
            } else {
                ui.add_space(TIME_WIDTH + ui.spacing().item_spacing.x);
                theme::progress(ui, rail, 0., ACCENT);
            }
        });
        if toggle {
            self.prefs.show_remaining = !remaining;
            self.persist_prefs();
        }
    }
    fn transport_buttons(&mut self, ui: &mut egui::Ui) {
        let has_cues = !self.session.playlist.is_empty();
        let video = self
            .playback
            .info
            .as_ref()
            .is_some_and(|info| info.is_video);
        let can_step = video && !self.playback.playing && self.playback.pending.is_none();
        let button =
            |ui: &mut egui::Ui, enabled: bool, icon: Icon, size: f32, tone: Tone, tip: &str| {
                ui.add_enabled_ui(enabled, |ui| theme::icon_button(ui, icon, size, tone, tip))
                    .inner
                    .clicked()
            };
        if button(
            ui,
            has_cues,
            Icon::Previous,
            34.,
            Tone::Subtle,
            "Previous cue · Page Up",
        ) {
            self.advance(-1);
        }
        if button(
            ui,
            can_step,
            Icon::StepBack,
            28.,
            Tone::Bare,
            "Back one frame (paused movie)",
        ) {
            self.step_frame(-1.);
        }
        let playing = self.playback.playing;
        if button(
            ui,
            self.can_play(),
            if playing { Icon::Pause } else { Icon::Play },
            46.,
            Tone::Primary,
            if playing {
                "Pause · Space"
            } else {
                "Play · Space"
            },
        ) {
            self.toggle_play();
        }
        if button(
            ui,
            can_step,
            Icon::StepForward,
            28.,
            Tone::Bare,
            "Forward one frame (paused movie)",
        ) {
            self.step_frame(1.);
        }
        if button(
            ui,
            has_cues,
            Icon::Next,
            34.,
            Tone::Subtle,
            "Next cue · Page Down",
        ) {
            self.advance(1);
        }
        let can_stop = playing || self.playback.position > 0. || self.sequencer.elapsed > 0.;
        if button(
            ui,
            can_stop,
            Icon::Stop,
            34.,
            Tone::Subtle,
            "Stop and return to the start of the cue",
        ) {
            self.sequencer.reset();
            if let Err(error) = self.playback.rewind() {
                self.error = Some(error.to_string());
            }
        }
    }
    /// Right-hand transport controls, laid out right to left.
    fn transport_options(&mut self, ui: &mut egui::Ui) {
        ui.scope(|ui| {
            ui.visuals_mut().selection.bg_fill = ACCENT;
            ui.spacing_mut().slider_width = 96.;
            let mut percent = self.session.volume * 100.;
            if ui
                .add_enabled(
                    !self.muted,
                    egui::Slider::new(&mut percent, 0. ..=100.)
                        .show_value(false)
                        .clamping(egui::SliderClamping::Edits),
                )
                .on_hover_text(format!("Volume {percent:.0}%"))
                .changed()
            {
                self.session.volume = (percent / 100.).clamp(0., 1.);
            }
        });
        if theme::icon_button(
            ui,
            if self.muted || self.session.volume <= 0. {
                Icon::Muted
            } else {
                Icon::Volume
            },
            28.,
            Tone::Bare,
            if self.muted {
                "Unmute · M"
            } else {
                "Mute · M"
            },
        )
        .clicked()
        {
            self.muted = !self.muted;
        }
        ui.add_space(6.);
        let old_speed = self.playback.speed;
        egui::ComboBox::from_id_salt("speed")
            .width(64.)
            .selected_text(format!("{}×", self.playback.speed))
            .show_ui(ui, |ui| {
                for speed in [0.25, 0.5, 1., 1.5, 2., 4.] {
                    ui.selectable_value(&mut self.playback.speed, speed, format!("{speed}×"));
                }
            })
            .response
            .on_hover_text("Playback speed");
        // Live capture has no speed; restarting it here would end it.
        if old_speed != self.playback.speed
            && self.playback.playing
            && !self.playback.capture_active
        {
            self.stop();
            self.toggle_play();
        }
        ui.add(
            egui::DragValue::new(&mut self.session.slide_seconds)
                .range(0.1..=3600.)
                .suffix(" s")
                .speed(0.1),
        )
        .on_hover_text("Seconds each still image is held, unless its cue sets a duration");
        ui.label(RichText::new("Still").color(theme::TEXT_MUTE));
        ui.add_space(6.);
        ui.checkbox(&mut self.session.auto_advance, "Auto advance")
            .on_hover_text("Run the cue list: move to the next cue when one ends");
        ui.checkbox(&mut self.session.looping, "Loop")
            .on_hover_text(
                "With Auto advance: repeat the whole show. Without: repeat the current cue.",
            );
    }
    /// What is on, and what happens next.
    fn now_playing(&mut self, ui: &mut egui::Ui) {
        ui.add_space(5.);
        ui.add(
            egui::Label::new(
                RichText::new(&self.playback.title)
                    .size(14.5)
                    .strong()
                    .color(theme::TEXT),
            )
            .truncate(),
        );
        if self.status != self.status_seen {
            self.status_seen = self.status.clone();
            self.status_changed = Instant::now();
        }
        // A fresh status is briefly highlighted, then settles into the background.
        let age = self.status_changed.elapsed().as_secs_f32();
        if age < 3. {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        let color = theme::mix(ACCENT, theme::TEXT_MUTE, ((age - 1.) / 2.).clamp(0., 1.));
        ui.horizontal(|ui| {
            if self.playback.pending.is_some() {
                ui.add(egui::Spinner::new().size(13.));
                if ui.small_button("Cancel load").clicked() {
                    self.playback.cancel_load();
                    self.sequencer.reset();
                    self.status = "Load cancelled".into();
                }
            }
            let mut line = self.status.clone();
            if let Some(next) = self
                .next_cue()
                .and_then(|index| self.session.playlist.get(index))
            {
                line.push_str(&format!("  ·  Next: {}", next.label()));
            }
            ui.add(egui::Label::new(RichText::new(line).size(12.).color(color)).truncate());
        });
    }
    fn preview(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default()
            .frame(theme::panel_frame(theme::BG_DEEP, egui::Margin::same(14)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.set_height(28.);
                    // The switch is laid out first so a long title truncates beside it.
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        theme::chips(
                            ui,
                            &mut self.preview_source,
                            &[(false, "Projected"), (true, "Source")],
                        );
                        ui.add_space(8.);
                        ui.label(theme::caption(self.session.view.output.label()));
                        ui.add_space(8.);
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(
                                egui::Label::new(RichText::new(&self.playback.title).heading())
                                    .truncate(),
                            );
                        });
                    });
                });
                ui.add_space(8.);
                let panel = ui.max_rect();
                let available = ui.available_size();
                let mirror = self.session.view.output == Output::Mirror;
                let aspect = if self.preview_source {
                    self.frame.width() as f32 / self.frame.height() as f32
                } else if mirror {
                    self.session
                        .mesh
                        .as_ref()
                        .map_or(16. / 9., |mesh| mesh.aspect)
                } else {
                    16. / 9.
                };
                let size = fit(available, aspect);
                let margin = ((available - size) * 0.5).max(Vec2::ZERO);
                ui.add_space(margin.y);
                ui.horizontal(|ui| {
                    ui.add_space(margin.x);
                    let mut view = self.output_view();
                    if self.preview_source {
                        view.output = Output::Source;
                        view.blackout = false;
                        view.brightness = self.session.view.brightness;
                    }
                    let response = renderer::canvas(ui, self.renderer.clone(), view, size);
                    let rect = response.rect;
                    ui.painter().rect_stroke(
                        rect,
                        0.,
                        egui::Stroke::new(1_f32, theme::BORDER),
                        egui::StrokeKind::Outside,
                    );
                    let projected = !self.preview_source
                        && self.session.view.output != Output::Source
                        && self.session.view.input != Projection::Prewarped;
                    if self.edit_mesh && !self.preview_source && mirror {
                        self.edit_mesh_nodes(ui, &response);
                    } else if projected && response.dragged() {
                        let delta = response.drag_delta();
                        let view = &mut self.session.view;
                        if ctx.input(|i| i.modifiers.shift) {
                            view.roll = wrap_degrees(view.roll + delta.x * 0.15);
                        } else {
                            view.yaw = wrap_degrees(view.yaw - delta.x * 0.2);
                            view.pitch = (view.pitch + delta.y * 0.2).clamp(-90., 90.);
                        }
                    }
                    // The wheel zooms only the view it is visibly zooming.
                    if projected
                        && self.session.view.output == Output::Perspective
                        && response.hovered()
                    {
                        let scroll = ctx.input(|i| i.smooth_scroll_delta.y);
                        if scroll != 0. {
                            self.session.view.perspective_fov = (self.session.view.perspective_fov
                                - scroll * 0.05)
                                .clamp(20., 150.);
                        }
                    }
                    // A black preview is ambiguous on its own: say why it is black.
                    if !self.preview_source {
                        let (label, color, _) = self.output_state();
                        if matches!(label, "BLACKOUT" | "LOADING" | "NO PICTURE" | "FADING") {
                            theme::badge(
                                ui.painter(),
                                rect.left_top() + Vec2::splat(10.),
                                egui::Align2::LEFT_TOP,
                                label,
                                color,
                            );
                        }
                    }
                    if mirror
                        && self.session.view.input != Projection::Prewarped
                        && self.session.mesh.is_none()
                        && !self.preview_source
                    {
                        theme::badge(
                            ui.painter(),
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            "No warp mesh · load or generate one in Calibration",
                            ACCENT,
                        );
                    }
                });
                self.error_banner(ctx, panel);
            });
    }
    fn edit_mesh_nodes(&mut self, ui: &egui::Ui, response: &egui::Response) {
        if response.drag_started() {
            self.mesh_history.begin_edit(&self.session.mesh);
        }
        let Some(mesh) = &mut self.session.mesh else {
            return;
        };
        if let Some(pointer) = response.interact_pointer_pos() {
            if response.drag_started() {
                // Masked nodes are not drawn, so they must not be grabbed either.
                self.node = mesh
                    .nodes
                    .iter()
                    .enumerate()
                    .filter(|(_, node)| node.intensity >= 0.)
                    .min_by(|(_, a), (_, b)| {
                        node_position(a, mesh.aspect, response.rect)
                            .distance_sq(pointer)
                            .total_cmp(
                                &node_position(b, mesh.aspect, response.rect).distance_sq(pointer),
                            )
                    })
                    .map_or(0, |(index, _)| index);
            }
            if response.dragged() {
                let rect = response.rect;
                let node = &mut mesh.nodes[self.node];
                // Keep nodes on the raster: a .data file infers its aspect from the widest
                // node, so one stray node would rescale the whole calibration on reload.
                node.x = (((pointer.x - rect.left()) / rect.width() * 2. - 1.) * mesh.aspect)
                    .clamp(-mesh.aspect, mesh.aspect);
                node.y = (1. - (pointer.y - rect.top()) / rect.height() * 2.).clamp(-1., 1.);
                self.mesh_revision = true;
            }
        }
        for (index, node) in mesh.nodes.iter().enumerate() {
            if node.intensity < 0. {
                continue;
            }
            ui.painter().circle_filled(
                node_position(node, mesh.aspect, response.rect),
                if index == self.node { 5. } else { 2. },
                if index == self.node {
                    ACCENT
                } else {
                    Color32::from_rgba_unmultiplied(210, 225, 235, 120)
                },
            );
        }
    }
    /// Errors float over the foot of the preview: prominent, and without moving the layout.
    fn error_banner(&mut self, ctx: &egui::Context, panel: egui::Rect) {
        let Some(message) = self.error.clone() else {
            return;
        };
        let warning = message.starts_with("Video is playing");
        // Tool output often ends in a newline, which would add an empty line.
        let mut shown = message.trim().to_owned();
        if shown.len() > 420 {
            let cut = (0..=420)
                .rev()
                .find(|index| shown.is_char_boundary(*index))
                .unwrap_or(0);
            shown.truncate(cut);
            shown.push('…');
        }
        let mut dismissed = false;
        egui::Area::new(egui::Id::new("error-banner"))
            .order(egui::Order::Foreground)
            .pivot(egui::Align2::CENTER_BOTTOM)
            .fixed_pos(panel.center_bottom() - Vec2::new(0., 10.))
            .show(ctx, |ui| {
                dismissed = theme::banner(
                    ui,
                    if warning { ACCENT } else { theme::DANGER },
                    if warning { "Warning" } else { "Error" },
                    &shown,
                    (panel.width() - 60.).clamp(200., 760.),
                );
            });
        if dismissed {
            self.error = None;
        }
    }
    fn projector_window(&mut self, ctx: &egui::Context) {
        if !self.projector {
            self.output_placed = false;
            return;
        }
        let target = self
            .displays
            .iter()
            .find(|display| Some(&display.id) == self.session.output_display.as_ref())
            .cloned();
        if self.session.output_display.is_some() && target.is_none() {
            self.projector = false;
            self.output_placed = false;
            self.error = Some("The selected display is disconnected. Reconnect it or choose another output display.".into());
            return;
        }
        let view = self.output_view();
        let renderer = self.renderer.clone();
        let mut close = false;
        let primary_scale = self
            .displays
            .iter()
            .find(|display| display.primary)
            .map_or(1., |display| display.scale)
            * ctx.zoom_factor();
        let initial_position = target
            .as_ref()
            .map_or(self.session.output_position, |display| {
                display.window_origin(primary_scale)
            });
        let fullscreen = self.projector_fullscreen && (target.is_none() || self.output_placed);
        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of("dome-projector"),
            egui::ViewportBuilder::default()
                .with_title("GenexDome · Projector output")
                .with_position(initial_position)
                .with_inner_size(self.session.output_size)
                .with_fullscreen(fullscreen),
            |ctx, _| {
                // Place the window using this viewport's actual DPI before fullscreen.
                if let Some(display) = &target {
                    if !self.output_placed {
                        let ppp = ctx.pixels_per_point();
                        let position = display.window_origin(ppp);
                        let placed = ctx.input(|i| {
                            i.viewport().outer_rect.is_some_and(|rect| {
                                (rect.min.x - position[0]).abs() < 2.
                                    && (rect.min.y - position[1]).abs() < 2.
                            })
                        });
                        if placed {
                            self.output_placed = true;
                        } else {
                            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(
                                egui::pos2(position[0], position[1]),
                            ));
                            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(
                                (display.size[0] as f32 * 0.8) / ppp,
                                (display.size[1] as f32 * 0.8) / ppp,
                            )));
                        }
                        ctx.request_repaint();
                    }
                }
                if ctx.input(|i| i.viewport().close_requested()) {
                    close = true;
                }
                if key_hit(ctx, egui::Key::Escape).is_some() {
                    self.projector_fullscreen = false;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                }
                if key_hit(ctx, egui::Key::B).is_some() {
                    self.session.view.blackout = !self.session.view.blackout;
                }
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE.fill(Color32::BLACK))
                    .show(ctx, |ui| {
                        if self.identify_until.is_some() {
                            ui.centered_and_justified(|ui| {
                                ui.label(
                                    RichText::new(
                                        target
                                            .as_ref()
                                            .map_or("Projector output".into(), |display| {
                                                display.label()
                                            }),
                                    )
                                    .size(40.)
                                    .color(Color32::WHITE),
                                );
                            });
                            ctx.request_repaint_after(Duration::from_millis(16));
                        } else {
                            renderer::canvas(
                                ui,
                                renderer.clone(),
                                view.clone(),
                                ui.available_size(),
                            );
                        }
                    });
            },
        );
        if close {
            self.projector = false;
        }
    }
    fn help_window(&mut self, ctx: &egui::Context) {
        if !self.help {
            return;
        }
        egui::Window::new("Keyboard shortcuts")
            .open(&mut self.help)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                for (group, rows) in [
                    (
                        "Show",
                        &[
                            ("Space", "Play / pause"),
                            ("Page Down / Page Up", "Next / previous cue"),
                            ("B", "Blackout (Ctrl+B while typing)"),
                            ("M", "Mute"),
                            (", / .", "Seek back / forward 10 seconds"),
                        ][..],
                    ),
                    (
                        "View",
                        &[
                            ("Drag preview", "Look around"),
                            ("Shift + drag", "Roll the view"),
                            ("Arrow keys", "Yaw and pitch"),
                            ("Mouse wheel", "Zoom the perspective view"),
                            ("Home", "Reset orientation"),
                        ][..],
                    ),
                    (
                        "Console",
                        &[
                            ("Ctrl+O / Ctrl+S", "Open / save session"),
                            ("Ctrl+Shift+S", "Save session as"),
                            ("F11", "Console fullscreen"),
                            ("Esc", "Leave fullscreen (console or projector window)"),
                            ("F1 or ?", "This panel"),
                        ][..],
                    ),
                ] {
                    ui.label(theme::caption(group));
                    egui::Grid::new(group)
                        .num_columns(2)
                        .spacing([18., 5.])
                        .show(ui, |ui| {
                            for (keys, action) in rows {
                                ui.label(
                                    RichText::new(*keys)
                                        .monospace()
                                        .color(ACCENT)
                                        .background_color(theme::BG_WIDGET),
                                );
                                ui.label(*action);
                                ui.end_row();
                            }
                        });
                    ui.add_space(8.);
                }
                theme::hint(
                    ui,
                    "Sessions and meshes keep the previous save beside them as a .bak file.",
                );
                ui.hyperlink_to("Projection guide", "https://paulbourke.net/dome/fishwarp/");
            });
    }
}
impl eframe::App for DomeApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.tick(ctx);
        self.header(ctx);
        self.transport(ctx);
        self.library(ctx);
        self.inspector(ctx);
        self.preview(ctx);
        if !ctx.input(|i| i.pointer.any_down()) {
            self.mesh_history.end_edit(&self.session.mesh);
        }
        if self.mesh_revision {
            self.renderer
                .lock()
                .unwrap()
                .set_mesh(self.session.mesh.clone());
            self.mesh_revision = false;
            ctx.request_repaint();
        }
        self.projector_window(ctx);
        self.clear_dialog(ctx);
        self.help_window(ctx);
        self.frame_count += 1;
        if self.frame_count >= 12
            && self.playback.pending.is_none()
            && self.screenshot.is_some()
            && (!self.screenshot_on_show_end || self.show_complete)
            && !self.screenshot_requested
        {
            self.screenshot_requested = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        }
        let captured = ctx.input(|i| {
            i.events.iter().find_map(|event| {
                if let egui::Event::Screenshot { image, .. } = event {
                    Some(image.clone())
                } else {
                    None
                }
            })
        });
        if let (Some(path), Some(image)) = (&self.screenshot, captured) {
            let bytes: Vec<u8> = image
                .pixels
                .iter()
                .flat_map(|color| color.to_array())
                .collect();
            if let Err(error) = image::save_buffer(
                path,
                &bytes,
                image.width() as u32,
                image.height() as u32,
                image::ColorType::Rgba8,
            ) {
                eprintln!("Screenshot failed: {error}");
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if self.screenshot.is_some()
            && self.frame_count
                > if self.screenshot_on_show_end {
                    1800
                } else {
                    300
                }
        {
            eprintln!("Screenshot timed out");
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
    fn on_exit(&mut self, gl: Option<&glow::Context>) {
        self.persist_prefs();
        self.playback.reset_source(String::new());
        if let Some(gl) = gl {
            self.renderer.lock().unwrap().destroy(gl);
        }
    }
}
/// A fresh press of `key` this frame, with its modifiers. Auto-repeat is ignored.
fn key_hit(ctx: &egui::Context, key: egui::Key) -> Option<egui::Modifiers> {
    ctx.input(|i| {
        i.events.iter().find_map(|event| match event {
            egui::Event::Key {
                key: pressed_key,
                pressed: true,
                repeat: false,
                modifiers,
                ..
            } if *pressed_key == key => Some(*modifiers),
            _ => None,
        })
    })
}
fn wrap_degrees(angle: f32) -> f32 {
    (angle + 180.).rem_euclid(360.) - 180.
}
fn stereo_combo(ui: &mut egui::Ui, id: &str, label: &str, value: &mut Stereo) {
    let name = |value| match value {
        Stereo::Mono => "Mono",
        Stereo::SideBySide => "Side by side",
        Stereo::TopBottom => "Top / bottom",
    };
    theme::row(ui, label, |ui| {
        egui::ComboBox::from_id_salt(id)
            .selected_text(name(*value))
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                for stereo in [Stereo::Mono, Stereo::SideBySide, Stereo::TopBottom] {
                    ui.selectable_value(value, stereo, name(stereo));
                }
            });
    });
}
fn vec3_ui(ui: &mut egui::Ui, label: &str, values: &mut [f32; 3]) {
    theme::row(ui, label, |ui| {
        ui.spacing_mut().item_spacing.x = 4.;
        for (value, name) in values.iter_mut().zip(["X ", "Y ", "Z "]) {
            ui.add(egui::DragValue::new(value).speed(0.005).prefix(name));
        }
    });
}
fn fit(available: Vec2, aspect: f32) -> Vec2 {
    let width = available.x.min(available.y * aspect).max(1.);
    Vec2::new(width, width / aspect)
}
fn node_position(node: &crate::mesh::Node, aspect: f32, rect: egui::Rect) -> egui::Pos2 {
    egui::pos2(
        rect.left() + (node.x / aspect + 1.) * 0.5 * rect.width(),
        rect.top() + (1. - node.y) * 0.5 * rect.height(),
    )
}
fn timecode(time: f64) -> String {
    let total = if time.is_finite() {
        time.max(0.) as u64
    } else {
        0
    };
    if total >= 3600 {
        format!(
            "{}:{:02}:{:02}",
            total / 3600,
            total % 3600 / 60,
            total % 60
        )
    } else {
        format!("{:02}:{:02}", total / 60, total % 60)
    }
}
fn built_in_title(source: Option<&str>) -> String {
    match source {
        Some("text") => "Dome message",
        Some("polar") => "Polar calibration grid",
        Some("cartesian") => "Cartesian grid",
        Some("bars") => "Colour bars",
        _ => "Night horizon",
    }
    .into()
}
fn session_frame(session: &Session) -> anyhow::Result<RgbaImage> {
    Ok(match session.built_in_source.as_deref() {
        Some("text") => {
            let background = session
                .view
                .background
                .as_ref()
                .map(|path| {
                    image::open(path).map(|image| {
                        image::imageops::resize(
                            &image.to_rgba8(),
                            1024,
                            1024,
                            image::imageops::FilterType::Triangle,
                        )
                    })
                })
                .transpose()?;
            projection::text_image_on(&session.text, 1024, background)
        }
        Some("polar") => projection::pattern(Pattern::PolarGrid, 1024),
        Some("cartesian") => projection::pattern(Pattern::CartesianGrid, 1024),
        Some("bars") => projection::pattern(Pattern::ColourBars, 1024),
        _ => projection::pattern(Pattern::Panorama, 1024),
    })
}
