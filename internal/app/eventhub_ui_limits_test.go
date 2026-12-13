package app

import (
	"context"
	"errors"
	"strconv"
	"testing"
)

func (h *EventHub) topicCountForTest() int {
	h.mu.Lock()
	defer h.mu.Unlock()
	return len(h.topics)
}

func uiTestWorkspace(i int) string { return "workspace-" + strconv.Itoa(i) }

func TestUIAE12DeniedSubscriptionsCreateNoTopic(t *testing.T) {
	t.Parallel()
	hub := NewEventHub(testAppIncarnation)
	for i := range 1000 {
		principal := string(KindCLI)
		if i%2 == 0 {
			principal = PrincipalSession
		}
		if _, err := subscribeUI(t, hub, principal, uiTopicName(uiTestWorkspace(i))); !errors.Is(err, ErrSubscriptionDenied) {
			t.Fatalf("principal %q: %v, want denied", principal, err)
		}
	}
	if n := hub.topicCountForTest(); n != 0 {
		t.Fatalf("%d topics left behind by denied subscriptions, want none", n)
	}
}

func TestUIAE12LazyUITopicsAreCapped(t *testing.T) {
	t.Parallel()
	hub := NewEventHub(testAppIncarnation)
	subs := make([]*Subscription, 0, maxUITopics)
	for i := range maxUITopics {
		subs = append(subs, mustSubscribeUI(t, hub, uiTestWorkspace(i)))
	}
	if _, err := subscribeUI(t, hub, string(KindApp), uiTopicName(uiTestWorkspace(maxUITopics))); !errors.Is(err, ErrSubscriptionDenied) {
		t.Fatalf("topic %d: %v, want denied by the cap", maxUITopics+1, err)
	}
	// An existing topic still takes subscribers, and a freed slot is reusable.
	mustSubscribeUI(t, hub, uiTestWorkspace(0))
	subs[1].Close()
	mustSubscribeUI(t, hub, uiTestWorkspace(maxUITopics))
}

func TestUIAE12UITopicIsRemovedWithItsLastSubscriber(t *testing.T) {
	t.Parallel()
	hub := NewEventHub(testAppIncarnation)
	first, second := mustSubscribeUI(t, hub, uiTestWorkspace(1)), mustSubscribeUI(t, hub, uiTestWorkspace(1))
	first.Close()
	if n := hub.topicCountForTest(); n != 1 {
		t.Fatalf("%d topics after the first close, want 1", n)
	}
	second.Close()
	if n := hub.topicCountForTest(); n != 0 {
		t.Fatalf("%d topics after the last close, want none", n)
	}
	if n := hub.PublishUI(uiTestWorkspace(1), []byte("{}")); n != 0 {
		t.Fatalf("publish reached %d windows of a removed topic", n)
	}
}

func TestUIAE12PublishRefusesTheUINamespaceAndATopicWithoutARing(t *testing.T) {
	t.Parallel()
	hub := NewEventHub(testAppIncarnation)
	mustSubscribeUI(t, hub, uiTestWorkspace(1))
	if _, err := hub.Publish(uiTopicName(uiTestWorkspace(1)), Event{Type: "x"}); !errors.Is(err, ErrEventTopicInvalid) {
		t.Fatalf("Publish to a ui topic = %v, want ErrEventTopicInvalid", err)
	}
	const bare = "test.no-ring"
	if err := hub.register(bare, &eventTopic{name: bare, kind: topicEphemeral, snapshot: func(context.Context) ([]byte, error) { return []byte("{}"), nil }}); err != nil {
		t.Fatal(err)
	}
	if _, err := hub.Publish(bare, Event{Type: "x"}); err != nil {
		t.Fatalf("Publish to a topic with no ring = %v, want a plain fan-out", err)
	}
}

func TestUIAE12DeliveredCountsOnlyWindowsThatTookTheEvent(t *testing.T) {
	t.Parallel()
	hub := NewEventHub(testAppIncarnation)
	mustSubscribeUI(t, hub, uiTestWorkspace(1))
	for i := range subscriberQueueCap {
		if n := hub.PublishUI(uiTestWorkspace(1), []byte("{}")); n != 1 {
			t.Fatalf("publish %d reached %d windows, want 1", i, n)
		}
	}
	// The window never reads, so its queue is full: the event is refused and
	// the agent must hear no_window, not delivered.
	if n := hub.PublishUI(uiTestWorkspace(1), []byte("{}")); n != 0 {
		t.Fatalf("publish to a full window reached %d, want 0", n)
	}
}
