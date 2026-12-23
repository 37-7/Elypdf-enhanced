/* The family names of font files, for the font list (PDF-03).

   Read straight from each file's `name` table: MuPDF's font loader parses
   a whole face, and a thousand faces held the worker for half a minute. */

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <mupdf/fitz/context.h>

#include "ely_shim.h"

#ifdef _WIN32
#include <windows.h>
#endif

static FILE *open_font(const char *path)
{
#ifdef _WIN32
	wchar_t wide[1024];
	int n = MultiByteToWideChar(CP_UTF8, 0, path, -1, wide, 1024);
	if (n <= 0)
		return NULL;
	return _wfopen(wide, L"rb");
#else
	return fopen(path, "rb");
#endif
}

static unsigned be16(const unsigned char *p)
{
	return ((unsigned)p[0] << 8) | p[1];
}

static unsigned be32(const unsigned char *p)
{
	return ((unsigned)p[0] << 24) | ((unsigned)p[1] << 16) | ((unsigned)p[2] << 8) | p[3];
}

/* UTF-16BE `bytes` as UTF-8 in `out`, cut at `room`-1; how many bytes written. */
static int utf16_to_utf8(const unsigned char *src, int bytes, char *out, int room)
{
	int i, n = 0;
	for (i = 0; i + 1 < bytes; i += 2)
	{
		unsigned u = be16(src + i);
		if (u >= 0xD800 && u < 0xDC00 && i + 3 < bytes)
		{
			unsigned low = be16(src + i + 2);
			if (low >= 0xDC00 && low < 0xE000)
			{
				u = 0x10000 + ((u - 0xD800) << 10) + (low - 0xDC00);
				i += 2;
			}
		}
		if (u == 0 || u == 0xFFFF)
			continue;
		if (u < 0x80)
		{
			if (n + 1 >= room)
				break;
			out[n++] = (char)u;
		}
		else if (u < 0x800)
		{
			if (n + 2 >= room)
				break;
			out[n++] = (char)(0xC0 | (u >> 6));
			out[n++] = (char)(0x80 | (u & 0x3F));
		}
		else if (u < 0x10000)
		{
			if (n + 3 >= room)
				break;
			out[n++] = (char)(0xE0 | (u >> 12));
			out[n++] = (char)(0x80 | ((u >> 6) & 0x3F));
			out[n++] = (char)(0x80 | (u & 0x3F));
		}
		else
		{
			if (n + 4 >= room)
				break;
			out[n++] = (char)(0xF0 | (u >> 18));
			out[n++] = (char)(0x80 | ((u >> 12) & 0x3F));
			out[n++] = (char)(0x80 | ((u >> 6) & 0x3F));
			out[n++] = (char)(0x80 | (u & 0x3F));
		}
	}
	out[n] = 0;
	return n;
}

/* The family name in the file's `name` table; 0 when none was found. */
static int family_of(const char *path, char *out, int room)
{
	FILE *f = open_font(path);
	unsigned char head[12], dir[12], rec[16];
	long base = 0;
	int found = 0, tables, i;

	if (!f)
		return 0;
	if (fread(head, 1, 12, f) != 12)
		goto done;
	if (!memcmp(head, "ttcf", 4))
	{
		/* A collection: its first face stands for all. */
		unsigned char off[4];
		if (be32(head + 8) == 0 || fseek(f, 12, SEEK_SET) != 0 || fread(off, 1, 4, f) != 4)
			goto done;
		base = (long)be32(off);
	}
	if (fseek(f, base, SEEK_SET) != 0 || fread(dir, 1, 12, f) != 12)
		goto done;
	tables = (int)be16(dir + 4);
	for (i = 0; i < tables && i < 512; i++)
	{
		unsigned long off, len;
		unsigned char *tab;
		int count, strings, best = -1, best_rank = -1, k;
		if (fread(rec, 1, 16, f) != 16)
			break;
		if (memcmp(rec, "name", 4))
			continue;
		off = be32(rec + 8);
		len = be32(rec + 12);
		if (len > (1u << 20) || len < 6)
			break;
		tab = malloc(len);
		if (!tab)
			break;
		if (fseek(f, (long)off, SEEK_SET) == 0 && fread(tab, 1, len, f) == len)
		{
			count = (int)be16(tab + 2);
			strings = (int)be16(tab + 4);
			for (k = 0; k < count && 6 + (k + 1) * 12 <= (int)len; k++)
			{
				const unsigned char *r = tab + 6 + k * 12;
				unsigned platform = be16(r), lang = be16(r + 4), id = be16(r + 6);
				unsigned rlen = be16(r + 8), roff = be16(r + 10);
				int rank;
				if (id != 1 && id != 16)
					continue;
				if (roff + rlen > (unsigned)len || strings + roff + rlen > (unsigned)len)
					continue;
				/* Windows English reads best; the rest are fallbacks. */
				rank = 0;
				if (platform == 3 && lang == 0x0409)
					rank = 6;
				else if (platform == 3)
					rank = 4;
				else if (platform == 0)
					rank = 2;
				else if (platform == 1)
					rank = 1;
				if (id == 16)
					rank += 1;
				if (rank > best_rank)
				{
					best_rank = rank;
					best = k;
				}
			}
			if (best >= 0)
			{
				const unsigned char *r = tab + 6 + best * 12;
				unsigned platform = be16(r);
				unsigned rlen = be16(r + 8), roff = be16(r + 10);
				const unsigned char *text = tab + strings + roff;
				if (platform == 1 || platform == 0)
				{
					int n = (int)rlen;
					if (n >= room)
						n = room - 1;
					memcpy(out, text, (size_t)n);
					out[n] = 0;
					found = n > 0;
				}
				else
					found = utf16_to_utf8(text, (int)rlen, out, room) > 0;
			}
		}
		free(tab);
		break;
	}
done:
	fclose(f);
	return found;
}

/* `paths`, one a line; JSON of each file's path and family name. A file
   that is no font is left out. */
int ely_font_names(fz_context *ctx, const char *paths, unsigned char **data, size_t *len)
{
	fz_buffer *buf = NULL;
	fz_output *out = NULL;
	const char *s = paths;
	int first = 1;
	fz_var(buf);
	fz_var(out);
	fz_try(ctx)
	{
		buf = fz_new_buffer(ctx, 1024);
		out = fz_new_output_with_buffer(ctx, buf);
		fz_write_string(ctx, out, "[");
		while (*s)
		{
			const char *end = strchr(s, '\n');
			size_t n = end ? (size_t)(end - s) : strlen(s);
			char path[1024], family[256];
			if (n > 0 && n < sizeof path)
			{
				memcpy(path, s, n);
				path[n] = 0;
				if (family_of(path, family, sizeof family))
				{
					fz_write_string(ctx, out, first ? "{\"path\":" : ",{\"path\":");
					ely_json_string(ctx, out, path);
					fz_write_string(ctx, out, ",\"family\":");
					ely_json_string(ctx, out, family);
					fz_write_string(ctx, out, "}");
					first = 0;
				}
			}
			if (!end)
				break;
			s = end + 1;
		}
		fz_write_string(ctx, out, "]");
		fz_close_output(ctx, out);
		*len = fz_buffer_extract(ctx, buf, data);
	}
	fz_always(ctx)
	{
		fz_drop_output(ctx, out);
		fz_drop_buffer(ctx, buf);
	}
	fz_catch(ctx)
		return ely_fail(ctx);
	return 0;
}
