package main

import (
	"cmp"
	"fmt"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/testutil"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
	workitemsv1 "github.com/syurodev/fugue/pkg/pb/fugue/workitems/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/workitems/v1/workitemsv1connect"
)

// What a host links from a session and reads of its pull requests (FUG-628):
// one scripted session and one fake gh on both hosts.

const (
	// contractTracker makes the scripted vendor read the issue ACME-11.
	contractTracker = "contract tracker"
	trackerBranch   = "feat/ACME-20"
	trackerConfig   = jiraConfig + "fields = [\"Sprint\"]\n\n[[workitems.jira.mcp_tools]]\n" +
		"match = \"mcp__*atlassian*__getJiraIssue\"\nkey_input = \"issueIdOrKey\"\n"
)

// playContractTracker is the vendor's side; it plays nothing for a line that
// does not ask for it.
func playContractTracker(line string) bool {
	if !strings.Contains(line, contractTracker) {
		return false
	}
	const (
		session = `,"session_id":"` + failureUXSessionLine + `"}`
		issue   = `{"key":"ACME-11","names":{"customfield_1":"Sprint"},"fields":{"summary":"Tracked <title>",` +
			`"status":{"name":"In Review","statusCategory":{"key":"indeterminate"}},` +
			`"assignee":{"displayName":"someone"},"customfield_1":"12"}}`
	)
	emitFailureUXLine(`{"type":"assistant","message":{"id":"msg-tracker","type":"message","role":"assistant",` +
		`"model":"fake-model","content":[{"type":"tool_use","id":"toolu_tracker",` +
		`"name":"mcp__atlassian__getJiraIssue","input":{"issueIdOrKey":"ACME-11"}}]}` + session)
	emitFailureUXLine(`{"type":"user","message":{"role":"user","content":[{"type":"tool_result",` +
		`"tool_use_id":"toolu_tracker","content":` + quoted(issue) + `}]}` + session)
	emitFailureUXText("the issue is read")
	emitFailureUXLine(`{"type":"result","subtype":"success","is_error":false,"result":"read","stop_reason":"end_turn",` +
		`"num_turns":1` + session)
	return true
}

func workitemSessionCases() []contractCase {
	return []contractCase{
		{name: "a session links work items and their pull requests", hostConfig: trackerConfig, seed: seedTracker, run: runTracker, stored: goView},
	}
}

// seedTracker makes the root of seedVendor a repository on a branch with a key,
// and puts a gh on the PATH of the host that knows one request of it.
func seedTracker(t *testing.T, dataDir string) {
	t.Helper()
	seedVendor(t, dataDir)
	home := filepath.Dir(dataDir)
	// A commit, so that both hosts record the branch of the session: git names
	// none for a repository without one.
	repo := filepath.Join(home, "repo")
	initGitRepo(t, repo)
	runGit(t, repo, "checkout", "-b", trackerBranch)
	list := `[{"number":7,"url":"https://github.com/acme/app/pull/7","title":"Ship ACME-21 <now>","state":"OPEN",` +
		`"isDraft":false,"headRefName":"` + trackerBranch + `","reviewDecision":"APPROVED",` +
		`"statusCheckRollup":[{"__typename":"CheckRun","status":"COMPLETED","conclusion":"SUCCESS"}],` +
		`"updatedAt":"2026-01-02T03:04:05Z"}]`
	script := "#!/bin/sh\ncase \"$1\" in\nauth) exit 0 ;;\npr) printf '%s\\n' '" + list + "' ;;\n*) exit 1 ;;\nesac\n"
	testutil.WriteExecutable(t, filepath.Join(home, "b", "gh"), []byte(script))
}

type workItemClient = workitemsv1connect.WorkItemServiceClient

// itemsByKey waits until the host lists an item of every key, each as ready
// says, and returns their ids in the order of the keys.
func (h *contractHost) itemsByKey(client workItemClient, ready func(*workitemsv1.WorkItemSummary) bool, keys ...string) []string {
	h.t.Helper()
	var ids []string
	testutil.Poll(h.t, "the items "+strings.Join(keys, " "), func() bool {
		h.bounded()
		res, err := client.ListWorkItems(h.context(), connect.NewRequest(&workitemsv1.ListWorkItemsRequest{}))
		if err != nil {
			return false
		}
		ids = ids[:0]
		for _, key := range keys {
			at := slices.IndexFunc(res.Msg.GetItems(), func(item *workitemsv1.WorkItemSummary) bool { return item.GetKey() == key })
			if at < 0 || !ready(res.Msg.GetItems()[at]) {
				return false
			}
			ids = append(ids, res.Msg.GetItems()[at].GetItemId())
		}
		return true
	})
	return ids
}

