package appwin

import (
	"image"
	"strings"

	"github.com/syurodev/fugue/pkg/client"

	"github.com/syurodev/fugue/ui/internal/kit"
	"github.com/syurodev/fugue/ui/internal/session"
)

// draftSession holds the UI-only state of a new unsent draft chat in the main
// slot (FUG-121). Nothing is sent to the host until the user submits the first
// prompt, and drafts are never persisted in the layout document.
type draftSession struct {
	active          bool
	wsID            string
	fromStartScreen bool
	vendor          string
	model           string
	effort          string
	rootSel         string
	starting        bool
	pendingPrompt   string
	lastErr         string
	refused         bool
	focusWanted     bool

	area       *kit.TextAreaState
	send       *kit.ButtonState
	modelChip  *kit.ComposerChipState
	effortChip *kit.ComposerChipState
	rootChip   *kit.ComposerChipState
	wsChip     *kit.ComposerChipState

	modelPop   *kit.PopoverState
	modelField *kit.TextFieldState
	effortMenu *kit.MenuState
	rootMenu   *kit.MenuState
	wsMenu     *kit.MenuState

	vendorRows map[string]*kit.ListRowState
	recentRows []*kit.ListRowState

	modelAnchor  image.Rectangle
	effortAnchor image.Rectangle
	rootAnchor   image.Rectangle
	wsAnchor     image.Rectangle
}

func newDraftSession() *draftSession {
	vRows := make(map[string]*kit.ListRowState, 3)
	for _, v := range knownVendors() {
		vRows[v] = kit.NewListRowState()
	}
	rRows := make([]*kit.ListRowState, 5)
	for i := range rRows {
		rRows[i] = kit.NewListRowState()
	}
	return &draftSession{
		area:       kit.NewTextAreaState(),
		send:       kit.NewButtonState(),
		modelChip:  kit.NewComposerChipState(),
		effortChip: kit.NewComposerChipState(),
		rootChip:   kit.NewComposerChipState(),
		wsChip:     kit.NewComposerChipState(),
		modelPop:   kit.NewPopoverState(),
		modelField: kit.NewTextFieldState(),
		effortMenu: kit.NewMenuState(),
		rootMenu:   kit.NewMenuState(),
		wsMenu:     kit.NewMenuState(),
		vendorRows: vRows,
		recentRows: rRows,
	}
}

// openDraft opens a fresh draft chat in the main slot without issuing any RPC.
// An empty workspaceID means the draft was opened from the start screen or
// empty state, which defaults to the last used workspace and shows the
// workspace chip.
func (s *screens) openDraft(workspaceID string) {
	s.grid.openMain(SlotRef{Kind: KindSession})
	s.setOpenSession("")

	d := s.composer.draft
	d.active = true
	d.fromStartScreen = workspaceID == ""
	if workspaceID == "" {
		workspaceID = s.lastUsedWorkspaceID()
	}
	d.wsID = workspaceID
	d.starting = false
	d.pendingPrompt = ""
	d.lastErr = ""
	d.refused = false
	d.focusWanted = true
	d.area.SetText("")
	d.modelPop.Close()
	d.effortMenu.Close()
	d.rootMenu.Close()
	d.wsMenu.Close()

	s.composer.applyDraftDefaults(s, workspaceID)
}

// closeDraft leaves the draft chat without sending anything to the host.
func (s *screens) closeDraft() {
	d := s.composer.draft
	d.active = false
	d.starting = false
	d.pendingPrompt = ""
	d.lastErr = ""
	d.refused = false
	d.focusWanted = false
	d.area.SetText("")
	d.modelPop.Close()
	d.effortMenu.Close()
	d.rootMenu.Close()
	d.wsMenu.Close()
}

