package main

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"testing"
	"time"

	"connectrpc.com/connect"
	"google.golang.org/protobuf/encoding/protowire"

	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
)

// The comparisons of the contract suite are only worth what they catch. Each
// test below breaks one thing and requires the suite to see it.

// seenBy is what a host with these volatile values showed: a hello, a refusal,
// two events and the rows it wrote.
func seenBy(t *testing.T, values *volatile, incarnation string, events []string, rows []any) []observation {
	t.Helper()
	refused := connect.NewError(connect.CodeNotFound, errNotServed)
	detail, err := connect.NewErrorDetail(&hostv1.ErrorDetail{Code: "not_found"})
	if err != nil {
		t.Fatalf("detail: %v", err)
	}
	refused.AddDetail(detail)
	h := &contractHost{t: t, values: *values}
	h.record("hello", answer(t, &hostv1.HelloResponse{ApiVersion: "v1", HostVersion: values.version}))
	h.record("status", answer(t, &hostv1.HostStatusResponse{IncarnationId: incarnation}))
	h.record("refusal", refusal(t, refused))
	stream := make([]any, 0, len(events))
	for _, kind := range events {
		stream = append(stream, answer(t, &hostv1.SubscribeResponse{Kind: &hostv1.SubscribeResponse_Event{
			Event: &hostv1.HostEvent{Type: kind},
		}}))
	}
	h.record("events", stream)
	h.record("stored rows", rows)
	return h.seen
}

var errNotServed = contractError("no such thing")

type contractError string

func (e contractError) Error() string { return string(e) }

func TestRustContractComparisonCatchesEachDifference(t *testing.T) {
	t.Parallel()
	row := map[string]any{fieldTable: "sessions", fieldAdded: map[string]any{"id": "a"}}
	base := func() []observation {
		return seenBy(t, &volatile{version: "go"}, "inc-go", []string{"a", "b"}, []any{row})
	}
	other := seenBy(t, &volatile{version: "rust"}, "inc-rust", []string{"a", "b"}, []any{row})
	if problems := contractDiff(base(), other, nil); len(problems) != 0 {
		t.Fatalf("hosts that differ only in volatile values: %v", problems)
	}
	field := func(step int, name string, value any) func([]observation) []observation {
		return func(seen []observation) []observation {
			fields, ok := seen[step].Value.(map[string]any)
			if !ok {
				t.Fatalf("step %d is %T", step, seen[step].Value)
			}
			if value == nil {
				delete(fields, name)
			} else {
				fields[name] = value
			}
			return seen
		}
	}
	list := func(step int, change func([]any) []any) func([]observation) []observation {
		return func(seen []observation) []observation {
			items, ok := seen[step].Value.([]any)
			if !ok {
				t.Fatalf("step %d is %T", step, seen[step].Value)
			}
			seen[step].Value = change(items)
			return seen
		}
	}
	for name, breakIt := range map[string]func([]observation) []observation{
		"a missing field":    field(0, fieldMessage, map[string]any{"apiVersion": "v1"}),
		"an unknown field":   field(0, fieldUnknown, []any{"x"}),
		"another error code": field(2, fieldCode, "internal"),
		"another message":    field(2, fieldMessage, "other"),
		"a missing detail":   field(2, fieldDetails, []any{}),
		"another event order": list(3, func(events []any) []any {
			slices.Reverse(events)
			return events
		}),
		"an event more":   list(3, func(events []any) []any { return append(events, events[0]) }),
		"an extra row":    list(4, func(rows []any) []any { return append(rows, row) }),
		"a missing row":   list(4, func([]any) []any { return []any{} }),
		"a missing step":  func(seen []observation) []observation { return seen[1:] },
		"another order":   func(seen []observation) []observation { slices.Reverse(seen); return seen },
		"a step too many": func(seen []observation) []observation { return append(seen, observation{Step: "more"}) },
	} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			if problems := contractDiff(base(), breakIt(base()), nil); len(problems) == 0 {
				t.Error("the comparison passed")
			}
		})
	}
}

func TestRustContractScoresMayDifferByRoundingOnly(t *testing.T) {
	t.Parallel()
	const score, rounded, other = "0.9583734690775856", "0.9583734690775858", "0.9583734690776856"
	seen := func(field, value string) []observation {
		result := map[string]any{field: json.Number(value)}
		return []observation{{Step: "search", Value: map[string]any{"results": []any{result}}}}
	}
	if problems := contractDiff(seen("score", score), seen("score", rounded), nil); len(problems) != 0 {
		t.Errorf("scores two representable numbers apart: %v", problems)
	}
	for name, differ := range map[string][2][]observation{
		"another score":             {seen("score", score), seen("score", other)},
		"another field, as close":   {seen("revision", score), seen("revision", rounded)},
		"a score of the other sign": {seen("score", score), seen("score", "-"+score)},
	} {
		if problems := contractDiff(differ[0], differ[1], nil); len(problems) == 0 {
			t.Errorf("%s: the comparison passed", name)
		}
	}
}

