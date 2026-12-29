package main

import (
	"context"
	"encoding/json"
	"errors"
	"maps"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/config"
	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/storage"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/vendorstore"
	"github.com/syurodev/fugue/internal/workspacememory"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	interactionv1 "github.com/syurodev/fugue/pkg/pb/fugue/interaction/v1"
	sessiontoolsv1 "github.com/syurodev/fugue/pkg/pb/fugue/sessiontools/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/sessiontools/v1/sessiontoolsv1connect"
	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
)

// The memory tools of a session (FUG-657): the scripted vendor attaches from
// inside its own session and calls them, on both hosts. A card is answered by
// the test as the app.

const (
	contractMemoryTools = "contract memory "
	memoryToolsAnswers  = "contract-memory-tools"
	memoryWriteTool     = "fugue_memory_write"
	memoryOverviewTool  = "fugue_memory_overview"
	memorySearchTool    = "fugue_memory_search"
	memoryGetTool       = "fugue_memory_get"
	// What fugue-hostd alone says of an update, which replaces in both hosts.
	memoryUpdateReplaces = " An update replaces the whole entry: a body, keywords or anchors you leave out are removed."
	goGrantLabel         = "Write workspace memory entries in this session"
	rustGrantLabel       = "Add, change and invalidate workspace memory entries in this session, verified ones included"
)

type toolCall struct {
	Name string
	Args string
}

func toolWrite(args string) toolCall { return toolCall{Name: memoryWriteTool, Args: args} }

func toolAdd(label string) toolCall {
	return toolWrite(`{"op":"add","kind":"note","label":"` + label + `","summary":"about ` + label + `","body":"the body of ` + label + `"}`)
}

const (
	scriptReads   = "reads"
	scriptAuto    = "auto"
	scriptFull    = "full"
	scriptPlan    = "plan"
	scriptAllowed = "allowed"
	scriptDenied  = "denied"
	scriptChange  = "change"
	scriptGrant   = "grant"
	scriptAfter   = "after"
)

// memoryReply ends the turn of a prompt. The id of the fake message comes from
// the length of its text and the store refuses a second item of one id, so
// each script replies in a length of its own.
func memoryReply(line string) string {
	_, rest, _ := strings.Cut(line, contractMemoryTools)
	name, _, _ := strings.Cut(rest, `"`)
	scripts := []string{scriptReads, scriptAuto, scriptFull, scriptPlan, scriptAllowed, scriptDenied, scriptChange, scriptGrant, scriptAfter}
	return "memory" + strings.Repeat("!", 1+slices.Index(scripts, name))
}

// The calls of each prompt. The reads of the first one list the tools and ask
// for the instructions too.
func memoryScript(name string) []toolCall {
	switch name {
	case scriptReads:
		return []toolCall{
			{Name: memoryOverviewTool},
			{Name: memorySearchTool, Args: `{"query":"vault"}`},
			{Name: memorySearchTool, Args: `{"query":"nothing like it"}`},
			{Name: memoryGetTool, Args: `{"id":"seed-1"}`},
			{Name: memoryGetTool, Args: `{"label":"socket path"}`},
			{Name: memoryGetTool, Args: `{"id":"none"}`},
			{Name: memoryGetTool, Args: `{}`},
			{Name: memoryOverviewTool, Args: `{"workspace_id":"contract-other-1"}`},
			{Name: "fugue_nope"},
			toolWrite(`{"op":"restore"}`),
			toolWrite(`not json`),
		}
	case scriptAuto:
		return []toolCall{
			toolAdd("by auto"),
			toolAdd("by auto"),
			toolWrite(`{"op":"update","id":"seed-2","revision":9,"kind":"note","label":"release checklist","summary":"stale"}`),
			toolWrite(`{"op":"add","kind":"note","label":"no summary"}`),
		}
	case scriptFull:
		return []toolCall{toolAdd("by full")}
	case scriptPlan:
		return []toolCall{toolAdd("by plan"), {Name: memorySearchTool, Args: `{"query":"about"}`}}
	case scriptAllowed:
		return []toolCall{toolAdd("allowed")}
	case scriptDenied:
		return []toolCall{toolAdd("denied")}
	case scriptChange:
		return []toolCall{toolWrite(`{"op":"invalidate","id":"seed-2","revision":1,"reason":"out of date"}`)}
	case scriptGrant:
		return []toolCall{toolAdd("granted"), toolAdd("under the grant")}
	case scriptAfter:
		return []toolCall{{Name: memoryOverviewTool}}
	}
	return nil
}

