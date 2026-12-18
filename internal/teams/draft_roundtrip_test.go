package teams

import (
	"reflect"
	"testing"
)

// roundTripCase is an edit, the edit its document reads back as, and the
// proposal both are measured against.
type roundTripCase struct {
	name  string
	base  *DraftBase
	edits DraftEdits
	want  DraftEdits
}

func roundTripCases() []roundTripCase {
	return []roundTripCase{
		{
			name: "roles, removal and budget", base: effortFixture(),
			edits: DraftEdits{Roles: []RoleChoice{{Name: roleAPI, Model: ptr(modelMini)}, {Name: roleUI, Effort: ptr("")}}, Removed: []string{roleUI}, MaxAgents: ptr(8)},
			want: DraftEdits{
				Roles: []RoleChoice{{Name: roleAPI, Model: ptr(modelMini), Effort: ptr("")}}, Removed: []string{roleUI},
				MaxAgents: ptr(8), MaxDurationSeconds: ptr(3600),
			},
		},
		{
			name: "added agents and repositories", base: multiRepoFixture(),
			edits: DraftEdits{Added: []AddedAgent{{Role: roleDocs, Goal: " Write docs ", Repo: repoB}}, TaskRepos: []TaskRepoChoice{{TaskID: roleUI, Repo: repoA}}},
			want:  DraftEdits{Added: []AddedAgent{{Role: roleDocs, Goal: "Write docs", Repo: repoB}}, TaskRepos: []TaskRepoChoice{{TaskID: roleUI, Repo: repoA}}},
		},
		{
			name: "work items and base", base: itemsFixture(),
			edits: DraftEdits{WorkItemsSet: true, WorkItems: []string{itemP1Lower}, TaskWorkItems: []TaskWorkItemChoice{{TaskID: roleAPI, WorkItem: "p-2"}}, Base: ptr(branchMain)},
			want:  DraftEdits{WorkItemsSet: true, WorkItems: []string{itemP1}, TaskWorkItems: []TaskWorkItemChoice{{TaskID: roleAPI, WorkItem: "P-2"}}, Base: ptr(branchMain)},
		},
		{
			name: "a cleared team item list", base: itemsFixture(),
			edits: DraftEdits{WorkItemsSet: true}, want: DraftEdits{WorkItemsSet: true, WorkItems: []string{}},
		},
	}
}

// TestEditsRoundTrip checks edits -> document -> edits -> document: the host
// reads back the same edit it wrote, so a document it builds is one it accepts.
func TestEditsRoundTrip(t *testing.T) {
	t.Parallel()
	cases := roundTripCases()
	for i := range cases {
		tc := &cases[i]
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			checkRoundTrip(t, tc, &DraftFacts{EffortIDs: levels})
		})
	}
}

func checkRoundTrip(t *testing.T, tc *roundTripCase, facts *DraftFacts) {
	t.Helper()
	built := buildOK(t, tc.base, &tc.edits, facts)
	if !built.Changed {
		t.Fatal("the case changes nothing")
	}
	read, err := EditsFromDocument([]byte(built.Document))
	if err != nil {
		t.Fatalf("EditsFromDocument(%s): %v", built.Document, err)
	}
	if got, want := normalizedEdits(read), normalizedEdits(&tc.want); !reflect.DeepEqual(got, want) {
		t.Errorf("read back %+v\nwant      %+v", got, want)
	}
	if again := buildOK(t, tc.base, read, facts); again.Document != built.Document {
		t.Errorf("rebuilt %s\nwant    %s", again.Document, built.Document)
	}
	if verifyErr := VerifyDocument(tc.base, facts, built.Document); verifyErr != nil {
		t.Errorf("VerifyDocument: %v", verifyErr)
	}
}

// normalizedEdits trims the nil and empty differences a comparison ignores.
func normalizedEdits(e *DraftEdits) DraftEdits {
	out := *e
	if len(out.Roles) == 0 {
		out.Roles = nil
	}
	if len(out.Removed) == 0 {
		out.Removed = nil
	}
	if len(out.Added) == 0 {
		out.Added = nil
	}
	if len(out.TaskWorkItems) == 0 {
		out.TaskWorkItems = nil
	}
	if len(out.TaskRepos) == 0 {
		out.TaskRepos = nil
	}
	if out.WorkItemsSet && out.WorkItems == nil {
		out.WorkItems = []string{}
	}
	return out
}

