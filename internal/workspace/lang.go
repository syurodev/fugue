package workspace

import (
	"bytes"
	"context"
	"io"
	"path/filepath"
	"slices"
	"strings"
	"unicode/utf8"
)

// What the language server layer (file editor §5.3, §5.4) asks of the
// workspace: the consent to run servers, the root a document belongs to, and
// the verdict on a location a server returned. A server's answer is untrusted
// data, so a location passes the same path rules as a read of that file.

// Values of the language_servers policy (FE-10).
const (
	LanguageServersAsk   = "ask"
	LanguageServersAllow = "allow"
	LanguageServersDeny  = "deny"
)

// LangDocument is a file inside a registered root, resolved for a language
// server: Abs is canonical (symlinks resolved), RootDir is the canonical root.
type LangDocument struct {
	RootName string
	RootDir  string
	Abs      string
}

// LangPlace is where a location a server returned lies. Inside is true for a
// file in a registered root, which then names the root and the root-relative
// path; a file outside every root has only the canonical absolute path and
// opens read-only.
type LangPlace struct {
	Inside   bool
	RootName string
	Path     string
	Abs      string
}

// LanguageConsent is the workspace's language_servers choice: ask, allow or
// deny. An unreadable configuration means ask, so nothing runs by accident.
func (s *Service) LanguageConsent(ctx context.Context, workspaceID string) (string, error) {
	cfg, _, err := s.GetEffectiveConfig(ctx, workspaceID, nil)
	if err != nil {
		return "", err
	}
	if cfg.Policy.LanguageServers == "" {
		return LanguageServersAsk, nil
	}
	return cfg.Policy.LanguageServers, nil
}

// SetLanguageConsent records the user's choice in the workspace configuration
// (policy.language_servers). It refuses while a configuration change awaits
// confirmation: the write would accept it unseen.
func (s *Service) SetLanguageConsent(ctx context.Context, workspaceID string, allowed bool) error {
	ws, err := s.GetWorkspace(ctx, workspaceID)
	if err != nil {
		return err
	}
	if ws.PendingPolicyConfirmation {
		return NewError(ErrConfigUnconfirmed, "confirm or reject the pending configuration change first")
	}
	value := LanguageServersDeny
	if allowed {
		value = LanguageServersAllow
	}
	_, err = s.PatchWorkspaceConfig(ctx, workspaceID, ws.ConfigHash, []ConfigPatch{
		{DottedKey: keyPolicyLanguageServers, Op: PatchOpSet, Value: value},
	})
	return err
}

// LangResolveDocument resolves a root-relative path for a language server with
// the rules of a read, and refuses what the block list protects.
func (s *Service) LangResolveDocument(ctx context.Context, workspaceID, rootName, path string) (*LangDocument, error) {
	ws, err := s.GetWorkspace(ctx, workspaceID)
	if err != nil {
		return nil, err
	}
	name, err := resolveTargetRootName(ws.Roots, rootName)
	if err != nil {
		return nil, err
	}
	rootDir, err := s.confinedRoot(ctx, workspaceID, name)
	if err != nil {
		return nil, err
	}
	target, err := s.resolveFile(ctx, workspaceID, name, path)
	if err != nil {
		return nil, err
	}
	if target.Protected {
		return nil, NewError(ErrPathDenied, "the path is protected")
	}
	return &LangDocument{RootName: name, RootDir: rootDir, Abs: target.Path}, nil
}

// ClassifyLocation judges a location a language server returned. The path must
// be absolute and free of parent references; symlinks are resolved first. A
// file in a registered root goes through resolveFile, the read path, and the
// block list (.git, credential directories, Fugue's own directories) refuses it
// there as well as outside the roots. A file outside every root is accepted
// only as a regular UTF-8 text file (file editor §5.4).
func (s *Service) ClassifyLocation(ctx context.Context, workspaceID, abs string) (*LangPlace, error) {
	if !filepath.IsAbs(abs) || strings.ContainsRune(abs, 0) || slices.Contains(strings.Split(filepath.ToSlash(abs), "/"), "..") {
		return nil, NewError(ErrPathDenied, "the location is not an absolute path")
	}
	resolved, err := filepath.EvalSymlinks(filepath.Clean(abs))
	if err != nil {
		return nil, NewError(ErrFileNotFound, "the location does not exist")
	}
	ws, err := s.GetWorkspace(ctx, workspaceID)
	if err != nil {
		return nil, err
	}
	for _, r := range ws.Roots {
		if IsRootMissing(r) {
			continue
		}
		rootDir, evalErr := filepath.EvalSymlinks(r.Path)
		if evalErr != nil || !withinDir(rootDir, resolved) {
			continue
		}
		return s.classifyInside(ctx, workspaceID, r.Name, rootDir, resolved)
	}
	return s.classifyOutside(resolved)
}

func (s *Service) classifyInside(ctx context.Context, workspaceID, rootName, rootDir, resolved string) (*LangPlace, error) {
	rel, err := filepath.Rel(rootDir, resolved)
	if err != nil {
		return nil, NewError(ErrPathOutsideRoot, "the location is outside the root")
	}
	target, err := s.resolveFile(ctx, workspaceID, rootName, rel)
	if err != nil {
		return nil, err
	}
	if target.Protected {
		return nil, NewError(ErrPathDenied, "the location is protected")
	}
	if err := checkLangText(target.Path); err != nil {
		return nil, err
	}
	return &LangPlace{Inside: true, RootName: rootName, Path: filepath.ToSlash(rel), Abs: target.Path}, nil
}

func (s *Service) classifyOutside(resolved string) (*LangPlace, error) {
	if err := s.denyOwnDirs(resolved); err != nil {
		return nil, err
	}
	if hasGitComponent(resolved) {
		return nil, NewError(ErrPathDenied, "the location is inside a .git directory")
	}
	for _, dir := range s.protectedDirs() {
		if withinDir(dir, resolved) {
			return nil, NewError(ErrPathDenied, "the location is in a protected directory")
		}
	}
	if err := checkLangText(resolved); err != nil {
		return nil, err
	}
	return &LangPlace{Abs: resolved}, nil
}

// checkLangText accepts a regular file whose head is UTF-8 text without NUL.
func checkLangText(path string) error {
	f, _, err := openRegular(path)
	if err != nil {
		return err
	}
	defer closeReadOnly(f)
	head, err := io.ReadAll(io.LimitReader(f, binarySniffBytes))
	if err != nil {
		return NewError(ErrFileNotFound, "the file could not be read")
	}
	if bytes.IndexByte(head, 0) >= 0 || !utf8.Valid(validUTF8Prefix(head)) {
		return NewError(ErrNotText, "the file is not UTF-8 text")
	}
	return nil
}
