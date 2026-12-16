package apiclient

import (
	"context"
	"path"
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

func isEnvironmentsPath(p string) bool {
	return p == EnvironmentsDir || strings.HasPrefix(p, EnvironmentsDir+"/")
}

// ListEnvironments reads .fugue/api/environments/*.yaml, isolating broken files.
func (s *Service) ListEnvironments(ctx context.Context, workspaceID, rootName string) (EnvironmentListing, error) {
	tree, err := s.files.ListAPITree(ctx, workspaceID, rootName, MaxRequestsPerCollection*3+256)
	if err != nil {
		return EnvironmentListing{}, mapFileErr("list API environments", err)
	}
	var out EnvironmentListing
	for _, iss := range tree.Issues {
		if !isEnvironmentsPath(iss.Path) {
			continue
		}
		out.BrokenFiles = append(out.BrokenFiles, FileIssue{
			Path:    iss.Path,
			Code:    errcode.APIClientInvalid,
			Message: iss.Reason,
		})
	}
	for _, rel := range tree.Files {
		if !isEnvironmentsPath(rel) || !strings.HasSuffix(rel, ".yaml") {
			continue
		}
		read, rerr := s.files.ReadAPIFile(ctx, workspaceID, rootName, rel)
		if rerr != nil {
			out.BrokenFiles = append(out.BrokenFiles, issueFromErr(rel, rerr))
			continue
		}
		env, perr := ParseEnvironment([]byte(read.Content))
		if perr != nil {
			out.BrokenFiles = append(out.BrokenFiles, issueFromErr(rel, perr))
			continue
		}
		name := strings.TrimSuffix(path.Base(rel), ".yaml")
		out.Environments = append(out.Environments, EnvironmentRecord{
			Path:        rel,
			Name:        name,
			Stamp:       read.Stamp,
			Environment: env,
		})
	}
	return out, nil
}

// SaveEnvironment validates and conditionally writes an environment YAML file.
func (s *Service) SaveEnvironment(ctx context.Context, workspaceID, rootName, fileName, baseVersion string, env *Environment) (EnvironmentRecord, error) {
	slug, err := cleanEnvFileName(fileName)
	if err != nil {
		return EnvironmentRecord{}, err
	}
	out := *env
	if out.Schema == 0 {
		out.Schema = CurrentSchemaVersion
	}
	if valErr := ValidateEnvironment(&out); valErr != nil {
		return EnvironmentRecord{}, valErr
	}
	data, err := MarshalEnvironment(&out)
	if err != nil {
		return EnvironmentRecord{}, err
	}
	rel := EnvironmentsDir + "/" + slug + ".yaml"
	stamp, err := s.files.WriteAPIFile(ctx, workspaceID, rootName, rel, baseVersion, string(data))
	if err != nil {
		return EnvironmentRecord{}, mapFileErr("save environment", err)
	}
	return EnvironmentRecord{Path: rel, Name: slug, Stamp: stamp, Environment: out}, nil
}

// DeleteEnvironment deletes an environment YAML file conditionally and clears
// the workspace's active environment when it names the deleted environment.
func (s *Service) DeleteEnvironment(ctx context.Context, workspaceID, rootName, fileName, baseVersion string) error {
	slug, err := cleanEnvFileName(fileName)
	if err != nil {
		return err
	}
	rel := EnvironmentsDir + "/" + slug + ".yaml"
	if err := s.files.DeleteAPIFile(ctx, workspaceID, rootName, rel, baseVersion); err != nil {
		return mapFileErr("delete environment", err)
	}
	return s.clearActiveEnvIfMatches(ctx, workspaceID, slug)
}

func (s *Service) clearActiveEnvIfMatches(ctx context.Context, workspaceID, deletedSlug string) error {
	if s.activeEnv == nil {
		return nil
	}
	active, err := s.activeEnv.GetActiveEnvironment(ctx, workspaceID)
	if err != nil {
		return errcode.Wrap(errcode.CodeOf(err), "get active environment", err)
	}
	if active == "" {
		return nil
	}
	if activeSlug, cerr := cleanEnvFileName(active); cerr == nil && activeSlug == deletedSlug {
		if err := s.activeEnv.ClearActiveEnvironmentIf(ctx, workspaceID, active); err != nil {
			return errcode.Wrap(errcode.CodeOf(err), "clear active environment", err)
		}
	}
	return nil
}

func cleanEnvFileName(name string) (string, error) {
	name = strings.TrimSuffix(strings.TrimSpace(name), ".yaml")
	if !isSafeSideFileName(name) || strings.HasPrefix(name, ".") {
		return "", errcode.New(errcode.APIClientInvalid, "environment name must be a plain file name")
	}
	return name, nil
}

// SetActiveEnvironment stores the active environment name in app state and
// clears cookies for the previous environment when it changes.
func (s *Service) SetActiveEnvironment(ctx context.Context, workspaceID, envName string) error {
	if s.activeEnv == nil {
		return errcode.New(errcode.Unavailable, "active environment store is unavailable")
	}
	if envName != "" {
		if _, err := cleanEnvFileName(envName); err != nil {
			return err
		}
	}
	prev, prevErr := s.activeEnv.GetActiveEnvironment(ctx, workspaceID)
	if err := s.activeEnv.SetActiveEnvironment(ctx, workspaceID, envName); err != nil {
		return errcode.Wrap(errcode.CodeOf(err), "set active environment", err)
	}
	if prevErr == nil && prev != envName {
		s.cookies.clear(workspaceID, prev)
	}
	return nil
}

// GetActiveEnvironment returns the active environment name from app state.
func (s *Service) GetActiveEnvironment(ctx context.Context, workspaceID string) (string, error) {
	if s.activeEnv == nil {
		return "", errcode.New(errcode.Unavailable, "active environment store is unavailable")
	}
	name, err := s.activeEnv.GetActiveEnvironment(ctx, workspaceID)
	if err != nil {
		return "", errcode.Wrap(errcode.CodeOf(err), "get active environment", err)
	}
	return name, nil
}
