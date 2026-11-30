package appwin

import (
	"gioui.org/io/key"
	"gioui.org/layout"

	"github.com/syurodev/fugue/ui/internal/kit"
)

// historyNav is one input's prompt-history cursor (FUG-121). With the input
// empty, Up recalls the session's previous prompt and Up and Down walk the
// earlier ones; Down past the newest empties the input again. The keys are
// claimed only while the input is empty or still holds exactly the prompt
// recalled, so an open slash or `@` menu keeps its own keys and an IME
// composing — which puts text in the input — keeps the arrows for its
// candidate list.
type historyNav struct {
	cursor   int
	recalled string
	active   bool
}

// reset forgets the browsing position, after a send.
func (h *historyNav) reset() { h.active, h.recalled = false, "" }

// handle applies this frame's Up and Down keys to the input over prompts,
// oldest first. menuOpen is whether a suggestion menu holds the keys.
func (h *historyNav) handle(gtx *layout.Context, area *kit.TextAreaState, prompts []string, menuOpen bool) {
	if !h.claims(gtx, area, len(prompts), menuOpen) {
		return
	}
	tag := area.Tag()
	for {
		e, ok := gtx.Event(key.Filter{Focus: tag, Name: key.NameUpArrow}, key.Filter{Focus: tag, Name: key.NameDownArrow})
		if !ok {
			return
		}
		ke, isKey := e.(key.Event)
		if !isKey || ke.State != key.Press {
			continue
		}
		if ke.Name == key.NameUpArrow {
			h.older(area, prompts)
		} else {
			h.newer(area, prompts)
		}
	}
}

// claims reports whether the history owns the arrow keys this frame, dropping a
// stale browsing position when the input no longer holds the recalled prompt.
func (h *historyNav) claims(gtx *layout.Context, area *kit.TextAreaState, prompts int, menuOpen bool) bool {
	text := area.Text()
	if h.active && text != h.recalled {
		h.reset()
	}
	if menuOpen || prompts == 0 || (text != "" && !h.active) {
		return false
	}
	return gtx.Focused(area.Tag())
}

func (h *historyNav) older(area *kit.TextAreaState, prompts []string) {
	if !h.active {
		h.cursor = len(prompts)
	}
	if h.cursor == 0 {
		return
	}
	h.cursor--
	h.show(area, prompts[h.cursor])
}

func (h *historyNav) newer(area *kit.TextAreaState, prompts []string) {
	if !h.active {
		return
	}
	if h.cursor < len(prompts)-1 {
		h.cursor++
		h.show(area, prompts[h.cursor])
		return
	}
	h.reset()
	area.SetText("")
}

func (h *historyNav) show(area *kit.TextAreaState, prompt string) {
	area.SetText(prompt)
	area.MoveCaretToEnd()
	h.active, h.recalled = true, prompt
}
