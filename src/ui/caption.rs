//! Windows 11's caption buttons, drawn while the custom title bar is on, in
//! place of fastframe-titlebar's: three 46 by 32 point buttons flush with
//! the window's top right corner, thin glyphs drawn as Segoe Fluent Icons
//! draws them, a faint wash under Minimize and Maximize while hovered, red
//! under Close, and glyphs that dim while the window is in the background.

use egui::{Color32, Pos2, Rect, Stroke, pos2, vec2};

use crate::theme::Palette;

/// One button, as Windows 11 sizes them at 100% scale.
const BUTTON: egui::Vec2 = vec2(46.0, 32.0);
/// The glyphs' square.
const GLYPH: f32 = 10.0;
/// fastframe-titlebar's resize border: on a restored window a press this
/// close to the top or right edge resizes it, so the buttons do not take it.
const RESIZE_BORDER: f32 = 5.0;
/// Windows 11's Close red, and its pressed shade.
const CLOSE: Color32 = Color32::from_rgb(0xc4, 0x2b, 0x1c);
const CLOSE_PRESSED: Color32 = Color32::from_rgb(0xc8, 0x3c, 0x30);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Button {
    Minimize,
    Maximize,
    Close,
}

/// The room the buttons take at the top right corner.
pub fn footprint() -> fastframe_titlebar::Footprint {
    fastframe_titlebar::Footprint {
        left: 0.0,
        right: 3.0 * BUTTON.x,
        height: BUTTON.y,
    }
}

/// Draws the buttons over the window's top right corner, above every other
/// area, and acts on their clicks. Nothing in full screen.
pub fn show(ui: &egui::Ui, palette: &Palette, labels: &fastframe_titlebar::Labels<'_>) {
    let ctx = ui.ctx();
    if !fastframe_titlebar::visible(ctx) {
        return;
    }
    let (maximized, focused) = ctx.input(|input| {
        let viewport = input.viewport();
        (
            viewport.maximized.unwrap_or(false),
            viewport.focused.unwrap_or(true),
        )
    });
    let window = ctx.content_rect();
    let strip = Rect::from_min_size(
        pos2(window.right() - 3.0 * BUTTON.x, window.top()),
        vec2(3.0 * BUTTON.x, BUTTON.y),
    );
    let shown = egui::Area::new(egui::Id::unique("zapfast-caption-buttons"))
        .order(egui::Order::Foreground)
        .fixed_pos(strip.min)
        .constrain(false)
        .show(ctx, |ui| {
            ui.set_min_size(strip.size());
            let buttons = [Button::Minimize, Button::Maximize, Button::Close];
            for (index, button) in buttons.into_iter().enumerate() {
                let rect = Rect::from_min_size(
                    strip.min + vec2(index as f32 * BUTTON.x, 0.0),
                    BUTTON,
                );
                caption_button(ui, palette, labels, button, rect, maximized, focused);
            }
        });
    // A newer foreground area (a dialog, the call screen) would cover them.
    ctx.move_to_top(shown.response.layer_id);
}

fn caption_button(
    ui: &mut egui::Ui,
    palette: &Palette,
    labels: &fastframe_titlebar::Labels<'_>,
    button: Button,
    rect: Rect,
    maximized: bool,
    focused: bool,
) {
    let (label, command) = match button {
        Button::Minimize => (labels.minimize, egui::ViewportCommand::Minimized(true)),
        Button::Maximize if maximized => {
            (labels.restore, egui::ViewportCommand::Maximized(false))
        }
        Button::Maximize => (labels.maximize, egui::ViewportCommand::Maximized(true)),
        Button::Close => (labels.close, egui::ViewportCommand::Close),
    };
    // The resize border keeps its presses on a restored window: a press at
    // the corner that both resized and closed would lose the window.
    let mut sense = rect;
    if !maximized {
        sense.min.y += RESIZE_BORDER;
        if button == Button::Close {
            sense.max.x -= RESIZE_BORDER;
        }
    }
    let id = ui.scope_id().with(("caption", button as u8));
    let response = ui.interact(sense, id, egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));

    let close = button == Button::Close;
    let pressed = response.is_pointer_button_down_on();
    let hover = ui
        .ctx()
        .animate_bool_with_time(id, response.hovered() || pressed, 0.1);
    let wash = match (close, pressed) {
        (true, true) => CLOSE_PRESSED,
        (true, false) => CLOSE,
        // Windows 11's subtle fills: secondary under the pointer, tertiary
        // while pressed.
        (false, true) if palette.dark => Color32::from_white_alpha(10),
        (false, false) if palette.dark => Color32::from_white_alpha(15),
        (false, true) => Color32::from_black_alpha(6),
        (false, false) => Color32::from_black_alpha(9),
    };
    if hover > 0.0 {
        ui.painter()
            .rect_filled(rect, 0.0, wash.gamma_multiply(hover));
    }
    let mut icon = if focused {
        palette.text
    } else {
        palette.text.gamma_multiply(0.45)
    };
    if close {
        icon = icon.lerp_to_gamma(Color32::WHITE, hover);
    }
    glyph(ui, rect.center(), button, maximized, icon);

    if response.on_hover_text(label).clicked() {
        ui.ctx().send_viewport_cmd(command);
    }
}

/// Paints a glyph in a [`GLYPH`] square centred on `center`, with lines a
/// whole number of pixels wide, on pixel centres, so they stay sharp.
fn glyph(ui: &egui::Ui, center: Pos2, button: Button, maximized: bool, color: Color32) {
    let ppp = ui.ctx().pixels_per_point();
    let pixels = ppp.floor().max(1.0);
    let stroke = Stroke::new(pixels / ppp, color);
    // An odd width centres on a pixel's middle, an even one on its edge.
    let offset = if pixels as u32 % 2 == 1 { 0.5 } else { 0.0 };
    let snap = |value: f32| ((value * ppp).floor() + offset) / ppp;
    let half = GLYPH / 2.0;
    let (left, top) = (snap(center.x - half), snap(center.y - half));
    let (right, bottom) = (left + GLYPH, top + GLYPH);
    let painter = ui.painter();
    match button {
        Button::Minimize => {
            let y = snap(center.y);
            painter.line_segment([pos2(left, y), pos2(right, y)], stroke);
        }
        Button::Maximize if maximized => {
            // Restore: a square in front, and the top and right edges of
            // another behind it, up and to the right.
            let front = Rect::from_min_max(pos2(left, top + 2.0), pos2(right - 2.0, bottom));
            painter.rect_stroke(front, 1.0, stroke, egui::StrokeKind::Middle);
            painter.line(
                vec![
                    pos2(left + 2.0, top + 2.0),
                    pos2(left + 2.0, top),
                    pos2(right, top),
                    pos2(right, bottom - 2.0),
                    pos2(right - 2.0, bottom - 2.0),
                ],
                stroke,
            );
        }
        Button::Maximize => {
            let square = Rect::from_min_max(pos2(left, top), pos2(right, bottom));
            painter.rect_stroke(square, 1.0, stroke, egui::StrokeKind::Middle);
        }
        Button::Close => {
            painter.line_segment([pos2(left, top), pos2(right, bottom)], stroke);
            painter.line_segment([pos2(left, bottom), pos2(right, top)], stroke);
        }
    }
}
