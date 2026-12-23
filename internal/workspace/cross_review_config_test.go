package workspace

import (
	"path/filepath"
	"testing"
)

// FUG-587: turning a role's cross review off in the file is a policy change and
// waits for the user like every other role edit (Q-64).
func TestOutOfBandCrossReviewOffWaitsForConfirmation(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	f := newTestFixture(t)
	ws, repo := createTestWorkspaceWithRepo(t, f, "oob-cross-review")

	base := "name = \"oob-cross-review\"\n[[roots]]\nname = \"main\"\npath = \"" +
		filepath.ToSlash(repo) + "\"\naccess = \"rw\"\n\n[[roles]]\nname = \"coder\"\nvendor = \"codex\"\npermission = \"write\"\n"
	testWriteFile(t, f.paths.ConfigPath(ws.ID), []byte(base+"cross_review = true\n"))
	_, loaded, err := f.svc.GetEffectiveConfig(ctx, ws.ID, nil)
	if err != nil {
		t.Fatalf("GetEffectiveConfig: %v", err)
	}
	if _, confirmErr := f.svc.ConfirmWorkspaceConfig(ctx, ws.ID, loaded.ConfigHash); confirmErr != nil {
		t.Fatalf("ConfirmWorkspaceConfig: %v", confirmErr)
	}

	testWriteFile(t, f.paths.ConfigPath(ws.ID), []byte(base))
	eff, pending, err := f.svc.GetEffectiveConfig(ctx, ws.ID, nil)
	if err != nil {
		t.Fatalf("GetEffectiveConfig after the edit: %v", err)
	}
	if !pending.PendingPolicyConfirmation {
		t.Fatalf("turning cross review off applied without confirmation: %+v", pending)
	}
	if len(eff.Roles) != 1 || !eff.Roles[0].CrossReview {
		t.Fatalf("unconfirmed edit applied: %+v", eff.Roles)
	}
}
