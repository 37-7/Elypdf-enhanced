//! Crop, insert, extract and split (PDF-02).

use std::{
    io::{self, Write as _},
    path::{Path, PathBuf},
    sync::Arc,
};

use ely_gpui_component::{
    buttons::{Button, ButtonVariant, SegmentedControl},
    data_display::DescriptionList,
    forms::{Checkbox, Choice, NumberInput, Select},
    overlays::Dialog as Card,
    primitives::Severity,
    theme::{ActiveTheme as _, ControlSize},
};
use ely_office::{Closing as _, Opening as _, Saving as _, Tabs as _, in_window};
use gpui::{
    AnyElement, App, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, RenderImage, SharedString,
    Styled as _, TaskExt as _, Window, div, img, prelude::FluentBuilder as _, px,
};

use crate::viewer::Viewer;

/// Points in a millimetre.
const MM: f32 = 72.0 / 25.4;
/// The crop preview's width in pixels.
const PREVIEW: f32 = 240.0;

/// The viewer's own dialogs.
pub enum Ask {
    /// Pages to crop, margins in mm: top, right, bottom, left.
    Crop {
        tab: u64,
        scope: Scope,
        from: usize,
        to: usize,
        which: Which,
        margins: [f32; 4],
        /// The page the preview shows.
        shown: usize,
        /// How many pages the scope covers; kept, so the dialog need not
        /// read the viewer while it draws itself.
        count: usize,
        /// The previewed page's size as seen, and its picture.
        seen: (f32, f32),
        picture: Option<Arc<RenderImage>>,
        /// The side being dragged, where it began and the margin it had.
        drag: Option<(usize, gpui::Point<gpui::Pixels>, f32)>,
    },
    /// Pages in each file.
    Split { tab: u64, every: usize },
    /// Pages to turn, and which way.
    Rotate { tab: u64, by: i32, scope: Scope, from: usize, to: usize, which: Which },
    /// Pages to insert around page `at`: blank ones, or a file's.
    Insert { tab: u64, at: usize, before: bool, count: usize, file: bool },
    /// Pages to print, on which paper.
    Print { tab: u64, scope: Scope, from: usize, to: usize, which: Which, paper: ely_platform::print::Paper },
    /// Pages to extract, and whether they go afterwards.
    Extract { tab: u64, scope: Scope, from: usize, to: usize, which: Which, remove: bool },
}

/// The last choice of "delete after extracting".
static EXTRACT_REMOVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn remembered() -> bool {
    EXTRACT_REMOVE.load(std::sync::atomic::Ordering::Relaxed)
}

fn remember(on: bool) {
    EXTRACT_REMOVE.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// The pages a scope and a filter name, in order.
fn scoped_pages(view: &crate::view::PdfView, scope: Scope, from: usize, to: usize, which: Which) -> Vec<usize> {
    let last = view.sizes.len().saturating_sub(1);
    let (first, end) = match scope {
        Scope::All => (0, last),
        Scope::Current => {
            let at = view.picked.iter().next().copied().unwrap_or(view.current).min(last);
            (at, at)
        }
        Scope::Range => (from.min(last), to.min(last)),
    };
    let (first, end) = (first.min(end), first.max(end));
    // The engine wants them in order, without repeats.
    (first..=end)
        .filter(|page| match which {
            Which::All | Which::Both => true,
            Which::Even => (page + 1) % 2 == 0,
            Which::Odd => (page + 1) % 2 == 1,
            Which::Landscape => view.sizes[*page].0 > view.sizes[*page].1,
            Which::Portrait => view.sizes[*page].0 <= view.sizes[*page].1,
        })
        .collect()
}

/// Which pages an ask acts on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    All,
    Range,
    /// The page the reader is on, or picked.
    Current,
}

/// Which of the scoped pages it acts on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    All,
    Even,
    Odd,
    Landscape,
    Portrait,
    Both,
}

/// Files of `every` pages from `count`: (first, last) each.
pub fn parts(count: usize, every: usize) -> Vec<(usize, usize)> {
    (0..count).step_by(every.max(1)).map(|first| (first, (first + every).min(count) - 1)).collect()
}

/// Margins as seen through a view turned `rotate` degrees, unturned.
pub fn unturn(seen: [f32; 4], rotate: i32) -> [f32; 4] {
    let turns = (rotate.rem_euclid(360) / 90) as usize;
    std::array::from_fn(|side| seen[(side + turns) % 4])
}

/// A file name's stem.
fn stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

impl Viewer {
    pub fn ask_crop(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let (Some(tab), Some(view)) = (self.core.active(), self.active_view()) else {
            return self.no_document(cx);
        };
        let (current, last, picked, shown) = {
            let read = view.read(cx);
            let first = read.picked.iter().next().copied().unwrap_or(read.current);
            (read.current, read.sizes.len().saturating_sub(1), !read.picked.is_empty(), first)
        };
        let scope = if picked { Scope::Current } else { Scope::All };
        self.ask = Some(Ask::Crop {
            tab,
            scope,
            from: current,
            to: last,
            which: Which::All,
            margins: [0.0; 4],
            shown,
            count: 0,
            seen: (0.0, 0.0),
            picture: None,
            drag: None,
        });
        cx.notify();
        self.recount_crop(cx);
        self.show_crop_page(cx);
    }

    /// Counts the pages the crop dialog covers.
    fn recount_crop(&mut self, cx: &mut Context<Self>) {
        let (tab, scope, from, to, which) = match self.ask.as_ref() {
            Some(Ask::Crop { tab, scope, from, to, which, .. }) => (*tab, *scope, *from, *to, *which),
            _ => return,
        };
        let Some(view) = self.tab(tab).map(|tab| tab.view.clone()) else {
            return;
        };
        let counted = scoped_pages(&view.read(cx), scope, from, to, which).len();
        if let Some(Ask::Crop { count, .. }) = self.ask.as_mut() {
            *count = counted;
        }
    }

