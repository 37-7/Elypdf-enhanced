//! Page numbers and watermarks: asked, then drawn over the pages (PDF-09, PDF-10).

use ely_gpui_component::{
    buttons::{Button, ButtonVariant},
    data_display::DescriptionList,
    forms::{Checkbox, Choice, ColorPalette, Input, NumberInput, Select, TextInput},
    overlays::Dialog as Card,
    theme::{ControlSize, TextSize, ActiveTheme as _},
};
use ely_office::{Closing as _, Tabs as _};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, Hsla, IntoElement, ParentElement as _, RenderImage,
    SharedString, Styled as _, Window, div, img, px, rgb,
};
use std::sync::Arc;
use serde_json::{Map, Value, json};

use crate::viewer::Viewer;

/// What the viewer is asking about.
pub enum Overlay {
    /// Page numbers: which pages, and how they read.
    Numbers {
        tab: u64,
        pages: Option<Vec<usize>>,
        start: usize,
        format: String,
        place: String,
        size: f32,
        rgb: u32,
        margin: f32,
        skip_first: bool,
        prefix: Entity<TextInput>,
        suffix: Entity<TextInput>,
    },
    /// A text watermark over the pages.
    Mark {
        tab: u64,
        pages: Option<Vec<usize>>,
        text: Entity<TextInput>,
        size: f32,
        rgb: u32,
        alpha: f32,
        angle: f32,
        /// The page the preview shows.
        page: usize,
        /// Its picture, as the reader sees it.
        preview: Option<Arc<RenderImage>>,
    },
    /// Taking watermarks off: what was found, and what is chosen.
    Remove {
        tab: u64,
        /// Still looking.
        scanning: bool,
        /// What the document holds; none until the scan lands.
        found: Option<ely_pdf_engine::Watermarks>,
        annots: bool,
        layers: bool,
        ours: bool,
        /// One choice a repeated object.
        repeat: Vec<bool>,
        /// One picture a repeated object, cut from its first page.
        pictures: Vec<Option<Arc<RenderImage>>>,
    },
}

/// The places a number can sit.
const PLACES: [(&str, &str); 6] = [
    ("footer-center", "pdf.number.footer_center"),
    ("footer-left", "pdf.number.footer_left"),
    ("footer-right", "pdf.number.footer_right"),
    ("header-center", "pdf.number.header_center"),
    ("header-left", "pdf.number.header_left"),
    ("header-right", "pdf.number.header_right"),
];

/// The ways a number can read.
const FORMATS: [(&str, &str); 5] = [
    ("arabic", "pdf.number.arabic"),
    ("roman", "pdf.number.roman"),
    ("roman-lower", "pdf.number.roman_lower"),
    ("alpha", "pdf.number.alpha"),
    ("alpha-lower", "pdf.number.alpha_lower"),
];

/// Pages as the reader counts them, runs folded: 1-3, 7, 9-12.
fn pages_of(pages: impl Iterator<Item = usize>) -> String {
    let mut list: Vec<usize> = pages.map(|page| page + 1).collect();
    list.sort_unstable();
    list.dedup();
    let mut out = String::new();
    let mut at = 0;
    while at < list.len() {
        let mut end = at;
        while end + 1 < list.len() && list[end + 1] == list[end] + 1 {
            end += 1;
        }
        if !out.is_empty() {
            out.push_str(", ");
        }
        if end > at {
            out.push_str(&format!("{}-{}", list[at], list[end]));
        } else {
            out.push_str(&list[at].to_string());
        }
        at = end + 1;
    }
    out
}

