package main

import (
	"bytes"
	"encoding/base64"
	"encoding/json"
	"os"
	"path/filepath"
	"regexp"
	"strconv"
	"strings"
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	interactionv1 "github.com/syurodev/fugue/pkg/pb/fugue/interaction/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/interaction/v1/interactionv1connect"
	vaultv1 "github.com/syurodev/fugue/pkg/pb/fugue/vault/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/vault/v1/vaultv1connect"
	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1/vendorsv1connect"
)

// InteractionService (FUG-623): the scripted vendor asks for a permission or a
// question, the user answers, and what the vendor was told is compared. A
// Claude request has no deadline, so no case can let one expire.

const (
	// The vendor asks and ends its turn once it is answered.
	contractAsk      = "contract ask "
	contractQuestion = "contract question "
	// The vendor asks and keeps its turn open until it is interrupted. Its
	// request ids start with contractParked: an answer to one ends no turn,
	// whether it comes before or after the interrupt.
	contractPark   = "contract park "
	contractParked = "park-"
	// The request ids of the other asks start with it. An answer to any other
	// request belongs to another scripted vendor.
	contractAsked = "cli-"

	contractAnswersFile = "vendor-answers.jsonl"
)

// playContractAsk is the vendor's side. It keeps every answer it gets beside
// the work tree, not in it: a changed tree would be a turn diff.
func playContractAsk(line string, holding *bool) bool {
	id := func(marker string) string {
		_, rest, _ := strings.Cut(line, marker)
		word, _, _ := strings.Cut(rest, `"`)
		return word
	}
	ask := func(request, tool, input string, fields ...string) {
		emitFailureUXLine(`{"type":"control_request","request_id":"` + request + `","request":{"subtype":"can_use_tool",` +
			`"tool_name":"` + tool + `","tool_use_id":"toolu_` + request + `","input":` + input + `,` + strings.Join(fields, "") +
			`"permission_suggestions":[{"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"rm:*"}],` +
			`"behavior":"allow","destination":"projectSettings"}]}}`)
	}
	const command = `{"command":"rm -rf build"}`
	switch {
	case strings.Contains(line, `"request_id":"`+contractAsked), strings.Contains(line, `"request_id":"`+contractParked):
		keepContractAnswer(line)
		if !strings.Contains(line, `"request_id":"`+contractParked) {
			emitFailureUXLine(`{"type":"result","subtype":"success","is_error":false,"result":"asked",` +
				`"stop_reason":"end_turn","num_turns":1,"session_id":"3f2504e0-4f89-41d3-9a0c-0305e82c3301"}`)
		}
	case strings.Contains(line, contractAsk):
		ask(id(contractAsk), "Bash", command)
	case strings.Contains(line, contractPark):
		*holding = true
		ask(id(contractPark), "Bash", command)
	case strings.Contains(line, contractQuestion):
		ask(id(contractQuestion), "AskUserQuestion", `{"questions":[{"question":"Which color?","header":"Color",`+
			`"options":[{"label":"blue","description":"the sea"},{"label":"green","description":"the grass"}],"multiSelect":false}]}`,
			`"requires_user_interaction":true,`)
	default:
		return false
	}
	return true
}

// keepContractAnswer keeps the answer with its keys in one order.
func keepContractAnswer(line string) {
	var answer map[string]any
	if json.Unmarshal([]byte(line), &answer) != nil {
		os.Exit(exitFailure)
	}
	raw, err := json.Marshal(answer)
	if err != nil {
		os.Exit(exitFailure)
	}
	cwd, err := os.Getwd()
	if err != nil {
		os.Exit(exitFailure)
	}
	home, err := os.OpenRoot(filepath.Dir(cwd))
	if err != nil {
		os.Exit(exitFailure)
	}
	file, err := home.OpenFile(contractAnswersFile, os.O_APPEND|os.O_CREATE|os.O_WRONLY, 0o600)
	if err != nil {
		os.Exit(exitFailure)
	}
	if _, err := file.Write(append(raw, '\n')); err != nil || file.Close() != nil || home.Close() != nil {
		os.Exit(exitFailure)
	}
}

func approvalCases() []contractCase {
	return []contractCase{
		{name: "approvals and questions of a session", seed: seedVendor, run: runApprovals, stored: approvalsView},
		{name: "approvals that end unanswered", seed: seedVendor, run: runUnanswered, stored: approvalsView, gaps: forgottenGaps()},
		{name: "who may answer", seed: seedVendor, run: runWhoAnswers, gaps: whoAnswersGaps()},
	}
}

