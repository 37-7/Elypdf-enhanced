//! Text blocks and drawn objects, picked and dragged (PDF-03, PDF-04).

use std::collections::HashMap;

use ely_gpui_component::theme::ActiveTheme as _;
use ely_pdf_engine::{Drawn, TextBlock};
use gpui::{AnyElement, App, Context, IntoElement, Pixels, Point, Styled as _, div, px};

use crate::layout::Placed;
use crate::pages::rect_on;
use crate::view::{PdfView, Unread};

/// What a press on a page does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    #[default]
    Read,
    Edit,
    AddText,
    Highlight,
    Underline,
    StrikeOut,
    Note,
    Square,
    Circle,
    Line,
    Ink,
    Stamp,
    Field(ely_pdf_engine::FieldKind),
    Link,
    /// Marks picked text, or drawn areas, to remove.
    RedactText,
    RedactArea,
    /// Places a signature signed with a certificate.
    Sign,
    /// Places a visible signature made in its dialog.
    PlaceSignature,
}

impl Tool {
    /// Presses pick text, as in reading.
    pub fn selects(self) -> bool {
        matches!(self, Tool::Read | Tool::Highlight | Tool::Underline | Tool::StrikeOut | Tool::RedactText)
    }

    /// Presses aim at text blocks and objects.
    pub fn edits(self) -> bool {
        matches!(self, Tool::Edit | Tool::AddText)
    }
}

/// A page's text blocks and drawn objects.
#[derive(Clone, Debug, Default)]
pub struct Layer {
    pub blocks: Vec<TextBlock>,
    pub drawn: Vec<Drawn>,
}

/// What the edit panel works on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Aim {
    /// A text block; `range` is the part of its text picked, in characters.
    Text { page: usize, index: usize, range: Option<(usize, usize)> },
    Object { page: usize, index: usize },
    /// New text whose box starts here, in page points.
    New { page: usize, at: (f32, f32) },
    /// An annotation or form field.
    Note(crate::annotate::Pick),
}

/// What a drag does to its object.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Grip {
    /// Carries it.
    Move,
    /// The bottom right corner: both sides, aspect kept.
    Corner,
    /// The right edge: the width alone.
    Right,
    /// The left edge: the width alone, the right side fixed.
    Left,
    /// The bottom edge: the height alone.
    Bottom,
    /// The top edge: the height alone, the bottom side fixed.
    Top,
}

/// An object or text block moved, or an object scaled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drag {
    pub page: usize,
    pub index: usize,
    pub rect: [f32; 4],
    pub from: (f32, f32),
    pub now: (f32, f32),
    pub grip: Grip,
    /// Where the press landed, in window pixels.
    pub pressed: (f32, f32),
    /// The pointer went past a click's slack.
    pub moved: bool,
    /// A text block, not an object.
    pub text: bool,
}

/// A handle's reach, in page points.
const HANDLE: f32 = 6.0;

/// The handle of `rect` under `point`, if any. The edge handles sit at the
/// middle of each edge, so a press near an end still aims at what is under.
fn grip_at(rect: &[f32; 4], (px, py): (f32, f32)) -> Option<Grip> {
    let [x0, y0, x1, y1] = *rect;
    let band = HANDLE * 3.0;
    let (mx, my) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    if (px - x1).abs() <= HANDLE && (py - y1).abs() <= HANDLE {
        return Some(Grip::Corner);
    }
    if (px - x1).abs() <= HANDLE && (py - my).abs() <= band {
        return Some(Grip::Right);
    }
    if (px - x0).abs() <= HANDLE && (py - my).abs() <= band {
        return Some(Grip::Left);
    }
    if (py - y1).abs() <= HANDLE && (px - mx).abs() <= band {
        return Some(Grip::Bottom);
    }
    if (py - y0).abs() <= HANDLE && (px - mx).abs() <= band {
        return Some(Grip::Top);
    }
    None
}

impl Drag {
    /// The page-space change the drag makes.
    pub fn change(&self) -> [f32; 6] {
        let ([x0, y0, x1, y1], (dx, dy)) = (self.rect, (self.now.0 - self.from.0, self.now.1 - self.from.1));
        let (w, h) = (x1 - x0, y1 - y0);
        match self.grip {
            Grip::Move => [1.0, 0.0, 0.0, 1.0, dx, dy],
            Grip::Corner => {
                // Aspect kept, the top left fixed.
                let s = ((w + dx) / w).max((h + dy) / h).max(0.05);
                [s, 0.0, 0.0, s, x0 - s * x0, y0 - s * y0]
            }
            Grip::Right => {
                let s = ((w + dx) / w).max(0.05);
                [s, 0.0, 0.0, 1.0, x0 - s * x0, 0.0]
            }
            Grip::Left => {
                // The right side stays where it is.
                let s = ((w - dx) / w).max(0.05);
                [s, 0.0, 0.0, 1.0, x1 - s * x1, 0.0]
            }
            Grip::Bottom => {
                let s = ((h + dy) / h).max(0.05);
                [1.0, 0.0, 0.0, s, 0.0, y0 - s * y0]
            }
            Grip::Top => {
                // The bottom side stays where it is.
                let s = ((h - dy) / h).max(0.05);
                [1.0, 0.0, 0.0, s, 0.0, y1 - s * y1]
            }
        }
    }

