//! Colors, vector icons and small custom widgets for the panel. Generic macOS look; no Apple artwork.

use std::sync::Arc;
use std::time::Duration;

use egui::text::{LayoutJob, TextWrapping};
use egui::{Color32, FontId, Galley, Key, Painter, Rect, Response, Role, Sense, Shape, Stroke, Ui, WidgetInfo, pos2, vec2};

pub const TEXT: Color32 = Color32::from_rgb(245, 245, 247);
// Contrast on SOLID_BG: TEXT 15.3:1, SECONDARY 7.5:1, ACCENT 6.0:1, DIM 3.8:1 (unavailable tracks,
// still readable).
pub const SECONDARY: Color32 = Color32::from_rgb(174, 174, 180);
pub const DIM: Color32 = Color32::from_rgb(120, 120, 126);
pub const ACCENT: Color32 = Color32::from_rgb(255, 105, 135);
pub const SOLID_BG: Color32 = Color32::from_rgb(30, 30, 32);
/// Keyboard focus ring, the system blue of dark mode.
pub const FOCUS: Color32 = Color32::from_rgb(10, 132, 255);

/// Uses the Mac's own system font (read from the system at runtime, not bundled) ahead of egui's
/// default font. Without it egui keeps its default and the panel still works.
pub fn install_system_font(ctx: &egui::Context) {
    let Some(bytes) = map_file("/System/Library/Fonts/SFNS.ttf") else { return };
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert("system".into(), Arc::new(egui::FontData::from_static(bytes)));
    if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        family.insert(0, "system".into());
    }
    ctx.set_fonts(fonts);
}

/// Maps a file read-only for the rest of the process, instead of reading it into memory: macOS
/// pages in only the parts in use and can drop them again, and they do not count as the app's
/// memory. Meant for system files, which sit on the read-only system volume and cannot change.
fn map_file(path: &str) -> Option<&'static [u8]> {
    use std::os::fd::AsRawFd;
    let file = std::fs::File::open(path).ok()?;
    let len = usize::try_from(file.metadata().ok()?.len()).ok().filter(|len| *len > 0)?;
    // SAFETY: a private read-only mapping of an open file; it outlives the descriptor and is never
    // unmapped, so the slice stays valid for the process's lifetime.
    let ptr = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_PRIVATE, file.as_raw_fd(), 0) };
    if ptr == libc::MAP_FAILED {
        return None;
    }
    // SAFETY: `len` readable bytes start at `ptr`, as mapped above.
    Some(unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), len) })
}

/// Dense enough that secondary text keeps about 4:1 even over a light desktop.
pub fn translucent_bg() -> Color32 {
    Color32::from_rgba_unmultiplied(30, 30, 32, 215)
}

pub fn hover_fill() -> Color32 {
    Color32::from_white_alpha(16)
}

/// Rings a widget drawn by hand while it holds the keyboard focus.
pub fn focus_ring(ui: &Ui, response: &Response, rect: Rect, radius: f32) {
    if response.has_focus() {
        ui.painter().rect_stroke(rect.expand(1.0), radius, Stroke::new(2.0, FOCUS), egui::StrokeKind::Outside);
    }
}

/// Names a hand-drawn button for VoiceOver.
pub fn name_button(ui: &Ui, response: &Response, label: &str) {
    let enabled = ui.is_enabled() && response.sense.senses_click();
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label));
}

#[derive(Clone, Copy)]
pub enum Icon {
    Play,
    Pause,
    Previous,
    Next,
    Volume,
    Back,
    Heart,
    HeartFilled,
    Queue,
    Note,
    Microphone,
    Search,
}

/// Outline of a heart around `center`, `size` wide, from the classic parametric curve.
fn heart_points(center: egui::Pos2, size: f32) -> Vec<egui::Pos2> {
    let scale = size / 34.0;
    (0..48)
        .map(|i| {
            let t = i as f32 / 48.0 * std::f32::consts::TAU;
            let x = 16.0 * t.sin().powi(3);
            let y = 13.0 * t.cos() - 5.0 * (2.0 * t).cos() - 2.0 * (3.0 * t).cos() - (4.0 * t).cos();
            pos2(center.x + x * scale, center.y - (y + 2.5) * scale)
        })
        .collect()
}

fn triangle(painter: &Painter, a: egui::Pos2, b: egui::Pos2, c: egui::Pos2, color: Color32) {
    painter.add(Shape::convex_polygon(vec![a, b, c], color, Stroke::NONE));
}

