package app

import (
	"encoding/json"
	"path"
	"path/filepath"
	"slices"
	"strings"

	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/workspace"
)

func cloneTranscriptItem(in *transcript.Item) transcript.Item {
	cp := *in
	switch c := cp.Content.(type) {
	case transcript.UserMessageContent:
		c.Attachments = slices.Clone(c.Attachments)
		cp.Content = c
	case transcript.CommandContent:
		c.Args = slices.Clone(c.Args)
		cp.Content = c
	case transcript.PlanContent:
		c.Steps = slices.Clone(c.Steps)
		cp.Content = c
	case transcript.TurnDiffContent:
		c.Files = slices.Clone(c.Files)
		cp.Content = c
	default:
		// All other content structs hold only value fields.
	}
	return cp
}

func selectSessionRoot(ws *workspace.Workspace, rootName, cwd string) (workspace.Root, bool) {
	if ws == nil || len(ws.Roots) == 0 {
		return workspace.Root{}, false
	}
	if rootName != "" {
		for _, r := range ws.Roots {
			if r.Name == rootName {
				return r, true
			}
		}
	}
	return matchRootByCwd(ws.Roots, cwd)
}

func matchRootByCwd(roots []workspace.Root, cwd string) (workspace.Root, bool) {
	if strings.TrimSpace(cwd) == "" {
		return workspace.Root{}, false
	}
	cleanCwd := filepath.Clean(cwd)
	var best workspace.Root
	bestLen := -1
	for _, r := range roots {
		cleanRoot := filepath.Clean(r.Path)
		rel, err := filepath.Rel(cleanRoot, cleanCwd)
		if err != nil || rel == ".." || strings.HasPrefix(rel, ".."+string(filepath.Separator)) {
			continue
		}
		if len(cleanRoot) > bestLen {
			best = r
			bestLen = len(cleanRoot)
		}
	}
	return best, bestLen >= 0
}

func matchMCPTool(rules []workspace.WorkitemsMCPToolConfig, toolName string) (workspace.WorkitemsMCPToolConfig, bool) {
	for _, r := range rules {
		if matched, err := path.Match(r.Match, toolName); err == nil && matched {
			return r, true
		}
	}
	return workspace.WorkitemsMCPToolConfig{}, false
}

func extractJSONStringField(rawInput, fieldName string) string {
	if strings.TrimSpace(rawInput) == "" || fieldName == "" {
		return ""
	}
	var obj map[string]any
	if json.Unmarshal([]byte(rawInput), &obj) != nil {
		return ""
	}
	v, ok := obj[fieldName]
	if !ok {
		return ""
	}
	s, ok := v.(string)
	if !ok {
		return ""
	}
	return strings.TrimSpace(s)
}
