//! PDFs in the shared shell, one worker behind (PDF-01).

use std::sync::{Arc, Mutex};

use ely_gpui_component::{
    buttons::{ButtonVariant, IconButton},
    feedback::EmptyState,
    primitives::IconName,
    shell::StatusBar,
    theme::ControlSize,
};
use ely_office::{Core, Host, Kind, prelude::*};
use ely_platform::AppId;
use ely_ui::{Root, Shell, commands};
use gpui::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, PathPromptOptions, Render, SharedString, Styled as _, Window, div,
};

use crate::engine::{Mupdf, Pdf};
use crate::view::PdfView;

pub struct Viewer {
    pub core: Core<Viewer>,
    pub side: Entity<crate::side::Side>,
    pub sidebar_tab: Option<u64>,
    /// Crop or split, while asked.
    pub ask: Option<crate::ask::Ask>,
    pub edit_panel: Entity<crate::editing::EditPanel>,
    pub note_panel: Entity<crate::notes::NotePanel>,
    /// A layout change shown before it is made.
    pub preview: Option<crate::editing::Preview>,
    /// Preview pictures no longer drawn, freed next render.
    pub retired: ely_gpui_component::primitives::Retired,
    pub find: Option<crate::search::Find>,
    /// A bookmark title being asked.
    pub naming: Option<crate::marks::Naming>,
    pub props: Option<crate::props::Props>,
    /// Page numbers or a watermark, while asked.
    pub overlay: Option<crate::overlay::Overlay>,
    pub removal: Option<crate::redact::Removal>,
    pub secure: Option<crate::protect::Secure>,
    pub signer: Option<crate::sign::Signer>,
    pub making: Option<crate::visible::Making>,
    pub signs_open: bool,
    pub exporting: Option<crate::output::Exporting>,
    pub repair_open: bool,
    /// Find boxes opened so far.
    pub finds: u64,
}

impl Host for Viewer {
    type Extra = ();
    type Engine = Pdf;
    const KIND: Kind = Kind {
        app: AppId::Pdf,
        kept: &["pdf"],
        save_as: &["pdf"],
        macros: None,
    };