    /// The object's box as the drag has it now.
    pub fn shown(&self) -> [f32; 4] {
        let [a, _, _, d, e, f] = self.change();
        let [x0, y0, x1, y1] = self.rect;
        [a * x0 + e, d * y0 + f, a * x1 + e, d * y1 + f]
    }
}

fn inside(rect: &[f32; 4], (x, y): (f32, f32)) -> bool {
    x >= rect[0] && x <= rect[2] && y >= rect[1] && y <= rect[3]
}

/// Whether `outer` holds all of `inner`.
fn covers(outer: &[f32; 4], inner: &[f32; 4]) -> bool {
    outer[0] <= inner[0] && outer[1] <= inner[1] && outer[2] >= inner[2] && outer[3] >= inner[3]
}

impl PdfView {
    /// A drag or drawing is under way.
    pub fn gesturing(&self) -> bool {
        self.drag.is_some() || self.sketch.is_some()
    }

    /// What the side panel shows; held still mid-gesture.
    pub fn panel_aim(&self) -> Option<Aim> {
        if self.gesturing() { self.held } else { self.aim }
    }

    /// A note's editor is the right panel: open it.
    pub fn open_note_panel(&mut self, cx: &mut Context<Self>) {
        if matches!(self.aim, Some(Aim::Note(_))) {
            ely_ui::settings::panels::show(false, true, cx);
        }
    }

    /// Changes the tool; what was aimed at is let go.
    pub fn set_tool(&mut self, tool: Tool, cx: &mut Context<Self>) {
        log::info!("pdf: the {tool:?} tool");
        crate::logs::note(&format!("tool: {tool:?}"));
        (self.tool, self.aim, self.drag, self.sketch, self.selection, self.marking) = (tool, None, None, None, None, None);
        self.picking = false;
        self.grab = None;
        cx.notify();
    }

    /// Reads the layers of `pages`, one page at a time.
    pub fn ask_layers(&mut self, pages: &[usize], cx: &mut Context<Self>) {
        if !self.tool.edits() || self.reading_layer {
            return;
        }
        let Some(page) = (pages.iter().copied())
            .find(|page| !self.layers.contains_key(page) && !self.unread.contains(&Unread::Layer(*page)))
        else {
            return;
        };
        self.reading_layer = true;
        let (doc, version) = (self.doc, self.version);
        self.off(
            move |worker| Ok(Layer { blocks: worker.text_blocks(doc, page)?, drawn: worker.objects(doc, page)? }),
            move |view, layer, cx| {
                // Cleared either way; reads from before an edit retry.
                view.reading_layer = false;
                if view.version != version {
                    return cx.notify();
                }
                match layer {
                    Ok(layer) => {
                        view.layers.insert(page, layer);
                    }
                    Err(error) => {
                        view.unread.insert(Unread::Layer(page));
                        view.fail("pdf.doing.contents", &error, cx)
                    }
                }
                cx.notify();
            },
            cx,
        );
    }

