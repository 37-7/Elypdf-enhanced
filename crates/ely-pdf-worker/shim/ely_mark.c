/* Watermarks and page numbers: text drawn over pages, and taking it off
   again (PDF-09, PDF-10). */

#include <math.h>
#include <string.h>

#include "ely_shim.h"

/* A quarter turn in radians. */
#define ELY_PI 3.14159265358979f

/* The box a page shows, in user space, and how far it is turned. */
static fz_rect shown_box(fz_context *ctx, pdf_page *page, int *turns)
{
	pdf_obj *obj = pdf_dict_get_inheritable(ctx, page->obj, PDF_NAME(CropBox));
	fz_rect box;
	int rotate;
	if (!obj)
		obj = pdf_dict_get_inheritable(ctx, page->obj, PDF_NAME(MediaBox));
	box = obj ? pdf_to_rect(ctx, obj) : fz_make_rect(0, 0, 612, 792);
	rotate = pdf_to_int(ctx, pdf_dict_get_inheritable(ctx, page->obj, PDF_NAME(Rotate)));
	*turns = ((rotate / 90) % 4 + 4) % 4;
	return box;
}

/* `text` as code points. */
static int runes_of(fz_context *ctx, const char *text, int **out)
{
	int n = 0, c;
	const char *s;
	for (s = text; *s; n++)
		s += fz_chartorune(&c, s);
	*out = fz_malloc_array(ctx, n + 1, int);
	for (n = 0, s = text; *s; n++)
		s += fz_chartorune(&(*out)[n], s);
	return n;
}

/* Draws `text` on `page`, turned `angle` radians about `at` in user
   space; `mode` says whether `at` is the text's start (0), its middle (1)
   or its end (2). The new stream is marked `key`, so it can be taken off
   again. Returns the rune the font cannot draw, or 0. */
static int draw_mark(fz_context *ctx, pdf_document *pdf, pdf_page *page, const char *text, const char *font, float size,
	int rgb, float alpha, float angle, fz_point at, int mode, const char *key)
{
	ely_pen pen;
	fz_buffer *buf = NULL;
	int *u = NULL, n, i, bad = 0;
	char name[32];
	float wide = 0, c = cosf(angle), s = sinf(angle);
	memset(&pen, 0, sizeof pen);
	fz_var(buf);
	fz_var(u);
	n = runes_of(ctx, text, &u);
	fz_try(ctx)
	{
		if (ely_choose_pen(ctx, font, NULL, page, 0, 0, &pen) < 0)
			fz_throw(ctx, FZ_ERROR_ARGUMENT, "no font %s", font);
		for (i = 0; i < n; i++)
		{
			if (!ely_pen_has(ctx, &pen, u[i]))
			{
				bad = u[i];
				break;
			}
			wide += ely_pen_advance(ctx, &pen, u[i], size);
		}
		if (!bad)
		{
			if (mode == 1)
			{
				at.x -= wide / 2 * c;
				at.y -= wide / 2 * s;
			}
			else if (mode == 2)
			{
				at.x -= wide * c;
				at.y -= wide * s;
			}
			ely_pen_resource(ctx, pdf, page, &pen, u, n, name, sizeof name);
			buf = fz_new_buffer(ctx, 256);
			fz_append_string(ctx, buf, "q\n");
			if (alpha < 1)
			{
				pdf_obj *gs = pdf_new_dict(ctx, pdf, 2);
				char gsname[32];
				pdf_dict_put_real(ctx, gs, PDF_NAME(ca), alpha);
				pdf_dict_put_real(ctx, gs, PDF_NAME(CA), alpha);
				ely_add_resource(ctx, page->obj, PDF_NAME(ExtGState), "ElyGS", gs, gsname, sizeof gsname);
				pdf_drop_obj(ctx, gs);
				fz_append_printf(ctx, buf, "/%s gs\n", gsname);
			}
			fz_append_printf(ctx, buf, "BT /%s %g Tf %g %g %g rg %g %g %g %g %g %g Tm <", name, size,
				((rgb >> 16) & 255) / 255.0f, ((rgb >> 8) & 255) / 255.0f, (rgb & 255) / 255.0f,
				c, s, -s, c, at.x, at.y);
			for (i = 0; i < n; i++)
				ely_pen_code(ctx, buf, &pen, u[i]);
			fz_append_string(ctx, buf, "> Tj ET\nQ\n");
			{
				pdf_obj *added = ely_append_content(ctx, pdf, page->obj, buf);
				pdf_dict_puts(ctx, added, key, PDF_TRUE);
			}
		}
	}
	fz_always(ctx)
	{
		ely_drop_pen(ctx, &pen);
		fz_drop_buffer(ctx, buf);
		fz_free(ctx, u);
	}
	fz_catch(ctx)
		fz_rethrow(ctx);
	return bad;
}

