package sshconn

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
	recordTypeSSHConfig = "ssh_config"
	recordKeyID         = "v1"
	rowColumns          = `config_id, scope_kind, scope_id, name, proxy_jump_id, key_id, sealed_body, created_at, updated_at`
)

// body is the sealed part of a record. It holds no secret, only the reference
// to one in the secret store.
type body struct {
	Host            string   `json:"host"`
	Port            int      `json:"port"`
	User            string   `json:"user"`
	Auth            Auth     `json:"auth"`
	ProxyJumpID     string   `json:"proxy_jump_id,omitempty"`
	KeyPath         string   `json:"key_path,omitempty"`
	SecretRef       string   `json:"secret_ref,omitempty"`
	SaveMode        SaveMode `json:"save_mode"`
	TrustedHostKeys []string `json:"trusted_host_keys,omitempty"`
}

// row is one ssh_configs row.
type row struct {
	id, scopeKind, scopeID, name, proxyJumpID, keyID string
	sealed                                           []byte
	createdMS, updatedMS                             int64
}

type scanner interface{ Scan(dest ...any) error }

func scanRow(sc scanner) (row, error) {
	var r row
	if err := sc.Scan(&r.id, &r.scopeKind, &r.scopeID, &r.name, &r.proxyJumpID, &r.keyID, &r.sealed, &r.createdMS, &r.updatedMS); err != nil {
		return row{}, errcode.Wrap(errcode.Internal, "scan ssh configuration", err)
	}
	return r, nil
}

type queryer interface {
	QueryRowContext(ctx context.Context, query string, args ...any) *sql.Row
	QueryContext(ctx context.Context, query string, args ...any) (*sql.Rows, error)
	ExecContext(ctx context.Context, query string, args ...any) (sql.Result, error)
}

// binding authenticates identity and scope. Each part is length-prefixed so
// two different (scope, name) pairs can never produce the same string, even
// when a part contains ":".
func binding(id, scopeKind, scopeID, name, keyID string) vault.RecordBinding {
	var b strings.Builder
	b.WriteString(recordTypeSSHConfig)
	for _, part := range []string{scopeKind, scopeID, name} {
		b.WriteString(":" + strconv.Itoa(len(part)) + ":" + part)
	}
	return vault.RecordBinding{
		RecordType: b.String(),
		RecordID:   id,
		KeyID:      keyID,
	}
}

func (r *row) scope() Scope { return Scope{Kind: ScopeKind(r.scopeKind), WorkspaceID: r.scopeID} }

// visibleIn reports whether a configuration of the given scope is visible to a
// caller working in workspaceID: global ones always, workspace ones only in
// their own workspace.
func visibleIn(kind, scopeID, workspaceID string) bool {
	if kind == string(ScopeGlobal) {
		return true
	}
	return scopeID != "" && scopeID == workspaceID
}

func loadRow(ctx context.Context, q queryer, id string) (row, error) {
	r, err := scanRow(q.QueryRowContext(ctx, `SELECT `+rowColumns+` FROM ssh_configs WHERE config_id = ?`, id))
	if errors.Is(err, sql.ErrNoRows) {
		return row{}, errcode.New(errcode.SSHNotFound, "ssh configuration not found")
	}
	if err != nil {
		return row{}, errcode.Wrap(errcode.Internal, "read ssh configuration", err)
	}
	return r, nil
}

// loadVisible loads a row and reports a workspace row of another workspace as
// not found, the same as a missing one.
func loadVisible(ctx context.Context, q queryer, id, workspaceID string) (row, error) {
	r, err := loadRow(ctx, q, id)
	if err != nil {
		return row{}, err
	}
	if !visibleIn(r.scopeKind, r.scopeID, workspaceID) {
		return row{}, errcode.New(errcode.SSHNotFound, "ssh configuration not found")
	}
	return r, nil
}

func (s *Service) open(r *row) (Config, body, error) {
	plain, err := s.vault.OpenRecord(binding(r.id, r.scopeKind, r.scopeID, r.name, r.keyID), r.sealed)
	if err != nil {
		return Config{}, body{}, errcode.Wrap(errcode.CodeOf(err), "open ssh configuration", err)
	}
	defer clear(plain)
	var b body
	if err := json.Unmarshal(plain, &b); err != nil {
		return Config{}, body{}, errcode.Wrap(errcode.Internal, "decode ssh configuration", err)
	}
	// The jump is both a column (for queries) and sealed; they must agree, so
	// a database edit cannot repoint a configuration at another jump.
	if b.ProxyJumpID != r.proxyJumpID {
		return Config{}, body{}, errcode.New(errcode.Internal, "ssh configuration failed its integrity check")
	}
	c := Config{
		ID: r.id, Name: r.name, Host: b.Host, Port: b.Port, User: b.User, Auth: b.Auth,
		KeyPath: b.KeyPath, SaveMode: b.SaveMode, ProxyJumpID: r.proxyJumpID,
		TrustedHostKeys: b.TrustedHostKeys, Scope: r.scope(),
		CreatedAt: time.UnixMilli(r.createdMS).UTC(), UpdatedAt: time.UnixMilli(r.updatedMS).UTC(),
	}
	c.HasSecret = s.hasSecret(&c, &b)
	return c, b, nil
}

