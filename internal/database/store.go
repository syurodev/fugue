package database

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
	recordType  = "database_connection"
	recordKeyID = "v1"
	rowColumns  = `connection_id, scope_kind, scope_id, name, ssh_config_id, key_id, sealed_body, created_at, updated_at`
)

// body is the sealed part of a record. It holds no secret, only the references
// to those in the secret store.
type body struct {
	Engine               Engine   `json:"engine"`
	Host                 string   `json:"host"`
	Port                 int      `json:"port"`
	Database             string   `json:"database,omitempty"`
	User                 string   `json:"user"`
	Auth                 Auth     `json:"auth"`
	SaveMode             SaveMode `json:"save_mode"`
	SSHConfigID          string   `json:"ssh_config_id,omitempty"`
	SSLMode              SSLMode  `json:"ssl_mode"`
	SSLCAPath            string   `json:"ssl_ca_path,omitempty"`
	SSLCertPath          string   `json:"ssl_cert_path,omitempty"`
	SSLKeyPath           string   `json:"ssl_key_path,omitempty"`
	EnvLabel             string   `json:"env_label"`
	Color                string   `json:"color,omitempty"`
	Comment              string   `json:"comment,omitempty"`
	SchemaFilter         []string `json:"schema_filter,omitempty"`
	SensitiveColumns     []string `json:"sensitive_columns,omitempty"`
	WarnBeforeProdWrites bool     `json:"warn_before_prod_writes"`
	PasswordRef          string   `json:"password_ref,omitempty"`
	KeyPasswordRef       string   `json:"key_password_ref,omitempty"`
}

func bodyOf(c *Connection, passwordRef, keyPasswordRef string) body {
	return body{
		Engine: c.Engine, Host: c.Host, Port: c.Port, Database: c.Database, User: c.User, Auth: c.Auth,
		SaveMode: c.SaveMode, SSHConfigID: c.SSHConfigID,
		SSLMode: c.SSL.Mode, SSLCAPath: c.SSL.CAPath, SSLCertPath: c.SSL.CertPath, SSLKeyPath: c.SSL.KeyPath,
		EnvLabel: c.EnvLabel, Color: c.Color, Comment: c.Comment,
		SchemaFilter: c.SchemaFilter, SensitiveColumns: c.SensitiveColumns, WarnBeforeProdWrites: c.WarnBeforeProdWrites,
		PasswordRef: passwordRef, KeyPasswordRef: keyPasswordRef,
	}
}

// row is one database_connections row.
type row struct {
	id, scopeKind, scopeID, name, sshConfigID, keyID string
	sealed                                           []byte
	createdMS, updatedMS                             int64
}

type scanner interface{ Scan(dest ...any) error }

func scanRow(sc scanner) (row, error) {
	var r row
	if err := sc.Scan(&r.id, &r.scopeKind, &r.scopeID, &r.name, &r.sshConfigID, &r.keyID, &r.sealed, &r.createdMS, &r.updatedMS); err != nil {
		return row{}, errcode.Wrap(errcode.Internal, "scan database connection", err)
	}
	return r, nil
}

type queryer interface {
	QueryRowContext(ctx context.Context, query string, args ...any) *sql.Row
	QueryContext(ctx context.Context, query string, args ...any) (*sql.Rows, error)
	ExecContext(ctx context.Context, query string, args ...any) (sql.Result, error)
}

// binding authenticates identity and scope. Each part is length-prefixed so two
// different (scope, name) pairs can never produce the same string.
func binding(id, scopeKind, scopeID, name, keyID string) vault.RecordBinding {
	var b strings.Builder
	b.WriteString(recordType)
	for _, part := range []string{scopeKind, scopeID, name} {
		b.WriteString(":" + strconv.Itoa(len(part)) + ":" + part)
	}
	return vault.RecordBinding{RecordType: b.String(), RecordID: id, KeyID: keyID}
}

func (r *row) scope() Scope { return Scope{Kind: ScopeKind(r.scopeKind), WorkspaceID: r.scopeID} }

// visibleIn reports whether a connection of the given scope is visible to a
// caller working in workspaceID: global ones always, workspace ones only in
// their own workspace.
func visibleIn(kind, scopeID, workspaceID string) bool {
	if kind == string(ScopeGlobal) {
		return true
	}
	return scopeID != "" && scopeID == workspaceID
}

func loadRow(ctx context.Context, q queryer, id string) (row, error) {
	r, err := scanRow(q.QueryRowContext(ctx, `SELECT `+rowColumns+` FROM database_connections WHERE connection_id = ?`, id))
	if errors.Is(err, sql.ErrNoRows) {
		return row{}, errcode.New(errcode.DatabaseNotFound, "database connection not found")
	}
	return r, err
}

// loadVisible loads a row and reports a workspace row of another workspace as
// not found, the same as a missing one.
func loadVisible(ctx context.Context, q queryer, id, workspaceID string) (row, error) {
	r, err := loadRow(ctx, q, id)
	if err != nil {
		return row{}, err
	}
	if !visibleIn(r.scopeKind, r.scopeID, workspaceID) {
		return row{}, errcode.New(errcode.DatabaseNotFound, "database connection not found")
	}
	return r, nil
}