pub fn paint_icon(painter: &Painter, icon: Icon, r: Rect, color: Color32) {
    let (w, h) = (r.width(), r.height());
    match icon {
        Icon::Play => triangle(painter, pos2(r.left() + w * 0.12, r.top()), pos2(r.left() + w * 0.12, r.bottom()), pos2(r.right(), r.center().y), color),
        Icon::Pause => {
            let bar = vec2(w * 0.3, h);
            painter.rect_filled(Rect::from_min_size(pos2(r.left() + w * 0.08, r.top()), bar), 2.0, color);
            painter.rect_filled(Rect::from_min_size(pos2(r.right() - w * 0.08 - bar.x, r.top()), bar), 2.0, color);
        }
        Icon::Next | Icon::Previous => {
            let mid = r.center();
            let (top, bottom) = (r.top() + h * 0.15, r.bottom() - h * 0.15);
            if matches!(icon, Icon::Next) {
                triangle(painter, pos2(r.left(), top), pos2(r.left(), bottom), pos2(mid.x, mid.y), color);
                triangle(painter, pos2(mid.x, top), pos2(mid.x, bottom), pos2(r.right(), mid.y), color);
            } else {
                triangle(painter, pos2(r.right(), top), pos2(r.right(), bottom), pos2(mid.x, mid.y), color);
                triangle(painter, pos2(mid.x, top), pos2(mid.x, bottom), pos2(r.left(), mid.y), color);
            }
        }
        Icon::Volume => {
            let body = Rect::from_min_size(pos2(r.left(), r.center().y - h * 0.18), vec2(w * 0.22, h * 0.36));
            painter.rect_filled(body, 1.0, color);
            painter.add(Shape::convex_polygon(
                vec![
                    pos2(body.right(), body.top()),
                    pos2(r.left() + w * 0.55, r.top() + h * 0.1),
                    pos2(r.left() + w * 0.55, r.bottom() - h * 0.1),
                    pos2(body.right(), body.bottom()),
                ],
                color,
                Stroke::NONE,
            ));
            let stroke = Stroke::new(1.5, color);
            for (x, half) in [(0.72, 0.18), (0.92, 0.32)] {
                let x = r.left() + w * x;
                painter.line_segment([pos2(x, r.center().y - h * half), pos2(x, r.center().y + h * half)], stroke);
            }
        }
        Icon::Heart | Icon::HeartFilled => {
            let points = heart_points(r.center(), w);
            if matches!(icon, Icon::HeartFilled) {
                // The heart is not convex, but every point sees its center: fill it as a fan.
                let mut mesh = egui::Mesh::default();
                mesh.colored_vertex(r.center(), color);
                for p in &points {
                    mesh.colored_vertex(*p, color);
                }
                let n = points.len() as u32;
                for i in 0..n {
                    mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
                }
                painter.add(Shape::mesh(mesh));
            }
            // Segments with round joins: a closed path mitres the sharp cleft and tip into spikes.
            let width = 1.6;
            for (i, a) in points.iter().enumerate() {
                painter.line_segment([*a, points[(i + 1) % points.len()]], Stroke::new(width, color));
                painter.circle_filled(*a, width / 2.0, color);
            }
        }
        Icon::Queue => {
            // Three lines of a list, the first one marked as playing.
            let stroke = Stroke::new(1.6, color);
            for (i, y) in [0.2, 0.5, 0.8].into_iter().enumerate() {
                let y = r.top() + h * y;
                let start = if i == 0 { r.left() + w * 0.38 } else { r.left() + w * 0.05 };
                painter.line_segment([pos2(start, y), pos2(r.right() - w * 0.05, y)], stroke);
            }
            let y = r.top() + h * 0.2;
            triangle(painter, pos2(r.left() + w * 0.05, y - h * 0.15), pos2(r.left() + w * 0.05, y + h * 0.15), pos2(r.left() + w * 0.28, y), color);
        }
        Icon::Note => {
            // Two notes joined by a beam.
            let stroke = Stroke::new(1.6, color);
            let heads = [pos2(r.left() + w * 0.22, r.bottom() - h * 0.2), pos2(r.right() - w * 0.18, r.bottom() - h * 0.3)];
            let radius = w * 0.15;
            for head in heads {
                painter.circle_filled(head, radius, color);
            }
            let (left, right) = (heads[0].x + radius * 0.85, heads[1].x + radius * 0.85);
            painter.line_segment([pos2(left, heads[0].y), pos2(left, r.top() + h * 0.2)], stroke);
            painter.line_segment([pos2(right, heads[1].y), pos2(right, r.top() + h * 0.08)], stroke);
            painter.add(Shape::convex_polygon(
                vec![pos2(left, r.top() + h * 0.2), pos2(right, r.top() + h * 0.08), pos2(right, r.top() + h * 0.24), pos2(left, r.top() + h * 0.36)],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Microphone => {
            let stroke = Stroke::new(1.6, color);
            let head = Rect::from_center_size(pos2(r.center().x, r.top() + h * 0.3), vec2(w * 0.36, h * 0.58));
            painter.rect_stroke(head, w * 0.18, stroke, egui::StrokeKind::Middle);
            // The holder: the lower half of a circle around the head, a stem and a foot.
            let centre = pos2(r.center().x, r.top() + h * 0.42);
            let radius = w * 0.32;
            let arc: Vec<_> = (0..=12)
                .map(|i| {
                    let a = i as f32 / 12.0 * std::f32::consts::PI;
                    centre + vec2(radius * a.cos(), radius * a.sin())
                })
                .collect();
            painter.add(Shape::line(arc, stroke));
            painter.line_segment([pos2(r.center().x, centre.y + radius), pos2(r.center().x, r.bottom())], stroke);
            painter.line_segment([pos2(r.center().x - w * 0.2, r.bottom()), pos2(r.center().x + w * 0.2, r.bottom())], stroke);
        }
        Icon::Search => {
            let stroke = Stroke::new(1.8, color);
            let centre = pos2(r.left() + w * 0.42, r.top() + h * 0.42);
            let radius = w * 0.3;
            painter.circle_stroke(centre, radius, stroke);
            let d = std::f32::consts::FRAC_1_SQRT_2;
            painter.line_segment([centre + vec2(radius * d, radius * d), pos2(r.right() - w * 0.05, r.bottom() - h * 0.05)], Stroke::new(2.2, color));
        }
        Icon::Back => {
            let stroke = Stroke::new(2.0, color);
            let tip = pos2(r.left() + w * 0.3, r.center().y);
            painter.line_segment([pos2(r.left() + w * 0.65, r.top() + h * 0.15), tip], stroke);
            painter.line_segment([tip, pos2(r.left() + w * 0.65, r.bottom() - h * 0.15)], stroke);
        }
    }
}

/// A borderless round icon button with a hover circle. `label` names it for VoiceOver and in its
/// tooltip.
pub fn icon_button(ui: &mut Ui, icon: Icon, size: f32, enabled: bool, label: &str) -> Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), sense);
    name_button(ui, &response, label);
    focus_ring(ui, &response, rect.shrink(2.0), size * 0.5);
    if ui.is_rect_visible(rect) {
        if enabled && response.hovered() {
            ui.painter().circle_filled(rect.center(), size * 0.5, hover_fill());
        }
        let color = match (enabled, response.is_pointer_button_down_on()) {
            (false, _) => DIM,
            (true, true) => SECONDARY,
            (true, false) => TEXT,
        };
        paint_icon(ui.painter(), icon, rect.shrink(size * 0.28), color);
    }
    if enabled { response.on_hover_text(label) } else { response }
}

