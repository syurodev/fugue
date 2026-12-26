package main

import (
	"bytes"
	"image"
	"image/png"
	"os"
	"path/filepath"

	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	workspacev1 "github.com/syurodev/fugue/pkg/pb/fugue/workspace/v1"
)

// The file calls of WorkspaceService and the workspace_files topic.

const (
	rootRepo         = "repo"
	fileA            = "a.txt"
	dirSub           = "sub"
	stepBlindConfirm = "confirm changes never sent"
	stepBaseline     = "turn baseline"
	stepCreateFile   = "create a file"
	stepTooLarge     = "update with a file that is too large"
	stepChangesOf    = "the changes of "
	stepWaiting      = "get while a change waits"
	stepNewer        = "get the newer change"
)

// seedFiles fills a root with what the file calls meet.
func seedFiles(h *contractHost) string {
	h.t.Helper()
	dir := h.sharedDir("files")
	repo, outside := filepath.Join(dir, rootRepo), filepath.Join(dir, "outside")
	for _, path := range []string{repo, filepath.Join(repo, dirSub), outside} {
		if err := os.Mkdir(path, 0o700); err != nil {
			h.t.Fatalf("mkdir: %v", err)
		}
	}
	var picture bytes.Buffer
	if err := png.Encode(&picture, image.NewGray(image.Rect(0, 0, 2, 3))); err != nil {
		h.t.Fatalf("encode a picture: %v", err)
	}
	for name, content := range map[string]string{
		fileA: "one\r\ntwo\r\n", "sub/b.go": "package sub\n", "bin": "\x00\x01", "p.png": picture.String(),
		"../outside/secret": "outside\n",
	} {
		h.writeFile(filepath.Join(repo, name), content)
	}
	if err := os.Symlink(outside, filepath.Join(repo, "out")); err != nil {
		h.t.Fatalf("link: %v", err)
	}
	return repo
}

func runWorkspaceFiles(h *contractHost) {
	r := startWorkspaces(h)
	repo := seedFiles(h)
	w := r.created()
	contractCall(h, "add", r.client.AddRoot, &workspacev1.AddRootRequest{
		Id: w.GetId(), Name: rootRepo, Path: repo, Access: "rw", ExpectedHash: w.GetConfigHash(),
	})
	readFiles(r, w.GetId())
	writeFiles(r, w.GetId(), repo)
	watchFiles(r, w.GetId(), repo)
}

func readFiles(r *workspaceRun, id string) {
	r.h.t.Helper()
	for _, path := range []string{"", dirSub, "nope", "../outside", "out"} {
		contractCall(r.h, "list "+path, r.client.ListWorkspaceDir,
			&workspacev1.ListWorkspaceDirRequest{WorkspaceId: id, RootName: rootRepo, Path: path})
	}
	for _, path := range []string{fileA, "bin", dirSub, "nope", "out/secret", "../outside/secret", "/etc/hostname"} {
		contractCall(r.h, "read "+path, r.client.ReadWorkspaceFile,
			&workspacev1.ReadWorkspaceFileRequest{WorkspaceId: id, RootName: rootRepo, Path: path})
		contractCall(r.h, "read local "+path, r.client.ReadLocalFile,
			&workspacev1.ReadLocalFileRequest{WorkspaceId: id, RootName: rootRepo, Path: path})
	}
	// Any file of the machine may be read this way, but none of Fugue's own.
	contractCall(r.h, "read local of the database", r.client.ReadLocalFile, &workspacev1.ReadLocalFileRequest{
		WorkspaceId: id, RootName: rootRepo, Path: filepath.Join(r.h.dataDir, "fugue.db"),
	})
	lines := &workspacev1.ReadWorkspaceFileRequest{WorkspaceId: id, RootName: rootRepo, Path: fileA, StartLine: 2, EndLine: 2}
	contractCall(r.h, "read one line", r.client.ReadWorkspaceFile, lines)
	lines.StartLine = -1
	contractCall(r.h, "read before the start", r.client.ReadWorkspaceFile, lines)
	contractCall(r.h, "read of an unknown root", r.client.ReadWorkspaceFile,
		&workspacev1.ReadWorkspaceFileRequest{WorkspaceId: id, RootName: "x", Path: fileA})
	for _, path := range []string{"p.png", fileA} {
		contractCall(r.h, "image "+path, r.client.ReadLocalImage,
			&workspacev1.ReadLocalImageRequest{WorkspaceId: id, RootName: rootRepo, Path: path})
	}
	for _, query := range []string{"", "b", "secret"} {
		contractCall(r.h, "find "+query, r.client.FindWorkspaceFiles,
			&workspacev1.FindWorkspaceFilesRequest{WorkspaceId: id, Query: query, Limit: 10})
	}
	contractCall(r.h, "find with a wrong limit", r.client.FindWorkspaceFiles,
		&workspacev1.FindWorkspaceFilesRequest{WorkspaceId: id, Limit: -1})
	contractCall(r.h, stepBaseline, r.client.ReadTurnBaseline,
		&workspacev1.ReadTurnBaselineRequest{SessionId: "s", WorkspaceId: id, RootName: rootRepo, Path: fileA})
	contractCall(r.h, "turn baseline of no session", r.client.ReadTurnBaseline,
		&workspacev1.ReadTurnBaselineRequest{WorkspaceId: id, RootName: rootRepo, Path: fileA})
}