/* A page number as `format` spells it: arabic, roman, alpha. */
static void spell_number(fz_context *ctx, fz_buffer *buf, int n, const char *format)
{
	if (!strcmp(format, "roman") || !strcmp(format, "roman-lower"))
	{
		static const int values[] = { 1000, 900, 500, 400, 100, 90, 50, 40, 10, 9, 5, 4, 1 };
		static const char *upper[] = { "M", "CM", "D", "CD", "C", "XC", "L", "XL", "X", "IX", "V", "IV", "I" };
		int i;
		if (n <= 0)
		{
			fz_append_string(ctx, buf, "0");
			return;
		}
		for (i = 0; i < 13 && n > 0; i++)
			while (n >= values[i])
			{
				if (!strcmp(format, "roman-lower"))
				{
					const char *w = upper[i];
					for (; *w; w++)
						fz_append_byte(ctx, buf, (*w >= 'A' && *w <= 'Z') ? *w + 32 : *w);
				}
				else
					fz_append_string(ctx, buf, upper[i]);
				n -= values[i];
			}
		return;
	}
	if (!strcmp(format, "alpha") || !strcmp(format, "alpha-lower"))
	{
		char word[8];
		int at = 0;
		if (n <= 0)
		{
			fz_append_string(ctx, buf, "0");
			return;
		}
		while (n > 0 && at < 7)
		{
			word[at++] = (char)('A' + ((n - 1) % 26));
			n = (n - 1) / 26;
		}
		while (at > 0)
		{
			char ch = word[--at];
			fz_append_byte(ctx, buf, !strcmp(format, "alpha-lower") ? ch + 32 : ch);
		}
		return;
	}
	fz_append_printf(ctx, buf, "%d", n);
}

/* The pages `spec` names: a list, or every page. */
static int *pages_of(fz_context *ctx, fz_json *spec, int count, int *out)
{
	fz_json *list = ely_member(ctx, spec, "pages", FZ_JSON_ARRAY);
	int *pages = fz_malloc_array(ctx, count + 1, int);
	int n = 0, i;
	if (list)
	{
		for (i = 0; i < fz_json_array_length(ctx, list) && n < count; i++)
		{
			fz_json *one = fz_json_array_get(ctx, list, i);
			int page = one && one->type == FZ_JSON_NUMBER ? (int)one->u.number : -1;
			if (page >= 0 && page < count)
				pages[n++] = page;
		}
	}
	else
	{
		for (i = 0; i < count; i++)
			pages[n++] = i;
	}
	*out = n;
	return pages;
}

/* The string `key` holds, or `fallback`. */
static const char *string_of(fz_context *ctx, fz_json *spec, const char *key, const char *fallback)
{
	fz_json *value = ely_member(ctx, spec, key, FZ_JSON_STRING);
	return value ? value->u.string : fallback;
}

/* Whether `key` is true; absent is false. */
static int flag_of(fz_context *ctx, fz_json *spec, const char *key)
{
	fz_json *value = fz_json_object_get(ctx, spec, key);
	return value && value->type == FZ_JSON_TRUE;
}