    fn core(&self) -> &Core<Self> {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core<Self> {
        &mut self.core
    }

    fn read_at(&self, tab: u64, cx: &gpui::App) -> Option<ely_pdf_engine::Doc> {
        self.tab(tab).map(|tab| tab.view.read(cx).doc)
    }

    fn tab_opened(&mut self, id: u64, cx: &mut Context<Self>) {
        self.restore_reading_view(id, cx);
        if self.core.active() == Some(id) {
            self.show_reading_sidebar(id, cx);
        }
    }

    fn tab_shown(&mut self, id: u64, cx: &mut Context<Self>) {
        self.show_reading_sidebar(id, cx);
    }

    /// The side shows this tab's pane: it goes along.
    fn tab_leaving(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.sidebar_tab == Some(id) {
            let sidebar = self.reading_sidebar(cx);
            if let Some(tab) = self.tab(id) {
                tab.view.update(cx, |view, _| view.sidebar = Some(sidebar));
            }
            self.sidebar_tab = None;
        }
    }

    /// Its panels and dialogs serve the active tab.
    fn asks_about(&self, id: u64) -> bool {
        let open = self.ask.is_some() || self.naming.is_some() || self.props.is_some() || self.overlay.is_some();
        let open = open || self.removal.is_some() || self.secure.is_some() || self.signer.is_some();
        let open = open || self.making.is_some() || self.exporting.is_some() || self.signs_open || self.repair_open;
        open && self.core.active() == Some(id)
    }

    fn tab_closed(&mut self, tab: &ely_office::Tab<(), Pdf>, cx: &mut Context<Self>) {
        self.keep_reading_view(tab, cx);
    }

    fn observed(&mut self, id: u64, view: &Entity<PdfView>, cx: &mut Context<Self>) {
        // Damage found while drawing: no overwrite from now on.
        if view.read(cx).damage_seen {
            view.update(cx, |view, _| view.damage_seen = false);
            if let Some(tab) = self.tab_mut(id) {
                log::warn!("pdf: tab {id} turned out damaged");
                tab.risk = Some(ely_office::Risk::Repaired);
            }
        }
        // Words found before an edit are searched again.
        let version = view.read(cx).version;
        if self.find.as_ref().is_some_and(|find| find.tab == id && find.version != version) {
            self.search(cx);
        }
        // A preview from before an edit is void.
        if self.preview.as_ref().is_some_and(|preview| preview.tab == id && preview.version != version) {
            self.end_preview();
        }
        cx.notify();
    }
}

/// The window root with no document.
pub fn open(app: AppId, window: &mut Window, cx: &mut App) -> Entity<Root> {
    crate::keys::bind(cx);
    let work = ely_platform::data_dir(app)
        .map_err(std::io::Error::other)
        .and_then(|data| ely_office::fresh_work(&data));
    let work = match work {
        Ok(work) => work,
        Err(error) => ely_platform::startup::fail(app, &format!("{error}")),
    };
    // The worker starts with the first file (PERF-01).
    let viewer = viewer(
        |cx| {
            let mupdf = Mupdf::default();
            let stop = <Pdf as ely_office::Engine>::stopper(&mupdf);
            Core::new(Arc::new(Mutex::new(mupdf)), stop, work, cx)
        },
        cx,
    );
    let root = root(&viewer, window, cx);
    for path in ely_ui::launch_files(cx) {
        viewer.update(cx, |viewer, cx| viewer.open_file(path, cx));
    }
    // Files go to their window, else the one in front.
    ely_ui::on_open(cx, |path, window, cx| match ely_office::shared::Handle::<Viewer>::joined(cx).ok().and_then(|shared| shared.front(window, cx)) {
        Some(front) => front.update(cx, |viewer, cx| viewer.open_file(path, cx)),
        None => log::error!("pdf: a file came with no window open"),
    });
    root
}

/// Another window over the first one's engine (W.1b).
pub fn more(cx: &mut App, _: bool) -> std::io::Result<ely_ui::windows::Build> {
    let shared = ely_office::shared::Handle::<Viewer>::joined(cx)?;
    Ok(Box::new(move |window, cx| {
        let viewer = viewer(move |cx| Core::join(shared, cx), cx);
        root(&viewer, window, cx)
    }))
}

/// A viewer over `core` that keeps points and saves.
pub(crate) fn viewer(core: impl FnOnce(&mut Context<Viewer>) -> Core<Viewer>, cx: &mut App) -> Entity<Viewer> {
    cx.new(|cx| {
        let mut host = Viewer::new(core(cx), cx);
        // Recovery points, crash return, autosave (§6.2, §6.3).
        ely_office::Recovering::start_recovery(&mut host, cx);
        <Viewer as ely_office::Autosaving>::start_autosave(cx);
        host
    })
}

/// The window's root, its home, and its close asking first.
pub(crate) fn root(viewer: &Entity<Viewer>, window: &mut Window, cx: &mut App) -> Entity<Root> {
    let root = ely_ui::document_root(AppId::Pdf, viewer.clone().into(), &commands::FILE, crate::keys::menus(cx), window, cx);
    viewer.update(cx, |viewer, cx| {
        viewer.core.root = root.downgrade();
        viewer.own_window(window, cx);
        window.focus(&viewer.core.focus, cx);
    });
    let closing = viewer.clone();
    ely_gpui_component::shell::guard_close(window, cx, move |window, cx| {
        closing.update(cx, |viewer, cx| viewer.should_close(window, cx))
    });
    root
}

impl Viewer {
    pub fn new(core: Core<Self>, cx: &mut Context<Self>) -> Self {
        let (this, weak) = (cx.entity(), cx.weak_entity());
        Viewer {
            core,
            side: cx.new(|cx| crate::side::Side::new(&this, cx)),
            sidebar_tab: None,
            ask: None,
            edit_panel: cx.new(|_| crate::editing::EditPanel::new(weak.clone())),
            note_panel: cx.new(|_| crate::notes::NotePanel::new(weak.clone())),
            preview: None,
            retired: Default::default(),
            find: None,
            naming: None,
            props: None,
            overlay: None,
            removal: None,
            secure: None,
            signer: None,
            making: None,
            signs_open: false,
            exporting: None,
            repair_open: false,
            finds: 0,
        }
    }

    pub fn text(cx: &App, key: &str, args: &[(&str, &str)]) -> SharedString {
        ely_ui::i18n::text(cx, key, args)
    }

    /// The active tab's view.
    /// Says which tool is in hand and how to leave it.
    fn tool_hint(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(view) = self.active_view() else {
            return gpui::div().into_any_element();
        };
        let key = match view.read(cx).tool {
            crate::content::Tool::Highlight => "pdf.tool.highlight",
            crate::content::Tool::Underline => "pdf.tool.underline",
            crate::content::Tool::StrikeOut => "pdf.tool.strikeout",
            crate::content::Tool::Square => "pdf.tool.square",
            crate::content::Tool::Circle => "pdf.tool.circle",
            crate::content::Tool::Line => "pdf.tool.line",
            crate::content::Tool::Ink => "pdf.tool.ink",
            crate::content::Tool::Stamp => "pdf.tool.stamp",
            crate::content::Tool::Note => "pdf.tool.note",
            _ => return gpui::div().into_any_element(),
        };
        let name = Self::text(cx, key, &[]);
        let leave = Self::text(cx, "pdf.tool.leave", &[]);
        gpui::div()
            .absolute()
            .bottom(gpui::px(12.0))
            .left(gpui::px(0.0))
            .right(gpui::px(0.0))
            .flex()
            .justify_center()
            .child(
                gpui::div()
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .bg(gpui::rgba(0x2563ebee))
                    .text_color(gpui::white())
                    .text_sm()
                    .child(format!("{name} · {leave}")),
            )
            .into_any_element()
    }

