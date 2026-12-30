//! Palette, type and drawing helpers shared by the widget.
//!
//! The chrome is neutral, so that colour always means something: how hot a part
//! is, or which line on the graph belongs to it.

use std::sync::Arc;

use eframe::egui::epaint::RectShape;
use eframe::egui::style::ScrollStyle;
use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{
    Align, Align2, Color32, ColorImage, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Painter, Pos2,
    Rect, Stroke, TextureHandle, TextureOptions, Theme, Visuals, pos2, vec2,
};

use crate::model::{Closest, Kind, Limit};

// Surfaces, darkest first.
/// Sunken areas: opened rows and the graph.
pub const WELL: Color32 = Color32::from_rgb(0x0f, 0x0f, 0x15);
pub const SURFACE: Color32 = Color32::from_rgb(0x16, 0x16, 0x1d);
pub const HOVER: Color32 = Color32::from_rgb(0x1e, 0x1e, 0x27);
/// Buttons, and whatever is selected.
pub const RAISED: Color32 = Color32::from_rgb(0x2b, 0x2b, 0x36);
pub const RAISED_HOVER: Color32 = Color32::from_rgb(0x38, 0x38, 0x45);
/// The unfilled part of a bar.
pub const TRACK: Color32 = Color32::from_rgb(0x2b, 0x2b, 0x36);
/// Rules and grid lines, which only need to be there when looked for.
pub const RULE: Color32 = Color32::from_rgb(0x26, 0x26, 0x30);
/// Outlines that show a control's state, at 3:1 or better on every surface.
pub const EDGE: Color32 = Color32::from_rgb(0x7f, 0x7f, 0x8d);

// Text, all at 4.5:1 or better on every surface.
pub const TEXT: Color32 = Color32::from_rgb(0xf3, 0xf3, 0xf6);
pub const SOFT: Color32 = Color32::from_rgb(0xc6, 0xc6, 0xd0);
pub const MUTED: Color32 = Color32::from_rgb(0xa5, 0xa5, 0xb1);

pub const AMBER: Color32 = Color32::from_rgb(0xf9, 0xad, 0x2f);
pub const RED: Color32 = Color32::from_rgb(0xff, 0x5f, 0x55);
/// The Windows close button, hovered.
pub const CLOSE_HOVER: Color32 = Color32::from_rgb(0xc4, 0x2b, 0x1c);

// The type scale.
pub const HERO: f32 = 20.0;
pub const LARGE: f32 = 15.0;
pub const MEDIUM: f32 = 13.0;
pub const SMALL: f32 = 11.5;

/// Colours for individually graphed sensors. Pale, so that they read as a second
/// family next to the component colours.
pub const SERIES: [Color32; 8] = [
    Color32::from_rgb(0xb6, 0xcd, 0x68),
    Color32::from_rgb(0x80, 0x8d, 0xcf),
    Color32::from_rgb(0xaa, 0xf0, 0xf4),
    Color32::from_rgb(0xc2, 0x90, 0xac),
    Color32::from_rgb(0x6f, 0xc5, 0xa1),
    Color32::from_rgb(0x94, 0x96, 0x64),
    Color32::from_rgb(0x4e, 0xb0, 0xcd),
    Color32::from_rgb(0xbc, 0xf5, 0x9c),
];

/// The line for what all parts draw together, which belongs to none of them.
pub const POWER_COLOR: Color32 = TEXT;

/// Graph colours, picked so that any two stay apart with every kind of colour
/// vision, which takes different lightness as well as hue. None is near amber or
/// red, which are kept for warnings.
pub fn component_color(kind: Kind) -> Color32 {
    match kind {
        Kind::Cpu => Color32::from_rgb(0xa9, 0x8c, 0xf4),
        Kind::Gpu => Color32::from_rgb(0x5b, 0xdc, 0xee),
        Kind::Memory => Color32::from_rgb(0x57, 0xbb, 0x5e),
        Kind::Storage => Color32::from_rgb(0xd8, 0x44, 0x97),
        Kind::System => Color32::from_rgb(0x2d, 0x72, 0xd3),
    }
}

/// How a temperature sits against its sensor's limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Heat {
    Normal,
    Warm,
    Critical,
}

impl Heat {
    pub fn of(closeness: f32) -> Self {
        match closeness {
            1.0.. => Self::Critical,
            Limit::WARNING.. => Self::Warm,
            _ => Self::Normal,
        }
    }

    /// Rounded like the number it colours, so that 84.6° is as amber as the 85° it shows as.
    pub fn at(limit: Limit, celsius: f32) -> Self {
        Self::of(limit.closeness(celsius.round()))
    }

