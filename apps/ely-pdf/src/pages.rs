//! Only the pages on screen, drawn in tiles (PDF-01, PERF-05).

use std::{sync::Arc, time::Duration};

use ely_gpui_component::theme::ActiveTheme as _;
use gpui::{
    AnyElement, Context, CursorStyle, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    Pixels, Point, RenderImage, StatefulInteractiveElement as _, Styled as _, Window, canvas, div,
    point, px,
};
use image::{Frame, ImageBuffer, Rgba};

use crate::layout::{GAP, Layout, Mode, Placed, layout, pair};
use crate::view::{PdfView, Reported};

/// A hand on the page: dragging it, or the middle button's auto scroll.
#[derive(Clone, Copy, Debug)]
pub struct Grab {
    /// Where the press landed, in window pixels.
    pub at: Point<Pixels>,
    /// The scroll offset when it did.
    pub from: Point<Pixels>,
    /// The middle button's auto scroll, not a hand.
    pub auto: bool,
}

/// A tick of the middle button's auto scroll.
const AUTO_TICK: Duration = Duration::from_millis(16);
/// How far the page moves a tick for each pixel the pointer rests away.
const AUTO_SPEED: f32 = 0.2;

/// A tile's side in device pixels.
pub const TILE: i32 = 512;

/// A page tile at one scale and turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TileKey {
    pub page: usize,
    /// Device pixels a point, times a thousand.
    pub scale: u32,
    pub rotate: i32,
    pub tx: i32,
    pub ty: i32,
}

/// A page point in its turned frame, still in points.
pub fn to_view((x, y): (f32, f32), (w, h): (f32, f32), rotate: i32) -> (f32, f32) {
    match rotate.rem_euclid(360) {
        90 => (h - y, x),
        180 => (w - x, h - y),
        270 => (y, w - x),
        _ => (x, y),
    }
}

/// The page point under a turned-frame point.
pub fn from_view((x, y): (f32, f32), (w, h): (f32, f32), rotate: i32) -> (f32, f32) {
    match rotate.rem_euclid(360) {
        90 => (y, h - x),
        180 => (w - x, h - y),
        270 => (w - y, x),
        _ => (x, y),
    }
}

/// A page rectangle on screen, relative to its placed page.
pub fn rect_on(rect: [f32; 4], size: (f32, f32), rotate: i32, scale: f32) -> (f32, f32, f32, f32) {
    let a = to_view((rect[0], rect[1]), size, rotate);
    let b = to_view((rect[2], rect[3]), size, rotate);
    let (x0, y0) = (a.0.min(b.0), a.1.min(b.1));
    let (x1, y1) = (a.0.max(b.0), a.1.max(b.1));
    (x0 * scale, y0 * scale, (x1 - x0) * scale, (y1 - y0) * scale)
}

/// Tiles covering `[from, to)` view pixels of a `side`-pixel page.
pub(crate) fn span(from: f32, to: f32, sf: f32, side: i32) -> std::ops::RangeInclusive<i32> {
    let first = (from.max(0.0) * sf).floor() as i32 / TILE;
    let last = ((to * sf).ceil() as i32 - 1).min(side - 1).max(0) / TILE;
    first..=last
}

/// Draws `image`, logging failure and first success (PERF-05).
fn drawn_tile(image: Arc<RenderImage>, page: usize, view: gpui::Entity<PdfView>) -> gpui::Canvas<()> {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| match window.paint_image(bounds, bounds, Default::default(), image.clone(), 0, false) {
            Ok(()) => view.update(cx, |view, _| {
                if !view.drawn && bounds.size.width > px(0.0) && bounds.size.height > px(0.0) {
                    log::info!("pdf: first tile drawn, page {page}");
                    view.drawn = true;
                    ely_platform::startup::document_shown("the first tile drew");
                    window.refresh();
                }
                view.painted.push((bounds, image));
            }),
            Err(error) => log::error!("pdf: drawing a page failed: {error}"),
        },
    )
}

/// A tile as an image; GPUI takes BGRA.
pub(crate) fn picture((w, h): (u32, u32), bgra: Vec<u8>) -> Option<Arc<RenderImage>> {
    let image = ImageBuffer::<Rgba<u8>, _>::from_raw(w, h, bgra)?;
    Some(Arc::new(RenderImage::new([Frame::new(image)])))
}

