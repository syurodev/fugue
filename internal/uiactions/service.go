package uiactions

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"slices"
	"strings"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
)

// SessionInfo is what the host knows of a session: its workspace, and a label
// the host derived (vendor name and session number), never text the agent sent.
type SessionInfo struct {
	WorkspaceID string
	Label       string
}

// Sessions resolves the session a request comes from. The caller has already
// authenticated the session principal.
type Sessions interface {
	Lookup(ctx context.Context, sessionID string) (SessionInfo, error)
}

// Windows delivers a request to the desktop windows of one workspace over the
// ui topic and reports how many subscribed windows it reached (UIA-17).
type Windows interface {
	Publish(workspaceID string, payload []byte) (windows int, err error)
}

// Auditor records one request. The entry holds field names only (UIA-12).
type Auditor interface {
	Record(entry *AuditEntry)
}

// Redactor masks every known secret in a text; a text it changes held one.
type Redactor interface {
	Redact(s string) string
}

// Vault reports whether the vault is locked.
type Vault interface {
	Locked() bool
}

// Options are the ports of a Service.
type Options struct {
	Clock    clock.Clock
	IDs      ids.Generator
	Sessions Sessions
	Windows  Windows
	Auditor  Auditor
	Redactor Redactor
	Vault    Vault
}

// Service validates, limits, audits and delivers the open and prefill requests
// of the agent tools. It holds only memory and starts no goroutine.
type Service struct {
	opts     Options
	registry *Registry
	state    *state
}

// New builds a Service over an empty registry.
func New(opts *Options) (*Service, error) {
	if opts.Clock == nil || opts.IDs == nil || opts.Sessions == nil || opts.Windows == nil ||
		opts.Auditor == nil || opts.Redactor == nil || opts.Vault == nil {
		return nil, errcode.New(errcode.Internal, "the uiactions service needs every port")
	}
	return &Service{opts: *opts, registry: NewRegistry(), state: newState()}, nil
}

// Registry is where the modules register their screens.
func (s *Service) Registry() *Registry { return s.registry }

// FieldView is one prefillable field as the agent sees it.
type FieldView struct {
	Name     string    `json:"name"`
	Type     FieldType `json:"type"`
	MaxBytes int       `json:"max_bytes"`
	Values   []string  `json:"values,omitempty"`
}

// ScreenView is one screen as the agent sees it: registry metadata only.
type ScreenView struct {
	ID       string      `json:"id"`
	Title    string      `json:"title"`
	ItemKind string      `json:"item_kind,omitempty"`
	Fields   []FieldView `json:"fields"`
}

// ListScreens returns the registry's metadata. It is not rate limited and
// reads no item, so it needs no session beyond the caller's authentication.
func (s *Service) ListScreens() []ScreenView {
	screens := s.registry.Screens()
	out := make([]ScreenView, 0, len(screens))
	for _, sc := range screens {
		view := ScreenView{ID: sc.ID, Title: sc.Title, ItemKind: sc.ItemKind, Fields: make([]FieldView, 0, len(sc.Fields))}
		for i := range sc.Fields {
			f := &sc.Fields[i]
			view.Fields = append(view.Fields, FieldView{Name: f.Name, Type: f.Type, MaxBytes: f.MaxBytes, Values: slices.Clone(f.Enum)})
		}
		out = append(out, view)
	}
	return out
}

// attempt is one request while it is being handled.
type attempt struct {
	kind      Kind
	sessionID string
	info      SessionInfo
	screen    string
	itemID    string
	draft     Draft
	fields    []string
	malformed bool
}

// Open asks the desktop to open a screen, on an item when itemID is set.
func (s *Service) Open(ctx context.Context, sessionID, screen, itemID string) (Result, error) {
	return s.handle(ctx, &attempt{kind: KindOpen, sessionID: sessionID, screen: screen, itemID: itemID})
}

// Prefill asks the desktop to open a screen and fill it with a draft.
func (s *Service) Prefill(ctx context.Context, sessionID, screen string, draft Draft) (Result, error) {
	return s.handle(ctx, &attempt{kind: KindPrefill, sessionID: sessionID, screen: screen, draft: draft})
}

// Malformed charges a request whose arguments did not even parse and refuses
// it: invalid calls count against the limits like any other (UIA-11).
func (s *Service) Malformed(ctx context.Context, sessionID string, kind Kind) error {
	_, err := s.handle(ctx, &attempt{kind: kind, sessionID: sessionID, malformed: true})
	return err
}

func (s *Service) handle(ctx context.Context, a *attempt) (Result, error) {
	info, err := s.opts.Sessions.Lookup(ctx, a.sessionID)
	if err != nil {
		return Result{}, fmt.Errorf("look up the session: %w", err)
	}
	a.info = info
	a.info.Label = sanitizeLabel(info.Label)
	res, err := s.run(ctx, a)
	outcome := string(res.Status)
	var refused *Error
	if errors.As(err, &refused) {
		outcome = string(refused.Code)
	} else if err != nil {
		outcome = "failed"
	}
	s.opts.Auditor.Record(&AuditEntry{
		SessionID: a.sessionID, WorkspaceID: info.WorkspaceID, Screen: auditScreen(s.registry, a.screen),
		Kind: a.kind, Fields: a.fields, Result: outcome, At: s.opts.Clock.Now(),
	})
	return res, err
}

