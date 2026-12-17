package apiclient

import (
	"context"
	"path"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// PreviewRequest resolves a request into the display view using the requested
// environment (or the workspace's active environment when envName is empty).
// Secret variables remain {{name}}; the vault is never accessed.
func (s *Service) PreviewRequest(ctx context.Context, workspaceID, rootName, relPath, envName string) (DisplayView, error) {
	rec, err := s.GetRequest(ctx, workspaceID, rootName, relPath)
	if err != nil {
		return DisplayView{}, err
	}
	folders, err := s.loadFolderChain(ctx, workspaceID, rootName, path.Dir(relPath))
	if err != nil {
		return DisplayView{}, err
	}
	fromActive := false
	if envName == "" && s.activeEnv != nil {
		active, aerr := s.activeEnv.GetActiveEnvironment(ctx, workspaceID)
		if aerr != nil {
			return DisplayView{}, errcode.Wrap(errcode.CodeOf(aerr), "get active environment", aerr)
		}
		envName = active
		fromActive = active != ""
	}
	var env *Environment
	if envName != "" {
		parsed, found, perr := s.loadPreviewEnvironment(ctx, workspaceID, rootName, envName, fromActive)
		if perr != nil {
			return DisplayView{}, perr
		}
		if found {
			env = &parsed
		}
	}
	return s.resolver.ResolveDisplay(&rec.Request, folders, env)
}

func (s *Service) loadPreviewEnvironment(ctx context.Context, workspaceID, rootName, envName string, fromActive bool) (Environment, bool, error) {
	slug, serr := cleanEnvFileName(envName)
	if serr != nil {
		return Environment{}, false, serr
	}
	read, rerr := s.files.ReadAPIFile(ctx, workspaceID, rootName, EnvironmentsDir+"/"+slug+".yaml")
	if rerr != nil {
		if fromActive && isNotFoundErr(rerr) {
			return Environment{}, false, nil
		}
		return Environment{}, false, mapFileErr("read environment", rerr)
	}
	parsed, perr := ParseEnvironment([]byte(read.Content))
	if perr != nil {
		return Environment{}, false, perr
	}
	return parsed, true, nil
}