    pub fn active_view(&self) -> Option<Entity<PdfView>> {
        self.active_tab().map(|tab| tab.view.clone())
    }

    /// Runs `change` on the active view.
    pub fn on_view(&self, change: impl FnOnce(&mut PdfView, &mut Context<PdfView>), cx: &mut App) {
        if let Some(view) = self.active_view() {
            view.update(cx, change);
        }
    }

    /// Asks for files; each opens in its own tab.
    pub fn open_picked(&mut self, _: &commands::Open, _: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let picked = match picked.await {
                Ok(Ok(paths)) => Ok(paths),
                Ok(Err(error)) => Err(error.to_string()),
                Err(error) => Err(error.to_string()),
            };
            let done = this.update(cx, |viewer, cx| match picked {
                Ok(Some(paths)) => paths.into_iter().for_each(|path| viewer.open_file(path, cx)),
                Ok(None) => log::info!("pdf: the open panel was cancelled"),
                Err(error) => viewer.panel_failed(&error, cx),
            });
            if done.is_err() {
                log::info!("pdf: the viewer closed before the panel");
            }
        })
        .detach();
    }

    fn status(&self, cx: &mut Context<Self>) -> StatusBar {
        StatusBar::new().left(self.file_item(cx))
    }

    /// A folded left panel leaves a handle to bring it back; the right one
    /// peeks from its own edge.
    fn with_side_handle(&self, body: gpui::AnyElement, cx: &mut Context<Self>) -> gpui::AnyElement {
        if self.active_view().is_none() || ely_ui::settings::panels::shown(true, cx) {
            return body;
        }
        let show = IconButton::new("pdf-side-show", IconName::Pin)
            .size(ControlSize::Sm)
            .variant(ButtonVariant::Ghost)
            .tooltip(Self::text(cx, "pdf.side.show", &[]))
            .on_click(|_, window, cx| {
                ely_ui::settings::panels::show(true, true, cx);
                window.refresh();
            });
        div()
            .relative()
            .size_full()
            .child(body)
            .child(div().absolute().left_0().top_2().debug_selector(|| "pdf-side-show".into()).child(show))
            .into_any_element()
    }
}

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.retired.release(window);
        let title = self.active_tab().map_or_else(|| AppId::Pdf.name().into(), |tab| tab.name.clone());
        let body = match (self.stopped_page(cx), self.active_view()) {
            (Some(page), _) => page,
            (None, Some(view)) => view.into_any_element(),
            (None, None) => self.failed_page(cx).unwrap_or_else(|| {
                EmptyState::new("pdf-empty", IconName::File, Self::text(cx, "command.blocked.no_document", &[])).into_any_element()
            }),
        };
        let shell = Shell::new(title, &self.core.focus)
            .tabs(self.tab_strip(cx))
            .toolbar(self.page_toolbar(cx))
            .left(self.active_view().map(|_| self.side.clone().into()))
            .right(self.active_view().and_then(|view| view.read(cx).panel_aim()).map(|aim| match aim {
                crate::content::Aim::Note(_) => self.note_panel.clone().into(),
                _ => self.edit_panel.clone().into(),
            }))
            .status(self.status(cx))
            .children(self.find_bar(cx))
            .child(self.with_side_handle(body, cx));
        // Esc leaves a tool from pages and panel alike.
        let editing = self.active_view().is_some_and(|view| view.read(cx).tool != crate::content::Tool::Read);
        let context = match editing {
            true => format!("{} {}", commands::CONTEXT, crate::writes::EDITING),
            false => commands::CONTEXT.to_string(),
        };
        let root = div()
            .size_full()
            .relative()
            .key_context(context.as_str())
            .track_focus(&self.core.focus)
            .on_action(cx.listener(|viewer, _: &commands::New, _, cx| viewer.new_blank(cx)))
            .on_action(cx.listener(Self::open_picked))
            .on_action(cx.listener(Self::on_save))
            .on_action(cx.listener(Self::on_save_as))
            .on_action(cx.listener(Self::on_export))
            .on_action(cx.listener(Self::on_print))
            .on_action(cx.listener(Self::on_close_tab))
            .child(shell)
            .child(self.tool_hint(cx))
            .children(self.core_dialog(cx))
            .children(self.tab_menu(cx))
            .children(self.ask_element(cx))
            .children(self.preview_element(cx))
            .children(self.naming_element(cx))
            .children(self.props_element(cx))
            .children(self.overlay_element(cx))
            .children(self.removal_element(cx))
            .children(self.secure_element(cx))
            .children(self.sign_element(cx))
            .children(self.visible_element(cx))
            .children(self.signs_element(cx))
            .children(self.export_element(cx))
            .children(self.repair_element(cx));
        let root = crate::writes::on(crate::organize::on(crate::keys::on(root, cx), cx), cx);
        crate::document::on(crate::marking::on(root, cx), cx)
    }
}
