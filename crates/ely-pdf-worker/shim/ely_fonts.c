/* The family names of font files, for the font list (PDF-03). */

#include <string.h>

#include "ely_shim.h"

/* `paths`, one a line; JSON of each file's path and family name. A file
   that is no font is left out. */
int ely_font_names(fz_context *ctx, const char *paths, unsigned char **data, size_t *len)
{
	fz_buffer *buf = NULL;
	fz_output *out = NULL;
	fz_font *font = NULL;
	const char *s = paths;
	int first = 1;
	fz_var(buf);
	fz_var(out);
	fz_var(font);
	fz_try(ctx)
	{
		buf = fz_new_buffer(ctx, 1024);
		out = fz_new_output_with_buffer(ctx, buf);
		fz_write_string(ctx, out, "[");
		while (*s)
		{
			const char *end = strchr(s, '\n');
			size_t n = end ? (size_t)(end - s) : strlen(s);
			char path[1024];
			if (n > 0 && n < sizeof path)
			{
				memcpy(path, s, n);
				path[n] = 0;
				fz_drop_font(ctx, font);
				font = NULL;
				/* No name given: MuPDF reads the face's own. */
				fz_try(ctx)
					font = fz_new_font_from_file(ctx, NULL, path, 0, 0);
				fz_catch(ctx)
					font = NULL;
				if (font)
				{
					const char *name = fz_font_name(ctx, font);
					if (name && *name)
					{
						fz_write_string(ctx, out, first ? "{\"path\":" : ",{\"path\":");
						ely_json_string(ctx, out, path);
						fz_write_string(ctx, out, ",\"family\":");
						ely_json_string(ctx, out, name);
						fz_write_string(ctx, out, "}");
						first = 0;
					}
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
		fz_drop_font(ctx, font);
		fz_drop_output(ctx, out);
		fz_drop_buffer(ctx, buf);
	}
	fz_catch(ctx)
		return ely_fail(ctx);
	return 0;
}