func (s *Service) open(r *row) (Connection, body, error) {
	plain, err := s.vault.OpenRecord(binding(r.id, r.scopeKind, r.scopeID, r.name, r.keyID), r.sealed)
	if err != nil {
		return Connection{}, body{}, errcode.Wrap(errcode.CodeOf(err), "open database connection", err)
	}
	defer clear(plain)
	var b body
	if err := json.Unmarshal(plain, &b); err != nil {
		return Connection{}, body{}, errcode.Wrap(errcode.Internal, "decode database connection", err)
	}
	// The SSH reference is both a column (for the usage query) and sealed; they
	// must agree, so a database edit cannot repoint a connection.
	if b.SSHConfigID != r.sshConfigID {
		return Connection{}, body{}, errcode.New(errcode.Internal, "database connection failed its integrity check")
	}
	c := Connection{
		ID: r.id, Name: r.name, Engine: b.Engine, Host: b.Host, Port: b.Port, Database: b.Database, User: b.User,
		Auth: b.Auth, SaveMode: b.SaveMode, SSHConfigID: r.sshConfigID,
		SSL:      SSL{Mode: b.SSLMode, CAPath: b.SSLCAPath, CertPath: b.SSLCertPath, KeyPath: b.SSLKeyPath},
		EnvLabel: b.EnvLabel, Color: b.Color, Comment: b.Comment,
		SchemaFilter: b.SchemaFilter, SensitiveColumns: b.SensitiveColumns, WarnBeforeProdWrites: b.WarnBeforeProdWrites,
		Scope:     r.scope(),
		CreatedAt: time.UnixMilli(r.createdMS).UTC(), UpdatedAt: time.UnixMilli(r.updatedMS).UTC(),
	}
	c.HasPassword, c.HasKeyPassword = s.hasSecrets(&c, &b)
	return c, b, nil
}

func (s *Service) seal(c *Connection, b *body) ([]byte, error) {
	b.SSHConfigID = c.SSHConfigID
	plain, err := json.Marshal(b)
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "encode database connection", err)
	}
	defer clear(plain)
	sealed, err := s.vault.SealRecord(binding(c.ID, string(c.Scope.Kind), c.Scope.WorkspaceID, c.Name, recordKeyID), plain)
	if err != nil {
		return nil, errcode.Wrap(errcode.CodeOf(err), "seal database connection", err)
	}
	return sealed, nil
}

func (s *Service) insert(ctx context.Context, q queryer, c *Connection, b *body) error {
	sealed, err := s.seal(c, b)
	if err != nil {
		return err
	}
	_, err = q.ExecContext(ctx,
		`INSERT INTO database_connections (`+rowColumns+`) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)`,
		c.ID, string(c.Scope.Kind), c.Scope.WorkspaceID, c.Name, c.SSHConfigID, recordKeyID, sealed,
		c.CreatedAt.UnixMilli(), c.UpdatedAt.UnixMilli())
	if err != nil {
		return errcode.Wrap(errcode.Internal, "insert database connection", err)
	}
	return nil
}

func (s *Service) update(ctx context.Context, q queryer, c *Connection, b *body) error {
	sealed, err := s.seal(c, b)
	if err != nil {
		return err
	}
	_, err = q.ExecContext(ctx,
		`UPDATE database_connections SET name = ?, ssh_config_id = ?, key_id = ?, sealed_body = ?, updated_at = ? WHERE connection_id = ?`,
		c.Name, c.SSHConfigID, recordKeyID, sealed, c.UpdatedAt.UnixMilli(), c.ID)
	if err != nil {
		return errcode.Wrap(errcode.Internal, "update database connection", err)
	}
	return nil
}

func nameTaken(ctx context.Context, q queryer, scope Scope, name, exceptID string) (bool, error) {
	var n int
	err := q.QueryRowContext(ctx,
		`SELECT COUNT(*) FROM database_connections WHERE scope_kind = ? AND scope_id = ? AND name = ? AND connection_id <> ?`,
		string(scope.Kind), scope.WorkspaceID, name, exceptID).Scan(&n)
	if err != nil {
		return false, errcode.Wrap(errcode.Internal, "check database connection name", err)
	}
	return n > 0, nil
}

func countInScope(ctx context.Context, q queryer, scope Scope) (int, error) {
	var n int
	err := q.QueryRowContext(ctx, `SELECT COUNT(*) FROM database_connections WHERE scope_kind = ? AND scope_id = ?`,
		string(scope.Kind), scope.WorkspaceID).Scan(&n)
	if err != nil {
		return 0, errcode.Wrap(errcode.Internal, "count database connections", err)
	}
	return n, nil
}

func (s *Service) closeRows(ctx context.Context, rows *sql.Rows) {
	if err := rows.Close(); err != nil && ctx.Err() == nil {
		s.log.WarnContext(ctx, "close database rows failed")
	}
}

func (s *Service) rollback(ctx context.Context, tx *sql.Tx) {
	if err := tx.Rollback(); err != nil && !errors.Is(err, sql.ErrTxDone) && ctx.Err() == nil {
		s.log.WarnContext(ctx, "rollback database tx failed")
	}
}
