package appwin

import (
	"testing"

	"github.com/syurodev/fugue/pkg/client"
)

// The two model menu scenes (FUG-125): the menu open with search text over two
// vendors' lists, and the menu with a signed-out vendor, one that is not
// installed and one whose list is refreshing and long enough for "More models".

func shotModelList(vendor string) client.VendorModels {
	if vendor == client.VendorCodex {
		return client.VendorModels{Models: []client.VendorModel{
			{ID: "gpt-5.2", Label: "GPT-5.2 (1M context)", IsDefault: true},
			{ID: "gpt-5.2-codex", Label: "GPT-5.2 Codex"},
			{ID: "gpt-5.1-mini", Label: "GPT-5.1 Mini"},
		}}
	}
	return client.VendorModels{Models: []client.VendorModel{
		{ID: "default", Label: menuTestDefaultLbl, IsDefault: true},
		{ID: "claude-opus-4-5", Label: "Opus 4.5"},
		{ID: draftTestSonnetModel, Label: "Sonnet 4.5 (1M context)"},
		{ID: "claude-haiku-4-5", Label: "Haiku 4.5"},
	}}
}

func setupModelMenuSearch(t *testing.T, sc *screens) {
	t.Helper()
	sc.composer.applyProbeResult([]client.VendorProbe{
		{Vendor: client.VendorClaude, Version: draftTestClaudeVersion, VersionTested: true, Login: client.AccountLoginLoggedIn, Capability: client.Capability{Effort: true}},
		{Vendor: client.VendorCodex, Version: draftTestCodexVersion, VersionTested: true, Login: client.AccountLoginLoggedIn},
	}, nil)
	sc.applyModelsResults([]modelsResult{
		{Vendor: client.VendorClaude, Models: shotModelList(client.VendorClaude)},
		{Vendor: client.VendorCodex, Models: shotModelList(client.VendorCodex)},
	})
	sc.composer.draft.modelMenu.Open()
	sc.composer.draft.modelMenu.SetQuery("1m")
}

func setupModelMenuStates(t *testing.T, sc *screens) {
	t.Helper()
	// No recents, so the vendor groups open at the top of the list.
	sc.sidebar.ApplyList(client.SessionList{})
	sc.composer.draft.model = draftTestSonnetModel
	list := shotModelList(client.VendorClaude)
	list.Models = list.Models[:3]
	list.Refreshing = true
	sc.applyModelsResults([]modelsResult{
		{Vendor: client.VendorClaude, Models: list},
		{Vendor: client.VendorCodex, Models: shotModelList(client.VendorCodex)},
	})
	sc.composer.draft.modelMenu.Open()
}
