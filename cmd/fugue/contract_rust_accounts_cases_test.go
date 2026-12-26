package main

import (
	"encoding/base64"
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"connectrpc.com/connect"
	"google.golang.org/protobuf/proto"

	"github.com/syurodev/fugue/internal/testutil"
	accountsv1 "github.com/syurodev/fugue/pkg/pb/fugue/accounts/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/accounts/v1/accountsv1connect"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
)

// AccountService and the quota and login topics over the fake CLI (FUG-626).
// fugue-hostd has the Claude account only; the Go host also has Codex and agy.

const (
	claude      = vendorsv1.Vendor_VENDOR_CLAUDE
	stepVendors = "the vendors with an account"
)

func accountCases() []contractCase {
	gaps := []contractGap{{
		step: stepVendors, goWant: `["VENDOR_CLAUDE","VENDOR_CODEX","VENDOR_AGY"]`, rustWant: `["VENDOR_CLAUDE"]`,
	}}
	return []contractCase{
		{name: "an account is checked and logged in", run: runAccountLogin, gaps: gaps},
		{name: "a login is cancelled", run: runAccountCancel},
		{name: "accounts refuse what they do not take", run: runAccountRefusals},
	}
}

// fakeCLI puts this test binary on the host's PATH as claude, and marks the
// host's home as one it may run against.
func (h *contractHost) fakeCLI() (home string) {
	h.t.Helper()
	dirs := map[string]string{}
	for _, entry := range h.scratch.env {
		name, value, _ := strings.Cut(entry, "=")
		dirs[name] = value
	}
	exe, err := os.Executable()
	if err != nil {
		h.t.Fatalf("executable: %v", err)
	}
	if err = os.Symlink(exe, filepath.Join(dirs["PATH"], "claude")); err != nil {
		h.t.Fatalf("put the fake CLI on PATH: %v", err)
	}
	h.touch(dirs["HOME"], fakeClaudeHome)
	return dirs["HOME"]
}

func (h *contractHost) touch(dir, name string) {
	h.t.Helper()
	if err := os.WriteFile(filepath.Join(dir, name), nil, 0o600); err != nil {
		h.t.Fatalf("write %s: %v", name, err)
	}
}

// loginRig is one case's client and streams.
type loginRig struct {
	h      *contractHost
	conn   *contractConn
	client accountsv1connect.AccountServiceClient
	home   string
	login  *contractStream
}

func (h *contractHost) loginRig() *loginRig {
	h.t.Helper()
	home := h.fakeCLI()
	conn := h.join(hostv1.ClientKind_CLIENT_KIND_APP)
	rig := &loginRig{
		h: h, conn: conn, home: home,
		client: accountsv1connect.NewAccountServiceClient(conn.hc, probeBaseURL),
		login:  contractOpen(h, conn.host.Subscribe, &hostv1.SubscribeRequest{Topic: "login"}),
	}
	h.record("login topic", rig.login.next())
	return rig
}

// start begins a login, taking its two first events one at a time, and returns
// its id.
func (r *loginRig) start(step string) string {
	r.h.t.Helper()
	r.h.touch(r.home, fakeHoldPrompt)
	res := contractCall(r.h, step, r.client.StartLogin, &accountsv1.StartLoginRequest{Vendor: claude})
	if res == nil {
		r.h.t.Fatalf("%s: the %s host refused: %v", step, r.h.kind, r.h.seen[len(r.h.seen)-1].Value)
	}
	r.h.record(step+": started", r.login.next())
	if err := os.Remove(filepath.Join(r.home, fakeHoldPrompt)); err != nil {
		r.h.t.Fatalf("release the prompt: %v", err)
	}
	r.h.record(step+": waiting", r.login.next())
	return res.GetLoginId()
}

func (r *loginRig) code(step, command, login, code string) {
	r.h.t.Helper()
	contractCall(r.h, step, r.client.SubmitLoginCode, &accountsv1.SubmitLoginCodeRequest{
		CommandId: command, LoginId: login, Code: code,
	})
}

// snapshotOf is an observation of a topic's first message, the snapshot in it
// and the snapshot's state.
func snapshotOf(t *testing.T, observed any) (whole, snapshot map[string]any, state []byte) {
	t.Helper()
	// Encoded once, so that the state can be found in it.
	whole, ok := decoded(t, observed).(map[string]any)
	var message map[string]any
	if ok {
		message, ok = whole[fieldMessage].(map[string]any)
	}
	if ok {
		snapshot, ok = message["snapshot"].(map[string]any)
	}
	var text string
	if ok {
		text, ok = snapshot["state"].(string)
	}
	if !ok {
		t.Fatalf("not a snapshot: %v", observed)
	}
	state, err := base64.StdEncoding.DecodeString(text)
	if err != nil {
		t.Fatalf("the snapshot's state: %v", err)
	}
	return whole, snapshot, state
}

