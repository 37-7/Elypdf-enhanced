/* Annotations: list, add, change, delete (PDF-05). */

#include <math.h>
#include <string.h>

#include "ely_shim.h"

static const char *stamps[] = { "Approved", "AsIs", "Confidential", "Departmental", "Draft", "Experimental",
	"Expired", "Final", "ForComment", "ForPublicRelease", "NotApproved", "NotForPublicRelease", "Sold",
	"TopSecret", NULL };

static enum pdf_annot_type kind_of(fz_context *ctx, const char *kind)
{
	if (!strcmp(kind, "highlight")) return PDF_ANNOT_HIGHLIGHT;
	if (!strcmp(kind, "underline")) return PDF_ANNOT_UNDERLINE;
	if (!strcmp(kind, "strikeout")) return PDF_ANNOT_STRIKE_OUT;
	if (!strcmp(kind, "note")) return PDF_ANNOT_TEXT;
	if (!strcmp(kind, "square")) return PDF_ANNOT_SQUARE;
	if (!strcmp(kind, "circle")) return PDF_ANNOT_CIRCLE;
	if (!strcmp(kind, "line")) return PDF_ANNOT_LINE;
	if (!strcmp(kind, "ink")) return PDF_ANNOT_INK;
	if (!strcmp(kind, "stamp")) return PDF_ANNOT_STAMP;
	fz_throw(ctx, FZ_ERROR_ARGUMENT, "no annotation kind %s", kind);
}

static int rgb_of(fz_context *ctx, pdf_annot *annot)
{
	float c[4], k;
	int n;
	pdf_annot_color(ctx, annot, &n, c);
	if (n == 1)
		c[1] = c[2] = c[0];
	else if (n == 4)
	{
		k = 1 - c[3];
		c[0] = (1 - c[0]) * k, c[1] = (1 - c[1]) * k, c[2] = (1 - c[2]) * k;
	}
	else if (n != 3)
		return -1;
	return ((int)(c[0] * 255 + 0.5f) << 16) | ((int)(c[1] * 255 + 0.5f) << 8) | (int)(c[2] * 255 + 0.5f);
}

static int color_of(fz_context *ctx, fz_json *spec)
{
	fz_json *color = ely_member(ctx, spec, "color", FZ_JSON_NUMBER);
	if (!color)
		return -1;
	if (color->u.number < 0 || color->u.number > 0xffffff)
		fz_throw(ctx, FZ_ERROR_ARGUMENT, "a bad color");
	return (int)color->u.number;
}

static const char *text_of(fz_context *ctx, fz_json *spec, const char *key)
{
	fz_json *text = ely_member(ctx, spec, key, FZ_JSON_STRING);
	return text ? text->u.string : NULL;
}

/* An annotation's inside colour, or -1 when it has none or will not say.
   Reading an annotation must never fail as a whole, so every lookup here
   swallows what it cannot read. */
static int interior_of(fz_context *ctx, pdf_annot *annot)
{
	float c[4], k;
	int n = 0;
	fz_try(ctx)
		pdf_annot_interior_color(ctx, annot, &n, c);
	fz_catch(ctx)
		return -1;
	if (n == 1)
		c[1] = c[2] = c[0];
	else if (n == 4)
	{
		k = 1 - c[3];
		c[0] = (1 - c[0]) * k, c[1] = (1 - c[1]) * k, c[2] = (1 - c[2]) * k;
	}
	else if (n != 3)
		return -1;
	return ((int)(c[0] * 255 + 0.5f) << 16) | ((int)(c[1] * 255 + 0.5f) << 8) | (int)(c[2] * 255 + 0.5f);
}

/* An annotation's border width; one that will not say reads as 1. */
static float width_of(fz_context *ctx, pdf_annot *annot)
{
	float w = 1.0f;
	fz_try(ctx)
		w = pdf_annot_border_width(ctx, annot);
	fz_catch(ctx)
		w = 1.0f;
	return w;
}

