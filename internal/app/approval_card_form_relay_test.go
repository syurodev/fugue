package app

import (
	"fmt"
	"testing"

	"github.com/syurodev/fugue/internal/vendoradapter/codex"
)

// A secret question reaches the card through the real codex relay path, and
// its secret form names the session's workspace (FUG-419).
func TestRelayedSecretQuestionCardNamesTheSessionWorkspace(t *testing.T) {
	t.Parallel()
	f := newCodexRelayFixture(t)
	sub := f.subscribeInteractions(t)
	frame := fmt.Sprintf(`{"id":701,"method":%q,"params":{"threadId":%q,"turnId":"t-1","itemId":"ask-ws","isBlocking":true,"questions":[{"id":"q-sec","header":"Token","question":"Enter API token","isOther":true,"isSecret":true}]}}`,
		codex.MethodRequestUserInput, fakeCodexThreadID)
	f.sendServerRequestTurn(t, "codex-secret-ws-turn", frame)

	view := awaitRequested(t, sub)
	if view.WorkspaceID != f.workspaceID {
		t.Fatalf("view workspace = %q, want %q", view.WorkspaceID, f.workspaceID)
	}
	card := BuildApprovalCard(&view)
	if len(card.Questions) != 1 || card.Questions[0].SecretForm == nil || card.Questions[0].SecretForm.WorkspaceID != f.workspaceID {
		t.Fatalf("secret form: %+v", card.Questions)
	}
	if card.Cancel == nil || card.Cancel.Outcome != tDenied {
		t.Fatalf("relayed question offers denied, not cancelled: %+v", card.Cancel)
	}
}
