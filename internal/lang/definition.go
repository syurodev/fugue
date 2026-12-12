package lang

import (
	"context"
	"encoding/json"
	"errors"
	"net/url"
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// Definition asks the language server of the file's language for the
// definition at a zero-based position. It answers only locations the
// workspace's path rules accept; the rest of what the server returned is
// dropped, so a server cannot make the app open a file the host would refuse.
func (m *Manager) Definition(ctx context.Context, ref DocRef, line, character int) ([]Location, error) {
	if line < 0 || character < 0 {
		return nil, errcode.New(errcode.InvalidArgument, "line and character must not be negative")
	}
	p, err := m.prepare(ctx, ref)
	if err != nil {
		return nil, err
	}
	timer := m.clk.NewTimer(RequestTimeout)
	defer timer.Stop()
	inst, err := m.acquire(ctx, p, timer.C())
	if err != nil {
		return nil, publicErr(err)
	}
	params := map[string]any{
		keyTextDocument: map[string]string{keyURI: fileURI(p.doc.Abs)},
		"position":      map[string]int{"line": line, "character": character},
	}
	raw, err := inst.cl.call(ctx, "textDocument/definition", params, timer.C())
	if err != nil {
		return m.definitionFailure(ctx, inst, err)
	}
	return m.locations(ctx, ref.WorkspaceID, raw), nil
}

// definitionFailure turns a server's error answer into "no definition" and
// leaves transport failures typed: a server that says it has nothing at the
// position is not a failed server.
func (m *Manager) definitionFailure(ctx context.Context, inst *instance, err error) ([]Location, error) {
	var rpc *rpcError
	if errors.As(err, &rpc) {
		m.log.DebugContext(ctx, "language server answered definition with an error", "server_id", inst.id, "lsp_code", rpc.Code)
		return []Location{}, nil
	}
	return nil, publicErr(err)
}

// rawLocation covers Location and LocationLink.
type rawLocation struct {
	URI                  string   `json:"uri"`
	Range                lspRange `json:"range"`
	TargetURI            string   `json:"targetUri"`
	TargetSelectionRange lspRange `json:"targetSelectionRange"`
}

type lspRange struct {
	Start lspPosition `json:"start"`
}

type lspPosition struct {
	Line      int `json:"line"`
	Character int `json:"character"`
}

func (r *rawLocation) target() (string, lspPosition) {
	if r.TargetURI != "" {
		return r.TargetURI, r.TargetSelectionRange.Start
	}
	return r.URI, r.Range.Start
}

// parseLocations reads a definition answer: null, one Location or an array of
// Location or LocationLink, cut to MaxLocations. An element that is not a
// location is skipped, not fatal to the rest.
func parseLocations(raw json.RawMessage) []rawLocation {
	trimmed := strings.TrimSpace(string(raw))
	if !strings.HasPrefix(trimmed, "[") {
		if loc, ok := parseLocation(raw); ok {
			return []rawLocation{loc}
		}
		return nil
	}
	var items []json.RawMessage
	if json.Unmarshal(raw, &items) != nil {
		return nil
	}
	out := make([]rawLocation, 0, min(len(items), MaxLocations))
	for _, item := range items[:min(len(items), MaxLocations)] {
		if loc, ok := parseLocation(item); ok {
			out = append(out, loc)
		}
	}
	return out
}

func parseLocation(raw json.RawMessage) (rawLocation, bool) {
	var loc rawLocation
	if json.Unmarshal(raw, &loc) != nil {
		return rawLocation{}, false
	}
	return loc, true
}

// locations filters an untrusted answer through the workspace's path rules.
func (m *Manager) locations(ctx context.Context, workspaceID string, raw json.RawMessage) []Location {
	out := []Location{}
	seen := map[Location]struct{}{}
	for _, r := range parseLocations(raw) {
		uri, pos := r.target()
		path, ok := uriPath(uri)
		if !ok || pos.Line < 0 || pos.Character < 0 {
			continue
		}
		place, err := m.ws.ClassifyLocation(ctx, workspaceID, path)
		if err != nil {
			m.log.DebugContext(ctx, "location refused", "error_code", string(errcode.CodeOf(err)))
			continue
		}
		loc := Location{Inside: place.Inside, RootName: place.RootName, Path: place.Path, Abs: place.Abs, Line: pos.Line, Character: pos.Character}
		if _, dup := seen[loc]; !dup {
			seen[loc] = struct{}{}
			out = append(out, loc)
		}
	}
	return out
}

// uriPath returns the filesystem path of a file URI. Any other scheme, a
// remote host, or a path with a NUL is refused here, before the root rules.
func uriPath(raw string) (string, bool) {
	u, err := url.Parse(raw)
	if err != nil || u.Scheme != "file" || (u.Host != "" && u.Host != "localhost") {
		return "", false
	}
	if u.Path == "" || strings.ContainsRune(u.Path, 0) {
		return "", false
	}
	return u.Path, true
}

func fileURI(abs string) string {
	return (&url.URL{Scheme: "file", Path: abs}).String()
}

// initializeParams is the LSP initialize request. The client declares no
// capability beyond go to definition: no workspace edits, configuration,
// progress or dynamic registration, so a well-behaved server asks for none.
func initializeParams(rootDir string, pid int) map[string]any {
	return map[string]any{
		"processId":  pid,
		"clientInfo": map[string]string{"name": "fugue"},
		"rootUri":    fileURI(rootDir),
		"workspaceFolders": []map[string]string{
			{keyURI: fileURI(rootDir), "name": "root"},
		},
		"capabilities": map[string]any{
			keyTextDocument: map[string]any{
				"synchronization": map[string]any{"didSave": false, "dynamicRegistration": false},
				"definition":      map[string]any{"linkSupport": false, "dynamicRegistration": false},
			},
		},
	}
}