    /// A sensor that is warned about may dip under its warning for a moment.
    pub fn of_trouble(sensor: &Closest) -> Self {
        Self::at(sensor.limit, sensor.celsius).max(Self::Warm)
    }

    /// Normal readings stay quiet, so amber and red always mean something needs attention.
    pub fn color(self) -> Color32 {
        match self {
            Self::Normal => TEXT,
            Self::Warm => AMBER,
            Self::Critical => RED,
        }
    }
}

/// Segoe Fluent Icons code points.
pub mod icon {
    pub const PIN: char = '\u{E718}';
    pub const PINNED: char = '\u{E840}';
    pub const SETTINGS: char = '\u{E713}';
    pub const CLEAR: char = '\u{E74D}';
    pub const GRAPH: char = '\u{E9D2}';
    pub const MINIMIZE: char = '\u{E921}';
    pub const CLOSE: char = '\u{E8BB}';
    pub const COMPACT: char = '\u{E73F}';
    pub const FULL: char = '\u{E740}';
    pub const CHEVRON_RIGHT: char = '\u{E76C}';
    pub const CHEVRON_DOWN: char = '\u{E70D}';
    pub const WARNING: char = '\u{E7BA}';
    pub const INFO: char = '\u{E946}';
    pub const CHECK: char = '\u{E73E}';
}

pub fn body(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn strong(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("strong".into()))
}

