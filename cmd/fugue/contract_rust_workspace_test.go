package main

import (
	"crypto/sha256"
	"encoding/hex"
	"os"
	"path/filepath"
	"strconv"

	"connectrpc.com/connect"
	"google.golang.org/protobuf/proto"
	"google.golang.org/protobuf/types/known/structpb"

	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	workspacev1 "github.com/syurodev/fugue/pkg/pb/fugue/workspace/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/workspace/v1/workspacev1connect"
)

// WorkspaceService over its lifecycle: the answers, the events of the
// workspaces topic, the refusals and the rows. No vault is unlocked: the
// keyring of the seeded case stays locked and both hosts serve every call.

const workspacesTopic = "workspaces"

func workspaceCases() []contractCase {
	return []contractCase{
		{name: "workspaces through their life with the vault locked", seed: seedKeyring, run: runWorkspaceLife, gaps: tooLargeGap()},
		{name: "the roots of a workspace", run: runWorkspaceRoots},
		{name: "a change made outside the host", run: runWorkspaceOutsideEdit, gaps: policyDiffGaps()},
		{name: "a change made outside the host and rejected", run: runWorkspaceReject, gaps: policyDiffGaps()[:1]},
		{name: "a confirmation of changes nobody was sent", run: runBlindConfirm, gaps: blindConfirmGaps()},
		{name: "the files of a root", run: runWorkspaceFiles, gaps: workspaceFileGaps()},
		{name: "workspace calls a client may not make", run: runWorkspaceRefused},
	}
}

// workspaceRun is one case on one host, with its client and its events.
type workspaceRun struct {
	h      *contractHost
	conn   *contractConn
	client workspacev1connect.WorkspaceServiceClient
	events *contractStream
}

func startWorkspaces(h *contractHost) *workspaceRun {
	h.t.Helper()
	h.values.workspaces = true
	conn := h.join(hostv1.ClientKind_CLIENT_KIND_APP)
	events := contractOpen(h, conn.host.Subscribe, &hostv1.SubscribeRequest{Topic: workspacesTopic})
	h.record("topic", events.next())
	return &workspaceRun{h: h, conn: conn, events: events, client: workspacev1connect.NewWorkspaceServiceClient(conn.hc, probeBaseURL)}
}

// created makes a workspace named w, which must work.
func (r *workspaceRun) created() *workspacev1.Workspace {
	r.h.t.Helper()
	res := contractCall(r.h, "create", r.client.CreateWorkspace, &workspacev1.CreateWorkspaceRequest{Name: "w"})
	r.h.record("created", r.events.next())
	if res == nil {
		r.h.t.Fatalf("the %s host did not create: %v", r.h.kind, r.h.seen[len(r.h.seen)-2].Value)
	}
	return res.GetWorkspace()
}

// pending reads a workspace with a change that waits. The changes are recorded
// on their own: the hosts write the two sides of one each their own way.
func (r *workspaceRun) pending(step, id string) *workspacev1.Workspace {
	r.h.t.Helper()
	res, err := r.client.GetWorkspace(r.h.context(), connect.NewRequest(&workspacev1.GetWorkspaceRequest{Id: id}))
	if err != nil {
		r.h.t.Fatalf("the %s host did not read: %v", r.h.kind, err)
	}
	workspace := res.Msg.GetWorkspace()
	changes := make([]any, 0, len(workspace.GetPolicyDiff()))
	for _, change := range workspace.GetPolicyDiff() {
		changes = append(changes, messageJSON(r.h.t, change))
	}
	r.h.record(stepChangesOf+step, changes)
	rest, ok := proto.Clone(workspace).(*workspacev1.Workspace)
	if !ok {
		r.h.t.Fatalf("clone %T", workspace)
	}
	rest.PolicyDiff = nil
	r.h.record(step, answer(r.h.t, rest))
	return workspace
}

