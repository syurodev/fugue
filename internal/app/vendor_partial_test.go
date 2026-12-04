package app

import (
	"encoding/json"
	"testing"

	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vault"
	"github.com/syurodev/fugue/internal/vendoradapter/claude"
)

const streamedItemID = "msg-1-text-1"

// A vendor partial reaches the delta topic as the accumulated text under the
// id the adapter says the item will be recorded with, not as a fragment.
func runActorStreamsAccumulatedPartialUnderTheRecordedItemID(t *testing.T, v *vault.Service) {
	t.Helper()
	f := newTranscriptFixtureWithVault(t, v, nil)
	session := newActorTestSession()
	manager := mustNewVendorSessions(t, t.Context(), &VendorSessionDeps{
		Store: f.store, Transcripts: f.service, Adapter: actorTestAdapter{session: session}, Vault: f.vault,
		Clock: f.clock, IDs: ids.NewSequence("actor-item-"),
	})
	mustStartActorSession(t, manager)
	watch := subscribe(t, f.hub, TopicTranscriptDelta+testActorSessionID)
	session.observations <- claude.Observation{Partial: &claude.Partial{ItemID: streamedItemID, Kind: transcript.Reasoning, Text: "Hello, world"}}
	ev := nextEvent(t, watch)
	if ev.Type != EventTranscriptDelta || ev.Key != streamedItemID {
		t.Fatalf("delta event = %+v, want a delta for the recorded item id", ev)
	}
	var delta TranscriptTopicDelta
	if err := json.Unmarshal(ev.Payload, &delta); err != nil {
		t.Fatal(err)
	}
	if delta.ItemID != streamedItemID || delta.View.Text != "Hello, world" || delta.Kind != transcript.Reasoning {
		t.Fatalf("delta = %+v, want the accumulated text", delta)
	}
}
