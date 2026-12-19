package app

import (
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/interaction"
)

type relayedRiskCase struct {
	name      string
	detail    string
	envTag    string
	risk      string
	wantLevel string
	wantTone  string
	wantCare  bool
}

func assertRelayedRiskCases(t *testing.T, cases []relayedRiskCase) {
	t.Helper()
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			v := PendingInteractionView{
				Kind:            string(interaction.KindConfirm),
				Tool:            tBash,
				Risk:            tc.risk,
				EnvTag:          tc.envTag,
				Detail:          tc.detail,
				OfferedOutcomes: []string{string(interaction.OutcomeAnswered)},
				Options:         []InteractionOption{{ID: testAllow, Label: tAllowLabel}},
			}
			got := BuildApprovalCard(&v)
			if got.Risk.Level != tc.wantLevel || got.Risk.Tone != tc.wantTone || got.Risk.Careful != tc.wantCare {
				t.Fatalf("risk=%+v want level=%s tone=%s careful=%v", got.Risk, tc.wantLevel, tc.wantTone, tc.wantCare)
			}
		})
	}
}

func TestApprovalCardRelayedRiskShell(t *testing.T) {
	t.Parallel()
	const high = CardRiskHigh
	assertRelayedRiskCases(t, []relayedRiskCase{
		{name: "rm -rf", detail: `{"command":"rm -rf /tmp/build"}`, wantLevel: high, wantTone: CardToneDanger, wantCare: true},
		{name: "rm -fr", detail: `{"command":"rm -fr dist"}`, wantLevel: high, wantTone: CardToneDanger, wantCare: true},
		{name: "rm -r -f", detail: `{"command":"rm -r -f dist"}`, wantLevel: high, wantTone: CardToneDanger, wantCare: true},
		{name: "mkfs", detail: `{"command":"mkfs.ext4 /dev/sdb1"}`, wantLevel: high, wantTone: CardToneDanger, wantCare: true},
		{name: "dd if", detail: `{"command":"dd if=/dev/zero of=/dev/sdb"}`, wantLevel: high, wantTone: CardToneDanger, wantCare: true},
		{name: "chmod -R 777", detail: `{"command":"chmod -R 777 ."}`, wantLevel: high, wantTone: CardToneDanger, wantCare: true},
		{name: "git reset hard", detail: `{"command":"git reset --hard HEAD~1"}`, wantLevel: high, wantTone: CardToneDanger, wantCare: true},
		{name: "git push force", detail: `{"command":"git push --force origin main"}`, wantLevel: high, wantTone: CardToneDanger, wantCare: true},
		{name: "git push -f", detail: `{"command":"git push -f"}`, wantLevel: high, wantTone: CardToneDanger, wantCare: true},
		{name: "git clean -fd", detail: `{"command":"git clean -fd"}`, wantLevel: high, wantTone: CardToneDanger, wantCare: true},
		{name: "sudo", detail: `{"command":"sudo apt update"}`, wantLevel: high, wantTone: CardToneDanger, wantCare: true},
		{name: "fork bomb", detail: `{"command":":(){ :|:& };:"}`, wantLevel: high, wantTone: CardToneDanger, wantCare: true},
		{name: "curl", detail: `{"command":"curl https://example.com"}`, wantLevel: high, wantTone: CardToneDanger, wantCare: true},
		{name: "wget", detail: `{"command":"wget https://example.com/a"}`, wantLevel: high, wantTone: CardToneDanger, wantCare: true},
		{name: "nc", detail: `{"command":"nc 10.0.0.1 4444"}`, wantLevel: high, wantTone: CardToneDanger, wantCare: true},
		{name: "ssh", detail: `{"command":"ssh user@host"}`, wantLevel: high, wantTone: CardToneDanger, wantCare: true},
		{name: "scp", detail: `{"command":"scp a b:/tmp"}`, wantLevel: high, wantTone: CardToneDanger, wantCare: true},
		{name: "rsync", detail: `{"command":"rsync -av src/ dst/"}`, wantLevel: high, wantTone: CardToneDanger, wantCare: true},
		{name: "chained curl", detail: `{"command":"cd /tmp && curl https://example.com"}`, wantLevel: high, wantTone: CardToneDanger, wantCare: true},
		{name: "pipe to sh", detail: `{"command":"cat install.txt | sh"}`, wantLevel: high, wantTone: CardToneDanger, wantCare: true},
		{name: "pipe to bash", detail: `{"command":"echo hi | /bin/bash"}`, wantLevel: high, wantTone: CardToneDanger, wantCare: true},
	})
}

