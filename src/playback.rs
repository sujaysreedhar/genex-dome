//! Playback/source transitions, independent of egui and OpenGL.
use crate::media::{Audio, Decoder, LoadJob, MediaInfo, Waker};
use image::RgbaImage;

/// One opening frame and probe result, keyed by source and decode resolution.
#[derive(Default)]
pub struct Preloader {
    key: Option<(String, u32)>,
    pending: Option<LoadJob>,
    ready: Option<anyhow::Result<(MediaInfo, RgbaImage)>>,
}
impl Preloader {
    pub fn ensure(&mut self, target: Option<String>, max_height: u32) {
        let key = target.map(|target| (target, max_height));
        if self.key == key {
            return;
        }
        self.clear();
        if let Some((target, height)) = &key {
            self.pending = Some(LoadJob::start(target.clone(), 0., *height));
        }
        self.key = key;
    }
    pub fn poll(&mut self) {
        if let Some(result) = self.pending.as_ref().and_then(LoadJob::poll) {
            self.pending = None;
            self.ready = Some(result);
        }
    }
    pub fn take(
        &mut self,
        target: &str,
        max_height: u32,
    ) -> Option<anyhow::Result<(MediaInfo, RgbaImage)>> {
        if self
            .key
            .as_ref()
            .is_some_and(|(path, height)| path == target && *height == max_height)
            && self.ready.is_some()
        {
            self.key = None;
            self.ready.take()
        } else {
            None
        }
    }
    pub fn clear(&mut self) {
        self.pending = None;
        self.ready = None;
        self.key = None;
    }
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }
    pub fn status(&self) -> &str {
        match &self.ready {
            Some(Ok(_)) => "Next cue ready",
            Some(Err(_)) => "Next preload failed · select cue to see error",
            None if self.pending.is_some() => "Preloading next cue…",
            None => "Preload idle",
        }
    }
}

pub struct Playback {
    pub info: Option<MediaInfo>,
    pub pending: Option<LoadJob>,
    pub selected: Option<usize>,
    pub decoder: Option<Decoder>,
    pub audio: Option<Audio>,
    pub playing: bool,
    pub ended: bool,
    pub position: f64,
    pub scrub: Option<f64>,
    pub speed: f32,
    pub max_height: u32,
    pub title: String,
    pub capture_active: bool,
    pub startup_autoplay: bool,
    /// The pending load refreshes the current source (a paused seek), so its failure
    /// or cancellation must leave the source loaded.
    pub reloading: bool,
    /// Given to each decoder so new frames wake the UI instead of being polled for.
    pub waker: Option<Waker>,
}
impl Default for Playback {
    fn default() -> Self {
        Self {
            info: None,
            pending: None,
            selected: None,
            decoder: None,
            audio: None,
            playing: false,
            ended: false,
            position: 0.,
            scrub: None,
            speed: 1.,
            max_height: 1080,
            title: "Night horizon".into(),
            capture_active: false,
            startup_autoplay: false,
            reloading: false,
            waker: None,
        }
    }
}
impl Playback {
    pub fn pause(&mut self) {
        if let Some(decoder) = &self.decoder {
            self.position = decoder.position();
        }
        self.decoder = None;
        self.audio = None;
        self.playing = false;
        self.capture_active = false;
    }
    pub fn reset_source(&mut self, title: String) {
        self.pause();
        self.pending = None; // Dropping a job cancels its active subprocess.
        self.info = None;
        self.selected = None;
        self.position = 0.;
        self.ended = false;
        self.scrub = None;
        self.startup_autoplay = false;
        self.reloading = false;
        self.title = title;
    }
    pub fn load(&mut self, target: String, seek: f64) {
        self.pending = None;
        self.reloading = false;
        self.pending = Some(LoadJob::start(target, seek, self.max_height));
    }
    pub fn poll_load(&mut self) -> Option<anyhow::Result<RgbaImage>> {
        let result = self.pending.as_ref()?.poll()?;
        self.pending = None;
        let reloading = std::mem::take(&mut self.reloading);
        Some(match result {
            Ok((info, frame)) => {
                self.info = Some(info);
                Ok(frame)
            }
            Err(error) => {
                if !reloading {
                    self.info = None;
                }
                self.startup_autoplay = false;
                Err(error)
            }
        })
    }
    pub fn cancel_load(&mut self) {
        self.pending = None;
        self.startup_autoplay = false;
        if !std::mem::take(&mut self.reloading) {
            self.info = None;
        }
        self.playing = false;
    }
    /// Returns a non-fatal audio warning; video may still play without a device.
    pub fn play(&mut self, volume: f32) -> anyhow::Result<Option<String>> {
        if self.pending.is_some() {
            return Ok(None);
        }
        let mut warning = None;
        // Restart only after the stream itself ended. Comparing the position with the
        // container duration replays just the tail when audio outlasts the picture.
        let restart = std::mem::take(&mut self.ended);
        if let Some(info) = &self.info {
            if info.is_video {
                if restart {
                    self.position = 0.;
                }
                let decoder = Decoder::video(info, self.position, self.speed, self.max_height)?;
                if let Some(waker) = &self.waker {
                    decoder.set_waker(waker.clone());
                }
                self.decoder = Some(decoder);
                if info.has_audio {
                    match Audio::start(info, self.position, self.speed, volume) {
                        Ok(audio) => self.audio = Some(audio),
                        Err(error) => {
                            warning = Some(format!("Video is playing; audio unavailable: {error}"))
                        }
                    }
                }
            }
        }
        self.playing = true;
        Ok(warning)
    }
    pub fn seek(&mut self, to: f64, volume: f32) -> anyhow::Result<Option<String>> {
        self.ended = false;
        self.scrub = None;
        let was = self.playing;
        self.pause();
        if let Some(info) = self.info.clone() {
            self.position = to.max(0.).min(if info.duration > 0. {
                (info.duration - 0.001).max(0.)
            } else {
                to.max(0.)
            });
            if was {
                return self.play(volume);
            }
            if info.is_video {
                // A frame can only be fetched from before the final frame's timestamp.
                if info.duration > 0. && info.frame_rate > 0. {
                    self.position = self
                        .position
                        .min((info.duration - 1.5 / info.frame_rate).max(0.));
                }
                self.load(info.source, self.position);
                self.reloading = true;
            }
        }
        Ok(None)
    }
    pub fn rewind(&mut self) -> anyhow::Result<Option<String>> {
        self.pause();
        self.startup_autoplay = false;
        self.seek(0., 0.)
    }
}
