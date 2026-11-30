package appwin

import (
	"image"
	"strings"

	"github.com/syurodev/fugue/pkg/client"

	"github.com/syurodev/fugue/ui/internal/kit"
	"github.com/syurodev/fugue/ui/internal/session"
)

// pendingDraftStart captures one in-flight StartSession request so its result
// always sends its own prompt and binds to its own draft generation even if
// the user opens another draft or closes the draft before StartSession returns.
type pendingDraftStart struct {
	draftGen uint64
	prompt   string
	vendor   string
	wsID     string
	model    string
	effort   string
	rootName string
	// attachments ride with the first prompt, sent once the session exists.
	attachments []client.Attachment
}

// draftSession holds the UI-only state of a new unsent draft chat in the main
// slot (FUG-121). Nothing is sent to the host until the user submits the first
// prompt, and drafts are never persisted in the layout document.
type draftSession struct {
	active          bool
	gen             uint64
	wsID            string
	fromStartScreen bool
	vendor          string
	model           string
	effort          string
	rootSel         string
	starting        bool
	// slashSynced is the draft the slash menu last synced; see composerState.
	slashSynced   string
	mentionTokens []string // the `@path ` tokens inserted into the draft
	attach        *attachSet
	activeStartID string
	pending       map[string]*pendingDraftStart
	lastErr       string
	refused       bool
	focusWanted   bool
	// touched marks a chip the user changed, so late probe results do not
	// overwrite their choice.
	touched bool

	area      *kit.TextAreaState
	send      *kit.IconButtonState
	slash     *kit.SuggestListState
	chipRow   *kit.ComposerChipRowState
	modelChip *kit.ComposerChipState
	placeChip *kit.ComposerChipState

	modelPop   *kit.PopoverState
	modelField *kit.TextFieldState
	effortSeg  *kit.SegmentedState
	placeMenu  *kit.MenuState

	vendorRows map[string]*kit.ListRowState
	recentRows []*kit.ListRowState

	modelAnchor image.Rectangle
	placeAnchor image.Rectangle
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
		send:       kit.NewIconButtonState(),
		slash:      kit.NewSuggestListState(),
		attach:     newAttachSet(),
		chipRow:    kit.NewComposerChipRowState(),
		modelChip:  kit.NewComposerChipState(),
		placeChip:  kit.NewComposerChipState(),
		modelPop:   kit.NewPopoverState(),
		modelField: kit.NewTextFieldState(),
		effortSeg:  kit.NewSegmentedState(),
		placeMenu:  kit.NewMenuState(),
		vendorRows: vRows,
		recentRows: rRows,
		pending:    make(map[string]*pendingDraftStart),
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
	fromStart := workspaceID == ""
	if fromStart {
		workspaceID = s.lastUsedWorkspaceID()
	}
	d.focusWanted = true
	if d.active && d.wsID == workspaceID && d.fromStartScreen == fromStart {
		// Re-requesting the same draft keeps what the user typed and any
		// start already in flight.
		return
	}
	d.gen++
	d.active = true
	d.fromStartScreen = fromStart
	d.wsID = workspaceID
	d.starting = false
	d.activeStartID = ""
	d.lastErr = ""
	d.refused = false
	d.area.SetText("")
	d.modelPop.Close()
	d.placeMenu.Close()
	d.slash.Close()
	d.slashSynced = ""
	d.mentionTokens = nil
	d.attach.clear()

	s.composer.applyDraftDefaults(s, workspaceID)
}

// closeDraft leaves the draft chat without sending anything to the host.
func (s *screens) closeDraft() {
	d := s.composer.draft
	d.gen++
	d.active = false
	d.starting = false
	d.activeStartID = ""
	d.lastErr = ""
	d.refused = false
	d.focusWanted = false
	d.area.SetText("")
	d.modelPop.Close()
	d.placeMenu.Close()
	d.slash.Close()
	d.slashSynced = ""
	d.mentionTokens = nil
	d.attach.clear()
}