// claudeQuota leaves only the claude account in the snapshot of the quota
// topic: the Go host has the other vendors too.
func claudeQuota(t *testing.T, observed any) any {
	t.Helper()
	out, snapshot, raw := snapshotOf(t, observed)
	var held struct {
		Accounts []map[string]any `json:"accounts"`
	}
	unmarshalInto(t, raw, &held)
	name := strings.ToLower(strings.TrimPrefix(claude.String(), "VENDOR_"))
	held.Accounts = slices.DeleteFunc(held.Accounts, func(a map[string]any) bool { return a["vendor"] != name })
	if len(held.Accounts) != 1 {
		t.Fatalf("the quota snapshot holds no claude account: %v", observed)
	}
	raw, err := json.Marshal(held)
	if err != nil {
		t.Fatalf("encode the quota snapshot: %v", err)
	}
	snapshot["state"] = base64.StdEncoding.EncodeToString(raw)
	return out
}

// claudeOf picks the one account both hosts have.
func claudeOf(t *testing.T, accounts []*accountsv1.Account) proto.Message {
	t.Helper()
	for _, a := range accounts {
		if a.GetVendor() == claude {
			return a
		}
	}
	t.Fatal("no claude account")
	return nil
}

func (r *loginRig) list(step string) []*accountsv1.Account {
	r.h.t.Helper()
	res, err := r.client.ListAccounts(r.h.context(), connect.NewRequest(&accountsv1.ListAccountsRequest{}))
	if err != nil {
		r.h.t.Fatalf("%s: %v", step, err)
	}
	r.h.record(step, answer(r.h.t, claudeOf(r.h.t, res.Msg.GetAccounts())))
	return res.Msg.GetAccounts()
}

func (r *loginRig) check(step string) {
	r.h.t.Helper()
	res, err := r.client.CheckAccounts(r.h.context(), connect.NewRequest(&accountsv1.CheckAccountsRequest{
		Vendors: []vendorsv1.Vendor{claude},
	}))
	if err != nil {
		r.h.t.Fatalf("%s: %v", step, err)
	}
	for _, c := range res.Msg.GetChecks() {
		r.h.record(step+": outcome", answer(r.h.t, c))
	}
	r.h.record(step, answer(r.h.t, claudeOf(r.h.t, res.Msg.GetAccounts())))
}

func runAccountLogin(h *contractHost) {
	rig := h.loginRig()
	quota := contractOpen(h, rig.conn.host.Subscribe, &hostv1.SubscribeRequest{Topic: "quota"})
	h.record("quota snapshot", claudeQuota(h.t, quota.next()))
	listed := rig.list("before a check")
	vendors := make([]string, 0, len(listed))
	for _, a := range listed {
		vendors = append(vendors, a.GetVendor().String())
	}
	h.record(stepVendors, vendors)
	rig.check("check")
	h.record("quota after the check", quota.next())

	login := rig.start("login")
	rig.code("a wrong code", "c1", login, "not-the-code")
	h.record("after the wrong code", rig.login.next())
	rig.code("the wrong code again", "c1", login, "not-the-code")
	rig.code("a command reused", "c1", "another", "not-the-code")
	rig.code("an unknown login", "c2", "another", fakeGoodCode)
	rig.code("the code", "c3", login, fakeGoodCode)
	h.record("quota after the login", quota.next())
	h.record("how it ended", rig.login.next())
	rig.code("a code after the end", "c4", login, fakeGoodCode)
	rig.list("after the login")
}

func runAccountCancel(h *contractHost) {
	rig := h.loginRig()
	login := rig.start("login")
	_, err := rig.client.StartLogin(h.context(), connect.NewRequest(&accountsv1.StartLoginRequest{Vendor: claude}))
	if err == nil {
		h.t.Fatal("a second login started")
	}
	second := refusal(h.t, err)
	message, ok := second[fieldMessage].(string)
	if !ok || !strings.Contains(message, login) {
		h.t.Fatalf("the refusal does not name the running login: %v", second)
	}
	second[fieldMessage] = strings.ReplaceAll(message, login, "the running one")
	h.record("a second login", second)

	other := h.join(hostv1.ClientKind_CLIENT_KIND_CLI)
	contractCall(h, "another client's code", accountsv1connect.NewAccountServiceClient(other.hc, probeBaseURL).SubmitLoginCode,
		&accountsv1.SubmitLoginCodeRequest{CommandId: "c1", LoginId: login, Code: fakeGoodCode})
	contractCall(h, "cancel", rig.client.CancelLogin, &accountsv1.CancelLoginRequest{Vendor: claude})
	h.record("how it ended", rig.login.next())
	contractCall(h, "cancel again", rig.client.CancelLogin, &accountsv1.CancelLoginRequest{Vendor: claude})
}