// sharedDir is an empty directory with the same path for both hosts, so that
// what names it compares as it is. The hosts of one case run one after the other.
func (h *contractHost) sharedDir(name string) string {
	h.t.Helper()
	base, err := filepath.EvalSymlinks(os.TempDir())
	if err != nil {
		h.t.Fatalf("resolve the temporary directory: %v", err)
	}
	dir := filepath.Join(base, "fg-contract-"+strconv.Itoa(os.Getpid())+"-"+name)
	if err = os.RemoveAll(dir); err != nil {
		h.t.Fatalf("empty %s: %v", dir, err)
	}
	if err = os.Mkdir(dir, 0o700); err != nil {
		h.t.Fatalf("make %s: %v", dir, err)
	}
	h.t.Cleanup(func() {
		if removeErr := os.RemoveAll(dir); removeErr != nil {
			h.t.Errorf("remove %s: %v", dir, removeErr)
		}
	})
	return dir
}

func (h *contractHost) writeFile(path, content string) {
	h.t.Helper()
	if err := os.WriteFile(path, []byte(content), 0o600); err != nil { // #nosec G703 -- a path the case made
		h.t.Fatalf("write %s: %v", path, err)
	}
}

func (h *contractHost) configPath(id string) string {
	return filepath.Join(h.scratch.fugueHome(), "workspaces", id, "fugue.toml")
}

// editConfig appends to the fugue.toml of a workspace, as an editor outside Fugue would.
func (h *contractHost) editConfig(id, more string) {
	h.t.Helper()
	path := h.configPath(id)
	raw, err := os.ReadFile(path) // #nosec G304 -- a path of the scratch data directory
	if err != nil {
		h.t.Fatalf("read the config: %v", err)
	}
	h.writeFile(path, string(raw)+"\n"+more+"\n")
}

// fileHash is the version of a file, as both hosts name it.
func (h *contractHost) fileHash(path string) string {
	h.t.Helper()
	raw, err := os.ReadFile(path) // #nosec G304 -- a path the case made
	if err != nil {
		h.t.Fatalf("read %s: %v", path, err)
	}
	sum := sha256.Sum256(raw)
	return hex.EncodeToString(sum[:])
}

func setPatch(key string, value *structpb.Value) *workspacev1.ConfigPatch {
	return &workspacev1.ConfigPatch{DottedKey: key, Op: workspacev1.ConfigPatchOp_CONFIG_PATCH_OP_SET, Value: value}
}

func runWorkspaceLife(h *contractHost) {
	r := startWorkspaces(h)
	contractCall(h, "list none", r.client.ListWorkspaces, &workspacev1.ListWorkspacesRequest{})
	contractCall(h, "create with no name", r.client.CreateWorkspace, &workspacev1.CreateWorkspaceRequest{})
	w := r.created()
	contractCall(h, "list", r.client.ListWorkspaces, &workspacev1.ListWorkspacesRequest{})
	contractCall(h, "get", r.client.GetWorkspace, &workspacev1.GetWorkspaceRequest{Id: w.GetId()})
	contractCall(h, "get an unknown one", r.client.GetWorkspace, &workspacev1.GetWorkspaceRequest{Id: "missing"})
	contractCall(h, "effective", r.client.GetEffectiveConfig, &workspacev1.GetEffectiveConfigRequest{Id: w.GetId()})
	validate(r)
	patched := patch(r, w)
	stale := &workspacev1.UpdateWorkspaceConfigRequest{Id: w.GetId(), RawToml: []byte("name = \"x\"\n"), ExpectedHash: w.GetConfigHash()}
	contractCall(h, "update over an old version", r.client.UpdateWorkspaceConfig, stale)
	invalid := &workspacev1.UpdateWorkspaceConfigRequest{Id: w.GetId(), RawToml: []byte("name = 1\n"), ExpectedHash: patched}
	contractCall(h, "update with a wrong file", r.client.UpdateWorkspaceConfig, invalid)
	large := &workspacev1.UpdateWorkspaceConfigRequest{Id: w.GetId(), RawToml: make([]byte, 256*1024+1), ExpectedHash: patched}
	contractCall(h, stepTooLarge, r.client.UpdateWorkspaceConfig, large)
	renamed := &workspacev1.UpdateWorkspaceConfigRequest{Id: w.GetId(), RawToml: []byte("name = \"renamed\"\n"), ExpectedHash: patched}
	updated := contractCall(h, "update", r.client.UpdateWorkspaceConfig, renamed)
	h.record("updated", r.events.next())
	hash := updated.GetWorkspace().GetConfigHash()
	const newName = "renamed"
	contractCall(h, "delete by a wrong name", r.client.DeleteWorkspace,
		&workspacev1.DeleteWorkspaceRequest{Id: w.GetId(), ExpectedHash: hash, ConfirmName: "w"})
	contractCall(h, "delete", r.client.DeleteWorkspace,
		&workspacev1.DeleteWorkspaceRequest{Id: w.GetId(), ExpectedHash: hash, ConfirmName: newName})
	h.record("deleted", r.events.next())
	contractCall(h, "get the deleted one", r.client.GetWorkspace, &workspacev1.GetWorkspaceRequest{Id: w.GetId()})
	contractCall(h, "delete the deleted one", r.client.DeleteWorkspace,
		&workspacev1.DeleteWorkspaceRequest{Id: w.GetId(), ExpectedHash: hash, ConfirmName: newName})
	contractCall(h, "delete an unknown one", r.client.DeleteWorkspace,
		&workspacev1.DeleteWorkspaceRequest{Id: "0198f000-0000-7000-8000-000000000000", ExpectedHash: hash, ConfirmName: newName})
}

