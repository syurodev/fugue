package database

import (
	"context"
	"database/sql"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vault"
)

// savePlan is what Save decides about both secrets before it writes anything.
type savePlan struct {
	password, keyPassword secretPlan
}

// checkSSH enforces DB-19 for a connection naming an SSH configuration: it
// exists and is visible from the connection's scope, and a Global connection
// names only a Global one. It calls the SSH service, so no transaction may be
// open.
func (s *Service) checkSSH(ctx context.Context, c *Connection) error {
	if c.SSHConfigID == "" {
		return nil
	}
	if s.tunnels == nil {
		return invalid("ssh configurations are unavailable")
	}
	scope, err := s.tunnels.ConfigScope(ctx, c.SSHConfigID, c.Scope.WorkspaceID)
	if err != nil {
		if errcode.CodeOf(err) == errcode.SSHNotFound {
			return invalid("the ssh configuration does not exist in this scope")
		}
		return errcode.New(errcode.CodeOf(err), "check ssh configuration failed")
	}
	if c.Scope.Kind == ScopeGlobal && scope.Kind != ScopeGlobal {
		return invalid("a global connection may use only a global ssh configuration")
	}
	return nil
}

// Save creates or updates a connection. The password in in.Secrets is handled
// by the save mode: FOREVER writes the secret store, UNTIL_RESTART keeps it in
// RAM, NEVER drops it (DB-09).
func (s *Service) Save(ctx context.Context, in *SaveInput) (Connection, error) {
	password, keyPassword := []byte(in.Secrets.Password.Reveal()), []byte(in.Secrets.KeyPassword.Reveal())
	defer clear(password)
	defer clear(keyPassword)
	c := in.Config
	if err := normalize(&c); err != nil {
		return Connection{}, err
	}
	snap, err := s.requireUnlocked()
	if err != nil {
		return Connection{}, err
	}
	if len(password) == 0 && !in.ClearPassword {
		if password, err = s.peekPending(in.PendingID, &c); err != nil {
			return Connection{}, err
		}
		if password != nil {
			defer s.dropPending(in.PendingID)
			defer clear(password)
		}
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	// The SSH service reads the host database: never inside a transaction.
	if err = s.checkSSH(ctx, &c); err != nil {
		return Connection{}, err
	}
	isNew := c.ID == ""
	prev, plan, err := s.prepareSave(ctx, &c, isNew, in, password, keyPassword)
	if err != nil {
		return Connection{}, err
	}
	// Secrets are written outside any transaction: the secret store opens its
	// own, and the host database serves one at a time.
	if err = s.putSecrets(ctx, &c, &plan); err != nil {
		return Connection{}, err
	}
	b := bodyOf(&c, plan.password.ref, plan.keyPassword.ref)
	if commitErr := s.commitSave(ctx, isNew, &c, &b); commitErr != nil {
		s.discardStored(ctx, &plan, &prev)
		return Connection{}, commitErr
	}
	s.applyPlan(ctx, c.ID, &plan, snap)
	// A pool of the old settings must not serve the new ones, nor what it read.
	s.catalog.invalidate(c.ID, "", "", true)
	s.dbNames.drop(c.ID)
	s.pools.closeConn(c.ID)
	s.closeConnSessions(c.ID)
	c.HasPassword, c.HasKeyPassword = s.hasSecrets(&c, &b)
	return c, nil
}

func (s *Service) putSecrets(ctx context.Context, c *Connection, plan *savePlan) error {
	for _, item := range []struct {
		kind secretKind
		p    *secretPlan
	}{{kindPassword, &plan.password}, {kindKeyPassword, &plan.keyPassword}} {
		if len(item.p.put) == 0 {
			continue
		}
		ref, err := s.secrets.PutSecret(ctx, c.Scope, secretName(c.ID, item.kind), item.p.put)
		if err != nil {
			// Only the code: the cause is another package's text and must not
			// travel next to a secret.
			return errcode.New(errcode.CodeOf(err), "store database secret failed")
		}
		item.p.ref = ref
	}
	return nil
}

// prepareSave runs every check of Save in a read-only transaction: it loads or
// numbers the connection, then checks the name and plans the secrets.
func (s *Service) prepareSave(ctx context.Context, c *Connection, isNew bool, in *SaveInput, password, keyPassword []byte) (body, savePlan, error) {
	tx, err := s.db.BeginTx(ctx, &sql.TxOptions{ReadOnly: true})
	if err != nil {
		return body{}, savePlan{}, errcode.Wrap(errcode.Internal, "begin save database connection", err)
	}
	defer s.rollback(ctx, tx)
	var prev body
	if isNew {
		err = s.prepareNew(ctx, tx, c)
	} else {
		prev, err = s.prepareUpdate(ctx, tx, c)
	}
	if err != nil {
		return body{}, savePlan{}, err
	}
	if taken, nameErr := nameTaken(ctx, tx, c.Scope, c.Name, c.ID); nameErr != nil {
		return body{}, savePlan{}, nameErr
	} else if taken {
		return body{}, savePlan{}, errcode.New(errcode.DatabaseNameTaken, "another connection in this scope already uses this name")
	}
	var plan savePlan
	if plan.password, err = planSecret(c, password, in.ClearPassword, c.Auth == AuthNone, prev.PasswordRef); err != nil {
		return body{}, savePlan{}, err
	}
	plan.keyPassword, err = planSecret(c, keyPassword, in.ClearKeyPassword, c.Auth == AuthNone || c.SSL.KeyPath == "", prev.KeyPasswordRef)
	return prev, plan, err
}

func (s *Service) commitSave(ctx context.Context, isNew bool, c *Connection, b *body) error {
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return errcode.Wrap(errcode.Internal, "begin write database connection", err)
	}
	defer s.rollback(ctx, tx)
	if isNew {
		err = s.insert(ctx, tx, c, b)
	} else {
		err = s.update(ctx, tx, c, b)
	}
	if err != nil {
		return err
	}
	if err := tx.Commit(); err != nil {
		return errcode.Wrap(errcode.Internal, "commit save database connection", err)
	}
	return nil
}