func runAccountRefusals(h *contractHost) {
	unannounced := accountsv1connect.NewAccountServiceClient(h.connect().hc, probeBaseURL)
	contractCall(h, "list before hello", unannounced.ListAccounts, &accountsv1.ListAccountsRequest{})
	contractCall(h, "start before hello", unannounced.StartLogin, &accountsv1.StartLoginRequest{Vendor: claude})
	rig := h.loginRig()
	contractCall(h, "check an unknown vendor", rig.client.CheckAccounts, &accountsv1.CheckAccountsRequest{
		Vendors: []vendorsv1.Vendor{vendorsv1.Vendor_VENDOR_UNSPECIFIED},
	})
	contractCall(h, "start no vendor", rig.client.StartLogin, &accountsv1.StartLoginRequest{})
	contractCall(h, "cancel no vendor", rig.client.CancelLogin, &accountsv1.CancelLoginRequest{})
	contractCall(h, "cancel nothing", rig.client.CancelLogin, &accountsv1.CancelLoginRequest{Vendor: claude})
	rig.code("no command", "", "l", "x")
	rig.code("no login", "c1", "", "x")
	rig.code("no code", "c2", "l", "")
	rig.code("a long code", "c3", "l", strings.Repeat("x", 1025))
	rig.code("two lines", "c4", "l", "x\ny")
	rig.code("nothing running", "c5", "l", "x")
}

// The instants and ids the account answers carry are replaced only when they
// are what they should be.
func TestRustContractNormalisesAccountValues(t *testing.T) {
	t.Parallel()
	clk := testutil.OSClock()
	values := volatile{since: clk.Now().Add(-time.Minute)}
	now, old := clk.Now().UTC().Format(time.RFC3339), "2025-01-01T00:00:00Z"
	got := encoded(values.normalise("", decoded(t, []any{
		map[string]any{keyUpdatedAt: now, keyCheckedAtJSON: old, keyLoginID: "a"},
		map[string]any{keyUpdatedAtJSON: "", keyCheckedAt: now, keyLoginIDJSON: "a"},
		map[string]any{keyLoginID: "b"},
	})))
	want := `[{"checked_at":"` + old + `","loginId":"<login:1>","updatedAt":"<observed>"},` +
		`{"checkedAt":"<observed>","login_id":"<login:1>","updated_at":""},{"loginId":"<login:2>"}]`
	if got != canonical(want) {
		t.Fatalf("normalise = %s, want %s", got, want)
	}
}

// The ids and times of the secrets are replaced only when they are what they
// should be.
func TestRustContractNormalisesSecretValues(t *testing.T) {
	t.Parallel()
	clk := testutil.OSClock()
	values := volatile{since: clk.Now().Add(-time.Minute)}
	now := clk.Now().UnixMilli()
	got := encoded(values.normalise("", decoded(t, []any{
		map[string]any{keySecretID: "a", keyRecordedAt: now, keyCreatedAt: clk.Now().UTC().Format(time.RFC3339Nano)},
		map[string]any{keySecretIDJSON: "a", keyRecordedAt: 1000, keyCreatedAtJSON: "2025-01-01T00:00:00Z"},
		map[string]any{keySecretID: "b", keySecretIDJSON: "", keyRecordedAt: "1000"},
	})))
	want := `[{"createdAt":"<observed>","recorded_at":"<observed>","secretId":"<secret:1>"},` +
		`{"created_at":"2025-01-01T00:00:00Z","recorded_at":1000,"secret_id":"<secret:1>"},` +
		`{"recorded_at":"1000","secretId":"<secret:2>","secret_id":""}]`
	if got != canonical(want) {
		t.Fatalf("normalise = %s, want %s", got, want)
	}
}

// Of a keyring only the salts, nonces and ciphertexts are random.
func TestRustContractNormalisesAKeyringRow(t *testing.T) {
	t.Parallel()
	row := func(id, keyring string) map[string]any {
		return map[string]any{fieldAdded: map[string]any{"id": id, "data": base64.StdEncoding.EncodeToString([]byte(keyring))}}
	}
	values := volatile{}
	got := encoded(values.normalise("", decoded(t, row("keyring",
		`{"version":1,"kdf":{"memory":65536,"salt":"AAAA","nonce":"not base64","ciphertext":""}}`))))
	want := `{"added":{"data":{"kdf":{"ciphertext":"","memory":65536,"nonce":"not base64","salt":"<3 random bytes>"},` +
		`"version":1},"id":"keyring"}}`
	if got != canonical(want) {
		t.Fatalf("normalise = %s, want %s", got, want)
	}
	other := decoded(t, row("another", `{"salt":"AAAA"}`))
	if got := encoded(values.normalise("", other)); got != encoded(other) {
		t.Fatalf("another row was opened: %s", got)
	}
}
