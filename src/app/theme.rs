//! Console look: one palette, one egui style, and the few shared widgets that
//! give the operator UI its hierarchy. Tuned for a dark room: low-luminance
//! surfaces, a single warm accent, and colour reserved for live state.
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Margin, Response, RichText, Sense, Stroke, Vec2,
};

pub const ACCENT: Color32 = Color32::from_rgb(240, 169, 75);
/// Text and icons drawn on top of an accent fill.
pub const ACCENT_INK: Color32 = Color32::from_rgb(26, 18, 6);
pub const BG_DEEP: Color32 = Color32::from_rgb(9, 11, 14);
pub const BG_PANEL: Color32 = Color32::from_rgb(16, 19, 24);
pub const BG_CARD: Color32 = Color32::from_rgb(22, 26, 33);
pub const BG_WIDGET: Color32 = Color32::from_rgb(32, 38, 47);
pub const BG_HOVER: Color32 = Color32::from_rgb(44, 52, 64);
pub const BG_ACTIVE: Color32 = Color32::from_rgb(56, 66, 81);
pub const BORDER: Color32 = Color32::from_rgb(38, 45, 56);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(60, 70, 86);
pub const TEXT: Color32 = Color32::from_rgb(230, 234, 240);
pub const TEXT_DIM: Color32 = Color32::from_rgb(162, 172, 186);
pub const TEXT_MUTE: Color32 = Color32::from_rgb(125, 136, 152);
pub const OK: Color32 = Color32::from_rgb(86, 211, 140);
pub const DANGER: Color32 = Color32::from_rgb(240, 98, 98);
pub const DANGER_FILL: Color32 = Color32::from_rgb(168, 38, 44);
pub const INFO: Color32 = Color32::from_rgb(104, 174, 246);

const RADIUS: u8 = 6;
const LABEL_WIDTH: f32 = 96.;

pub fn apply(ctx: &egui::Context) {
    ctx.add_font(egui::epaint::text::FontInsert::new(
        "atkinson-hyperlegible",
        egui::FontData::from_static(include_bytes!(
            "../../assets/AtkinsonHyperlegible-Regular.ttf"
        )),
        vec![egui::epaint::text::InsertFontFamily {
            family: egui::FontFamily::Proportional,
            priority: egui::epaint::text::FontPriority::Highest,
        }],
    ));
    ctx.set_theme(egui::Theme::Dark);
    let mut visuals = egui::Visuals::dark();
    let radius = CornerRadius::same(RADIUS);
    visuals.panel_fill = BG_PANEL;
    visuals.window_fill = BG_CARD;
    visuals.window_stroke = Stroke::new(1_f32, BORDER_STRONG);
    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.menu_corner_radius = CornerRadius::same(8);
    visuals.extreme_bg_color = BG_DEEP;
    visuals.faint_bg_color = BG_CARD;
    visuals.code_bg_color = BG_WIDGET;
    visuals.hyperlink_color = INFO;
    visuals.warn_fg_color = ACCENT;
    visuals.error_fg_color = DANGER;
    visuals.selection.bg_fill = ACCENT.gamma_multiply(0.28);
    visuals.selection.stroke = Stroke::new(1_f32, ACCENT);
    visuals.slider_trailing_fill = true;
    visuals.indent_has_left_vline = false;
    visuals.window_shadow = egui::Shadow {
        offset: [0, 8],
        blur: 28,
        spread: 0,
        color: Color32::from_black_alpha(140),
    };
    visuals.popup_shadow = egui::Shadow {
        offset: [0, 4],
        blur: 16,
        spread: 0,
        color: Color32::from_black_alpha(120),
    };
    let widgets = &mut visuals.widgets;
    widgets.noninteractive.bg_fill = BG_PANEL;
    widgets.noninteractive.weak_bg_fill = BG_PANEL;
    widgets.noninteractive.bg_stroke = Stroke::new(1_f32, BORDER);
    widgets.noninteractive.fg_stroke = Stroke::new(1_f32, TEXT);
    widgets.noninteractive.corner_radius = radius;
    widgets.inactive.bg_fill = BG_WIDGET;
    widgets.inactive.weak_bg_fill = BG_WIDGET;
    widgets.inactive.bg_stroke = Stroke::new(1_f32, BORDER);
    widgets.inactive.fg_stroke = Stroke::new(1_f32, TEXT);
    widgets.inactive.corner_radius = radius;
    widgets.hovered.bg_fill = BG_HOVER;
    widgets.hovered.weak_bg_fill = BG_HOVER;
    widgets.hovered.bg_stroke = Stroke::new(1_f32, BORDER_STRONG);
    widgets.hovered.fg_stroke = Stroke::new(1.5_f32, Color32::WHITE);
    widgets.hovered.corner_radius = radius;
    widgets.hovered.expansion = 0.;
    widgets.active.bg_fill = BG_ACTIVE;
    widgets.active.weak_bg_fill = BG_ACTIVE;
    widgets.active.bg_stroke = Stroke::new(1_f32, ACCENT);
    widgets.active.fg_stroke = Stroke::new(1.5_f32, Color32::WHITE);
    widgets.active.corner_radius = radius;
    widgets.active.expansion = 0.;
    widgets.open.bg_fill = BG_HOVER;
    widgets.open.weak_bg_fill = BG_HOVER;
    widgets.open.bg_stroke = Stroke::new(1_f32, BORDER_STRONG);
    widgets.open.fg_stroke = Stroke::new(1_f32, TEXT);
    widgets.open.corner_radius = radius;
    ctx.set_visuals(visuals);
    ctx.style_mut(|style| {
        style.spacing.item_spacing = Vec2::new(8., 7.);
        style.spacing.button_padding = Vec2::new(11., 5.);
        style.spacing.interact_size = Vec2::new(44., 26.);
        style.spacing.slider_width = 150.;
        style.spacing.slider_rail_height = 5.;
        style.spacing.combo_width = 120.;
        style.spacing.icon_width = 16.;
        style.spacing.indent = 14.;
        style.spacing.menu_margin = Margin::same(6);
        style.spacing.window_margin = Margin::same(14);
        style.spacing.scroll = egui::style::ScrollStyle::thin();
        for (text_style, size) in [
            (egui::TextStyle::Heading, 17.),
            (egui::TextStyle::Body, 13.5),
            (egui::TextStyle::Button, 13.5),
            (egui::TextStyle::Monospace, 12.5),
            (egui::TextStyle::Small, 11.5),
        ] {
            let family = if text_style == egui::TextStyle::Monospace {
                egui::FontFamily::Monospace
            } else {
                egui::FontFamily::Proportional
            };
            style
                .text_styles
                .insert(text_style, FontId::new(size, family));
        }
    });
}

