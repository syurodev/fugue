package appwin

import (
	"encoding/json"
	"image"
	"testing"
	"time"

	"gioui.org/gpu/headless"

	"github.com/syurodev/fugue/pkg/client"

	"github.com/syurodev/fugue/ui/internal/glwin"
	"github.com/syurodev/fugue/ui/internal/hostconn"
	"github.com/syurodev/fugue/ui/internal/shottest"
	"github.com/syurodev/fugue/ui/internal/vault"
)

const (
	shotMemoryList        = "memory-list"
	shotMemoryListFilters = "memory-list-filters"
	shotMemoryDetail      = "memory-detail"
	shotMemoryImportDiff  = "memory-import-diff"
)

const (
	testMemEntry1 = "mem-1"
	testMemEntry2 = "mem-2"
	testMemItem1  = "item-1"
	shotLight100  = "light-ui100"
	shotDark100   = "dark-ui100"
	shotLight125  = "light-ui125"
	shotDark125   = "dark-ui125"
)

func memoryShotSpecs() []shotSpec {
	scenes := []string{shotMemoryList, shotMemoryListFilters, shotMemoryDetail, shotMemoryImportDiff}
	modes := []struct {
		label   string
		light   bool
		uiScale float32
	}{
		{shotLight100, true, 1.0},
		{shotDark100, false, 1.0},
		{shotLight125, true, 1.25},
		{shotDark125, false, 1.25},
	}
	specs := make([]shotSpec, 0, len(scenes)*len(modes))
	for _, scene := range scenes {
		for _, m := range modes {
			specs = append(specs, shotSpec{
				name:    scene + "-" + m.label,
				scene:   scene,
				light:   m.light,
				uiScale: m.uiScale,
			})
		}
	}
	return specs
}

func sampleMemoryEntries() []client.MemoryEntry {
	t0 := time.Date(2026, 11, 28, 12, 0, 0, 0, time.UTC)
	return []client.MemoryEntry{
		{
			ID:          testMemEntry1,
			WorkspaceID: testSettingsWSID,
			Kind:        client.MemoryKindFact,
			Label:       "vault-argon2-params",
			Summary:     "Host vault uses Argon2id and XChaCha20-Poly1305.",
			Body:        "Master Password unlocks the host vault via Argon2id key derivation and XChaCha20-Poly1305.",
			Keywords:    []string{"vault", "argon2id", "encryption"},
			AnchorStatuses: []client.MemoryAnchorStatus{
				{RootName: testMainRoot, RelPath: "internal/vault/vault.go", ContentHash: "abc123", Freshness: client.MemoryFreshnessFresh},
			},
			Author:    client.MemoryAuthorUser,
			Verified:  true,
			Validity:  client.MemoryValidityValid,
			Revision:  3,
			UpdatedAt: t0,
			Freshness: client.MemoryFreshnessFresh,
		},
		{
			ID:          testMemEntry2,
			WorkspaceID: testSettingsWSID,
			Kind:        client.MemoryKindConvention,
			Label:       "ui-test-fuguegate",
			Summary:     "Wrap ui tests in fuguegate exclusive, never bare go test.",
			Body:        "UI tests require go run ./cmd/fuguegate exclusive -- go -C ui test ...",
			Keywords:    []string{"tests", "fuguegate"},
			AnchorStatuses: []client.MemoryAnchorStatus{
				{RootName: testMainRoot, RelPath: "AGENTS.md", ContentHash: "def456", Freshness: client.MemoryFreshnessStale},
			},
			Author:    client.MemoryAuthorAgent,
			Verified:  false,
			Validity:  client.MemoryValidityValid,
			Revision:  1,
			UpdatedAt: t0,
			Freshness: client.MemoryFreshnessStale,
		},
	}
}