// auditScreen records a screen id only when it is registered, so an agent
// cannot write text of its choosing into the audit through a made-up id.
func auditScreen(r *Registry, id string) string {
	if _, ok := r.Lookup(id); ok {
		return id
	}
	return ""
}

// run applies the checks of agent-ui §5 in order; the first refusal wins.
func (s *Service) run(ctx context.Context, a *attempt) (Result, error) {
	now := s.opts.Clock.Now()
	if retry, ok := s.state.admit(now, a.sessionID, a.info.WorkspaceID); !ok {
		return Result{}, &Error{Code: CodeRateLimited, RetryAfter: retry.Round(time.Second)}
	}
	if a.malformed {
		return Result{}, &Error{Code: CodeInvalidValue}
	}
	sc, ok := s.registry.Lookup(a.screen)
	if !ok {
		return Result{}, &Error{Code: CodeUnknownScreen}
	}
	if s.state.muted(now, a.sessionID, sc.ID) {
		return Result{Status: StatusDeclined}, nil
	}
	// A locked vault refuses every prefill that carries fields, whatever the
	// screen says: the known secrets cannot be checked against it then.
	if (sc.NeedsVault || (a.kind == KindPrefill && len(a.draft) > 0)) && s.opts.Vault.Locked() {
		return Result{}, &Error{Code: CodeVaultLocked}
	}
	saved, err := s.checkItem(ctx, a, sc)
	if err != nil {
		return Result{}, err
	}
	cleaned, err := s.checkDraft(ctx, a, sc, saved)
	if err != nil {
		return Result{}, err
	}
	return s.deliver(a, sc, cleaned)
}

// checkItem validates the item an open names and reads the saved item a
// prefill is checked against: the one this session last opened on the screen.
func (s *Service) checkItem(ctx context.Context, a *attempt, sc *Screen) (Snapshot, error) {
	now := s.opts.Clock.Now()
	itemID := a.itemID
	if a.kind == KindPrefill {
		itemID = s.state.lastOpened(now, a.sessionID, sc.ID)
		a.itemID = itemID
	} else {
		// A failed open must not leave the previous item behind for a later
		// prefill: the memory is set again only on success.
		s.state.remember(now, a.sessionID, sc.ID, "")
	}
	if itemID == "" {
		return Snapshot{}, nil
	}
	if len(itemID) > MaxItemIDBytes {
		return nil, &Error{Code: CodeTooLarge}
	}
	if sc.ItemKind == "" || !cleanText(itemID) {
		return nil, &Error{Code: CodeInvalidValue}
	}
	saved, err := sc.Item(ctx, a.info.WorkspaceID, itemID)
	if errors.Is(err, ErrNotVisible) {
		return nil, &Error{Code: CodeItemNotVisible}
	}
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "read the saved item", err)
	}
	if a.kind == KindOpen {
		s.state.remember(now, a.sessionID, sc.ID, itemID)
	}
	return saved, nil
}

func (s *Service) deliver(a *attempt, sc *Screen, cleaned map[string]string) (Result, error) {
	id, err := s.opts.IDs.NewID()
	if err != nil {
		return Result{}, errcode.Wrap(errcode.Internal, "allocate a request id", err)
	}
	payload, err := json.Marshal(&Request{
		Kind: a.kind, Screen: sc.ID, ItemID: a.itemID, Draft: cleaned, SessionID: a.sessionID,
		SessionLabel: a.info.Label, RequestID: id, ExpiresAt: s.opts.Clock.Now().Add(RequestTTL),
	})
	if err != nil {
		return Result{}, errcode.Wrap(errcode.Internal, "encode the ui request", err)
	}
	windows, err := s.opts.Windows.Publish(a.info.WorkspaceID, payload)
	if err != nil {
		return Result{}, errcode.Wrap(errcode.Internal, "publish the ui request", err)
	}
	if windows == 0 {
		return Result{Status: StatusNoWindow}, nil
	}
	return Result{Status: StatusDelivered, RequestID: id}, nil
}

// sanitizeLabel keeps the host-derived session label to printable text of at
// most 40 runes, so nothing invisible reaches the desktop banner (UIA-20).
func sanitizeLabel(label string) string {
	var b strings.Builder
	n := 0
	for _, r := range label {
		if n == maxLabelRunes {
			break
		}
		if !cleanText(string(r)) {
			continue
		}
		b.WriteRune(r)
		n++
	}
	return b.String()
}

// Mute silences a screen for a session for ten minutes (UIA-19). The caller
// has checked that the principal is the app; this only creates the mute and
// opens or fills nothing.
func (s *Service) Mute(ctx context.Context, sessionID, screen string) error {
	if _, ok := s.registry.Lookup(screen); !ok {
		return errcode.New(errcode.InvalidArgument, "the screen is not registered")
	}
	if _, err := s.opts.Sessions.Lookup(ctx, sessionID); err != nil {
		return fmt.Errorf("look up the session: %w", err)
	}
	s.state.mute(s.opts.Clock.Now(), sessionID, screen)
	return nil
}