// The card of fugue-hostd names what a grant for the session gives, where the
// Go host shows one fixed sentence (ADR 0015).
func contractGrant(kind string) string {
	if kind == probeGoHost {
		return "Allow for this session, per the vendor's own suggestion"
	}
	return "This session: Bash(rm:*)"
}

// spellGrant writes the grant of each host one way in what the case showed, so
// that the rest of each card is still compared.
func (h *contractHost) spellGrant() {
	h.t.Helper()
	found := 0
	var walk func(any) any
	walk = func(v any) any {
		switch value := v.(type) {
		case map[string]any:
			for name, inner := range value {
				value[name] = walk(inner)
			}
		case []any:
			for i, inner := range value {
				value[i] = walk(inner)
			}
		case string:
			if value == contractGrant(h.kind) {
				found++
				return "<the session grant>"
			}
		}
		return v
	}
	for i := range h.seen {
		h.seen[i].Value = walk(h.seen[i].Value)
	}
	if found == 0 {
		h.t.Fatalf("the %s host never showed the session grant %q", h.kind, contractGrant(h.kind))
	}
}

// approvalRig is one app window with a session that can ask.
type approvalRig struct {
	h        *contractHost
	conn     *contractConn
	client   interactionv1connect.InteractionServiceClient
	vendors  vendorsv1connect.VendorServiceClient
	topic    *contractStream
	session  string
	sends    int
	answered int
}

func newApprovalRig(h *contractHost) *approvalRig {
	conn, vendors := h.vendorClient()
	h.unlock(conn)
	rig := &approvalRig{h: h, conn: conn, vendors: vendors, client: interactionv1connect.NewInteractionServiceClient(conn.hc, probeBaseURL)}
	started := contractCall(h, "start", vendors.StartSession, startOf("start-1", vendorsv1.Vendor_VENDOR_CLAUDE, contractWorkspace))
	rig.session = started.GetSession().GetSessionId()
	h.releaseInit(vendors)
	rig.topic = contractOpen(h, conn.host.Subscribe, &hostv1.SubscribeRequest{Topic: interactionTopic})
	h.record("topic snapshot", rig.topic.next())
	return rig
}

// say sends a prompt that makes the vendor ask, and returns what is listed once
// the topic told of it.
func (r *approvalRig) say(step, marker, request string) (*interactionv1.PendingRequest, string) {
	r.h.t.Helper()
	r.sends++
	contractCall(r.h, step+" send", r.vendors.Send, &vendorsv1.SendRequest{
		CommandId: "send-" + strconv.Itoa(r.sends), SessionId: r.session, Text: marker + request,
	})
	r.h.record(step+" requested", r.topic.next())
	listed := contractCall(r.h, step+" list", r.client.ListPending, &interactionv1.ListPendingRequest{})
	if len(listed.GetRequests()) != 1 {
		r.h.t.Fatalf("%s: the %s host lists %v", step, r.h.kind, r.h.seen[len(r.h.seen)-1].Value)
	}
	incarnation, err := r.conn.host.HostStatus(r.h.context(), connect.NewRequest(&hostv1.HostStatusRequest{}))
	if err != nil {
		r.h.t.Fatalf("status: %v", err)
	}
	// What the session says of itself while it waits.
	contractCall(r.h, step+" sessions", r.vendors.ListSessions, &vendorsv1.ListSessionsRequest{})
	return listed.GetRequests()[0], incarnation.Msg.GetIncarnationId()
}

// told waits until the vendor has one more answer and records it.
func (r *approvalRig) told(step string) {
	r.h.t.Helper()
	home, err := os.OpenRoot(filepath.Dir(r.h.dataDir))
	if err != nil {
		r.h.t.Fatalf("open the scratch home: %v", err)
	}
	defer func() {
		if closed := home.Close(); closed != nil {
			r.h.t.Errorf("close the scratch home: %v", closed)
		}
	}()
	r.answered++
	var lines [][]byte
	testutil.Poll(r.h.t, "the vendor to be answered", func() bool {
		r.h.bounded()
		raw, missing := home.ReadFile(contractAnswersFile)
		if missing != nil {
			return false
		}
		lines = bytes.Split(bytes.TrimSuffix(raw, []byte("\n")), []byte("\n"))
		return bytes.HasSuffix(raw, []byte("\n")) && len(lines) >= r.answered
	})
	value, err := decodeJSON(lines[r.answered-1])
	if err != nil {
		r.h.t.Fatalf("the answer the vendor got: %v", err)
	}
	r.h.record(step+" vendor got", value)
}

