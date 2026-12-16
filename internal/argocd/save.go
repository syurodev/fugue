package argocd

import (
	"context"
	"database/sql"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vault"
)

// secretPlan is what Save decides about the secret before it writes anything.
type secretPlan struct {
	put        []byte // write to the secret store
	memory     []byte // keep in RAM
	dropMemory bool
	deleteRef  string // stored secret to remove after the commit
	ref        string // secret_ref to record
}

func planSecret(p *Profile, in *SaveInput, prev *body, secret []byte) (secretPlan, error) {
	if len(secret) > MaxSecretBytes {
		return secretPlan{}, invalid("secret must be at most 8192 bytes")
	}
	if len(secret) > 0 && in.ClearSecret {
		return secretPlan{}, invalid("secret and clear_secret cannot be combined")
	}
	plan := secretPlan{ref: prev.SecretRef}
	switch {
	case in.ClearSecret || p.SaveMode == SaveNever:
		plan.deleteRef, plan.ref, plan.dropMemory = prev.SecretRef, "", true
	case p.SaveMode == SaveUntilRestart:
		plan.deleteRef, plan.ref = prev.SecretRef, ""
		plan.memory = secret
		// An empty secret keeps the one in RAM.
		plan.dropMemory = false
	default:
		plan.dropMemory = len(secret) > 0
		plan.put = secret
	}
	return plan, nil
}

// discardStored removes a secret record written for a save that did not commit.
// A record the profile already referenced (same name, rewritten in place) stays.
func (s *Service) discardStored(ctx context.Context, plan *secretPlan, prevRef string) {
	if len(plan.put) > 0 && plan.ref != "" && plan.ref != prevRef {
		s.deleteSecret(ctx, plan.ref)
	}
}

func bodyOf(p *Profile, secretRef string) body {
	return body{
		BaseURL: p.BaseURL, AuthMode: p.AuthMode, EnvLabel: p.EnvLabel, Group: p.Group, Username: p.Username,
		SecretRef: secretRef, SaveMode: p.SaveMode, TLSInsecure: p.TLSInsecure, AgentAccess: p.AgentAccess,
		DefaultProjects: p.DefaultProjects,
	}
}

func secretName(id string) string { return "argocd." + id }

// connectionChanged reports a change to what a session is made from; a rename
// or a group edit is not one (§5.1).
func connectionChanged(old, next *body) bool {
	return old.BaseURL != next.BaseURL || old.AuthMode != next.AuthMode || old.Username != next.Username ||
		old.TLSInsecure != next.TLSInsecure || old.SaveMode != next.SaveMode
}

// Save creates or updates a profile. The secret in in.Secret is handled by the
// save mode: FOREVER writes the secret store, UNTIL_RESTART keeps it in RAM,
// NEVER drops it (ARGO-03). Changing base_url, auth_mode or username drops the
// live session (§5.1).
func (s *Service) Save(ctx context.Context, in *SaveInput) (Profile, error) {
	secret := []byte(in.Secret.Reveal())
	defer clear(secret)
	p := in.Profile
	if err := normalize(&p); err != nil {
		return Profile{}, err
	}
	snap, err := s.requireUnlocked()
	if err != nil {
		return Profile{}, err
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	isNew := p.ID == ""
	prev, plan, err := s.prepareSave(ctx, &p, isNew, in, secret)
	if err == nil {
		err = s.storeSecret(ctx, &p, &plan)
	}
	if err != nil {
		return Profile{}, err
	}
	b := bodyOf(&p, plan.ref)
	if commitErr := s.commitSave(ctx, isNew, &p, &b); commitErr != nil {
		s.discardStored(ctx, &plan, prev.SecretRef)
		return Profile{}, commitErr
	}
	s.applyPlan(ctx, p.ID, &plan, snap)
	secretChanged := len(secret) > 0 || in.ClearSecret
	if !isNew && (connectionChanged(&prev, &b) || secretChanged) {
		s.dropSession(p.ID)
	}
	p.HasSecret = s.hasSecret(&p, &b)
	return p, nil
}

// storeSecret writes the secret outside any transaction: the secret store opens
// its own, and the host database serves one at a time.
func (s *Service) storeSecret(ctx context.Context, p *Profile, plan *secretPlan) error {
	if len(plan.put) == 0 {
		return nil
	}
	ref, err := s.secrets.PutSecret(ctx, p.Scope, secretName(p.ID), plan.put)
	if err != nil {
		// Only the code: the cause is another package's text and must not travel
		// next to a secret.
		return errcode.New(errcode.CodeOf(err), "store argocd secret failed")
	}
	plan.ref = ref
	return nil
}

// prepareSave runs every check of Save in a read-only transaction: it loads or
// numbers the profile, then checks the name and the secret.
func (s *Service) prepareSave(ctx context.Context, p *Profile, isNew bool, in *SaveInput, secret []byte) (body, secretPlan, error) {
	tx, err := s.db.BeginTx(ctx, &sql.TxOptions{ReadOnly: true})
	if err != nil {
		return body{}, secretPlan{}, errcode.Wrap(errcode.Internal, "begin save argocd profile", err)
	}
	defer s.rollback(ctx, tx)
	var prev body
	if isNew {
		err = s.prepareNew(ctx, tx, p)
	} else {
		prev, err = s.prepareUpdate(ctx, tx, p)
	}
	if err != nil {
		return body{}, secretPlan{}, err
	}
	if taken, nameErr := nameTaken(ctx, tx, p.Scope, p.Name, p.ID); nameErr != nil {
		return body{}, secretPlan{}, nameErr
	} else if taken {
		return body{}, secretPlan{}, errcode.New(errcode.ArgoCDNameTaken, "another profile in this scope already uses this name")
	}
	plan, planErr := planSecret(p, in, &prev, secret)
	return prev, plan, planErr
}

func (s *Service) commitSave(ctx context.Context, isNew bool, p *Profile, b *body) error {
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return errcode.Wrap(errcode.Internal, "begin write argocd profile", err)
	}
	defer s.rollback(ctx, tx)
	if isNew {
		err = s.insert(ctx, tx, p, b)
	} else {
		err = s.update(ctx, tx, p, b)
	}
	if err != nil {
		return err
	}
	if err := tx.Commit(); err != nil {
		return errcode.Wrap(errcode.Internal, "commit save argocd profile", err)
	}
	return nil
}

