//! The shim's text and object calls (PDF-03, PDF-04).

use std::{
    ffi::{c_char, c_int},
    io, ptr,
};

use ely_ipc::{Pack, Unpack};
use ely_pdf_engine::proto::tag;

use crate::ffi::{Context, Document, Mupdf, Open, checked, page, text};

unsafe extern "C" {
    fn ely_text_blocks(ctx: *mut Context, doc: *mut Document, page: c_int, data: *mut *mut u8, len: *mut usize) -> c_int;
    fn ely_objects(ctx: *mut Context, doc: *mut Document, page: c_int, data: *mut *mut u8, len: *mut usize) -> c_int;
    fn ely_put_text(
        ctx: *mut Context,
        doc: *mut Document,
        page: c_int,
        block: c_int,
        expected: *const c_char,
        text: *const c_char,
        font: *const c_char,
        size: f32,
        rgb: c_int,
        bx: *const f32,
        from: c_int,
        to: c_int,
        bold: c_int,
        italic: c_int,
        underline: c_int,
        password: *const c_char,
        scale: f32,
        missing: *mut c_int,
        grew: *mut c_int,
        pixels: *mut *mut u8,
        w: *mut c_int,
        h: *mut c_int,
    ) -> c_int;
    fn ely_font_names(ctx: *mut Context, paths: *const c_char, data: *mut *mut u8, len: *mut usize) -> c_int;
    fn ely_page_numbers(ctx: *mut Context, doc: *mut Document, spec: *const c_char) -> c_int;
    fn ely_watermark(ctx: *mut Context, doc: *mut Document, spec: *const c_char) -> c_int;
    fn ely_drop_marked(ctx: *mut Context, doc: *mut Document, key: *const c_char) -> c_int;
    fn ely_remove_watermarks(ctx: *mut Context, doc: *mut Document, spec: *const c_char) -> c_int;
    fn ely_watermark_scan(ctx: *mut Context, doc: *mut Document, data: *mut *mut u8, len: *mut usize) -> c_int;
    fn ely_place(
        ctx: *mut Context,
        doc: *mut Document,
        page: c_int,
        index: c_int,
        t: *const f32,
        drop: c_int,
        path: *const c_char,
    ) -> c_int;
    fn ely_move_text(ctx: *mut Context, doc: *mut Document, page: c_int, block: c_int, expected: *const c_char, dx: f32, dy: f32) -> c_int;
    fn ely_add_image(ctx: *mut Context, doc: *mut Document, page: c_int, path: *const c_char, rect: *const f32) -> c_int;
}

/// New text and where it goes.
pub struct Writing {
    /// The block replaced, or none for new text.
    pub block: Option<usize>,
    pub expected: String,
    pub text: String,
    pub font: String,
    pub size: f32,
    pub rgb: u32,
    /// Page space: left, top, width.
    pub bx: [f32; 3],
    /// The part of the block replaced, in its own characters; whole when none.
    pub range: Option<(usize, usize)>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

/// What a text write did.
pub enum Wrote {
    Done,
    /// A character the font cannot draw; nothing changed.
    Missing(char),
    /// The document's own font cannot write; nothing changed.
    Unwritable,
    /// The would-be result: BGRA, size, and whether it grew.
    Preview(Vec<u8>, (u32, u32), bool),
}

fn number(value: usize) -> io::Result<c_int> {
    c_int::try_from(value).map_err(|_| io::Error::other("a number too large"))
}

impl Mupdf {
    pub fn text_blocks(&self, doc: &Open, at: usize) -> io::Result<Vec<u8>> {
        let at = page(at)?;
        self.owned(|data, len| unsafe { ely_text_blocks(self.ctx, doc.0, at, data, len) })
    }

    pub fn objects(&self, doc: &Open, at: usize) -> io::Result<Vec<u8>> {
        let at = page(at)?;
        self.owned(|data, len| unsafe { ely_objects(self.ctx, doc.0, at, data, len) })
    }

    /// Family names of font files, one path a line.
    pub fn font_names(&self, paths: &str) -> io::Result<Vec<u8>> {
        let paths = text(paths)?;
        self.owned(|data, len| unsafe { ely_font_names(self.ctx, paths.as_ptr(), data, len) })
    }