func answerTo(command, incarnation, request, outcome, option string) *interactionv1.AnswerRequest {
	answer := &interactionv1.AnswerRequest{CommandId: command, Incarnation: incarnation, RequestId: request, Outcome: outcome}
	if option != "" {
		answer.OptionId = &option
	}
	return answer
}

func runApprovals(h *contractHost) {
	r := newApprovalRig(h)
	answer := func(step string, msg *interactionv1.AnswerRequest) {
		contractCall(h, step+" answer", r.client.Answer, msg)
	}
	finish := func(step string) {
		h.record(step+" resolved", r.topic.next())
		r.told(step)
		h.awaitState(r.vendors, "ready")
	}

	asked, host := r.say("allow", contractAsk, "cli-allow")
	id := asked.GetRequestId()
	answer("an outcome that was not offered", answerTo("a-0", host, id, "allowed_once", ""))
	answer("an option that was not offered", answerTo("a-1", host, id, "answered", "allow_always"))
	answer("an answer of an earlier host", answerTo("a-2", "earlier", id, "answered", "allow"))
	answer("an answer to nothing", answerTo("a-3", host, "nothing", "answered", "allow"))
	allow := answerTo("a-4", host, id, "answered", "allow")
	// The session tree counts the request on its session, with the sequence of
	// the topic that told of it, and no longer once it is answered.
	contractCall(h, "tree while asked", r.vendors.ListSessionTree, treeOf(contractWorkspace))
	answer("allow", allow)
	finish("allow")
	contractCall(h, "tree after", r.vendors.ListSessionTree, treeOf(contractWorkspace))
	answer("allow retried", allow)
	answer("allow answered twice", answerTo("a-5", host, id, "denied", ""))

	asked, host = r.say("session grant", contractAsk, "cli-session")
	answer("session grant", answerTo("a-6", host, asked.GetRequestId(), "answered", "allow_session"))
	finish("session grant")

	asked, host = r.say("deny", contractAsk, "cli-deny")
	deny := answerTo("a-7", host, asked.GetRequestId(), "denied", "")
	note := "not this directory"
	deny.Text = &note
	answer("deny", deny)
	finish("deny")

	asked, host = r.say("question", contractQuestion, "cli-question")
	question := answerTo("a-8", host, asked.GetRequestId(), "answered", "")
	for _, q := range asked.GetQuestions() {
		question.Answers = append(question.Answers, &interactionv1.QuestionAnswer{QuestionId: q.GetQuestionId(), OptionIds: []string{"green"}})
	}
	answer("question", question)
	finish("question")

	contractCall(h, "nothing left", r.client.ListPending, &interactionv1.ListPendingRequest{})
	h.readSession(r.conn, "after", r.session)
	h.spellGrant()
}

func runUnanswered(h *contractHost) {
	r := newApprovalRig(h)

	asked, host := r.say("stop", contractPark, contractParked+"stop")
	contractCall(h, "interrupt", r.vendors.Interrupt, &vendorsv1.InterruptRequest{CommandId: contractStop, SessionId: r.session})
	h.record("stop resolved", r.topic.next())
	r.told("stop")
	h.awaitState(r.vendors, "ready")
	r.late("stop", host, asked.GetRequestId())

	asked, host = r.say("lock", contractPark, contractParked+"lock")
	vaults := vaultv1connect.NewVaultServiceClient(r.conn.hc, probeBaseURL)
	contractCall(h, "lock", vaults.Lock, &vaultv1.LockRequest{})
	h.record("lock resolved", r.topic.next())
	r.told("lock")
	contractCall(h, "list while locked", r.client.ListPending, &interactionv1.ListPendingRequest{})
	contractCall(h, "unlock again", vaults.Unlock, unlockWith(cheapvault.MasterPassword))
	h.awaitState(r.vendors, "ready")
	r.late("lock", host, asked.GetRequestId())
	h.spellGrant()
}

// late answers a request that has ended.
func (r *approvalRig) late(step, host, request string) {
	r.h.t.Helper()
	contractCall(r.h, step+" late answer", r.client.Answer, answerTo("late-"+request, host, request, "answered", "allow"))
	contractCall(r.h, step+" list after", r.client.ListPending, &interactionv1.ListPendingRequest{})
}

var operationKey = regexp.MustCompile(`vendor:([\w-]+):([\w-]+):([\w-]+)`)