func TestRustContractGapsAreExact(t *testing.T) {
	t.Parallel()
	const goPinned, rustPinned = `"a"`, `"b"`
	goSeen := []observation{{Step: "s", Value: map[string]any{fieldCode: "a", fieldMessage: "m"}}}
	rustSeen := []observation{{Step: "s", Value: map[string]any{fieldCode: "b", fieldMessage: "m"}}}
	pinned := contractGap{step: "s", field: fieldCode, goWant: goPinned, rustWant: rustPinned}
	if problems := contractDiff(goSeen, rustSeen, []contractGap{pinned}); len(problems) != 0 {
		t.Fatalf("a pinned difference: %v", problems)
	}
	if problems := contractDiff(goSeen, goSeen, []contractGap{pinned}); len(problems) == 0 {
		t.Error("a gap the hosts closed passed")
	}
	for name, gap := range map[string]contractGap{
		"another value":   {step: "s", field: fieldCode, goWant: goPinned, rustWant: `"c"`},
		"no difference":   {step: "s", field: fieldMessage, goWant: `"m"`, rustWant: `"m"`},
		"no such step":    {step: "t", field: fieldCode, goWant: goPinned, rustWant: rustPinned},
		"no such field":   {step: "s", field: "other", goWant: goPinned, rustWant: rustPinned},
		"the whole value": {step: "s", goWant: `{}`, rustWant: `[]`},
	} {
		if problems := contractDiff(goSeen, rustSeen, []contractGap{gap}); len(problems) == 0 {
			t.Errorf("a gap with %s passed", name)
		}
	}
	// A gap covers its field only.
	rustSeen[0].Value = map[string]any{fieldCode: "b", fieldMessage: "n"}
	if problems := contractDiff(goSeen, rustSeen, []contractGap{pinned}); len(problems) == 0 {
		t.Error("a difference beside a gap passed")
	}
}

// fixtureInstant is a time inside the case of the normaliser fixtures.
const fixtureInstant = "2026-12-25T08:00:00.1Z"

func TestRustContractNormalisesOnlyWhatItLists(t *testing.T) {
	t.Parallel()
	values := volatile{pid: 7, socket: "/d/fugue.sock", version: "1", since: time.Date(2026, 1, 1, 0, 0, 0, 0, time.UTC)}
	got := values.normalise("", decoded(t, []any{map[string]any{
		keyPID: 7, keySocketJSON: "/d/fugue.sock", keyVersionJSON: "1", keyIncarnation: "x",
		keyStartedAtJSON: "2026-12-25T08:00:00.100Z", keyStartedAt: fixtureInstant, "id": "x",
		keyIncarnationDB: "x", keyAcquiredAt: fixtureInstant,
		keyVaultIncarnation: "u",
	}, map[string]any{
		keyPID: 8, keySocketJSON: "/e/fugue.sock", keyVersionJSON: "2", keyIncarnation: "y",
		keyStartedAtJSON: "2026-12-25T08:00:01Z", keyStartedAt: "", keySocket: 7,
		keyIncarnationDB: seededIncarnation, keyAcquiredAt: "1970-01-01T00:00:00Z",
	}, map[string]any{
		// Before the case, after now and not in the Z form: each stays.
		keyStartedAtJSON: "2025-12-25T08:00:00Z", keyStartedAt: "2999-01-01T00:00:00Z",
		keyAcquiredAt: "2026-12-25T15:00:00+07:00",
	}, map[string]any{
		// Raw values that read like markers.
		keyVersionJSON: "<version>", keyPID: markerPID, keySocket: "<socket>", "id": "<time:1>", keyPayload: markerPID,
	}}))
	want := `[{"incarnation":"<vault:1>","acquired_at":"<acquired:1>","incarnation_id":"<incarnation:1>",` +
		`"host_version":"<version>","id":"x","incarnationId":"<incarnation:1>","pid":"<pid>",` +
		`"socket_path":"<socket>","startedAt":"<time:1>","started_at":"<time:1>"},` +
		`{"acquired_at":"1970-01-01T00:00:00Z","incarnation_id":"` + seededIncarnation + `",` +
		`"host_version":"2","incarnationId":"<incarnation:2>","pid":8,"socketPath":7,` +
		`"socket_path":"/e/fugue.sock","startedAt":"","started_at":"<time:2>"},` +
		`{"acquired_at":"2026-12-25T15:00:00+07:00","startedAt":"2999-01-01T00:00:00Z","started_at":"2025-12-25T08:00:00Z"},` +
		`{"host_version":"literal <version>","id":"literal <time:1>","payload":"literal <pid>",` +
		`"pid":"literal <pid>","socketPath":"literal <socket>"}]`
	if a, b := canonical(`9007199254740993`), canonical(`9007199254740992`); a == b {
		t.Fatalf("large integers compare equal: %s", a)
	}
	if encoded(got) != canonical(want) {
		t.Fatalf("normalised to\n%s\nwant\n%s", encoded(got), canonical(want))
	}
}