/// Panel frames share the palette but differ in elevation.
pub fn panel_frame(fill: Color32, margin: Margin) -> egui::Frame {
    egui::Frame::new().fill(fill).inner_margin(margin)
}

/// Small upper-case label that names a group without competing with its content.
pub fn caption(text: &str) -> RichText {
    RichText::new(text.to_uppercase())
        .size(10.5)
        .color(TEXT_MUTE)
        .extra_letter_spacing(0.9)
}

/// Secondary explanatory text.
pub fn hint(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(11.5).color(TEXT_MUTE));
}

/// A titled card: the main grouping device in the inspector.
pub fn section<R>(
    ui: &mut egui::Ui,
    title: &str,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let result = egui::Frame::new()
        .fill(BG_CARD)
        .stroke(Stroke::new(1_f32, BORDER))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(caption(title));
            ui.add_space(2.);
            add_contents(ui)
        })
        .inner;
    ui.add_space(4.);
    result
}

/// The one filled, accent-coloured action in an area.
pub fn primary(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).color(ACCENT_INK).strong())
        .fill(ACCENT)
        .stroke(Stroke::NONE)
}

/// Low-emphasis action: no fill until hovered.
pub fn ghost(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).color(TEXT_DIM))
        .fill(Color32::TRANSPARENT)
        .stroke(Stroke::new(1_f32, BORDER))
}

/// Destructive or live-critical action. Filled only while its state is active.
pub fn danger(text: &str, active: bool) -> egui::Button<'_> {
    if active {
        egui::Button::new(RichText::new(text).color(Color32::WHITE).strong())
            .fill(DANGER_FILL)
            .stroke(Stroke::new(1_f32, DANGER))
    } else {
        egui::Button::new(RichText::new(text).color(DANGER))
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::new(1_f32, DANGER.gamma_multiply(0.55)))
    }
}

/// State badge with a leading dot. `solid` is for states that must not be missed.
pub fn pill(ui: &mut egui::Ui, text: &str, color: Color32, solid: bool) -> Response {
    let font = FontId::proportional(11.);
    let ink = if solid { Color32::WHITE } else { color };
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, ink);
    let size = Vec2::new(galley.size().x + 28., 22.);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(11),
        if solid {
            color.gamma_multiply(0.75)
        } else {
            color.gamma_multiply(0.12)
        },
        Stroke::new(1_f32, color.gamma_multiply(if solid { 1. } else { 0.5 })),
        egui::StrokeKind::Inside,
    );
    painter.circle_filled(rect.left_center() + Vec2::new(10., 0.), 3., ink);
    painter.galley(
        egui::pos2(rect.left() + 18., rect.center().y - galley.size().y * 0.5),
        galley,
        ink,
    );
    response
}

