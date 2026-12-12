//! Modern dark rally-motorsport design tokens, embedded Archivo & Azeret Mono fonts,
//! vector icons, and reusable styled widgets for RSM Stage Manager.

use egui::{
    Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Painter,
    Pos2, Rect, RichText, Stroke, StrokeKind, Ui, Vec2, Visuals,
};

// Modern dark motorsport / rally-studio palette
pub const BG_BASE: Color32 = Color32::from_rgb(0x14, 0x17, 0x1d);
pub const BG_TOPBAR: Color32 = Color32::from_rgb(0x0e, 0x11, 0x16);
pub const BG_STRIP: Color32 = Color32::from_rgb(0x11, 0x15, 0x1c);
pub const BG_SIDEBAR: Color32 = Color32::from_rgb(0x10, 0x13, 0x19);
pub const SURFACE_CARD: Color32 = Color32::from_rgb(0x1c, 0x21, 0x2b);
pub const SURFACE_INSET: Color32 = Color32::from_rgb(0x16, 0x1a, 0x23);
pub const SURFACE_ELEVATED: Color32 = Color32::from_rgb(0x22, 0x28, 0x34);

pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(0x2b, 0x32, 0x40);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(0x3c, 0x46, 0x59);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(0xec, 0xef, 0xf4);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(0xb4, 0xbd, 0xcb);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(0x7d, 0x87, 0x99);

// Warm rally-gold primary accent
pub const GOLD: Color32 = Color32::from_rgb(0xe5, 0xa9, 0x3c);
pub const GOLD_DARK: Color32 = Color32::from_rgb(0x12, 0x14, 0x18);
pub const GOLD_SUBTLE_BG: Color32 = Color32::from_rgb(0x28, 0x22, 0x16);
pub const GOLD_BORDER: Color32 = Color32::from_rgb(0x6e, 0x52, 0x1f);

// Surface pill tokens (GRAVEL amber, TARMAC steel-blue, SNOW ice-blue)
pub const GRAVEL_BG: Color32 = Color32::from_rgb(0x2e, 0x23, 0x14);
pub const GRAVEL_FG: Color32 = Color32::from_rgb(0xf2, 0xb4, 0x4d);
pub const GRAVEL_BORDER: Color32 = Color32::from_rgb(0x6e, 0x4f, 0x1e);

pub const TARMAC_BG: Color32 = Color32::from_rgb(0x17, 0x25, 0x38);
pub const TARMAC_FG: Color32 = Color32::from_rgb(0x7a, 0xb8, 0xf5);
pub const TARMAC_BORDER: Color32 = Color32::from_rgb(0x2d, 0x4d, 0x73);

pub const SNOW_BG: Color32 = Color32::from_rgb(0x16, 0x2c, 0x34);
pub const SNOW_FG: Color32 = Color32::from_rgb(0x8e, 0xe3, 0xf5);
pub const SNOW_BORDER: Color32 = Color32::from_rgb(0x2b, 0x5c, 0x6b);

// Semantic status surfaces
pub const AMBER_BG: Color32 = Color32::from_rgb(0x2b, 0x22, 0x14);
pub const AMBER_FG: Color32 = Color32::from_rgb(0xf4, 0xbe, 0x52);
pub const AMBER_BORDER: Color32 = Color32::from_rgb(0x70, 0x53, 0x1f);

pub const ALERT_BG: Color32 = Color32::from_rgb(0x2c, 0x17, 0x1b);
pub const ALERT_FG: Color32 = Color32::from_rgb(0xf2, 0x7d, 0x86);
pub const ALERT_BORDER: Color32 = Color32::from_rgb(0x6e, 0x2b, 0x34);

pub const INFO_BG: Color32 = Color32::from_rgb(0x14, 0x26, 0x2c);
pub const INFO_FG: Color32 = Color32::from_rgb(0x76, 0xd4, 0xd9);
pub const INFO_BORDER: Color32 = Color32::from_rgb(0x26, 0x54, 0x5c);

pub const OK_BG: Color32 = Color32::from_rgb(0x13, 0x2b, 0x20);
pub const OK_FG: Color32 = Color32::from_rgb(0x5a, 0xd8, 0x94);
pub const OK_BORDER: Color32 = Color32::from_rgb(0x28, 0x6b, 0x48);

pub const STATUS_OK: Color32 = Color32::from_rgb(0x56, 0xc2, 0x88);

// French tricolour hairline (subtle signature accent on top bar edge)
pub const FR_BLUE: Color32 = Color32::from_rgb(0x2a, 0x56, 0xb0);
pub const FR_WHITE: Color32 = Color32::from_rgb(0xf0, 0xf2, 0xf5);
pub const FR_RED: Color32 = Color32::from_rgb(0xd7, 0x26, 0x3d);