func TestEditsFromDocumentRefusesWhatTheCardNeverWrites(t *testing.T) {
	t.Parallel()
	for _, doc := range []string{
		`{"version":2}`,
		`{"version":1,"unknown":true}`,
		`{"version":1,"roles":[{"name":"x","vendor":"codex"}]}`,
		`{"version":1,"roles":[{"name":"x","permission":"write"}]}`,
		`{"version":1,"task_budgets":[{"task_id":"a","budget":{}}]}`,
		`{"version":1,"accounts":[{"role":"a","account":"b"}]}`,
		`not json`,
	} {
		if _, err := EditsFromDocument([]byte(doc)); err == nil {
			t.Errorf("EditsFromDocument(%s) accepted", doc)
		}
	}
}

// TestDocumentIsTheClientsDocument pins the bytes of one document that
// exercises every field against what the desktop client's own builder wrote
// for the same edit (JSON.stringify of its edit document), including text that
// a stricter JSON encoder would escape.
func TestDocumentIsTheClientsDocument(t *testing.T) {
	t.Parallel()
	got := buildOK(t, draftFixture(), &DraftEdits{
		Roles:     []RoleChoice{{Name: roleUI, Model: ptr("gpt-5-mini")}},
		Removed:   []string{roleAPI},
		Added:     []AddedAgent{{Role: roleDocs, Goal: "a < b && c > d \u2028 é"}},
		MaxAgents: ptr(8), MaxDurationSeconds: ptr(0),
		WorkItemsSet: true, WorkItems: []string{itemP1Lower},
		TaskWorkItems: []TaskWorkItemChoice{{TaskID: roleUI, WorkItem: itemP3Lower}},
		Base:          ptr(branchMain),
	}, nil)
	want := `{"version":1,"roles":[{"name":"ui","model":"gpt-5-mini"}],"remove_tasks":["api"],"add_tasks":[{"id":"added-1","parent_task_id":"lead","team_role":"member","role":"docs","goal":"a < b && c > d ` + "\u2028" + ` é","write_scope":[],"deliverable":"report"}],"team_budget":{"max_agents":8},"work_items":["PROJ-1"],"task_work_items":[{"task_id":"ui","work_item":"PROJ-3"}],"base":"main"}`
	if got.Document != want {
		t.Errorf("document = %s\nwant       %s", got.Document, want)
	}
	if _, err := DecodeEditSet([]byte(got.Document)); err != nil {
		t.Errorf("the host's own decoder refuses the document: %v", err)
	}
}

func TestRawLineSeparatorsKeepsEscapedBackslashes(t *testing.T) {
	t.Parallel()
	if got := rawLineSeparators(`"\\u2028 \u2029"`); got != "\"\\\\u2028 \u2029\"" {
		t.Errorf("an escaped backslash was read as an escape: %q", got)
	}
}

// TestDocumentTextMatchesJSONStringify pins how text is written to what the
// desktop builder's JSON.stringify wrote for the same goal (expected values
// generated with node).
func TestDocumentTextMatchesJSONStringify(t *testing.T) {
	t.Parallel()
	cases := []struct{ name, goal, want string }{
		{"quotes and backslashes", "say \"hi\" \\ back", `say \"hi\" \\ back`},
		{"a literal escape text", `literal \u2028 text`, `literal \\u2028 text`},
		{"non-BMP characters", "😀 𝒳", "😀 𝒳"},
		{
			"control and special characters", "x\t \n \r \b \f \u0000 \u0001 \u001f \u007f \u00a0 \ufeff \ufffe",
			`x\t \n \r \b \f \u0000 \u0001 \u001f ` + "\u007f \u00a0 \ufeff \ufffe",
		},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got := buildOK(t, draftFixture(), &DraftEdits{Added: []AddedAgent{{Role: roleDocs, Goal: tc.goal}}}, nil)
			want := `{"version":1,"add_tasks":[{"id":"added-1","parent_task_id":"lead","team_role":"member","role":"docs","goal":"` + tc.want + `","write_scope":[],"deliverable":"report"}]}`
			if got.Document != want {
				t.Errorf("document = %q\nwant       %q", got.Document, want)
			}
		})
	}
}