/// Equal-width tab strip with an accent underline on the current tab.
pub fn tab_bar<T: PartialEq + Copy>(ui: &mut egui::Ui, current: &mut T, tabs: &[(T, &str)]) {
    let spacing = 2.;
    let width =
        ((ui.available_width() - spacing * (tabs.len() as f32 - 1.)) / tabs.len() as f32).max(40.);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = spacing;
        for (tab, label) in tabs {
            let selected = *current == *tab;
            let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 32.), Sense::click());
            let hovered = response.hovered();
            let painter = ui.painter();
            if selected || hovered {
                painter.rect_filled(
                    rect,
                    CornerRadius::same(RADIUS),
                    if selected { BG_CARD } else { BG_WIDGET },
                );
            }
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                *label,
                FontId::proportional(13.),
                if selected {
                    TEXT
                } else if hovered {
                    TEXT_DIM
                } else {
                    TEXT_MUTE
                },
            );
            if selected {
                painter.hline(
                    rect.left() + 10. ..=rect.right() - 10.,
                    rect.bottom() - 1.,
                    Stroke::new(2_f32, ACCENT),
                );
            }
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, selected, *label)
            });
            if response.clicked() {
                *current = *tab;
            }
        }
    });
}

/// Left-aligned label column followed by a control, so rows line up down a card.
pub fn row<R>(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.horizontal(|ui| {
        let height = ui.spacing().interact_size.y;
        let (rect, _) = ui.allocate_exact_size(Vec2::new(LABEL_WIDTH, height), Sense::hover());
        ui.painter().text(
            rect.left_center(),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(13.),
            TEXT_DIM,
        );
        add(ui)
    })
    .inner
}

/// Labelled slider that fills the row: label, rail, then the editable value.
pub fn slider<N: egui::emath::Numeric>(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut N,
    range: std::ops::RangeInclusive<N>,
    suffix: &str,
    decimals: usize,
) -> Response {
    row(ui, label, |ui| {
        ui.spacing_mut().slider_width = (ui.available_width() - 70.).max(50.);
        // Clamp only what the operator edits: a loaded value outside the slider's range
        // (but valid for the session) must not be rewritten just by opening the panel.
        ui.add(
            egui::Slider::new(value, range)
                .suffix(suffix)
                .max_decimals(decimals)
                .clamping(egui::SliderClamping::Edits),
        )
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Play,
    Pause,
    Stop,
    Previous,
    Next,
    StepBack,
    StepForward,
    Volume,
    Muted,
    Close,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// Accent-filled: the dominant control of its group.
    Primary,
    /// Neutral fill that brightens on hover.
    Subtle,
    /// Borderless: for dense rows.
    Bare,
}

/// Painted icon button. Shapes rather than glyphs, so they stay crisp at any DPI.
pub fn icon_button(
    ui: &mut egui::Ui,
    icon: Icon,
    size: f32,
    tone: Tone,
    tooltip: &str,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let enabled = ui.is_enabled();
    let (hovered, down) = (
        response.hovered(),
        response.is_pointer_button_down_on() && enabled,
    );
    let (fill, ink) = match tone {
        Tone::Primary => (
            if down {
                ACCENT.gamma_multiply(0.8)
            } else if hovered {
                Color32::from_rgb(250, 190, 105)
            } else {
                ACCENT
            },
            ACCENT_INK,
        ),
        Tone::Subtle => (
            if down {
                BG_ACTIVE
            } else if hovered {
                BG_HOVER
            } else {
                BG_WIDGET
            },
            TEXT,
        ),
        Tone::Bare => (
            if down {
                BG_ACTIVE
            } else if hovered {
                BG_HOVER
            } else {
                Color32::TRANSPARENT
            },
            if hovered { TEXT } else { TEXT_DIM },
        ),
    };
    let painter = ui.painter();
    painter.circle_filled(rect.center(), size * 0.5, fill);
    if response.has_focus() {
        painter.circle_stroke(rect.center(), size * 0.5 - 1., Stroke::new(1.5_f32, INFO));
    }
    paint_icon(painter, icon, rect.center(), size * 0.2, ink);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, tooltip));
    response.on_hover_text(tooltip)
}

