# NOTICE

Elypdf-enhanced is a derivative work of **ElyOffice** by Yang Zhang.

- Original project: <https://github.com/ELY-Open-Source/ElyOffice>
- Original licence: MIT (see [LICENSE](LICENSE))

## What changed

Elypdf-enhanced keeps only the PDF application and the shared libraries it needs, and adds or
changes the following:

- A simplified menu bar: the *View*, *Pages* and *Form* menus were removed. Page commands live on
  the thumbnail context menu; the side panels fold from their own buttons.
- Page operations gained dialogs: insert blank pages (before/after, any count), insert from file
  (before/after), rotate (direction, range, odd/even, orientation), crop with a draggable preview
  and a page range, extract with a range and an option to delete the pages afterwards.
- Copy and paste pages, within a file and across files.
- Text editing works on a selected range of characters on the page, with every installed system
  font, and bold / italic / underline.
- Annotation shapes can be clicked and edited: fill, hollow, line width, line style, rotation.
- Page numbers and watermarks, with a watermark remover.
- Hand-tool scrolling, an I-beam over text, and middle-click auto-scroll.
- Thumbnail zoom with `Ctrl` + mouse wheel.
- Printing goes straight to the system dialog, after a page-range prompt.
- A detailed operation log that can be exported.
- The interface ships in English and Simplified Chinese only.
- The application is named **Elypdf-enhanced** and updates from its own releases.

## Licence

This project is distributed under the same MIT licence as the original. The copyright notice of the
original author is preserved in [LICENSE](LICENSE).

Third-party components — MuPDF, GPUI, the Ely component library and the crates this depends on —
keep their own licences; see [docs/licenses.md](docs/licenses.md).
