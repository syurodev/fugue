package appwin

import (
	"strings"

	"github.com/syurodev/fugue/pkg/client"

	"github.com/syurodev/fugue/ui/internal/session"
)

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
	mode := ""
	if c.offersMode(d.vendor, nil, d.mode) {
		mode = d.mode
	}
	cmdID := c.poster.StartSession(d.vendor, d.wsID, rootName, client.SessionProfile{
		Model:          model,
		Effort:         effort,
		PermissionMode: mode,
	})
	d.trackStart(cmdID, &pendingDraftStart{
		draftGen: d.gen,
		prompt:   text,
		vendor:   d.vendor,
		wsID:     d.wsID,
		model:    model,
		effort:   effort,
		mode:     mode,
		rootName: rootName,

		attachments: d.attach.wire(),
	})
	d.attach.clear()
}

// draftStartPosted folds a StartSession result back into its originating draft
// (promoting the draft to the new session when still active on the same
// generation), always sending the start's own prompt to the created session.
func (c *composer) draftStartPosted(sc *screens, p *session.PostResult) {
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
	sess := startedSessionRecord(p, rec)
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
		// The mode is what the vendor reported; a start that got none back
		// shows none rather than the one asked for.
		PermissionMode: s.PermissionMode, AvailablePermissionModes: s.AvailablePermissionModes,
		RootName: fallbackStr(s.RootName, rec.rootName),
	}
}

func fallbackStr(v, fb string) string {
	if v != "" {
		return v
	}
	return fb
}
