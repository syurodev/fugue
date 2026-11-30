package appwin

import (
	"fmt"
	"strings"

	"github.com/syurodev/fugue/ui/internal/session"
)

const helperLoadingWorkspace = "Loading workspace details…"

// draftDetailLoading reports that the draft's workspace detail has not
// arrived, so its roots are unknown.
func (c *composer) draftDetailLoading(sc *screens) bool {
	d := c.draft
	if d.wsID == "" {
		return false
	}
	_, ok := sc.workspaces.DetailFor(d.wsID)
	return !ok
}

// draftHelper is the helper line under the draft's text area.
func (c *composer) draftHelper(sc *screens) string {
	switch {
	case c.attachBlockReason(c.draft.vendor, c.draft.attach.items) != "":
		return c.attachBlockReason(c.draft.vendor, c.draft.attach.items)
	case c.draft.attach.err != "":
		return c.draft.attach.err
	case c.draft.starting:
		return helperStarting
	case c.draft.active && c.draftDetailLoading(sc):
		return helperLoadingWorkspace
	}
	return ""
}

// reportLostStart surfaces a failed start whose draft was closed or replaced
// before the result arrived, and hands the prompt back when the draft in view
// is empty, so the text is never lost silently.
func (c *composer) reportLostStart(sc *screens, rec *pendingDraftStart, err error) {
	name := rec.wsID
	if ws, ok := sc.workspaces.Lookup(rec.wsID); ok && ws.Name != "" {
		name = ws.Name
	}
	sc.fail(fmt.Errorf("start the session in %s: %w", name, err))
	d := c.draft
	if d.active && strings.TrimSpace(d.area.Text()) == "" {
		d.area.SetText(rec.prompt)
	}
}

// closeDraftWhenMainMoved drops the draft once the main slot shows anything
// other than the empty session ref the draft renders in.
func (s *screens) closeDraftWhenMainMoved() {
	if !s.composer.draft.active {
		return
	}
	if ref := s.grid.mainRef(); ref.Kind != KindSession || ref.ID != "" {
		s.closeDraft()
	}
}

// refreshDraftDefaults re-derives an untouched draft's vendor and model once
// probe results change which vendors are usable.
func (s *screens) refreshDraftDefaults() {
	d := s.composer.draft
	if d.active && !d.touched {
		s.composer.applyDraftDefaults(s, d.wsID)
	}
}

// reconcileDraft keeps the active draft's workspace and root consistent when
// workspace metadata updates. A workspace that vanished is never swapped for
// another silently: the draft shows its workspace chip and says so.
func (s *screens) reconcileDraft() {
	d := s.composer.draft
	if !d.active {
		return
	}
	if d.wsID == "" {
		d.fromStartScreen = true
		d.wsID = s.lastUsedWorkspaceID()
		if d.wsID != "" {
			s.composer.applyDraftDefaults(s, d.wsID)
		}
		return
	}
	if _, ok := s.workspaces.Lookup(d.wsID); !ok {
		d.fromStartScreen = true
		d.wsID = s.lastUsedWorkspaceID()
		d.lastErr = "The workspace for this draft was removed. Check the workspace chip before sending."
		d.refused = false
		s.composer.applyDraftDefaults(s, d.wsID)
		return
	}
	roots := usableWorkspaceRoots(s, d.wsID)
	if len(roots) <= 1 {
		d.rootSel = ""
		return
	}
	preferred := d.rootSel
	if latest, ok := latestWorkspaceSession(s, d.wsID); ok && preferred == "" {
		preferred = latest.RootName
	}
	d.rootSel = pickDefaultRoot(s, d.wsID, preferred)
}

func (s *screens) lastUsedWorkspaceID() string {
	var best session.Session
	var hasBest bool
	sessions := s.sidebar.List()
	for i := range sessions {
		sess := &sessions[i]
		if sess.WorkspaceID == "" {
			continue
		}
		if _, ok := s.workspaces.Lookup(sess.WorkspaceID); !ok {
			continue
		}
		if !hasBest || sessionSortTime(sess) >= sessionSortTime(&best) {
			best = *sess
			hasBest = true
		}
	}
	if hasBest {
		return best.WorkspaceID
	}
	if list := s.workspaces.List(); len(list) > 0 {
		return list[0].ID
	}
	return ""
}