/* The border's dash: 0 solid, 1 dashed, 2 dotted. */
static int dash_of(fz_context *ctx, pdf_annot *annot)
{
	pdf_obj *bs, *list;
	int kind = 0;
	fz_try(ctx)
	{
		bs = pdf_dict_get(ctx, pdf_annot_obj(ctx, annot), PDF_NAME(BS));
		list = bs ? pdf_dict_get(ctx, bs, PDF_NAME(D)) : NULL;
		if (list && pdf_array_len(ctx, list) >= 2)
			/* A dash at least as long as the gap is a dash; shorter, a dot. */
			kind = pdf_array_get_real(ctx, list, 0) < width_of(ctx, annot) * 1.5f ? 2 : 1;
	}
	fz_catch(ctx)
		kind = 0;
	return kind;
}

/* The border's dash pattern; an empty one is solid. */
static void set_dash(fz_context *ctx, pdf_annot *annot, int kind, float width)
{
	pdf_obj *obj = pdf_annot_obj(ctx, annot);
	pdf_obj *bs = pdf_dict_get(ctx, obj, PDF_NAME(BS));
	pdf_obj *list;
	/* A /BS that is not a dict is replaced, not written over. */
	if (!bs || !pdf_is_dict(ctx, bs))
		bs = pdf_dict_put_dict(ctx, obj, PDF_NAME(BS), 2);
	list = pdf_dict_put_array(ctx, bs, PDF_NAME(D), 2);
	if (kind == 1)
	{
		pdf_array_push_real(ctx, list, width * 3);
		pdf_array_push_real(ctx, list, width * 2);
	}
	else if (kind == 2)
	{
		pdf_array_push_real(ctx, list, width);
		pdf_array_push_real(ctx, list, width * 2);
	}
	/* The appearance stream is built from the border: make it again. */
	pdf_dirty_annot(ctx, annot);
}

/* A point turned a quarter turn clockwise about a centre. */
static fz_point turn(fz_point p, float cx, float cy, int quarter)
{
	int i;
	for (i = 0; i < quarter; i++)
	{
		float dx = p.x - cx, dy = p.y - cy;
		p.x = cx - dy;
		p.y = cy + dx;
	}
	return p;
}

/* Turns an annotation's geometry about its centre. */
static void rotate_annot(fz_context *ctx, pdf_annot *annot, int quarter)
{
	fz_rect r = pdf_bound_annot(ctx, annot);
	float cx = (r.x0 + r.x1) / 2, cy = (r.y0 + r.y1) / 2;
	enum pdf_annot_type type = pdf_annot_type(ctx, annot);
	int i, n;
	if (quarter <= 0)
		return;
	if (type == PDF_ANNOT_LINE)
	{
		fz_point a, b;
		pdf_annot_line(ctx, annot, &a, &b);
		pdf_set_annot_line(ctx, annot, turn(a, cx, cy, quarter), turn(b, cx, cy, quarter));
		return;
	}
	if (type == PDF_ANNOT_INK)
	{
		pdf_obj *lists = pdf_dict_get(ctx, pdf_annot_obj(ctx, annot), PDF_NAME(InkList));
		if (lists)
		{
			for (i = 0; i < pdf_array_len(ctx, lists); i++)
			{
				pdf_obj *list = pdf_array_get(ctx, lists, i);
				int k, m = pdf_array_len(ctx, list) / 2;
				for (k = 0; k < m; k++)
				{
					fz_point p = fz_make_point(pdf_array_get_real(ctx, list, 2 * k), pdf_array_get_real(ctx, list, 2 * k + 1));
					p = turn(p, cx, cy, quarter);
					pdf_array_put_real(ctx, list, 2 * k, p.x);
					pdf_array_put_real(ctx, list, 2 * k + 1, p.y);
				}
			}
			return;
		}
	}
	if (pdf_annot_has_quad_points(ctx, annot))
	{
		fz_quad *quads = NULL;
		n = pdf_annot_quad_point_count(ctx, annot);
		fz_var(quads);
		fz_try(ctx)
		{
			quads = fz_malloc_array(ctx, n, fz_quad);
			for (i = 0; i < n; i++)
			{
				fz_quad q = pdf_annot_quad_point(ctx, annot, i);
				q.ul = turn(q.ul, cx, cy, quarter);
				q.ur = turn(q.ur, cx, cy, quarter);
				q.ll = turn(q.ll, cx, cy, quarter);
				q.lr = turn(q.lr, cx, cy, quarter);
				quads[i] = q;
			}
			pdf_set_annot_quad_points(ctx, annot, n, quads);
		}
		fz_always(ctx)
			fz_free(ctx, quads);
		fz_catch(ctx)
			fz_rethrow(ctx);
		return;
	}
	/* A box: turned about its centre, its sides swap. */
	{
		fz_point p0 = turn(fz_make_point(r.x0, r.y0), cx, cy, quarter);
		fz_point p1 = turn(fz_make_point(r.x1, r.y1), cx, cy, quarter);
		pdf_set_annot_rect(ctx, annot, fz_make_rect(fz_min(p0.x, p1.x), fz_min(p0.y, p1.y), fz_max(p0.x, p1.x), fz_max(p0.y, p1.y)));
	}
}

