package database

import (
	"context"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/hex"
	"sync"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
)

const (
	// ExportGrantTTL is how long a save-dialog grant stays valid.
	ExportGrantTTL = 2 * time.Minute
	// maxExportGrants bounds the live grants, so a flood of registrations cannot
	// grow memory.
	maxExportGrants = 64
	grantTokenBytes = 32
)

// exportGrant is one file the save dialog chose, bound to what may spend it.
type exportGrant struct {
	path, sessionID, workspaceID string
	// owner names the host connection that registered it; only that connection
	// may spend it.
	owner   string
	expires time.Time
	// overwriteAllowed is the main process's word that the dialog confirmed
	// replacing a file that existed.
	overwriteAllowed bool
}

// exportGrants holds the live grants by the hash of their token, so a heap dump
// does not hold a spendable token.
type exportGrants struct {
	mu sync.Mutex
	m  map[[sha256.Size]byte]exportGrant
}

func newExportGrants() *exportGrants {
	return &exportGrants{m: make(map[[sha256.Size]byte]exportGrant)}
}

func tokenKey(token string) [sha256.Size]byte { return sha256.Sum256([]byte(token)) }

func errGrantInvalid() error {
	return errcode.New(errcode.DatabaseExportGrantInvalid, "the export grant is not valid")
}

// ExportGrant is what RegisterExportGrant returns.
type ExportGrant struct {
	Token   string
	Expires time.Time
	// Exists says a regular file is already at the path.
	Exists bool
}

// ExportGrantInput is a RegisterExportGrant request. Owner is the host
// connection that sends it, never a field of the wire request.
type ExportGrantInput struct {
	SessionID, WorkspaceID, Owner string
	// Path is the file the save dialog of the main process chose.
	Path string
	// OverwriteAllowed says the dialog saw the file exist and the user chose it
	// anyway; without it no export through the grant may replace a file.
	OverwriteAllowed bool
}

// RegisterExportGrant records the path the save dialog chose and returns a
// random, single-use token for it. The path is checked now, so a bad one is
// refused at the dialog and not after the user waited; ExportResult checks it
// again when it writes. The caller (the transport) has already limited this call
// to the app client, and the grant opens only on the connection that made it.
func (s *Service) RegisterExportGrant(ctx context.Context, in *ExportGrantInput) (ExportGrant, error) {
	if in.Owner == "" {
		return ExportGrant{}, errcode.New(errcode.InvalidArgument, "an export grant needs a connection")
	}
	if _, _, err := s.sessionOwnDB(ctx, in.SessionID, in.WorkspaceID); err != nil {
		return ExportGrant{}, err
	}
	target, err := resolveExportPath(in.Path)
	if err != nil {
		return ExportGrant{}, err
	}
	exists := target.exists
	target.close()
	raw := make([]byte, grantTokenBytes)
	if err := s.random.Read(raw); err != nil {
		return ExportGrant{}, errcode.Wrap(errcode.Internal, "create an export grant", err)
	}
	token := hex.EncodeToString(raw)
	now := s.clk.Now()
	g := exportGrant{path: in.Path, sessionID: in.SessionID, workspaceID: in.WorkspaceID, owner: in.Owner, expires: now.Add(ExportGrantTTL), overwriteAllowed: in.OverwriteAllowed}
	if !s.grants.add(tokenKey(token), &g, now) {
		return ExportGrant{}, errcode.New(errcode.FailedPrecondition, "too many export grants are waiting")
	}
	return ExportGrant{Token: token, Expires: g.expires, Exists: exists}, nil
}

// add stores g after dropping the expired ones; false means the store is full.
func (e *exportGrants) add(key [sha256.Size]byte, g *exportGrant, now time.Time) bool {
	e.mu.Lock()
	defer e.mu.Unlock()
	for k, old := range e.m {
		if !now.Before(old.expires) {
			delete(e.m, k)
		}
	}
	if len(e.m) >= maxExportGrants {
		return false
	}
	e.m[key] = *g
	return true
}

// lookup returns the grant for a token without spending it. A missing, expired
// or foreign token all give the same error, so a caller cannot tell them apart.
func (e *exportGrants) lookup(token, owner, sessionID, workspaceID string, now time.Time) (exportGrant, error) {
	e.mu.Lock()
	defer e.mu.Unlock()
	key := tokenKey(token)
	g, ok := e.m[key]
	if !ok {
		return exportGrant{}, errGrantInvalid()
	}
	if !now.Before(g.expires) {
		delete(e.m, key)
		return exportGrant{}, errGrantInvalid()
	}
	if !sameText(g.owner, owner) || !sameText(g.sessionID, sessionID) || !sameText(g.workspaceID, workspaceID) {
		return exportGrant{}, errGrantInvalid()
	}
	return g, nil
}

// spend removes the grant; only one caller gets true.
func (e *exportGrants) spend(token string) bool {
	e.mu.Lock()
	defer e.mu.Unlock()
	key := tokenKey(token)
	if _, ok := e.m[key]; !ok {
		return false
	}
	delete(e.m, key)
	return true
}

// clear drops every grant, as a vault lock does.
func (e *exportGrants) clear() {
	e.mu.Lock()
	defer e.mu.Unlock()
	clear(e.m)
}

func sameText(a, b string) bool {
	return subtle.ConstantTimeCompare([]byte(a), []byte(b)) == 1
}

// newRandom returns the random source of a service: the operating system's
// unless the options give one.
func newRandom(r ids.Random) ids.Random {
	if r == nil {
		return ids.CryptoRandom{}
	}
	return r
}