/// What a [`thin_slider`] is, for VoiceOver and the keyboard.
pub struct SliderAccess<'a> {
    pub label: &'a str,
    /// The value as read out, such as "0:31 з 4:38".
    pub spoken: String,
    /// How far one arrow key press or VoiceOver step moves it, as a fraction of the whole.
    pub step: f32,
}

/// Arrow key presses (while focused) and VoiceOver increments, as signed steps.
fn keyboard_steps(ui: &Ui, response: &Response) -> i32 {
    use egui::accesskit::Action;
    let mut steps = 0;
    if response.has_focus() {
        ui.memory_mut(|m| m.set_focus_lock_filter(response.id, egui::EventFilter { horizontal_arrows: true, ..Default::default() }));
        steps += ui.input(|i| i.num_presses(Key::ArrowRight) as i32 - i.num_presses(Key::ArrowLeft) as i32);
    }
    steps + ui.input(|i| i.num_accesskit_action_requests(response.id, Action::Increment) as i32 - i.num_accesskit_action_requests(response.id, Action::Decrement) as i32)
}

/// A thin slider in the Apple style: a 4 px line that thickens and shows a knob under the pointer.
/// Returns the response, the value the pointer is setting, if any, and the value the arrow keys
/// or VoiceOver set this frame, if any.
pub fn thin_slider(ui: &mut Ui, value: f32, width: f32, enabled: bool, access: SliderAccess) -> (Response, Option<f32>, Option<f32>) {
    let sense = if enabled { Sense::click_and_drag() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(vec2(width, 20.0), sense);
    response.widget_info(|| WidgetInfo { current_text_value: Some(access.spoken.clone()), ..WidgetInfo::slider(enabled, f64::from(value), access.label) });
    ui.ctx().accesskit_node_builder(response.id, |node| {
        use egui::accesskit::Action;
        node.set_min_numeric_value(0.0);
        node.set_max_numeric_value(1.0);
        node.set_numeric_value_step(f64::from(access.step));
        if enabled {
            node.add_action(Action::Increment);
            node.add_action(Action::Decrement);
        }
    });
    let steps = if enabled { keyboard_steps(ui, &response) } else { 0 };
    let keyed = (steps != 0).then(|| (value + steps as f32 * access.step).clamp(0.0, 1.0));
    focus_ring(ui, &response, rect, 8.0);
    let active = enabled && (response.hovered() || response.dragged() || response.has_focus());
    let pointer_value = response
        .interact_pointer_pos()
        .filter(|_| response.dragged() || response.clicked())
        .map(|p| ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0));
    let shown = pointer_value.unwrap_or(value).clamp(0.0, 1.0);
    if ui.is_rect_visible(rect) {
        let thickness = if active { 7.0 } else { 5.0 };
        let line = Rect::from_center_size(rect.center(), vec2(rect.width(), thickness));
        let painter = ui.painter();
        painter.rect_filled(line, thickness / 2.0, Color32::from_white_alpha(80));
        let filled = Rect::from_min_max(line.min, pos2(line.left() + line.width() * shown, line.bottom()));
        let fill = if !enabled { DIM } else if active { TEXT } else { SECONDARY };
        painter.rect_filled(filled, thickness / 2.0, fill);
        if active {
            painter.circle_filled(pos2(filled.right(), line.center().y), 7.0, TEXT);
        }
    }
    (response, pointer_value, keyed)
}