// playMemoryTools is the vendor's side: it appends what the host answered, one
// line for a prompt.
func playMemoryTools(line string) {
	_, rest, _ := strings.Cut(line, contractMemoryTools)
	name, _, _ := strings.Cut(rest, `"`)
	raw, err := json.Marshal(askMemory(name))
	if err != nil {
		os.Exit(exitFailure)
	}
	file, err := os.OpenFile(besideWorkspace(memoryToolsAnswers), os.O_APPEND|os.O_CREATE|os.O_WRONLY, 0o600) // #nosec G703 -- a fixed name
	if err != nil {
		os.Exit(exitFailure)
	}
	if _, err := file.Write(append(raw, '\n')); err != nil || file.Close() != nil {
		os.Exit(exitFailure)
	}
}

// askMemory attaches a connection of the vendor's own and makes the calls.
func askMemory(script string) []string {
	ctx, cancel := context.WithTimeout(context.Background(), testutil.HangTimeout)
	defer cancel()
	token, _ := config.ProcessEnv{}.Lookup(app.SessionTokenEnv)
	_, args, ok := fugueServerOf(os.Args)
	if !ok {
		return []string{"no bridge was handed over"}
	}
	hc := unixHTTP(args[len(args)-1])
	defer hc.CloseIdleConnections()
	tools := sessiontoolsv1connect.NewSessionToolServiceClient(hc, probeBaseURL)
	if _, err := tools.Attach(ctx, connect.NewRequest(&sessiontoolsv1.AttachRequest{SessionToken: token})); err != nil {
		return []string{"attach: " + refusedWith(err)}
	}
	var said []string
	if script == scriptReads {
		listed, err := tools.ListTools(ctx, connect.NewRequest(&sessiontoolsv1.ListToolsRequest{}))
		if err != nil {
			return []string{"list: " + refusedWith(err)}
		}
		for _, tool := range listed.Msg.GetTools() {
			// The Go host serves 26 more, which fugue-hostd does not yet.
			if !strings.HasPrefix(tool.GetName(), "fugue_memory_") {
				continue
			}
			description := strings.Replace(tool.GetDescription(), memoryUpdateReplaces, "", 1)
			said = append(said, "tool "+tool.GetName()+"\n"+description+"\n"+string(tool.GetInputSchema()))
		}
		told, err := tools.GetInstructions(ctx, connect.NewRequest(&sessiontoolsv1.GetInstructionsRequest{}))
		said = append(said, "instructions "+refusedWith(err)+"\n"+told.Msg.GetInstructions())
	}
	for _, call := range memoryScript(script) {
		res, err := tools.CallTool(ctx, connect.NewRequest(&sessiontoolsv1.CallToolRequest{Name: call.Name, Arguments: []byte(call.Args)}))
		if err != nil {
			said = append(said, call.Name+" "+refusedWith(err))
			continue
		}
		said = append(said, call.Name+" error="+strconv.FormatBool(res.Msg.GetIsError())+"\n"+res.Msg.GetText())
	}
	return said
}

func memoryToolCases() []contractCase {
	return []contractCase{{
		name: "the memory tools of a session", build: buildSessionBridge, seed: seedMemoryTools, run: runMemoryTools, stored: goView,
	}}
}

// seedMemoryTools is seedVendor with three entries in its workspace.
func seedMemoryTools(t *testing.T, dataDir string) {
	t.Helper()
	seedVendor(t, dataDir)
	db := openGoStore(t, dataDir)
	defer closeGoStore(t, db)
	store, err := workspacememory.NewStore(db.DB(), secretsClock(), ids.NewSequence("seed"), seedScanner{}, seedHasher{}, nil, workspacememory.Config{})
	if err != nil {
		t.Fatalf("NewStore: %v", err)
	}
	// Without the one that anchors a file.
	entries := seedEntries()
	entries[0].Anchors = nil
	for i := range entries {
		if _, err := store.Add(t.Context(), &entries[i]); err != nil {
			t.Fatalf("Add %q: %v", entries[i].Label, err)
		}
	}
}

