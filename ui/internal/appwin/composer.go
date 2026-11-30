package appwin

import (
	"image"
	"strings"

	"gioui.org/io/event"
	"gioui.org/io/key"
	"gioui.org/layout"
	"gioui.org/unit"

	"github.com/syurodev/fugue/pkg/client"

	"github.com/syurodev/fugue/ui/internal/kit"
	"github.com/syurodev/fugue/ui/internal/session"
	"github.com/syurodev/fugue/ui/internal/theme"
)

// The composer (F10.4b, desktop-app §5): the open session's multi-line IME
// input, its slash menu over the vendor and `/fugue:` groups, and the
// Send/Steer/Stop actions the session state gates. The kit pieces hold the
// widget state (UK-02); the composer decides what they mean and posts every
// write through the session.Poster, never blocking the window goroutine.
// The submit key is the composer's own (§6.9): Enter sends or steers,
// Shift+Enter inserts the newline, and with a Vietnamese IME active the
// platform consumes plain letters, which is why every app shortcut elsewhere
// uses a modifier.

// composerMaxLines caps the input box; longer drafts scroll inside it and
// ScrollToCaret keeps the caret in view (§6.9).
const composerMaxLines = 8

// The session states the composer gates on, mirroring the vendor session
// state machine's wire values; reasonVaultLocked is the one waiting reason
// the failure UX names (F10.5e).
const (
	stateReady            = "ready"
	stateRunning          = "running"
	stateAwaitingApproval = "awaiting_approval"
	stateStarting         = "starting"
	stateWaiting          = "waiting"
	stateDetached         = "detached"
	stateClosed           = "closed"

	reasonVaultLocked = "vault_locked"
)

// // composerState is one session's composer view state, kept per session like
// the transcript scroll state: the kit pieces and the last failed write.
type composerState struct {
	area   *kit.TextAreaState
	menu   *kit.SuggestListState
	send   *kit.IconButtonState
	stop   *kit.IconButtonState
	resume *kit.ButtonState
	close  *kit.ButtonState
	// lastErr is the write failure the composer could not act on, shown
	// under the input; a failed send puts the draft back while the user has
	// not typed since.
	lastErr string
	// menuDraft is the draft the slash menu last synced: a choice rewrites
	// the draft to the command, and the menu only reopens once the draft
	// changes again — otherwise Enter on the chosen command would choose it
	// forever instead of sending it.
	menuDraft string
}

// newComposerState builds the state of one session's composer.
func newComposerState() *composerState {
	return &composerState{
		area:   kit.NewTextAreaState(),
		menu:   kit.NewSuggestListState(),
		send:   kit.NewIconButtonState(),
		stop:   kit.NewIconButtonState(),
		resume: kit.NewButtonState(),
		close:  kit.NewButtonState(),
	}
}

// composer is the window's write side: one view state per session, the draft
// session state, and the vendor probes/capabilities the probe read reported.
type composer struct {
	states       map[string]*composerState
	sessionChips map[string]*sessionChipSet
	draft        *draftSession
	poster       *session.Poster
	// caps and probes hold the probed capabilities and probes by vendor name;
	// a vendor without a probe supports nothing.
	caps map[string]client.Capability
	// lastCommands is the last command list read per source, for the draft.
	lastCommands map[commandSource]*session.Commands
	probes       map[string]client.VendorProbe
	probeFailed  bool
}

// newComposer builds the composer over the poster.
func newComposer(poster *session.Poster) *composer {
	return &composer{
		states:       map[string]*composerState{},
		sessionChips: map[string]*sessionChipSet{},
		draft:        newDraftSession(),
		poster:       poster,
		caps:         map[string]client.Capability{},
		lastCommands: map[commandSource]*session.Commands{},
		probes:       map[string]client.VendorProbe{},
	}
}

// stateFor returns the session's composer state, building it on first use.
func (c *composer) stateFor(id string) *composerState {
	st, ok := c.states[id]
	if !ok {
		st = newComposerState()
		c.states[id] = st
	}
	return st
}

