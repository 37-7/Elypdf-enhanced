//! Watermarks and page numbers drawn over pages (PDF-09, PDF-10).

use std::io;

use ely_ipc::Unpack;

use crate::client::{Doc, Worker};
use crate::proto::tag;

impl Worker {
    /// Adds page numbers; `spec` is the worker's JSON; the mark.
    pub fn page_numbers(&mut self, doc: Doc, spec: &str) -> io::Result<String> {
        Unpack::new(&self.request(tag::PAGE_NUMBERS, &self.on(&doc)?.str(spec).bytes())?).str()
    }

    /// Adds a text watermark; `spec` is the worker's JSON; the mark.
    pub fn watermark(&mut self, doc: Doc, spec: &str) -> io::Result<String> {
        Unpack::new(&self.request(tag::WATERMARK, &self.on(&doc)?.str(spec).bytes())?).str()
    }

    /// Takes off the streams `key` marks: Ely's own watermarks or numbers.
    pub fn drop_marked(&mut self, doc: Doc, key: &str) -> io::Result<String> {
        Unpack::new(&self.request(tag::DROP_MARKED, &self.on(&doc)?.str(key).bytes())?).str()
    }

    /// Takes off a document's own watermarks; `spec` is the worker's JSON.
    pub fn remove_watermarks(&mut self, doc: Doc, spec: &str) -> io::Result<String> {
        Unpack::new(&self.request(tag::REMOVE_WATERMARKS, &self.on(&doc)?.str(spec).bytes())?).str()
    }
}