// approvalsView is goView with the operation id of a recorded decision spelled
// out: it holds the ids of the session and the turn, which each host makes up.
func approvalsView(t *testing.T, dataDir string) any {
	t.Helper()
	raw, err := json.Marshal(goView(t, dataDir))
	if err != nil {
		t.Fatal(err)
	}
	spelled := operationKey.ReplaceAllFunc(raw, func(found []byte) []byte {
		parts := strings.Split(string(found), ":")
		for i := 1; i < len(parts); i++ {
			part, bad := base64.RawURLEncoding.DecodeString(parts[i])
			if bad != nil {
				t.Fatalf("operation id %s: %v", found, bad)
			}
			parts[i] = string(part)
		}
		return []byte(strings.Join(parts, ":"))
	})
	// Only fugue-hostd records what a grant for the session covers (ADR 0015).
	spelled = bytes.ReplaceAll(spelled, []byte(`,\"grant\":\"`+contractGrant(probeRustHost)+`\"`), nil)
	view, err := decodeJSON(spelled)
	if err != nil {
		t.Fatal(err)
	}
	return view
}

// fugue-hostd forgets a request of a vendor that it takes back, so a late
// answer finds nothing; the Go host keeps it and says it was answered.
func forgottenGaps() []contractGap {
	refused := func(code, reason, message string) string {
		return `{"code":"` + code + `","details":[{"message":{"code":"` + reason +
			`"},"type":"fugue.host.v1.ErrorDetail"}],"message":"` + message + `"}`
	}
	gap := func(step string) contractGap {
		return contractGap{
			step:     step,
			goWant:   refused("failed_precondition", "interaction.already_answered", "interaction request has already been answered"),
			rustWant: refused("not_found", "interaction.not_found", "interaction request not found"),
		}
	}
	return []contractGap{gap("stop late answer"), gap("lock late answer")}
}

func runWhoAnswers(h *contractHost) {
	// Names the incarnation first, so that both hosts number it the same.
	app := h.join(hostv1.ClientKind_CLIENT_KIND_APP)
	contractCall(h, "status", app.host.HostStatus, &hostv1.HostStatusRequest{})
	for _, kind := range []hostv1.ClientKind{hostv1.ClientKind_CLIENT_KIND_CLI, hostv1.ClientKind_CLIENT_KIND_APP_BACKGROUND} {
		conn := h.join(kind)
		client := interactionv1connect.NewInteractionServiceClient(conn.hc, probeBaseURL)
		contractCall(h, kind.String()+" list", client.ListPending, &interactionv1.ListPendingRequest{})
		contractCall(h, kind.String()+" answer", client.Answer, answerTo("x", "earlier", "nothing", "denied", ""))
		stream := contractOpen(h, conn.host.Subscribe, &hostv1.SubscribeRequest{Topic: interactionTopic})
		h.record(kind.String()+" subscribe", stream.next())
		stream.cancel()
	}
	unhelloed := interactionv1connect.NewInteractionServiceClient(h.connect().hc, probeBaseURL)
	contractCall(h, "list before hello", unhelloed.ListPending, &interactionv1.ListPendingRequest{})
}

// Only the desktop app lists, answers and follows the topic of fugue-hostd; the
// Go host lets every local client (decided for the Rust host).
func whoAnswersGaps() []contractGap {
	denied := func(message string) string {
		return `{"code":"permission_denied","details":[{"message":{"code":"permission_denied"},` +
			`"type":"fugue.host.v1.ErrorDetail"}],"message":"` + message + `"}`
	}
	const onlyApp = "only the desktop app may list and answer interaction requests"
	stale := `{"code":"failed_precondition","details":[{"message":{"code":"interaction.stale_incarnation"},` +
		`"type":"fugue.host.v1.ErrorDetail"}],"message":"interaction request belongs to a previous incarnation"}`
	const emptySnapshot = `{"message":{"snapshot":{"incarnationId":"<incarnation:1>","state":{"json":[]}}}}`
	others := []hostv1.ClientKind{hostv1.ClientKind_CLIENT_KIND_CLI, hostv1.ClientKind_CLIENT_KIND_APP_BACKGROUND}
	gaps := make([]contractGap, 0, 3*len(others))
	for _, kind := range others {
		gaps = append(gaps,
			contractGap{step: kind.String() + " list", goWant: `{"message":{}}`, rustWant: denied(onlyApp)},
			contractGap{step: kind.String() + " answer", goWant: stale, rustWant: denied(onlyApp)},
			contractGap{step: kind.String() + " subscribe", goWant: emptySnapshot, rustWant: denied("the topic is not available to this principal")},
		)
	}
	return gaps
}