// reconcileDraft keeps the active draft's workspace and root consistent when
// workspace metadata updates.
func (s *screens) reconcileDraft() {
	d := s.composer.draft
	if !d.active {
		return
	}
	if d.wsID == "" {
		d.wsID = s.lastUsedWorkspaceID()
		if d.wsID != "" {
			s.composer.applyDraftDefaults(s, d.wsID)
		}
		return
	}
	if _, ok := s.workspaces.Lookup(d.wsID); !ok {
		d.wsID = s.lastUsedWorkspaceID()
		d.rootSel = ""
		return
	}
	roots := usableWorkspaceRoots(s, d.wsID)
	if len(roots) <= 1 {
		d.rootSel = ""
		return
	}
	for _, r := range roots {
		if r.Name == d.rootSel {
			return
		}
	}
	d.rootSel = roots[0].Name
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

func (c *composer) applyDraftDefaults(sc *screens, wsID string) {
	d := c.draft
	d.vendor = client.VendorClaude
	d.model = ""
	d.effort = ""
	d.rootSel = ""

	if latest, ok := latestWorkspaceSession(sc, wsID); ok {
		c.applyLatestSessionDefaults(sc, d, &latest)
	}
	d.vendor = c.fallbackUsableVendor(sc, d.vendor)
	d.modelField.SetText(d.model)
	d.rootSel = pickDefaultRoot(sc, wsID, d.rootSel)
}

func (c *composer) applyLatestSessionDefaults(sc *screens, d *draftSession, latest *session.Session) {
	if latest.Vendor != "" && c.vendorDisabledReason(sc, latest.Vendor) == "" {
		d.vendor = latest.Vendor
		d.model = latest.Model
		if c.caps[d.vendor].Effort {
			d.effort = latest.Effort
		}
	}
	d.rootSel = latest.RootName
}

func (c *composer) fallbackUsableVendor(sc *screens, current string) string {
	if current != client.VendorClaude || c.vendorDisabledReason(sc, current) == "" {
		return current
	}
	for _, v := range knownVendors() {
		if c.vendorDisabledReason(sc, v) == "" {
			return v
		}
	}
	return current
}

func pickDefaultRoot(sc *screens, wsID, preferred string) string {
	roots := usableWorkspaceRoots(sc, wsID)
	if len(roots) <= 1 {
		return ""
	}
	for _, r := range roots {
		if r.Name == preferred {
			return preferred
		}
	}
	return roots[0].Name
}

func latestWorkspaceSession(sc *screens, wsID string) (session.Session, bool) {
	if wsID == "" {
		return session.Session{}, false
	}
	var best session.Session
	var found bool
	sessions := sc.sidebar.List()
	for i := range sessions {
		sess := &sessions[i]
		if sess.WorkspaceID != wsID {
			continue
		}
		if !found || sessionSortTime(sess) >= sessionSortTime(&best) {
			best = *sess
			found = true
		}
	}
	return best, found
}

func (d *draftSession) resolvedRootName(sc *screens) string {
	roots := usableWorkspaceRoots(sc, d.wsID)
	if len(roots) <= 1 {
		return ""
	}
	for _, r := range roots {
		if r.Name == d.rootSel {
			return r.Name
		}
	}
	return roots[0].Name
}

func pausedAccountLabel(acc client.Account) string {
	if until := formatPausedUntil(acc.PausedUntil); until != "" {
		return "Paused until " + until
	}
	return "Account paused"
}

// vendorDisabledReason reports why vendor cannot be picked in the draft model
// popover, or empty if usable.
func (c *composer) vendorDisabledReason(sc *screens, vendor string) string {
	if p, ok := c.probes[vendor]; ok {
		if p.Login == client.AccountLoginLoggedOut {
			return "Signed out"
		}
		if acc, aok := sc.accounts.Account(vendor); aok && acc.State == client.AccountStatePaused {
			return pausedAccountLabel(acc)
		}
		return ""
	}
	if len(c.probes) == 0 && !c.probeFailed && vendor == client.VendorClaude {
		if acc, aok := sc.accounts.Account(vendor); aok && acc.State == client.AccountStatePaused {
			return pausedAccountLabel(acc)
		}
		return ""
	}
	return "Not installed"
}

func (c *composer) chooseDraftVendor(sc *screens, vendor string) {
	if c.vendorDisabledReason(sc, vendor) != "" {
		return
	}
	d := c.draft
	if d.vendor == vendor {
		return
	}
	d.vendor = vendor
	d.model = ""
	d.modelField.SetText("")
	if !c.caps[vendor].Effort {
		d.effort = ""
	}
}

func (c *composer) draftShowsEffort() bool {
	return c.caps[c.draft.vendor].Effort
}

func (c *composer) draftShowsRoot(sc *screens) bool {
	return len(usableWorkspaceRoots(sc, c.draft.wsID)) > 1
}

// recentModels returns up to 5 distinct non-empty models used with vendor in
// wsID, ordered from most recent to oldest.
func (c *composer) recentModels(sc *screens, wsID, vendor string) []string {
	if wsID == "" || vendor == "" {
		return nil
	}
	matching := collectVendorModels(sc.sidebar.List(), wsID, vendor)
	sortSessionsNewest(matching)
	seen := make(map[string]bool, 5)
	out := make([]string, 0, 5)
	for i := range matching {
		m := matching[i].Model
		if seen[m] {
			continue
		}
		seen[m] = true
		out = append(out, m)
		if len(out) == 5 {
			break
		}
	}
	return out
}

func collectVendorModels(sessions []session.Session, wsID, vendor string) []session.Session {
	var out []session.Session
	for i := range sessions {
		s := &sessions[i]
		if s.WorkspaceID == wsID && s.Vendor == vendor && strings.TrimSpace(s.Model) != "" {
			out = append(out, *s)
		}
	}
	return out
}

func sortSessionsNewest(sessions []session.Session) {
	for i := 1; i < len(sessions); i++ {
		for j := i; j > 0 && sessionSortTime(&sessions[j]) > sessionSortTime(&sessions[j-1]); j-- {
			sessions[j], sessions[j-1] = sessions[j-1], sessions[j]
		}
	}
}

// submitDraft starts the session on first send. A second send while a start
// is in flight is ignored (double-send guard).
func (c *composer) submitDraft(sc *screens) {
	d := c.draft
	if !d.active || d.starting {
		return
	}
	text := strings.TrimSpace(d.area.Text())
	if text == "" {
		return
	}
	if d.wsID == "" {
		d.lastErr = "Choose a workspace before starting a session."
		d.refused = false
		return
	}
	if reason := c.vendorDisabledReason(sc, d.vendor); reason != "" {
		d.lastErr = vendorDisplayName(d.vendor) + " is unavailable: " + reason
		d.refused = false
		return
	}
	model := strings.TrimSpace(d.model)
	effort := ""
	if c.draftShowsEffort() && d.effort != effortDefaultID {
		effort = d.effort
	}
	d.starting = true
	d.pendingPrompt = text
	d.lastErr = ""
	d.refused = false
	c.poster.StartSession(d.vendor, d.wsID, d.resolvedRootName(sc), client.SessionProfile{
		Model:  model,
		Effort: effort,
	})
}

// draftStartPosted folds a StartSession result back into the draft or promotes
// the draft into the newly started session and sends the queued prompt.
func (c *composer) draftStartPosted(sc *screens, p session.PostResult) {
	d := c.draft
	if !d.active {
		return
	}
	if p.Err != nil {
		d.starting = false
		d.pendingPrompt = ""
		_, d.refused = client.VendorCapacityOf(p.Err)
		d.lastErr = hostErrorMessage(p.Err)
		return
	}
	prompt := d.pendingPrompt
	sess := c.startedSessionRecord(sc, &p)
	sc.sidebar.Upsert(&sess)
	sc.closeDraft()
	sc.openSession(sess.ID)
	if prompt != "" {
		c.poster.Send(sess.ID, prompt)
		sc.armTurnAnchor(sess.ID)
	}
}

func (c *composer) startedSessionRecord(sc *screens, p *session.PostResult) session.Session {
	d := c.draft
	s := p.StartedSession
	out := session.Session{
		ID:          fallbackStr(s.ID, p.Started),
		Vendor:      fallbackStr(s.Vendor, d.vendor),
		State:       fallbackStr(s.State, stateStarting),
		CreatedAt:   s.CreatedAt,
		UpdatedAt:   s.UpdatedAt,
		WorkspaceID: fallbackStr(s.WorkspaceID, d.wsID),
		Model:       fallbackStr(s.Model, strings.TrimSpace(d.model)),
		Effort:      s.Effort,
		RootName:    fallbackStr(s.RootName, d.resolvedRootName(sc)),
	}
	if out.Effort == "" && c.draftShowsEffort() && d.effort != effortDefaultID {
		out.Effort = d.effort
	}
	return out
}

func fallbackStr(v, fb string) string {
	if v != "" {
		return v
	}
	return fb
}