func validate(r *workspaceRun) {
	r.h.t.Helper()
	for _, tc := range []struct{ step, raw string }{
		{"validate", "name = \"a\"\n"},
		{"validate a syntax error", "name = \n"},
		{"validate an unknown key", "name = \"a\"\nnope = 1\n"},
		{"validate a wrong type", "[profiles.p]\nvendor = 1\n"},
		{"validate an unknown value", "[policy]\napproval_mode = \"maybe\"\n"},
	} {
		contractCall(r.h, tc.step, r.client.ValidateConfig, &workspacev1.ValidateConfigRequest{RawToml: []byte(tc.raw)})
	}
}

// patch sets one key, and returns the hash of the configuration it left.
func patch(r *workspaceRun, w *workspacev1.Workspace) string {
	r.h.t.Helper()
	request := func(command, mode string) *workspacev1.PatchWorkspaceConfigRequest {
		return &workspacev1.PatchWorkspaceConfigRequest{
			CommandId: command, WorkspaceId: w.GetId(), ExpectedHash: w.GetConfigHash(),
			Patches: []*workspacev1.ConfigPatch{setPatch("policy.approval_mode", structpb.NewStringValue(mode))},
		}
	}
	client := r.client.PatchWorkspaceConfig
	contractCall(r.h, "patch with no command", client, request("", "ask"))
	contractCall(r.h, "patch with nothing", client, &workspacev1.PatchWorkspaceConfigRequest{CommandId: "c0", WorkspaceId: w.GetId()})
	first := contractCall(r.h, "patch", client, request("c1", "ask"))
	r.h.record("patched", r.events.next())
	contractCall(r.h, "the same patch again", client, request("c1", "ask"))
	contractCall(r.h, "the command for another patch", client, request("c1", "auto"))
	contractCall(r.h, "patch over an old version", client, request("c2", "auto"))
	wrong := request("c3", "ask")
	wrong.ExpectedHash = first.GetWorkspace().GetConfigHash()
	wrong.Patches = []*workspacev1.ConfigPatch{setPatch("policy.approval_mode", structpb.NewNumberValue(1))}
	contractCall(r.h, "patch with a wrong value", client, wrong)
	return first.GetWorkspace().GetConfigHash()
}

