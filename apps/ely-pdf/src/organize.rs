//! Page organizing: insert, delete, move, turn, undo (PDF-02).

use ely_gpui_component::secondary;
use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::{Mutex, OnceLock},
};

use ely_gpui_component::primitives::Severity;
use ely_office::{Closing as _, Tabs as _};
use ely_platform::AppId;
use gpui::{App, Context, Div, InteractiveElement as _, KeyBinding, MenuItem, actions};

use crate::view::PdfView;
use crate::viewer::Viewer;

actions!(
    pdf,
    [
        Undo,
        Redo,
        CopyPages,
        PastePages,
        InsertBlankPage,
        InsertPagesFromFile,
        DeletePages,
        RotatePages,
        MovePagesUp,
        MovePagesDown,
        MovePagesFirst,
        MovePagesLast,
        CropPages,
        ExtractPages,
        SplitDocument
    ]
);

/// The pages copied last, as a file of their own; it outlives its document,
/// so it pastes into another one.
fn copied() -> &'static Mutex<Option<PathBuf>> {
    static COPIED: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
    COPIED.get_or_init(|| Mutex::new(None))
}

pub fn bind(cx: &mut App) {
    let at = Some(ely_ui::commands::CONTEXT);
    cx.bind_keys([
        KeyBinding::new(secondary!("z"), Undo, at),
        KeyBinding::new(secondary!("shift-z"), Redo, at),
        KeyBinding::new("backspace", DeletePages, Some(crate::side::PAGES)),
        KeyBinding::new("delete", DeletePages, Some(crate::side::PAGES)),
    ]);
}

/// The Edit menu's undo and redo.
pub fn history_items(cx: &App) -> [MenuItem; 2] {
    let label = |key: &str| Viewer::text(cx, key, &[]);
    [MenuItem::action(label("pdf.undo"), Undo), MenuItem::action(label("pdf.redo"), Redo)]
}

impl PdfView {
    /// The pages an organizing step acts on: picked, else current.
    pub fn chosen_pages(&self) -> Vec<usize> {
        match self.picked.is_empty() {
            true => vec![self.current],
            false => self.picked.iter().copied().collect(),
        }
    }

    /// Moves the chosen pages before page `to`; they stay picked.
    pub fn move_to(&mut self, to: usize, cx: &mut Context<Self>) {
        let pages = self.chosen_pages();
        let before = pages.iter().filter(|page| **page < to).count();
        let landed: BTreeSet<usize> = (to - before..to - before + pages.len()).collect();
        if landed.iter().eq(pages.iter()) {
            return log::info!("pdf: pages already at {to}; nothing moves");
        }
        self.queue_edit("pdf.doing.move_pages", Some(landed), true, move |worker, doc| worker.move_pages(doc, &pages, to), cx);
    }
}

impl Viewer {
    /// Runs `step` on the active view; with none, says so.
    fn on_pages(&mut self, cx: &mut Context<Self>, step: impl FnOnce(&mut PdfView, &mut Context<PdfView>)) {
        match self.active_view() {
            Some(view) => view.update(cx, step),
            None => self.no_document(cx),
        }
    }

    pub(crate) fn delete(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.active_view() else {
            return self.no_document(cx);
        };
        let (pages, count) = (view.read(cx).chosen_pages(), view.read(cx).sizes.len());
        if pages.len() == count {
            let text = Self::text(cx, "pdf.pages.keep_one", &[]);
            return self.toast(text, Severity::Warning, cx);
        }
        view.update(cx, |view, cx| {
            view.picked.clear();
            view.edit_pages("pdf.doing.delete_pages", move |worker, doc| worker.delete_pages(doc, &pages), cx);
        });
    }

    /// Moves the chosen pages by `by`, or to an end.
    fn shift(&mut self, by: isize, cx: &mut Context<Self>) {
        self.on_pages(cx, |view, cx| {
            let (pages, count) = (view.chosen_pages(), view.sizes.len() as isize);
            let to = match by {
                isize::MIN => 0,
                isize::MAX => count,
                -1 => pages[0] as isize - 1,
                _ => *pages.last().expect("one page at least") as isize + 2,
            };
            if (0..=count).contains(&to) {
                view.move_to(to as usize, cx);
            }
        });
    }