func (s *Service) seal(c *Config, b *body) ([]byte, error) {
	b.ProxyJumpID = c.ProxyJumpID
	plain, err := json.Marshal(b)
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "encode ssh configuration", err)
	}
	defer clear(plain)
	sealed, err := s.vault.SealRecord(binding(c.ID, string(c.Scope.Kind), c.Scope.WorkspaceID, c.Name, recordKeyID), plain)
	if err != nil {
		return nil, errcode.Wrap(errcode.CodeOf(err), "seal ssh configuration", err)
	}
	return sealed, nil
}

func (s *Service) insert(ctx context.Context, q queryer, c *Config, b *body) error {
	sealed, err := s.seal(c, b)
	if err != nil {
		return err
	}
	_, err = q.ExecContext(ctx,
		`INSERT INTO ssh_configs (`+rowColumns+`) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)`,
		c.ID, string(c.Scope.Kind), c.Scope.WorkspaceID, c.Name, c.ProxyJumpID, recordKeyID, sealed,
		c.CreatedAt.UnixMilli(), c.UpdatedAt.UnixMilli())
	if err != nil {
		return errcode.Wrap(errcode.Internal, "insert ssh configuration", err)
	}
	return nil
}

func (s *Service) update(ctx context.Context, q queryer, c *Config, b *body) error {
	sealed, err := s.seal(c, b)
	if err != nil {
		return err
	}
	_, err = q.ExecContext(ctx,
		`UPDATE ssh_configs SET name = ?, proxy_jump_id = ?, key_id = ?, sealed_body = ?, updated_at = ? WHERE config_id = ?`,
		c.Name, c.ProxyJumpID, recordKeyID, sealed, c.UpdatedAt.UnixMilli(), c.ID)
	if err != nil {
		return errcode.Wrap(errcode.Internal, "update ssh configuration", err)
	}
	return nil
}

func nameTaken(ctx context.Context, q queryer, scope Scope, name, exceptID string) (bool, error) {
	var n int
	err := q.QueryRowContext(ctx,
		`SELECT COUNT(*) FROM ssh_configs WHERE scope_kind = ? AND scope_id = ? AND name = ? AND config_id <> ?`,
		string(scope.Kind), scope.WorkspaceID, name, exceptID).Scan(&n)
	if err != nil {
		return false, errcode.Wrap(errcode.Internal, "check ssh configuration name", err)
	}
	return n > 0, nil
}

func countInScope(ctx context.Context, q queryer, scope Scope) (int, error) {
	var n int
	err := q.QueryRowContext(ctx, `SELECT COUNT(*) FROM ssh_configs WHERE scope_kind = ? AND scope_id = ?`,
		string(scope.Kind), scope.WorkspaceID).Scan(&n)
	if err != nil {
		return 0, errcode.Wrap(errcode.Internal, "count ssh configurations", err)
	}
	return n, nil
}

// jumpReferrers returns the rows that name id as their jump, all scopes: the
// caller splits them into visible and hidden.
func (s *Service) jumpReferrers(ctx context.Context, q queryer, id string) ([]row, error) {
	rows, err := q.QueryContext(ctx, `SELECT `+rowColumns+` FROM ssh_configs WHERE proxy_jump_id = ? ORDER BY name, config_id`, id)
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "list ssh jump users", err)
	}
	defer s.closeRows(ctx, rows)
	var out []row
	for rows.Next() {
		r, scanErr := scanRow(rows)
		if scanErr != nil {
			return nil, scanErr
		}
		out = append(out, r)
	}
	if err := rows.Err(); err != nil {
		return nil, errcode.Wrap(errcode.Internal, "iterate ssh jump users", err)
	}
	return out, nil
}

// checkJump enforces SSH-06 for config id (scope) naming jumpID: the jump
// exists in a scope visible from the configuration, is not the configuration
// itself, has no jump of its own, and the configuration is not itself a jump.
func checkJump(ctx context.Context, q queryer, id string, scope Scope, jumpID string) error {
	if jumpID == "" {
		return nil
	}
	if jumpID == id {
		return invalid("a configuration cannot be its own jump")
	}
	target, err := loadRow(ctx, q, jumpID)
	if err != nil || !visibleIn(target.scopeKind, target.scopeID, scope.WorkspaceID) {
		return invalid("the jump configuration does not exist in this scope")
	}
	if target.proxyJumpID != "" {
		return invalid("the jump configuration has its own jump; only one level is allowed")
	}
	var n int
	if err := q.QueryRowContext(ctx, `SELECT COUNT(*) FROM ssh_configs WHERE proxy_jump_id = ?`, id).Scan(&n); err != nil {
		return errcode.Wrap(errcode.Internal, "check ssh jump users", err)
	}
	if n > 0 {
		return invalid("this configuration is used as a jump and cannot have its own jump")
	}
	return nil
}

func (s *Service) closeRows(ctx context.Context, rows *sql.Rows) {
	if err := rows.Close(); err != nil && ctx.Err() == nil {
		s.log.WarnContext(ctx, "close sshconn rows failed")
	}
}

func (s *Service) rollback(ctx context.Context, tx *sql.Tx) {
	if err := tx.Rollback(); err != nil && !errors.Is(err, sql.ErrTxDone) && ctx.Err() == nil {
		s.log.WarnContext(ctx, "rollback sshconn tx failed")
	}
}