static int is_stamp(const char *name)
{
	int i;
	for (i = 0; name && stamps[i]; i++)
		if (!strcmp(stamps[i], name))
			return 1;
	return 0;
}

/* Throws unless `spec` makes a whole annotation. */
static enum pdf_annot_type check(fz_context *ctx, fz_json *spec, int pages)
{
	fz_json *page = ely_member(ctx, spec, "page", FZ_JSON_NUMBER);
	fz_json *kind = ely_member(ctx, spec, "kind", FZ_JSON_STRING);
	fz_json *list;
	enum pdf_annot_type type;
	int i, n;
	if (!page || page->u.number < 0 || page->u.number >= pages || !kind)
		fz_throw(ctx, FZ_ERROR_ARGUMENT, "an annotation with no page or kind");
	type = kind_of(ctx, kind->u.string);
	color_of(ctx, spec);
	text_of(ctx, spec, "contents");
	text_of(ctx, spec, "author");
	switch (type)
	{
	case PDF_ANNOT_HIGHLIGHT:
	case PDF_ANNOT_UNDERLINE:
	case PDF_ANNOT_STRIKE_OUT:
		list = ely_member(ctx, spec, "rects", FZ_JSON_ARRAY);
		n = list ? fz_json_array_length(ctx, list) : 0;
		if (n == 0)
			fz_throw(ctx, FZ_ERROR_ARGUMENT, "a mark over nothing");
		for (i = 0; i < n; i++)
			ely_rect(ctx, fz_json_array_get(ctx, list, i), 0.1f);
		break;
	case PDF_ANNOT_TEXT:
		list = ely_member(ctx, spec, "at", FZ_JSON_ARRAY);
		if (!list || fz_json_array_length(ctx, list) != 2)
			fz_throw(ctx, FZ_ERROR_ARGUMENT, "a note with no place");
		ely_number(ctx, list, 0), ely_number(ctx, list, 1);
		break;
	case PDF_ANNOT_LINE:
		list = ely_member(ctx, spec, "line", FZ_JSON_ARRAY);
		if (!list || fz_json_array_length(ctx, list) != 4)
			fz_throw(ctx, FZ_ERROR_ARGUMENT, "a line with no ends");
		if (fabsf(ely_number(ctx, list, 2) - ely_number(ctx, list, 0)) +
			fabsf(ely_number(ctx, list, 3) - ely_number(ctx, list, 1)) < 2)
			fz_throw(ctx, FZ_ERROR_ARGUMENT, "a line too short");
		break;
	case PDF_ANNOT_INK:
		list = ely_member(ctx, spec, "strokes", FZ_JSON_ARRAY);
		n = list ? fz_json_array_length(ctx, list) : 0;
		if (n == 0)
			fz_throw(ctx, FZ_ERROR_ARGUMENT, "ink with no strokes");
		for (i = 0; i < n; i++)
		{
			fz_json *stroke = fz_json_array_get(ctx, list, i);
			int k, m = stroke->type == FZ_JSON_ARRAY ? fz_json_array_length(ctx, stroke) : 0;
			if (m < 4 || m % 2)
				fz_throw(ctx, FZ_ERROR_ARGUMENT, "a bad stroke");
			for (k = 0; k < m; k++)
				ely_number(ctx, stroke, k);
		}
		break;
	case PDF_ANNOT_STAMP:
		if (!is_stamp(text_of(ctx, spec, "icon")))
			fz_throw(ctx, FZ_ERROR_ARGUMENT, "no such stamp");
		ely_rect(ctx, ely_member(ctx, spec, "rect", FZ_JSON_ARRAY), 2);
		break;
	default:
		ely_rect(ctx, ely_member(ctx, spec, "rect", FZ_JSON_ARRAY), 2);
	}
	return type;
}