func TestApprovalCardRelayedRiskPaths(t *testing.T) {
	t.Parallel()
	const (
		high    = CardRiskHigh
		medium  = CardRiskMedium
		unknown = CardRiskUnknown
	)
	assertRelayedRiskCases(t, []relayedRiskCase{
		{name: "file_path tilde", detail: `{"file_path":"~/notes.md"}`, wantLevel: high, wantTone: CardToneDanger, wantCare: true},
		{name: "file_path /etc", detail: `{"file_path":"/etc/hosts"}`, wantLevel: high, wantTone: CardToneDanger, wantCare: true},
		{name: "file_path /usr", detail: `{"file_path":"/usr/local/bin/tool"}`, wantLevel: high, wantTone: CardToneDanger, wantCare: true},
		{name: "file_path traversal", detail: `{"file_path":"../outside.txt"}`, wantLevel: high, wantTone: CardToneDanger, wantCare: true},
		{name: "redirect to /etc", detail: `{"command":"echo x > /etc/profile"}`, wantLevel: high, wantTone: CardToneDanger, wantCare: true},
		{name: "mv traversal", detail: `{"command":"mv a ../../b"}`, wantLevel: high, wantTone: CardToneDanger, wantCare: true},
		{name: "git hooks file", detail: `{"file_path":".git/hooks/pre-commit"}`, wantLevel: high, wantTone: CardToneDanger, wantCare: true},
		{name: "ssh dir file", detail: `{"file_path":".ssh/authorized_keys"}`, wantLevel: high, wantTone: CardToneDanger, wantCare: true},
		{name: "dotfile .env", detail: `{"file_path":".env"}`, wantLevel: medium, wantTone: CardToneWarning, wantCare: false},
		{name: "dotfile .bashrc", detail: `{"file_path":"dir/.bashrc"}`, wantLevel: medium, wantTone: CardToneWarning, wantCare: false},
		{name: "dotfile with prod env", detail: `{"file_path":".env"}`, envTag: tProd, wantLevel: medium, wantTone: CardToneDanger, wantCare: true},
		{name: "touch dotfile", detail: `{"command":"touch .npmrc"}`, wantLevel: medium, wantTone: CardToneWarning, wantCare: false},
		{name: "raw command detail", detail: "rm -rf build", wantLevel: high, wantTone: CardToneDanger, wantCare: true},
		{name: "ls -l", detail: `{"command":"ls -l"}`, wantLevel: unknown, wantTone: CardToneInfo, wantCare: false},
		{name: "cat README", detail: `{"command":"cat README.md"}`, wantLevel: unknown, wantTone: CardToneInfo, wantCare: false},
		{name: "git status", detail: `{"command":"git status"}`, wantLevel: unknown, wantTone: CardToneInfo, wantCare: false},
		{name: "go test", detail: `{"command":"go test ./..."}`, wantLevel: unknown, wantTone: CardToneInfo, wantCare: false},
		{name: "explicit read kept", detail: `{"command":"rm -rf /"}`, risk: tRead, wantLevel: CardRiskLow, wantTone: CardToneInfo, wantCare: false},
	})
}

func TestApprovalCardMixedScriptDetection(t *testing.T) {
	t.Parallel()
	tests := []struct {
		name   string
		detail string
		want   bool
	}{
		{name: "cyrillic a in latin command", detail: `{"command":"c\u0430t README.md"}`, want: true},
		{name: "greek o in latin ident", detail: `{"command":"g\u03bf test"}`, want: true},
		{name: "cyrillic in hyphenated token", detail: `{"command":"run-\u0430pp"}`, want: true},
		{name: "combining strikethrough overlay", detail: `{"command":"rm\u0336 -rf ."}`, want: true},
		{name: "combining solidus overlay", detail: `{"command":"ls\u0338 /tmp"}`, want: true},
		{name: "enclosing overlay mark", detail: `{"command":"a\u20e5b"}`, want: true},
		{name: "strong rtl hebrew", detail: `{"command":"mv \u05d0 \u05d1"}`, want: true},
		{name: "strong rtl arabic", detail: `{"command":"echo \u0645\u0631\u062d\u0628\u0627"}`, want: true},
		{name: "pure latin", detail: `{"command":"echo hello world"}`, want: false},
		{name: "separate latin and cyrillic words", detail: `{"command":"echo Привет"}`, want: false},
		{name: "japanese han and hiragana", detail: `{"command":"echo 日本語テスト"}`, want: false},
		{name: "nfd accented latin", detail: `{"command":"echo cafe\u0301"}`, want: false},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			v := PendingInteractionView{
				Kind:   string(interaction.KindConfirm),
				Tool:   tBash,
				Detail: tc.detail,
			}
			got := BuildApprovalCard(&v)
			if got.MixedScript != tc.want {
				t.Fatalf("MixedScript=%v want %v for %q", got.MixedScript, tc.want, tc.detail)
			}
		})
	}
}