    /// Draws the page the crop dialog previews, as the reader sees it.
    fn show_crop_page(&mut self, cx: &mut Context<Self>) {
        let (tab, page) = match self.ask.as_ref() {
            Some(Ask::Crop { tab, shown, .. }) => (*tab, *shown),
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
        if let Some(Ask::Crop { seen, picture, .. }) = self.ask.as_mut() {
            (*seen, *picture) = (now, None);
        }
        let scale = PREVIEW / now.0.max(1.0);
        let tile = [0, 0, (now.0 * scale).ceil() as i32, (now.1 * scale).ceil() as i32];
        let viewer = cx.weak_entity();
        view.update(cx, |view, cx| {
            view.off(
                move |worker| worker.render(doc, page, (scale, rotate), tile),
                move |_, painted, cx| {
                    let image = painted.ok().and_then(|drawn| crate::pages::picture((tile[2] as u32, tile[3] as u32), drawn.bgra));
                    let _ = viewer.update(cx, |viewer, cx| {
                        // The dialog may have moved on to another page.
                        if let Some(Ask::Crop { picture: slot, shown, .. }) = viewer.ask.as_mut() {
                            if *shown == page {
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

    /// Asks where pages go: before or after the picked one.
    pub fn ask_insert(&mut self, file: bool, _: &mut Window, cx: &mut Context<Self>) {
        let (Some(tab), Some(view)) = (self.core.active(), self.active_view()) else {
            return self.no_document(cx);
        };
        let at = view.read(cx).chosen_pages().first().copied().unwrap_or(0);
        self.ask = Some(Ask::Insert { tab, at, before: false, count: 1, file });
        cx.notify();
    }

    /// Inserts what the dialog chose.
    pub(crate) fn insert(&mut self, cx: &mut Context<Self>) {
        let Some(Ask::Insert { tab, at, before, count, file }) = self.ask.take() else {
            return;
        };
        let to = if before { at } else { at + 1 };
        if file {
            self.pick(false, cx, move |viewer, path: PathBuf, cx| {
                let Some(view) = viewer.tab(tab).map(|tab| tab.view.clone()) else {
                    return;
                };
                view.update(cx, |view, cx| {
                    view.edit_pages(
                        "pdf.doing.insert_pages",
                        move |worker, doc| worker.insert_file(doc, to, &path).map(|(_, mark)| mark),
                        cx,
                    );
                });
            });
            return;
        }
        let Some(view) = self.tab(tab).map(|tab| tab.view.clone()) else {
            return;
        };
        view.update(cx, |view, cx| {
            let size = view.sizes[at.min(view.sizes.len().saturating_sub(1))];
            let count = count.max(1);
            crate::logs::note(&format!("insert: {count} blank pages at {to}"));
            view.edit_pages(
                "pdf.doing.insert_page",
                move |worker, doc| {
                    let mut doc = doc;
                    let mut mark = String::new();
                    for _ in 0..count {
                        mark = worker.insert_blank(doc, to, size)?;
                        doc = doc.at(&mark)?;
                    }
                    Ok(mark)
                },
                cx,
            );
        });
        cx.notify();
    }

    pub fn ask_split(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.core.active() else {
            return self.no_document(cx);
        };
        self.ask = Some(Ask::Split { tab, every: 1 });
        cx.notify();
    }

    /// Asks which way, which pages and which of them turn.
    pub fn ask_rotate(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let (Some(tab), Some(view)) = (self.core.active(), self.active_view()) else {
            return self.no_document(cx);
        };
        let (current, last) = {
            let read = view.read(cx);
            (read.current, read.sizes.len().saturating_sub(1))
        };
        self.ask = Some(Ask::Rotate { tab, by: 90, scope: Scope::Current, from: current, to: last, which: Which::All });
        cx.notify();
    }

    /// Turns the pages the dialog chose.
    pub(crate) fn rotate(&mut self, cx: &mut Context<Self>) {
        let Some(Ask::Rotate { tab, by, scope, from, to, which }) = self.ask.take() else {
            return;
        };
        let Some(view) = self.tab(tab).map(|tab| tab.view.clone()) else {
            return;
        };
        view.update(cx, |view, cx| {
            let pages = scoped_pages(view, scope, from, to, which);
            if pages.is_empty() {
                let text = Viewer::text(cx, "pdf.rotate.none", &[]);
                return cx.emit(crate::view::Failed(text.to_string()));
            }
            log::info!("pdf: turns {} pages by {by} degrees", pages.len());
            view.edit_pages("pdf.doing.turn", move |worker, doc| worker.rotate_pages(doc, &pages, by), cx);
        });
        cx.notify();
    }

    /// Asks which pages to print.
    pub fn ask_print(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let (Some(tab), Some(view)) = (self.core.active(), self.active_view()) else {
            return self.no_document(cx);
        };
        let (current, last) = {
            let read = view.read(cx);
            (read.current, read.sizes.len().saturating_sub(1))
        };
        self.ask = Some(Ask::Print { tab, scope: Scope::All, from: current, to: last, which: Which::All, paper: ely_platform::print::Paper::Auto });
        cx.notify();
    }

    /// Prints what the dialog chose; a part is written out first.
    pub(crate) fn print_range(&mut self, cx: &mut Context<Self>) {
        let Some(Ask::Print { tab, scope, from, to, which, paper }) = self.ask.take() else {
            return;
        };
        let Some(view) = self.tab(tab).map(|tab| tab.view.clone()) else {
            return;
        };
        let (pages, all) = {
            let read = view.read(cx);
            (scoped_pages(&read, scope, from, to, which), read.sizes.len())
        };
        cx.notify();
        if pages.is_empty() {
            let text = Self::text(cx, "pdf.rotate.none", &[]);
            return self.toast(text, Severity::Warning, cx);
        }
        if pages.len() == all {
            return self.print(tab, paper, cx);
        }
        let out = ely_office::print_copy(&self.tab(tab).expect("the tab is open").work);
        crate::logs::note(&format!("print: {} of {all} pages", pages.len()));
        self.read_in(
            tab,
            move |worker, doc| {
                worker.get()?.extract(*doc, &pages, &out)?;
                Ok(out)
            },
            move |viewer, done, _, cx| match done {
                Ok(out) => ely_office::print_direct_with(out, paper, cx),
                Err(error) => viewer.failed("pdf.doing.print", &error, cx),
            },
            cx,
        );
    }

    pub(crate) fn crop(&mut self, cx: &mut Context<Self>) {
        let Some(Ask::Crop { tab, scope, from, to, which, margins, .. }) = self.ask.take() else {
            return;
        };
        let Some(view) = self.tab(tab).map(|tab| tab.view.clone()) else {
            return;
        };
        let (pages, rotate) = {
            let read = view.read(cx);
            (scoped_pages(&read, scope, from, to, which), read.rotate)
        };
        cx.notify();
        if pages.is_empty() {
            let text = Self::text(cx, "pdf.rotate.none", &[]);
            return self.toast(text, Severity::Warning, cx);
        }
        let turned = unturn(margins, rotate);
        let points = turned.map(|side| side * MM);
        view.update(cx, |view, cx| {
            view.edit_pages("pdf.doing.crop", move |worker, doc| worker.crop_pages(doc, &pages, points), cx)
        });
    }

    /// Asks which pages to extract, and whether they go afterwards.
    pub fn ask_extract(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let (Some(tab), Some(view)) = (self.core.active(), self.active_view()) else {
            return self.no_document(cx);
        };
        let (current, last, picked) = {
            let read = view.read(cx);
            (read.current, read.sizes.len().saturating_sub(1), !read.picked.is_empty())
        };
        let scope = if picked { Scope::Current } else { Scope::All };
        self.ask = Some(Ask::Extract { tab, scope, from: current, to: last, which: Which::All, remove: remembered() });
        cx.notify();
    }

    /// Extracts what the dialog chose; the new file opens at once.
    pub(crate) fn extract_chosen(&mut self, cx: &mut Context<Self>) {
        let Some(Ask::Extract { tab, scope, from, to, which, remove }) = self.ask.take() else {
            return;
        };
        remember(remove);
        let Some(view) = self.tab(tab).map(|tab| tab.view.clone()) else {
            return;
        };
        let pages = {
            let read = view.read(cx);
            scoped_pages(&read, scope, from, to, which)
        };
        cx.notify();
        if pages.is_empty() {
            let text = Self::text(cx, "pdf.rotate.none", &[]);
            return self.toast(text, Severity::Warning, cx);
        }
        self.extract(tab, pages, remove, cx);
    }

    /// Asks where, then writes `pages` there; `remove` drops them after.
    fn extract(&mut self, id: u64, pages: Vec<usize>, remove: bool, cx: &mut Context<Self>) {
        let Some(tab) = self.tab(id) else {
            return;
        };
        let Some(dir) = ely_office::folder(tab) else {
            return self.panel_failed(&ely_ui::i18n::text(cx, "error.no_documents", &[]), cx);
        };
        let name = format!("{}-{}.pdf", stem(&tab.name), pages[0] + 1);
        let chosen = cx.prompt_for_new_path(&dir, Some(&name));
        // The tab stays here until this ends.
        let busy = self.hold(id);
        cx.spawn(async move |this, cx| {
            let _busy = busy;
            let chosen = match chosen.await {
                Ok(Ok(path)) => Ok(path),
                Ok(Err(error)) => Err(error.to_string()),
                Err(error) => Err(error.to_string()),
            };
            in_window(&this, cx, |viewer, _, cx| match chosen {
                Ok(Some(path)) => viewer.write_pages(id, pages, path, remove, cx),
                Ok(None) => log::info!("pdf: the extract panel was cancelled"),
                Err(error) => viewer.panel_failed(&error, cx),
            })
        })
        .detach_and_log_err(cx);
    }

    /// Writes `pages` to `target` once tab `id` settles; `remove` drops them after.
    pub(crate) fn write_pages(&mut self, id: u64, pages: Vec<usize>, target: PathBuf, remove: bool, cx: &mut Context<Self>) {
        if !self.settled(id, cx) {
            return self.when_settled(id, move |viewer, _, cx| viewer.write_pages(id, pages, target, remove, cx));
        }
        let Some(tab) = self.tab(id) else {
            return;
        };
        let (name, opened) = (ely_office::files::file_name(&target), target.clone());
        match self.holder(&target) {
            Ok(None) => {}
            Ok(Some(_)) => return self.toast(Self::text(cx, "pdf.extract.taken", &[("name", &name)]), Severity::Danger, cx),
            Err(error) => return self.failed_write(&name, &error, cx),
        }
        let (work, open, revision) = (tab.work.join("extract.pdf"), tab.session.path().map(PathBuf::from), tab.session.revision());
        log::info!("pdf: extracts {} pages", pages.len());
        // The second closure still needs them, to drop them afterwards.
        let after = pages.clone();
        self.read_in(
            id,
            move |worker, doc| {
                worker.get()?.extract(*doc, &pages, &work)?;
                let bytes = std::fs::read(&work)?;
                std::fs::remove_file(&work)?;
                ely_files::export(&target, open.as_deref(), &bytes, revision).map(|_| ())
            },
            move |viewer, done, _, cx| match done {
                Ok(()) => {
                    viewer.toast_output(Self::text(cx, "pdf.extract.done", &[("name", &name)]), opened.clone(), cx);
                    // The new file opens at once, as asked.
                    viewer.open_file(opened.clone(), cx);
                    if remove {
                        if let Some(view) = viewer.tab(id).map(|tab| tab.view.clone()) {
                            view.update(cx, |view, cx| {
                                view.picked.clear();
                                view.edit_pages("pdf.doing.delete_pages", move |worker, doc| worker.delete_pages(doc, &after), cx);
                            });
                        }
                    }
                }
                Err(error) => viewer.failed_write(&name, &error, cx),
            },
            cx,
        );
    }

    pub(crate) fn failed_write(&self, name: &str, error: &io::Error, cx: &mut App) {
        if let Some(needed) = ely_pdf_engine::refused(error) {
            return self.toast(crate::view::restricted(needed, cx), Severity::Warning, cx);
        }
        // Engine text may quote the document: the user sees it.
        log::error!("pdf: a write failed ({:?})", error.kind());
        let text = Self::text(cx, "office.error.save", &[("name", name), ("error", &ely_ui::i18n::save_error(cx, error))]);
        self.toast_unlogged(text, Severity::Danger, cx);
    }

    /// Asks for a folder, then writes the parts there.
    fn split(&mut self, cx: &mut Context<Self>) {
        let Some(Ask::Split { tab, every }) = self.ask.take() else {
            return;
        };
        cx.notify();
        self.pick(true, cx, move |viewer, folder, cx| viewer.write_parts(tab, every, folder, cx));
    }

    pub(crate) fn write_parts(&mut self, id: u64, every: usize, folder: PathBuf, cx: &mut Context<Self>) {
        if !self.settled(id, cx) {
            return self.when_settled(id, move |viewer, _, cx| viewer.write_parts(id, every, folder, cx));
        }
        let (Some(tab), Some(view)) = (self.tab(id), self.tab(id).map(|tab| tab.view.clone())) else {
            return;
        };
        let parts = parts(view.read(cx).sizes.len(), every);
        let stem = stem(&tab.name).to_string();
        let targets: Vec<PathBuf> = (1..=parts.len()).map(|n| folder.join(format!("{stem}-{n}.pdf"))).collect();
        let opened = folder.clone();
        let work = tab.work.join("part.pdf");
        log::info!("pdf: splits into {} files", parts.len());
        self.read_in(
            id,
            move |worker, doc| {
                let claimed = ely_files::claim_all(&targets)?;
                let written = (parts.iter().zip(claimed)).try_for_each(|((first, last), file)| {
                    let pages: Vec<usize> = (*first..=*last).collect();
                    worker.get()?.extract(*doc, &pages, &work)?;
                    copy_into(&work, file)
                });
                // A failure leaves none of this run's files.
                written.map_err(|error| match targets.iter().try_for_each(std::fs::remove_file) {
                    Ok(()) => error,
                    Err(left) => ely_ipc::Worded::then(error, left),
                })?;
                Ok(targets.len())
            },
            move |viewer, done, _, cx| match done {
                Ok(count) => viewer.toast_output(ely_ui::i18n::counted(cx, "pdf.split.done", count as u64, &[("count", &count.to_string())]), opened.clone(), cx),
                Err(error) => viewer.failed_write(&stem, &error, cx),
            },
            cx,
        );
    }

    /// The open dialog of the viewer's own, if any.
    pub fn ask_element(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let this = cx.entity();
        let label = |key: &str| Self::text(cx, key, &[]);
        let dismiss = {
            let this = this.clone();
            move |_: &mut Window, cx: &mut App| {
                this.update(cx, |viewer, cx| {
                    viewer.ask = None;
                    cx.notify();
                })
            }
        };
        let card = match self.ask.as_ref()? {
            Ask::Crop { scope, from, to, which, margins, shown, count, seen, picture, .. } => {
                let title = ely_ui::i18n::counted(cx, "pdf.crop.title", *count as u64, &[("count", &count.to_string())]);
                let sides = ["top", "right", "bottom", "left"];
                let mut rows = sides.iter().enumerate().fold(DescriptionList::new(), |rows, (at, side)| {
                    let name = label(&format!("pdf.crop.{side}"));
                    rows.item(name.clone(), margin(&this, at, margins[at], name))
                });
                let scoped = this.clone();
                let pages = SegmentedControl::new("pdf-crop-scope", match scope {
                    Scope::All => "all",
                    Scope::Current => "current",
                    Scope::Range => "range",
                })
                .size(ControlSize::Sm)
                .segment("current", label("pdf.rotate.current"), None)
                .segment("all", label("pdf.rotate.all"), None)
                .segment("range", label("pdf.rotate.range"), None)
                .on_change(move |value, _, cx| {
                    scoped.update(cx, |viewer, cx| {
                        if let Some(Ask::Crop { scope, .. }) = viewer.ask.as_mut() {
                            *scope = match value.as_ref() {
                                "current" => Scope::Current,
                                "range" => Scope::Range,
                                _ => Scope::All,
                            };
                        }
                        viewer.recount_crop(cx);
                        cx.notify();
                    })
                });
                let choices = [
                    ("all", "pdf.rotate.which.all"),
                    ("even", "pdf.rotate.which.even"),
                    ("odd", "pdf.rotate.which.odd"),
                    ("landscape", "pdf.rotate.which.landscape"),
                    ("portrait", "pdf.rotate.which.portrait"),
                    ("both", "pdf.rotate.which.both"),
                ]
                .map(|(value, key)| Choice::new(value, label(key)));
                let chosen: SharedString = match which {
                    Which::All => "all",
                    Which::Even => "even",
                    Which::Odd => "odd",
                    Which::Landscape => "landscape",
                    Which::Portrait => "portrait",
                    Which::Both => "both",
                }
                .into();
                let picked = this.clone();
                let side = Select::new("pdf-crop-which", choices.to_vec())
                    .selected(chosen)
                    .label(label("pdf.rotate.which"))
                    .on_change(move |value, _, cx| {
                        picked.update(cx, |viewer, cx| {
                            if let Some(Ask::Crop { which, .. }) = viewer.ask.as_mut() {
                                *which = match value.as_ref() {
                                    "even" => Which::Even,
                                    "odd" => Which::Odd,
                                    "landscape" => Which::Landscape,
                                    "portrait" => Which::Portrait,
                                    "both" => Which::Both,
                                    _ => Which::All,
                                };
                            }
                            viewer.recount_crop(cx);
                        })
                    });
                rows = rows.item(label("pdf.rotate.scope"), pages).item(label("pdf.rotate.which"), side);
                if *scope == Scope::Range {
                    let first = this.clone();
                    let from_field = NumberInput::new("pdf-crop-from", (*from + 1) as f64)
                        .range(1.0, 1_000_000.0)
                        .label(label("pdf.rotate.from"))
                        .on_change(move |value, _, cx| {
                            first.update(cx, |viewer, cx| {
                                if let Some(Ask::Crop { from, .. }) = viewer.ask.as_mut() {
                                    *from = (value.round() as usize).saturating_sub(1);
                                }
                                viewer.recount_crop(cx);
                            })
                        });
                    let last = this.clone();
                    let to_field = NumberInput::new("pdf-crop-to", (*to + 1) as f64)
                        .range(1.0, 1_000_000.0)
                        .label(label("pdf.rotate.to"))
                        .on_change(move |value, _, cx| {
                            last.update(cx, |viewer, cx| {
                                if let Some(Ask::Crop { to, .. }) = viewer.ask.as_mut() {
                                    *to = (value.round() as usize).saturating_sub(1);
                                }
                                viewer.recount_crop(cx);
                            })
                        });
                    rows = rows.item(label("pdf.rotate.from"), from_field).item(label("pdf.rotate.to"), to_field);
                }
                // The page the preview shows; the margins are the same for all.
                let turned = this.clone();
                let preview_page = NumberInput::new("pdf-crop-shown", (*shown + 1) as f64)
                    .range(1.0, 1_000_000.0)
                    .label(label("pdf.crop.preview_page"))
                    .on_change(move |value, _, cx| {
                        turned.update(cx, |viewer, cx| {
                            if let Some(Ask::Crop { shown, .. }) = viewer.ask.as_mut() {
                                *shown = (value.round() as usize).saturating_sub(1);
                            }
                            viewer.show_crop_page(cx);
                            cx.notify();
                        })
                    });
                let preview = crop_preview(&this, *seen, margins, picture.clone(), cx);
                let go = label("pdf.crop.go");
                Card::new("pdf-crop", title, dismiss)
                    .child(
                        div()
                            .flex()
                            .gap_4()
                            .items_start()
                            .child(div().flex_none().child(div().flex().flex_col().gap_2().child(preview).child(preview_page)))
                            .child(div().flex_1().min_w_0().child(rows)),
                    )
                    .action(ely_office::cancel(cx))
                    .action(move |_| {
                        Button::new("pdf-crop-go", go)
                            .variant(ButtonVariant::Primary)
                            .on_click(move |_, _, cx| this.update(cx, |viewer, cx| viewer.crop(cx)))
                    })
            }
            Ask::Extract { scope, from, to, which, remove, .. } => {
                let scoped = this.clone();
                let pages = SegmentedControl::new("pdf-extract-scope", match scope {
                    Scope::All => "all",
                    Scope::Current => "current",
                    Scope::Range => "range",
                })
                .size(ControlSize::Sm)
                .segment("current", label("pdf.rotate.current"), None)
                .segment("all", label("pdf.rotate.all"), None)
                .segment("range", label("pdf.rotate.range"), None)
                .on_change(move |value, _, cx| {
                    scoped.update(cx, |viewer, cx| {
                        if let Some(Ask::Extract { scope, .. }) = viewer.ask.as_mut() {
                            *scope = match value.as_ref() {
                                "current" => Scope::Current,
                                "range" => Scope::Range,
                                _ => Scope::All,
                            };
                        }
                        cx.notify();
                    })
                });
                let choices = [
                    ("all", "pdf.rotate.which.all"),
                    ("even", "pdf.rotate.which.even"),
                    ("odd", "pdf.rotate.which.odd"),
                    ("landscape", "pdf.rotate.which.landscape"),
                    ("portrait", "pdf.rotate.which.portrait"),
                    ("both", "pdf.rotate.which.both"),
                ]
                .map(|(value, key)| Choice::new(value, label(key)));
                let chosen: SharedString = match which {
                    Which::All => "all",
                    Which::Even => "even",
                    Which::Odd => "odd",
                    Which::Landscape => "landscape",
                    Which::Portrait => "portrait",
                    Which::Both => "both",
                }
                .into();
                let picked = this.clone();
                let side = Select::new("pdf-extract-which", choices.to_vec())
                    .selected(chosen)
                    .label(label("pdf.rotate.which"))
                    .on_change(move |value, _, cx| {
                        picked.update(cx, |viewer, _| {
                            if let Some(Ask::Extract { which, .. }) = viewer.ask.as_mut() {
                                *which = match value.as_ref() {
                                    "even" => Which::Even,
                                    "odd" => Which::Odd,
                                    "landscape" => Which::Landscape,
                                    "portrait" => Which::Portrait,
                                    "both" => Which::Both,
                                    _ => Which::All,
                                };
                            }
                        })
                    });
                let mut rows = DescriptionList::new()
                    .item(label("pdf.rotate.scope"), pages)
                    .item(label("pdf.rotate.which"), side);
                if *scope == Scope::Range {
                    let first = this.clone();
                    let from_field = NumberInput::new("pdf-extract-from", (*from + 1) as f64)
                        .range(1.0, 1_000_000.0)
                        .label(label("pdf.rotate.from"))
                        .on_change(move |value, _, cx| {
                            first.update(cx, |viewer, _| {
                                if let Some(Ask::Extract { from, .. }) = viewer.ask.as_mut() {
                                    *from = (value.round() as usize).saturating_sub(1);
                                }
                            })
                        });
                    let last = this.clone();
                    let to_field = NumberInput::new("pdf-extract-to", (*to + 1) as f64)
                        .range(1.0, 1_000_000.0)
                        .label(label("pdf.rotate.to"))
                        .on_change(move |value, _, cx| {
                            last.update(cx, |viewer, _| {
                                if let Some(Ask::Extract { to, .. }) = viewer.ask.as_mut() {
                                    *to = (value.round() as usize).saturating_sub(1);
                                }
                            })
                        });
                    rows = rows.item(label("pdf.rotate.from"), from_field).item(label("pdf.rotate.to"), to_field);
                }
                let drop_after = Checkbox::new("pdf-extract-remove", *remove).label(label("pdf.extract.remove")).on_change({
                    let changed = this.clone();
                    move |on, _, cx| changed.update(cx, |viewer, _| {
                        if let Some(Ask::Extract { remove, .. }) = viewer.ask.as_mut() {
                            *remove = on;
                        }
                    })
                });
                let go = label("pdf.extract.go");
                Card::new("pdf-extract", label("pdf.extract.title"), dismiss)
                    .child(div().flex().flex_col().gap_3().child(rows).child(drop_after))
                    .action(ely_office::cancel(cx))
                    .action(move |_| {
                        Button::new("pdf-extract-go", go)
                            .variant(ButtonVariant::Primary)
                            .on_click(move |_, _, cx| this.update(cx, |viewer, cx| viewer.extract_chosen(cx)))
                    })
            }
            Ask::Print { scope, from, to, which, paper, .. } => {
                let scoped = this.clone();
                let pages = SegmentedControl::new("pdf-print-scope", match scope {
                    Scope::All => "all",
                    Scope::Current => "current",
                    Scope::Range => "range",
                })
                .size(ControlSize::Sm)
                .segment("current", label("pdf.rotate.current"), None)
                .segment("all", label("pdf.rotate.all"), None)
                .segment("range", label("pdf.rotate.range"), None)
                .on_change(move |value, _, cx| {
                    scoped.update(cx, |viewer, cx| {
                        if let Some(Ask::Print { scope, .. }) = viewer.ask.as_mut() {
                            *scope = match value.as_ref() {
                                "current" => Scope::Current,
                                "range" => Scope::Range,
                                _ => Scope::All,
                            };
                        }
                        cx.notify();
                    })
                });
                let choices = [
                    ("all", "pdf.rotate.which.all"),
                    ("even", "pdf.rotate.which.even"),
                    ("odd", "pdf.rotate.which.odd"),
                    ("landscape", "pdf.rotate.which.landscape"),
                    ("portrait", "pdf.rotate.which.portrait"),
                    ("both", "pdf.rotate.which.both"),
                ]
                .map(|(value, key)| Choice::new(value, label(key)));
                let chosen: SharedString = match which {
                    Which::All => "all",
                    Which::Even => "even",
                    Which::Odd => "odd",
                    Which::Landscape => "landscape",
                    Which::Portrait => "portrait",
                    Which::Both => "both",
                }
                .into();
                let picked = this.clone();
                let side =                 Select::new("pdf-print-which", choices.to_vec())
                    .selected(chosen)
                    .label(label("pdf.rotate.which"))
                    .on_change(move |value, _, cx| {
                        picked.update(cx, |viewer, _| {
                            if let Some(Ask::Print { which, .. }) = viewer.ask.as_mut() {
                                *which = match value.as_ref() {
                                    "even" => Which::Even,
                                    "odd" => Which::Odd,
                                    "landscape" => Which::Landscape,
                                    "portrait" => Which::Portrait,
                                    "both" => Which::Both,
                                    _ => Which::All,
                                };
                            }
                        })
                    });
                // The paper the sheet goes on.
                let paper_choices = [
                    ("auto", label("pdf.paper.auto")),
                    ("a4", SharedString::from("A4")),
                    ("a3", SharedString::from("A3")),
                    ("a5", SharedString::from("A5")),
                    ("b5", SharedString::from("B5")),
                    ("letter", SharedString::from("Letter")),
                    ("legal", SharedString::from("Legal")),
                ]
                .map(|(value, name)| Choice::new(value, name));
                let chosen_paper: SharedString = match paper {
                    ely_platform::print::Paper::Auto => "auto",
                    ely_platform::print::Paper::A4 => "a4",
                    ely_platform::print::Paper::A3 => "a3",
                    ely_platform::print::Paper::A5 => "a5",
                    ely_platform::print::Paper::B5 => "b5",
                    ely_platform::print::Paper::Letter => "letter",
                    ely_platform::print::Paper::Legal => "legal",
                }
                .into();
                let papered = this.clone();
                let sheet = Select::new("pdf-print-paper", paper_choices.to_vec())
                    .selected(chosen_paper)
                    .label(label("pdf.print.paper"))
                    .on_change(move |value, _, cx| {
                        papered.update(cx, |viewer, _| {
                            if let Some(Ask::Print { paper, .. }) = viewer.ask.as_mut() {
                                *paper = match value.as_ref() {
                                    "a4" => ely_platform::print::Paper::A4,
                                    "a3" => ely_platform::print::Paper::A3,
                                    "a5" => ely_platform::print::Paper::A5,
                                    "b5" => ely_platform::print::Paper::B5,
                                    "letter" => ely_platform::print::Paper::Letter,
                                    "legal" => ely_platform::print::Paper::Legal,
                                    _ => ely_platform::print::Paper::Auto,
                                };
                            }
                        })
                    });
                let mut rows = DescriptionList::new()
                    .item(label("pdf.rotate.scope"), pages)
                    .item(label("pdf.rotate.which"), side)
                    .item(label("pdf.print.paper"), sheet);
                if *scope == Scope::Range {
                    let first = this.clone();
                    let from_field = NumberInput::new("pdf-print-from", (*from + 1) as f64)
                        .range(1.0, 1_000_000.0)
                        .label(label("pdf.rotate.from"))
                        .on_change(move |value, _, cx| {
                            first.update(cx, |viewer, _| {
                                if let Some(Ask::Print { from, .. }) = viewer.ask.as_mut() {
                                    *from = (value.round() as usize).saturating_sub(1);
                                }
                            })
                        });
                    let last = this.clone();
                    let to_field = NumberInput::new("pdf-print-to", (*to + 1) as f64)
                        .range(1.0, 1_000_000.0)
                        .label(label("pdf.rotate.to"))
                        .on_change(move |value, _, cx| {
                            last.update(cx, |viewer, _| {
                                if let Some(Ask::Print { to, .. }) = viewer.ask.as_mut() {
                                    *to = (value.round() as usize).saturating_sub(1);
                                }
                            })
                        });
                    rows = rows.item(label("pdf.rotate.from"), from_field).item(label("pdf.rotate.to"), to_field);
                }
                let go = label("pdf.print.go");
                Card::new("pdf-print", label("pdf.print.title"), dismiss).child(rows).action(ely_office::cancel(cx)).action(move |_| {
                    Button::new("pdf-print-go", go)
                        .variant(ButtonVariant::Primary)
                        .on_click(move |_, _, cx| this.update(cx, |viewer, cx| viewer.print_range(cx)))
                })
            }
            Ask::Insert { before, count, file, .. } => {
                let placed = this.clone();
                let place = SegmentedControl::new("pdf-insert-where", if *before { "before" } else { "after" })
                    .size(ControlSize::Sm)
                    .segment("before", label("pdf.insert.before"), None)
                    .segment("after", label("pdf.insert.after"), None)
                    .on_change(move |value, _, cx| {
                        placed.update(cx, |viewer, cx| {
                            if let Some(Ask::Insert { before, .. }) = viewer.ask.as_mut() {
                                *before = value.as_ref() == "before";
                            }
                            cx.notify();
                        })
                    });
                let mut rows = DescriptionList::new().item(label("pdf.insert.where"), place);
                if !*file {
                    let counted = this.clone();
                    let field = NumberInput::new("pdf-insert-count", *count as f64)
                        .range(1.0, 1000.0)
                        .label(label("pdf.insert.count"))
                        .on_change(move |value, _, cx| {
                            counted.update(cx, |viewer, _| {
                                if let Some(Ask::Insert { count, .. }) = viewer.ask.as_mut() {
                                    *count = (value.round() as usize).max(1);
                                }
                            })
                        });
                    rows = rows.item(label("pdf.insert.count"), field);
                }
                let go = label(if *file { "pdf.insert.choose" } else { "pdf.insert.go" });
                let title = label(if *file { "pdf.insert.title.file" } else { "pdf.insert.title" });
                Card::new("pdf-insert", title, dismiss).child(rows).action(ely_office::cancel(cx)).action(move |_| {
                    Button::new("pdf-insert-go", go)
                        .variant(ButtonVariant::Primary)
                        .on_click(move |_, _, cx| this.update(cx, |viewer, cx| viewer.insert(cx)))
                })
            }
            Ask::Split { every, .. } => {
                let changed = this.clone();
                let field = NumberInput::new("pdf-split-every", *every as f64)
                    .range(1.0, 100_000.0)
                    .label(label("pdf.split.every"))
                    .on_change(move |value, _, cx| {
                        changed.update(cx, |viewer, _| {
                            if let Some(Ask::Split { every, .. }) = viewer.ask.as_mut() {
                                *every = value.round() as usize;
                            }
                        })
                    });
                let rows = DescriptionList::new().item(label("pdf.split.every"), field);
                let go = label("pdf.split.go");
                Card::new("pdf-split", label("pdf.split.title"), dismiss).child(rows).action(ely_office::cancel(cx)).action(move |_| {
                    Button::new("pdf-split-go", go)
                        .variant(ButtonVariant::Primary)
                        .on_click(move |_, _, cx| this.update(cx, |viewer, cx| viewer.split(cx)))
                })
            }
            Ask::Rotate { by, scope, from, to, which, .. } => {
                let turned = this.clone();
                let direction = SegmentedControl::new("pdf-rotate-direction", match by {
                    -90 => "ccw",
                    180 => "half",
                    _ => "cw",
                })
                .size(ControlSize::Sm)
                .segment("cw", label("pdf.rotate.cw"), None)
                .segment("ccw", label("pdf.rotate.ccw"), None)
                .segment("half", label("pdf.rotate.half"), None)
                .on_change(move |value, _, cx| {
                    turned.update(cx, |viewer, _| {
                        if let Some(Ask::Rotate { by, .. }) = viewer.ask.as_mut() {
                            *by = match value.as_ref() {
                                "ccw" => -90,
                                "half" => 180,
                                _ => 90,
                            };
                        }
                    })
                });
                let scoped = this.clone();
                let pages = SegmentedControl::new("pdf-rotate-scope", match scope {
                    Scope::All => "all",
                    Scope::Current => "current",
                    Scope::Range => "range",
                })
                .size(ControlSize::Sm)
                .segment("current", label("pdf.rotate.current"), None)
                .segment("all", label("pdf.rotate.all"), None)
                .segment("range", label("pdf.rotate.range"), None)
                .on_change(move |value, _, cx| {
                    scoped.update(cx, |viewer, cx| {
                        if let Some(Ask::Rotate { scope, .. }) = viewer.ask.as_mut() {
                            *scope = match value.as_ref() {
                                "current" => Scope::Current,
                                "range" => Scope::Range,
                                _ => Scope::All,
                            };
                        }
                        cx.notify();
                    })
                });
                let choices = [
                    ("all", "pdf.rotate.which.all"),
                    ("even", "pdf.rotate.which.even"),
                    ("odd", "pdf.rotate.which.odd"),
                    ("landscape", "pdf.rotate.which.landscape"),
                    ("portrait", "pdf.rotate.which.portrait"),
                    ("both", "pdf.rotate.which.both"),
                ]
                .map(|(value, key)| Choice::new(value, label(key)));
                let chosen: SharedString = match which {
                    Which::All => "all",
                    Which::Even => "even",
                    Which::Odd => "odd",
                    Which::Landscape => "landscape",
                    Which::Portrait => "portrait",
                    Which::Both => "both",
                }
                .into();
                let picked = this.clone();
                let side = Select::new("pdf-rotate-which", choices.to_vec())
                    .selected(chosen)
                    .label(label("pdf.rotate.which"))
                    .on_change(move |value, _, cx| {
                        picked.update(cx, |viewer, _| {
                            if let Some(Ask::Rotate { which, .. }) = viewer.ask.as_mut() {
                                *which = match value.as_ref() {
                                    "even" => Which::Even,
                                    "odd" => Which::Odd,
                                    "landscape" => Which::Landscape,
                                    "portrait" => Which::Portrait,
                                    "both" => Which::Both,
                                    _ => Which::All,
                                };
                            }
                        })
                    });
                let mut rows = DescriptionList::new()
                    .item(label("pdf.rotate.direction"), direction)
                    .item(label("pdf.rotate.scope"), pages)
                    .item(label("pdf.rotate.which"), side);
                if *scope == Scope::Range {
                    let first = this.clone();
                    let from_field = NumberInput::new("pdf-rotate-from", (*from + 1) as f64)
                        .range(1.0, 1_000_000.0)
                        .label(label("pdf.rotate.from"))
                        .on_change(move |value, _, cx| {
                            first.update(cx, |viewer, _| {
                                if let Some(Ask::Rotate { from, .. }) = viewer.ask.as_mut() {
                                    *from = (value.round() as usize).saturating_sub(1);
                                }
                            })
                        });
                    let last = this.clone();
                    let to_field = NumberInput::new("pdf-rotate-to", (*to + 1) as f64)
                        .range(1.0, 1_000_000.0)
                        .label(label("pdf.rotate.to"))
                        .on_change(move |value, _, cx| {
                            last.update(cx, |viewer, _| {
                                if let Some(Ask::Rotate { to, .. }) = viewer.ask.as_mut() {
                                    *to = (value.round() as usize).saturating_sub(1);
                                }
                            })
                        });
                    rows = rows.item(label("pdf.rotate.from"), from_field).item(label("pdf.rotate.to"), to_field);
                }
                let go = label("pdf.rotate.go");
                Card::new("pdf-rotate", label("pdf.rotate.title"), dismiss).child(rows).action(ely_office::cancel(cx)).action(move |_| {
                    Button::new("pdf-rotate-go", go)
                        .variant(ButtonVariant::Primary)
                        .on_click(move |_, _, cx| this.update(cx, |viewer, cx| viewer.rotate(cx)))
                })
            }
        };
        Some(card.into_any_element())
    }
}

/// A margin field in millimetres.
fn margin(this: &Entity<Viewer>, at: usize, value: f32, name: gpui::SharedString) -> NumberInput {
    let this = this.clone();
    NumberInput::new(("pdf-crop", at), f64::from(value))
        .range(0.0, 1000.0)
        .suffix("mm")
        .label(name)
        .on_change(move |value, _, cx| {
            this.update(cx, |viewer, _| {
                if let Some(Ask::Crop { margins, .. }) = viewer.ask.as_mut() {
                    margins[at] = value as f32;
                }
            })
        })
}

/// The page as the reader sees it, with what the crop keeps drawn over it.
/// A bar on each side of the kept box moves that margin.
fn crop_preview(this: &Entity<Viewer>, seen: (f32, f32), margins: &[f32; 4], picture: Option<Arc<RenderImage>>, cx: &App) -> gpui::Div {
    let scale = PREVIEW / seen.0.max(1.0);
    let (width, height) = (PREVIEW, (seen.1 * scale).max(1.0));
    let per_mm = MM * scale;
    let side = |at: usize, limit: f32| (margins[at] * per_mm).clamp(0.0, limit);
    let (top, right, bottom, left) = (side(0, height), side(1, width), side(2, height), side(3, width));
    let inner_w = (width - left - right).max(1.0);
    let inner_h = (height - top - bottom).max(1.0);
    let colors = &cx.theme().colors;
    let shade = gpui::black().opacity(0.45);
    let bar = |at: usize, place: gpui::Div| {
        let this = this.clone();
        place.cursor_pointer().on_mouse_down(gpui::MouseButton::Left, move |event, _, cx| {
            this.update(cx, |viewer, cx| {
                if let Some(Ask::Crop { drag, margins, .. }) = viewer.ask.as_mut() {
                    *drag = Some((at, event.position, margins[at]));
                }
                cx.notify();
            });
        })
    };
    let moved = this.clone();
    let capture = div()
        .absolute()
        .inset_0()
        .on_mouse_move(move |event, _, cx| {
            if event.pressed_button != Some(gpui::MouseButton::Left) {
                return;
            }
            moved.update(cx, |viewer, cx| {
                if let Some(Ask::Crop { drag: Some((at, start, from)), margins, .. }) = viewer.ask.as_mut() {
                    let (at, start, from) = (*at, *start, *from);
                    let moved = match at {
                        0 | 2 => f32::from(event.position.y - start.y),
                        _ => f32::from(event.position.x - start.x),
                    };
                    let sign = if at == 0 || at == 3 { 1.0 } else { -1.0 };
                    margins[at] = (from + sign * moved / per_mm).max(0.0);
                    cx.notify();
                }
            });
        })
        .on_mouse_up(gpui::MouseButton::Left, {
            let this = this.clone();
            move |_, _, cx| {
                this.update(cx, |viewer, cx| {
                    if let Some(Ask::Crop { drag, .. }) = viewer.ask.as_mut() {
                        *drag = None;
                    }
                    cx.notify();
                });
            }
        });
    div()
        .relative()
        .flex_none()
        .w(px(width))
        .h(px(height))
        .bg(gpui::white())
        .border_1()
        .border_color(colors.border)
        .when_some(picture, |frame, picture| frame.child(img(picture).size_full()))
        .child(capture)
        .child(div().absolute().left_0().top_0().w_full().h(px(top)).bg(shade))
        .child(div().absolute().left_0().bottom_0().w_full().h(px(bottom)).bg(shade))
        .child(div().absolute().left_0().top(px(top)).w(px(left)).h(px(inner_h)).bg(shade))
        .child(div().absolute().right_0().top(px(top)).w(px(right)).h(px(inner_h)).bg(shade))
        .child(div().absolute().left(px(left)).top(px(top)).w(px(inner_w)).h(px(inner_h)).border_1().border_color(colors.focus))
        .child(bar(0, div().absolute().left(px(left)).top(px(top)).w(px(inner_w)).h(px(4.0)).bg(colors.focus)))
        .child(bar(2, div().absolute().left(px(left)).bottom(px(bottom)).w(px(inner_w)).h(px(4.0)).bg(colors.focus)))
        .child(bar(3, div().absolute().left(px(left)).top(px(top)).w(px(4.0)).h(px(inner_h)).bg(colors.focus)))
        .child(bar(1, div().absolute().right(px(right)).top(px(top)).w(px(4.0)).h(px(inner_h)).bg(colors.focus)))
}

/// Copies a written part into its claimed file.
pub(crate) fn copy_into(from: &Path, mut to: std::fs::File) -> io::Result<()> {
    to.write_all(&std::fs::read(from)?)?;
    to.sync_all()?;
    std::fs::remove_file(from)
}

#[cfg(test)]
mod tests {
    #[test]
    fn parts_cover_every_page_once() {
        assert_eq!(super::parts(5, 2), [(0, 1), (2, 3), (4, 4)]);
        assert_eq!(super::parts(3, 5), [(0, 2)]);
        assert_eq!(super::parts(2, 1), [(0, 0), (1, 1)]);
    }

    #[test]
    fn a_turned_view_crops_the_side_it_shows() {
        // Turned right, the page's left side shows on top.
        assert_eq!(super::unturn([1.0, 2.0, 3.0, 4.0], 90), [2.0, 3.0, 4.0, 1.0]);
        assert_eq!(super::unturn([1.0, 2.0, 3.0, 4.0], 0), [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(super::unturn([1.0, 2.0, 3.0, 4.0], 270), [4.0, 1.0, 2.0, 3.0]);
    }
}