static fz_point point_at(fz_context *ctx, fz_json *list, int at)
{
	return fz_make_point(ely_number(ctx, list, at), ely_number(ctx, list, at + 1));
}

/* Makes a checked `spec` inside the open step. */
static void make(fz_context *ctx, pdf_document *pdf, fz_json *spec, enum pdf_annot_type type)
{
	pdf_page *page = NULL;
	pdf_annot *annot = NULL;
	fz_point *points = NULL;
	fz_var(page);
	fz_var(annot);
	fz_var(points);
	fz_try(ctx)
	{
		fz_json *list;
		int i, k, n, color = color_of(ctx, spec);
		page = pdf_load_page(ctx, pdf, (int)ely_member(ctx, spec, "page", FZ_JSON_NUMBER)->u.number);
		annot = pdf_create_annot(ctx, page, type);
		switch (type)
		{
		case PDF_ANNOT_HIGHLIGHT:
		case PDF_ANNOT_UNDERLINE:
		case PDF_ANNOT_STRIKE_OUT:
			list = ely_member(ctx, spec, "rects", FZ_JSON_ARRAY);
			n = fz_json_array_length(ctx, list);
			for (i = 0; i < n; i++)
				pdf_add_annot_quad_point(ctx, annot, fz_quad_from_rect(ely_rect(ctx, fz_json_array_get(ctx, list, i), 0.1f)));
			break;
		case PDF_ANNOT_TEXT:
		{
			fz_point at = point_at(ctx, ely_member(ctx, spec, "at", FZ_JSON_ARRAY), 0);
			pdf_set_annot_rect(ctx, annot, fz_make_rect(at.x, at.y, at.x + 16, at.y + 16));
			pdf_set_annot_popup(ctx, annot, fz_make_rect(at.x + 20, at.y, at.x + 220, at.y + 100));
			break;
		}
		case PDF_ANNOT_LINE:
			list = ely_member(ctx, spec, "line", FZ_JSON_ARRAY);
			pdf_set_annot_line(ctx, annot, point_at(ctx, list, 0), point_at(ctx, list, 2));
			break;
		case PDF_ANNOT_INK:
			list = ely_member(ctx, spec, "strokes", FZ_JSON_ARRAY);
			n = fz_json_array_length(ctx, list);
			for (i = 0; i < n; i++)
			{
				fz_json *stroke = fz_json_array_get(ctx, list, i);
				int m = fz_json_array_length(ctx, stroke) / 2;
				fz_free(ctx, points);
				points = NULL;
				points = fz_malloc_array(ctx, m, fz_point);
				for (k = 0; k < m; k++)
					points[k] = point_at(ctx, stroke, k * 2);
				pdf_add_annot_ink_list(ctx, annot, m, points);
			}
			break;
		case PDF_ANNOT_STAMP:
			pdf_set_annot_icon_name(ctx, annot, text_of(ctx, spec, "icon"));
			pdf_set_annot_rect(ctx, annot, ely_rect(ctx, ely_member(ctx, spec, "rect", FZ_JSON_ARRAY), 2));
			break;
		default:
			pdf_set_annot_rect(ctx, annot, ely_rect(ctx, ely_member(ctx, spec, "rect", FZ_JSON_ARRAY), 2));
		}
		if (color >= 0)
		{
			float rgb[3] = { (color >> 16) / 255.0f, ((color >> 8) & 255) / 255.0f, (color & 255) / 255.0f };
			pdf_set_annot_color(ctx, annot, 3, rgb);
		}
		if (text_of(ctx, spec, "contents"))
			pdf_set_annot_contents(ctx, annot, text_of(ctx, spec, "contents"));
		if (text_of(ctx, spec, "author"))
			pdf_set_annot_author(ctx, annot, text_of(ctx, spec, "author"));
		pdf_update_annot(ctx, annot);
	}
	fz_always(ctx)
	{
		fz_free(ctx, points);
		pdf_drop_annot(ctx, annot);
		fz_drop_page(ctx, (fz_page *)page);
	}
	fz_catch(ctx)
		fz_rethrow(ctx);
}