/// Where a point of the record's label, at `angle` on the disc, takes its color from the cover:
/// the cover's square `uv` turned back by the record's `rotation`.
pub fn label_uv(uv: Rect, angle: f32, rotation: f32) -> egui::Pos2 {
    let turned = angle - rotation;
    uv.center() + vec2(uv.width() / 2.0 * turned.cos(), uv.height() / 2.0 * turned.sin())
}

/// One line of text cut with an ellipsis at `width`.
pub fn line(ui: &Ui, text: &str, size: f32, color: Color32, width: f32) -> Arc<Galley> {
    let mut job = LayoutJob::simple_singleline(text.to_string(), FontId::proportional(size), color);
    job.wrap = TextWrapping::truncate_at_width(width.max(1.0));
    ui.painter().layout_job(job)
}

pub fn mmss(duration: Duration) -> String {
    let secs = duration.as_secs();
    if secs >= 3600 {
        return format!("{}:{:02}:{:02}", secs / 3600, secs % 3600 / 60, secs % 60);
    }
    format!("{}:{:02}", secs / 60, secs % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_show_hours_only_when_needed() {
        assert_eq!(mmss(Duration::from_secs(185)), "3:05");
        assert_eq!(mmss(Duration::from_secs(5339)), "1:28:59");
    }

    #[test]
    fn the_record_label_turns_the_cover_and_stays_inside_it() {
        let uv = Rect::from_min_max(pos2(0.25, 0.0), pos2(0.75, 1.0));
        let still = label_uv(uv, 0.0, 0.0);
        assert!((still.x - 0.75).abs() < 1e-6 && (still.y - 0.5).abs() < 1e-6);
        let turned = label_uv(uv, std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_2);
        assert!((turned - still).length() < 1e-6, "a quarter turn brings the right edge under the bottom");
        for step in 0..32 {
            let p = label_uv(uv, step as f32 * 0.4, 1.3);
            assert!(uv.expand(1e-6).contains(p));
        }
    }

    use egui::accesskit::{Action, Node, Role as AxRole};

    fn pass(ctx: &egui::Context, events: Vec<egui::Event>, draw: &mut impl FnMut(&mut Ui)) -> egui::FullOutput {
        let input = egui::RawInput { events, focused: true, ..Default::default() };
        let mut output = ctx.run_ui(input, |ui| draw(ui));
        output.textures_delta.clear();
        output
    }

    fn node(output: &egui::FullOutput, label: &str) -> Node {
        let update = output.platform_output.accesskit_update.as_ref().expect("accessibility tree");
        update.nodes.iter().find(|(_, node)| node.label() == Some(label)).map(|(_, node)| node.clone()).unwrap_or_else(|| panic!("no node labelled {label:?}"))
    }

    fn arrow_right() -> egui::Event {
        egui::Event::Key { key: Key::ArrowRight, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }
    }

    #[test]
    fn icon_buttons_are_named_for_voiceover() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let output = pass(&ctx, Vec::new(), &mut |ui| {
            icon_button(ui, Icon::Next, 30.0, true, "Наступна");
            icon_button(ui, Icon::Previous, 30.0, false, "Попередня");
        });
        let next = node(&output, "Наступна");
        assert_eq!(next.role(), AxRole::Button);
        assert!(next.supports_action(Action::Click) && next.supports_action(Action::Focus));
        assert!(node(&output, "Попередня").is_disabled());
    }

    #[test]
    fn sliders_read_out_their_value_and_step_with_the_keyboard() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let keyed = std::cell::Cell::new(None);
        let id = std::cell::Cell::new(None);
        let mut draw = |ui: &mut Ui| {
            let access = SliderAccess { label: "Гучність", spoken: "50%".into(), step: 0.05 };
            let (response, _, value) = thin_slider(ui, 0.5, 100.0, true, access);
            id.set(Some(response.id));
            keyed.set(value);
        };
        let output = pass(&ctx, Vec::new(), &mut draw);
        let volume = node(&output, "Гучність");
        assert_eq!(volume.role(), AxRole::Slider);
        assert_eq!(volume.value(), Some("50%"));
        assert!(volume.supports_action(Action::Increment) && volume.supports_action(Action::Decrement));
        assert_eq!(keyed.get(), None);

        ctx.memory_mut(|m| m.request_focus(id.get().unwrap()));
        pass(&ctx, Vec::new(), &mut draw);
        pass(&ctx, vec![arrow_right()], &mut draw);
        assert_eq!(keyed.get(), Some(0.55));
        assert!(ctx.memory(|m| m.has_focus(id.get().unwrap())), "the arrow key moved the slider, not the focus");
    }
}