    /// A press aims at an object, text, or new text. With `pick`, a press
    /// on text starts choosing the characters to edit; Alt keeps moving
    /// the block instead.
    pub fn press(&mut self, at: Point<Pixels>, pick: bool, cx: &mut Context<Self>) {
        let Some((page, point)) = self.page_at(at) else {
            return;
        };
        (self.drag, self.held) = (None, self.aim);
        self.grip(page);
        if self.tool == Tool::AddText {
            self.aim = Some(Aim::New { page, at: point });
            return cx.notify();
        }
        let Some(layer) = self.layers.get(&page) else {
            return;
        };
        let held = match self.aim {
            Some(Aim::Object { page: on, index }) if on == page => layer.drawn.get(index).and_then(|d| grip_at(&d.rect, point).map(|grip| (index, grip))),
            _ => None,
        };
        let text = layer.blocks.iter().position(|b| b.editable && inside(&b.rect, point));
        // Text wins over an object drawn all around it; a picture sitting on
        // the text is aimed at, not picked through.
        let around = |rect: &[f32; 4]| text.is_some_and(|t| covers(rect, &layer.blocks[t].rect));
        let object = layer.drawn.iter().rposition(|d| inside(&d.rect, point) && !around(&d.rect));
        if pick && self.tool == Tool::Edit && held.is_none() && text.is_some() && object.is_none() {
            // Choose the characters; the panel follows the hand.
            self.picking = true;
            self.select_from(at, cx);
            return cx.notify();
        }
        let hit = held.or_else(|| object.map(|index| (index, Grip::Move)));
        self.aim = match hit {
            Some((index, grip)) => {
                let rect = layer.drawn[index].rect;
                let pressed = (f32::from(at.x), f32::from(at.y));
                self.drag = Some(Drag { page, index, rect, from: point, now: point, grip, pressed, moved: false, text: false });
                Some(Aim::Object { page, index })
            }
            None => text.map(|index| {
                let (rect, pressed) = (layer.blocks[index].rect, (f32::from(at.x), f32::from(at.y)));
                self.drag = Some(Drag { page, index, rect, from: point, now: point, grip: Grip::Move, pressed, moved: false, text: true });
                Aim::Text { page, index, range: None }
            }),
        };
        cx.notify();
    }

    /// The block, and the place in its text, a picked span of `page` covers.
    pub     fn block_of_span(&self, page: usize, span: std::ops::Range<usize>) -> Option<(usize, usize, usize)> {
        let chars = self.text.get(&page)?;
        let blocks = &self.layers.get(&page)?.blocks;
        let mut start = 0;
        for (index, block) in blocks.iter().enumerate() {
            // A block's text leaves out the synthetic characters MuPDF fills gaps with.
            let count = block.text.chars().filter(|c| *c != '\n').count();
            let mut end = start;
            let mut seen = 0;
            while end < chars.len() && seen < count {
                if !chars[end].synthetic {
                    seen += 1;
                }
                end += 1;
            }
            if seen == count && span.start >= start && span.start < end {
                // The block's text holds a newline between its lines.
                let offset = |at: usize| {
                    let mut off = 0;
                    let mut line: Option<i32> = None;
                    for i in start..at.min(chars.len()) {
                        if chars[i].synthetic {
                            continue;
                        }
                        if line.is_some_and(|last| last != chars[i].line) {
                            off += 1;
                        }
                        line = Some(chars[i].line);
                        off += 1;
                    }
                    off
                };
                return Some((index, offset(span.start), offset(span.end)));
            }
            start = end;
        }
        None
    }

    /// Ends a pick: the panel takes the characters chosen.
    pub fn finish_pick(&mut self, cx: &mut Context<Self>) {
        self.picking = false;
        let Some(selection) = self.selection else {
            return cx.notify();
        };
        let page = selection.anchor.0;
        let span = selection.span(|page| self.text.get(&page).map(|chars| chars.as_slice())).and_then(|span| span.on(page, self.text.get(&page).map_or(0, |chars| chars.len())));
        if let Some(span) = span {
            if let Some((index, from, to)) = self.block_of_span(page, span) {
                if to > from {
                    self.aim = Some(Aim::Text { page, index, range: Some((from, to)) });
                    crate::logs::note(&format!("pick: block {index} of page {page}, characters {from} to {to}"));
                    return cx.notify();
                }
            }
        }
        // A press that chose nothing aims at the block under it.
        if let Some((page, point)) = self.page_at(self.pressed.unwrap_or_default()) {
            if let Some(index) = self.layers.get(&page).and_then(|layer| layer.blocks.iter().position(|b| b.editable && inside(&b.rect, point))) {
                self.aim = Some(Aim::Text { page, index, range: None });
            }
        }
        cx.notify();
    }

    pub fn drag_to(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some((page, point)) = self.held_at(at) else {
            return;
        };
        if let Some(drag) = self.drag.as_mut().filter(|drag| drag.page == page) {
            let far = (f32::from(at.x) - drag.pressed.0).abs() + (f32::from(at.y) - drag.pressed.1).abs();
            drag.moved |= far >= crate::annotate::CLICK;
            drag.now = point;
            cx.notify();
        }
    }

    /// Ends a drag; a real move is one edit.
    pub fn release(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        // A hand that shakes a little still clicks.
        if !drag.moved {
            return cx.notify();
        }
        // A queued edit may renumber what was dragged.
        if !self.settled() {
            let text = crate::viewer::Viewer::text(cx, "pdf.object.changed", &[]);
            cx.emit(crate::view::Failed(text.to_string()));
            return cx.notify();
        }
        if drag.text {
            return self.move_text(&drag, cx);
        }
        let (page, index, change) = (drag.page, drag.index, drag.change());
        self.edit(
            if drag.grip == Grip::Move { "pdf.doing.move_object" } else { "pdf.doing.scale_object" },
            move |worker, doc| worker.place(doc, page, index, change),
            cx,
        );
    }

