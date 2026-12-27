use super::*;

impl DomeApp {
    pub(super) fn inspector(&mut self, ctx: &egui::Context) {
        egui::SidePanel::right("inspector")
            .default_width(340.)
            .width_range(320. ..=460.)
            .resizable(true)
            .frame(theme::panel_frame(
                theme::BG_PANEL,
                egui::Margin::symmetric(12, 10),
            ))
            .show(ctx, |ui| {
                let before = self.tab;
                theme::tab_bar(
                    ui,
                    &mut self.tab,
                    &[
                        (Tab::Projection, "Projection"),
                        (Tab::Calibration, "Calibration"),
                        (Tab::Output, "Output"),
                        (Tab::Show, "Show"),
                    ],
                );
                if before != self.tab {
                    self.persist_prefs();
                }
                ui.add_space(4.);
                egui::ScrollArea::vertical()
                    .id_salt("inspector-scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| match self.tab {
                        Tab::Projection => self.projection_ui(ui),
                        Tab::Calibration => self.calibration_ui(ui),
                        Tab::Output => self.output_ui(ui),
                        Tab::Show => self.show_ui(ui),
                    });
            });
    }
    fn projection_ui(&mut self, ui: &mut egui::Ui) {
        theme::section(ui, "Mapping", |ui| {
            let old_input = self.session.view.input;
            theme::row(ui, "Source", |ui| {
                egui::ComboBox::from_id_salt("input")
                    .selected_text(self.session.view.input.label())
                    .width(ui.available_width())
                    .show_ui(ui, |ui| {
                        for projection in Projection::ALL {
                            ui.selectable_value(
                                &mut self.session.view.input,
                                projection,
                                projection.label(),
                            );
                        }
                    })
                    .response
                    .on_hover_text("How the media itself is projected");
            });
            let view = &mut self.session.view;
            if old_input != view.input {
                // Each family has its own natural field of view: 90° carried out of a
                // perspective source would crop a fisheye to a quarter of the dome.
                if view.input == Projection::Perspective {
                    view.source_fov = 90.;
                } else if old_input == Projection::Perspective {
                    view.source_fov = 180.;
                }
                view.normalize_source_fov();
            }
            let input = view.input;
            if let Some(item) = self
                .playback
                .selected
                .and_then(|index| self.session.playlist.get_mut(index))
            {
                item.projection = input;
            }
            theme::row(ui, "Output", |ui| {
                egui::ComboBox::from_id_salt("output")
                    .selected_text(self.session.view.output.label())
                    .width(ui.available_width())
                    .show_ui(ui, |ui| {
                        for output in Output::ALL {
                            ui.selectable_value(
                                &mut self.session.view.output,
                                output,
                                output.label(),
                            );
                        }
                    })
                    .response
                    .on_hover_text("What the projector receives");
            });
        });
        let view = &mut self.session.view;
        let projected = view.output != Output::Source && view.input != Projection::Prewarped;
        if projected {
            theme::section(ui, "Orientation", |ui| {
                theme::slider(ui, "Yaw", &mut view.yaw, -180. ..=180., "°", 1);
                theme::slider(ui, "Pitch", &mut view.pitch, -90. ..=90., "°", 1);
                theme::slider(ui, "Roll", &mut view.roll, -180. ..=180., "°", 1);
                let level = view.yaw == 0. && view.pitch == 0. && view.roll == 0.;
                if ui
                    .add_enabled(!level, theme::ghost("Reset orientation"))
                    .on_hover_text("Home")
                    .clicked()
                {
                    view.yaw = 0.;
                    view.pitch = 0.;
                    view.roll = 0.;
                }
            });
            let dome = matches!(view.output, Output::Fisheye | Output::Mirror);
            let source = matches!(
                view.input,
                Projection::Perspective | Projection::Fisheye | Projection::Cylindrical
            );
            let perspective = view.output == Output::Perspective;
            if dome || source || perspective {
                theme::section(ui, "Field of view", |ui| {
                    if dome {
                        theme::slider(ui, "Dome", &mut view.fisheye_fov, 90. ..=240., "°", 1);
                    }
                    if source {
                        let maximum = View::max_source_fov(view.input);
                        theme::slider(ui, "Source", &mut view.source_fov, 10. ..=maximum, "°", 1);
                    }
                    if perspective {
                        theme::slider(ui, "View", &mut view.perspective_fov, 20. ..=150., "°", 1);
                    }
                });
            }
        }
        theme::section(ui, "Image", |ui| {
            theme::slider(ui, "Brightness", &mut view.brightness, 0. ..=2., "", 2);
            theme::slider(ui, "Gamma", &mut view.gamma, 0.2..=3., "", 2);
            theme::row(ui, "Flip", |ui| {
                ui.checkbox(&mut view.flip_x, "Horizontal");
                ui.checkbox(&mut view.flip_y, "Vertical");
            });
        });
        theme::section(ui, "Lens & stereo", |ui| {
            if projected {
                theme::slider(ui, "Offset X", &mut view.offset[0], -0.65..=0.65, " R", 2)
                    .on_hover_text("Off-centre fisheye lens, in dome radii");
                theme::slider(ui, "Offset Y", &mut view.offset[1], -0.65..=0.65, " R", 2)
                    .on_hover_text("Off-centre fisheye lens, in dome radii");
            }
            stereo_combo(ui, "stereo in", "Stereo in", &mut view.stereo_input);
            stereo_combo(ui, "stereo out", "Stereo out", &mut view.stereo_output);
        });
        theme::section(ui, "Backdrop", |ui| {
            let name = self.session.view.background.as_ref().map(|path| {
                path.file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy()
                    .into_owned()
            });
            ui.add(
                egui::Label::new(
                    RichText::new(name.as_deref().unwrap_or("None")).color(theme::TEXT_DIM),
                )
                .truncate(),
            );
            ui.horizontal(|ui| {
                if ui.button("Choose image…").clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("Fisheye image", &["png", "jpg", "jpeg", "tga"])
                        .pick_file()
                    {
                        self.session.view.background = Some(path);
                        self.refresh_background();
                    }
                }
                if ui
                    .add_enabled(name.is_some(), theme::ghost("Clear"))
                    .clicked()
                {
                    self.session.view.background = None;
                    self.refresh_background();
                }
            });
            theme::hint(
                ui,
                "A fisheye image shown around flat media and behind the dome message.",
            );
        });
        theme::section(ui, "Dome message", |ui| {
            ui.add(
                egui::TextEdit::multiline(&mut self.session.text)
                    .desired_rows(3)
                    .hint_text("Text to wrap around the dome")
                    .desired_width(f32::INFINITY),
            );
            if ui.button("Show warped message").clicked() {
                // Render before replacing the active source, so bad backdrop paths do not destroy it.
                let mut candidate = self.session.clone();
                candidate.built_in_source = Some("text".into());
                match session_frame(&candidate) {
                    Ok(frame) => {
                        self.sequencer.reset();
                        self.preloader.clear();
                        self.playback.reset_source("Dome message".into());
                        self.error = None;
                        self.session.built_in_source = candidate.built_in_source;
                        self.session.view.input = Projection::Fisheye;
                        self.session.view.source_fov = 180.;
                        self.set_frame(frame);
                        self.status = "Built-in presentation source".into();
                    }
                    Err(error) => self.error = Some(error.to_string()),
                }
            }
        });
    }
    fn calibration_ui(&mut self, ui: &mut egui::Ui) {
        theme::section(ui, "Warp mesh", |ui| {
            match &self.session.mesh {
                Some(mesh) => {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("{} × {} nodes", mesh.width, mesh.height))
                                .strong(),
                        );
                        if self.mesh_history.modified(&self.session.mesh) {
                            theme::pill(ui, "UNSAVED", ACCENT, false)
                                .on_hover_text("The mesh differs from the last loaded or saved file");
                        }
                    });
                    theme::hint(
                        ui,
                        &format!(
                            "{:.3}:1 raster · {} of {} nodes active",
                            mesh.aspect,
                            mesh.nodes
                                .iter()
                                .filter(|node| node.intensity >= 0.)
                                .count(),
                            mesh.nodes.len()
                        ),
                    );
                }
                None => theme::hint(
                    ui,
                    "No mesh loaded. Load a Bourke .data file, or generate one from the geometry below.",
                ),
            }
            ui.horizontal(|ui| {
                if ui.button("Load .data…").clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("Bourke warp mesh", &["data"])
                        .pick_file()
                    {
                        self.load_mesh(path);
                    }
                }
                if ui
                    .add_enabled(
                        self.session.mesh.is_some(),
                        egui::Button::new("Save .data…"),
                    )
                    .clicked()
                {
                    if let Some(mesh) = &self.session.mesh {
                        if let Some(path) = rfd::FileDialog::new()
                            .set_file_name("warpmap.data")
                            .save_file()
                        {
                            match mesh.save(&path) {
                                Ok(()) => {
                                    self.mesh_history.mark_saved(&self.session.mesh);
                                    self.status = "Calibration saved".into();
                                }
                                Err(error) => self.error = Some(error.to_string()),
                            }
                        }
                    }
                }
            });
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(self.mesh_history.can_undo(), theme::ghost("Undo"))
                    .clicked()
                {
                    self.mesh_history.undo(&mut self.session.mesh);
                    self.mesh_revision = true;
                    self.node = 0;
                }
                if ui
                    .add_enabled(self.mesh_history.can_redo(), theme::ghost("Redo"))
                    .clicked()
                {
                    self.mesh_history.redo(&mut self.session.mesh);
                    self.mesh_revision = true;
                    self.node = 0;
                }
                if ui
                    .add(theme::ghost("Show polar grid"))
                    .on_hover_text("Put the polar calibration grid on the dome")
                    .clicked()
                {
                    self.show_pattern(Pattern::PolarGrid);
                }
            });
        });
        theme::section(ui, "Generate from geometry", |ui| {
            theme::hint(ui, "Metres, with the origin at the dome centre.");
            let optics = &mut self.session.optics;
            ui.collapsing("Dome & mirror", |ui| {
                theme::row(ui, "Dome radius", |ui| {
                    ui.add(
                        egui::DragValue::new(&mut optics.dome_radius)
                            .speed(0.01)
                            .range(0.01..=100.)
                            .suffix(" m"),
                    );
                });
                vec3_ui(ui, "Dome centre", &mut optics.dome_center);
                theme::row(ui, "Dome tilt", |ui| {
                    ui.add(
                        egui::DragValue::new(&mut optics.dome_tilt)
                            .speed(0.1)
                            .suffix("°"),
                    );
                });
                theme::row(ui, "Mirror radius", |ui| {
                    ui.add(
                        egui::DragValue::new(&mut optics.mirror_radius)
                            .speed(0.001)
                            .range(0.01..=10.)
                            .suffix(" m"),
                    );
                });
                vec3_ui(ui, "Mirror centre", &mut optics.mirror_center);
            });
            ui.collapsing("Projector", |ui| {
                vec3_ui(ui, "Position", &mut optics.projector);
                theme::row(ui, "Yaw", |ui| {
                    ui.add(
                        egui::DragValue::new(&mut optics.projector_yaw)
                            .speed(0.1)
                            .suffix("°"),
                    );
                });
                theme::row(ui, "Tilt", |ui| {
                    ui.add(
                        egui::DragValue::new(&mut optics.projector_pitch)
                            .speed(0.1)
                            .suffix("°"),
                    );
                });
                theme::row(ui, "Throw ratio", |ui| {
                    ui.add(
                        egui::DragValue::new(&mut optics.throw_ratio)
                            .speed(0.01)
                            .range(0.1..=20.),
                    );
                });
                theme::row(ui, "Lens shift", |ui| {
                    ui.add(egui::DragValue::new(&mut optics.lens_shift).speed(0.01));
                });
            });
            ui.collapsing("Raster & grid", |ui| {
                theme::row(ui, "Aspect", |ui| {
                    ui.spacing_mut().item_spacing.x = 4.;
                    ui.add(
                        egui::DragValue::new(&mut optics.aspect)
                            .speed(0.01)
                            .range(0.2..=5.)
                            .max_decimals(3),
                    );
                    for (label, aspect) in [("16:9", 16. / 9.), ("16:10", 1.6), ("4:3", 4. / 3.)] {
                        if ui.small_button(label).clicked() {
                            optics.aspect = aspect;
                        }
                    }
                });
                theme::row(ui, "Grid", |ui| {
                    ui.add(
                        egui::DragValue::new(&mut optics.grid_width)
                            .range(2..=256)
                            .suffix(" cols"),
                    );
                    ui.add(
                        egui::DragValue::new(&mut optics.grid_height)
                            .range(2..=256)
                            .suffix(" rows"),
                    );
                });
                ui.checkbox(
                    &mut optics.brightness_correction,
                    "Estimate brightness compensation",
                );
            });
            ui.add_space(2.);
            ui.horizontal(|ui| {
                if ui.add(theme::primary("Generate preview")).clicked() {
                    self.candidate_mesh = None;
                    match self.session.optics.generate().and_then(|mesh| {
                        MeshHistory::validate_candidate(&mesh)?;
                        Ok(mesh)
                    }) {
                        Ok(mesh) => {
                            self.candidate_mesh = Some(mesh);
                            self.error = None;
                        }
                        Err(error) => self.error = Some(error.to_string()),
                    }
                }
                if ui
                    .add(theme::ghost("Flat mapping"))
                    .on_hover_text("Replace the mesh with an undistorted grid of this size")
                    .clicked()
                {
                    let optics = &self.session.optics;
                    self.apply_mesh(WarpMesh::identity(
                        optics.grid_width,
                        optics.grid_height,
                        optics.aspect,
                    ));
                }
            });
            if let Some(mesh) = &self.candidate_mesh {
                ui.add_space(4.);
                ui.label(theme::caption("Preview · output unchanged"));
                let (rect, _) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width(), 130.),
                    egui::Sense::hover(),
                );
                ui.painter().rect_filled(rect, 4., Color32::BLACK);
                let area = egui::Rect::from_center_size(
                    rect.center(),
                    fit(rect.size() - Vec2::splat(8.), mesh.aspect),
                );
                wireframe(ui.painter(), mesh, area);
                theme::hint(
                    ui,
                    &format!(
                        "{} active nodes",
                        mesh.nodes
                            .iter()
                            .filter(|node| node.intensity >= 0.)
                            .count()
                    ),
                );
                ui.horizontal(|ui| {
                    if ui.add(theme::primary("Apply warp")).clicked() {
                        if let Some(mesh) = self.candidate_mesh.take() {
                            if self.apply_mesh(mesh) {
                                self.status =
                                    "Warp applied · Undo restores the previous calibration".into();
                            }
                        }
                    }
                    if ui.add(theme::ghost("Discard")).clicked() {
                        self.candidate_mesh = None;
                    }
                });
            }
        });
        theme::section(ui, "Node editing", |ui| {
            let editable = self.session.mesh.is_some()
                && self.session.view.output == Output::Mirror
                && !self.preview_source;
            if !editable {
                self.edit_mesh = false;
            }
            ui.add_enabled(
                editable,
                egui::Checkbox::new(&mut self.edit_mesh, "Drag nodes on the preview"),
            )
            .on_disabled_hover_text(if self.session.mesh.is_none() {
                "Load or generate a warp mesh first"
            } else {
                "Set the output to the mirror warp and the preview to Projected"
            });
            let Some(mesh) = &mut self.session.mesh else {
                return;
            };
            let last = mesh.nodes.len() - 1;
            self.node = self.node.min(last);
            theme::row(ui, "Node", |ui| {
                ui.add(egui::DragValue::new(&mut self.node).range(0..=last));
                ui.label(
                    RichText::new(format!(
                        "column {} · row {}",
                        self.node % mesh.width + 1,
                        self.node / mesh.width + 1
                    ))
                    .color(theme::TEXT_MUTE),
                );
            });
            let aspect = mesh.aspect;
            let before = mesh.nodes[self.node];
            let node = &mut mesh.nodes[self.node];
            let mut changed = false;
            // Screen coordinates stay on the raster: a .data file infers its aspect from
            // the widest node, so one stray value would rescale the calibration on reload.
            theme::row(ui, "Screen", |ui| {
                for (value, prefix, limit) in [(&mut node.x, "X ", aspect), (&mut node.y, "Y ", 1.)]
                {
                    changed |= ui
                        .add(
                            egui::DragValue::new(value)
                                .speed(0.001)
                                .range(-limit..=limit)
                                .clamp_existing_to_range(false)
                                .prefix(prefix),
                        )
                        .changed();
                }
            });
            theme::row(ui, "Texture", |ui| {
                for (value, prefix) in [(&mut node.u, "U "), (&mut node.v, "V ")] {
                    changed |= ui
                        .add(egui::DragValue::new(value).speed(0.001).prefix(prefix))
                        .changed();
                }
            });
            changed |= theme::slider(ui, "Intensity", &mut node.intensity, -1. ..=1., "", 2)
                .on_hover_text("Brightness of this node; below zero masks it out")
                .changed();
            if changed {
                // The undo snapshot is only built when an edit starts, not on every frame.
                let index = self.node;
                self.mesh_history.begin_edit_with(|| {
                    let mut original = mesh.clone();
                    original.nodes[index] = before;
                    Some(original)
                });
                self.mesh_revision = true;
            }
            theme::hint(ui, "Undo restores the previous edit.");
        });
    }
    fn output_ui(&mut self, ui: &mut egui::Ui) {
        theme::section(ui, "Projector display", |ui| {
            let old_display = self.session.output_display.clone();
            let selected = self
                .displays
                .iter()
                .find(|display| Some(&display.id) == old_display.as_ref())
                .map_or_else(
                    || {
                        if old_display.is_some() {
                            "Display disconnected".into()
                        } else {
                            "Manual position".into()
                        }
                    },
                    |display| display.label(),
                );
            egui::ComboBox::from_id_salt("display picker")
                .width(ui.available_width())
                .selected_text(selected)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.session.output_display, None, "Manual position");
                    for display in &self.displays {
                        ui.selectable_value(
                            &mut self.session.output_display,
                            Some(display.id.clone()),
                            display.label(),
                        );
                    }
                });
            if old_display != self.session.output_display {
                self.output_placed = false;
            }
            ui.horizontal(|ui| {
                if ui.add(theme::ghost("Refresh")).clicked() {
                    self.displays = crate::displays::list();
                }
                if ui
                    .add_enabled(
                        self.session.output_display.is_some(),
                        theme::ghost("Identify"),
                    )
                    .on_hover_text("Show the display's name on it for three seconds")
                    .on_disabled_hover_text("Choose a display first")
                    .clicked()
                {
                    // Identify borrows the output window and hands it back afterwards.
                    self.identify_restore.get_or_insert(self.projector);
                    self.projector = true;
                    self.identify_until = Some(Instant::now() + Duration::from_secs(3));
                }
            });
            if self.displays.is_empty() {
                theme::hint(
                    ui,
                    "Automatic display selection is available on Windows. Use manual placement here.",
                );
            }
            ui.checkbox(&mut self.projector, "Output window open");
            ui.checkbox(&mut self.projector_fullscreen, "Fullscreen on the display");
            let manual = self.session.output_display.is_none();
            ui.add_enabled_ui(manual, |ui| {
                theme::row(ui, "Position", |ui| {
                    for (value, prefix) in self.session.output_position.iter_mut().zip(["X ", "Y "])
                    {
                        ui.add(egui::DragValue::new(value).speed(1.).prefix(prefix));
                    }
                });
            })
            .response
            .on_disabled_hover_text("Set by the chosen display");
            theme::row(ui, "Window size", |ui| {
                for (value, prefix) in self.session.output_size.iter_mut().zip(["W ", "H "]) {
                    ui.add(
                        egui::DragValue::new(value)
                            .range(64. ..=8192.)
                            .prefix(prefix),
                    );
                }
            });
            if manual {
                theme::hint(
                    ui,
                    "Logical pixels. Put X/Y inside the projector's display, then go fullscreen. Use extended desktop mode.",
                );
            }
        });
        theme::section(ui, "Blackout", |ui| {
            let blackout = self.session.view.blackout;
            if ui
                .add(theme::danger(
                    if blackout {
                        "Restore output"
                    } else {
                        "Blackout projector"
                    },
                    blackout,
                ))
                .on_hover_text("B, or Ctrl+B while typing")
                .clicked()
            {
                self.session.view.blackout = !blackout;
            }
            theme::slider(
                ui,
                "Fade time",
                &mut self.session.blackout_fade,
                0. ..=10.,
                " s",
                1,
            )
            .on_hover_text("How long Blackout takes to fade out and back in. 0 is a cut.");
        });
        theme::section(ui, "Playback quality", |ui| {
            let old_height = self.playback.max_height;
            theme::row(ui, "Decode height", |ui| {
                egui::ComboBox::from_id_salt("decode height")
                    .width(ui.available_width())
                    .selected_text(format!("Up to {} px", self.playback.max_height))
                    .show_ui(ui, |ui| {
                        for height in [720, 1080, 2160, 4320] {
                            ui.selectable_value(
                                &mut self.playback.max_height,
                                height,
                                format!("{height} px"),
                            );
                        }
                    });
            });
            if self.playback.max_height != old_height {
                self.seek(self.playback.position);
            }
            theme::hint(
                ui,
                "Movies taller than this are scaled down while decoding. Lower it if playback drops frames.",
            );
        });
        theme::section(ui, "Frame export", |ui| {
            theme::row(ui, "Size", |ui| {
                for (value, prefix) in self.export_size.iter_mut().zip(["W ", "H "]) {
                    ui.add(egui::DragValue::new(value).range(64..=8192).prefix(prefix));
                }
            });
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        self.exporting.is_none(),
                        egui::Button::new("Export projected PNG…"),
                    )
                    .clicked()
                {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("PNG", &["png"])
                        .set_file_name("dome-output.png")
                        .save_file()
                    {
                        self.export(path);
                    }
                }
                if self.exporting.is_some() {
                    ui.spinner();
                    ui.label(RichText::new("Rendering…").color(theme::TEXT_MUTE));
                }
            });
        });
        theme::section(ui, "Live screen capture", |ui| {
            theme::hint(ui, "Warp a fisheye region of the desktop from another app.");
            ui.add_enabled_ui(!self.playback.capture_active, |ui| {
                theme::row(ui, "Top left", |ui| {
                    let [x, y, ..] = &mut self.capture_rect;
                    ui.add(egui::DragValue::new(x).prefix("X "));
                    ui.add(egui::DragValue::new(y).prefix("Y "));
                });
                theme::row(ui, "Size", |ui| {
                    let [_, _, width, height] = &mut self.capture_rect;
                    ui.add(egui::DragValue::new(width).range(64..=8192).prefix("W "));
                    ui.add(egui::DragValue::new(height).range(64..=8192).prefix("H "));
                });
            });
            let active = self.playback.capture_active;
            let button = if active {
                theme::danger("Stop capture", true)
            } else {
                egui::Button::new("Start capture")
            };
            if ui.add(button).clicked() {
                if active {
                    self.stop();
                } else {
                    self.playback.reset_source("Live screen capture".into());
                    self.sequencer.reset();
                    self.preloader.clear();
                    self.error = None;
                    match Decoder::capture(self.capture_rect, 30) {
                        Ok(decoder) => {
                            if let Some(waker) = self.playback.waker.clone() {
                                decoder.set_waker(waker);
                            }
                            self.playback.decoder = Some(decoder);
                            self.playback.playing = true;
                            self.playback.capture_active = true;
                            self.status = "Capturing selected desktop region".into();
                        }
                        Err(error) => self.error = Some(error.to_string()),
                    }
                }
            }
            theme::hint(
                ui,
                "Keep this console outside the capture region to avoid a feedback loop.",
            );
        });
    }
}
/// Draw a mesh as one polyline per grid row and column, broken at masked nodes.
/// A 64 × 64 mesh is about 130 paths instead of 24 000 separate segments.
fn wireframe(painter: &egui::Painter, mesh: &WarpMesh, rect: egui::Rect) {
    let stroke = egui::Stroke::new(0.5_f32, ACCENT);
    let mut run = Vec::new();
    let mut line = |indices: &mut dyn Iterator<Item = usize>| {
        for index in indices {
            let node = &mesh.nodes[index];
            if node.intensity >= 0. {
                run.push(node_position(node, mesh.aspect, rect));
            } else if run.len() > 1 {
                painter.add(egui::Shape::line(std::mem::take(&mut run), stroke));
            } else {
                run.clear();
            }
        }
        if run.len() > 1 {
            painter.add(egui::Shape::line(std::mem::take(&mut run), stroke));
        } else {
            run.clear();
        }
    };
    for row in 0..mesh.height {
        line(&mut (row * mesh.width..(row + 1) * mesh.width));
    }
    for column in 0..mesh.width {
        line(&mut (column..mesh.nodes.len()).step_by(mesh.width));
    }
}