    /// Draws page numbers; `spec` is the shim's JSON.
    pub fn page_numbers(&self, doc: &Open, spec: &str) -> io::Result<()> {
        let spec = text(spec)?;
        checked(unsafe { ely_page_numbers(self.ctx, doc.0, spec.as_ptr()) }).map(|_| ())
    }

    /// Draws a text watermark; `spec` is the shim's JSON.
    pub fn watermark(&self, doc: &Open, spec: &str) -> io::Result<()> {
        let spec = text(spec)?;
        checked(unsafe { ely_watermark(self.ctx, doc.0, spec.as_ptr()) }).map(|_| ())
    }

    /// Takes off the streams `key` marks.
    pub fn drop_marked(&self, doc: &Open, key: &str) -> io::Result<()> {
        let key = text(key)?;
        checked(unsafe { ely_drop_marked(self.ctx, doc.0, key.as_ptr()) }).map(|_| ())
    }

    /// Takes off a document's own watermarks; `spec` is the shim's JSON.
    pub fn remove_watermarks(&self, doc: &Open, spec: &str) -> io::Result<()> {
        let spec = text(spec)?;
        checked(unsafe { ely_remove_watermarks(self.ctx, doc.0, spec.as_ptr()) }).map(|_| ())
    }

    /// What the document holds that looks like a watermark; JSON.
    pub fn watermark_scan(&self, doc: &Open) -> io::Result<Vec<u8>> {
        self.owned(|data, len| unsafe { ely_watermark_scan(self.ctx, doc.0, data, len) })
    }

    /// Writes `w` on page `at`; a positive `scale` only previews.
    pub fn put_text(&self, doc: &Open, at: usize, w: &Writing, password: &str, scale: f32) -> io::Result<Wrote> {
        let block = w.block.map_or(Ok(-1), number)?;
        let (expected, words, font) = (text(&w.expected)?, text(&w.text)?, text(&w.font)?);
        let password = text(password)?;
        let rgb = c_int::try_from(w.rgb & 0xff_ffff).map_err(io::Error::other)?;
        let (from, to) = match w.range {
            Some((from, to)) => (number(from)?, number(to)?),
            None => (0, -1),
        };
        let (mut missing, mut grew, mut pixels, mut width, mut height) = (0, 0, ptr::null_mut(), 0, 0);
        let status = checked(unsafe {
            ely_put_text(
                self.ctx,
                doc.0,
                page(at)?,
                block,
                expected.as_ptr(),
                words.as_ptr(),
                font.as_ptr(),
                w.size,
                rgb,
                w.bx.as_ptr(),
                from,
                to,
                c_int::from(w.bold),
                c_int::from(w.italic),
                c_int::from(w.underline),
                password.as_ptr(),
                scale,
                &mut missing,
                &mut grew,
                &mut pixels,
                &mut width,
                &mut height,
            )
        })?;
        if status == 3 {
            return Ok(Wrote::Unwritable);
        }
        if status == 2 {
            let missing = u32::try_from(missing).ok().and_then(char::from_u32);
            return Ok(Wrote::Missing(missing.ok_or_else(|| io::Error::other("a missing glyph out of range"))?));
        }
        if scale <= 0.0 {
            return Ok(Wrote::Done);
        }
        let size = (u32::try_from(width).map_err(io::Error::other)?, u32::try_from(height).map_err(io::Error::other)?);
        let bytes = unsafe { std::slice::from_raw_parts(pixels, size.0 as usize * size.1 as usize * 4) }.to_vec();
        self.free(pixels);
        Ok(Wrote::Preview(bytes, size, grew != 0))
    }

    /// Moves draw `index` by page-space `t`, swaps or drops it.
    pub fn place(&self, doc: &Open, at: usize, index: usize, t: [f32; 6], drop: bool, swap: Option<&str>) -> io::Result<()> {
        let swap = swap.map(text).transpose()?;
        let path = swap.as_ref().map_or(ptr::null(), |path| path.as_ptr());
        let index = number(index)?;
        checked(unsafe { ely_place(self.ctx, doc.0, page(at)?, index, t.as_ptr(), c_int::from(drop), path) }).map(|_| ())
    }