// suggestItems maps the session's command model onto the menu's rows: the
// vendor group first in vendor order, the `/fugue:` group after it (§9),
// prefix matches before substring ones within each group.
func (c *composer) suggestItems(cmds *session.Commands, query string) []kit.SuggestItem {
	sugs := cmds.Suggest(query)
	items := make([]kit.SuggestItem, 0, len(sugs))
	for _, s := range sugs {
		items = append(items, kit.SuggestItem{ID: s.ID, Label: s.ID, Secondary: s.Secondary, Disabled: s.Disabled})
	}
	return items
}

// action decides the composer's primary action for the session state: send
// on a ready session, steer on a running one the vendor steers, nothing
// otherwise.
func (c *composer) action(sess session.Session) (kind session.PostKind, ok bool) {
	switch sess.State {
	case stateReady:
		return session.PostSend, true
	case stateRunning, stateAwaitingApproval:
		if c.steerOK(sess.Vendor) {
			return session.PostSteer, true
		}
	}
	return 0, false
}

// layout draws the centered rounded bordered composer card for one session
// (wrapped in layoutTeamChatWidth with error above when not inside lead card).
func (c *composer) layout(env *kit.Env, gtx *layout.Context, sc *screens, target string, connected bool) layout.Dimensions {
	if target == "" {
		return layout.Dimensions{}
	}
	st := c.stateFor(target)
	if _, known := sc.sidebar.Lookup(target); !known {
		return layout.Dimensions{}
	}
	dims := layoutTeamChatWidth(gtx, env, theme.SpaceLG, func(g layout.Context) layout.Dimensions {
		return layout.Flex{Axis: layout.Vertical}.Layout(g,
			layout.Rigid(func(gtx layout.Context) layout.Dimensions {
				return c.layoutErr(env, &gtx, st, theme.SpaceSM, true)
			}),
			layout.Rigid(func(gtx layout.Context) layout.Dimensions {
				return layoutLeadComposerSurface(gtx, env, st.area, func(gtx layout.Context) layout.Dimensions {
					return c.layoutSessionComposer(env, &gtx, sc, target, connected, false)
				})
			}),
		)
	})
	dims.Size.Y = max(dims.Size.Y, gtx.Constraints.Min.Y)
	return dims
}

func (c *composer) layoutSessionComposer(env *kit.Env, gtx *layout.Context, sc *screens, target string, connected, lead bool) layout.Dimensions {
	if target == "" {
		return layout.Dimensions{}
	}
	st := c.stateFor(target)
	sess, known := sc.sidebar.Lookup(target)
	if !known {
		return layout.Dimensions{}
	}
	disabled := !connected || sess.State == stateStarting || sess.State == stateWaiting ||
		sess.State == stateDetached || sess.State == stateClosed

	// The draft as this frame's decisions see it: the editor applies the
	// frame's typing during the layout below, so the sync at the end records
	// this snapshot, not whatever the frame's own typing produced.
	draft := st.area.Text()
	query, isSlash := session.SlashQuery(draft)
	items, chosen, ateReturn := c.syncMenu(gtx, sc, st, target, draft, query, isSlash, disabled)

	var rowDims layout.Dimensions
	var children []layout.FlexChild
	children = append(children,
		layout.Rigid(func(gtx layout.Context) layout.Dimensions {
			local := gtx
			rowDims = c.layoutInput(env, &local, sc, st, sess, disabled, ateReturn, lead)
			return rowDims
		}),
		spacerH(theme.SpaceSM),
		layout.Rigid(func(gtx layout.Context) layout.Dimensions {
			return layout.Flex{Axis: layout.Horizontal, Alignment: layout.Middle}.Layout(gtx,
				layout.Flexed(1, func(gtx layout.Context) layout.Dimensions {
					local := gtx
					return c.layoutSessionChips(env, &local, sc, sess)
				}),
				layout.Rigid(func(gtx layout.Context) layout.Dimensions {
					local := gtx
					return c.layoutActions(env, &local, sc, st, sess, disabled)
				}),
			)
		}),
	)
	if lead {
		children = append(children, layout.Rigid(func(gtx layout.Context) layout.Dimensions {
			return c.layoutErr(env, &gtx, st, theme.SpaceXS, false)
		}))
	}
	row := layout.Flex{Axis: layout.Vertical}.Layout(*gtx, children...)
	c.layoutMenu(env, gtx, sc, st, target, draft, query, chosen, items, rowDims)
	return row
}

