package appwin

import (
	"image"

	"gioui.org/io/event"
	"gioui.org/io/key"
	"gioui.org/layout"

	"github.com/syurodev/fugue/ui/internal/kit"
	"github.com/syurodev/fugue/ui/internal/session"
)

// syncMenu decides the menu over the draft — the slash commands, or the `@`
// files — opens it while the draft changed since the composer synced it and the
// input holds focus, closes it otherwise, and forwards the open menu's keys
// (§6.14: the list never takes focus). It returns the menu, the entry a key
// chose, and whether a Return was the menu's, so the composer keeps it from
// also submitting the draft.
func (c *composer) syncMenu(gtx *layout.Context, sc *screens, st *composerState, sess session.Session, draft string, disabled bool) (*promptMenu, string, bool) {
	var pm *promptMenu
	if !disabled {
		if query, isSlash := session.SlashQuery(draft); isSlash {
			pm = &promptMenu{items: c.suggestItems(sc.commandsFor(sess.ID), query), query: query, loading: sc.commandsPending(sess.ID)}
		} else {
			pm = c.mentionMenu(sc, draft, mentionRoot{sess.WorkspaceID, sess.RootName}, &st.mentionTokens)
		}
	}
	if pm == nil {
		st.menu.Close()
		return &promptMenu{}, "", false
	}
	chosen, ateReturn := syncSlashMenu(gtx, st.area, st.menu, st.menuDraft, draft, pm.items)
	return pm, chosen, ateReturn
}

// syncSlashMenu is the menu's keyboard half, shared by the session composer
// and the draft: it opens the menu for a draft it has not synced yet while the
// input has focus, then forwards the keys.
func syncSlashMenu(gtx *layout.Context, area *kit.TextAreaState, menu *kit.SuggestListState, synced, draft string, items []kit.SuggestItem) (chosen string, ateReturn bool) {
	if gtx.Focused(area.Tag()) && draft != synced {
		menu.Open()
	}
	return slashMenuKeys(gtx, area, menu, items)
}

// layoutMenu draws the open menu below the input row, anchors to the row, and
// makes a choice the whole prompt (§9: a command is the entire prompt, never
// a fragment inside it) or, for a file, a mention token.
func (c *composer) layoutMenu(env *kit.Env, gtx *layout.Context, sc *screens, st *composerState, draft, chosen string, pm *promptMenu, rowDims layout.Dimensions) {
	st.menuDraft = layoutSlashMenu(env, gtx, sc, &slashMenuView{
		area: st.area, menu: st.menu, draft: draft, query: pm.query, chosen: chosen, items: pm.items,
		anchor:  image.Rect(0, 0, rowDims.Size.X, rowDims.Size.Y),
		loading: pm.loading, empty: pm.empty, noRes: pm.noRes, apply: pm.apply,
	})
	if st.history.active {
		// A recalled "/cmd" or "@file" is history, not a new command to suggest.
		st.menuDraft = st.area.Text()
	}
}

// slashMenuView is one frame's inputs to layoutSlashMenu.
type slashMenuView struct {
	area    *kit.TextAreaState
	menu    *kit.SuggestListState
	draft   string
	query   string
	chosen  string
	items   []kit.SuggestItem
	anchor  image.Rectangle
	loading bool
	// empty and noRes word the menu's empty states; apply rewrites the prompt
	// for a choice. Zero values mean the slash menu's words and rewrite.
	empty, noRes string
	apply        func(id string) (text string, reopen bool)
}

// layoutSlashMenu draws the menu and applies a choice to the input. It returns
// the draft the menu has now synced, so a choice does not reopen the menu
// until the draft changes again.
func layoutSlashMenu(env *kit.Env, gtx *layout.Context, sc *screens, v *slashMenuView) string {
	res, err := v.menu.Layout(env, gtx, &kit.SuggestProps{
		Items:     v.items,
		Anchor:    v.anchor,
		Query:     v.query,
		Loading:   v.loading,
		EmptyText: fallbackStr(v.empty, "No commands"),
		NoResText: fallbackStr(v.noRes, "No matching command"),
		MinWidth:  v.anchor.Dx(),
	})
	if err != nil {
		sc.fail(err)
	}
	chosen := v.chosen
	if chosen == "" {
		chosen = res.Chosen
	}
	if chosen == "" {
		return v.draft
	}
	text, reopen := chosen, false
	if v.apply != nil {
		text, reopen = v.apply(chosen)
	}
	v.area.SetText(text)
	v.area.MoveCaretToEnd()
	if reopen {
		// A folder keeps browsing: an unsynced draft reopens the menu.
		return ""
	}
	return text
}

// slashMenuKeys forwards the menu's keys while it is open: navigation moves the
// highlight, Return and Enter choose, Escape closes. It reports the chosen
// command and whether a Return was the menu's, so the composer keeps it from
// also submitting the draft.
func slashMenuKeys(gtx *layout.Context, area *kit.TextAreaState, menu *kit.SuggestListState, items []kit.SuggestItem) (chosen string, ateReturn bool) {
	if !menu.IsOpen() {
		return "", false
	}
	tag := area.Tag()
	filters := []event.Filter{
		key.Filter{Focus: tag, Name: key.NameUpArrow},
		key.Filter{Focus: tag, Name: key.NameDownArrow},
		key.Filter{Focus: tag, Name: key.NameHome},
		key.Filter{Focus: tag, Name: key.NameEnd},
		key.Filter{Focus: tag, Name: key.NamePageUp},
		key.Filter{Focus: tag, Name: key.NamePageDown},
		key.Filter{Focus: tag, Name: key.NameReturn},
		key.Filter{Focus: tag, Name: key.NameEnter},
		key.Filter{Focus: tag, Name: key.NameEscape},
	}
	for {
		e, ok := gtx.Event(filters...)
		if !ok {
			return chosen, ateReturn
		}
		ke, isKey := e.(key.Event)
		if !isKey || ke.State != key.Press {
			continue
		}
		id, _, handled := menu.HandleKey(ke, items)
		if id != "" {
			chosen = id
		}
		if handled && (ke.Name == key.NameReturn || ke.Name == key.NameEnter) {
			ateReturn = true
		}
	}
}
