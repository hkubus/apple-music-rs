//! Custom-painted Material 3 Expressive seekbar (wavy active track + vertical
//! pill handle + flat remaining track) and volume slider with full mouse-drag support.

use crate::theme::AlphaExt;
use crate::theme::M3Tokens;
use gpui::{
    App, Bounds, Div, Hsla, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad,
    PathBuilder, Pixels, Stateful, Window, canvas, div, point, prelude::*, px, size,
};
use std::f32::consts::TAU;
use std::rc::Rc;

/// Callback receiving a clamped `0.0..=1.0` fraction.
pub type FractionChange = Rc<dyn Fn(f32, &mut Window, &mut App)>;

/// Callback invoked when a drag finishes.
pub type DragEnd = Rc<dyn Fn(&mut Window, &mut App)>;

fn fraction_at(bounds: Bounds<Pixels>, x: Pixels) -> f32 {
    if bounds.size.width <= px(0.0) {
        return 0.0;
    }
    ((x - bounds.origin.x) / bounds.size.width).clamp(0.0, 1.0)
}

/// Material 3 Expressive seekbar with click-and-drag scrubbing:
/// - Left mouse down / drag updates `on_preview` smoothly (even if the cursor
///   drifts vertically outside the bar).
/// - Mouse up commits a single backend seek via `on_commit`.
pub fn expressive_seekbar(
    tokens: &M3Tokens,
    id: &'static str,
    progress: f32,
    buffered: f32,
    dragging: bool,
    on_preview: FractionChange,
    on_commit: FractionChange,
) -> Stateful<Div> {
    let track = tokens.outline_variant().with_alpha(0.38);
    let buffered_color = tokens.accent().with_alpha(0.32);
    let fill = tokens.accent();
    let progress = progress.clamp(0.0, 1.0);
    let buffered = buffered.clamp(0.0, 1.0);

    div()
        .id(id)
        .flex()
        .items_center()
        .h(px(20.0))
        .w_full()
        .cursor_pointer()
        .child(
            canvas(
                move |bounds, _window, _cx| bounds,
                move |bounds, _, window, _cx| {
                    paint_seekbar(
                        bounds,
                        progress,
                        buffered,
                        dragging,
                        track,
                        buffered_color,
                        fill,
                        window,
                    );

                    let down_preview = on_preview.clone();
                    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                        if phase.bubble()
                            && event.button == MouseButton::Left
                            && bounds.contains(&event.position)
                        {
                            down_preview(fraction_at(bounds, event.position.x), window, cx);
                        }
                    });

                    if dragging {
                        let move_preview = on_preview.clone();
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                            if phase.bubble() && event.pressed_button == Some(MouseButton::Left) {
                                move_preview(fraction_at(bounds, event.position.x), window, cx);
                            }
                        });

                        let up_commit = on_commit.clone();
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                            if phase.bubble() && event.button == MouseButton::Left {
                                up_commit(fraction_at(bounds, event.position.x), window, cx);
                            }
                        });
                    }
                },
            )
            .size_full(),
        )
}

#[allow(clippy::too_many_arguments)]
fn paint_seekbar(
    bounds: Bounds<Pixels>,
    progress: f32,
    buffered: f32,
    dragging: bool,
    track: Hsla,
    buffered_color: Hsla,
    fill: Hsla,
    window: &mut Window,
) {
    const TRACK_H: f32 = 4.0;
    let handle_w: f32 = if dragging { 6.0 } else { 4.0 };
    let handle_h: f32 = if dragging { 22.0 } else { 18.0 };
    const GAP: f32 = 6.0;

    let width: f32 = bounds.size.width.into();
    if width <= 8.0 {
        return;
    }

    let left: f32 = bounds.origin.x.into();
    let right = left + width;
    let center_y: f32 = (bounds.origin.y + bounds.size.height / 2.0).into();

    // Clamp handle center inside bounds so it never overflows left or right edges.
    let pad = handle_w / 2.0 + 1.0;
    let handle_x = (left + width * progress).clamp(left + pad, right - pad);

    // 1. Unplayed flat track on the right side of the handle, with a buffered
    //    overlay showing how much of the song is loaded in RAM.
    let unplayed_start = (handle_x + GAP).min(right);
    let unplayed_w = (right - unplayed_start).max(0.0);
    if unplayed_w >= 2.0 {
        window.paint_quad(
            PaintQuad::new(Bounds::new(
                point(px(unplayed_start), px(center_y - TRACK_H / 2.0)),
                size(px(unplayed_w), px(TRACK_H)),
            ))
            .background(track)
            .corner_radii(px(TRACK_H / 2.0)),
        );

        let buffered_end = (left + width * buffered).clamp(unplayed_start, right);
        let buffered_w = (buffered_end - unplayed_start).max(0.0);
        if buffered_w >= 2.0 {
            window.paint_quad(
                PaintQuad::new(Bounds::new(
                    point(px(unplayed_start), px(center_y - TRACK_H / 2.0)),
                    size(px(buffered_w), px(TRACK_H)),
                ))
                .background(buffered_color)
                .corner_radii(px(TRACK_H / 2.0)),
            );
        }
    }

    // 2. Played wavy line strictly on the left side of the handle.
    let played_end = (handle_x - GAP).max(left);
    let played_w = (played_end - left).max(0.0);
    if played_w >= 2.0 {
        paint_active_wave(left, played_end, center_y, fill, window);
    }

    // 3. M3 Expressive vertical pill handle.
    window.paint_quad(
        PaintQuad::new(Bounds::new(
            point(px(handle_x - handle_w / 2.0), px(center_y - handle_h / 2.0)),
            size(px(handle_w), px(handle_h)),
        ))
        .background(fill)
        .corner_radii(px(handle_w / 2.0)),
    );
}

