# Elypdf-enhanced

**A fast, offline PDF reader and editor for Windows — with the tools you actually use.**

<!-- Brand image goes here: docs/brand/logo.png -->

[![License: MIT](https://img.shields.io/badge/license-MIT-3d7fe5.svg)](LICENSE)
![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux-6b7280)
![Built with Rust](https://img.shields.io/badge/built%20with-Rust%20%2B%20GPUI-dea584)

---

## Why this exists

Most PDF readers are either slow and bloated, or fast but barely editable. **Elypdf-enhanced** is
built for people who read a lot *and* need to fix things: it opens large files instantly, keeps
memory use low, and puts real editing tools one click away.

No account. No cloud. No telemetry. Everything happens on your machine.

## Highlights

### Reading

- **Opens fast** — a native Rust + GPUI application, not an Electron wrapper
- **Hand tool & text selection** — drag blank paper to scroll, drag over text to select it, or
  middle-click and move the mouse to auto-scroll
- **Thumbnail sidebar** — `Ctrl` + mouse wheel resizes the previews from a single column to a grid
- **Collapsible side panels** — both the left and right panels fold away with one click
- **Find, zoom, page navigation** with keyboard shortcuts

### Editing text — the way it should work

Select the exact words you want to change, right on the page. The side panel shows **only those
words**, and you can change their content, font, size, colour, **bold, italic and underline**.

- **Every installed system font** is available (read in the background, so the list never freezes
  the window), and only the glyphs you use are embedded — files stay small
- **Alt + drag** moves a whole paragraph; **click** a paragraph to edit all of it
- Ligatures are handled safely: a selection that splits one is rewritten whole, never lost

### Pages

- **Insert blank pages** — before or after the current page, any number at once
- **Insert pages from another PDF** — before or after
- **Copy / paste pages** — within one file, or across several open files
- **Rotate** — clockwise, counter-clockwise or 180°, by current page, range, all, odd/even, or
  landscape/portrait
- **Crop** — a live preview you can drag the edges of, with a page range and a preview page picker
- **Extract** — by range, with an option to delete the pages afterwards, and the new file opens
  immediately
- **Delete, reorder, split**

### Annotations

Draw highlights, underlines, strike-outs, notes, stamps, rectangles, ellipses, lines and freehand
ink. **Click any of them to edit it**: fill colour, hollow or solid, line width, line style
(solid / dashed / dotted), and rotate.

### Page numbers & watermarks

- **Page numbers** — header or footer, left / centre / right; Arabic, Roman or alphabetic; start
  number, prefix, suffix, size, colour, margin, and "skip the first page"
- **Watermarks** — text, size, angle, opacity, colour
- **Remove watermarks** — watermark annotations and layers named for a watermark

### Extras

- **Detailed log** — turn it on from the *Document* menu and export it; every operation is
  recorded with timings, which makes problems easy to diagnose
- **Print** — choose the page range, then the system print dialog opens at once (no slow preview)
- **Paste a picture** straight from the clipboard
- **English and 简体中文** interface

## Screenshots

<!-- Add screenshots to docs/brand/ and reference them here -->

## Install

Grab the latest installer from
[**Releases**](https://github.com/37-7/Elypdf-enhanced/releases) and run it.

To build from source you need Rust 1.100+, a C toolchain, and MuPDF built from the pinned
revision — see [`docs/`](docs) for the full build notes.

```powershell
cargo build -p ely-pdf -p ely-pdf-worker --release
```

## Keyboard & mouse

| Action | How |
| --- | --- |
| Scroll the page | Drag blank paper, or the mouse wheel |
| Auto-scroll | Middle-click, then move the mouse |
| Select text | Drag over the text |
| Resize thumbnails | `Ctrl` + mouse wheel over the sidebar |
| Copy / paste pages | Right-click a thumbnail |
| Move a paragraph | `Alt` + drag it |
| Print | `Ctrl` + `P` |

## FAQ

**Does it need an internet connection?**
No. Nothing is uploaded, and no account is needed.

**Will editing bloat my file?**
No — fonts are subset to the glyphs actually used.

**Can it remove any watermark?**
It removes watermark annotations and switches off layers named for a watermark. A watermark
baked into the page content as a repeated image is not detected.

## Credits

Elypdf-enhanced is a fork of the PDF application from
[**ElyOffice**](https://github.com/ELY-Open-Source/ElyOffice) by Yang Zhang, used under the MIT
licence. See [NOTICE.md](NOTICE.md).

## Licence

MIT — see [LICENSE](LICENSE). Third-party components keep their own licences; see
[docs/licenses.md](docs/licenses.md).