func runWorkspaceRoots(h *contractHost) {
	r := startWorkspaces(h)
	dir := h.sharedDir("roots")
	repo, other := filepath.Join(dir, "repo"), filepath.Join(dir, "other")
	for _, path := range []string{repo, other} {
		if err := os.Mkdir(path, 0o700); err != nil {
			h.t.Fatalf("mkdir: %v", err)
		}
	}
	w := r.created()
	hash := w.GetConfigHash()
	add := func(step, name, path, access string) *workspacev1.AddRootResponse {
		return contractCall(h, step, r.client.AddRoot,
			&workspacev1.AddRootRequest{Id: w.GetId(), Name: name, Path: path, Access: access, ExpectedHash: hash})
	}
	add("add a missing directory", "x", filepath.Join(dir, "nowhere"), "rw")
	add("add with a wrong access", "x", repo, "all")
	added := add("add", rootRepo, repo, "rw")
	h.record("added", r.events.next())
	hash = added.GetWorkspace().GetConfigHash()
	add("add a name twice", rootRepo, other, "rw")
	updated := contractCall(h, "rename a root", r.client.UpdateRoot, &workspacev1.UpdateRootRequest{
		Id: w.GetId(), Name: rootRepo, NewName: "code", Access: "ro", ExpectedHash: hash,
	})
	h.record("root updated", r.events.next())
	hash = updated.GetWorkspace().GetConfigHash()
	contractCall(h, "remove an unknown root", r.client.RemoveRoot,
		&workspacev1.RemoveRootRequest{Id: w.GetId(), Name: rootRepo, ExpectedHash: hash})
	if err := os.Remove(repo); err != nil {
		h.t.Fatalf("remove the root: %v", err)
	}
	contractCall(h, "get with a root gone", r.client.GetWorkspace, &workspacev1.GetWorkspaceRequest{Id: w.GetId()})
	contractCall(h, "list with a root gone", r.client.ListWorkspaces, &workspacev1.ListWorkspacesRequest{})
	contractCall(h, "remove", r.client.RemoveRoot, &workspacev1.RemoveRootRequest{Id: w.GetId(), Name: "code", ExpectedHash: hash})
}

func runWorkspaceOutsideEdit(h *contractHost) {
	r := startWorkspaces(h)
	w := r.created()
	h.editConfig(w.GetId(), "[policy]\nshell_allow = [\"make *\"]")
	pending := r.pending(stepWaiting, w.GetId())
	h.record("pending", r.events.next())
	contractCall(h, "confirm another version", r.client.ConfirmWorkspaceConfig,
		&workspacev1.ConfirmWorkspaceConfigRequest{Id: w.GetId(), ExpectedHash: w.GetConfigHash()})
	h.editConfig(w.GetId(), "shell_ask = [\"rm *\"]")
	contractCall(h, "confirm what has changed since", r.client.ConfirmWorkspaceConfig,
		&workspacev1.ConfirmWorkspaceConfigRequest{Id: w.GetId(), ExpectedHash: pending.GetConfigHash()})
	pending = r.pending(stepNewer, w.GetId())
	h.record("pending again", r.events.next())
	contractCall(h, "confirm", r.client.ConfirmWorkspaceConfig,
		&workspacev1.ConfirmWorkspaceConfigRequest{Id: w.GetId(), ExpectedHash: pending.GetConfigHash()})
	h.record("confirmed", r.events.next())
	h.editConfig(w.GetId(), "shell_deny = [\"curl *\"]")
	contractCall(h, "get a wrong change", r.client.GetWorkspace, &workspacev1.GetWorkspaceRequest{Id: w.GetId()})
	contractCall(h, "confirm a wrong change", r.client.ConfirmWorkspaceConfig,
		&workspacev1.ConfirmWorkspaceConfigRequest{Id: w.GetId(), ExpectedHash: pending.GetConfigHash()})
}