func TestApprovalCardEmojiJoinersAndAttacks(t *testing.T) {
	t.Parallel()
	const (
		escVS16 = `\u{FE0F}`
		escZWJ  = `\u{200D}`
	)
	tests := []struct {
		name       string
		input      string
		wantHidden bool
		wantKeep   string
	}{
		{name: "heart VS16", input: "echo \u2764\uFE0F", wantHidden: false, wantKeep: "\u2764\uFE0F"},
		{name: "airplane VS16", input: "echo \u2708\uFE0F", wantHidden: false, wantKeep: "\u2708\uFE0F"},
		{name: "woman technologist ZWJ", input: "echo \U0001F469\u200D\U0001F4BB", wantHidden: false, wantKeep: "\U0001F469\u200D\U0001F4BB"},
		{name: "heart on fire VS16 ZWJ", input: "echo \u2764\uFE0F\u200D\U0001F525", wantHidden: false, wantKeep: "\u2764\uFE0F\u200D\U0001F525"},
		{name: "double VS16 escaped", input: "echo \u2764\uFE0F\uFE0F", wantHidden: true, wantKeep: escVS16},
		{name: "double ZWJ escaped", input: "echo \U0001F469\u200D\u200D\U0001F4BB", wantHidden: true, wantKeep: escZWJ},
		{name: "standalone VS16", input: "\uFE0F", wantHidden: true, wantKeep: escVS16},
		{name: "VS16 after ASCII", input: "a\uFE0F", wantHidden: true, wantKeep: escVS16},
		{name: "standalone ZWJ", input: "\u200D", wantHidden: true, wantKeep: escZWJ},
		{name: "ZWJ between ASCII", input: "a\u200Db", wantHidden: true, wantKeep: escZWJ},
		{name: "trailing ZWJ", input: "\U0001F469\u200D", wantHidden: true, wantKeep: escZWJ},
		{name: "VS supplement U+E0100", input: "\U0001F600\U000E0100", wantHidden: true, wantKeep: `\u{E0100}`},
		{name: "VS supplement U+E01EF", input: "\U0001F600\U000E01EF", wantHidden: true, wantKeep: `\u{E01EF}`},
		{name: "VS15 U+FE0E", input: "\u2764\uFE0E", wantHidden: true, wantKeep: `\u{FE0E}`},
		{name: "BiDi override", input: "ls \u202E", wantHidden: true, wantKeep: `\u{202E}`},
		{name: "ZWSP", input: "ls\u200B", wantHidden: true, wantKeep: `\u{200B}`},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			out, hidden, _, _ := escapeText(tc.input, CardPreviewMaxBytes, true)
			if hidden != tc.wantHidden {
				t.Fatalf("escapeText hidden=%v want %v (out=%q)", hidden, tc.wantHidden, out)
			}
			if !strings.Contains(out, tc.wantKeep) {
				t.Fatalf("escapeText out=%q does not contain %q", out, tc.wantKeep)
			}
			jsonOut, jsonHidden, _ := displayJSONString(tc.input)
			if jsonHidden != tc.wantHidden {
				t.Fatalf("displayJSONString hidden=%v want %v (out=%q)", jsonHidden, tc.wantHidden, jsonOut)
			}
			if !strings.Contains(jsonOut, tc.wantKeep) {
				t.Fatalf("displayJSONString out=%q does not contain %q", jsonOut, tc.wantKeep)
			}
		})
	}
}

func TestApprovalCardHostWordingFields(t *testing.T) {
	t.Parallel()
	confirm := BuildApprovalCard(&PendingInteractionView{
		Kind: string(interaction.KindConfirm),
		Tool: tBash,
	})
	if confirm.AnsweringLabel != "Answering…" {
		t.Fatalf("confirm AnsweringLabel=%q", confirm.AnsweringLabel)
	}
	if confirm.TeamProposalNote != "" {
		t.Fatalf("confirm TeamProposalNote=%q want empty", confirm.TeamProposalNote)
	}

	proposal := BuildApprovalCard(&PendingInteractionView{
		Kind: string(interaction.KindQuestion),
		Tool: teamProposeToolName,
	})
	if proposal.AnsweringLabel != "Answering…" {
		t.Fatalf("proposal AnsweringLabel=%q", proposal.AnsweringLabel)
	}
	if proposal.TeamProposalNote != "Team proposals are not answered in the Inbox yet." {
		t.Fatalf("proposal TeamProposalNote=%q", proposal.TeamProposalNote)
	}

	secretCard := BuildApprovalCard(&PendingInteractionView{
		Kind: string(interaction.KindQuestion),
		Questions: []InteractionQuestion{
			{QuestionID: "q1", Prompt: "API key", Secret: true},
		},
	})
	if len(secretCard.Questions) != 1 || secretCard.Questions[0].SecretForm == nil {
		t.Fatalf("expected secret form")
	}
	sf := secretCard.Questions[0].SecretForm
	if sf.EnterModeLabel != "Enter value" || sf.SavedModeLabel != "Saved secret" {
		t.Fatalf("mode labels=%q / %q", sf.EnterModeLabel, sf.SavedModeLabel)
	}
	if sf.NoSavedSecretsText != "No saved secrets are available for this request." {
		t.Fatal("unexpected empty-picker wording on secret form")
	}
	if !strings.Contains(sf.RequirementText, "Pick a saved secret") || !strings.Contains(sf.RequirementText, "64 KiB") {
		t.Fatalf("unexpected RequirementText=%q", sf.RequirementText)
	}
}
