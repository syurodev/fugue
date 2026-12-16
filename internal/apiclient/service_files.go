package apiclient

import (
	"context"
	"errors"
	"path"
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// validateRequestPath enforces the collection layout rules for every request
// file operation without echoing file content.
func validateRequestPath(relPath string) error {
	cleaned := path.Clean(strings.TrimSpace(relPath))
	if cleaned == "." || cleaned == "" || cleaned != relPath {
		return errcode.New(errcode.APIClientInvalid, "request path must be a normalized path under .fugue/api/")
	}
	if !strings.HasPrefix(cleaned, APIRootDir+"/") {
		return errcode.New(errcode.APIClientInvalid, "request path must be under .fugue/api/")
	}
	if isEnvironmentsPath(cleaned) {
		return errcode.New(errcode.APIClientInvalid, "request path must not be under environments/")
	}
	base := path.Base(cleaned)
	if base == CollectionFileName || !strings.HasSuffix(base, RequestFileSuffix) || base == RequestFileSuffix {
		return errcode.New(errcode.APIClientInvalid, "request path must end with .request.yaml")
	}
	return nil
}

func isNotFoundErr(err error) bool {
	code := errcode.CodeOf(err)
	return code == errcode.WorkspaceFileNotFound || code == errcode.APIClientNotFound
}

// existingSideBodyName reads the current on-disk request (if any) to verify
// baseVersion before any side file write and capture its referenced side body
// file name for orphan cleanup.
func (s *Service) existingSideBodyName(ctx context.Context, workspaceID, rootName, relPath, baseVersion string) (string, error) {
	existing, err := s.files.ReadAPIFile(ctx, workspaceID, rootName, relPath)
	if err != nil {
		if isNotFoundErr(err) {
			if baseVersion != "" {
				return "", mapFileErr("save request", err)
			}
			return "", nil
		}
		return "", mapFileErr("save request", err)
	}
	if existing.Stamp.Version != baseVersion {
		return "", errcode.New(errcode.APIClientConflict, "save request: file changed on disk")
	}
	if prev, perr := ParseRequest([]byte(existing.Content)); perr == nil {
		if ht, ok := httpTargetOf(&prev); ok && ht.Body != nil {
			return ht.Body.BodyFile, nil
		}
	}
	return "", nil
}

// prepareRequestBody normalizes body storage: large bodies move to a side file
// (returned as sideName/sideText to write after the request YAML succeeds),
// while inline bodies clear any stale BodyFile reference.
func prepareRequestBody(req *Request, reqPath string) (sideName, sideText string) {
	ht, ok := httpTargetOf(req)
	if !ok || ht.Body == nil {
		return "", ""
	}
	if len(ht.Body.Text) > SideBodyThresholdBytes {
		sideName = sideBodyFileName(reqPath, ht.Body.Kind)
		sideText = ht.Body.Text
		bodyCopy := *ht.Body
		bodyCopy.BodyFile = sideName
		bodyCopy.Text = ""
		ht.Body = &bodyCopy
		req.Target = ht
		return sideName, sideText
	}
	if ht.Body.BodyFile != "" {
		bodyCopy := *ht.Body
		bodyCopy.BodyFile = ""
		ht.Body = &bodyCopy
		req.Target = ht
	}
	return "", ""
}

func (s *Service) writeSideBodyFile(ctx context.Context, workspaceID, rootName, reqPath, sideName, sideText string) error {
	sidePath := path.Join(path.Dir(reqPath), sideName)
	base := ""
	if existing, rerr := s.files.ReadAPIFile(ctx, workspaceID, rootName, sidePath); rerr == nil {
		base = existing.Stamp.Version
	}
	if _, werr := s.files.WriteAPIFile(ctx, workspaceID, rootName, sidePath, base, sideText); werr != nil {
		return mapFileErr("write side body file", werr)
	}
	return nil
}

func (s *Service) deleteSideBodyIfPresent(ctx context.Context, workspaceID, rootName, reqPath, sideName string) error {
	if sideName == "" {
		return nil
	}
	sidePath := path.Join(path.Dir(reqPath), sideName)
	if err := s.files.DeleteAPIFile(ctx, workspaceID, rootName, sidePath, ""); err != nil && !isNotFoundErr(err) {
		return mapFileErr("delete side body file", err)
	}
	return nil
}

// loadFolderChain loads collection.yaml files from .fugue/api down to dir.
func (s *Service) loadFolderChain(ctx context.Context, workspaceID, rootName, dir string) ([]Folder, error) {
	dirs := folderChainDirs(dir)
	var chain []Folder
	for i := len(dirs) - 1; i >= 0; i-- {
		colPath := path.Join(dirs[i], CollectionFileName)
		f, found, err := s.loadOneFolder(ctx, workspaceID, rootName, colPath)
		if err != nil {
			return nil, err
		}
		if found {
			chain = append(chain, f)
		}
	}
	return chain, nil
}

func folderChainDirs(dir string) []string {
	dir = path.Clean(dir)
	if dir != APIRootDir && !strings.HasPrefix(dir, APIRootDir+"/") {
		return nil
	}
	var dirs []string
	cur := dir
	for {
		dirs = append(dirs, cur)
		if cur == APIRootDir {
			break
		}
		parent := path.Dir(cur)
		if parent == cur || (!strings.HasPrefix(parent, APIRootDir+"/") && parent != APIRootDir) {
			break
		}
		cur = parent
	}
	return dirs
}

func (s *Service) loadOneFolder(ctx context.Context, workspaceID, rootName, colPath string) (Folder, bool, error) {
	read, err := s.files.ReadAPIFile(ctx, workspaceID, rootName, colPath)
	if err != nil {
		if isNotFoundErr(err) {
			return Folder{}, false, nil
		}
		mapped := mapFileErr("read "+colPath, err)
		code := errcode.CodeOf(mapped)
		return Folder{}, false, errcode.Wrap(code, "read "+colPath, mapped)
	}
	f, err := ParseFolder([]byte(read.Content))
	if err != nil {
		code := errcode.CodeOf(err)
		if code == "" || code == errcode.Internal {
			code = errcode.APIClientInvalid
		}
		return Folder{}, false, errcode.Wrap(code, "parse "+colPath, err)
	}
	return f, true, nil
}

func issueFromErr(rel string, err error) FileIssue {
	var pe *ParseError
	line := 0
	if errors.As(err, &pe) {
		line = pe.Line()
	}
	code := errcode.CodeOf(err)
	if code == "" || code == errcode.Internal {
		code = errcode.APIClientInvalid
	}
	_, msg := errcode.Expose(err)
	return FileIssue{Path: rel, Line: line, Code: code, Message: msg}
}

func mapFileErr(op string, err error) error {
	if err == nil {
		return nil
	}
	code := errcode.CodeOf(err)
	if code == errcode.WorkspaceFileChanged {
		return errcode.Wrap(errcode.APIClientConflict, op+": file changed on disk", err)
	}
	if code == errcode.WorkspaceFileNotFound {
		return errcode.Wrap(errcode.APIClientNotFound, op+": file not found", err)
	}
	if code == errcode.WorkspaceFileExists {
		return errcode.Wrap(errcode.APIClientConflict, op+": destination already exists", err)
	}
	if code == errcode.WorkspaceFileTooLarge {
		return errcode.Wrap(errcode.APIClientLimitExceeded, op+": file exceeds size limit", err)
	}
	return err
}