// runWorkspaceReject takes back a change of the policy made outside the host.
func runWorkspaceReject(h *contractHost) {
	r := startWorkspaces(h)
	w := r.created()
	h.editConfig(w.GetId(), "[policy]\nshell_allow = [\"make *\"]")
	pending := r.pending(stepWaiting, w.GetId())
	h.record("pending", r.events.next())
	contractCall(h, "reject another version", r.client.RejectWorkspaceConfig,
		&workspacev1.RejectWorkspaceConfigRequest{Id: w.GetId(), ExpectedHash: w.GetConfigHash()})
	h.served(contractCall(h, "reject", r.client.RejectWorkspaceConfig,
		&workspacev1.RejectWorkspaceConfigRequest{Id: w.GetId(), ExpectedHash: pending.GetConfigHash()}) == nil)
	h.record("rejected", r.events.next())
	contractCall(h, "get after the rejection", r.client.GetWorkspace, &workspacev1.GetWorkspaceRequest{Id: w.GetId()})
}

// runBlindConfirm confirms a change of the policy that no answer showed this
// connection. The Go host works the changes out again while it confirms; this
// one refuses.
func runBlindConfirm(h *contractHost) {
	r := startWorkspaces(h)
	w := r.created()
	h.editConfig(w.GetId(), "[policy]\nshell_allow = [\"make *\"]")
	// The hash the edit left, learnt without being sent the changes.
	effective := contractCall(h, "effective", r.client.GetEffectiveConfig, &workspacev1.GetEffectiveConfigRequest{Id: w.GetId()})
	if effective == nil {
		h.t.Fatalf("the %s host gave no effective config", h.kind)
	}
	hash := h.fileHash(h.configPath(w.GetId()))
	contractCall(h, stepBlindConfirm, r.client.ConfirmWorkspaceConfig,
		&workspacev1.ConfirmWorkspaceConfigRequest{Id: w.GetId(), ExpectedHash: hash})
	// Deleted on both, so that both leave the same rows.
	contractCall(h, "delete", r.client.DeleteWorkspace,
		&workspacev1.DeleteWorkspaceRequest{Id: w.GetId(), ExpectedHash: hash, ConfirmName: "w"})
}

func runWorkspaceRefused(h *contractHost) {
	h.values.workspaces = true
	unhelloed := workspacev1connect.NewWorkspaceServiceClient(h.connect().hc, probeBaseURL)
	contractCall(h, "list before hello", unhelloed.ListWorkspaces, &workspacev1.ListWorkspacesRequest{})
	cli := h.join(hostv1.ClientKind_CLIENT_KIND_CLI)
	client := workspacev1connect.NewWorkspaceServiceClient(cli.hc, probeBaseURL)
	contractCall(h, "list", client.ListWorkspaces, &workspacev1.ListWorkspacesRequest{})
	contractCall(h, "read a file", client.ReadWorkspaceFile, &workspacev1.ReadWorkspaceFileRequest{WorkspaceId: "w"})
	contractCall(h, "set open files", client.SetOpenFiles, &workspacev1.SetOpenFilesRequest{WindowId: "w1"})
	contractCall(h, "list a directory", client.ListWorkspaceDir, &workspacev1.ListWorkspaceDirRequest{WorkspaceId: "w"})
	contractCall(h, "read an image", client.ReadLocalImage, &workspacev1.ReadLocalImageRequest{WorkspaceId: "w"})
	contractCall(h, "read a local file", client.ReadLocalFile, &workspacev1.ReadLocalFileRequest{WorkspaceId: "w", Path: "/etc/hostname"})
	contractCall(h, "write a file", client.WriteWorkspaceFile,
		&workspacev1.WriteWorkspaceFileRequest{CommandId: "c", WorkspaceId: "w", Path: "a", BaseVersion: "0"})
	contractCall(h, "find files", client.FindWorkspaceFiles, &workspacev1.FindWorkspaceFilesRequest{WorkspaceId: "w"})
	contractCall(h, "read a baseline", client.ReadTurnBaseline,
		&workspacev1.ReadTurnBaselineRequest{WorkspaceId: "w", SessionId: "s", Path: "a"})
	contractCall(h, "patch", client.PatchWorkspaceConfig, &workspacev1.PatchWorkspaceConfigRequest{CommandId: "c"})
	stream := contractOpen(h, cli.host.Subscribe, &hostv1.SubscribeRequest{Topic: "workspace_files"})
	h.record("subscribe to the open files", stream.next())
	stream.cancel()
}