impl PdfView {
    /// The layout in the room last painted.
    pub fn laid_out(&self) -> Layout {
        let room = (f32::from(self.room.size.width), f32::from(self.room.size.height));
        layout(&self.sizes, self.rotate, (self.mode, self.zoom), room, self.current)
    }

    /// Percent of actual size, as the default zoom.
    pub fn percent(&self) -> u32 {
        (self.laid_out().scale / crate::layout::ACTUAL * 100.0).round() as u32
    }

    /// A window point as (page, point on it), if any.
    /// Whether a window point is over a character the page has already read.
    /// Hovering never asks for text: that would keep the view busy.
    pub fn over_text(&self, at: Point<Pixels>) -> bool {
        let Some((page, point)) = self.page_at(at) else {
            return false;
        };
        let Some(chars) = self.text.get(&page) else {
            return false;
        };
        chars.iter().any(|c| point.0 >= c.rect[0] && point.0 <= c.rect[2] && point.1 >= c.rect[1] && point.1 <= c.rect[3])
    }

    /// Takes the page by the hand, or starts the middle button's scroll.
    pub fn grab_at(&mut self, at: Point<Pixels>, auto: bool) {
        self.grab = Some(Grab { at, from: self.scroll.offset(), auto });
    }

    /// Lets the page go.
    pub fn let_go(&mut self) {
        self.grab = None;
    }

    /// Moves the page with the hand: the paper follows the pointer.
    pub fn drag_page(&mut self, at: Point<Pixels>) {
        let Some(grab) = self.grab.filter(|grab| !grab.auto) else {
            return;
        };
        self.scroll.set_offset(point(grab.from.x + (at.x - grab.at.x), grab.from.y + (at.y - grab.at.y)));
    }

    /// The middle button's scroll: the further the pointer rests from where
    /// it was pressed, the faster the page moves.
    pub fn auto_scroll(&mut self, window: &mut Window) {
        let Some(grab) = self.grab.filter(|grab| grab.auto) else {
            return;
        };
        let dy = f32::from(window.mouse_position().y - grab.at.y);
        if dy.abs() < 2.0 {
            return;
        }
        let now = self.scroll.offset();
        self.scroll.set_offset(point(now.x, now.y + px(dy * AUTO_SPEED)));
    }

    pub fn page_at(&self, at: Point<Pixels>) -> Option<(usize, (f32, f32))> {
        let laid = self.laid_out();
        let offset = self.scroll.offset();
        let x = f32::from(at.x - self.room.origin.x - offset.x);
        let y = f32::from(at.y - self.room.origin.y - offset.y);
        let place = laid.placed.iter().find(|p| x >= p.x && x < p.x + p.w && y >= p.y && y < p.y + p.h)?;
        let local = ((x - place.x) / laid.scale, (y - place.y) / laid.scale);
        Some((place.page, from_view(local, self.sizes[place.page], self.rotate)))
    }

    /// Freezes `page`'s place in the window for a gesture.
    pub fn grip(&mut self, page: usize) {
        let (laid, offset) = (self.laid_out(), self.scroll.offset());
        self.grip = laid.placed.iter().find(|p| p.page == page).map(|place| {
            let origin = point(self.room.origin.x + offset.x + px(place.x), self.room.origin.y + offset.y + px(place.y));
            (page, origin, laid.scale)
        });
    }

    /// A window point on the gripped page, as pressed.
    pub fn held_at(&self, at: Point<Pixels>) -> Option<(usize, (f32, f32))> {
        let (page, origin, scale) = self.grip?;
        let local = (f32::from(at.x - origin.x) / scale, f32::from(at.y - origin.y) / scale);
        Some((page, from_view(local, self.sizes[page], self.rotate)))
    }