pub const PURE_WHITE: Color32 = Color32::from_rgb(0xff, 0xff, 0xff);

// Compile-time embedded static TTF fonts (zero runtime font fetches)
const ARCHIVO_REGULAR: &[u8] = include_bytes!("../../../assets/fonts/Archivo-Regular.ttf");
const ARCHIVO_EXTRABOLD: &[u8] = include_bytes!("../../../assets/fonts/Archivo-ExtraBold.ttf");
const ARCHIVO_BLACK: &[u8] = include_bytes!("../../../assets/fonts/Archivo-Black.ttf");
const AZERET_REGULAR: &[u8] = include_bytes!("../../../assets/fonts/AzeretMono-Regular.ttf");
const AZERET_BOLD: &[u8] = include_bytes!("../../../assets/fonts/AzeretMono-Bold.ttf");

pub const FAMILY_EXTRABOLD: &str = "archivo-extrabold";
pub const FAMILY_BLACK: &str = "archivo-black";
pub const FAMILY_MONO_BOLD: &str = "azeret-bold";

pub fn font_regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn font_extrabold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(FAMILY_EXTRABOLD.into()))
}

pub fn font_black(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(FAMILY_BLACK.into()))
}

pub fn font_mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

pub fn font_mono_bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(FAMILY_MONO_BOLD.into()))
}

pub fn install_fonts_and_style(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    fonts.font_data.insert(
        "archivo_regular".into(),
        FontData::from_static(ARCHIVO_REGULAR).into(),
    );
    fonts.font_data.insert(
        "archivo_extrabold".into(),
        FontData::from_static(ARCHIVO_EXTRABOLD).into(),
    );
    fonts.font_data.insert(
        "archivo_black".into(),
        FontData::from_static(ARCHIVO_BLACK).into(),
    );
    fonts.font_data.insert(
        "azeret_regular".into(),
        FontData::from_static(AZERET_REGULAR).into(),
    );
    fonts.font_data.insert(
        "azeret_bold".into(),
        FontData::from_static(AZERET_BOLD).into(),
    );

    fonts
        .families
        .insert(FontFamily::Proportional, vec!["archivo_regular".into()]);
    fonts
        .families
        .insert(FontFamily::Monospace, vec!["azeret_regular".into()]);
    fonts.families.insert(
        FontFamily::Name(FAMILY_EXTRABOLD.into()),
        vec!["archivo_extrabold".into(), "archivo_regular".into()],
    );
    fonts.families.insert(
        FontFamily::Name(FAMILY_BLACK.into()),
        vec!["archivo_black".into(), "archivo_extrabold".into()],
    );
    fonts.families.insert(
        FontFamily::Name(FAMILY_MONO_BOLD.into()),
        vec!["azeret_bold".into(), "azeret_regular".into()],
    );

    ctx.set_fonts(fonts);

    let mut visuals = Visuals::dark();
    visuals.panel_fill = BG_BASE;
    visuals.window_fill = SURFACE_CARD;
    visuals.extreme_bg_color = SURFACE_INSET;
    visuals.faint_bg_color = SURFACE_INSET;
    visuals.window_shadow = egui::Shadow::NONE;
    visuals.popup_shadow = egui::Shadow::NONE;
    visuals.window_corner_radius = CornerRadius::same(6);
    visuals.window_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
    visuals.selection.bg_fill = GOLD_SUBTLE_BG;
    visuals.selection.stroke = Stroke::new(1.0_f32, GOLD);
    visuals.override_text_color = Some(TEXT_SECONDARY);
    visuals.widgets.noninteractive.bg_fill = SURFACE_CARD;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(4);
    visuals.widgets.inactive.bg_fill = SURFACE_INSET;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(4);
    visuals.widgets.hovered.bg_fill = SURFACE_ELEVATED;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(4);
    visuals.widgets.active.bg_fill = SURFACE_ELEVATED;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, GOLD);
    visuals.widgets.active.corner_radius = CornerRadius::same(4);
    ctx.set_visuals(visuals);
    ctx.style_mut(|style| {
        let mut scroll = egui::style::ScrollStyle::solid();
        scroll.bar_width = 8.0;
        scroll.bar_inner_margin = 6.0;
        scroll.bar_outer_margin = 2.0;
        style.spacing.scroll = scroll;
    });
}