// workItem records an item with its links in the order of their targets: two
// made within one millisecond are listed in the order of their random ids. The
// time of a snapshot is checked for each host and left out: the Go host stores
// none for what it read from a session.
func (h *contractHost) workItem(step string, client workItemClient, id string) {
	h.t.Helper()
	res, err := client.GetWorkItem(h.context(), connect.NewRequest(&workitemsv1.GetWorkItemRequest{ItemId: id}))
	h.bounded()
	if err != nil {
		h.t.Fatalf("%s: %v", step, err)
	}
	item := res.Msg.GetItem()
	slices.SortFunc(item.GetLinks(), func(a, b *workitemsv1.WorkItemLink) int {
		return cmp.Or(cmp.Compare(a.GetTargetKind(), b.GetTargetKind()), strings.Compare(a.GetTargetRef(), b.GetTargetRef()))
	})
	if snapshot := item.GetSnapshot(); snapshot != nil {
		at := snapshot.GetFetchedAt().AsTime()
		if stamped := at.Year() > 1; stamped != (h.kind == probeRustHost) {
			h.t.Errorf("%s: the %s host says the snapshot was fetched at %v", step, h.kind, at)
		}
		snapshot.FetchedAt = nil
	}
	h.record(step, answer(h.t, res.Msg))
}

func runTracker(h *contractHost) {
	conn, vendors := h.vendorClient()
	h.values.workitems = true
	h.unlock(conn)
	client := workitemsv1connect.NewWorkItemServiceClient(conn.hc, probeBaseURL)
	started := contractCall(h, "start", vendors.StartSession, startOf("start-1", vendorsv1.Vendor_VENDOR_CLAUDE, contractWorkspace))
	session := started.GetSession().GetSessionId()
	h.releaseInit(vendors)
	contractCall(h, "send", vendors.Send,
		&vendorsv1.SendRequest{CommandId: "send-tracker", SessionId: session, Text: contractTracker + " for ACME-10"})
	h.awaitState(vendors, "ready")

	ids := h.itemsByKey(client, func(item *workitemsv1.WorkItemSummary) bool {
		return item.GetKey() != "ACME-11" || item.GetSnapshot().GetTitle() != ""
	}, "ACME-10", "ACME-11", "ACME-20")
	for i, id := range ids {
		h.workItem(fmt.Sprintf("linked item %d", i), client, id)
	}

	events := contractOpen(h, conn.host.Subscribe, &hostv1.SubscribeRequest{Topic: workitemsTopic})
	events.next()
	asked := &workitemsv1.RefreshWorkItemsRequest{ItemIds: []string{ids[2], ids[0], ids[2], noSuchItem}}
	contractCall(h, "refresh", client.RefreshWorkItems, asked)
	for i := 0; ; i++ {
		next := events.next()
		h.record(fmt.Sprintf("refresh event %d", i), next)
		if strings.Contains(fmt.Sprint(next), "work_item_pr_updated") {
			break
		}
	}
	// The items that exist are fresh or still waiting, whichever the host is at.
	contractCall(h, "refresh again", client.RefreshWorkItems,
		&workitemsv1.RefreshWorkItemsRequest{ItemIds: []string{ids[2], ids[0]}})
	// An id that names nothing is held only while its batch is read, which no
	// answer or event says the end of: it is asked until it is taken again.
	testutil.Poll(h.t, "the unknown id to be taken again", func() bool {
		h.bounded()
		res, err := client.RefreshWorkItems(h.context(),
			connect.NewRequest(&workitemsv1.RefreshWorkItemsRequest{ItemIds: []string{noSuchItem}}))
		return err == nil && slices.Equal(res.Msg.GetScheduled(), []string{noSuchItem})
	})
	contractCall(h, "refresh of nothing", client.RefreshWorkItems, &workitemsv1.RefreshWorkItemsRequest{})
	contractCall(h, "refresh of an empty id", client.RefreshWorkItems, &workitemsv1.RefreshWorkItemsRequest{ItemIds: []string{""}})
	contractCall(h, "refresh of too many", client.RefreshWorkItems,
		&workitemsv1.RefreshWorkItemsRequest{ItemIds: make([]string, 201)})
	h.workItem("item with a request", client, ids[2])
	titled := h.itemsByKey(client, func(*workitemsv1.WorkItemSummary) bool { return true }, "ACME-21")
	h.workItem("item of the title", client, titled[0])
	contractCall(h, "close", vendors.CloseSession, &vendorsv1.CloseSessionRequest{CommandId: "close-tracker", SessionId: session})
	h.awaitState(vendors, "closed")
}