func writeFiles(r *workspaceRun, id, repo string) {
	r.h.t.Helper()
	old := r.h.fileHash(filepath.Join(repo, fileA))
	write := func(step, command, path, base, content string) {
		contractCall(r.h, step, r.client.WriteWorkspaceFile, &workspacev1.WriteWorkspaceFileRequest{
			CommandId: command, WorkspaceId: id, RootName: rootRepo, Path: path, BaseVersion: base, Content: content,
		})
	}
	write("save with no command", "", fileA, old, "x\n")
	write("save", "s1", fileA, old, "uno\ndos\n")
	write("the same save again", "s1", fileA, old, "uno\ndos\n")
	write("the command for another save", "s1", fileA, old, "other\n")
	write("save over an old version", "s2", fileA, old, "x\n")
	write("save out of the root", "s3", "out/secret", r.h.fileHash(filepath.Join(repo, "out", "secret")), "x\n")
	write("save a missing file", "s4", "nope", old, "x\n")
	contractCall(r.h, stepCreateFile, r.client.CreateWorkspaceFile,
		&workspacev1.CreateWorkspaceFileRequest{WorkspaceId: id, RootName: rootRepo, Path: fileA})
	contractCall(r.h, "read what was saved", r.client.ReadWorkspaceFile,
		&workspacev1.ReadWorkspaceFileRequest{WorkspaceId: id, RootName: rootRepo, Path: fileA})
}

func watchFiles(r *workspaceRun, id, repo string) {
	h := r.h
	h.t.Helper()
	changes := contractOpen(h, r.conn.host.Subscribe, &hostv1.SubscribeRequest{Topic: "workspace_files"})
	h.record("open files topic", changes.next())
	set := func(step, window string, paths ...string) {
		req := &workspacev1.SetOpenFilesRequest{WindowId: window}
		for _, path := range paths {
			req.Files = append(req.Files, &workspacev1.OpenFile{WorkspaceId: id, RootName: rootRepo, Path: path})
		}
		contractCall(h, step, r.client.SetOpenFiles, req)
	}
	set("open with no window", "")
	set("open outside the root", "w1", "../outside/secret")
	set("open", "w1", fileA, "./sub//b.go")
	h.writeFile(filepath.Join(repo, fileA), "changed\n")
	h.record("changed", changes.next())
	if err := os.Remove(filepath.Join(repo, dirSub, "b.go")); err != nil {
		h.t.Fatalf("remove: %v", err)
	}
	h.record("deleted", changes.next())
	set("close them", "w1")
}

// The differences the two hosts are meant to have.

// policyDiffGaps: this host quotes each item of a list, so that two items and
// one item with a space never read the same.
func policyDiffGaps() []contractGap {
	change := func(key, value string) string {
		return `{"key":"` + key + `","newValue":"` + value + `","oldValue":"[]"}`
	}
	ask, allow := "policy.shell_ask", "policy.shell_allow"
	return []contractGap{
		{
			step:     stepChangesOf + stepWaiting,
			goWant:   "[" + change(allow, `[make *]`) + "]",
			rustWant: "[" + change(allow, `[\"make *\"]`) + "]",
		},
		{
			step:     stepChangesOf + stepNewer,
			goWant:   "[" + change(ask, `[rm *]`) + "," + change(allow, `[make *]`) + "]",
			rustWant: "[" + change(ask, `[\"rm *\"]`) + "," + change(allow, `[\"make *\"]`) + "]",
		},
	}
}

// blindConfirmGaps: the Go host works out the changes again while it confirms.
func blindConfirmGaps() []contractGap {
	return []contractGap{{
		step: stepBlindConfirm,
		goWant: `{"message":{"workspace":{"configHash":"2a34a6b336e8f6a015e802fbec4c80289c8def35ffa15566eb42c5c0fd38da92",` +
			`"configRevision":"2","createdAt":"<time:1>","id":"<id:1>","name":"w","policyRevision":"2",` +
			`"rawToml":"bmFtZSA9ICd3JwoKW3BvbGljeV0Kc2hlbGxfYWxsb3cgPSBbIm1ha2UgKiJdCg=="}}}`,
		rustWant: `{"code":"failed_precondition","details":[{"message":{"code":"workspace.config_unconfirmed"},` +
			`"type":"fugue.host.v1.ErrorDetail"}],"message":"workspace configuration requires confirmation"}`,
	}}
}

// workspaceFileGaps: the query files of the database module are not ported.
func workspaceFileGaps() []contractGap {
	return []contractGap{{
		step: stepCreateFile,
		goWant: `{"code":"invalid_argument","details":[{"message":{"code":"workspace.create_invalid"},` +
			`"type":"fugue.host.v1.ErrorDetail"}],"message":"the file name, place or content is not allowed for a new query file"}`,
		rustWant: `{"code":"unimplemented","details":[],` +
			`"message":"method not found: fugue.workspace.v1.WorkspaceService/CreateWorkspaceFile"}`,
	}}
}

// tooLargeGap: the limit of a request is refused before the handler, in the
// words of the RPC layer.
func tooLargeGap() []contractGap {
	return []contractGap{{
		step: stepTooLarge, field: fieldMessage,
		goWant: `"the request exceeds the 256 KiB limit"`, rustWant: `"request body size exceeds limit 262149"`,
	}}
}
