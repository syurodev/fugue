package argocd

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"strconv"
	"strings"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vault"
)

const (
	recordTypeProfile = "argocd_profile"
	recordKeyID       = "v1"
	rowColumns        = `profile_id, scope_kind, scope_id, name, env_label, profile_group, key_id, sealed_body, created_at, updated_at`
)

// body is the sealed part of a record. It holds no secret, only the reference
// to one in the secret store. EnvLabel and Group repeat the unsealed columns so
// a database edit of them is caught on open.
type body struct {
	BaseURL         string      `json:"base_url"`
	AuthMode        AuthMode    `json:"auth_mode"`
	EnvLabel        string      `json:"env_label"`
	Group           string      `json:"group,omitempty"`
	Username        string      `json:"username,omitempty"`
	SecretRef       string      `json:"secret_ref,omitempty"`
	SaveMode        SaveMode    `json:"save_mode"`
	TLSInsecure     bool        `json:"tls_insecure,omitempty"`
	AgentAccess     AgentAccess `json:"agent_access"`
	DefaultProjects []string    `json:"default_projects,omitempty"`
}

type row struct {
	id, scopeKind, scopeID, name, envLabel, group, keyID string
	sealed                                               []byte
	createdMS, updatedMS                                 int64
}

type scanner interface{ Scan(dest ...any) error }

func scanRow(sc scanner) (row, error) {
	var r row
	if err := sc.Scan(&r.id, &r.scopeKind, &r.scopeID, &r.name, &r.envLabel, &r.group, &r.keyID, &r.sealed, &r.createdMS, &r.updatedMS); err != nil {
		return row{}, errcode.Wrap(errcode.Internal, "scan argocd profile", err)
	}
	return r, nil
}

type queryer interface {
	QueryRowContext(ctx context.Context, query string, args ...any) *sql.Row
	ExecContext(ctx context.Context, query string, args ...any) (sql.Result, error)
}

// binding authenticates identity and scope. Each part is length-prefixed so two
// different (scope, name) pairs never produce the same string.
func binding(id, scopeKind, scopeID, name, keyID string) vault.RecordBinding {
	var b strings.Builder
	b.WriteString(recordTypeProfile)
	for _, part := range []string{scopeKind, scopeID, name} {
		b.WriteString(":" + strconv.Itoa(len(part)) + ":" + part)
	}
	return vault.RecordBinding{RecordType: b.String(), RecordID: id, KeyID: keyID}
}

func (r *row) scope() Scope { return Scope{Kind: ScopeKind(r.scopeKind), WorkspaceID: r.scopeID} }

// visibleIn reports whether a profile of the given scope is visible to a caller
// working in workspaceID: global ones always, workspace ones only in their own.
func visibleIn(kind, scopeID, workspaceID string) bool {
	if kind == string(ScopeGlobal) {
		return true
	}
	return scopeID != "" && scopeID == workspaceID
}

func loadRow(ctx context.Context, q queryer, id string) (row, error) {
	r, err := scanRow(q.QueryRowContext(ctx, `SELECT `+rowColumns+` FROM argocd_profiles WHERE profile_id = ?`, id))
	if errors.Is(err, sql.ErrNoRows) {
		return row{}, errcode.New(errcode.ArgoCDNotFound, "argocd profile not found")
	}
	if err != nil {
		return row{}, errcode.Wrap(errcode.Internal, "read argocd profile", err)
	}
	return r, nil
}

// loadVisible reports a workspace profile of another workspace as not found,
// the same as a missing one.
func loadVisible(ctx context.Context, q queryer, id, workspaceID string) (row, error) {
	r, err := loadRow(ctx, q, id)
	if err != nil {
		return row{}, err
	}
	if !visibleIn(r.scopeKind, r.scopeID, workspaceID) {
		return row{}, errcode.New(errcode.ArgoCDNotFound, "argocd profile not found")
	}
	return r, nil
}

