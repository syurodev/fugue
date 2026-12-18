package vendor

import (
	"testing"

	"github.com/google/go-cmp/cmp"
)

// Ported from desktop/src/renderer/modules/session/composer/commandMenuModel.test.ts
// (rankNames and buildMenu). The slash token, pickedEdit, moveActive and key
// handling are text and focus editing and stay in the client.

func vendorList() []SlashCommand {
	return []SlashCommand{
		{Name: "/compact", Description: "Free up context"},
		{Name: cmdReview},
		{Name: cmdSwarm, Description: cmdSwarmDesc},
		{Name: cmdRecompile},
		{Name: cmdInit},
	}
}

func fugueList() []FugueCommandEntry {
	return []FugueCommandEntry{{Name: "/fugue:team"}, {Name: "/fugue:account", Available: true}}
}

func names(rows []CommandRow) []string {
	out := make([]string, 0, len(rows))
	for _, r := range rows {
		out = append(out, r.Name)
	}
	return out
}

func groupIDs(m CommandMenu) []string {
	out := make([]string, 0, len(m.Groups))
	for _, g := range m.Groups {
		out = append(out, g.ID)
	}
	return out
}

func fugueGroup(t *testing.T, m CommandMenu) CommandMenuGroup {
	t.Helper()
	for _, g := range m.Groups {
		if g.ID == CommandGroupFugue {
			return g
		}
	}
	t.Fatal("no fugue group")
	return CommandMenuGroup{}
}

func TestRankNames(t *testing.T) {
	t.Parallel()
	id := func(s string) string { return s }
	cases := []struct {
		name  string
		items []string
		query string
		want  []string
	}{
		{"starts-with first, then contains, vendor order in each tier", []string{cmdCompact, cmdReview, cmdSwarm, cmdRecompile, cmdInit}, "com", []string{cmdCompact, cmdRecompile}},
		{"tiers keep their order", []string{"xa", "ab", "ya", "aa"}, "a", []string{"ab", "aa", "xa", "ya"}},
		{"case is ignored", []string{"Compact"}, "COM", []string{"Compact"}},
		{"an empty query lists everything", []string{"a", "b"}, "", []string{"a", "b"}},
		{"no match lists nothing", []string{"a", "b"}, "zzz", nil},
	}
	for _, tc := range cases {
		if diff := cmp.Diff(tc.want, rankNames(tc.items, id, tc.query)); diff != "" {
			t.Errorf("%s (-want +got):\n%s", tc.name, diff)
		}
	}
}

func TestBuildCommandMenuGroups(t *testing.T) {
	t.Parallel()
	m := BuildCommandMenu(vendorList(), fugueList(), true, "", CommandMenuOptions{})
	if diff := cmp.Diff([]string{"vendor", "fugue"}, groupIDs(m)); diff != "" {
		t.Fatalf("groups (-want +got):\n%s", diff)
	}
	if diff := cmp.Diff([]string{cmdCompact, cmdReview, cmdSwarm, cmdRecompile, cmdInit}, names(m.Groups[0].Rows)); diff != "" {
		t.Fatalf("vendor rows, with the slash dropped (-want +got):\n%s", diff)
	}
	if m.Groups[0].Label != "Commands" || m.Groups[1].Label != "Fugue" {
		t.Fatalf("labels = %q, %q", m.Groups[0].Label, m.Groups[1].Label)
	}
	if got := groupIDs(BuildCommandMenu(vendorList(), fugueList(), true, "fugue:t", CommandMenuOptions{})); !cmp.Equal(got, []string{"fugue"}) {
		t.Errorf("fugue:t groups = %v", got)
	}
	if got := groupIDs(BuildCommandMenu(vendorList(), fugueList(), true, "swa", CommandMenuOptions{})); !cmp.Equal(got, []string{"vendor"}) {
		t.Errorf("swa groups = %v", got)
	}
}