func (c *composer) applyDraftDefaults(sc *screens, wsID string) {
	d := c.draft
	d.vendor = client.VendorClaude
	d.model = ""
	d.effort = ""
	d.rootSel = ""
	d.touched = false
	if wsID != "" {
		sc.requestWorkspace(wsID)
	}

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
	if len(c.probes) == 0 {
		// Nothing has been probed yet (or the probe failed): do not claim a
		// vendor is missing when it was never checked.
		if c.probeFailed {
			return "Could not check"
		}
		if vendor != client.VendorClaude {
			return "Checking…"
		}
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
	d.touched = true
	d.model = ""
	d.modelField.SetText("")
	if !c.caps[vendor].Effort {
		d.effort = ""
	}
}

func (c *composer) draftShowsEffort() bool {
	return c.caps[c.draft.vendor].Effort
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

func (d *draftSession) trackStart(cmdID string, rec *pendingDraftStart) {
	if d.pending == nil {
		d.pending = make(map[string]*pendingDraftStart)
	}
	if cmdID == "" {
		cmdID = d.activeStartID
	}
	d.pending[cmdID] = rec
	d.starting = true
	d.activeStartID = cmdID
}

func (d *draftSession) takePendingStart(cmdID string) (*pendingDraftStart, bool) {
	if cmdID == "" {
		cmdID = d.activeStartID
	}
	rec := d.pending[cmdID]
	if rec != nil {
		delete(d.pending, cmdID)
	}
	sameDraft := rec != nil && d.active && d.gen == rec.draftGen
	return rec, sameDraft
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
	if c.draftDetailLoading(sc) {
		// Roots are unknown until the detail arrives; sending now would start
		// a multi-root workspace without a root. Keep the text and retry.
		sc.requestWorkspace(d.wsID)
		return
	}
	if reason := c.vendorDisabledReason(sc, d.vendor); reason != "" {
		d.lastErr = vendorDisplayName(d.vendor) + " is unavailable: " + reason
		d.refused = false
		return
	}
	if reason := c.attachBlockReason(d.vendor, d.attach.items); reason != "" {
		d.lastErr = reason
		d.refused = true
		return
	}
	model := strings.TrimSpace(d.model)
	effort := ""
	if c.draftShowsEffort() {
		effort = d.effort
	}
	rootName := d.resolvedRootName(sc)
	d.lastErr = ""
	d.refused = false
	cmdID := c.poster.StartSession(d.vendor, d.wsID, rootName, client.SessionProfile{
		Model:  model,
		Effort: effort,
	})
	d.trackStart(cmdID, &pendingDraftStart{
		draftGen: d.gen,
		prompt:   text,
		vendor:   d.vendor,
		wsID:     d.wsID,
		model:    model,
		effort:   effort,
		rootName: rootName,

		attachments: d.attach.wire(),
	})
	d.attach.clear()
}

// draftStartPosted folds a StartSession result back into its originating draft
// (promoting the draft to the new session when still active on the same
// generation), always sending the start's own prompt to the created session.
func (c *composer) draftStartPosted(sc *screens, p session.PostResult) {
	d := c.draft
	rec, sameDraft := d.takePendingStart(p.CommandID)
	if p.Err != nil {
		if sameDraft {
			d.starting = false
			d.activeStartID = ""
			_, d.refused = client.VendorCapacityOf(p.Err)
			d.lastErr = hostErrorMessage(p.Err)
			d.attach.restore(rec.attachments)
		} else if rec != nil {
			c.reportLostStart(sc, rec, p.Err)
		}
		return
	}
	if rec == nil {
		return
	}
	sess := startedSessionRecord(&p, rec)
	sc.sidebar.Upsert(&sess)
	if sameDraft {
		sc.closeDraft()
		sc.openSession(sess.ID)
	}
	if rec.prompt != "" {
		c.poster.Send(sess.ID, rec.prompt, rec.attachments...)
		sc.armTurnAnchor(sess.ID)
	}
}

func startedSessionRecord(p *session.PostResult, rec *pendingDraftStart) session.Session {
	s := p.StartedSession
	return session.Session{
		ID:          fallbackStr(s.ID, p.Started),
		Vendor:      fallbackStr(s.Vendor, rec.vendor),
		State:       fallbackStr(s.State, stateStarting),
		CreatedAt:   s.CreatedAt,
		UpdatedAt:   s.UpdatedAt,
		WorkspaceID: fallbackStr(s.WorkspaceID, rec.wsID),
		Model:       fallbackStr(s.Model, rec.model),
		Effort:      fallbackStr(s.Effort, rec.effort),
		RootName:    fallbackStr(s.RootName, rec.rootName),
	}
}

func fallbackStr(v, fb string) string {
	if v != "" {
		return v
	}
	return fb
}