// syncMenu opens the slash menu while the draft names a command the composer
// has not synced yet and the input holds focus, closes it otherwise, and
// forwards the open menu's keys (§6.14: the list never takes focus). It
// returns the suggestion rows, the command a key chose, and whether a Return
// was the menu's, so the composer keeps it from also submitting the draft.
func (c *composer) syncMenu(gtx *layout.Context, sc *screens, st *composerState, target, draft, query string, isSlash, disabled bool) ([]kit.SuggestItem, string, bool) {
	if disabled || !isSlash {
		st.menu.Close()
		return nil, "", false
	}
	items := c.suggestItems(sc.commandsFor(target), query)
	chosen, ateReturn := syncSlashMenu(gtx, st.area, st.menu, st.menuDraft, draft, items)
	return items, chosen, ateReturn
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
// a fragment inside it).
func (c *composer) layoutMenu(env *kit.Env, gtx *layout.Context, sc *screens, st *composerState, target, draft, query, chosen string, items []kit.SuggestItem, rowDims layout.Dimensions) {
	synced := layoutSlashMenu(env, gtx, sc, &slashMenuView{
		area: st.area, menu: st.menu, draft: draft, query: query, chosen: chosen, items: items,
		anchor: image.Rect(0, 0, rowDims.Size.X, rowDims.Size.Y), loading: sc.commandsPending(target),
	})
	st.menuDraft = synced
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
		EmptyText: "No commands",
		NoResText: "No matching command",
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
	v.area.SetText(chosen)
	v.area.MoveCaretToEnd()
	return chosen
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

// layoutInput draws the borderless input area inside the composer card; the
// area grows to composerMaxLines and scrolls inside past that.
func (c *composer) layoutInput(env *kit.Env, gtx *layout.Context, sc *screens, st *composerState, sess session.Session, disabled, ateReturn, lead bool) layout.Dimensions {
	local := *gtx
	props := &kit.TextAreaProps{
		Placeholder:  "Message, / for commands",
		MaxLines:     composerMaxLines,
		EnterSubmits: true,
		Disabled:     disabled,
		Helper:       stateHelper(sess),
		Borderless:   true,
	}
	if lead {
		props.Placeholder = "Message the lead…"
	}
	ev := st.area.Layout(env, &local, props)
	if ev.FocusLost {
		st.menu.Close()
	}
	if ev.Submitted && !ateReturn {
		kind, ok := c.action(sess)
		c.submit(sc, st, sess, kind, ok)
	}
	st.area.ScrollToCaret()
	return st.area.Measure(env, &local, props)
}

// submit posts the draft as the session state's action and clears it; a
// failed send puts the words back (applyPostResult). A send or steer arms
// the new-turn anchor (F10.4d): the sent message lands near the top.
func (c *composer) submit(sc *screens, st *composerState, sess session.Session, kind session.PostKind, ok bool) {
	text := strings.TrimSpace(st.area.Text())
	if !ok || text == "" {
		return
	}
	switch kind {
	case session.PostSend:
		c.poster.Send(sess.ID, text)
		sc.armTurnAnchor(sess.ID)
	case session.PostSteer:
		c.poster.Steer(sess.ID, text)
		sc.armTurnAnchor(sess.ID)
	case session.PostStart, session.PostResume, session.PostInterrupt, session.PostClose:
		// The primary action never carries these kinds: starts go through
		// the start flow, stops and closes through their own buttons.
	}
	st.area.SetText("")
	st.lastErr = ""
}

// roundAction is one of the composer's round buttons as the session state
// decides it: the arrow (send or steer) or the stop square.
type roundAction struct {
	stop     bool
	label    string
	disabled bool
}

// roundActions decides the round buttons: the arrow, and Stop on an active
// turn. While a turn runs, Stop replaces the arrow unless the vendor steers
// and there is text to steer with, in which case the arrow stays as Steer
// beside it.
func (c *composer) roundActions(sess session.Session, typed, disabled bool) []roundAction {
	kind, actionable := c.action(sess)
	stopShown := turnActive(sess.State) && c.interruptOK(sess.Vendor)
	var out []roundAction
	if !stopShown || (kind == session.PostSteer && typed) {
		label := tipSend
		if kind == session.PostSteer {
			label = tipSteer
		}
		out = append(out, roundAction{label: label, disabled: disabled || !actionable || !typed})
	}
	if stopShown {
		out = append(out, roundAction{stop: true, label: tipStop, disabled: disabled})
	}
	return out
}

// layoutActions draws the action row: the round buttons and, on a detached
// session, the resume and close buttons (F10.5e).
func (c *composer) layoutActions(env *kit.Env, gtx *layout.Context, sc *screens, st *composerState, sess session.Session, disabled bool) layout.Dimensions {
	kind, actionable := c.action(sess)
	var children []layout.FlexChild
	for _, a := range c.roundActions(sess, strings.TrimSpace(st.area.Text()) != "", disabled) {
		if a.stop {
			children = append(children, layoutRoundButton(env, sc, st.stop, stopButtonProps(a.disabled),
				func() { c.poster.Interrupt(sess.ID) }))
			continue
		}
		children = append(children, layoutRoundButton(env, sc, st.send, arrowButtonProps(a.label, a.disabled, false),
			func() { c.submit(sc, st, sess, kind, actionable) }))
	}
	if sess.State == stateDetached {
		children = append(children,
			c.button(env, sc, st.resume, "Resume", kit.Primary, disabled,
				func() { c.poster.ResumeSession(sess.ID, client.SessionProfile{}) }),
			c.button(env, sc, st.close, "Close", kit.Secondary, disabled,
				func() { c.poster.CloseSession(sess.ID) }))
	}
	local := *gtx
	return layout.Flex{Axis: layout.Horizontal, Alignment: layout.Middle}.Layout(local, children...)
}

// button lays one action button out and runs act on its click.
func (c *composer) button(env *kit.Env, sc *screens, st *kit.ButtonState, label string, variant kit.ButtonVariant, disabled bool, act func()) layout.FlexChild {
	return layout.Rigid(func(gtx layout.Context) layout.Dimensions {
		local := gtx
		return layout.Inset{Left: theme.SpaceSM}.Layout(local, func(gtx layout.Context) layout.Dimensions {
			l := gtx
			props := kit.ButtonProps{Text: label, Variant: variant, Size: kit.SizeSM, Disabled: disabled}
			clicked, err := st.Layout(env, &l, props)
			if err != nil {
				sc.fail(err)
			}
			if clicked {
				act()
			}
			return st.Measure(env, &l, props)
		})
	})
}

// layoutErr draws the composer's write failure above the card (bottom gap) or
// below the input inside a lead composer (top gap).
func (c *composer) layoutErr(env *kit.Env, gtx *layout.Context, st *composerState, gap unit.Dp, above bool) layout.Dimensions {
	if st.lastErr == "" {
		return layout.Dimensions{}
	}
	inset := layout.Inset{Top: gap}
	if above {
		inset = layout.Inset{Bottom: gap}
	}
	local := *gtx
	return inset.Layout(local, func(gtx layout.Context) layout.Dimensions {
		l := gtx
		l.Constraints.Min.X = 0
		return kit.Label(env, &l, theme.TypeSmall(), env.Th.Status().Danger, st.lastErr)
	})
}