func (s *Service) open(r *row) (Profile, body, error) {
	plain, err := s.vault.OpenRecord(binding(r.id, r.scopeKind, r.scopeID, r.name, r.keyID), r.sealed)
	if err != nil {
		return Profile{}, body{}, errcode.Wrap(errcode.CodeOf(err), "open argocd profile", err)
	}
	defer clear(plain)
	var b body
	if err := json.Unmarshal(plain, &b); err != nil {
		return Profile{}, body{}, errcode.Wrap(errcode.Internal, "decode argocd profile", err)
	}
	if b.EnvLabel != r.envLabel || b.Group != r.group {
		return Profile{}, body{}, errcode.New(errcode.Internal, "argocd profile failed its integrity check")
	}
	p := Profile{
		ID: r.id, Name: r.name, BaseURL: b.BaseURL, AuthMode: b.AuthMode, EnvLabel: b.EnvLabel, Group: b.Group,
		Username: b.Username, SaveMode: b.SaveMode, TLSInsecure: b.TLSInsecure, AgentAccess: b.AgentAccess,
		DefaultProjects: b.DefaultProjects, Scope: r.scope(),
		CreatedAt: time.UnixMilli(r.createdMS).UTC(), UpdatedAt: time.UnixMilli(r.updatedMS).UTC(),
	}
	p.HasSecret = s.hasSecret(&p, &b)
	return p, b, nil
}

func (s *Service) seal(p *Profile, b *body) ([]byte, error) {
	plain, err := json.Marshal(b)
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "encode argocd profile", err)
	}
	defer clear(plain)
	sealed, err := s.vault.SealRecord(binding(p.ID, string(p.Scope.Kind), p.Scope.WorkspaceID, p.Name, recordKeyID), plain)
	if err != nil {
		return nil, errcode.Wrap(errcode.CodeOf(err), "seal argocd profile", err)
	}
	return sealed, nil
}

func (s *Service) insert(ctx context.Context, q queryer, p *Profile, b *body) error {
	sealed, err := s.seal(p, b)
	if err != nil {
		return err
	}
	_, err = q.ExecContext(ctx, `INSERT INTO argocd_profiles (`+rowColumns+`) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
		p.ID, string(p.Scope.Kind), p.Scope.WorkspaceID, p.Name, p.EnvLabel, p.Group, recordKeyID, sealed,
		p.CreatedAt.UnixMilli(), p.UpdatedAt.UnixMilli())
	if err != nil {
		return errcode.Wrap(errcode.Internal, "insert argocd profile", err)
	}
	return nil
}

func (s *Service) update(ctx context.Context, q queryer, p *Profile, b *body) error {
	sealed, err := s.seal(p, b)
	if err != nil {
		return err
	}
	_, err = q.ExecContext(ctx,
		`UPDATE argocd_profiles SET name = ?, env_label = ?, profile_group = ?, key_id = ?, sealed_body = ?, updated_at = ? WHERE profile_id = ?`,
		p.Name, p.EnvLabel, p.Group, recordKeyID, sealed, p.UpdatedAt.UnixMilli(), p.ID)
	if err != nil {
		return errcode.Wrap(errcode.Internal, "update argocd profile", err)
	}
	return nil
}

func nameTaken(ctx context.Context, q queryer, scope Scope, name, exceptID string) (bool, error) {
	var n int
	err := q.QueryRowContext(ctx,
		`SELECT COUNT(*) FROM argocd_profiles WHERE scope_kind = ? AND scope_id = ? AND name = ? AND profile_id <> ?`,
		string(scope.Kind), scope.WorkspaceID, name, exceptID).Scan(&n)
	if err != nil {
		return false, errcode.Wrap(errcode.Internal, "check argocd profile name", err)
	}
	return n > 0, nil
}

func countAll(ctx context.Context, q queryer) (int, error) {
	var n int
	if err := q.QueryRowContext(ctx, `SELECT COUNT(*) FROM argocd_profiles`).Scan(&n); err != nil {
		return 0, errcode.Wrap(errcode.Internal, "count argocd profiles", err)
	}
	return n, nil
}