/* Where a mark goes on a page, and how `at` relates to the text. */
static fz_point place_on(fz_context *ctx, pdf_page *page, const char *place, float margin, float size, int *mode)
{
	int turns;
	fz_rect box = shown_box(ctx, page, &turns);
	float w = box.x1 - box.x0, h = box.y1 - box.y0;
	fz_point at;
	if (turns & 1)
	{
		float swap = w;
		w = h;
		h = swap;
	}
	if (strstr(place, "left"))
	{
		at.x = box.x0 + margin;
		*mode = 0;
	}
	else if (strstr(place, "right"))
	{
		at.x = box.x0 + w - margin;
		*mode = 2;
	}
	else
	{
		at.x = box.x0 + w / 2;
		*mode = 1;
	}
	if (strstr(place, "header"))
		at.y = box.y0 + h - margin - size;
	else if (strstr(place, "footer"))
		at.y = box.y0 + margin;
	else
		at.y = box.y0 + h / 2;
	return at;
}

/* Adds page numbers; `json` names the pages and how they read. */
int ely_page_numbers(fz_context *ctx, fz_document *doc, const char *json)
{
	pdf_document *pdf = NULL;
	fz_pool *pool = NULL;
	int *pages = NULL, n = 0, begun = 0;
	fz_var(pdf);
	fz_var(pool);
	fz_var(pages);
	fz_try(ctx)
	{
		fz_json *spec, *start, *size, *rgb, *margin;
		const char *format, *place, *prefix, *suffix, *font;
		int count, first, i, skip;
		pdf = ely_pdf_of(ctx, doc);
		pool = fz_new_pool(ctx);
		spec = fz_parse_json(ctx, pool, json);
		count = pdf_count_pages(ctx, pdf);
		pages = pages_of(ctx, spec, count, &n);
		start = ely_member(ctx, spec, "start", FZ_JSON_NUMBER);
		size = ely_member(ctx, spec, "size", FZ_JSON_NUMBER);
		rgb = ely_member(ctx, spec, "rgb", FZ_JSON_NUMBER);
		margin = ely_member(ctx, spec, "margin", FZ_JSON_NUMBER);
		skip = flag_of(ctx, spec, "skip_first");
		format = string_of(ctx, spec, "format", "arabic");
		place = string_of(ctx, spec, "place", "footer-center");
		prefix = string_of(ctx, spec, "prefix", "");
		suffix = string_of(ctx, spec, "suffix", "");
		font = string_of(ctx, spec, "font", "helvetica");
		first = start ? (int)start->u.number : 1;
		pdf_begin_operation(ctx, pdf, "Add page numbers");
		begun = 1;
		for (i = 0; i < n; i++)
		{
			pdf_page *page = NULL;
			fz_buffer *words = NULL;
			fz_var(page);
			fz_var(words);
			fz_try(ctx)
			{
				float sz = size ? (float)size->u.number : 10.0f;
				int color = rgb ? (int)rgb->u.number : 0;
				float gap = margin ? (float)margin->u.number : 36.0f;
				int number = first + i;
				int mode = 1, bad;
				fz_point at;
				page = pdf_load_page(ctx, pdf, pages[i]);
				if (!(skip && pages[i] == 0))
				{
					words = fz_new_buffer(ctx, 32);
					fz_append_string(ctx, words, prefix);
					spell_number(ctx, words, number, format);
					fz_append_string(ctx, words, suffix);
					fz_terminate_buffer(ctx, words);
					at = place_on(ctx, page, place, gap, sz, &mode);
					bad = draw_mark(ctx, pdf, page, fz_string_from_buffer(ctx, words), font, sz, color, 1.0f, 0.0f, at, mode, "ElyPageNo");
					if (bad)
						fz_throw(ctx, FZ_ERROR_ARGUMENT, "the font cannot draw %c", bad);
				}
			}
			fz_always(ctx)
			{
				fz_drop_buffer(ctx, words);
				fz_drop_page(ctx, (fz_page *)page);
			}
			fz_catch(ctx)
				fz_rethrow(ctx);
		}
		pdf_end_operation(ctx, pdf);
		begun = 0;
	}
	fz_always(ctx)
	{
		fz_drop_pool(ctx, pool);
		fz_free(ctx, pages);
	}
	fz_catch(ctx)
		return ely_edit_failed(ctx, pdf, begun);
	return 0;
}