/* A JSON list of annotations, added in one step. */
int ely_annotate(fz_context *ctx, fz_document *doc, const char *json)
{
	pdf_document *pdf = NULL;
	fz_pool *pool = NULL;
	enum pdf_annot_type *types = NULL;
	int begun = 0;
	fz_var(pdf);
	fz_var(pool);
	fz_var(types);
	fz_var(begun);
	fz_try(ctx)
	{
		fz_json *specs;
		int i, n, pages;
		pdf = ely_pdf_of(ctx, doc);
		pages = pdf_count_pages(ctx, pdf);
		pool = fz_new_pool(ctx);
		specs = fz_parse_json(ctx, pool, json);
		n = specs->type == FZ_JSON_ARRAY ? fz_json_array_length(ctx, specs) : 0;
		if (n == 0)
			fz_throw(ctx, FZ_ERROR_ARGUMENT, "no annotations to add");
		types = fz_malloc_array(ctx, n, enum pdf_annot_type);
		for (i = 0; i < n; i++)
			types[i] = check(ctx, fz_json_array_get(ctx, specs, i), pages);
		pdf_begin_operation(ctx, pdf, "Annotate");
		begun = 1;
		for (i = 0; i < n; i++)
			make(ctx, pdf, fz_json_array_get(ctx, specs, i), types[i]);
		pdf_end_operation(ctx, pdf);
	}
	fz_always(ctx)
	{
		fz_free(ctx, types);
		fz_drop_pool(ctx, pool);
	}
	fz_catch(ctx)
		return ely_edit_failed(ctx, pdf, begun);
	return 0;
}

/* The annotation or widget object `id` on `page`. */
pdf_annot *ely_find_annot(fz_context *ctx, pdf_page *page, int id, int widget)
{
	pdf_annot *annot = widget ? pdf_first_widget(ctx, page) : pdf_first_annot(ctx, page);
	for (; annot; annot = widget ? pdf_next_widget(ctx, annot) : pdf_next_annot(ctx, annot))
		if (pdf_to_num(ctx, pdf_annot_obj(ctx, annot)) == id)
			return annot;
	fz_throw(ctx, FZ_ERROR_ARGUMENT, "no %s %d on the page", widget ? "field" : "annotation", id);
}

/* The four optional changes, each on its own: one that does not suit the
   annotation must not lose the changes that do. */
static int try_inside(fz_context *ctx, pdf_annot *annot, int inside)
{
	int ok = 0;
	fz_try(ctx)
	{
		if (inside < 0)
		{
			/* n = 0 still wants a colour pointer. */
			float none[3] = { 0, 0, 0 };
			pdf_set_annot_interior_color(ctx, annot, 0, none);
		}
		else
		{
			float rgb[3] = { (inside >> 16) / 255.0f, ((inside >> 8) & 255) / 255.0f, (inside & 255) / 255.0f };
			pdf_set_annot_interior_color(ctx, annot, 3, rgb);
		}
		ok = 1;
	}
	fz_catch(ctx)
		ok = 0;
	return ok;
}

static int try_width(fz_context *ctx, pdf_annot *annot, float width)
{
	int ok = 0;
	fz_try(ctx)
	{
		pdf_set_annot_border_width(ctx, annot, width);
		ok = 1;
	}
	fz_catch(ctx)
		ok = 0;
	return ok;
}