impl Viewer {
    /// Asks how the page numbers should read.
    pub fn ask_numbers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(tab), Some(view)) = (self.core.active(), self.active_view()) else {
            return self.no_document(cx);
        };
        let picked: Vec<usize> = view.read(cx).picked.iter().copied().collect();
        let pages = (!picked.is_empty()).then_some(picked);
        let prefix = cx.new(|cx| TextInput::new(window, cx));
        let suffix = cx.new(|cx| TextInput::new(window, cx));
        self.overlay = Some(Overlay::Numbers {
            tab,
            pages,
            start: 1,
            format: "arabic".into(),
            place: "footer-center".into(),
            size: 10.0,
            rgb: 0,
            margin: 36.0,
            skip_first: false,
            prefix,
            suffix,
        });
        cx.notify();
    }

    /// Asks what the watermark should say and look like.
    pub fn ask_mark(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(tab), Some(view)) = (self.core.active(), self.active_view()) else {
            return self.no_document(cx);
        };
        let picked: Vec<usize> = view.read(cx).picked.iter().copied().collect();
        let pages = (!picked.is_empty()).then_some(picked);
        let text = cx.new(|cx| TextInput::new(window, cx));
        self.overlay = Some(Overlay::Mark {
            tab,
            pages,
            text,
            size: 48.0,
            rgb: 0x808080,
            alpha: 0.3,
            angle: 45.0,
            page: view.read(cx).current,
            preview: None,
        });
        cx.notify();
        self.show_mark_page(cx);
    }

    /// Draws the page the watermark dialog previews.
    fn show_mark_page(&mut self, cx: &mut Context<Self>) {
        let (tab, page) = match self.overlay.as_ref() {
            Some(Overlay::Mark { tab, page, .. }) => (*tab, *page),
            _ => return,
        };
        let Some(view) = self.tab(tab).map(|tab| tab.view.clone()) else {
            return;
        };
        let (doc, rotate, size) = {
            let read = view.read(cx);
            (read.doc, read.rotate, read.sizes.get(page).copied().unwrap_or((612.0, 792.0)))
        };
        let now = crate::layout::turned(size, rotate);
        let scale = 240.0 / now.0.max(1.0);
        let tile = [0, 0, (now.0 * scale).ceil() as i32, (now.1 * scale).ceil() as i32];
        let host = cx.weak_entity();
        view.update(cx, |view, cx| {
            view.off(
                move |worker| worker.render(doc, page, (scale, rotate), tile),
                move |_, painted, cx| {
                    let image = painted.ok().and_then(|drawn| crate::pages::picture((tile[2] as u32, tile[3] as u32), drawn.bgra));
                    let _ = host.update(cx, |viewer, cx| {
                        if let Some(Overlay::Mark { preview, page: shown, .. }) = viewer.overlay.as_mut() {
                            if *shown == page {
                                *preview = image;
                            }
                        }
                        cx.notify();
                    });
                },
                cx,
            );
        });
    }

    /// Asks what to take off, after looking at what is there.
    pub fn ask_remove(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.core.active() else {
            return self.no_document(cx);
        };
        self.overlay = Some(Overlay::Remove { tab, scanning: true, found: None, annots: true, layers: true, ours: true, repeat: Vec::new(), pictures: Vec::new() });
        cx.notify();
        self.scan_watermarks(cx);
    }

    /// Reads what the document holds that looks like a watermark, off the
    /// window: a large file must not hold the dialog still.
    fn scan_watermarks(&mut self, cx: &mut Context<Self>) {
        let Some(Overlay::Remove { tab, scanning, found, .. }) = self.overlay.as_mut() else {
            return;
        };
        if !*scanning || found.is_some() {
            return;
        }
        let tab = *tab;
        let Some(view) = self.tab(tab).map(|tab| tab.view.clone()) else {
            return;
        };
        let host = cx.weak_entity();
        view.update(cx, |view, cx| {
            let doc = view.doc;
            view.off(
                move |worker| worker.watermark_scan(doc),
                move |_, done, cx| {
                    let _ = host.update(cx, |viewer, cx| {
                        if let Some(Overlay::Remove { scanning, found, repeat, pictures, .. }) = viewer.overlay.as_mut() {
                            *scanning = false;
                            match done {
                                Ok(list) => {
                                    crate::logs::note(&format!(
                                        "watermarks: {} annotations, {} layers, {} ours, {} repeated",
                                        list.annots.len(),
                                        list.layers.len(),
                                        list.ours.len(),
                                        list.repeat.len()
                                    ));
                                    *repeat = vec![true; list.repeat.len()];
                                    *pictures = vec![None; list.repeat.len()];
                                    *found = Some(list);
                                }
                                Err(error) => crate::logs::note(&format!("watermarks: the scan failed ({:?})", error.kind())),
                            }
                        }
                        cx.notify();
                    });
                },
                cx,
            );
        });
        self.render_repeats(cx);
    }

    /// Cuts a picture of each repeated object from its first page, so the
    /// reader can see what is about to go.
    fn render_repeats(&mut self, cx: &mut Context<Self>) {
        let (tab, list) = match self.overlay.as_ref() {
            Some(Overlay::Remove { tab, found: Some(list), .. }) => (*tab, list.repeat.clone()),
            _ => return,
        };
        let Some(view) = self.tab(tab).map(|tab| tab.view.clone()) else {
            return;
        };
        for (at, one) in list.into_iter().enumerate() {
            let page = one.pages.first().copied().unwrap_or(0);
            let rect = one.rect;
            let doc = view.read(cx).doc;
            let w = (rect[2] - rect[0]).abs().max(1.0);
            let h = (rect[3] - rect[1]).abs().max(1.0);
            let scale = (160.0 / w).min(160.0 / h).clamp(0.05, 4.0);
            let tile = [
                (rect[0] * scale).floor() as i32,
                (rect[1] * scale).floor() as i32,
                (w * scale).ceil() as i32,
                (h * scale).ceil() as i32,
            ];
            let host = cx.weak_entity();
            view.update(cx, |view, cx| {
                view.off(
                    move |worker| worker.render(doc, page, (scale, 0), tile),
                    move |_, painted, cx| {
                        let image = painted.ok().and_then(|drawn| {
                            crate::pages::picture((tile[2].max(1) as u32, tile[3].max(1) as u32), drawn.bgra)
                        });
                        let _ = host.update(cx, |viewer, cx| {
                            if let Some(Overlay::Remove { pictures, .. }) = viewer.overlay.as_mut() {
                                if let Some(slot) = pictures.get_mut(at) {
                                    *slot = image;
                                }
                            }
                            cx.notify();
                        });
                    },
                    cx,
                );
            });
        }
    }

    /// Draws what the dialog asked for, in one step each.
    fn go_overlay(&mut self, cx: &mut Context<Self>) {
        // A watermark with no words has nothing to draw.
        if let Some(Overlay::Mark { text, .. }) = &self.overlay {
            if text.read(cx).text().is_empty() {
                let said = Self::text(cx, "pdf.mark.need_text", &[]);
                return self.toast(said, ely_gpui_component::primitives::Severity::Warning, cx);
            }
        }
        let Some(overlay) = self.overlay.take() else {
            return;
        };
        cx.notify();
        let (tab, what, spec) = match overlay {
            Overlay::Numbers { tab, pages, start, format, place, size, rgb, margin, skip_first, prefix, suffix } => {
                let mut spec = Map::new();
                if let Some(pages) = pages {
                    spec.insert("pages".into(), json!(pages));
                }
                spec.insert("start".into(), json!(start));
                spec.insert("format".into(), json!(format));
                spec.insert("place".into(), json!(place));
                spec.insert("size".into(), json!(size));
                spec.insert("rgb".into(), json!(rgb));
                spec.insert("margin".into(), json!(margin));
                spec.insert("skip_first".into(), json!(skip_first));
                spec.insert("prefix".into(), json!(prefix.read(cx).text().to_string()));
                spec.insert("suffix".into(), json!(suffix.read(cx).text().to_string()));
                (tab, "pdf.doing.page_numbers", Value::Object(spec))
            }
            Overlay::Mark { tab, pages, text, size, rgb, alpha, angle, .. } => {
                let mut spec = Map::new();
                if let Some(pages) = pages {
                    spec.insert("pages".into(), json!(pages));
                }
                spec.insert("text".into(), json!(text.read(cx).text().to_string()));
                spec.insert("size".into(), json!(size));
                spec.insert("rgb".into(), json!(rgb));
                spec.insert("alpha".into(), json!(alpha));
                spec.insert("angle".into(), json!(angle));
                (tab, "pdf.doing.watermark", Value::Object(spec))
            }
            Overlay::Remove { tab, annots, layers, ours, repeat, found, .. } => {
                let mut spec = Map::new();
                spec.insert("annots".into(), json!(annots));
                spec.insert("layers".into(), json!(layers));
                spec.insert("ours".into(), json!(ours));
                let chosen: Vec<u64> = found
                    .map(|list| list.repeat.iter().zip(repeat.iter()).filter(|(_, on)| **on).map(|(one, _)| one.obj).collect())
                    .unwrap_or_default();
                spec.insert("repeat".into(), json!(chosen));
                (tab, "pdf.doing.remove_watermarks", Value::Object(spec))
            }
        };
        let Some(view) = self.tab(tab).map(|tab| tab.view.clone()) else {
            return;
        };
        let spec = spec.to_string();
        let host = cx.weak_entity();
        view.update(cx, |view, cx| {
            let op = move |worker: &mut ely_pdf_engine::Worker, doc: ely_pdf_engine::Doc| match what {
                "pdf.doing.page_numbers" => worker.page_numbers(doc, &spec),
                "pdf.doing.watermark" => worker.watermark(doc, &spec),
                _ => worker.remove_watermarks(doc, &spec),
            };
            // Say so when it lands: a removal that changed nothing is silent.
            view.edit_then(what, op, move |_, done, cx| {
                if done.is_err() {
                    return;
                }
                let _ = host.update(cx, |viewer, cx| {
                    let text = Viewer::text(cx, "pdf.overlay.done", &[]);
                    viewer.toast(text, ely_gpui_component::primitives::Severity::Info, cx);
                });
            }, cx);
        });
    }

    /// The open dialog of page numbers or watermarks, if any.
    pub fn overlay_element(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let this = cx.entity();
        let label = |key: &str| Self::text(cx, key, &[]);
        let dismiss = {
            let this = this.clone();
            move |_: &mut Window, cx: &mut App| {
                this.update(cx, |viewer, cx| {
                    viewer.overlay = None;
                    cx.notify();
                })
            }
        };
        let swatches = ely_office::panel::COLORS.map(|color| (format!("#{color:06X}"), Hsla::from(rgb(color))));
        let card = match self.overlay.as_ref()? {
            Overlay::Numbers { start, format, place, size, rgb: tint, margin, skip_first, prefix, suffix, .. } => {
                let changed = this.clone();
                let places: Vec<Choice> = PLACES.iter().map(|(value, key)| Choice::new(*value, label(key))).collect();
                let where_ = Select::new("pdf-number-place", places)
                    .selected(SharedString::from(place.clone()))
                    .label(label("pdf.number.place"))
                    .on_change({
                        let changed = changed.clone();
                        move |value, _, cx| changed.update(cx, |viewer, cx| {
                            if let Some(Overlay::Numbers { place, .. }) = viewer.overlay.as_mut() {
                                *place = value.to_string();
                            }
                            cx.notify();
                        })
                    });
                let formats: Vec<Choice> = FORMATS.iter().map(|(value, key)| Choice::new(*value, label(key))).collect();
                let how = Select::new("pdf-number-format", formats)
                    .selected(SharedString::from(format.clone()))
                    .label(label("pdf.number.format"))
                    .on_change({
                        let changed = changed.clone();
                        move |value, _, cx| changed.update(cx, |viewer, cx| {
                            if let Some(Overlay::Numbers { format, .. }) = viewer.overlay.as_mut() {
                                *format = value.to_string();
                            }
                            cx.notify();
                        })
                    });
                let from = NumberInput::new("pdf-number-start", *start as f64)
                    .range(0.0, 100_000.0)
                    .label(label("pdf.number.start"))
                    .on_change({
                        let changed = changed.clone();
                        move |value, _, cx| changed.update(cx, |viewer, _| {
                            if let Some(Overlay::Numbers { start, .. }) = viewer.overlay.as_mut() {
                                *start = value.round().max(0.0) as usize;
                            }
                        })
                    });
                let sized = NumberInput::new("pdf-number-size", f64::from(*size))
                    .range(4.0, 200.0)
                    .label(label("pdf.number.size"))
                    .on_change({
                        let changed = changed.clone();
                        move |value, _, cx| changed.update(cx, |viewer, _| {
                            if let Some(Overlay::Numbers { size, .. }) = viewer.overlay.as_mut() {
                                *size = value as f32;
                            }
                        })
                    });
                let gap = NumberInput::new("pdf-number-margin", f64::from(*margin))
                    .range(0.0, 400.0)
                    .suffix("pt")
                    .label(label("pdf.number.margin"))
                    .on_change({
                        let changed = changed.clone();
                        move |value, _, cx| changed.update(cx, |viewer, _| {
                            if let Some(Overlay::Numbers { margin, .. }) = viewer.overlay.as_mut() {
                                *margin = value as f32;
                            }
                        })
                    });
                let painted = this.clone();
                let own = swatches.clone();
                let mut color = ColorPalette::new("pdf-number-color", swatches.clone()).columns(5).on_change(move |color, _, cx| {
                    let at = own.iter().position(|(_, swatch)| *swatch == color).expect("the palette hands back its own colors");
                    painted.update(cx, |viewer, cx| {
                        if let Some(Overlay::Numbers { rgb, .. }) = viewer.overlay.as_mut() {
                            *rgb = ely_office::panel::COLORS[at];
                        }
                        cx.notify();
                    })
                });
                if ely_office::panel::COLORS.contains(tint) {
                    color = color.selected(rgb(*tint));
                }
                let skip = Checkbox::new("pdf-number-skip", *skip_first)
                    .label(label("pdf.number.skip_first"))
                    .on_change({
                        let changed = changed.clone();
                        move |on, _, cx| changed.update(cx, |viewer, _| {
                            if let Some(Overlay::Numbers { skip_first, .. }) = viewer.overlay.as_mut() {
                                *skip_first = on;
                            }
                        })
                    });
                let rows = DescriptionList::new()
                    .item(label("pdf.number.place"), where_)
                    .item(label("pdf.number.format"), how)
                    .item(label("pdf.number.start"), from)
                    .item(label("pdf.number.size"), sized)
                    .item(label("pdf.number.margin"), gap)
                    .item(label("pdf.text.color"), color)
                    .item(label("pdf.number.prefix"), Input::new(prefix))
                    .item(label("pdf.number.suffix"), Input::new(suffix));
                let go = label("pdf.number.go");
                Card::new("pdf-numbers", label("pdf.number.title"), dismiss)
                    .child(div().flex().flex_col().gap_3().child(rows).child(skip))
                    .action(ely_office::cancel(cx))
                    .action(move |_| {
                        Button::new("pdf-numbers-go", go)
                            .variant(ButtonVariant::Primary)
                            .on_click(move |_, _, cx| this.update(cx, |viewer, cx| viewer.go_overlay(cx)))
                    })
            }
            Overlay::Mark { text, size, rgb: tint, alpha, angle, preview, .. } => {
                let sized = NumberInput::new("pdf-mark-size", f64::from(*size))
                    .range(6.0, 400.0)
                    .label(label("pdf.mark.size"))
                    .on_change({
                        let changed = this.clone();
                        move |value, _, cx| changed.update(cx, |viewer, _| {
                            if let Some(Overlay::Mark { size, .. }) = viewer.overlay.as_mut() {
                                *size = value as f32;
                            }
                        })
                    });
                let turned = NumberInput::new("pdf-mark-angle", f64::from(*angle))
                    .range(-180.0, 180.0)
                    .suffix("掳")
                    .label(label("pdf.mark.angle"))
                    .on_change({
                        let changed = this.clone();
                        move |value, _, cx| changed.update(cx, |viewer, _| {
                            if let Some(Overlay::Mark { angle, .. }) = viewer.overlay.as_mut() {
                                *angle = value as f32;
                            }
                        })
                    });
                let faded = NumberInput::new("pdf-mark-alpha", f64::from(*alpha) * 100.0)
                    .range(1.0, 100.0)
                    .suffix("%")
                    .label(label("pdf.mark.alpha"))
                    .on_change({
                        let changed = this.clone();
                        move |value, _, cx| changed.update(cx, |viewer, _| {
                            if let Some(Overlay::Mark { alpha, .. }) = viewer.overlay.as_mut() {
                                *alpha = (value / 100.0) as f32;
                            }
                        })
                    });
                let painted = this.clone();
                let own = swatches.clone();
                let mut color = ColorPalette::new("pdf-mark-color", swatches.clone()).columns(5).on_change(move |color, _, cx| {
                    let at = own.iter().position(|(_, swatch)| *swatch == color).expect("the palette hands back its own colors");
                    painted.update(cx, |viewer, cx| {
                        if let Some(Overlay::Mark { rgb, .. }) = viewer.overlay.as_mut() {
                            *rgb = ely_office::panel::COLORS[at];
                        }
                        cx.notify();
                    })
                });
                if ely_office::panel::COLORS.contains(tint) {
                    color = color.selected(rgb(*tint));
                }
                let rows = DescriptionList::new()
                    .item(label("pdf.mark.text"), Input::new(text))
                    .item(label("pdf.mark.size"), sized)
                    .item(label("pdf.mark.angle"), turned)
                    .item(label("pdf.mark.alpha"), faded)
                    .item(label("pdf.text.color"), color);
                let go = label("pdf.mark.go");
                let mut top = div().flex().gap_3().items_start();
                if let Some(picture) = preview.clone() {
                    top = top.child(div().flex_none().child(img(picture).max_w(px(260.0))));
                }
                Card::new("pdf-mark", label("pdf.mark.wm_title"), dismiss)
                    .child(top.child(div().flex_1().min_w_0().child(rows)))
                    .action(ely_office::cancel(cx))
                    .action(move |_| {
                        Button::new("pdf-mark-go", go)
                            .variant(ButtonVariant::Primary)
                            .on_click(move |_, _, cx| this.update(cx, |viewer, cx| viewer.go_overlay(cx)))
                    })
            }
            Overlay::Remove { scanning, found, annots, layers, ours, repeat, pictures, .. } => {
                let mut rows = div().flex().flex_col().gap_2();
                match found {
                    None => rows = rows.child(div().text_size(cx.theme().text_size(TextSize::Sm)).text_color(cx.theme().colors.fg_muted).child(label(if *scanning { "pdf.mark.scan" } else { "pdf.mark.none_found" }))),
                    Some(list) => {
                        if list.annots.is_empty() && list.layers.is_empty() && list.ours.is_empty() && list.repeat.is_empty() {
                            rows = rows.child(div().text_size(cx.theme().text_size(TextSize::Sm)).text_color(cx.theme().colors.fg_muted).child(label("pdf.mark.none_found")));
                        }
                        if !list.annots.is_empty() {
                            let pages = pages_of(list.annots.iter().map(|(page, ..)| *page));
                            let text = Viewer::text(cx, "pdf.mark.annots", &[("count", &list.annots.len().to_string()), ("pages", &pages)]);
                            let changed = this.clone();
                            rows = rows.child(Checkbox::new("pdf-remove-annots", *annots).label(text).on_change(move |on, _, cx| {
                                changed.update(cx, |viewer, _| {
                                    if let Some(Overlay::Remove { annots, .. }) = viewer.overlay.as_mut() {
                                        *annots = on;
                                    }
                                })
                            }));
                        }
                        if !list.layers.is_empty() {
                            let text = Viewer::text(cx, "pdf.mark.layers", &[("names", &list.layers.join(", "))]);
                            let changed = this.clone();
                            rows = rows.child(Checkbox::new("pdf-remove-layers", *layers).label(text).on_change(move |on, _, cx| {
                                changed.update(cx, |viewer, _| {
                                    if let Some(Overlay::Remove { layers, .. }) = viewer.overlay.as_mut() {
                                        *layers = on;
                                    }
                                })
                            }));
                        }
                        if !list.ours.is_empty() {
                            let pages = pages_of(list.ours.iter().copied());
                            let text = Viewer::text(cx, "pdf.mark.ours", &[("pages", &pages)]);
                            let changed = this.clone();
                            rows = rows.child(Checkbox::new("pdf-remove-ours", *ours).label(text).on_change(move |on, _, cx| {
                                changed.update(cx, |viewer, _| {
                                    if let Some(Overlay::Remove { ours, .. }) = viewer.overlay.as_mut() {
                                        *ours = on;
                                    }
                                })
                            }));
                        }
                        // One choice a repeated object, so the wrong one can be left.
                        for (at, one) in list.repeat.iter().enumerate() {
                            let kind = Viewer::text(cx, if one.form { "pdf.mark.kind_form" } else { "pdf.mark.kind_image" }, &[]);
                            let text = Viewer::text(cx, "pdf.mark.repeat", &[("kind", &kind), ("pages", &pages_of(one.pages.iter().copied()))]);
                            let changed = this.clone();
                            let on = repeat.get(at).copied().unwrap_or(true);
                            let boxed = Checkbox::new(SharedString::from(format!("pdf-remove-repeat-{at}")), on).label(text).on_change(move |on, _, cx| {
                                changed.update(cx, |viewer, _| {
                                    if let Some(Overlay::Remove { repeat, .. }) = viewer.overlay.as_mut() {
                                        if let Some(slot) = repeat.get_mut(at) {
                                            *slot = on;
                                        }
                                    }
                                })
                            });
                            // What it looks like, cut from its first page.
                            let mut row = div().flex().items_center().gap_2().child(boxed);
                            if let Some(picture) = pictures.get(at).and_then(|slot| slot.clone()) {
                                row = row.child(div().flex_none().child(img(picture).max_w(px(120.0)).max_h(px(120.0))));
                            }
                            rows = rows.child(row);
                        }
                    }
                }
                let go = label("pdf.mark.remove_go");
                Card::new("pdf-remove-mark", label("pdf.mark.remove_title"), dismiss)
                    .detail(label("pdf.mark.remove_detail"))
                    .child(rows)
                    .action(ely_office::cancel(cx))
                    .action(move |_| {
                        Button::new("pdf-remove-mark-go", go)
                            .variant(ButtonVariant::Danger)
                            .size(ControlSize::Sm)
                            .on_click(move |_, _, cx| this.update(cx, |viewer, cx| viewer.go_overlay(cx)))
                    })
            }
        };
        Some(card.into_any_element())
    }
}