/* Adds a text watermark; `json` names the pages, the words and the look. */
int ely_watermark(fz_context *ctx, fz_document *doc, const char *json)
{
	pdf_document *pdf = NULL;
	fz_pool *pool = NULL;
	int *pages = NULL, n = 0, begun = 0;
	fz_var(pdf);
	fz_var(pool);
	fz_var(pages);
	fz_try(ctx)
	{
		fz_json *spec, *size, *rgb, *alpha, *angle;
		const char *text, *font;
		int count, i;
		pdf = ely_pdf_of(ctx, doc);
		pool = fz_new_pool(ctx);
		spec = fz_parse_json(ctx, pool, json);
		count = pdf_count_pages(ctx, pdf);
		pages = pages_of(ctx, spec, count, &n);
		text = string_of(ctx, spec, "text", "");
		font = string_of(ctx, spec, "font", "helvetica");
		size = ely_member(ctx, spec, "size", FZ_JSON_NUMBER);
		rgb = ely_member(ctx, spec, "rgb", FZ_JSON_NUMBER);
		alpha = ely_member(ctx, spec, "alpha", FZ_JSON_NUMBER);
		angle = ely_member(ctx, spec, "angle", FZ_JSON_NUMBER);
		if (!*text)
			fz_throw(ctx, FZ_ERROR_ARGUMENT, "no watermark text");
		pdf_begin_operation(ctx, pdf, "Add a watermark");
		begun = 1;
		for (i = 0; i < n; i++)
		{
			pdf_page *page = NULL;
			fz_var(page);
			fz_try(ctx)
			{
				int turns, bad;
				fz_rect box;
				float w, h, turn = angle ? (float)angle->u.number * ELY_PI / 180.0f : 0.0f;
				page = pdf_load_page(ctx, pdf, pages[i]);
				box = shown_box(ctx, page, &turns);
				w = box.x1 - box.x0;
				h = box.y1 - box.y0;
				if (turns & 1)
				{
					float swap = w;
					w = h;
					h = swap;
				}
				/* Centred: the text's middle sits on the page's. */
				bad = draw_mark(ctx, pdf, page, text, font, size ? (float)size->u.number : 48.0f, rgb ? (int)rgb->u.number : 0x808080,
					alpha ? (float)alpha->u.number : 0.3f, turn, fz_make_point(box.x0 + w / 2, box.y0 + h / 2), 1, "ElyWatermark");
				if (bad)
					fz_throw(ctx, FZ_ERROR_ARGUMENT, "the font cannot draw %c", bad);
			}
			fz_always(ctx)
				fz_drop_page(ctx, (fz_page *)page);
			fz_catch(ctx)
				fz_rethrow(ctx);
		}
		pdf_end_operation(ctx, pdf);
		begun = 0;
	}
	fz_always(ctx)
	{
		fz_drop_pool(ctx, pool);
		fz_free(ctx, pages);
	}
	fz_catch(ctx)
		return ely_edit_failed(ctx, pdf, begun);
	return 0;
}