    /// Moves text block `block` by page-space `by`, as drawn.
    pub fn move_text(&self, doc: &Open, at: usize, (block, expected): (usize, &str), by: (f32, f32)) -> io::Result<()> {
        let expected = text(expected)?;
        checked(unsafe { ely_move_text(self.ctx, doc.0, page(at)?, number(block)?, expected.as_ptr(), by.0, by.1) }).map(|_| ())
    }

    /// Draws the image at `path` into page-space `rect`.
    pub fn add_image(&self, doc: &Open, at: usize, path: &str, rect: [f32; 4]) -> io::Result<()> {
        let path = text(path)?;
        checked(unsafe { ely_add_image(self.ctx, doc.0, page(at)?, path.as_ptr(), rect.as_ptr()) }).map(|_| ())
    }
}

impl crate::Worker {
    /// Family names of font files; no document.
    pub(crate) fn font_names(&mut self, ask: &mut Unpack) -> io::Result<Vec<u8>> {
        let paths = ask.str()?;
        self.mupdf.font_names(&paths)
    }

    /// Draws page numbers, a watermark, or takes marks off; one step each.
    pub(crate) fn overlay(&mut self, kind: u8, id: u64, ask: &mut Unpack) -> io::Result<String> {
        let spec = ask.str()?;
        let doc = self.docs.get_mut(&id).ok_or_else(|| io::Error::other(format!("no document {id}")))?;
        let done = match kind {
            tag::PAGE_NUMBERS => self.mupdf.page_numbers(&doc.open, &spec),
            tag::WATERMARK => self.mupdf.watermark(&doc.open, &spec),
            tag::DROP_MARKED => self.mupdf.drop_marked(&doc.open, &spec),
            _ => self.mupdf.remove_watermarks(&doc.open, &spec),
        };
        done?;
        self.edits += 1;
        let made = Some(self.edits);
        doc.sync(&self.mupdf, made)?;
        Ok(doc.mark())
    }

    /// Writes or previews text; a missing glyph changes nothing.
    pub(crate) fn put_text(&mut self, id: u64, ask: &mut Unpack) -> io::Result<Vec<u8>> {
        let at = ask.u64()? as usize;
        let block = usize::try_from(ask.i64()?).ok();
        let (expected, text, font) = (ask.str()?, ask.str()?, ask.str()?);
        let size = f32::from_bits(ask.u64()? as u32);
        let rgb = ask.u64()? as u32;
        let mut bx = [0f32; 3];
        for value in &mut bx {
            *value = f32::from_bits(ask.u64()? as u32);
        }
        let scale = f32::from_bits(ask.u64()? as u32);
        let (from, to) = (ask.i64()?, ask.i64()?);
        let range = (to >= 0).then(|| (usize::try_from(from).unwrap_or(0), to as usize));
        let (bold, italic, underline) = (ask.u64()? != 0, ask.u64()? != 0, ask.u64()? != 0);
        let writing = Writing { block, expected, text, font, size, rgb, bx, range, bold, italic, underline };
        let doc = self.docs.get_mut(&id).ok_or_else(|| io::Error::other(format!("no document {id}")))?;
        let wrote = self.mupdf.put_text(&doc.open, at, &writing, &doc.password, scale);
        if matches!(wrote, Ok(Wrote::Done)) {
            self.edits += 1;
        }
        let made = matches!(wrote, Ok(Wrote::Done)).then_some(self.edits);
        doc.sync(&self.mupdf, made)?;
        Ok(match wrote? {
            Wrote::Done => Pack::new().u64(0).str(&doc.mark()).bytes(),
            Wrote::Missing(c) => Pack::new().u64(2).u64(u64::from(c)).bytes(),
            Wrote::Unwritable => Pack::new().u64(3).bytes(),
            Wrote::Preview(pixels, (w, h), grew) => {
                Pack::new().u64(1).u64(u64::from(w)).u64(u64::from(h)).u64(u64::from(grew)).blob(&pixels).bytes()
            }
        })
    }
}