    /// Pages in view, and which; missing tiles asked.
    pub fn page_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> (AnyElement, Vec<usize>) {
        if self.measured == self.sizes.len()
            && self.room.size.width > px(0.0)
            && self.room.size.height > px(0.0)
            && let Some(reading) = self.restore_view.take()
        {
            self.restore_reading(reading, cx);
        }
        let sf = window.scale_factor();
        self.painted.clear();
        let (sunken, paper) = (cx.theme().colors.sunken, gpui::white());
        let laid = self.laid_out();
        if let Some((x, y)) = self.go_to.take() {
            self.scroll.set_offset(point(px(-x), px(-y)));
        }
        let (left, top) = (-f32::from(self.scroll.offset().x), -f32::from(self.scroll.offset().y));
        let showing = self.showing(sf);
        // Half a page past a jump's lead counts.
        let ahead = |p: &Placed| match self.mode {
            Mode::Horizontal => p.x + p.w > left + (GAP * 3.0).min(GAP + p.w / 2.0),
            _ => p.y + p.h > top + (GAP * 3.0).min(GAP * 2.0 + p.h / 2.0),
        };
        let room = (f32::from(self.room.size.width), f32::from(self.room.size.height));
        // Pages past the end never reach the edge.
        let ended = match self.mode {
            Mode::Horizontal => left + room.0 >= laid.size.0 - 0.5,
            _ => top + room.1 >= laid.size.1 - 0.5,
        };
        // The current page: first showing more than a sliver.
        if let Some(first) = showing.iter().map(|s| s.place).find(|p| ahead(p)) {
            let held = showing.iter().any(|s| s.place.page == self.current);
            let now = match self.mode {
                Mode::Single => self.current,
                // Either page of a pair in view may be current.
                Mode::Two | Mode::Book if held && pair(self.mode, first.page) == pair(self.mode, self.current) => self.current,
                _ if ended && showing.iter().any(|s| s.place.page == self.current && ahead(&s.place)) => self.current,
                _ => first.page,
            };
            if now != self.current {
                self.current = now;
                cx.emit(Reported);
            }
        }
        let missing = |screen: &[crate::backdrop::Showing]| -> Vec<(TileKey, [i32; 4])> {
            let keys = screen.iter().flat_map(|s| s.keys.iter().copied());
            keys.filter(|(key, _)| !self.tiles.contains_key(key) && !self.failed.contains(key)).collect()
        };
        let ahead = self.ahead(sf);

        let mut wanted = missing(&showing);
        if wanted.is_empty() {
            if let Some(since) = self.filling.take() {
                log::debug!("pdf: screen complete in {} ms", since.elapsed().as_millis());
            }
            // The screen first; then the next turn's.
            wanted = missing(&ahead);
        } else {
            self.filling.get_or_insert_with(std::time::Instant::now);
        }
        // Tiles of pages far off screen are let go: a long document stays light.
        {
            let keep: Vec<usize> = showing.iter().chain(ahead.iter()).map(|s| s.place.page).collect();
            let stale: Vec<TileKey> = self.tiles.keys().filter(|key| !keep.contains(&key.page)).cloned().collect();
            for key in stale {
                if let Some(image) = self.tiles.remove(&key) {
                    self.retired.push(image);
                }
            }
        }        self.lit.begin();
        let pages: Vec<(Placed, Vec<AnyElement>)> = showing
            .iter()
            .map(|s| {
                let (w, h) = (s.place.w, s.place.h);
                let pieces = self.pieces(s);
                let picked = self.picked_text(&s.place, &pieces, laid.scale, cx);
                let mut tiles: Vec<AnyElement> = pieces
                    .into_iter()
                    .map(|(image, at)| {
                        drawn_tile(image, s.place.page, cx.entity())
                            .absolute()
                            .left(px(at[0] * w))
                            .top(px(at[1] * h))
                            .w(px(at[2] * w))
                            .h(px(at[3] * h))
                            .into_any_element()
                    })
                    .collect();
                tiles.extend(picked);
                (s.place, tiles)
            })
            .collect();
        self.lit.end(&mut self.retired);
        self.settle(&showing, &ahead);
        let pages_shown: Vec<usize> = showing.iter().map(|s| s.place.page).collect();
        self.ask_layers(&pages_shown, cx);
        self.ask_notes(pages_shown.iter().copied(), cx);
        self.paint(wanted, cx);
        let pages: Vec<AnyElement> = pages
            .into_iter()
            .map(|(place, tiles)| {
                let mut marks = self.page_marks(&place, laid.scale, cx);
                marks.extend(self.edit_marks(&place, laid.scale, cx));
                marks.extend(self.region_marks(&place, laid.scale, cx));
                marks.extend(self.note_marks(&place, laid.scale, cx));
                div()
                    .absolute()
                    .left(px(place.x))
                    .top(px(place.y))
                    .w(px(place.w))
                    .h(px(place.h))
                    .bg(paper)
                    .children(tiles)
                    .children(marks)
                    .into_any_element()
            })
            .collect();
        let this = cx.entity();
        let (down, moved, up, wheeled) = (this.clone(), this.clone(), this.clone(), this.clone());
        let (right, middle) = (this.clone(), this.clone());
        // Text takes an I-beam; blank paper an open hand, closed while held.
        let cursor = match self.tool {
            _ if self.grab.is_some_and(|grab| !grab.auto) => CursorStyle::ClosedHand,
            crate::content::Tool::Read if self.over_text => CursorStyle::IBeam,
            crate::content::Tool::Read => CursorStyle::OpenHand,
            _ => CursorStyle::Arrow,
        };
        let pages = div()
            .id("pdf-pages")
            .cursor(cursor)
            .size_full()
            .overflow_scroll()
            .track_scroll(&self.scroll)
            .bg(sunken)
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                down.update(cx, |view, cx| {
                    window.focus(&view.focus, cx);
                    view.let_go();
                    let over = view.tool.selects() && view.over_text(event.position);
                    let note = view.page_at(event.position).filter(|at| view.over_note(*at));
                    // Until a page's text is read a press picks, as it always did.
                    let unread = view.page_at(event.position).is_some_and(|(page, _)| !view.text.contains_key(&page));
                    let text_tool = view.tool.selects() && view.tool != crate::content::Tool::Read;
                    match view.tool {
                        // A text tool picks wherever the press lands.
                        _ if text_tool => view.select_from(event.position, cx),
                        // Reading: text is picked, a note clicked, blank paper taken by the hand.
                        crate::content::Tool::Read if over || unread => view.select_from(event.position, cx),
                        crate::content::Tool::Read if note.is_some() => {
                            let at = note.expect("just tested");
                            view.click(at, cx);
                            // The same press can carry the note: the panel opens either way.
                            if let Some(crate::content::Aim::Note(crate::annotate::Pick::Annot { page, id })) = view.aim {
                                if page == at.0 {
                                    let (x, y) = at.1;
                                    view.note_drag = Some((page, id, (x, y), (x, y)));
                                }
                            }
                        }
                        crate::content::Tool::Read => {
                            view.grab_at(event.position, false);
                            cx.notify();
                        }
                        // Editing moves objects and text.
                        tool if tool.edits() => view.press(event.position, !event.modifiers.alt, cx),
                        // Every other tool draws.
                        _ => view.sketch_from(event.position, cx),
                    }
                })
            })
            .on_mouse_down(MouseButton::Middle, move |event, window, cx| {
                middle.update(cx, |view, cx| {
                    view.grab_at(event.position, true);
                    cx.notify();
                    cx.spawn_in(window, async move |view, cx| loop {
                        cx.background_executor().timer(AUTO_TICK).await;
                        match view.update_in(cx, |view, window, cx| {
                            if view.grab.is_none() {
                                return false;
                            }
                            view.auto_scroll(window);
                            cx.notify();
                            true
                        }) {
                            Ok(true) => {}
                            Ok(false) => break,
                            Err(error) => break log::info!("pdf: the auto scroll ended: {error}"),
                        }
                    })
                    .detach();
                })
            })
            .on_mouse_move(move |event, _, cx| {
                moved.update(cx, |view, cx| {
                    if view.grab.is_some_and(|grab| !grab.auto) {
                        return view.drag_page(event.position);
                    }
                    if let Some((held, id, from, _)) = view.note_drag {
                        if event.dragging() {
                            if let Some((page, now)) = view.page_at(event.position) {
                                if page == held {
                                    view.note_drag = Some((held, id, from, now));
                                    cx.notify();
                                }
                            }
                            return;
                        }
                        view.note_drag = None;
                    }
                    if event.dragging() {
                        return match view.tool {
                            _ if view.picking => view.select_to(event.position, cx),
                            tool if tool.selects() => view.select_to(event.position, cx),
                            tool if tool.edits() => view.drag_to(event.position, cx),
                            _ => view.sketch_to(event.position, cx),
                        };
                    }
                    // The pointer's shape follows what it is over.
                    let over = view.over_text(event.position);
                    if over != view.over_text {
                        view.over_text = over;
                        cx.notify();
                    }
                })
            })
            .on_mouse_down(MouseButton::Right, move |event, _, cx| right.update(cx, |view, cx| view.point_menu(event.position, cx)))
            .on_mouse_up(MouseButton::Left, move |event, _, cx| {
                up.update(cx, |view, cx| {
                    if let Some((page, id, from, now)) = view.note_drag.take() {
                        let (dx, dy) = (now.0 - from.0, now.1 - from.1);
                        if dx.abs() + dy.abs() > 2.0 {
                            view.edit(
                                "pdf.doing.move_note",
                                move |w, doc| {
                                    w.change_annot(
                                        doc,
                                        page,
                                        id,
                                        &ely_pdf_engine::AnnotChange { dx: Some(dx), dy: Some(dy), ..Default::default() },
                                    )
                                },
                                cx,
                            );
                            return;
                        }
                    }
                    if view.grab.is_some() {
                        return view.let_go();
                    }
                    if view.picking {
                        return view.finish_pick(cx);
                    }
                    match view.tool {
                        tool if tool.selects() => view.finish_select(event.position, cx),
                        tool if tool.edits() => view.release(cx),
                        _ => view.sketch_end(cx),
                    }
                })
            })
            .on_scroll(cx.listener(|view, _, _, cx| {
                view.forget_place();
                cx.notify();
            }))
            .child(div().relative().w(px(laid.size.0)).h(px(laid.size.1)).children(pages));
        // Measures the view itself, which does not scroll.
        let measure = canvas(
            move |bounds, _, cx| {
                this.update(cx, |view, cx| {
                    if view.room != bounds {
                        view.resize_reading(bounds, cx);
                    }
                })
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let zoom = ely_ui::wheel::zoom_layer(move |event, _, cx| {
            wheeled.update(cx, |view, cx| view.wheel_zoom(event, cx))
        });
        let bars = crate::bars::bars(&cx.entity());
        let view = div()
            .relative()
            .size_full()
            .child(pages)
            .child(measure)
            .child(zoom)
            .child(crate::flip::edge_layer(cx.entity()))
            .children(bars)
            .children(self.annot_menu(cx))
            .into_any_element();
        (view, pages_shown)
    }

    /// Asks for the first missing tile, one at a time.
    fn paint(&mut self, wanted: Vec<(TileKey, [i32; 4])>, cx: &mut Context<Self>) {
        let Some((key, rect)) = wanted.first().copied() else {
            return;
        };
        if self.painting {
            return;
        }
        self.painting = true;
        let (doc, scale, version) = (self.doc, key.scale as f32 / 1000.0, self.version);
        self.off(
            move |worker| worker.render(doc, key.page, (scale, key.rotate), rect),
            move |view, painted, cx| {
                view.painting = false;
                if view.version != version {
                    log::info!("pdf: a tile from before an edit is dropped");
                    return cx.notify();
                }
                let painted = painted.map(|tile| {
                    if tile.damaged {
                        view.found_damage(cx);
                    }
                    tile.bgra
                });
                match painted.map(|bgra| picture((rect[2] as u32, rect[3] as u32), bgra)) {
                    Ok(Some(image)) => {
                        log::debug!("pdf: a tile of page {} came", key.page);
                        if let Some(old) = view.tiles.insert(key, image) {
                            view.retired.push(old);
                        }
                    }
                    Ok(None) => log::error!("pdf: a tile came back the wrong size"),
                    Err(error) if ely_pdf_engine::is_stale(&error) => log::info!("pdf: a tile from before an edit is dropped"),
                    Err(error) => {
                        // A failed tile is not asked again; once said.
                        let first = view.failed.is_empty();
                        view.failed.insert(key);
                        if first {
                            view.fail("pdf.doing.page", &error, cx);
                        }
                    }
                }
                cx.notify();
            },
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turning_and_back_lands_on_the_same_point() {
        let size = (612.0, 792.0);
        for rotate in [0, 90, 180, 270, -90] {
            let point = (100.0, 50.0);
            let there = to_view(point, size, rotate);
            assert_eq!(from_view(there, size, rotate), point, "{rotate}");
        }
        assert_eq!(to_view((0.0, 0.0), size, 90), (792.0, 0.0), "the top left goes to the right");
        assert_eq!(rect_on([0.0, 0.0, 10.0, 20.0], size, 90, 2.0), (1544.0, 0.0, 40.0, 20.0));
    }

    #[test]
    fn a_view_edge_on_a_tile_edge_takes_no_tile_beyond() {
        assert_eq!(span(0.0, 512.0, 1.0, 2000), 0..=0);
        assert_eq!(span(256.0, 1024.0, 2.0, 4000), 1..=3);
        assert_eq!(span(0.0, 9000.0, 1.0, 2000), 0..=3, "the page ends first");
    }
}