/* Takes off the streams `key` marks: Ely's own watermarks or numbers. */
int ely_drop_marked(fz_context *ctx, fz_document *doc, const char *key)
{
	pdf_document *pdf = NULL;
	int begun = 0, number, count;
	fz_var(pdf);
	fz_try(ctx)
	{
		pdf = ely_pdf_of(ctx, doc);
		count = pdf_count_pages(ctx, pdf);
		pdf_begin_operation(ctx, pdf, "Take marks off");
		begun = 1;
		for (number = 0; number < count; number++)
		{
			pdf_page *page = pdf_load_page(ctx, pdf, number);
			pdf_obj *contents = pdf_dict_get(ctx, page->obj, PDF_NAME(Contents));
			int i;
			if (pdf_is_array(ctx, contents))
				for (i = pdf_array_len(ctx, contents) - 1; i >= 0; i--)
					if (pdf_dict_gets(ctx, pdf_array_get(ctx, contents, i), key))
						pdf_array_delete(ctx, contents, i);
			fz_drop_page(ctx, (fz_page *)page);
		}
		pdf_end_operation(ctx, pdf);
		begun = 0;
	}
	fz_catch(ctx)
		return ely_edit_failed(ctx, pdf, begun);
	return 0;
}

/* Takes off what a document's own maker left as a watermark: annotations
   of that kind, and, when asked, layers named for it. */
int ely_remove_watermarks(fz_context *ctx, fz_document *doc, const char *json)
{
	pdf_document *pdf = NULL;
	fz_pool *pool = NULL;
	int begun = 0, number, count;
	fz_var(pdf);
	fz_var(pool);
	fz_try(ctx)
	{
		fz_json *spec;
		int layers;
		pdf = ely_pdf_of(ctx, doc);
		pool = fz_new_pool(ctx);
		spec = fz_parse_json(ctx, pool, json);
		layers = flag_of(ctx, spec, "layers");
		count = pdf_count_pages(ctx, pdf);
		pdf_begin_operation(ctx, pdf, "Remove watermarks");
		begun = 1;
		for (number = 0; number < count; number++)
		{
			pdf_page *page = pdf_load_page(ctx, pdf, number);
			pdf_annot *annot = pdf_first_annot(ctx, page);
			while (annot)
			{
				pdf_annot *next = pdf_next_annot(ctx, annot);
				if (pdf_annot_type(ctx, annot) == PDF_ANNOT_WATERMARK)
					pdf_delete_annot(ctx, page, annot);
				annot = next;
			}
			fz_drop_page(ctx, (fz_page *)page);
		}
		if (layers)
		{
			/* A layer named for a watermark goes off, not away. */
			pdf_obj *root = pdf_dict_get(ctx, pdf_trailer(ctx, pdf), PDF_NAME(Root));
			pdf_obj *props = pdf_dict_get(ctx, root, PDF_NAME(OCProperties));
			pdf_obj *ocgs = props ? pdf_dict_get(ctx, props, PDF_NAME(OCGs)) : NULL;
			pdf_obj *on = props ? pdf_dict_get(ctx, props, PDF_NAME(D)) : NULL;
			if (ocgs && on)
			{
				pdf_obj *off = pdf_dict_get(ctx, on, PDF_NAME(OFF));
				int i;
				if (!off)
					off = pdf_dict_put_array(ctx, on, PDF_NAME(OFF), 4);
				for (i = 0; i < pdf_array_len(ctx, ocgs); i++)
				{
					pdf_obj *ocg = pdf_array_get(ctx, ocgs, i);
					pdf_obj *named = pdf_dict_get(ctx, ocg, PDF_NAME(Name));
					const char *name = named ? pdf_to_str_buf(ctx, named) : NULL;
					if (name && (strstr(name, "atermark") || strstr(name, "ATERMARK")))
						if (pdf_array_find(ctx, off, ocg) < 0)
							pdf_array_push(ctx, off, ocg);
				}
			}
		}
		pdf_end_operation(ctx, pdf);
		begun = 0;
	}
	fz_always(ctx)
		fz_drop_pool(ctx, pool);
	fz_catch(ctx)
		return ely_edit_failed(ctx, pdf, begun);
	return 0;
}
