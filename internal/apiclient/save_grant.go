package apiclient

import (
	"crypto/sha256"
	"crypto/subtle"
	"encoding/hex"
	"io/fs"
	"os"
	"path/filepath"
	"sync"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

const (
	// SaveGrantTTL is how long a save-dialog grant stays valid.
	SaveGrantTTL = 2 * time.Minute
	// maxSaveGrants bounds live save grants in memory.
	maxSaveGrants       = 64
	saveGrantTokenBytes = 32
)

type saveGrant struct {
	path             string
	dir              string
	dirInfo          fs.FileInfo
	workspaceID      string
	owner            string
	expires          time.Time
	overwriteAllowed bool
}

func (g *saveGrant) verifyDirUnchanged() bool {
	if g.dir == "" || g.dirInfo == nil {
		return true
	}
	curDir, err := filepath.EvalSymlinks(filepath.Dir(g.path))
	if err != nil || curDir != g.dir {
		return false
	}
	curInfo, err := os.Stat(curDir)
	if err != nil {
		return false
	}
	return os.SameFile(g.dirInfo, curInfo)
}

type saveGrants struct {
	mu sync.Mutex
	m  map[[sha256.Size]byte]saveGrant
}

func newSaveGrants() *saveGrants {
	return &saveGrants{m: make(map[[sha256.Size]byte]saveGrant)}
}

func grantTokenKey(token string) [sha256.Size]byte { return sha256.Sum256([]byte(token)) }

func errSaveGrantInvalid() error {
	return errcode.New(errcode.APIClientSaveGrantInvalid, "the response save grant is not valid")
}

func sameTextConst(a, b string) bool {
	return subtle.ConstantTimeCompare([]byte(a), []byte(b)) == 1
}

// SaveGrantInput configures RegisterSaveGrant. Owner is the host connection
// that registered it, never a wire request field.
type SaveGrantInput struct {
	WorkspaceID      string
	Owner            string
	Path             string
	OverwriteAllowed bool
}

// SaveGrant is returned by RegisterSaveGrant.
type SaveGrant struct {
	Token   string
	Expires time.Time
	Exists  bool
}

// RegisterSaveGrant validates path from the main-process save dialog and
// returns a single-use, connection-bound token for streaming a response body.
func (s *Service) RegisterSaveGrant(in *SaveGrantInput) (SaveGrant, error) {
	if in == nil || in.Owner == "" || in.WorkspaceID == "" {
		return SaveGrant{}, errcode.New(errcode.InvalidArgument, "workspace_id and connection owner are required for a save grant")
	}
	target, err := resolveSaveTarget(in.Path)
	if err != nil {
		return SaveGrant{}, err
	}
	exists := target.exists
	dir := target.dir
	target.close()
	dirInfo, statErr := os.Stat(dir)
	if statErr != nil || !dirInfo.IsDir() {
		return SaveGrant{}, badSavePath("the directory cannot be inspected")
	}
	raw := make([]byte, saveGrantTokenBytes)
	if err := s.rng.Read(raw); err != nil {
		return SaveGrant{}, errcode.Wrap(errcode.Internal, "create save grant token", err)
	}
	token := hex.EncodeToString(raw)
	now := s.clk.Now()
	g := saveGrant{
		path:             in.Path,
		dir:              dir,
		dirInfo:          dirInfo,
		workspaceID:      in.WorkspaceID,
		owner:            in.Owner,
		expires:          now.Add(SaveGrantTTL),
		overwriteAllowed: in.OverwriteAllowed,
	}
	if !s.grants.add(grantTokenKey(token), &g, now) {
		return SaveGrant{}, errcode.New(errcode.FailedPrecondition, "too many save grants are waiting")
	}
	return SaveGrant{Token: token, Expires: g.expires, Exists: exists}, nil
}

func (g *saveGrants) add(key [sha256.Size]byte, item *saveGrant, now time.Time) bool {
	g.mu.Lock()
	defer g.mu.Unlock()
	for k, old := range g.m {
		if !now.Before(old.expires) {
			delete(g.m, k)
		}
	}
	if len(g.m) >= maxSaveGrants {
		return false
	}
	g.m[key] = *item
	return true
}

func (g *saveGrants) peek(token, owner, workspaceID string, now time.Time) (saveGrant, error) {
	g.mu.Lock()
	defer g.mu.Unlock()
	key := grantTokenKey(token)
	item, ok := g.m[key]
	if !ok {
		return saveGrant{}, errSaveGrantInvalid()
	}
	if !now.Before(item.expires) {
		delete(g.m, key)
		return saveGrant{}, errSaveGrantInvalid()
	}
	if !sameTextConst(item.owner, owner) || !sameTextConst(item.workspaceID, workspaceID) {
		return saveGrant{}, errSaveGrantInvalid()
	}
	if !item.verifyDirUnchanged() {
		delete(g.m, key)
		return saveGrant{}, errSaveGrantInvalid()
	}
	return item, nil
}

func (g *saveGrants) spend(token, owner, workspaceID string, now time.Time) (saveGrant, error) {
	g.mu.Lock()
	defer g.mu.Unlock()
	key := grantTokenKey(token)
	item, ok := g.m[key]
	if !ok {
		return saveGrant{}, errSaveGrantInvalid()
	}
	if !now.Before(item.expires) {
		delete(g.m, key)
		return saveGrant{}, errSaveGrantInvalid()
	}
	if !sameTextConst(item.owner, owner) || !sameTextConst(item.workspaceID, workspaceID) {
		return saveGrant{}, errSaveGrantInvalid()
	}
	delete(g.m, key)
	if !item.verifyDirUnchanged() {
		return saveGrant{}, errSaveGrantInvalid()
	}
	return item, nil
}

func (g *saveGrants) clear() {
	g.mu.Lock()
	defer g.mu.Unlock()
	clear(g.m)
}