static int try_dash(fz_context *ctx, pdf_annot *annot, int kind, float width)
{
	int ok = 0;
	fz_try(ctx)
	{
		set_dash(ctx, annot, kind, width);
		ok = 1;
	}
	fz_catch(ctx)
		ok = 0;
	return ok;
}

static int try_turn(fz_context *ctx, pdf_annot *annot, int quarter)
{
	int ok = 0;
	fz_try(ctx)
	{
		rotate_annot(ctx, annot, quarter);
		ok = 1;
	}
	fz_catch(ctx)
		ok = 0;
	return ok;
}

/* Shifts the pairs in `array` by (dx, dy), as PDF pairs are x then y. */
static void shift_pairs(fz_context *ctx, pdf_obj *array, float dx, float dy, pdf_document *pdf)
{
	int i, n = pdf_array_len(ctx, array);
	for (i = 0; i + 1 < n; i += 2)
	{
		pdf_array_put(ctx, array, i, pdf_new_real(ctx, pdf_array_get_real(ctx, array, i) + dx));
		pdf_array_put(ctx, array, i + 1, pdf_new_real(ctx, pdf_array_get_real(ctx, array, i + 1) + dy));
	}
}

/* Moves the annotation by (dx, dy), in page space. */
static void shift_annot(fz_context *ctx, pdf_document *pdf, pdf_annot *annot, float dx, float dy)
{
	pdf_obj *obj = pdf_annot_obj(ctx, annot), *list, *item;
	int i;
	item = pdf_dict_get(ctx, obj, PDF_NAME(Rect));
	if (item && pdf_array_len(ctx, item) == 4)
	{
		pdf_array_put(ctx, item, 0, pdf_new_real(ctx, pdf_array_get_real(ctx, item, 0) + dx));
		pdf_array_put(ctx, item, 1, pdf_new_real(ctx, pdf_array_get_real(ctx, item, 1) + dy));
		pdf_array_put(ctx, item, 2, pdf_new_real(ctx, pdf_array_get_real(ctx, item, 2) + dx));
		pdf_array_put(ctx, item, 3, pdf_new_real(ctx, pdf_array_get_real(ctx, item, 3) + dy));
	}
	item = pdf_dict_get(ctx, obj, PDF_NAME(QuadPoints));
	if (item)
		shift_pairs(ctx, item, dx, dy, pdf);
	item = pdf_dict_get(ctx, obj, PDF_NAME(Vertices));
	if (item)
		shift_pairs(ctx, item, dx, dy, pdf);
	item = pdf_dict_get(ctx, obj, PDF_NAME(L));
	if (item)
		shift_pairs(ctx, item, dx, dy, pdf);
	list = pdf_dict_get(ctx, obj, PDF_NAME(InkList));
	/* A stroke a list of pairs. */
	for (i = 0; list && i < pdf_array_len(ctx, list); i++)
	{
		item = pdf_array_get(ctx, list, i);
		if (item)
			shift_pairs(ctx, item, dx, dy, pdf);
	}
}

/* Sets an annotation's colour, contents, inside, border or turn, in one
   step. */