    /// Writes the chosen pages to a file of their own, kept for pasting.
    pub(crate) fn copy_pages(&mut self, cx: &mut Context<Self>) {
        let (Some(id), Some(view)) = (self.core.active(), self.active_view()) else {
            return self.no_document(cx);
        };
        let pages = view.read(cx).chosen_pages();
        let Ok(dir) = ely_platform::data_dir(AppId::Pdf) else {
            let text = Self::text(cx, "pdf.pages.copy.failed", &[("error", "no data folder")]);
            return self.toast(text, Severity::Danger, cx);
        };
        let target = dir.join("copied-pages.pdf");
        crate::logs::note(&format!("copy: {} pages", pages.len()));
        self.read_in(
            id,
            move |worker, doc| {
                let _ = std::fs::remove_file(&target);
                worker.get()?.extract(*doc, &pages, &target)?;
                Ok(target)
            },
            move |viewer, done, _, cx| match done {
                Ok(target) => {
                    if let Ok(mut held) = copied().lock() {
                        *held = Some(target);
                    }
                    let text = Self::text(cx, "pdf.pages.copy.done", &[]);
                    viewer.toast(text, Severity::Info, cx);
                }
                Err(error) => viewer.failed("pdf.doing.copy", &error, cx),
            },
            cx,
        );
    }

    /// Puts the copied pages after the chosen one, in this document or another.
    pub(crate) fn paste_pages(&mut self, cx: &mut Context<Self>) {
        let held = copied().lock().ok().and_then(|held| held.clone()).filter(|path| path.is_file());
        let Some(from) = held else {
            let text = Self::text(cx, "pdf.pages.paste.none", &[]);
            return self.toast(text, Severity::Warning, cx);
        };
        let Some(view) = self.active_view() else {
            return self.no_document(cx);
        };
        let at = view.read(cx).chosen_pages().last().copied().unwrap_or(0) + 1;
        crate::logs::note(&format!("paste: the copied pages at {at}"));
        view.update(cx, |view, cx| {
            view.edit_pages("pdf.doing.insert_pages", move |worker, doc| worker.insert_file(doc, at, &from).map(|(_, mark)| mark), cx);
        });
    }
}

/// Wires the organizing actions onto the root.
pub fn on(root: Div, cx: &mut Context<Viewer>) -> Div {
    root.on_action(cx.listener(|v, _: &Undo, _, cx| v.on_pages(cx, |view, cx| view.undo(false, cx))))
        .on_action(cx.listener(|v, _: &Redo, _, cx| v.on_pages(cx, |view, cx| view.undo(true, cx))))
        .on_action(cx.listener(|v, _: &DeletePages, _, cx| v.delete(cx)))
        .on_action(cx.listener(|v, _: &CopyPages, _, cx| v.copy_pages(cx)))
        .on_action(cx.listener(|v, _: &PastePages, _, cx| v.paste_pages(cx)))
        .on_action(cx.listener(|v, _: &RotatePages, window, cx| v.ask_rotate(window, cx)))
        .on_action(cx.listener(|v, _: &MovePagesUp, _, cx| v.shift(-1, cx)))
        .on_action(cx.listener(|v, _: &MovePagesDown, _, cx| v.shift(1, cx)))
        .on_action(cx.listener(|v, _: &MovePagesFirst, _, cx| v.shift(isize::MIN, cx)))
        .on_action(cx.listener(|v, _: &MovePagesLast, _, cx| v.shift(isize::MAX, cx)))
        .on_action(cx.listener(|v, _: &InsertBlankPage, window, cx| v.ask_insert(false, window, cx)))
        .on_action(cx.listener(|v, _: &InsertPagesFromFile, window, cx| v.ask_insert(true, window, cx)))
        .on_action(cx.listener(|v, _: &CropPages, window, cx| v.ask_crop(window, cx)))
        .on_action(cx.listener(|v, _: &ExtractPages, window, cx| v.ask_extract(window, cx)))
        .on_action(cx.listener(|v, _: &SplitDocument, window, cx| v.ask_split(window, cx)))
}