// prepareNew assigns the id and timestamps of a new connection.
func (s *Service) prepareNew(ctx context.Context, tx *sql.Tx, c *Connection) error {
	n, err := countInScope(ctx, tx, c.Scope)
	if err != nil {
		return err
	}
	if n >= MaxConnections {
		return invalid("the scope already holds the maximum number of connections")
	}
	id, err := s.ids.NewID()
	if err != nil {
		return errcode.Wrap(errcode.Internal, "generate database connection id", err)
	}
	now := s.clk.Now().UTC()
	c.ID, c.CreatedAt, c.UpdatedAt = id, now, now
	return nil
}

// prepareUpdate loads the stored connection, keeps what the host owns
// (created_at, secret refs) and refuses a scope change.
func (s *Service) prepareUpdate(ctx context.Context, tx *sql.Tx, c *Connection) (body, error) {
	r, err := loadVisible(ctx, tx, c.ID, c.Scope.WorkspaceID)
	if err != nil {
		return body{}, err
	}
	if r.scope() != c.Scope {
		return body{}, invalid("the scope of a connection cannot change")
	}
	old, prev, err := s.open(&r)
	if err != nil {
		return body{}, err
	}
	c.CreatedAt, c.UpdatedAt = old.CreatedAt, s.clk.Now().UTC()
	return prev, nil
}

// discardStored removes a secret record written for a save that did not commit.
// A record the connection already referenced (same name, rewritten in place)
// stays.
func (s *Service) discardStored(ctx context.Context, plan *savePlan, prev *body) {
	if len(plan.password.put) > 0 && plan.password.ref != "" && plan.password.ref != prev.PasswordRef {
		s.deleteSecret(ctx, plan.password.ref)
	}
	if len(plan.keyPassword.put) > 0 && plan.keyPassword.ref != "" && plan.keyPassword.ref != prev.KeyPasswordRef {
		s.deleteSecret(ctx, plan.keyPassword.ref)
	}
}

func (s *Service) applyPlan(ctx context.Context, id string, plan *savePlan, snap vault.Snapshot) {
	for _, item := range []struct {
		kind secretKind
		p    *secretPlan
	}{{kindPassword, &plan.password}, {kindKeyPassword, &plan.keyPassword}} {
		if item.p.dropMemory {
			s.dropMemory(id, item.kind)
		}
		if len(item.p.memory) > 0 {
			s.setMemory(id, item.kind, item.p.memory, snap)
		}
		if item.p.deleteRef != "" {
			s.deleteSecret(ctx, item.p.deleteRef)
		}
	}
}

func (s *Service) deleteSecret(ctx context.Context, secretID string) {
	if err := s.secrets.DeleteSecret(ctx, secretID); err != nil && errcode.CodeOf(err) != errcode.StoreRecordNotFound {
		s.log.WarnContext(ctx, "delete database secret", "error_code", string(errcode.CodeOf(err)))
	}
}

// Delete removes a connection, its secrets and its pool.
func (s *Service) Delete(ctx context.Context, id, workspaceID string) error {
	if _, err := s.requireUnlocked(); err != nil {
		return err
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	r, err := loadVisible(ctx, s.db, id, workspaceID)
	if err != nil {
		return err
	}
	_, b, err := s.open(&r)
	if err != nil {
		return err
	}
	if err := s.deleteRow(ctx, id); err != nil {
		return err
	}
	s.dropAllFor(id)
	s.catalog.invalidate(id, "", "", true)
	s.dbNames.drop(id)
	s.pools.closeConn(id)
	s.closeConnSessions(id)
	for _, ref := range []string{b.PasswordRef, b.KeyPasswordRef} {
		if ref != "" {
			s.deleteSecret(ctx, ref)
		}
	}
	return nil
}

// deleteRow deletes the row in one transaction; no call to another component
// happens in here.
func (s *Service) deleteRow(ctx context.Context, id string) error {
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return errcode.Wrap(errcode.Internal, "begin delete database connection", err)
	}
	defer s.rollback(ctx, tx)
	if _, err := tx.ExecContext(ctx, `DELETE FROM database_connections WHERE connection_id = ?`, id); err != nil {
		return errcode.Wrap(errcode.Internal, "delete database connection", err)
	}
	if err := tx.Commit(); err != nil {
		return errcode.Wrap(errcode.Internal, "commit delete database connection", err)
	}
	return nil
}