// prepareNew assigns the id and timestamps of a new profile and enforces the
// limit of 50 (§12).
func (s *Service) prepareNew(ctx context.Context, tx *sql.Tx, p *Profile) error {
	n, err := countAll(ctx, tx)
	if err != nil {
		return err
	}
	if n >= MaxProfiles {
		return invalid("the host already holds the maximum number of profiles")
	}
	id, err := s.ids.NewID()
	if err != nil {
		return errcode.Wrap(errcode.Internal, "generate argocd profile id", err)
	}
	now := s.clk.Now().UTC()
	p.ID, p.CreatedAt, p.UpdatedAt = id, now, now
	return nil
}

// prepareUpdate loads the stored profile, keeps what the host owns (created_at,
// secret ref) and refuses a scope change.
func (s *Service) prepareUpdate(ctx context.Context, tx *sql.Tx, p *Profile) (body, error) {
	r, err := loadVisible(ctx, tx, p.ID, p.Scope.WorkspaceID)
	if err != nil {
		return body{}, err
	}
	if r.scope() != p.Scope {
		return body{}, invalid("the scope of a profile cannot change")
	}
	old, prev, err := s.open(&r)
	if err != nil {
		return body{}, err
	}
	p.CreatedAt, p.UpdatedAt = old.CreatedAt, s.clk.Now().UTC()
	return prev, nil
}

func (s *Service) applyPlan(ctx context.Context, id string, plan *secretPlan, snap vault.Snapshot) {
	if plan.dropMemory {
		s.dropMemory(id)
	}
	if len(plan.memory) > 0 {
		s.setMemory(id, plan.memory, snap)
	}
	if plan.deleteRef != "" {
		s.deleteSecret(ctx, plan.deleteRef)
	}
}

func (s *Service) deleteSecret(ctx context.Context, secretID string) {
	if err := s.secrets.DeleteSecret(ctx, secretID); err != nil && errcode.CodeOf(err) != errcode.StoreRecordNotFound {
		s.log.WarnContext(ctx, "delete argocd secret", "error_code", string(errcode.CodeOf(err)))
	}
}

// Delete removes a profile, its stored secret and its session in RAM.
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
	if _, err := s.db.ExecContext(ctx, `DELETE FROM argocd_profiles WHERE profile_id = ?`, id); err != nil {
		return errcode.Wrap(errcode.Internal, "delete argocd profile", err)
	}
	if b.SecretRef != "" {
		s.deleteSecret(ctx, b.SecretRef)
	}
	s.dropSession(id)
	s.dropMemory(id)
	s.dropProvided(id)
	return nil
}
