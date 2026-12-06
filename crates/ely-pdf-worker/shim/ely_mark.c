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
   of that kind, layers named for it, the streams Ely wrote, and the draws of
   the objects named in `repeat`. */
int ely_remove_watermarks(fz_context *ctx, fz_document *doc, const char *json)
{
	pdf_document *pdf = NULL;
	fz_pool *pool = NULL;
	int begun = 0, number, count;
	fz_var(pdf);
	fz_var(pool);
	fz_try(ctx)
	{
		fz_json *spec, *repeat;
		int annots, layers, ours;
		pdf = ely_pdf_of(ctx, doc);
		pool = fz_new_pool(ctx);
		spec = fz_parse_json(ctx, pool, json);
		annots = flag_of(ctx, spec, "annots");
		layers = flag_of(ctx, spec, "layers");
		ours = flag_of(ctx, spec, "ours");
		repeat = ely_member(ctx, spec, "repeat", FZ_JSON_ARRAY);
		count = pdf_count_pages(ctx, pdf);
		pdf_begin_operation(ctx, pdf, "Remove watermarks");
		begun = 1;
		for (number = 0; number < count; number++)
		{
			pdf_page *page = pdf_load_page(ctx, pdf, number);
			if (annots)
			{
				pdf_annot *annot = pdf_first_annot(ctx, page);
				while (annot)
				{
					pdf_annot *next = pdf_next_annot(ctx, annot);
					if (pdf_annot_type(ctx, annot) == PDF_ANNOT_WATERMARK)
						pdf_delete_annot(ctx, page, annot);
					annot = next;
				}
			}
			if (ours)
			{
				pdf_obj *contents = pdf_dict_get(ctx, page->obj, PDF_NAME(Contents));
				if (pdf_is_array(ctx, contents))
				{
					int i;
					for (i = pdf_array_len(ctx, contents) - 1; i >= 0; i--)
						if (pdf_dict_gets(ctx, pdf_array_get(ctx, contents, i), "ElyWatermark"))
							pdf_array_delete(ctx, contents, i);
				}
			}
			if (repeat && fz_json_array_length(ctx, repeat) > 0)
			{
				int n = fz_json_array_length(ctx, repeat), i;
				int *nums = fz_malloc_array(ctx, n + 1, int);
				for (i = 0; i < n; i++)
				{
					fz_json *one = fz_json_array_get(ctx, repeat, i);
					nums[i] = one && one->type == FZ_JSON_NUMBER ? (int)one->u.number : 0;
				}
				ely_drop_draws(ctx, pdf, page, nums, n);
				fz_free(ctx, nums);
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

/* One draw seen on a page, for the scan. */
typedef struct
{
	int num, form, page;
	fz_rect rect;
} seen;

/* What a document holds that looks like a watermark; JSON of what was
   found, so the reader can choose. */
int ely_watermark_scan(fz_context *ctx, fz_document *doc, unsigned char **data, size_t *len)
{
	pdf_document *pdf = NULL;
	fz_buffer *buf = NULL;
	fz_output *out = NULL;
	seen *all = NULL;
	int *nums = NULL, *forms = NULL, nall = 0, cap = 0, number, count, first = 1;
	fz_rect *rects = NULL;
	enum { ROOM = 64 };
	fz_var(pdf);
	fz_var(buf);
	fz_var(out);
	fz_var(all);
	fz_var(nums);
	fz_var(forms);
	fz_var(rects);
	fz_try(ctx)
	{
		pdf = ely_pdf_of(ctx, doc);
		count = pdf_count_pages(ctx, pdf);
		nums = fz_malloc_array(ctx, ROOM, int);
		forms = fz_malloc_array(ctx, ROOM, int);
		rects = fz_malloc_array(ctx, ROOM, fz_rect);
		buf = fz_new_buffer(ctx, 1024);
		out = fz_new_output_with_buffer(ctx, buf);
		/* Watermark annotations, page by page. */
		fz_write_string(ctx, out, "{\"annots\":[");
		for (number = 0; number < count; number++)
		{
			pdf_page *page = pdf_load_page(ctx, pdf, number);
			pdf_annot *annot = pdf_first_annot(ctx, page);
			while (annot)
			{
				if (pdf_annot_type(ctx, annot) == PDF_ANNOT_WATERMARK)
				{
					fz_write_printf(ctx, out, "%s{\"page\":%d,\"id\":%d,\"rect\":", first ? "" : ",", number,
						pdf_to_num(ctx, pdf_annot_obj(ctx, annot)));
					ely_json_rect(ctx, out, pdf_bound_annot(ctx, annot));
					fz_write_byte(ctx, out, '}');
					first = 0;
				}
				annot = pdf_next_annot(ctx, annot);
			}
			fz_drop_page(ctx, (fz_page *)page);
		}
		/* Layers named for a watermark. */
		fz_write_string(ctx, out, "],\"layers\":[");
		first = 1;
		{
			pdf_obj *root = pdf_dict_get(ctx, pdf_trailer(ctx, pdf), PDF_NAME(Root));
			pdf_obj *props = pdf_dict_get(ctx, root, PDF_NAME(OCProperties));
			pdf_obj *ocgs = props ? pdf_dict_get(ctx, props, PDF_NAME(OCGs)) : NULL;
			int i;
			for (i = 0; ocgs && i < pdf_array_len(ctx, ocgs); i++)
			{
				pdf_obj *named = pdf_dict_get(ctx, pdf_array_get(ctx, ocgs, i), PDF_NAME(Name));
				const char *name = named ? pdf_to_str_buf(ctx, named) : NULL;
				if (name && (strstr(name, "atermark") || strstr(name, "ATERMARK")))
				{
					fz_write_string(ctx, out, first ? "" : ",");
					ely_json_string(ctx, out, name);
					first = 0;
				}
			}
		}
		/* The streams Ely itself wrote, and every draw of an object. */
		fz_write_string(ctx, out, "],\"ours\":[");
		first = 1;
		for (number = 0; number < count; number++)
		{
			pdf_page *page = pdf_load_page(ctx, pdf, number);
			pdf_obj *contents = pdf_dict_get(ctx, page->obj, PDF_NAME(Contents));
			int i, n;
			if (pdf_is_array(ctx, contents))
				for (i = 0; i < pdf_array_len(ctx, contents); i++)
					if (pdf_dict_gets(ctx, pdf_array_get(ctx, contents, i), "ElyWatermark"))
					{
						fz_write_printf(ctx, out, "%s%d", first ? "" : ",", number);
						first = 0;
						break;
					}
			n = ely_draws_of(ctx, pdf, page, nums, forms, rects, ROOM);
			for (i = 0; i < n; i++)
			{
				if (nall == cap)
				{
					cap = cap * 2 + 32;
					all = fz_realloc_array(ctx, all, cap, seen);
				}
				all[nall].num = nums[i];
				all[nall].form = forms[i];
				all[nall].page = number;
				all[nall++].rect = rects[i];
			}
			fz_drop_page(ctx, (fz_page *)page);
		}
		/* The same object, in the same place, on more than one page. */
		fz_write_string(ctx, out, "],\"repeat\":[");
		first = 1;
		{
			int i, j, k;
			for (i = 0; i < nall; i++)
			{
				int pages = 0, shown = 0;
				if (all[i].num <= 0)
					continue;
				/* Counted once: an earlier twin already wrote it. */
				for (j = 0; j < i; j++)
					if (all[j].num == all[i].num && fabsf(all[j].rect.x0 - all[i].rect.x0) < 2 &&
						fabsf(all[j].rect.y0 - all[i].rect.y0) < 2)
						break;
				if (j < i)
					continue;
				for (j = 0; j < nall; j++)
					if (all[j].num == all[i].num && fabsf(all[j].rect.x0 - all[i].rect.x0) < 2 &&
						fabsf(all[j].rect.y0 - all[i].rect.y0) < 2)
						pages++;
				if (pages < 2)
					continue;
				fz_write_printf(ctx, out, "%s{\"obj\":%d,\"form\":%d,\"rect\":", first ? "" : ",", all[i].num, all[i].form);
				ely_json_rect(ctx, out, all[i].rect);
				fz_write_string(ctx, out, ",\"pages\":[");
				for (k = 0; k < nall; k++)
					if (all[k].num == all[i].num && fabsf(all[k].rect.x0 - all[i].rect.x0) < 2 &&
						fabsf(all[k].rect.y0 - all[i].rect.y0) < 2)
						fz_write_printf(ctx, out, "%s%d", shown++ ? "," : "", all[k].page);
				fz_write_string(ctx, out, "]}");
				first = 0;
			}
		}
		fz_write_string(ctx, out, "]}");
		fz_close_output(ctx, out);
		*len = fz_buffer_extract(ctx, buf, data);
	}
	fz_always(ctx)
	{
		fz_drop_output(ctx, out);
		fz_drop_buffer(ctx, buf);
		fz_free(ctx, all);
		fz_free(ctx, nums);
		fz_free(ctx, forms);
		fz_free(ctx, rects);
	}
	fz_catch(ctx)
		return ely_fail(ctx);
	return 0;
}