var (
	envelopeNonce = regexp.MustCompile(`(⟪/?untrusted )[0-9a-f]{8}`)
	anyUUID       = regexp.MustCompile(`[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[0-9a-f]{4}-[0-9a-f]{12}`)
)

type memoryRig struct {
	*approvalRig
	// The ids of the entries the host made, in the order they were first shown.
	ids     map[string]string
	scripts int
}

// mode sets the approval mode of the session, which no RPC does, beside the
// running host: without the lock of the data directory.
func (r *memoryRig) mode(mode string) {
	r.h.t.Helper()
	if r.h.kind == probeRustHost {
		r.modeBesideLog(mode)
		return
	}
	ctx := r.h.context()
	db, err := storage.OpenDataDir(ctx, r.h.dataDir)
	if err != nil {
		r.h.t.Fatalf("open the database: %v", err)
	}
	store, err := vendorstore.New(ctx, db, nil, clock.NewFake(vendorTestTime()), nil)
	if err != nil {
		r.h.t.Fatalf("vendorstore.New: %v", err)
	}
	defer func() {
		if closeErr := errors.Join(store.Close(), db.Close()); closeErr != nil {
			r.h.t.Errorf("close the vendor store: %v", closeErr)
		}
	}()
	session, err := store.Snapshot(ctx, r.session)
	if err == nil {
		err = store.UpdatePolicy(ctx, r.session, session.PolicyRevision, mode)
	}
	if err != nil {
		r.h.t.Fatalf("set the mode: %v", err)
	}
}

// modeBesideLog does it through the storage_probe: fugue-hostd keeps a
// write-ahead log, which the Go store does not open beside it. It writes what
// vendorstore.UpdatePolicy writes.
func (r *memoryRig) modeBesideLog(mode string) {
	t := r.h.t
	t.Helper()
	probe := startProc(t, probeCommand(t, buildStorageProbe(t), r.h.dataDir, "mode", r.session, mode,
		vendorTestTime().UTC().Format(time.RFC3339Nano)))
	if err := probe.wait(t); err != nil {
		t.Fatalf("set the mode: %v: %s", err, probe.stderr.String())
	}
}

func (r *memoryRig) prompt(script string) {
	r.h.t.Helper()
	r.scripts++
	contractCall(r.h, script+" send", r.vendors.Send, &vendorsv1.SendRequest{
		CommandId: "memory-" + script, SessionId: r.session, Text: contractMemoryTools + script,
	})
}

// answer waits for the card of the vendor's write and answers it.
func (r *memoryRig) answer(step, outcome string) {
	h := r.h
	h.t.Helper()
	h.record(step+" card requested", r.topic.next())
	listed := contractCall(h, step+" card list", r.client.ListPending, &interactionv1.ListPendingRequest{})
	if len(listed.GetRequests()) != 1 {
		h.t.Fatalf("%s: the %s host lists %d requests", step, h.kind, len(listed.GetRequests()))
	}
	asked := listed.GetRequests()[0]
	// The Go host's card shows nothing of the write; fugue-hostd's shows all of it.
	shown := asked.GetDetail() + asked.GetCard().GetPreview().GetText()
	if (h.kind == probeRustHost) != strings.Contains(shown, `"op":`) || (h.kind == probeGoHost && shown != "") {
		h.t.Errorf("%s: the card of the %s host shows %q", step, h.kind, shown)
	}
	r.checkButtons(step, asked)
	status, err := r.conn.host.HostStatus(h.context(), connect.NewRequest(&hostv1.HostStatusRequest{}))
	if err != nil {
		h.t.Fatalf("status: %v", err)
	}
	contractCall(h, step+" answer", r.client.Answer,
		answerTo("memory-"+step, status.Msg.GetIncarnationId(), asked.GetRequestId(), outcome, ""))
	h.record(step+" resolved", r.topic.next())
}