/// Draw the 3-band French tricolour hairline across `rect`.
pub fn draw_tricolour_bar(painter: &Painter, rect: Rect) {
    let third = rect.width() / 3.0;
    let r1 = Rect::from_min_max(rect.min, Pos2::new(rect.min.x + third, rect.max.y));
    let r2 = Rect::from_min_max(
        Pos2::new(rect.min.x + third, rect.min.y),
        Pos2::new(rect.min.x + 2.0 * third, rect.max.y),
    );
    let r3 = Rect::from_min_max(Pos2::new(rect.min.x + 2.0 * third, rect.min.y), rect.max);
    painter.rect_filled(r1, 0.0, FR_BLUE);
    painter.rect_filled(r2, 0.0, FR_WHITE);
    painter.rect_filled(r3, 0.0, FR_RED);
}

/// Draw the RSM Studio tulip road-book mark (start dot, bent route stroke, filled arrowhead).
#[allow(dead_code)]
pub fn draw_rsm_mark(painter: &Painter, rect: Rect, color: Color32, accent: Color32) {
    let w = rect.width();
    let h = rect.height();
    let p = |x: f32, y: f32| Pos2::new(rect.min.x + x * w, rect.min.y + y * h);

    painter.rect_stroke(rect, 3.0, Stroke::new(1.8_f32, color), StrokeKind::Inside);
    painter.circle_filled(p(0.5, 0.80), w * 0.10, accent);

    let stem = vec![p(0.5, 0.72), p(0.5, 0.44), p(0.72, 0.24)];
    painter.add(egui::Shape::line(stem, Stroke::new(2.2_f32, color)));

    let tip = p(0.80, 0.16);
    let left = p(0.60, 0.20);
    let right = p(0.76, 0.36);
    painter.add(egui::Shape::convex_polygon(
        vec![tip, left, right],
        accent,
        Stroke::NONE,
    ));
}

/// Draw a crisp checkmark tick.
pub fn draw_tick(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let s = size * 0.5;
    let pts = vec![
        Pos2::new(center.x - s * 0.85, center.y + s * 0.05),
        Pos2::new(center.x - s * 0.15, center.y + s * 0.70),
        Pos2::new(center.x + s * 0.90, center.y - s * 0.65),
    ];
    painter.add(egui::Shape::line(pts, Stroke::new(2.2_f32, color)));
}

/// Draw a drop-zone road arrow (start dot + vertical stem + downward chevron).
pub fn draw_drop_arrow(painter: &Painter, center: Pos2, size: f32, color: Color32, accent: Color32) {
    let half = size * 0.5;
    painter.circle_filled(Pos2::new(center.x, center.y - half * 0.75), 3.8, accent);
    painter.line_segment(
        [
            Pos2::new(center.x, center.y - half * 0.55),
            Pos2::new(center.x, center.y + half * 0.35),
        ],
        Stroke::new(2.2_f32, color),
    );
    let tip = Pos2::new(center.x, center.y + half * 0.75);
    let left = Pos2::new(center.x - half * 0.40, center.y + half * 0.20);
    let right = Pos2::new(center.x + half * 0.40, center.y + half * 0.20);
    painter.add(egui::Shape::convex_polygon(
        vec![tip, left, right],
        color,
        Stroke::NONE,
    ));
    painter.line_segment(
        [
            Pos2::new(center.x - half * 0.68, center.y + half * 0.95),
            Pos2::new(center.x + half * 0.68, center.y + half * 0.95),
        ],
        Stroke::new(2.2_f32, accent),
    );
}

/// Draw a subtle dashed border for the empty drop zone.
pub fn draw_dashed_rect(painter: &Painter, rect: Rect, stroke: Stroke, dash_len: f32, gap_len: f32) {
    let tl = rect.left_top();
    let tr = rect.right_top();
    let br = rect.right_bottom();
    let bl = rect.left_bottom();
    for seg in [[tl, tr], [tr, br], [br, bl], [bl, tl]] {
        painter.add(egui::Shape::dashed_line(&seg, stroke, dash_len, gap_len));
    }
}

fn styled_button(
    ui: &mut Ui,
    label: &str,
    height: f32,
    pad_x: f32,
    font_size: f32,
    enabled: bool,
    fill: Color32,
    stroke: Stroke,
    text_col: Color32,
) -> egui::Response {
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = Vec2::new(pad_x, 6.0);
        let btn = egui::Button::new(
            RichText::new(label)
                .font(font_extrabold(font_size))
                .color(text_col),
        )
        .fill(fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(4))
        .min_size(Vec2::new(0.0, height))
        .sense(if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        });
        ui.add(btn)
    })
    .inner
}

/// Primary warm rally-gold CTA button.
pub fn primary_button(ui: &mut Ui, label: &str, height: f32, enabled: bool) -> egui::Response {
    if enabled {
        styled_button(
            ui,
            label,
            height.max(34.0),
            16.0,
            12.5,
            true,
            GOLD,
            Stroke::new(1.0_f32, GOLD),
            GOLD_DARK,
        )
    } else {
        styled_button(
            ui,
            label,
            height.max(34.0),
            16.0,
            12.5,
            false,
            SURFACE_ELEVATED,
            Stroke::new(1.0_f32, BORDER_SUBTLE),
            TEXT_MUTED,
        )
    }
}