/// `unit` is the icon's half-extent in points.
fn paint_icon(painter: &egui::Painter, icon: Icon, c: egui::Pos2, unit: f32, ink: Color32) {
    let u = unit;
    let triangle = |tip_x: f32, base_x: f32, half: f32| {
        egui::Shape::convex_polygon(
            vec![
                egui::pos2(c.x + base_x, c.y - half),
                egui::pos2(c.x + tip_x, c.y),
                egui::pos2(c.x + base_x, c.y + half),
            ],
            ink,
            Stroke::NONE,
        )
    };
    let bar = |x0: f32, x1: f32, half: f32| {
        egui::Shape::rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(c.x + x0, c.y - half),
                egui::pos2(c.x + x1, c.y + half),
            ),
            CornerRadius::same(1),
            ink,
        )
    };
    match icon {
        Icon::Play => {
            painter.add(triangle(u * 1.15, -u * 0.75, u * 1.1));
        }
        Icon::Pause => {
            painter.add(bar(-u * 0.9, -u * 0.25, u));
            painter.add(bar(u * 0.25, u * 0.9, u));
        }
        Icon::Stop => {
            painter.add(bar(-u * 0.85, u * 0.85, u * 0.85));
        }
        Icon::Previous => {
            painter.add(bar(-u, -u * 0.6, u * 0.9));
            painter.add(triangle(-u * 0.5, u, u * 0.9));
        }
        Icon::Next => {
            painter.add(bar(u * 0.6, u, u * 0.9));
            painter.add(triangle(u * 0.5, -u, u * 0.9));
        }
        Icon::StepBack => {
            painter.add(bar(u * 0.55, u * 0.95, u * 0.9));
            painter.add(triangle(-u, u * 0.35, u * 0.9));
        }
        Icon::StepForward => {
            painter.add(bar(-u * 0.95, -u * 0.55, u * 0.9));
            painter.add(triangle(u, -u * 0.35, u * 0.9));
        }
        Icon::Volume | Icon::Muted => {
            painter.add(bar(-u * 1.1, -u * 0.5, u * 0.45));
            painter.add(triangle(-u * 1.0, u * 0.1, u));
            if icon == Icon::Volume {
                for (reach, alpha) in [(0.55, 1.), (1.05, 0.7)] {
                    painter.line_segment(
                        [
                            egui::pos2(c.x + u * reach, c.y - u * reach * 0.8),
                            egui::pos2(c.x + u * reach, c.y + u * reach * 0.8),
                        ],
                        Stroke::new(1.5_f32, ink.gamma_multiply(alpha)),
                    );
                }
            } else {
                for (a, b) in [((0.4, -0.5), (1.3, 0.5)), ((0.4, 0.5), (1.3, -0.5))] {
                    painter.line_segment(
                        [
                            egui::pos2(c.x + u * a.0, c.y + u * a.1),
                            egui::pos2(c.x + u * b.0, c.y + u * b.1),
                        ],
                        Stroke::new(1.5_f32, ink),
                    );
                }
            }
        }
        Icon::Close => {
            for (a, b) in [((-0.7, -0.7), (0.7, 0.7)), ((-0.7, 0.7), (0.7, -0.7))] {
                painter.line_segment(
                    [
                        egui::pos2(c.x + u * a.0, c.y + u * a.1),
                        egui::pos2(c.x + u * b.0, c.y + u * b.1),
                    ],
                    Stroke::new(1.5_f32, ink),
                );
            }
        }
    }
}

/// Message strip of a fixed width. Opaque, because it is drawn over the preview.
/// Returns true when the operator dismisses it.
pub fn banner(ui: &mut egui::Ui, color: Color32, title: &str, message: &str, width: f32) -> bool {
    let mut dismissed = false;
    egui::Frame::new()
        .fill(mix(BG_CARD, color, 0.16))
        .stroke(Stroke::new(1_f32, mix(BG_CARD, color, 0.7)))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(12, 8))
        .shadow(egui::Shadow {
            offset: [0, 4],
            blur: 16,
            spread: 0,
            color: Color32::from_black_alpha(140),
        })
        .show(ui, |ui| {
            ui.set_width(width);
            ui.horizontal_top(|ui| {
                ui.label(RichText::new(title).color(color).strong());
                // The message wraps in its own column, leaving room for the close button.
                let text_width = (ui.available_width() - 30.).max(40.);
                ui.vertical(|ui| {
                    ui.set_width(text_width);
                    ui.add(egui::Label::new(RichText::new(message).color(TEXT)).wrap());
                });
                dismissed = icon_button(ui, Icon::Close, 20., Tone::Bare, "Dismiss").clicked();
            });
        });
    dismissed
}