// checkButtons: fugue-hostd says what the grant of a memory write reaches and
// keeps "Allow once" the loud button; the Go host does neither.
func (r *memoryRig) checkButtons(step string, asked *interactionv1.PendingRequest) {
	h := r.h
	h.t.Helper()
	label, once, session := goGrantLabel, "secondary", "primary"
	if h.kind == probeRustHost {
		label, once, session = rustGrantLabel, "primary", "bordered"
	}
	said := map[string]string{}
	for _, action := range asked.GetCard().GetActions() {
		said[action.GetId()] = action.GetEmphasis()
		if action.GetId() == "allow_session" && action.GetExplanation() != label {
			h.t.Errorf("%s: the %s host explains the grant as %q", step, h.kind, action.GetExplanation())
		}
	}
	if asked.GetGrantScopeLabel() != label || said["allow_once"] != once || said["allow_session"] != session {
		h.t.Errorf("%s: the %s host offers %q with %v", step, h.kind, asked.GetGrantScopeLabel(), said)
	}
}

// said records what the vendor was answered for the last prompt and waits for
// its turn to end.
func (r *memoryRig) said(script string) {
	h := r.h
	h.t.Helper()
	path := filepath.Join(filepath.Dir(h.dataDir), memoryToolsAnswers)
	var lines []string
	testutil.Poll(h.t, "the vendor to have called its tools", func() bool {
		h.bounded()
		raw, err := os.ReadFile(filepath.Clean(path))
		lines = strings.Split(strings.TrimSuffix(string(raw), "\n"), "\n")
		return err == nil && strings.HasSuffix(string(raw), "\n") && len(lines) >= r.scripts
	})
	var answers []string
	if err := json.Unmarshal([]byte(lines[r.scripts-1]), &answers); err != nil {
		h.t.Fatalf("what the vendor was answered: %v", err)
	}
	for i := range answers {
		answers[i] = envelopeNonce.ReplaceAllString(answers[i], "${1}<nonce>")
		answers[i] = anyUUID.ReplaceAllStringFunc(answers[i], func(id string) string {
			if _, seen := r.ids[id]; !seen {
				r.ids[id] = "<id " + strconv.Itoa(len(r.ids)+1) + ">"
			}
			return r.ids[id]
		})
	}
	h.record(script+" said", answers)
	h.awaitState(r.vendors, "ready")
}

func runMemoryTools(h *contractHost) {
	h.values.memory = true
	r := &memoryRig{approvalRig: newApprovalRig(h), ids: map[string]string{}}
	run := func(script string) {
		r.prompt(script)
		r.said(script)
	}
	carded := func(script, outcome string) {
		r.prompt(script)
		r.answer(script, outcome)
		r.said(script)
	}
	run(scriptReads)
	// A new session is in `auto`.
	run(scriptAuto)
	r.mode("full")
	run(scriptFull)
	r.mode("plan")
	run(scriptPlan)
	r.mode("ask")
	carded(scriptAllowed, "allowed_once")
	carded(scriptDenied, "denied")
	carded(scriptChange, "allowed_once")
	// The second write of this prompt asks nothing.
	carded(scriptGrant, "allowed_session")
	run(scriptAfter)
	contractCall(h, "nothing left", r.client.ListPending, &interactionv1.ListPendingRequest{})
	h.dropShownWrites()
}

// dropShownWrites takes what differs on fugue-hostd's cards out of what is
// compared; answer has checked each.
func (h *contractHost) dropShownWrites() {
	var walk func(any)
	walk = func(v any) {
		switch value := v.(type) {
		case map[string]any:
			dropDiffering(value)
			for _, inner := range value {
				walk(inner)
			}
		case []any:
			for _, inner := range value {
				walk(inner)
			}
		}
	}
	for i := range h.seen {
		if strings.Contains(h.seen[i].Step, " card ") {
			walk(h.seen[i].Value)
		}
	}
}

// dropDiffering takes out of one object of a card what only one host says so.
func dropDiffering(value map[string]any) {
	delete(value, "detail")
	delete(value, "preview")
	if id := value["id"]; id == "allow_once" || id == "allow_session" {
		delete(value, "emphasis")
		delete(value, "explanation")
	}
	maps.DeleteFunc(value, func(_ string, said any) bool { return said == goGrantLabel || said == rustGrantLabel })
}