// The ids, times and directories of the workspace and app state services.
func TestRustContractNormalisesWhatAWorkspaceMakes(t *testing.T) {
	t.Parallel()
	since := time.Date(2026, 1, 1, 0, 0, 0, 0, time.UTC)
	values := volatile{since: since, socket: "/s/d/fugue.sock", workspaces: true}
	// Version 7 identifiers of one second after the case started, and before it.
	made := func(at time.Time, last string) string {
		text := fmt.Sprintf("%012x", at.UnixMilli())
		return text[:8] + "-" + text[8:] + "-7000-8000-00000000000" + last
	}
	one, two, old := made(since.Add(time.Second), "1"), made(since.Add(time.Second), "2"), made(since.Add(-time.Second), "3")
	millis, earlier := since.Add(time.Second).UnixMilli(), since.Add(-time.Second).UnixMilli()
	// Well formed but for one part: each stays, so that a host that writes it shows.
	for _, bad := range []string{
		one[:24] + "zzzzzzzzzzzz", one[:19] + "c" + one[20:], strings.ToUpper(one[:24]) + "A" + one[25:], one[:8] + "_" + one[9:],
	} {
		if got, made := values.madeID(bad); made {
			t.Fatalf("%q is numbered as %v", bad, got)
		}
	}
	given := fmt.Sprintf(`[{"id":%[1]q,"workspaceId":%[2]q,"workspace_id":%[1]q,"createdAt":"2026-01-01T00:00:01Z",`+
		`"updated_at":%[3]d,"recorded_at":%[3]d,"mtimeNs":"%[3]d000000",`+
		`"WorkspacesDir":"/s/f/workspaces","ScratchDir":"/s/f/workspaces/%[1]s/scratch"},`+
		// Older than the case, chosen by the case or elsewhere: each stays.
		`{"id":%[4]q,"workspaceId":"w","createdAt":"2025-01-01T00:00:00Z","updated_at":%[5]d,`+
		`"mtime_ns":1,"WorkspacesDir":"/e/f/workspaces","ScratchDir":""},`+
		// The rules of a session are not those of a workspace: each stays.
		`{"name":"of %[1]s","footer":"m · 75ms","timeLabel":"01:21","process_start_token":"boot:1"}]`,
		one, two, millis, old, earlier)
	got := values.normalise("", decoded(t, json.RawMessage(given)))
	want := fmt.Sprintf(`[{"id":"<id:1>","workspaceId":"<id:2>","workspace_id":"<id:1>","createdAt":"<time:1>",`+
		`"updated_at":"<millis>","recorded_at":"<millis>","mtimeNs":"<mtime>",`+
		`"WorkspacesDir":"<home>/workspaces","ScratchDir":"<home>/workspaces/<id:1>/scratch"},`+
		`{"id":%q,"workspaceId":"w","createdAt":"2025-01-01T00:00:00Z","updated_at":%d,`+
		`"mtime_ns":1,"WorkspacesDir":"/e/f/workspaces","ScratchDir":""},`+
		`{"name":"of %s","footer":"m · 75ms","timeLabel":"01:21","process_start_token":"boot:1"}]`, old, earlier, one)
	if encoded(got) != canonical(want) {
		t.Fatalf("normalised to\n%s\nwant\n%s", encoded(got), canonical(want))
	}
}

