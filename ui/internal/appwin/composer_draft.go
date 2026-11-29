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
	for _, sess := range s.sidebar.List() {
		if sess.WorkspaceID == "" {
			continue
		}
		if _, ok := s.workspaces.Lookup(sess.WorkspaceID); !ok {
			continue
		}
		if !hasBest || sessionSortTime(sess) >= sessionSortTime(best) {
			best = sess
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
		if latest.Vendor != "" && c.vendorDisabledReason(sc, latest.Vendor) == "" {
			d.vendor = latest.Vendor
			d.model = latest.Model
			if c.caps[d.vendor].Effort {
				d.effort = latest.Effort
			}
		}
		d.rootSel = latest.RootName
	}
	if d.vendor == client.VendorClaude && c.vendorDisabledReason(sc, d.vendor) != "" {
		for _, v := range knownVendors() {
			if c.vendorDisabledReason(sc, v) == "" {
				d.vendor = v
				break
			}
		}
	}
	d.modelField.SetText(d.model)
	roots := usableWorkspaceRoots(sc, wsID)
	if len(roots) > 1 {
		valid := false
		for _, r := range roots {
			if r.Name == d.rootSel {
				valid = true
				break
			}
		}
		if !valid {
			d.rootSel = roots[0].Name
		}
	} else {
		d.rootSel = ""
	}
}

func latestWorkspaceSession(sc *screens, wsID string) (session.Session, bool) {
	if wsID == "" {
		return session.Session{}, false
	}
	var best session.Session
	var found bool
	for _, sess := range sc.sidebar.List() {
		if sess.WorkspaceID != wsID {
			continue
		}
		if !found || sessionSortTime(sess) >= sessionSortTime(best) {
			best = sess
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
	return "Paused"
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
	var matching []session.Session
	for _, s := range sc.sidebar.List() {
		if s.WorkspaceID == wsID && s.Vendor == vendor && strings.TrimSpace(s.Model) != "" {
			matching = append(matching, s)
		}
	}
	// Sort descending by UpdatedAt/CreatedAt preserving relative order on ties.
	for i := 1; i < len(matching); i++ {
		for j := i; j > 0 && sessionSortTime(matching[j]) > sessionSortTime(matching[j-1]); j-- {
			matching[j], matching[j-1] = matching[j-1], matching[j]
		}
	}
	seen := make(map[string]bool, 5)
	out := make([]string, 0, 5)
	for _, s := range matching {
		if seen[s.Model] {
			continue
		}
		seen[s.Model] = true
		out = append(out, s.Model)
		if len(out) == 5 {
			break
		}
	}
	return out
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
	sess := p.StartedSession
	if sess.ID == "" {
		sess.ID = p.Started
	}
	if sess.Vendor == "" {
		sess.Vendor = d.vendor
	}
	if sess.WorkspaceID == "" {
		sess.WorkspaceID = d.wsID
	}
	if sess.Model == "" {
		sess.Model = strings.TrimSpace(d.model)
	}
	if sess.Effort == "" && c.draftShowsEffort() && d.effort != effortDefaultID {
		sess.Effort = d.effort
	}
	if sess.RootName == "" {
		sess.RootName = d.resolvedRootName(sc)
	}
	if sess.State == "" {
		sess.State = stateStarting
	}
	sc.sidebar.Upsert(session.Session{
		ID:          sess.ID,
		Vendor:      sess.Vendor,
		State:       sess.State,
		CreatedAt:   sess.CreatedAt,
		UpdatedAt:   sess.UpdatedAt,
		WorkspaceID: sess.WorkspaceID,
		Model:       sess.Model,
		Effort:      sess.Effort,
		RootName:    sess.RootName,
	})
	sc.closeDraft()
	sc.openSession(sess.ID)
	if prompt != "" {
		c.poster.Send(sess.ID, prompt)
		sc.armTurnAnchor(sess.ID)
	}
}
