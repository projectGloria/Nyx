//! Hover-only copy controls. Button rectangles are shared with raw terminal pointer routing.

use crate::theme::{visuals::to_color32, Theme};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Block,
    CodeBlock,
    InlineCode,
}

const CODE_BTN_W: f32 = 88.0;
const CODE_BTN_H: f32 = 22.0;

/// Cover exactly the block's own rows. Blocks are contiguous -- an output ends on
/// the row before the next prompt -- so any padding outside the rows is drawn over
/// the neighbouring block's text.
pub fn bounds(pane: egui::Rect, first_row: i32, end_row: i32, cell_height: f32, padding: f32) -> egui::Rect {
    egui::Rect::from_min_max(
        egui::pos2(pane.min.x, pane.min.y + padding + first_row as f32 * cell_height),
        egui::pos2(pane.max.x, pane.min.y + padding + end_row as f32 * cell_height),
    ).intersect(pane)
}

/// Cover an inline code span's exact cells on a single row, or its full rows when wrapped.
#[allow(clippy::too_many_arguments)]
pub fn inline_bounds(
    pane: egui::Rect,
    first_row: i32,
    start_col: usize,
    end_row: i32,
    end_col: usize,
    cell_width: f32,
    cell_height: f32,
    padding: f32,
) -> egui::Rect {
    if first_row == end_row {
        egui::Rect::from_min_max(
            egui::pos2(
                pane.min.x + padding + start_col as f32 * cell_width,
                pane.min.y + padding + first_row as f32 * cell_height,
            ),
            egui::pos2(
                pane.min.x + padding + (end_col + 1) as f32 * cell_width,
                pane.min.y + padding + (end_row + 1) as f32 * cell_height,
            ),
        )
        .intersect(pane)
    } else {
        bounds(pane, first_row, end_row + 1, cell_height, padding)
    }
}

pub fn buttons(rect: egui::Rect) -> Vec<egui::Rect> {
    let width = 26.0_f32.min((rect.width() - 4.0).max(0.0));
    let inset = 4.0_f32.min(rect.height() / 4.0);
    let height = 18.0_f32.min((rect.height() - inset * 2.0).max(0.0));
    let bottom = egui::Rect::from_min_size(
        egui::pos2(rect.max.x - width - 4.0, rect.max.y - height - inset), egui::vec2(width, height));
    vec![bottom]
}

pub fn buttons_for(rect: egui::Rect, pane: egui::Rect, style: Style) -> Vec<egui::Rect> {
    match style {
        Style::Block => buttons(rect),
        Style::CodeBlock => {
            let width = CODE_BTN_W.min((rect.width() - 8.0).max(0.0));
            let height = CODE_BTN_H.min((rect.height() - 4.0).max(0.0));
            if width <= 0.0 || height <= 0.0 {
                return Vec::new();
            }
            let inset_y = 4.0_f32.min(((rect.height() - height) * 0.5).max(0.0));
            let x = (rect.max.x - width - 6.0).clamp(pane.min.x + 2.0, (pane.max.x - width - 2.0).max(pane.min.x + 2.0));
            let y = (rect.min.y + inset_y).clamp(pane.min.y + 2.0, (pane.max.y - height - 2.0).max(pane.min.y + 2.0));
            vec![egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(width, height))]
        }
        Style::InlineCode => {
            let width = CODE_BTN_W.min((pane.width() - 8.0).max(0.0));
            let height = CODE_BTN_H.min((pane.height() - 4.0).max(0.0));
            if width <= 0.0 || height <= 0.0 {
                return Vec::new();
            }
            let right_x = rect.max.x + 2.0;
            let (x, y) = if right_x + width + 2.0 <= pane.max.x {
                let y = (rect.center().y - height * 0.5)
                    .clamp(pane.min.y + 2.0, (pane.max.y - height - 2.0).max(pane.min.y + 2.0));
                (right_x, y)
            } else if rect.min.y - height - 2.0 >= pane.min.y {
                let x = (rect.max.x - width)
                    .clamp(pane.min.x + 4.0, (pane.max.x - width - 4.0).max(pane.min.x + 4.0));
                (x, rect.min.y - height - 2.0)
            } else if rect.max.y + height + 2.0 <= pane.max.y {
                let x = (rect.max.x - width)
                    .clamp(pane.min.x + 4.0, (pane.max.x - width - 4.0).max(pane.min.x + 4.0));
                (x, rect.max.y + 2.0)
            } else {
                let x = (pane.max.x - width - 6.0).max(pane.min.x + 2.0);
                let y = (pane.min.y + 4.0).min((pane.max.y - height - 2.0).max(pane.min.y + 2.0));
                (x, y)
            };
            vec![egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(width, height))]
        }
    }
}

