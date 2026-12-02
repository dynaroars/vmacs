/* undo.c, vmacs (derived from Atto Emacs), Public Domain */

#include "header.h"

#define UNDO_MAX_COALESCE 20

static undo_t *new_undo(buffer_t *bp, int type, point_t pt, point_t cursor,
                        point_t len, point_t old_len, const char_t *old_data)
{
	undo_t *u = (undo_t *)malloc(sizeof(undo_t));
	if (u == NULL)
		return NULL;

	u->u_data = NULL;
	if (old_len > 0 && old_data != NULL) {
		u->u_data = (char_t *)malloc((size_t)old_len * sizeof(char_t));
		if (u->u_data == NULL) {
			free(u);
			return NULL;
		}
		memcpy(u->u_data, old_data, (size_t)old_len * sizeof(char_t));
	}

	u->u_type = type;
	u->u_point = pt;
	u->u_cursor = cursor;
	u->u_len = len;
	u->u_old_len = old_len;
	u->u_saved_mod = (bp->b_flags & B_MODIFIED) ? 1 : 0;
	u->u_no_coalesce = 0;
	u->u_prev = bp->b_undo;
	bp->b_undo = u;
	return u;
}

void undo_record_insert(buffer_t *bp, point_t pt, point_t cursor, point_t len, char_t ch, int coalesce)
{
	undo_t *top = bp->b_undo;
	undo_t *u;

	if (coalesce && len == 1 && ch != '\n' && top != NULL &&
	    top->u_type == UNDO_INSERT &&
	    !top->u_no_coalesce &&
	    top->u_point + top->u_len == pt &&
	    top->u_len < UNDO_MAX_COALESCE) {
		top->u_len += len;
		return;
	}
	u = new_undo(bp, UNDO_INSERT, pt, cursor, len, 0, NULL);
	if (u != NULL && (!coalesce || ch == '\n'))
		u->u_no_coalesce = 1;
}

void undo_record_delete(buffer_t *bp, point_t pt, point_t cursor, point_t len, const char_t *data)
{
	if (len <= 0 || data == NULL)
		return;
	(void)new_undo(bp, UNDO_DELETE, pt, cursor, 0, len, data);
}

void undo_record_replace(buffer_t *bp, point_t pt, point_t cursor,
                         point_t old_len, const char_t *old_data, point_t new_len)
{
	(void)new_undo(bp, UNDO_REPLACE, pt, cursor, new_len, old_len, old_data);
}

void undo_mark_saved(buffer_t *bp)
{
	undo_t *u;
	for (u = bp->b_undo; u != NULL; u = u->u_prev)
		u->u_saved_mod = 1;
}

void undo_clear(buffer_t *bp)
{
	undo_t *u = bp->b_undo;
	while (u != NULL) {
		undo_t *prev = u->u_prev;
		if (u->u_data != NULL)
			free(u->u_data);
		free(u);
		u = prev;
	}
	bp->b_undo = NULL;
}

void undo(void)
{
	undo_t *u = curbp->b_undo;
	point_t end_p;

	if (u == NULL) {
		msg("No further undo information");
		return;
	}

	curbp->b_undo = u->u_prev;

	switch (u->u_type) {
	case UNDO_INSERT:
		movegap(curbp, u->u_point);
		if (curbp->b_egap + u->u_len <= curbp->b_ebuf)
			curbp->b_egap += u->u_len;
		break;

	case UNDO_DELETE:
		if (curbp->b_egap - curbp->b_gap < u->u_old_len && !growgap(curbp, u->u_old_len)) {
			/* restore stack entry on OOM */
			u->u_prev = curbp->b_undo;
			curbp->b_undo = u;
			return;
		}
		movegap(curbp, u->u_point);
		memcpy(curbp->b_gap, u->u_data, (size_t)u->u_old_len * sizeof(char_t));
		curbp->b_gap += u->u_old_len;
		break;

	case UNDO_REPLACE:
		movegap(curbp, u->u_point);
		if (curbp->b_egap + u->u_len <= curbp->b_ebuf)
			curbp->b_egap += u->u_len;
		if (u->u_old_len > 0) {
			if (curbp->b_egap - curbp->b_gap < u->u_old_len && !growgap(curbp, u->u_old_len)) {
				u->u_prev = curbp->b_undo;
				curbp->b_undo = u;
				return;
			}
			movegap(curbp, u->u_point);
			memcpy(curbp->b_gap, u->u_data, (size_t)u->u_old_len * sizeof(char_t));
			curbp->b_gap += u->u_old_len;
		}
		break;
	}

	end_p = pos(curbp, curbp->b_ebuf);
	curbp->b_point = u->u_cursor;
	if (curbp->b_point < 0)
		curbp->b_point = 0;
	if (curbp->b_point > end_p)
		curbp->b_point = end_p;

	if (curbp->b_mark != NOMARK && curbp->b_mark > end_p)
		curbp->b_mark = NOMARK;

	if (u->u_saved_mod)
		curbp->b_flags |= B_MODIFIED;
	else
		curbp->b_flags &= ~B_MODIFIED;

	if (curbp->b_point < curbp->b_page || curbp->b_point >= curbp->b_epage)
		curbp->b_reframe = 1;

	if (u->u_data != NULL)
		free(u->u_data);
	free(u);

	msg("Undo!");
}