func TestRustContractNormalisesTheVolatileValuesOfASession(t *testing.T) {
	t.Parallel()
	const made, other = "01a2ae81-18aa-7925-bd95-7a3ce96a7655", "01a2ae81-319c-72bb-82e7-c0240199af52"
	values := volatile{since: time.Date(2026, 1, 1, 0, 0, 0, 0, time.UTC)}
	got := values.normalise("", decoded(t, []any{map[string]any{
		keyCreatedAt: fixtureInstant, keyRecordedAt: "2026-12-25T08:00:00.2Z", keyProcessPID: 9,
		keyProcessToken: "boot:1", keyTimeLabel: "01:21", "timeFull": "Dec 26, 2026, 01:21",
		keySessionID: made, "itemId": made + "-usage", keyTurnID: other, "footer": "fake-model · 75ms",
	}, map[string]any{
		// Not what the field should hold, and identities no host makes: each stays.
		keyCreatedAt: "2025-12-25T08:00:00Z", keyProcessPID: 0, keyProcessToken: "", keyTimeLabel: "soon",
		keySessionID: "3f2504e0-4f89-41d3-9a0c-0305e82c3301",
	}}))
	want := `[{"createdAt":"<observed>","recorded_at":"<instant>","process_pid":"<vendor pid>",` +
		`"process_start_token":"<start token>","timeLabel":"<time label>","timeFull":"<full time>",` +
		`"session_id":"<id:1>","itemId":"<id:1>-usage","turn_id":"<id:2>","footer":"fake-model · <duration>"},` +
		`{"createdAt":"2025-12-25T08:00:00Z","process_pid":0,"process_start_token":"","timeLabel":"soon",` +
		`"session_id":"3f2504e0-4f89-41d3-9a0c-0305e82c3301"}]`
	if encoded(got) != canonical(want) {
		t.Fatalf("normalised to\n%s\nwant\n%s", encoded(got), canonical(want))
	}
}

func TestRustContractKeepsUnknownFields(t *testing.T) {
	t.Parallel()
	inner := &hostv1.ClientCounts{}
	inner.ProtoReflect().SetUnknown(protowire.AppendVarint(protowire.AppendTag(nil, 99, protowire.VarintType), 1))
	got := answer(t, &hostv1.HostStatusResponse{Clients: inner})
	if _, ok := got[fieldUnknown]; !ok {
		t.Fatalf("a field this side does not know was dropped: %v", got)
	}
}

func TestRustContractRowsShowEveryChange(t *testing.T) {
	t.Parallel()
	s := newScratch(t, probeGoHost, "")
	before := storedRows(t, s.dataDir)
	if len(before["schema_migrations"]) == 0 {
		t.Fatalf("no migration rows in %d tables", len(before))
	}
	if changes := rowChanges(t, before, storedRows(t, s.dataDir)); len(changes) != 0 {
		t.Fatalf("changes of nothing: %v", changes)
	}
	store := openGoStore(t, s.dataDir)
	putGoEntry(t, store, "an-extra-row", "body")
	if !strings.Contains(encoded(rowChanges(t, before, storedRows(t, s.dataDir))), "an-extra-row") {
		t.Fatal("an added row did not show")
	}

	row := func(id, name string) map[string]any { return map[string]any{"id": id, columnName: name} }
	was := rowSet{"t": {row("1", "a"), row("1", "a"), row("2", "b")}}
	is := rowSet{"t": {row("1", "a"), row("2", "c")}, "u": {row("3", "d")}}
	// A repeat gone, a row changed (gone and added) and a row of a new table.
	if changes := rowChanges(t, was, is); len(changes) != 4 {
		t.Fatalf("changes = %v, want 4", changes)
	}
}

// The CI core job runs the Go tests its -run pattern matches: every test of
// the contract files must be among them.
func TestRustContractTestsAllRunInTheCoreJob(t *testing.T) {
	t.Parallel()
	read := func(path string) string {
		raw, err := os.ReadFile(filepath.Clean(path))
		if err != nil {
			t.Fatalf("read: %v", err)
		}
		return string(raw)
	}
	job := regexp.MustCompile(`test-pkg PKG='\./cmd/fugue \./internal/hostapi' RUN='([^']+)'`).
		FindStringSubmatch(read("../../.github/workflows/pr.yml"))
	if job == nil {
		t.Fatal("pr.yml has no contract test step")
	}
	run := regexp.MustCompile(job[1])
	files, err := filepath.Glob("contract_r*_test.go")
	if err != nil || len(files) == 0 {
		t.Fatalf("contract files: %v, %v", files, err)
	}
	for _, file := range files {
		for _, found := range regexp.MustCompile(`(?m)^func (Test\w+)`).FindAllStringSubmatch(read(file), -1) {
			if !run.MatchString(found[1]) {
				t.Errorf("%s in %s does not match the core job's -run %q", found[1], strings.TrimSpace(file), job[1])
			}
		}
	}
}