fn draw_copy_glyph(painter: &egui::Painter, center: egui::Pos2, bg: egui::Color32, stroke: egui::Stroke) {
    let back = egui::Rect::from_center_size(center - egui::vec2(1.5, 1.5), egui::vec2(8.0, 9.0));
    let front = back.translate(egui::vec2(2.5, 2.5));
    painter.rect_stroke(back, 1.0, stroke, egui::StrokeKind::Inside);
    painter.rect_filled(front, 1.0, bg);
    painter.rect_stroke(front, 1.0, stroke, egui::StrokeKind::Inside);
}

#[cfg(test)]
pub fn show(ui: &mut egui::Ui, rect: egui::Rect, id: egui::Id, theme: &Theme, fade: f32) -> bool {
    show_styled(ui, rect, rect, id, theme, fade, Style::Block)
}

pub fn show_styled(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    pane: egui::Rect,
    id: egui::Id,
    theme: &Theme,
    fade: f32,
    style: Style,
) -> bool {
    match style {
        Style::Block => {
            let mut highlight = to_color32(theme.selection_bg).to_array();
            highlight[3] = (36.0 * fade) as u8;
            let painter = ui.painter().with_clip_rect(rect);
            painter.rect_filled(rect, 5.0, egui::Color32::from_rgba_unmultiplied(
                highlight[0], highlight[1], highlight[2], highlight[3]));
            let mut clicked = false;
            for (index, button) in buttons(rect).into_iter().enumerate() {
                let response = ui.interact(button, id.with(index), egui::Sense::click()).on_hover_text("Copy this block");
                let bg = to_color32(theme.selection_bg).gamma_multiply(if response.hovered() { 0.22 * fade } else { 0.0 });
                painter.rect_filled(button, 4.0, bg);
                let back = egui::Rect::from_center_size(button.center() - egui::vec2(2.0, 2.0), egui::vec2(9.0, 10.0));
                let front = back.translate(egui::vec2(3.0, 3.0));
                let stroke = egui::Stroke::new(1.2, to_color32(theme.fg).gamma_multiply(if response.hovered() { fade } else { 0.38 * fade }));
                painter.rect_stroke(back, 1.0, stroke, egui::StrokeKind::Inside);
                painter.rect_filled(front, 1.0, bg);
                painter.rect_stroke(front, 1.0, stroke, egui::StrokeKind::Inside);
                if response.hovered() { ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand); }
                clicked |= response.clicked();
            }
            clicked
        }
        Style::CodeBlock | Style::InlineCode => {
            let accent = to_color32(theme.accent).to_array();
            let painter = ui.painter().with_clip_rect(pane);
            painter.rect_filled(
                rect,
                4.0,
                egui::Color32::from_rgba_unmultiplied(accent[0], accent[1], accent[2], (24.0 * fade) as u8),
            );
            painter.rect_stroke(
                rect,
                4.0,
                egui::Stroke::new(
                    1.0,
                    egui::Color32::from_rgba_unmultiplied(accent[0], accent[1], accent[2], (90.0 * fade) as u8),
                ),
                egui::StrokeKind::Inside,
            );
            let mut clicked = false;
            for (index, button) in buttons_for(rect, pane, style).into_iter().enumerate() {
                let response = ui
                    .interact(button, id.with(("code", index)), egui::Sense::click())
                    .on_hover_text("Copy code");
                let hovered = response.hovered();
                let surface = to_color32(if hovered { theme.selection_bg } else { theme.surface }).to_array();
                let bg = egui::Color32::from_rgba_unmultiplied(
                    surface[0],
                    surface[1],
                    surface[2],
                    (238.0 * fade) as u8,
                );
                let border_alpha = if hovered { 230.0 * fade } else { 145.0 * fade } as u8;
                let border = egui::Color32::from_rgba_unmultiplied(accent[0], accent[1], accent[2], border_alpha);
                painter.rect_filled(button, 5.0, bg);
                painter.rect_stroke(button, 5.0, egui::Stroke::new(1.0, border), egui::StrokeKind::Inside);
                let fg = to_color32(theme.fg).gamma_multiply(if hovered { fade } else { 0.88 * fade });
                let glyph_center = egui::pos2(button.min.x + 12.0, button.center().y);
                draw_copy_glyph(&painter, glyph_center, bg, egui::Stroke::new(1.1, fg));
                painter.text(
                    egui::pos2(button.min.x + 22.0, button.center().y),
                    egui::Align2::LEFT_CENTER,
                    "Copy code",
                    egui::FontId::proportional(11.5),
                    fg,
                );
                if hovered {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                clicked |= response.clicked();
            }
            clicked
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlight_covers_its_own_rows_and_stays_inside_the_pane() {
        let pane = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(400.0, 300.0));
        let rect = bounds(pane, 2, 6, 20.0, 6.0);
        assert_eq!(rect.min.y, pane.min.y + 6.0 + 2.0 * 20.0);
        assert_eq!(rect.max.y, pane.min.y + 6.0 + 6.0 * 20.0);
        assert!(pane.contains_rect(bounds(pane, -3, 20, 20.0, 6.0)));
    }

    #[test]
    fn adjacent_blocks_abut_rather_than_overlap() {
        let pane = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(400.0, 300.0));
        let output = bounds(pane, 2, 6, 20.0, 6.0);
        let next_prompt = bounds(pane, 6, 7, 20.0, 6.0);
        assert_eq!(output.max.y, next_prompt.min.y);
    }

    #[test]
    fn inputs_and_outputs_have_one_icon_control_at_the_bottom_right() {
        let input = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(400.0, 20.0));
        assert_eq!(buttons(input).len(), 1);
        let output = egui::Rect::from_min_size(input.min, egui::vec2(400.0, 100.0));
        let buttons = buttons(output);
        assert_eq!(buttons.len(), 1);
        assert!(buttons.iter().all(|button| output.contains_rect(*button)));
        assert_eq!(buttons[0].max.y, output.max.y - 4.0);
        assert_eq!(buttons[0].max.x, output.max.x - 4.0);
    }

    #[test]
    fn copy_icon_responds_to_pointer_clicks() {
        let rect = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(400.0, 100.0));
        for button in buttons(rect) {
            let ctx = egui::Context::default();
            let mut clicked = false;
            for pressed in [None, Some(true), Some(false)] {
                let events = pressed.map(|pressed| vec![egui::Event::PointerMoved(button.center()),
                    egui::Event::PointerButton { pos: button.center(), button: egui::PointerButton::Primary,
                        pressed, modifiers: egui::Modifiers::NONE }]).unwrap_or_default();
                let mut output = ctx.run_ui(egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                    events, ..Default::default()
                }, |ui| { clicked = show(ui, rect, egui::Id::new("copy.test"), &Theme::default(), 1.0); });
                output.textures_delta.clear();
                if pressed != Some(false) { assert!(!clicked); }
            }
            assert!(clicked);
        }
    }

    #[test]
    fn code_block_and_inline_code_buttons_stay_inside_pane_and_click() {
        let pane = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(400.0, 200.0));
        let code_rect = bounds(pane, 1, 5, 20.0, 6.0);
        let code_btns = buttons_for(code_rect, pane, Style::CodeBlock);
        assert_eq!(code_btns.len(), 1);
        assert!(pane.contains_rect(code_btns[0]));
        assert!(code_rect.contains_rect(code_btns[0]));

        // Inline span near right edge: button wraps above and still stays inside pane.
        let right_inline = inline_bounds(pane, 3, 40, 3, 48, 8.0, 20.0, 6.0);
        let inline_btns = buttons_for(right_inline, pane, Style::InlineCode);
        assert_eq!(inline_btns.len(), 1);
        assert!(pane.contains_rect(inline_btns[0]));

        // Clicking the Copy code button triggers copy.
        let button = code_btns[0];
        let ctx = egui::Context::default();
        let mut clicked = false;
        for pressed in [None, Some(true), Some(false)] {
            let events = pressed.map(|pressed| vec![
                egui::Event::PointerMoved(button.center()),
                egui::Event::PointerButton {
                    pos: button.center(),
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]).unwrap_or_default();
            let mut output = ctx.run_ui(egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                events,
                ..Default::default()
            }, |ui| {
                clicked = show_styled(ui, code_rect, pane, egui::Id::new("copy.code.test"), &Theme::default(), 1.0, Style::CodeBlock);
            });
            output.textures_delta.clear();
            if pressed != Some(false) { assert!(!clicked); }
        }
        assert!(clicked);
    }
}
