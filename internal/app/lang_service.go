package app

import (
	"context"
	"errors"
	"fmt"

	"github.com/syurodev/fugue/internal/lang"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/process"
	"github.com/syurodev/fugue/internal/workspace"
)

// LangRequestMaxBytes is the read cap of the LangService: one synced buffer
// (1 MiB) plus framing.
const LangRequestMaxBytes = lang.MaxDocBytes + 64*1024

// LangServerSpec is one row of the table of known language servers; the host
// builds the table, and tests replace it through HostDeps.
type LangServerSpec = lang.Spec

// LangServerView is one row of ListLanguageServers.
type LangServerView struct {
	Language  string
	Server    string
	Installed bool
	State     string
	Consent   string
}

// LangLocationView is one definition the app may open: inside a root it names
// the root and the root-relative path; outside every root only the absolute
// path, to open read-only.
type LangLocationView struct {
	InsideRoot   bool
	RootName     string
	Path         string
	AbsolutePath string
	Line         int
	Character    int
}

// LangDocRef names a document of a workspace root.
type LangDocRef struct {
	WorkspaceID, RootName, Path string
}

// LangBackend is implemented by HostRuntime and accessed by the Host API.
type LangBackend interface {
	ListLanguageServers(ctx context.Context, principal, workspaceID string) ([]LangServerView, error)
	SetLanguageConsent(ctx context.Context, principal, workspaceID string, allowed bool) error
	SyncDocument(ctx context.Context, principal string, ref LangDocRef, version int64, content string, closed bool) error
	GoToDefinition(ctx context.Context, principal string, ref LangDocRef, line, character int) ([]LangLocationView, error)
}

// LangService serves go to definition (file editor §5.3). It owns the manager
// of language servers and adds the app-only gate and the error mapping.
type LangService struct {
	mgr *lang.Manager
}

func newLangService(deps *HostDeps, domain *workspace.Service, goTask func(name string, fn func(context.Context) error) *supervise.Task,
	probe *process.SystemdProbe,
) (*LangService, error) {
	procClock := deps.TestLangProcessClock
	if procClock == nil {
		procClock = deps.Clock
	}
	mgr, err := lang.New(&lang.Config{
		Workspaces: langWorkspaces{domain: domain}, Clock: deps.Clock, ProcessClock: procClock, Go: goTask,
		Env: deps.VendorHostEnv, XDGRuntimeDir: rawXDGRuntimeDir(deps.VendorHostEnv), Probe: probe, Servers: deps.TestLanguageServers,
	})
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "create the language server manager", err)
	}
	return &LangService{mgr: mgr}, nil
}

// Close stops every language server and refuses new ones; the host drain calls it.
func (s *LangService) Close() {
	if s != nil {
		s.mgr.Close()
	}
}

func authorizeLang(principal string) error {
	if !IsAppPrincipal(principal) {
		return errcode.New(errcode.PermissionDenied, "only the app client may use language servers")
	}
	return nil
}

// List serves ListLanguageServers.
func (s *LangService) List(ctx context.Context, principal, workspaceID string) ([]LangServerView, error) {
	if err := authorizeLang(principal); err != nil {
		return nil, err
	}
	infos, err := s.mgr.List(ctx, workspaceID)
	if err != nil {
		return nil, langError(err)
	}
	out := make([]LangServerView, 0, len(infos))
	for _, i := range infos {
		out = append(out, LangServerView{Language: i.Language, Server: i.Command, Installed: i.Installed, State: string(i.State), Consent: i.Consent})
	}
	return out, nil
}

// SetConsent serves SetLanguageConsent.
func (s *LangService) SetConsent(ctx context.Context, principal, workspaceID string, allowed bool) error {
	if err := authorizeLang(principal); err != nil {
		return err
	}
	return langError(s.mgr.SetConsent(ctx, workspaceID, allowed))
}

// Sync serves SyncDocument. The content is passed on and never logged.
func (s *LangService) Sync(ctx context.Context, principal string, ref LangDocRef, version int64, content string, closed bool) error {
	if err := authorizeLang(principal); err != nil {
		return err
	}
	return langError(s.mgr.Sync(ctx, lang.DocRef(ref), version, content, closed))
}

// Definition serves GoToDefinition.
func (s *LangService) Definition(ctx context.Context, principal string, ref LangDocRef, line, character int) ([]LangLocationView, error) {
	if err := authorizeLang(principal); err != nil {
		return nil, err
	}
	locs, err := s.mgr.Definition(ctx, lang.DocRef(ref), line, character)
	if err != nil {
		return nil, langError(err)
	}
	out := make([]LangLocationView, 0, len(locs))
	for _, l := range locs {
		out = append(out, LangLocationView{InsideRoot: l.Inside, RootName: l.RootName, Path: l.Path, AbsolutePath: l.Abs, Line: l.Line, Character: l.Character})
	}
	return out, nil
}

// langError maps a workspace domain error to its public code and leaves typed
// errors as they are.
func langError(err error) error {
	var domainErr *workspace.Error
	if errors.As(err, &domainErr) {
		return publicWorkspaceError(err)
	}
	return err
}

// langWorkspaces adapts the workspace domain to the port of the language
// server package: the consent, the path rules of a read and the verdict on a
// location a server returned.
type langWorkspaces struct{ domain *workspace.Service }

func (w langWorkspaces) LanguageConsent(ctx context.Context, workspaceID string) (string, error) {
	consent, err := w.domain.LanguageConsent(ctx, workspaceID)
	if err != nil {
		return "", fmt.Errorf("language consent: %w", err)
	}
	return consent, nil
}

func (w langWorkspaces) SetLanguageConsent(ctx context.Context, workspaceID string, allowed bool) error {
	if err := w.domain.SetLanguageConsent(ctx, workspaceID, allowed); err != nil {
		return fmt.Errorf("set language consent: %w", err)
	}
	return nil
}

func (w langWorkspaces) ResolveDocument(ctx context.Context, workspaceID, rootName, path string) (lang.Document, error) {
	doc, err := w.domain.LangResolveDocument(ctx, workspaceID, rootName, path)
	if err != nil {
		return lang.Document{}, fmt.Errorf("resolve document: %w", err)
	}
	return lang.Document{RootName: doc.RootName, RootDir: doc.RootDir, Abs: doc.Abs}, nil
}

func (w langWorkspaces) ClassifyLocation(ctx context.Context, workspaceID, abs string) (lang.Place, error) {
	place, err := w.domain.ClassifyLocation(ctx, workspaceID, abs)
	if err != nil {
		return lang.Place{}, fmt.Errorf("classify location: %w", err)
	}
	return lang.Place{Inside: place.Inside, RootName: place.RootName, Path: place.Path, Abs: place.Abs}, nil
}
