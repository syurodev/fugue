package claude

import (
	"fmt"
	"strings"
	"testing"
	"unicode/utf8"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/vendor"
)

// plainCommands lists names with no description, the shape of a list whose
// initialize answer carried none.
func plainCommands(names ...string) []vendor.SlashCommand {
	out := make([]vendor.SlashCommand, 0, len(names))
	for _, name := range names {
		out = append(out, vendor.SlashCommand{Name: name})
	}
	return out
}

func feedFixture(t *testing.T, n *Normalizer, name string) []Observation {
	t.Helper()
	lines := readFixture(t, name)
	obs := make([]Observation, 0, len(lines))
	for _, line := range lines {
		o, err := n.Normalize(line)
		if err != nil {
			t.Fatalf("normalize %s: %v", line, err)
		}
		obs = append(obs, o)
	}
	return obs
}

// The recorded 2.1.346 initialize answer carries a description per command and
// a shorter menuDescription on some; init lists the names. The joined list
// keeps the vendor order, drops terminal-only commands, prefers the menu text
// and cuts a long description at the cap.
func TestSlashCommandDescriptionsComeFromTheInitializeAnswer(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	obs := feedFixture(t, n, "commands-2.1.346-initialize.jsonl")
	got := n.SlashCommands()
	if diff := cmp.Diff([]string{"example-plugin:review", commandCompact, "clear", "code-review", "no-description"}, commandNames(got)); diff != "" {
		t.Fatalf("names (-want +got):\n%s", diff)
	}
	if init := obs[1].Init; init == nil || !cmp.Equal(init.SlashCommands, got) {
		t.Fatalf("the Init observation carries %+v, want the same joined list as SlashCommands()", obs[1].Init)
	}
	byName := map[string]string{}
	for _, c := range got {
		byName[c.Name] = c.Description
	}
	if want := "Free up context by summarizing the conversation so far"; byName["compact"] != want {
		t.Errorf("compact = %q, want %q", byName["compact"], want)
	}
	if want := "Review the current diff or a PR for bugs"; byName["code-review"] != want {
		t.Errorf("code-review = %q, want the menuDescription %q", byName["code-review"], want)
	}
	long := byName["example-plugin:review"]
	if utf8.RuneCountInString(long) > vendor.MaxDescriptionRunes || !strings.HasSuffix(long, "…") || !strings.HasPrefix(long, "Example plugin command whose") {
		t.Errorf("long description = %q, want a cut to at most %d runes", long, vendor.MaxDescriptionRunes)
	}
	if byName["no-description"] != "" {
		t.Errorf("a command the answer does not describe has %q, want none", byName["no-description"])
	}
}

func commandNames(cmds []vendor.SlashCommand) []string {
	names := make([]string, 0, len(cmds))
	for _, c := range cmds {
		names = append(names, c.Name)
	}
	return names
}

// system/commands_changed lists names; a command that was described by the
// initialize answer keeps its description across the refresh.
func TestCommandsChangedKeepsKnownDescriptions(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	feedFixture(t, n, "commands-2.1.346-initialize.jsonl")
	feedLine(t, n, `{"type":"system","subtype":"commands_changed","slash_commands":["clear","new-skill","exit"],"terminal_slash_commands":["exit"]}`)
	want := []vendor.SlashCommand{
		{Name: "clear", Description: "Start a new session with empty context; loops carry over, and the old one stays in /resume"},
		{Name: "new-skill"},
	}
	if diff := cmp.Diff(want, n.SlashCommands()); diff != "" {
		t.Fatalf("refreshed list (-want +got):\n%s", diff)
	}
}

// The answer can come after system/init: the descriptions then fill the
// list already recorded.
func TestLateInitializeAnswerFillsDescriptions(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	feedLine(t, n, `{"type":"system","subtype":"init","session_id":"s","model":"m","permissionMode":"default","slash_commands":["compact","other"]}`)
	feedLine(t, n, `{"type":"control_response","response":{"subtype":"success","request_id":"req-1","response":{"commands":[{"name":"/compact","description":"Free up\ncontext\u202e"}]}}}`)
	want := []vendor.SlashCommand{{Name: "compact", Description: "Free up context"}, {Name: "other"}}
	if diff := cmp.Diff(want, n.SlashCommands()); diff != "" {
		t.Fatalf("late answer (-want +got):\n%s", diff)
	}
}

// An answer whose commands are plain names (the redacted 2.1.331 shape, older
// builds) or another shape carries no description and must not break the
// answer's other fields, the permission mode among them.
func TestCommandsWithoutDescriptionsKeepTheAnswerReadable(t *testing.T) {
	t.Parallel()
	for name, commands := range map[string]string{
		"plain names":  `["compact","clear"]`,
		"wrong shape":  `{"compact":"x"}`,
		"json null":    jsonNull,
		"bad entries":  `[1,2]`,
		"empty object": `[{}]`,
	} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			n := NewNormalizer("s")
			feedLine(t, n, `{"type":"system","subtype":"init","session_id":"s","model":"m","permissionMode":"default","slash_commands":["compact"]}`)
			obs := feed(t, n, fmt.Sprintf(`{"type":"control_response","response":{"subtype":"success","request_id":"req-1","response":{"commands":%s,"current_permission_mode":"plan"}}}`, commands))
			if obs.ControlResponse == nil || obs.PermissionMode != "plan" {
				t.Fatalf("answer = %+v, mode %q, want a routed answer in plan mode", obs.ControlResponse, obs.PermissionMode)
			}
			if diff := cmp.Diff(plainCommands("compact"), n.SlashCommands()); diff != "" {
				t.Fatalf("list (-want +got):\n%s", diff)
			}
		})
	}
}

// A list longer than the read bound costs bounded work and still describes
// the commands inside it.
func TestCommandEntryListIsBounded(t *testing.T) {
	t.Parallel()
	var b strings.Builder
	for i := range maxCommandEntries + 5 {
		if i > 0 {
			b.WriteByte(',')
		}
		fmt.Fprintf(&b, `{"name":"c%d","description":"d%d"}`, i, i)
	}
	n := NewNormalizer("s")
	feedLine(t, n, fmt.Sprintf(`{"type":"system","subtype":"init","session_id":"s","model":"m","permissionMode":"default","slash_commands":["c0","c%d"]}`, maxCommandEntries+1))
	feedLine(t, n, `{"type":"control_response","response":{"subtype":"success","request_id":"req-1","response":{"commands":[`+b.String()+`]}}}`)
	want := []vendor.SlashCommand{{Name: "c0", Description: "d0"}, {Name: fmt.Sprintf("c%d", maxCommandEntries+1)}}
	if diff := cmp.Diff(want, n.SlashCommands()); diff != "" {
		t.Fatalf("bounded list (-want +got):\n%s", diff)
	}
}