/// Linear blend of two opaque colours.
pub fn mix(from: Color32, to: Color32, amount: f32) -> Color32 {
    let t = amount.clamp(0., 1.);
    let channel = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
    Color32::from_rgb(
        channel(from.r(), to.r()),
        channel(from.g(), to.g()),
        channel(from.b(), to.b()),
    )
}

/// One line of text, cut with an ellipsis when it does not fit `width`.
pub fn truncated(
    ui: &egui::Ui,
    text: &str,
    font: FontId,
    color: Color32,
    width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap.max_width = width;
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    ui.fonts(|fonts| fonts.layout_job(job))
}

/// Label painted straight onto the preview: output state that must be seen in context.
pub fn badge(
    painter: &egui::Painter,
    anchor: egui::Pos2,
    align: Align2,
    text: &str,
    color: Color32,
) {
    let galley =
        painter.layout_no_wrap(text.to_owned(), FontId::proportional(11.5), Color32::WHITE);
    let rect = align.anchor_size(anchor, galley.size() + Vec2::new(18., 10.));
    painter.rect(
        rect,
        CornerRadius::same(5),
        mix(BG_DEEP, color, 0.55),
        Stroke::new(1_f32, color),
        egui::StrokeKind::Inside,
    );
    painter.galley(rect.min + Vec2::new(9., 5.), galley, Color32::WHITE);
}

/// Compact two-or-more-way switch. Painted left to right whatever the surrounding layout.
pub fn chips<T: PartialEq + Copy>(ui: &mut egui::Ui, current: &mut T, options: &[(T, &str)]) {
    let font = FontId::proportional(12.5);
    let galleys: Vec<_> = options
        .iter()
        .map(|(_, label)| {
            ui.painter()
                .layout_no_wrap((*label).to_owned(), font.clone(), TEXT)
        })
        .collect();
    let widths: Vec<f32> = galleys.iter().map(|galley| galley.size().x + 22.).collect();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(widths.iter().sum(), 26.), Sense::hover());
    ui.painter().rect(
        rect,
        CornerRadius::same(13),
        BG_WIDGET,
        Stroke::new(1_f32, BORDER),
        egui::StrokeKind::Inside,
    );
    let mut left = rect.left();
    for (index, ((value, label), galley)) in options.iter().zip(galleys).enumerate() {
        let segment = egui::Rect::from_min_size(
            egui::pos2(left, rect.top()),
            Vec2::new(widths[index], rect.height()),
        );
        left += widths[index];
        let response = ui.interact(segment, ui.id().with(("chip", *label)), Sense::click());
        let selected = *current == *value;
        if selected {
            ui.painter()
                .rect_filled(segment.shrink(2.), CornerRadius::same(11), BG_ACTIVE);
        }
        ui.painter().galley_with_override_text_color(
            segment.center() - galley.size() * 0.5,
            galley,
            if selected {
                TEXT
            } else if response.hovered() {
                TEXT_DIM
            } else {
                TEXT_MUTE
            },
        );
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, selected, *label)
        });
        if response.clicked() {
            *current = *value;
        }
    }
}

/// The brand mark: a dome over its springline.
pub fn logo(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(26., 22.), Sense::hover());
    let centre = egui::pos2(rect.center().x, rect.bottom() - 5.);
    let radius = 10.;
    let arc: Vec<_> = (0..=24)
        .map(|step| {
            let angle = std::f32::consts::PI * step as f32 / 24.;
            centre + Vec2::new(-angle.cos(), -angle.sin()) * radius
        })
        .collect();
    let painter = ui.painter();
    painter.add(egui::Shape::line(arc, Stroke::new(2_f32, ACCENT)));
    painter.hline(
        centre.x - radius - 2. ..=centre.x + radius + 2.,
        centre.y + 1.,
        Stroke::new(2_f32, ACCENT.gamma_multiply(0.55)),
    );
    painter.circle_filled(centre - Vec2::new(0., 3.5), 1.6, ACCENT);
}

/// Thin progress rail (0–1) used for cue countdowns.
pub fn progress(ui: &mut egui::Ui, width: f32, fraction: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 6.), Sense::hover());
    let rect = rect.shrink2(Vec2::new(0., 1.));
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(2), BG_WIDGET);
    let mut filled = rect;
    filled.set_width(rect.width() * fraction.clamp(0., 1.));
    painter.rect_filled(filled, CornerRadius::same(2), color);
}