func TestBuildCommandMenuDisabledReasons(t *testing.T) {
	t.Parallel()
	type row struct {
		Name     string
		Disabled bool
		Reason   string
	}
	cases := []struct {
		name string
		opts CommandMenuOptions
		want []row
	}{
		{"an unavailable command names no spec id", CommandMenuOptions{}, []row{{cmdFugueTeam, true, "Not available yet"}, {cmdFugueAcct, false, ""}}},
		{"mid prompt", CommandMenuOptions{MidPrompt: true}, []row{{cmdFugueTeam, true, "Only at the start of the prompt"}, {cmdFugueAcct, true, "Only at the start of the prompt"}}},
		{"a draft pane", CommandMenuOptions{Draft: true}, []row{{cmdFugueTeam, true, reasonDraft}, {cmdFugueAcct, true, reasonDraft}}},
		{"a draft pane mid prompt keeps the draft reason", CommandMenuOptions{Draft: true, MidPrompt: true}, []row{{cmdFugueTeam, true, reasonDraft}, {cmdFugueAcct, true, reasonDraft}}},
	}
	for _, tc := range cases {
		var got []row
		for _, r := range fugueGroup(t, BuildCommandMenu(vendorList(), fugueList(), true, "fugue:", tc.opts)).Rows {
			got = append(got, row{r.Name, r.Disabled, r.Reason})
		}
		if diff := cmp.Diff(tc.want, got); diff != "" {
			t.Errorf("%s (-want +got):\n%s", tc.name, diff)
		}
	}
	for _, r := range BuildCommandMenu(vendorList(), fugueList(), true, "com", CommandMenuOptions{MidPrompt: true}).Groups[0].Rows {
		if r.Disabled {
			t.Errorf("vendor command %q must stay pickable mid prompt", r.Name)
		}
	}
}

func TestBuildCommandMenuWithoutList(t *testing.T) {
	t.Parallel()
	if diff := cmp.Diff(CommandMenu{}, BuildCommandMenu(nil, nil, false, "", CommandMenuOptions{})); diff != "" {
		t.Errorf("a session without a list shows nothing (-want +got):\n%s", diff)
	}
	want := CommandMenu{Note: "Commands load after the first send", Show: true}
	if diff := cmp.Diff(want, BuildCommandMenu(nil, nil, false, "co", CommandMenuOptions{Draft: true})); diff != "" {
		t.Errorf("a draft without a list says so (-want +got):\n%s", diff)
	}
	draft := BuildCommandMenu(vendorList(), fugueList(), true, "", CommandMenuOptions{Draft: true})
	if draft.Note != "from last session" || !draft.Show {
		t.Errorf("draft menu = %+v", draft)
	}
	if note := BuildCommandMenu(vendorList(), fugueList(), true, "", CommandMenuOptions{}).Note; note != "" {
		t.Errorf("session menu note = %q, want none", note)
	}
	if BuildCommandMenu(vendorList(), fugueList(), true, "zzz", CommandMenuOptions{Draft: true}).Show {
		t.Error("a draft menu closes when the remembered list has no match")
	}
}

func TestBuildCommandMenuRowsArePlainText(t *testing.T) {
	t.Parallel()
	g := BuildCommandMenu(vendorList(), fugueList(), true, "", CommandMenuOptions{}).Groups
	got := make([][2]string, 0, len(g[0].Rows))
	for _, r := range g[0].Rows {
		got = append(got, [2]string{r.Name, r.Description})
	}
	want := [][2]string{{cmdCompact, "Free up context"}, {cmdReview, ""}, {cmdSwarm, cmdSwarmDesc}, {cmdRecompile, ""}, {cmdInit, ""}}
	if diff := cmp.Diff(want, got); diff != "" {
		t.Errorf("descriptions (-want +got):\n%s", diff)
	}
	for _, r := range g[1].Rows {
		if r.Description != "" {
			t.Errorf("fugue row %q has a description", r.Name)
		}
	}
	if BuildCommandMenu(vendorList(), fugueList(), true, "preview", CommandMenuOptions{}).Show {
		t.Error("a word in a description never matches")
	}
	hostile := []SlashCommand{{Name: "<img src=x onerror=1>", Description: "**bold** <b>x</b>"}, {Name: "**bold**"}}
	rows := BuildCommandMenu(hostile, nil, true, "", CommandMenuOptions{}).Groups[0].Rows
	if diff := cmp.Diff([]string{"<img src=x onerror=1>", "**bold**"}, names(rows)); diff != "" || rows[0].Description != "**bold** <b>x</b>" {
		t.Errorf("hostile rows = %+v", rows)
	}
}
