//! Watermarks and page numbers drawn over pages (PDF-09, PDF-10).

use std::io;

use ely_ipc::Unpack;
use serde_json::Value;

use crate::client::{Doc, Worker};
use crate::proto::tag;

/// One object drawn in the same place on more than one page.
#[derive(Clone, Debug, PartialEq)]
pub struct Repeat {
    /// The indirect object number.
    pub obj: u64,
    /// A form XObject rather than an image.
    pub form: bool,
    pub rect: [f32; 4],
    pub pages: Vec<usize>,
}

/// What a document holds that looks like a watermark.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Watermarks {
    /// Watermark annotations: page, id, rect.
    pub annots: Vec<(usize, u64, [f32; 4])>,
    /// Layers named for a watermark.
    pub layers: Vec<String>,
    /// Pages with a watermark Ely itself wrote.
    pub ours: Vec<usize>,
    /// The same object in the same place on more than one page.
    pub repeat: Vec<Repeat>,
}

fn rect_of(value: &Value) -> Option<[f32; 4]> {
    let list = value.as_array()?;
    Some([list.first()?.as_f64()? as f32, list.get(1)?.as_f64()? as f32, list.get(2)?.as_f64()? as f32, list.get(3)?.as_f64()? as f32])
}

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

    /// What the document holds that looks like a watermark, to choose from.
    pub fn watermark_scan(&mut self, doc: Doc) -> io::Result<Watermarks> {
        let reply = self.request(tag::WATERMARK_SCAN, &self.on(&doc)?.bytes())?;
        let root: Value = serde_json::from_slice(&reply).map_err(io::Error::other)?;
        Ok(Watermarks {
            annots: root["annots"]
                .as_array()
                .map(|list| {
                    list.iter()
                        .filter_map(|one| Some((one["page"].as_u64()? as usize, one["id"].as_u64()?, rect_of(&one["rect"])?)))
                        .collect()
                })
                .unwrap_or_default(),
            layers: root["layers"].as_array().map(|list| list.iter().filter_map(|one| one.as_str().map(str::to_string)).collect()).unwrap_or_default(),
            ours: root["ours"].as_array().map(|list| list.iter().filter_map(|one| one.as_u64().map(|page| page as usize)).collect()).unwrap_or_default(),
            repeat: root["repeat"]
                .as_array()
                .map(|list| {
                    list.iter()
                        .filter_map(|one| {
                            Some(Repeat {
                                obj: one["obj"].as_u64()?,
                                form: one["form"].as_u64().unwrap_or(0) != 0,
                                rect: rect_of(&one["rect"])?,
                                pages: one["pages"].as_array()?.iter().filter_map(|page| page.as_u64().map(|page| page as usize)).collect(),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default(),
        })
    }
}