int ely_change_annot(fz_context *ctx, fz_document *doc, int number, int id, const char *json)
{
	pdf_document *pdf = NULL;
	pdf_page *page = NULL;
	fz_pool *pool = NULL;
	int begun = 0;
	fz_var(pdf);
	fz_var(page);
	fz_var(pool);
	fz_var(begun);
	fz_try(ctx)
	{
		pdf_annot *annot;
		fz_json *spec, *fill, *width, *dash, *rotate, *dx, *dy;
		const char *contents;
		int color, applied = 0;
		pdf = ely_pdf_of(ctx, doc);
		page = pdf_load_page(ctx, pdf, number);
		annot = ely_find_annot(ctx, page, id, 0);
		pool = fz_new_pool(ctx);
		spec = fz_parse_json(ctx, pool, json);
		color = color_of(ctx, spec);
		contents = text_of(ctx, spec, "contents");
		fill = ely_member(ctx, spec, "fill", FZ_JSON_NUMBER);
		width = ely_member(ctx, spec, "width", FZ_JSON_NUMBER);
		dash = ely_member(ctx, spec, "dash", FZ_JSON_NUMBER);
		rotate = ely_member(ctx, spec, "rotate", FZ_JSON_NUMBER);
		dx = ely_member(ctx, spec, "dx", FZ_JSON_NUMBER);
		dy = ely_member(ctx, spec, "dy", FZ_JSON_NUMBER);
		if (color < 0 && !contents && !fill && !width && !dash && !rotate && !dx && !dy)
			fz_throw(ctx, FZ_ERROR_ARGUMENT, "no change");
		pdf_begin_operation(ctx, pdf, "Change an annotation");
		begun = 1;
		if (dx || dy)
		{
			shift_annot(ctx, pdf, annot, dx ? (float)dx->u.number : 0.0f, dy ? (float)dy->u.number : 0.0f);
			applied++;
		}
		if (color >= 0)
		{
			float rgb[3] = { (color >> 16) / 255.0f, ((color >> 8) & 255) / 255.0f, (color & 255) / 255.0f };
			pdf_set_annot_color(ctx, annot, 3, rgb);
			applied++;
		}
		if (contents)
		{
			pdf_set_annot_contents(ctx, annot, contents);
			applied++;
		}
		if (fill && try_inside(ctx, annot, (int)fill->u.number))
			applied++;
		if (width && try_width(ctx, annot, (float)width->u.number))
			applied++;
		if (dash && try_dash(ctx, annot, (int)dash->u.number, width ? (float)width->u.number : width_of(ctx, annot)))
			applied++;
		if (rotate && try_turn(ctx, annot, ((int)rotate->u.number) & 3))
			applied++;
		if (!applied)
			fz_throw(ctx, FZ_ERROR_ARGUMENT, "no change");
		/* Geometry may have moved without setting a colour: resynthesise. */
		pdf_dirty_annot(ctx, annot);
		pdf_update_annot(ctx, annot);
		pdf_end_operation(ctx, pdf);
	}
	fz_always(ctx)
	{
		fz_drop_pool(ctx, pool);
		fz_drop_page(ctx, (fz_page *)page);
	}
	fz_catch(ctx)
		return ely_edit_failed(ctx, pdf, begun);
	return 0;
}

/* Unlinks `field`; an emptied parent goes too. */
void ely_unlink_field(fz_context *ctx, pdf_document *pdf, pdf_obj *field)
{
	pdf_obj *parent = pdf_dict_get(ctx, field, PDF_NAME(Parent));
	pdf_obj *kids = parent ? pdf_dict_get(ctx, parent, PDF_NAME(Kids)) : pdf_dict_getp(ctx, pdf_trailer(ctx, pdf), "Root/AcroForm/Fields");
	int at = pdf_array_find(ctx, kids, field);
	if (at >= 0)
		pdf_array_delete(ctx, kids, at);
	if (parent && pdf_array_len(ctx, kids) == 0)
		ely_unlink_field(ctx, pdf, parent);
}

/* Deletes annotation or field `id`, in one step. */
int ely_delete_annot(fz_context *ctx, fz_document *doc, int number, int id, int widget)
{
	pdf_document *pdf = NULL;
	pdf_page *page = NULL;
	pdf_obj *field = NULL;
	int begun = 0;
	fz_var(pdf);
	fz_var(page);
	fz_var(field);
	fz_var(begun);
	fz_try(ctx)
	{
		pdf_annot *annot;
		pdf = ely_pdf_of(ctx, doc);
		page = pdf_load_page(ctx, pdf, number);
		annot = ely_find_annot(ctx, page, id, widget);
		field = pdf_keep_obj(ctx, pdf_annot_obj(ctx, annot));
		pdf_begin_operation(ctx, pdf, widget ? "Delete a field" : "Delete an annotation");
		begun = 1;
		pdf_delete_annot(ctx, page, annot);
		if (widget)
			ely_unlink_field(ctx, pdf, field);
		pdf_end_operation(ctx, pdf);
	}
	fz_always(ctx)
	{
		pdf_drop_obj(ctx, field);
		fz_drop_page(ctx, (fz_page *)page);
	}
	fz_catch(ctx)
		return ely_edit_failed(ctx, pdf, begun);
	return 0;
}