func buildMemoryShotScreens(t *testing.T, scene string) *screens {
	t.Helper()
	entries := sampleMemoryEntries()
	fc := &fakeAppMemoryClient{
		entries: entries,
		history: []client.MemoryHistoryEntry{
			{Revision: 1, Op: client.MemoryOpAdd, Author: client.MemoryAuthorAgent, Summary: "Initial note", WrittenAt: entries[0].UpdatedAt.Add(-time.Hour)},
			{Revision: 2, Op: client.MemoryOpVerify, Author: client.MemoryAuthorUser, Summary: "Verified by user", WrittenAt: entries[0].UpdatedAt.Add(-30 * time.Minute)},
			{Revision: 3, Op: client.MemoryOpUpdate, Author: client.MemoryAuthorUser, Summary: entries[0].Summary, WrittenAt: entries[0].UpdatedAt},
		},
	}
	sc := buildTestMemoryScreens(t, fc)
	sc.applyVaultDelivery(mustVaultSnapshot(t, vault.Status{State: client.VaultStateUnlocked, Revision: 1, Incarnation: "inc-mem-shot"}))
	snap, err := json.Marshal(client.MemoryTopicSnapshot{Unverified: map[string]int{testSettingsWSID: 1}})
	if err != nil {
		t.Fatal(err)
	}
	sc.applyMemoryDelivery(hostconn.Update{Topic: topicMemory, Snapshot: &client.Snapshot{State: snap}})

	mv := sc.memoryViewFor(testSettingsWSID)
	mv.loaded = true
	mv.entries = entries

	switch scene {
	case shotMemoryListFilters:
		mv.kindFilter = client.MemoryKindFact
		mv.verifiedFilter = "false"
		mv.filterBar.OpenPopover()
	case shotMemoryDetail:
		e := entries[1]
		e.Revision = 3
		mv.selected = &e
		mv.history = fc.history
		mv.mode = memModeDetail
	case shotMemoryImportDiff:
		mv.loadPreview(shotImportPreviewFixture(&entries[0]), []byte("raw"), "alpha-memory.md")
	}

	openVisibleSlot(sc, SlotRef{Kind: KindMemory, ID: testSettingsWSID})
	return sc
}

func shotImportPreviewFixture(localEntry *client.MemoryEntry) *client.MemoryImportPreview {
	local := *localEntry
	imported := local
	imported.Summary = "Host vault uses Argon2id (64 MiB) and XChaCha20-Poly1305."
	imported.Revision = 5
	return &client.MemoryImportPreview{
		PreviewID:     "prev-shot-1",
		WorkspaceName: testRawWSName,
		Items: []client.MemoryImportPreviewItem{
			{
				ItemID:        testMemItem1,
				EntryID:       local.ID,
				Label:         local.Label,
				Class:         client.MemoryImportClassConflict,
				DefaultChoice: client.MemoryImportChoiceTakeImported,
				Local:         &local,
				Imported:      &imported,
			},
			{
				ItemID:        "item-2",
				EntryID:       "mem-3",
				Label:         "new-convention",
				Class:         client.MemoryImportClassAdd,
				DefaultChoice: client.MemoryImportChoiceTakeImported,
			},
		},
	}
}

func renderMemoryShot(t *testing.T, win *headless.Window, spec shotSpec) *image.RGBA {
	t.Helper()
	return renderAppShot(t, win, spec, buildMemoryShotScreens(t, spec.scene))
}

func TestMemorySlotShots(t *testing.T) {
	t.Parallel()
	win, err := glwin.Open(shotWindowW, shotWindowH)
	if err != nil {
		t.Fatalf("open headless window: %v", err)
	}
	rendered := map[string]*image.RGBA{}
	for _, spec := range memoryShotSpecs() {
		img := renderMemoryShot(t, win, spec)
		shottest.Compare(t, spec.name, img)
		if isUniformRGBA(img) {
			t.Fatalf("memory shot %s is blank/uniform", spec.name)
		}
		rendered[spec.name] = img
	}
	for _, scene := range []string{shotMemoryList, shotMemoryListFilters, shotMemoryDetail, shotMemoryImportDiff} {
		if !imagesDifferRGBA(rendered[scene+"-"+shotLight100], rendered[scene+"-"+shotDark100]) {
			t.Fatalf("%s light and dark shots are identical", scene)
		}
	}
}
