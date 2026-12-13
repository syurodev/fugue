package app

import (
	"context"
	"errors"
	"strings"
	"testing"
)

func subscribeUI(t *testing.T, hub *EventHub, principal, topic string) (*Subscription, error) {
	t.Helper()
	sub, err := hub.Subscribe(t.Context(), SubscribeParams{Principal: principal, Topic: topic})
	if err == nil {
		t.Cleanup(sub.Close)
	}
	return sub, err
}

func mustSubscribeUI(t *testing.T, hub *EventHub, workspaceID string) *Subscription {
	t.Helper()
	sub, err := subscribeUI(t, hub, string(KindApp), uiTopicName(workspaceID))
	if err != nil {
		t.Fatal(err)
	}
	return sub
}

// nothingPending reports whether the subscription has no event waiting: the
// context is already done, so Next returns at once instead of blocking.
func nothingPending(sub *Subscription) bool {
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	_, ok := sub.Next(ctx)
	return !ok
}

func TestUIAE12UITopicIsAppOnlyWithAnEmptySnapshot(t *testing.T) {
	t.Parallel()
	hub := NewEventHub(testAppIncarnation)
	topic := uiTopicName("ws-1")
	for _, principal := range []string{string(KindTUI), string(KindCLI), string(KindAppBackground), PrincipalSession, "", "unknown"} {
		if _, err := subscribeUI(t, hub, principal, topic); !errors.Is(err, ErrSubscriptionDenied) {
			t.Errorf("principal %q subscribed to the ui topic: %v", principal, err)
		}
	}
	sub, err := subscribeUI(t, hub, string(KindApp), topic)
	if err != nil {
		t.Fatal(err)
	}
	state, seq, ok := sub.Snapshot()
	if !ok || string(state) != "{}" || seq != 0 {
		t.Fatalf("snapshot = %q, %d, %v, want an empty one at sequence 0", state, seq, ok)
	}
}

func TestUIAE12UITopicNamesAreWorkspaceIDsOnly(t *testing.T) {
	t.Parallel()
	hub := NewEventHub(testAppIncarnation)
	for _, name := range []string{"ui:", "ui", "ui: ws", "ui:ws/1", "ui:a:b", "ui:" + strings.Repeat("w", maxUIWorkspaceIDBytes+1), "UI:ws-1", "ui:é"} {
		if _, err := subscribeUI(t, hub, string(KindApp), name); !errors.Is(err, ErrSubscriptionDenied) {
			t.Errorf("subscribed to %q: %v", name, err)
		}
	}
	if len(hub.topics) != 0 {
		t.Fatalf("%d topics were created for refused names", len(hub.topics))
	}
	if _, err := subscribeUI(t, hub, string(KindApp), "ui:"+strings.Repeat("w", maxUIWorkspaceIDBytes)); err != nil {
		t.Fatalf("the longest id was refused: %v", err)
	}
}

// assertLateWindowsGetNoReplay checks that a window that subscribes
// afterwards, with or without a cursor, gets a fresh empty snapshot and no
// replay.
func assertLateWindowsGetNoReplay(t *testing.T, hub *EventHub) {
	t.Helper()
	topic := uiTopicName("ws-1")
	for _, cursor := range []*EventCursor{nil, {Topic: topic, Incarnation: testAppIncarnation, Sequence: 0}} {
		late, err := hub.Subscribe(t.Context(), SubscribeParams{Principal: string(KindApp), Topic: topic, Cursor: cursor})
		if err != nil {
			t.Fatal(err)
		}
		state, _, ok := late.Snapshot()
		if !ok || string(state) != "{}" || !nothingPending(late) {
			t.Fatalf("late window: snapshot %q (%v), replayed an event", state, ok)
		}
		late.Close()
	}
}

func TestUIAE12UITopicKeepsNothingForALateWindow(t *testing.T) {
	t.Parallel()
	hub := NewEventHub(testAppIncarnation)
	if n := hub.PublishUI("ws-1", []byte(`{"early":true}`)); n != 0 {
		t.Fatalf("publish with no topic reached %d windows", n)
	}
	first, second, other := mustSubscribeUI(t, hub, "ws-1"), mustSubscribeUI(t, hub, "ws-1"), mustSubscribeUI(t, hub, "ws-2")
	if n := hub.PublishUI("ws-1", []byte(`{"n":1}`)); n != 2 {
		t.Fatalf("publish reached %d windows, want the 2 of the workspace", n)
	}
	for i, sub := range []*Subscription{first, second} {
		ev, ok := sub.Next(t.Context())
		if !ok || ev.Type != EventUIRequest || string(ev.Payload) != `{"n":1}` || ev.Seq != 1 {
			t.Fatalf("window %d got %+v, %v", i, ev, ok)
		}
	}
	if !nothingPending(other) {
		t.Fatal("a window of another workspace received the request")
	}
	assertLateWindowsGetNoReplay(t, hub)
	// A closed window no longer counts.
	first.Close()
	second.Close()
	if n := hub.PublishUI("ws-1", []byte(`{"n":2}`)); n != 0 {
		t.Fatalf("publish reached %d windows after they closed", n)
	}
}

func TestUIAE12UITopicEndsWithTheHub(t *testing.T) {
	t.Parallel()
	hub := NewEventHub(testAppIncarnation)
	if _, err := subscribeUI(t, hub, string(KindApp), uiTopicName("ws-1")); err != nil {
		t.Fatal(err)
	}
	hub.EndStreams()
	if n := hub.PublishUI("ws-1", []byte("{}")); n != 0 {
		t.Fatalf("publish after the hub ended reached %d windows", n)
	}
	if _, err := subscribeUI(t, hub, string(KindApp), uiTopicName("ws-2")); err == nil {
		t.Fatal("subscribed after the hub ended")
	}
}
