package workspace

import (
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

func TestTasksKeyPrefixLayeringAndValidation(t *testing.T) {
	t.Parallel()

	t2, err := decodeTier2TOML("config.toml", []byte("[tasks]\nkey_prefix = \"GLOB\"\n"), "/home/u")
	if err != nil {
		t.Fatalf("decodeTier2TOML: %v", err)
	}
	t3, err := decodeTier3TOML("fugue.toml", []byte("name = \"My App\"\n[tasks]\nkey_prefix = \"PAY1\"\n"), "/home/u")
	if err != nil {
		t.Fatalf("decodeTier3TOML: %v", err)
	}
	base := DefaultConfig("/home/u/.fugue", "ws-1")
	eff := mergeConfigs(&base, &t2, &t3, nil, "/home/u")
	if eff.Tasks.KeyPrefix != "PAY1" {
		t.Fatalf("KeyPrefix = %q, want PAY1", eff.Tasks.KeyPrefix)
	}
	if eff.Provenance["tasks.key_prefix"] != TierWorkspace {
		t.Fatalf("provenance = %v, want TierWorkspace", eff.Provenance["tasks.key_prefix"])
	}

	invalid := []string{"", "pay", "1ABC", "TOOLONG1", "A-B", "A_B"}
	for _, p := range invalid {
		vErr := ValidateConfig(TierWorkspace, []byte("[tasks]\nkey_prefix = \""+p+"\"\n"))
		if CodeOf(vErr) != ErrConfigInvalid {
			t.Fatalf("prefix %q: CodeOf = %q, want %q (err=%v)", p, CodeOf(vErr), ErrConfigInvalid, vErr)
		}
	}

	patched, err := PatchTOML([]byte("name = \"app\"\n"), []ConfigPatch{
		{DottedKey: "tasks.key_prefix", Op: PatchOpSet, Value: "FUG"},
	})
	if err != nil {
		t.Fatalf("PatchTOML: %v", err)
	}
	if err := ValidateConfig(TierWorkspace, patched); err != nil {
		t.Fatalf("patched ValidateConfig: %v", err)
	}
}

func TestTHE06WorkitemsJiraConfigValidAndActivityOnlyMine(t *testing.T) {
	t.Parallel()

	validTOML := `
[workitems.jira]
sites = ["acme.atlassian.net"]
projects = ["PROJ", "OPS_1"]
mine_jql = 'project in (PROJ, OPS_1) AND assignee = currentUser()'
fields = ["Vendor Assignee", "Sprint"]

[[workitems.jira.mcp_tools]]
match = "mcp__*atlassian*__getJiraIssue"
key_input = "issueIdOrKey"
`
	t2, err := decodeTier2TOML("config.toml", []byte(validTOML), "/home/u")
	if err != nil {
		t.Fatalf("decodeTier2TOML valid: %v", err)
	}
	base := DefaultConfig("/home/u/.fugue", "ws-1")
	eff := mergeConfigs(&base, &t2, nil, nil, "/home/u")
	want := WorkitemsJiraConfig{
		Sites:    []string{"acme.atlassian.net"},
		Projects: []string{"PROJ", "OPS_1"},
		MineJQL:  "project in (PROJ, OPS_1) AND assignee = currentUser()",
		Fields:   []string{"Vendor Assignee", "Sprint"},
		MCPTools: []WorkitemsMCPToolConfig{{Match: "mcp__*atlassian*__getJiraIssue", KeyInput: "issueIdOrKey"}},
	}
	if diff := cmp.Diff(want, eff.Workitems.Jira); diff != "" {
		t.Fatalf("Workitems.Jira mismatch (-want +got):\n%s", diff)
	}

	// Omitted mine_jql is valid (Mine is activity-only, TH-E06).
	noJQL := "[workitems.jira]\nsites = [\"acme.atlassian.net\"]\nprojects = [\"PROJ\"]\n"
	t2NoJQL, err := decodeTier2TOML("config.toml", []byte(noJQL), "/home/u")
	if err != nil {
		t.Fatalf("decodeTier2TOML without mine_jql: %v", err)
	}
	effNoJQL := mergeConfigs(&base, &t2NoJQL, nil, nil, "/home/u")
	if effNoJQL.Workitems.Jira.MineJQL != "" {
		t.Fatalf("MineJQL = %q, want empty", effNoJQL.Workitems.Jira.MineJQL)
	}
}

func TestWorkitemsJiraConfigSplitErrors(t *testing.T) {
	t.Parallel()

	// Structural errors keep workspace.config_invalid.
	structural := []struct {
		name string
		tier Tier
		raw  string
	}{
		{"unknown_key", TierGlobal, "[workitems.jira]\nunknown = 1\n"},
		{"wrong_type", TierGlobal, "[workitems.jira]\nsites = \"acme.atlassian.net\"\n"},
		{"rejected_in_tier3", TierWorkspace, "[workitems.jira]\nsites = [\"acme.atlassian.net\"]\n"},
	}
	for _, tc := range structural {
		t.Run("structural/"+tc.name, func(t *testing.T) {
			t.Parallel()
			err := ValidateConfig(tc.tier, []byte(tc.raw))
			if CodeOf(err) != ErrConfigInvalid {
				t.Fatalf("CodeOf = %q, want %q (err=%v)", CodeOf(err), ErrConfigInvalid, err)
			}
		})
	}

	// Semantic errors return workitems.config_invalid with no partial apply.
	semantic := []struct {
		name string
		raw  string
	}{
		{"empty_mine_jql_after_trim", "[workitems.jira]\nsites = [\"acme.atlassian.net\"]\nmine_jql = \"   \\t\"\n"},
		{"invalid_project_lowercase", "[workitems.jira]\nprojects = [\"proj\"]\n"},
		{"invalid_project_too_short", "[workitems.jira]\nprojects = [\"A\"]\n"},
		{"invalid_project_dash", "[workitems.jira]\nprojects = [\"PR-1\"]\n"},
		{"empty_mcp_match", "[workitems.jira]\n[[workitems.jira.mcp_tools]]\nmatch = \"  \"\nkey_input = \"key\"\n"},
		{"empty_mcp_key_input", "[workitems.jira]\n[[workitems.jira.mcp_tools]]\nmatch = \"mcp__*\"\nkey_input = \"\"\n"},
		{"site_with_scheme", "[workitems.jira]\nsites = [\"https://acme.atlassian.net\"]\n"},
		{"site_with_path", "[workitems.jira]\nsites = [\"acme.atlassian.net/jira\"]\n"},
		{"site_with_port", "[workitems.jira]\nsites = [\"acme.atlassian.net:443\"]\n"},
		{"site_empty", "[workitems.jira]\nsites = [\"\"]\n"},
	}
	for _, tc := range semantic {
		t.Run("semantic/"+tc.name, func(t *testing.T) {
			t.Parallel()
			err := ValidateConfig(TierGlobal, []byte(tc.raw))
			if errcode.CodeOf(err) != errcode.WorkitemsConfigInvalid {
				t.Fatalf("errcode.CodeOf = %q, want %q (err=%v)", errcode.CodeOf(err), errcode.WorkitemsConfigInvalid, err)
			}
			if CodeOf(err) != Code(errcode.WorkitemsConfigInvalid) {
				t.Fatalf("workspace.CodeOf = %q, want %q", CodeOf(err), errcode.WorkitemsConfigInvalid)
			}
		})
	}
}

func TestIsBareHostPinnedCases(t *testing.T) {
	t.Parallel()
	cases := []struct {
		host string
		want bool
	}{
		{"acme.atlassian.net", true},
		{"jira.internal", true},
		{"", false},
		{"https://acme.atlassian.net", false},
		{"acme.atlassian.net/jira", false},
		{"acme.atlassian.net:443", false},
		{"user@acme.atlassian.net", false},
		{".acme.atlassian.net", false},
	}
	for _, tc := range cases {
		if got := isBareHost(tc.host); got != tc.want {
			t.Fatalf("isBareHost(%q) = %v, want %v", tc.host, got, tc.want)
		}
	}
}