    /// Moves a dragged block as drawn: fonts, spacing, colours kept.
    fn move_text(&mut self, drag: &Drag, cx: &mut Context<Self>) {
        let (page, index) = (drag.page, drag.index);
        let Some(expected) = self.layers.get(&page).and_then(|layer| layer.blocks.get(index)).map(|b| b.text.clone()) else {
            return log::warn!("pdf: a dragged block is gone from page {page}");
        };
        let by = (drag.now.0 - drag.from.0, drag.now.1 - drag.from.1);
        self.edit("pdf.doing.move_text", move |worker, doc| worker.move_text(doc, page, (index, &expected), by), cx);
    }

    /// Outlines of what edits on `place`; the aimed one bold.
    pub fn edit_marks(&self, place: &Placed, scale: f32, cx: &App) -> Vec<AnyElement> {
        let Some(layer) = self.layers.get(&place.page).filter(|_| self.tool == Tool::Edit) else {
            return Vec::new();
        };
        let colors = &cx.theme().colors;
        let size = self.sizes[place.page];
        let outline = |rect: [f32; 4], strong: bool| {
            let (x, y, w, h) = rect_on(rect, size, self.rotate, scale);
            let color = if strong { colors.focus } else { colors.focus.opacity(0.35) };
            div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)).border_1().border_color(color).into_any_element()
        };
        let aimed = |object: bool, index: usize| match self.aim {
            Some(Aim::Object { page, index: at }) => object && page == place.page && at == index,
            Some(Aim::Text { page, index: at, .. }) => !object && page == place.page && at == index,
            _ => false,
        };
        let shown = |text: bool, index: usize, rect: [f32; 4]| {
            let dragged = self.drag.filter(|d| d.page == place.page && d.index == index && d.text == text);
            dragged.map_or(rect, |d| d.shown())
        };
        let mut marks: Vec<AnyElement> = (layer.blocks.iter().enumerate())
            .filter(|(_, b)| b.editable)
            .map(|(index, b)| outline(shown(true, index, b.rect), aimed(false, index)))
            .collect();
        for (index, drawn) in layer.drawn.iter().enumerate() {
            let rect = shown(false, index, drawn.rect);
            marks.push(outline(rect, aimed(true, index)));
            if aimed(true, index) {
                let (x, y, w, h) = rect_on(rect, size, self.rotate, scale);
                // The corner keeps the aspect; the four edges stretch one way.
                let handle = |left: f32, top: f32| div().absolute().left(px(left)).top(px(top)).size(px(8.0)).bg(colors.focus).into_any_element();
                marks.push(handle(x + w - 4.0, y + h - 4.0));
                marks.push(handle(x + w / 2.0 - 4.0, y - 4.0));
                marks.push(handle(x + w / 2.0 - 4.0, y + h - 4.0));
                marks.push(handle(x - 4.0, y + h / 2.0 - 4.0));
                marks.push(handle(x + w - 4.0, y + h / 2.0 - 4.0));
            }
        }
        marks
    }
}

/// Layers by page, dropped with each edit.
pub type Layers = HashMap<usize, Layer>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drag_moves_or_scales_from_the_top_left() {
        let mut drag = Drag { page: 0, index: 0, rect: [10.0, 20.0, 110.0, 70.0], from: (50.0, 40.0), now: (60.0, 45.0), grip: Grip::Move, pressed: (0.0, 0.0), moved: true, text: false };
        assert_eq!(drag.change(), [1.0, 0.0, 0.0, 1.0, 10.0, 5.0]);
        assert_eq!(drag.shown(), [20.0, 25.0, 120.0, 75.0]);
        drag = Drag { from: (110.0, 70.0), now: (210.0, 80.0), grip: Grip::Corner, ..drag };
        assert_eq!(drag.shown(), [10.0, 20.0, 210.0, 120.0], "twice as wide, twice as tall");
    }

    #[test]
    fn an_edge_stretches_one_way_only() {
        let drag = Drag { page: 0, index: 0, rect: [10.0, 20.0, 110.0, 70.0], from: (110.0, 45.0), now: (160.0, 45.0), grip: Grip::Right, pressed: (0.0, 0.0), moved: true, text: false };
        assert_eq!(drag.shown(), [10.0, 20.0, 160.0, 70.0], "half again as wide, as tall as it was");
        let left = Drag { grip: Grip::Left, from: (10.0, 45.0), now: (60.0, 45.0), ..drag };
        assert_eq!(left.shown(), [60.0, 20.0, 110.0, 70.0], "the right side stays, the left moves in");
    }
}
