package appwin

import (
	"gioui.org/layout"

	"github.com/syurodev/fugue/ui/internal/kit"
	"github.com/syurodev/fugue/ui/internal/theme"
)

// The composer's primary actions are round icon buttons (FUG-121): the arrow
// sends or steers, the filled square stops a running turn, and a spinner
// replaces the arrow while a draft's session starts. Their accessible names
// are the tooltips.
const (
	tipSend     = "Send (Enter)"
	tipSteer    = "Steer"
	tipStop     = "Stop"
	tipStarting = "Starting session"
)

// arrowButtonProps is the arrow button's look: dimmed when it cannot act, a
// spinner while busy. Busy wins over disabled so the spinner shows.
func arrowButtonProps(label string, disabled, busy bool) *kit.IconButtonProps {
	return &kit.IconButtonProps{
		Icon:     kit.IconArrowUp,
		Label:    label,
		Variant:  kit.IconButtonPrimaryRound,
		Disabled: disabled && !busy,
		Busy:     busy,
	}
}

func stopButtonProps(disabled bool) *kit.IconButtonProps {
	return &kit.IconButtonProps{
		Icon:       kit.IconSquare,
		Label:      tipStop,
		Variant:    kit.IconButtonPrimaryRound,
		IconFilled: true,
		Disabled:   disabled,
	}
}

// layoutRoundButton draws one round action with the gap that separates it
// from its left neighbour and runs act on a click.
func layoutRoundButton(env *kit.Env, sc *screens, st *kit.IconButtonState, props *kit.IconButtonProps, act func()) layout.FlexChild {
	return layout.Rigid(func(gtx layout.Context) layout.Dimensions {
		return layout.Inset{Left: theme.SpaceSM}.Layout(gtx, func(gtx layout.Context) layout.Dimensions {
			l := gtx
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