pub fn icons(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

/// The chrome is dark whatever the Windows theme, so tooltips and scrollbars must be too.
pub fn install_style(ctx: &Context) {
    ctx.set_theme(Theme::Dark);
    let mut visuals = Visuals::dark();
    visuals.window_fill = RAISED;
    visuals.window_stroke = Stroke::new(1.0, Color32::from_rgb(0x44, 0x44, 0x52));
    visuals.panel_fill = SURFACE;
    visuals.override_text_color = Some(TEXT);
    ctx.set_visuals_of(Theme::Dark, visuals);
    // Thin enough to pass beside the circles that put rows on the graph.
    let scroll = ScrollStyle {
        bar_width: 5.0,
        floating_width: 3.0,
        bar_outer_margin: 1.0,
        active_background_opacity: 0.0,
        interact_background_opacity: 0.0,
        active_handle_opacity: 0.35,
        interact_handle_opacity: 0.6,
        ..ScrollStyle::floating()
    };
    ctx.style_mut_of(Theme::Dark, |style| style.spacing.scroll = scroll);
}

/// Uses the fonts Windows ships rather than bundling any. A missing font only
/// costs that family's look: it falls back to egui's built-in face.
pub fn install_fonts(ctx: &Context) {
    const FONTS: &str = r"C:\Windows\Fonts\";
    let mut fonts = FontDefinitions::default();
    let fallback = fonts.families[&FontFamily::Proportional].clone();

    let mut add = |name: &str, files: &[&str]| {
        files.iter().find_map(|file| std::fs::read(format!("{FONTS}{file}")).ok()).map(|bytes| {
            fonts.font_data.insert(name.to_owned(), Arc::new(FontData::from_owned(bytes)));
            name.to_owned()
        })
    };
    let segoe = add("segoe", &["segoeui.ttf"]);
    let semibold = add("semibold", &["seguisb.ttf", "segoeui.ttf"]);
    let symbols = add("symbols", &["SegoeIcons.ttf", "segmdl2.ttf"]);

    let chain = |first: Option<String>| first.into_iter().chain(fallback.iter().cloned()).collect::<Vec<_>>();
    fonts.families.insert(FontFamily::Proportional, chain(segoe));
    fonts.families.insert(FontFamily::Name("strong".into()), chain(semibold));
    fonts.families.insert(FontFamily::Name("icons".into()), chain(symbols));
    ctx.set_fonts(fonts);
}

pub fn glyph(painter: &Painter, center: Pos2, icon: char, size: f32, color: Color32) {
    painter.text(center, Align2::CENTER_CENTER, icon.to_string(), icons(size), color);
}

/// Draws text standing on a baseline, so that sizes can share a line.
pub fn write(painter: &Painter, pos: Pos2, align: Align, text: &str, font: FontId, color: Color32) -> Rect {
    place(painter, pos, align, LayoutJob::simple_singleline(text.to_owned(), font, color))
}

/// A number that ends at `pos`, with its unit in a quieter tone so that the digits stand out.
pub fn figure(painter: &Painter, pos: Pos2, text: &str, font: FontId, color: Color32) -> Rect {
    let (number, unit) = text.split_at(text.rfind(|c: char| c.is_ascii_digit()).map_or(0, |last| last + 1));
    let mut job = LayoutJob::default();
    job.append(number, 0.0, TextFormat::simple(font.clone(), color));
    job.append(unit, 0.0, TextFormat::simple(font, if color == TEXT { MUTED } else { color }));
    place(painter, pos, Align::Max, job)
}

fn place(painter: &Painter, pos: Pos2, align: Align, job: LayoutJob) -> Rect {
    let galley = painter.layout_job(job);
    let ascent = galley.rows.first().and_then(|row| row.glyphs.first()).map_or(0.0, |glyph| glyph.pos.y);
    let corner = pos2(pos.x - galley.size().x * align.to_factor(), pos.y - ascent);
    let rect = Rect::from_min_size(corner, galley.size());
    painter.galley(corner, galley, TEXT);
    rect
}

/// The baseline that puts capitals and digits of this size in the middle of `y`.
pub fn baseline(y: f32, size: f32) -> f32 {
    y + size * 0.35
}

/// The colours of a thermal camera, from cool to nearly too warm, as a texture for
/// the temperature strips.
pub fn heat_ramp(ctx: &Context) -> TextureHandle {
    const STOPS: [(f32, Color32); 4] = [
        (0.0, Color32::from_rgb(0x75, 0x72, 0xf0)),
        (0.45, Color32::from_rgb(0x9f, 0x60, 0xea)),
        (0.8, Color32::from_rgb(0xdc, 0x56, 0xa4)),
        (1.0, Color32::from_rgb(0xf8, 0x8d, 0x66)),
    ];
    const STEPS: usize = 256;
    let pixels = (0..STEPS)
        .map(|step| {
            let at = step as f32 / (STEPS - 1) as f32;
            let next = STOPS.iter().position(|(stop, _)| at <= *stop).unwrap_or(STOPS.len() - 1).max(1);
            let ((from, cool), (to, warm)) = (STOPS[next - 1], STOPS[next]);
            cool.lerp_to_gamma(warm, (at - from) / (to - from))
        })
        .collect();
    ctx.load_texture("heat", ColorImage::new([STEPS, 1], pixels), TextureOptions::LINEAR)
}

/// How close a component comes to its limit, like a thermometer on its side. A gap
/// marks the warning, the strip ends at the limit, and a tick holds the peak.
pub fn strip(painter: &Painter, rect: Rect, ramp: &TextureHandle, closeness: Option<f32>, peak: Option<f32>) {
    let x = |closeness: f32| rect.left() + rect.width() * closeness.clamp(0.0, 1.0);
    let round = (rect.height() / 2.0).ceil() as u8;
    let (left, right) = (
        CornerRadius { nw: round, sw: round, ..Default::default() },
        CornerRadius { ne: round, se: round, ..Default::default() },
    );
    let warning = x(Limit::WARNING);
    let (safe, danger) = (rect.with_max_x(warning - 1.0), rect.with_min_x(warning + 1.0));
    painter.rect_filled(safe, left, TRACK);
    painter.rect_filled(danger, right, TRACK);

    let Some(closeness) = closeness else { return };
    let end = x(closeness).max(rect.left() + rect.height());
    match Heat::of(closeness) {
        Heat::Normal => {
            // The colours run from the cold end to the warning.
            let fill = safe.with_max_x(end.min(safe.right()));
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(fill.width() / safe.width(), 1.0));
            painter.add(
                RectShape::filled(fill, CornerRadius::from(rect.height() / 2.0), Color32::WHITE).with_texture(ramp.id(), uv),
            );
        }
        heat => {
            painter.rect_filled(safe, left, heat.color());
            painter.rect_filled(
                danger.with_max_x(end.max(danger.left() + 1.0)),
                if end < rect.right() { CornerRadius::ZERO } else { right },
                heat.color(),
            );
        }
    }
    // Clear of the end of the strip, or it would look like part of it.
    if let Some(peak) = peak.filter(|&peak| x(peak) > end + 1.0) {
        let tick = Rect::from_center_size(pos2(x(peak).min(rect.right() - 1.0), rect.center().y), vec2(2.0, rect.height() + 5.0));
        painter.rect_filled(tick, 1.0, Heat::of(peak).color());
    }
}

/// How busy something is. Neutral, because being busy is not a problem.
pub fn meter(painter: &Painter, rect: Rect, percent: f32) {
    let round = rect.height() / 2.0;
    painter.rect_filled(rect, round, TRACK);
    if percent > 0.0 {
        let width = (rect.width() * (percent / 100.0).min(1.0)).max(rect.height());
        painter.rect_filled(Rect::from_min_size(rect.min, vec2(width, rect.height())), round, SOFT);
    }
}
