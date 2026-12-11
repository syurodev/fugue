package workspace

import (
	"context"
	"path/filepath"
)

// filesExclude is the workspace's merged files.exclude list. A workspace whose
// configuration cannot be merged has none: a broken fugue.toml must not hide
// the file tree.
func (s *Service) filesExclude(ctx context.Context, workspaceID string) []string {
	cfg, _, err := s.GetEffectiveConfig(ctx, workspaceID, nil)
	if err != nil {
		return nil
	}
	return cfg.Files.Exclude
}

// markIgnored sets Ignored on the entries of the directory target (an already
// confined, resolved path) from the root's ignore rules. A failure to resolve
// the root leaves the entries unmarked: the listing itself already succeeded.
func (s *Service) markIgnored(ctx context.Context, workspaceID, rootName, target string, entries []DirEntry) {
	rootAbs, err := s.confinedRoot(ctx, workspaceID, rootName)
	if err != nil {
		return
	}
	rel, err := filepath.Rel(rootAbs, target)
	if err != nil {
		return
	}
	dirRel := filepath.ToSlash(rel)
	stack, inIgnored := newIgnoreStack(rootAbs, s.filesExclude(ctx, workspaceID)).forDir(rootAbs, dirRel)
	for i := range entries {
		if inIgnored {
			entries[i].Ignored = true
			continue
		}
		child := entries[i].Name
		if dirRel != "." {
			child = dirRel + "/" + child
		}
		entries[i].Ignored = stack.ignored(child, entries[i].Kind == "dir")
	}
}
