use super::*;

impl DomeApp {
    pub(super) fn show_ui(&mut self, ui: &mut egui::Ui) {
        self.cue_ui(ui);
        theme::section(ui, "Run status", |ui| {
            ui.label(self.preloader.status());
            let state = if self.sequencer.transitioning() {
                " · transitioning"
            } else {
                ""
            };
            match self.cue_progress() {
                Some((at, total)) => {
                    ui.label(format!(
                        "Cue {} of {}{state}",
                        timecode(at),
                        timecode(total)
                    ));
                }
                None => {
                    ui.label(format!(
                        "Cue elapsed {}{state}",
                        timecode(self.sequencer.elapsed)
                    ));
                }
            }
            theme::hint(
                ui,
                "Auto advance runs the cue list. Loop repeats the show; without Auto advance, Loop repeats the current cue.",
            );
        });
        self.bundle_ui(ui);
        self.diagnostics_ui(ui);
    }
    fn cue_ui(&mut self, ui: &mut egui::Ui) {
        let Some(index) = self
            .playback
            .selected
            .filter(|index| *index < self.session.playlist.len())
        else {
            theme::section(ui, "Cue", |ui| {
                theme::hint(ui, "Select a cue in the library to edit its settings.");
            });
            return;
        };
        theme::section(ui, &format!("Cue {:02}", index + 1), |ui| {
            let item = &mut self.session.playlist[index];
            theme::row(ui, "Name", |ui| {
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut item.cue.name)
                            .hint_text("Uses the file name")
                            .desired_width(f32::INFINITY),
                    )
                    .changed()
                {
                    self.playback.title = item.label();
                }
            });
            let mut timed = item.cue.duration_seconds.is_some();
            if ui.checkbox(&mut timed, "Custom duration").changed() {
                item.cue.duration_seconds = timed.then_some(self.session.slide_seconds as f64);
            }
            if let Some(duration) = &mut item.cue.duration_seconds {
                theme::row(ui, "Duration", |ui| {
                    ui.add(
                        egui::DragValue::new(duration)
                            .range(0.1..=86400.)
                            .speed(0.1)
                            .suffix(" s"),
                    );
                });
                theme::hint(
                    ui,
                    "Movie: stop at this media time. Still: hold for this long.",
                );
            }
            let mut fade = item.cue.fade_seconds > 0.;
            if ui
                .checkbox(&mut fade, "Fade through black on entry")
                .changed()
            {
                item.cue.fade_seconds = if fade { 1. } else { 0. };
            }
            if fade {
                theme::slider(ui, "Fade", &mut item.cue.fade_seconds, 0.1..=10., " s", 1);
                theme::hint(
                    ui,
                    "Half out, half in. Loading holds black; audio follows the fade.",
                );
            }
            ui.add_space(4.);
            ui.label(theme::caption("View preset"));
            match &item.cue.view {
                Some(preset) => ui.label(format!(
                    "{} · yaw {:.0}° · pitch {:.0}° · roll {:.0}°",
                    item.projection.label(),
                    preset.yaw,
                    preset.pitch,
                    preset.roll
                )),
                None => ui.label(
                    RichText::new("Uses the session's default source view.").color(theme::TEXT_DIM),
                ),
            };
            ui.horizontal_wrapped(|ui| {
                if ui
                    .button("Store current view")
                    .on_hover_text("Recall this projection and orientation whenever the cue starts")
                    .clicked()
                {
                    item.projection = self.session.view.input;
                    item.cue.view = Some(crate::state::CueView::capture(&self.session.view));
                    self.status = "Cue projection and orientation stored".into();
                }
                if ui
                    .add_enabled(item.cue.view.is_some(), theme::ghost("Clear preset"))
                    .clicked()
                {
                    item.cue.view = None;
                }
            });
            if ui
                .add(theme::ghost("Use current view as show default"))
                .on_hover_text("Applies to every cue without its own preset")
                .clicked()
            {
                self.cue_base = crate::state::CueView::capture(&self.session.view);
                self.status = "Default source view updated".into();
            }
        });
    }
    fn bundle_ui(&mut self, ui: &mut egui::Ui) {
        theme::section(ui, "Portable show", |ui| {
            // Counted by the background asset check, not by touching the disk every frame.
            let missing = self.assets.report.missing.len();
            ui.horizontal_wrapped(|ui| {
                ui.label(format!(
                    "{} local · {} network",
                    self.assets.report.local_cues, self.assets.report.network_cues
                ));
                if missing > 0 {
                    theme::pill(ui, &format!("{missing} MISSING"), theme::DANGER, false);
                }
            });
            if missing > 0 {
                ui.collapsing("Missing assets", |ui| {
                    for path in &self.assets.report.missing {
                        ui.add(
                            egui::Label::new(
                                RichText::new(path.display().to_string())
                                    .size(11.5)
                                    .color(theme::TEXT_DIM),
                            )
                            .wrap(),
                        );
                    }
                });
            }
            ui.horizontal_wrapped(|ui| {
                if ui.button("Open bundle…").clicked() {
                    if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                        self.load_session(folder.join(crate::bundle::MANIFEST));
                        self.update_title(ui.ctx());
                    }
                }
                if ui
                    .button("Relink folder…")
                    .on_hover_text("Find missing media by file name under a folder")
                    .clicked()
                {
                    if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                        self.relink(&folder);
                    }
                }
            });
            theme::row(ui, "Bundle name", |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.bundle_name).desired_width(f32::INFINITY),
                );
            });
            let name = self.bundle_name.trim().to_owned();
            let valid = !name.is_empty()
                && std::path::Path::new(&name).components().count() == 1
                && matches!(
                    std::path::Path::new(&name).components().next(),
                    Some(std::path::Component::Normal(_))
                );
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        valid && self.bundle_job.is_none() && missing == 0,
                        egui::Button::new("Export show bundle…"),
                    )
                    .on_disabled_hover_text(if missing > 0 {
                        "Relink or remove the missing assets first"
                    } else if self.bundle_job.is_some() {
                        "An export is already running"
                    } else {
                        "Enter a plain folder name"
                    })
                    .clicked()
                {
                    if let Some(parent) = rfd::FileDialog::new().pick_folder() {
                        let destination = parent.join(&name);
                        let session = self.session_for_save();
                        let (tx, rx) = mpsc::channel();
                        self.bundle_job = Some(rx);
                        std::thread::spawn(move || {
                            let _ = tx.send(crate::bundle::export(&session, &destination));
                        });
                        self.status = "Copying show assets…".into();
                    }
                }
                if self.bundle_job.is_some() {
                    ui.spinner();
                }
            });
            theme::hint(
                ui,
                "Copies local media and the backdrop with calibration and cue settings. Network cues still need internet.",
            );
        });
    }
    fn relink(&mut self, folder: &Path) {
        let mut candidate = self.session.clone();
        match crate::bundle::relink_folder(&mut candidate, folder) {
            Ok(report) => {
                let selected = self.playback.selected;
                let active_changed = selected.is_some_and(|index| {
                    candidate.playlist[index].path != self.session.playlist[index].path
                });
                self.session = candidate;
                self.preloader.clear();
                if active_changed {
                    if let Some(index) = selected {
                        self.select(index);
                    }
                }
                self.refresh_background();
                self.status = format!(
                    "Relinked {} assets · {} unresolved",
                    report.linked,
                    report.unresolved.len()
                );
            }
            Err(error) => self.error = Some(format!("{error:#}")),
        }
    }
    fn diagnostics_ui(&mut self, ui: &mut egui::Ui) {
        theme::section(ui, "Playback diagnostics", |ui| {
            let line = |ui: &mut egui::Ui, label: &str, value: String| {
                theme::row(ui, label, |ui| {
                    ui.label(RichText::new(value).monospace().color(theme::TEXT));
                });
            };
            if let Some(stats) = &self.diagnostics.video {
                line(
                    ui,
                    "Source",
                    format!(
                        "{} × {} · {:.2} fps",
                        stats.width, stats.height, stats.source_fps
                    ),
                );
                line(ui, "Decoded", format!("{:.1} fps", stats.decoded_fps()));
                line(ui, "Delivered", format!("{:.1} fps", stats.presented_fps()));
                line(
                    ui,
                    "Frames",
                    format!("{} in · {} shown", stats.decoded, stats.presented),
                );
                line(
                    ui,
                    "Dropped",
                    format!(
                        "{} late · {} replaced",
                        stats.dropped_late, stats.dropped_unpresented
                    ),
                );
            } else {
                theme::hint(ui, "Play a movie to collect frame statistics.");
            }
            line(
                ui,
                "Upload",
                format!(
                    "{:.2} ms avg · {:.2} max",
                    self.diagnostics.upload_average_ms(),
                    self.diagnostics.upload_max_ms
                ),
            );
            line(
                ui,
                "Video − audio",
                self.diagnostics
                    .av_offset_ms
                    .map_or_else(|| "no audio clock".into(), |ms| format!("{ms:+.1} ms")),
            );
            if ui.add(theme::ghost("Save diagnostics JSON…")).clicked() {
                if let Some(path) = rfd::FileDialog::new()
                    .set_file_name("playback-diagnostics.json")
                    .save_file()
                {
                    match self.diagnostics.save(&path) {
                        Ok(()) => self.status = "Diagnostics saved".into(),
                        Err(error) => self.error = Some(error.to_string()),
                    }
                }
            }
            theme::hint(
                ui,
                "Rates average the current decode run. Delivery is to the console, not measured projector refresh. Upload is CPU submission time.",
            );
        });
    }
    pub(super) fn session_for_save(&self) -> Session {
        let mut session = self.session.clone();
        // Save the default source view independently of the currently selected cue preset.
        if self
            .playback
            .selected
            .and_then(|index| self.session.playlist.get(index))
            .is_some_and(|item| item.cue.view.is_some())
        {
            self.cue_base.apply(&mut session.view);
        }
        session
    }
}