static void write_annot(fz_context *ctx, fz_output *out, pdf_annot *annot)
{
	fz_rect r = pdf_bound_annot(ctx, annot);
	fz_write_printf(ctx, out, "{\"id\":%d,\"kind\":", pdf_to_num(ctx, pdf_annot_obj(ctx, annot)));
	ely_json_string(ctx, out, pdf_string_from_annot_type(ctx, pdf_annot_type(ctx, annot)));
	fz_write_string(ctx, out, ",\"rect\":");
	ely_json_rect(ctx, out, r);
	fz_write_printf(ctx, out, ",\"color\":%d,\"contents\":", rgb_of(ctx, annot));
	ely_json_string(ctx, out, pdf_annot_contents(ctx, annot));
	fz_write_string(ctx, out, ",\"author\":");
	ely_json_string(ctx, out, pdf_annot_has_author(ctx, annot) ? pdf_annot_author(ctx, annot) : "");
	fz_write_string(ctx, out, ",\"icon\":");
	ely_json_string(ctx, out, pdf_annot_has_icon_name(ctx, annot) ? pdf_annot_icon_name(ctx, annot) : "");
	/* The border and the inside, as the panel shows them. */
	fz_write_printf(ctx, out, ",\"width\":%g,\"dash\":%d,\"fill\":%d", width_of(ctx, annot), dash_of(ctx, annot),
		interior_of(ctx, annot));
	/* Each marked line: a click between lines misses. */
	fz_write_string(ctx, out, ",\"quads\":[");
	if (pdf_annot_has_quad_points(ctx, annot))
	{
		int i, n = pdf_annot_quad_point_count(ctx, annot);
		for (i = 0; i < n; i++)
		{
			if (i)
				fz_write_byte(ctx, out, ',');
			fz_quad q = pdf_annot_quad_point(ctx, annot, i);
			fz_write_printf(ctx, out, "[%g,%g,%g,%g,%g,%g,%g,%g]", q.ul.x, q.ul.y, q.ur.x, q.ur.y, q.ll.x, q.ll.y, q.lr.x, q.lr.y);
		}
	}
	fz_write_string(ctx, out, "]}");
}

/* JSON of a page's annotations and form fields. */
int ely_annots(fz_context *ctx, fz_document *doc, int number, unsigned char **data, size_t *len)
{
	pdf_page *page = NULL;
	fz_buffer *buf = NULL;
	fz_output *out = NULL;
	fz_var(page);
	fz_var(buf);
	fz_var(out);
	fz_try(ctx)
	{
		pdf_annot *annot;
		page = pdf_load_page(ctx, ely_pdf_of(ctx, doc), number);
		buf = fz_new_buffer(ctx, 1024);
		out = fz_new_output_with_buffer(ctx, buf);
		fz_write_string(ctx, out, "{\"annots\":[");
		for (annot = pdf_first_annot(ctx, page); annot; annot = pdf_next_annot(ctx, annot))
		{
			if (annot != pdf_first_annot(ctx, page))
				fz_write_byte(ctx, out, ',');
			write_annot(ctx, out, annot);
		}
		fz_write_string(ctx, out, "],\"fields\":[");
		ely_write_fields(ctx, out, page);
		fz_write_string(ctx, out, "]}");
		fz_close_output(ctx, out);
		*len = fz_buffer_extract(ctx, buf, data);
	}
	fz_always(ctx)
	{
		fz_drop_output(ctx, out);
		fz_drop_buffer(ctx, buf);
		fz_drop_page(ctx, (fz_page *)page);
	}
	fz_catch(ctx)
		return ely_fail(ctx);
	return 0;
}