/// Draw a clean M3 Expressive sine wave strictly within `[start_x, end_x]`.
fn paint_active_wave(start_x: f32, end_x: f32, center_y: f32, color: Hsla, window: &mut Window) {
    let span = end_x - start_x;
    if span < 2.0 {
        return;
    }

    const WAVELENGTH: f32 = 22.0;
    const AMPLITUDE: f32 = 2.5;
    let steps = ((span / 1.5).ceil() as usize).clamp(8, 320);

    let mut path = PathBuilder::stroke(px(3.5));
    for step in 0..=steps {
        let t = step as f32 / steps as f32;
        let x = start_x + span * t;
        // Softly taper the wave right at the start and end so caps meet cleanly.
        let edge_fade = (t * 8.0).min(1.0).min(((1.0 - t) * 8.0).min(1.0));
        let phase = (x - start_x) / WAVELENGTH * TAU;
        let y = center_y + AMPLITUDE * phase.sin() * edge_fade;
        let pt = point(px(x), px(y));
        if step == 0 {
            path.move_to(pt);
        } else {
            path.line_to(pt);
        }
    }
    if let Ok(built) = path.build() {
        window.paint_path(built, color);
    }
}

/// Rounded volume slider with tonal track, accent fill, circular thumb, and
/// smooth click-and-drag support across the window.
pub fn volume_slider(
    tokens: &M3Tokens,
    id: &'static str,
    fraction: f32,
    dragging: bool,
    on_start: FractionChange,
    on_drag: FractionChange,
    on_end: DragEnd,
) -> Stateful<Div> {
    let track = tokens.outline_variant().with_alpha(0.65);
    let fill = tokens.accent();
    let fraction = fraction.clamp(0.0, 1.0);

    div()
        .id(id)
        .flex()
        .items_center()
        .w(px(96.0))
        .h(px(22.0))
        .cursor_pointer()
        .child(
            canvas(
                move |bounds, _window, _cx| bounds,
                move |bounds, _, window, _cx| {
                    const BAR: f32 = 4.0;
                    let thumb: f32 = if dragging { 13.0 } else { 10.0 };
                    let width: f32 = bounds.size.width.into();
                    if width <= 4.0 {
                        return;
                    }
                    let left: f32 = bounds.origin.x.into();
                    let center_y: f32 = (bounds.origin.y + bounds.size.height / 2.0).into();

                    window.paint_quad(
                        PaintQuad::new(Bounds::new(
                            point(px(left), px(center_y - BAR / 2.0)),
                            size(px(width), px(BAR)),
                        ))
                        .background(track)
                        .corner_radii(px(BAR / 2.0)),
                    );

                    let fill_w = (width * fraction).clamp(0.0, width);
                    if fill_w >= 2.0 {
                        window.paint_quad(
                            PaintQuad::new(Bounds::new(
                                point(px(left), px(center_y - BAR / 2.0)),
                                size(px(fill_w), px(BAR)),
                            ))
                            .background(fill)
                            .corner_radii(px(BAR / 2.0)),
                        );
                    }

                    let thumb_x =
                        (left + fill_w).clamp(left + thumb / 2.0, left + width - thumb / 2.0);
                    window.paint_quad(
                        PaintQuad::new(Bounds::new(
                            point(px(thumb_x - thumb / 2.0), px(center_y - thumb / 2.0)),
                            size(px(thumb), px(thumb)),
                        ))
                        .background(fill)
                        .corner_radii(px(thumb / 2.0)),
                    );

                    let down_start = on_start.clone();
                    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                        if phase.bubble()
                            && event.button == MouseButton::Left
                            && bounds.contains(&event.position)
                        {
                            down_start(fraction_at(bounds, event.position.x), window, cx);
                        }
                    });

                    if dragging {
                        let move_drag = on_drag.clone();
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                            if phase.bubble() && event.pressed_button == Some(MouseButton::Left) {
                                move_drag(fraction_at(bounds, event.position.x), window, cx);
                            }
                        });

                        let up_end = on_end.clone();
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                            if phase.bubble() && event.button == MouseButton::Left {
                                up_end(window, cx);
                            }
                        });
                    }
                },
            )
            .size_full(),
        )
}