/// The center square of a video still: `hqdefault`/`sddefault` are 4:3 with bars around a 16:9
/// picture, other stills are plain 16:9. Square album art uses the whole image.
pub fn square_uv(url: &str) -> Rect {
    if !url.contains("i.ytimg.com") {
        return Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    }
    let side = 9.0 / 16.0;
    let x = (1.0 - side) / 2.0;
    if url.contains("hqdefault") || url.contains("sddefault") || url.contains("mqdefault.jpg?") {
        Rect::from_min_max(pos2(0.28125, 0.125), pos2(0.71875, 0.875))
    } else {
        Rect::from_min_max(pos2(x, 0.0), pos2(1.0 - x, 1.0))
    }
}

/// A neutral square with a drawn note, for when there is no artwork.
pub fn placeholder(painter: &Painter, rect: Rect, radius: f32) {
    painter.rect_filled(rect, radius, Color32::from_white_alpha(14));
    let c = rect.center();
    let s = rect.width() * 0.12;
    let color = Color32::from_white_alpha(60);
    painter.circle_filled(pos2(c.x - s * 0.9, c.y + s * 1.1), s * 0.55, color);
    painter.circle_filled(pos2(c.x + s * 0.9, c.y + s * 0.8), s * 0.55, color);
    let stroke = Stroke::new((s * 0.22).max(1.5), color);
    painter.line_segment([pos2(c.x - s * 0.4, c.y + s * 1.1), pos2(c.x - s * 0.4, c.y - s * 1.2)], stroke);
    painter.line_segment([pos2(c.x + s * 1.4, c.y + s * 0.8), pos2(c.x + s * 1.4, c.y - s * 1.5)], stroke);
    painter.line_segment([pos2(c.x - s * 0.4, c.y - s * 1.2), pos2(c.x + s * 1.4, c.y - s * 1.5)], Stroke::new(s * 0.45, color));
}