/// Secondary dark outline button.
pub fn secondary_button(ui: &mut Ui, label: &str, height: f32, enabled: bool) -> egui::Response {
    if enabled {
        styled_button(
            ui,
            label,
            height.max(32.0),
            14.0,
            12.0,
            true,
            SURFACE_CARD,
            Stroke::new(1.0_f32, BORDER_STRONG),
            TEXT_PRIMARY,
        )
    } else {
        styled_button(
            ui,
            label,
            height.max(32.0),
            14.0,
            12.0,
            false,
            SURFACE_INSET,
            Stroke::new(1.0_f32, BORDER_SUBTLE),
            TEXT_MUTED,
        )
    }
}

/// Compact utility/header button (e.g. `CHANGE FOLDER...`, `ABOUT`, `OPEN ~MODS`).
pub fn compact_button(ui: &mut Ui, label: &str, height: f32, enabled: bool) -> egui::Response {
    if enabled {
        styled_button(
            ui,
            label,
            height.max(26.0),
            10.0,
            11.0,
            true,
            SURFACE_ELEVATED,
            Stroke::new(1.0_f32, BORDER_STRONG),
            TEXT_PRIMARY,
        )
    } else {
        styled_button(
            ui,
            label,
            height.max(26.0),
            10.0,
            11.0,
            false,
            SURFACE_INSET,
            Stroke::new(1.0_f32, BORDER_SUBTLE),
            TEXT_MUTED,
        )
    }
}

/// Inner padding of a pill badge (text to border), in points.
const PILL_PADDING: Vec2 = Vec2::new(8.0, 2.0);
/// Border width of a pill badge, in points.
const PILL_STROKE_W: f32 = 1.0;

/// Lay out a pill as ONE atomic block: the text never wraps inside the pill, and the whole pill is
/// allocated in a single `allocate_exact_size` call, so a `horizontal_wrapped` row moves a pill
/// that does not fit to the next line as a whole (never letter by letter).
fn allocate_pill(
    ui: &mut Ui,
    text: &str,
    fg: Color32,
    sense: egui::Sense,
) -> (Rect, std::sync::Arc<egui::Galley>, egui::Response) {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font_mono_bold(10.5), fg);
    let size = galley.size() + 2.0 * PILL_PADDING + Vec2::splat(2.0 * PILL_STROKE_W);
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    (rect, galley, resp)
}

fn paint_pill(
    ui: &Ui,
    rect: Rect,
    galley: std::sync::Arc<egui::Galley>,
    bg: Color32,
    fg: Color32,
    border: Color32,
) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(10),
        bg,
        Stroke::new(PILL_STROKE_W, border),
        StrokeKind::Inside,
    );
    let text_pos = rect.min + PILL_PADDING + Vec2::splat(PILL_STROKE_W);
    painter.galley(text_pos, galley, fg);
}

/// Render a pill badge (e.g. `GRAVEL`, `TARMAC`, `SNOW`, `1.0`, `LEGACY`).
pub fn render_pill(
    ui: &mut Ui,
    text: &str,
    bg: Color32,
    fg: Color32,
    border: Color32,
) -> egui::Response {
    let (rect, galley, resp) = allocate_pill(ui, text, fg, egui::Sense::hover());
    paint_pill(ui, rect, galley, bg, fg, border);
    resp
}

/// Render a clickable pill button (e.g. `UPDATE: v1.1 (b19) >`).
pub fn render_clickable_pill(
    ui: &mut Ui,
    text: &str,
    bg: Color32,
    fg: Color32,
    border: Color32,
) -> egui::Response {
    let (rect, galley, resp) = allocate_pill(ui, text, fg, egui::Sense::click());
    let border = if resp.hovered() || resp.has_focus() { fg } else { border };
    paint_pill(ui, rect, galley, bg, fg, border);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, text));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Surface accent color for stage card left strip & pill badge.
pub fn surface_colors(surface: Option<&str>) -> (Color32, Color32, Color32) {
    match surface.map(|s| s.to_ascii_uppercase()).as_deref() {
        Some("GRAVEL") => (GRAVEL_BG, GRAVEL_FG, GRAVEL_BORDER),
        Some("TARMAC") => (TARMAC_BG, TARMAC_FG, TARMAC_BORDER),
        Some("SNOW") => (SNOW_BG, SNOW_FG, SNOW_BORDER),
        _ => (SURFACE_ELEVATED, TEXT_SECONDARY, BORDER_STRONG),
    }
}
