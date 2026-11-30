package appwin

import (
	"image"

	"gioui.org/layout"

	"github.com/syurodev/fugue/ui/internal/kit"
	"github.com/syurodev/fugue/ui/internal/session"
	"github.com/syurodev/fugue/ui/internal/theme"
)

const helperStarting = "starting…"

// turnActive reports a state whose turn the stop button ends.
func turnActive(state string) bool {
	return state == stateRunning || state == stateAwaitingApproval
}

// measure returns the full outer composer height at the current slot width:
// the optional error above the card, the rounded bordered card padding, the
// borderless input, the bottom toolbar, and the outer bottom margin.
func (c *composer) measure(env *kit.Env, gtx *layout.Context, sc *screens, target string) int {
	if target == "" {
		return 0
	}
	st := c.stateFor(target)
	if _, known := sc.sidebar.Lookup(target); !known {
		return 0
	}
	cardW := teamChatWidth(gtx)
	pad := gtx.Dp(theme.SpaceLG)
	innerW := max(cardW-2*pad, 0)
	inner := *gtx
	inner.Constraints = layout.Constraints{Min: image.Pt(innerW, 0), Max: image.Pt(innerW, gtx.Constraints.Max.Y)}
	row := 2*pad + c.measureSessionBody(env, &inner, sc, target, false) + pad
	if st.lastErr != "" {
		row += measureLabel(env, gtx, theme.TypeSmall(), env.Th.Status().Danger, st.lastErr, cardW).Y + gtx.Dp(theme.SpaceSM)
	}
	return row
}

// measureInner measures the inner composer body for lead composers that are
// already framed by layoutTeamLeadComposer.
func (c *composer) measureInner(env *kit.Env, gtx *layout.Context, sc *screens, target string) int {
	return c.measureSessionBody(env, gtx, sc, target, true)
}

func (c *composer) measureSessionBody(env *kit.Env, gtx *layout.Context, sc *screens, target string, includeErr bool) int {
	if target == "" {
		return 0
	}
	st := c.stateFor(target)
	sess, known := sc.sidebar.Lookup(target)
	if !known {
		return 0
	}
	area := st.area.Measure(env, gtx, &kit.TextAreaProps{
		MaxLines: composerMaxLines, EnterSubmits: true, Helper: c.sessionHelper(sess, st), Borderless: true,
	}).Size.Y
	toolbarH := max(c.actionMeasure(env, gtx, st, sess), max(gtx.Dp(theme.ControlXS), gtx.Dp(theme.HitMin)))
	row := attachRowHeight(gtx, st.attach) + area + gtx.Dp(theme.SpaceSM) + toolbarH
	if includeErr && st.lastErr != "" {
		line := measureLabel(env, gtx, theme.TypeSmall(), env.Th.Status().Danger, st.lastErr, gtx.Constraints.Max.X)
		row += line.Y + gtx.Dp(theme.SpaceXS)
	}
	return row
}

// actionMeasure is the action row's height: the round buttons are one box
// tall, and a detached session's text buttons are no taller.
func (c *composer) actionMeasure(env *kit.Env, gtx *layout.Context, st *composerState, sess session.Session) int {
	row := st.send.Measure(env, gtx, arrowButtonProps(tipSend, false, false)).Size.Y
	if sess.State == stateDetached {
		resume := st.resume.Measure(env, gtx, kit.ButtonProps{
			Text: "Resume", Variant: kit.Primary, Size: kit.SizeSM,
		}).Size.Y
		closer := st.close.Measure(env, gtx, kit.ButtonProps{
			Text: "Close", Variant: kit.Secondary, Size: kit.SizeSM,
		}).Size.Y
		row = max(row, resume, closer)
	}
	return row
}

// stateHelper is the input's helper line for a state that cannot accept
// input yet.
func stateHelper(sess session.Session) string {
	switch sess.State {
	case stateStarting:
		return helperStarting
	case stateWaiting:
		return "waiting: " + sess.WaitingReason
	case stateDetached:
		return "detached"
	case stateClosed:
		return "closed"
	}
	return ""
}

// sessionHelper is the input's helper line: the state's, or the reason the
// attachments cannot be sent, or a failed attachment pick.
func (c *composer) sessionHelper(sess session.Session, st *composerState) string {
	if h := stateHelper(sess); h != "" {
		return h
	}
	if reason := c.attachBlockReason(sess.Vendor, st.attach.items); reason != "" {
		return reason
	}
	return st.attach.err
}
