package app

import (
	"context"
	"fmt"
	"log/slog"
	"strings"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/uiactions"
	"github.com/syurodev/fugue/internal/vault"
)

// UIActionsService serves the UiActionsService Host API: the one call that is
// not an agent tool, MuteUISession, which only the app may make. The agent
// tools themselves are Fugue tools of the session principal.
type UIActionsService struct {
	svc *uiactions.Service
}

// CheckPrincipal refuses a caller that is not the app. The transport calls it
// before the body is used, so a refused caller learns nothing about how its
// request parsed (UIA-E04).
func (s *UIActionsService) CheckPrincipal(principal string) error {
	if !IsAppPrincipal(principal) {
		return errcode.New(errcode.PermissionDenied, "only the app client may mute an agent's screen requests")
	}
	return nil
}

// MuteUISession silences one screen for one session for ten minutes after the
// user declined to replace a form with the agent's draft (UIA-19). It creates
// the mute and nothing else.
func (s *UIActionsService) MuteUISession(ctx context.Context, principal, sessionID, screen string) error {
	if err := s.CheckPrincipal(principal); err != nil {
		return err
	}
	if err := s.svc.Mute(ctx, sessionID, screen); err != nil {
		return fmt.Errorf("mute the screen: %w", err)
	}
	return nil
}

// UIActionsService returns the service the Host API serves.
func (rt *HostRuntime) UIActionsService() (*UIActionsService, error) {
	if rt.uiActions == nil {
		return nil, errcode.New(errcode.Unavailable, "the ui actions service is unavailable")
	}
	return rt.uiActions, nil
}

// uiSessions resolves a session to the workspace it is bound to and the label
// the desktop banner shows: the vendor and the tail of the session id, both
// host data (UIA-20).
type uiSessions struct{ records sessionRecords }

func (p uiSessions) Lookup(ctx context.Context, sessionID string) (uiactions.SessionInfo, error) {
	info, err := p.records.Snapshot(ctx, sessionID)
	if err != nil {
		return uiactions.SessionInfo{}, errcode.Wrap(errcode.FailedPrecondition, "read the session of a ui request", err)
	}
	if strings.TrimSpace(info.WorkspaceID) == "" {
		return uiactions.SessionInfo{}, errcode.New(errcode.FailedPrecondition, "the session is not bound to a workspace")
	}
	tail := info.ID
	if len(tail) > 4 {
		tail = tail[len(tail)-4:]
	}
	return uiactions.SessionInfo{WorkspaceID: info.WorkspaceID, Label: info.Vendor + " #" + tail}, nil
}

// uiWindows delivers to the app windows subscribed to the ui topic.
type uiWindows struct{ hub *EventHub }

func (w uiWindows) Publish(workspaceID string, payload []byte) (int, error) {
	return w.hub.PublishUI(workspaceID, payload), nil
}

// uiAudit writes one structured line per request: the session, the workspace,
// the screen, the kind, the field names and the result. Never a value.
type uiAudit struct{ logger *slog.Logger }

func (a uiAudit) Record(e *uiactions.AuditEntry) {
	a.logger.Info("ui request", "audit", "uiactions", "session_id", e.SessionID, "workspace_id", e.WorkspaceID,
		"screen", e.Screen, "kind", string(e.Kind), "fields", e.Fields, "result", e.Result, "at", e.At)
}

type uiVault struct{ v *vault.Service }

func (u uiVault) Locked() bool { return u.v.Snapshot().State != vault.StateUnlocked }

// uiRedactor masks with the transcript redactor. Without one the port fails
// closed: every non-empty text is reported as changed, so no value is accepted
// that could not be checked against the known secrets (UIA-21).
type uiRedactor struct{ t *Transcripts }

func (r uiRedactor) Redact(s string) string {
	if s == "" {
		return s
	}
	if r.t == nil {
		return "[unchecked]"
	}
	return r.t.RedactString(s)
}

// uiActionsDeps are what the service composes over.
type uiActionsDeps struct {
	records sessionRecords
	hub     *EventHub
	vault   *vault.Service
	// transcripts is the redactor of known secrets; nil fails closed.
	transcripts *Transcripts
	clock       clock.Clock
	ids         ids.Generator
}

// newUIActionsService builds the service, publishes it on the runtime and
// registers the first modules' screens. A module whose registration fails is left out and logged: the host
// still starts, and that module's screens do not exist (UIA-05, fail closed).
func (hp *HostProcess) newUIActionsService(d *uiActionsDeps) (*UIActionsService, error) {
	svc, err := uiactions.New(&uiactions.Options{
		Clock: d.clock, IDs: d.ids, Sessions: uiSessions{records: d.records}, Windows: uiWindows{hub: d.hub},
		Auditor: uiAudit{logger: slog.Default()}, Redactor: uiRedactor{t: d.transcripts}, Vault: uiVault{v: d.vault},
	})
	if err != nil {
		return nil, fmt.Errorf("create the ui actions service: %w", err)
	}
	reg := svc.Registry()
	if hp.rt.sshService != nil {
		logUIRegistration("ssh", reg.RegisterModule("ssh", []uiactions.Screen{sshUIScreen(hp.rt.sshService)}))
	}
	if hp.rt.databaseService != nil && hp.rt.sshService != nil {
		logUIRegistration("database", reg.RegisterModule("database", []uiactions.Screen{databaseUIScreen(hp.rt.databaseService, hp.rt.sshService)}))
	}
	logUIRegistration("secrets", reg.RegisterModule("secrets", []uiactions.Screen{secretsUIScreen()}))
	hp.rt.uiActions = &UIActionsService{svc: svc}
	return hp.rt.uiActions, nil
}

func logUIRegistration(module string, err error) {
	if err != nil {
		slog.Error("the ui screens of a module were not registered", "module", module, "err", err.Error())
	}
}
