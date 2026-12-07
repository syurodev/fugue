package claude

import (
	"context"
	"errors"
	"strings"
	"sync"
	"testing"

	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendor"
)

// storedTitleSoNoTimerIsArmed is the stored title a test gives a session whose
// fake clock it counts timers on: a session with a title never asks for one, so
// the title request's own timer cannot change the count.
const storedTitleSoNoTimerIsArmed = "Named earlier"

// errVendorRefused stands for the failure of a title request.
var errVendorRefused = errors.New("vendor refused")

// titleFixture is a titler wired to a scripted vendor: every ask is recorded
// and answered from the queued answers, every emitted title is recorded.
type titleFixture struct {
	titler *sessionTitler
	asks   chan string
	titles chan string

	mu      sync.Mutex
	answers []titleAnswer
}

type titleAnswer struct {
	title string
	err   error
}

func newTitleFixture(t *testing.T, stored string, answers ...titleAnswer) *titleFixture {
	t.Helper()
	f := &titleFixture{asks: make(chan string, 8), titles: make(chan string, 8), answers: answers}
	f.titler = newSessionTitler(func(_ context.Context, description string) (string, error) {
		f.asks <- description
		f.mu.Lock()
		defer f.mu.Unlock()
		if len(f.answers) == 0 {
			return "", nil
		}
		next := f.answers[0]
		f.answers = f.answers[1:]
		return next.title, next.err
	}, func(title string) { f.titles <- title }, stored)
	t.Cleanup(f.titler.close)
	return f
}

func (f *titleFixture) wantAsk(t *testing.T, want string) {
	t.Helper()
	if got := testutil.Await(t, f.asks); got != want {
		t.Fatalf("asked with %q, want %q", got, want)
	}
}

func (f *titleFixture) wantTitle(t *testing.T, want string) {
	t.Helper()
	if got := testutil.Await(t, f.titles); got != want {
		t.Fatalf("published title %q, want %q", got, want)
	}
}

// settle waits until no generation runs, so a test can assert that nothing
// more was asked or published.
func (f *titleFixture) settle(t *testing.T) {
	t.Helper()
	f.titler.tasks.Wait()
	select {
	case got := <-f.asks:
		t.Fatalf("unexpected title request %q", got)
	default:
	}
	select {
	case got := <-f.titles:
		t.Fatalf("unexpected published title %q", got)
	default:
	}
}

func TestTitleIsAskedAtThePromptAndPublished(t *testing.T) {
	t.Parallel()
	f := newTitleFixture(t, "", titleAnswer{title: "Bloom filter\nfalse positives"})
	f.titler.promptSent(t.Context(), "  How do bloom filters get false positives?  ")
	f.wantAsk(t, "How do bloom filters get false positives?")
	f.wantTitle(t, "Bloom filter false positives")
	// The turn end of that prompt, and the next prompts, never ask again.
	f.titler.assistantText("Because of hash collisions.")
	f.titler.turnEnded(t.Context())
	f.titler.promptSent(t.Context(), "and how do I size one for a million keys?")
	f.settle(t)
}

func TestShortPromptDoesNotAskButTheTurnEndDoes(t *testing.T) {
	t.Parallel()
	f := newTitleFixture(t, "", titleAnswer{title: "Greeting"})
	f.titler.promptSent(t.Context(), "hi")
	f.settle(t)
	f.titler.assistantText("Hello! How can I help you today?")
	f.titler.turnEnded(t.Context())
	f.wantAsk(t, "hi\nHello! How can I help you today?")
	f.wantTitle(t, "Greeting")
}

func TestTurnEndWithTooLittleTextDoesNotAsk(t *testing.T) {
	t.Parallel()
	f := newTitleFixture(t, "")
	f.titler.promptSent(t.Context(), "hi")
	f.titler.assistantText("yo")
	f.titler.turnEnded(t.Context())
	f.settle(t)
}

func TestTurnEndDoesNotAskAgainAfterThePromptAsked(t *testing.T) {
	t.Parallel()
	f := newTitleFixture(t, "", titleAnswer{})
	f.titler.promptSent(t.Context(), "explain the borrow checker please")
	f.wantAsk(t, "explain the borrow checker please")
	f.titler.tasks.Wait()
	f.titler.assistantText("It tracks ownership of values.")
	f.titler.turnEnded(t.Context())
	f.settle(t)
}

func TestNullAnswerReleasesTheLatchSoTheNextPromptAsks(t *testing.T) {
	t.Parallel()
	f := newTitleFixture(t, "", titleAnswer{}, titleAnswer{title: "Borrow checker"})
	f.titler.promptSent(t.Context(), "explain the borrow checker please")
	f.wantAsk(t, "explain the borrow checker please")
	f.titler.tasks.Wait()
	f.titler.promptSent(t.Context(), "and lifetimes in structs?")
	f.wantAsk(t, "and lifetimes in structs?")
	f.wantTitle(t, "Borrow checker")
}

func TestFailedAnswerIsSilentAndReleasesTheLatch(t *testing.T) {
	t.Parallel()
	f := newTitleFixture(t, "", titleAnswer{err: errVendorRefused}, titleAnswer{title: "Second try"})
	f.titler.promptSent(t.Context(), "explain the borrow checker please")
	f.wantAsk(t, "explain the borrow checker please")
	f.titler.tasks.Wait()
	select {
	case got := <-f.titles:
		t.Fatalf("a failed answer published %q", got)
	default:
	}
	f.titler.promptSent(t.Context(), "explain lifetimes in structs")
	f.wantAsk(t, "explain lifetimes in structs")
	f.wantTitle(t, "Second try")
}

func TestAnswerThatSanitisesToNothingReleasesTheLatch(t *testing.T) {
	t.Parallel()
	f := newTitleFixture(t, "", titleAnswer{title: " \n\t "}, titleAnswer{title: "Real"})
	f.titler.promptSent(t.Context(), "explain the borrow checker please")
	f.wantAsk(t, "explain the borrow checker please")
	f.titler.tasks.Wait()
	f.titler.promptSent(t.Context(), "explain lifetimes in structs")
	f.wantAsk(t, "explain lifetimes in structs")
	f.wantTitle(t, "Real")
}

func TestStoredTitleLatchesFromTheStart(t *testing.T) {
	t.Parallel()
	f := newTitleFixture(t, "Named by the user")
	f.titler.promptSent(t.Context(), "explain the borrow checker please")
	f.titler.assistantText("It tracks ownership of values.")
	f.titler.turnEnded(t.Context())
	f.settle(t)
}

func TestAnnouncedTitleLatches(t *testing.T) {
	t.Parallel()
	f := newTitleFixture(t, "")
	f.titler.adopt()
	f.titler.promptSent(t.Context(), "explain the borrow checker please")
	f.settle(t)
}

func TestResetClearsTheStateAndDropsAnAnswerInFlight(t *testing.T) {
	t.Parallel()
	release := make(chan struct{})
	published := make(chan string, 4)
	asked := make(chan string, 4)
	titler := newSessionTitler(func(_ context.Context, description string) (string, error) {
		asked <- description
		<-release
		return "stale", nil
	}, func(title string) { published <- title }, "")
	t.Cleanup(titler.close)

	titler.promptSent(t.Context(), "explain the borrow checker please")
	<-asked
	titler.reset()
	close(release)
	titler.tasks.Wait()
	select {
	case got := <-published:
		t.Fatalf("an answer from before the reset published %q", got)
	default:
	}
	// After the reset the session asks again, from fresh text only.
	titler.promptSent(t.Context(), "a brand new conversation")
	if got := <-asked; got != "a brand new conversation" {
		t.Fatalf("asked with %q after the reset", got)
	}
}

func TestTitleContextKeepsTheTrailingWindowOnARuneBoundary(t *testing.T) {
	t.Parallel()
	long := strings.Repeat("é", maxTitleContext)
	got := appendTitleContext("start", long)
	if len(got) > maxTitleContext {
		t.Fatalf("context is %d bytes, cap is %d", len(got), maxTitleContext)
	}
	if strings.Contains(got, "start") || !strings.HasSuffix(got, "é") || strings.ContainsRune(got, '�') {
		t.Fatalf("context = %q, want only trailing whole runes", got)
	}
}

func TestPromptWithoutTextIsNotAsked(t *testing.T) {
	t.Parallel()
	f := newTitleFixture(t, "")
	f.titler.promptSent(t.Context(), "")
	f.settle(t)
}

// observeTitleFlow feeds the titler from observations: assistant text builds
// the context, a conversation_reset notice resets, a turn end asks.
func TestObserveTitleFlowDrivesTheTitler(t *testing.T) {
	t.Parallel()
	f := newTitleFixture(t, "", titleAnswer{title: "From the turn end"})
	s := &Session{titles: f.titler}
	f.titler.promptSent(t.Context(), "hi")
	assistant := transcript.Item{Kind: transcript.AssistantMessage, Content: transcript.AssistantMessageContent{Text: "Hello there, friend!"}}
	s.observeTitleFlow(t.Context(), &Observation{Records: []transcript.Item{assistant}})
	f.settle(t)
	s.observeTitleFlow(t.Context(), &Observation{TurnEnd: &vendor.TurnEnd{}})
	f.wantAsk(t, "hi\nHello there, friend!")
	f.wantTitle(t, "From the turn end")

	reset := transcript.Item{Kind: transcript.Notice, Metadata: transcript.NoticeMetadata{Level: noticeLevelInfo, Code: noticeCodeConversationReset}}
	s.observeTitleFlow(t.Context(), &Observation{Records: []transcript.Item{reset}})
	f.titler.promptSent(t.Context(), "a brand new conversation")
	f.wantAsk(t, "a brand new conversation")
}

func TestTitleChangedFrameMapsToTheTitle(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s1")
	obs, err := n.Normalize([]byte(`{"type":"system","subtype":"session_title_changed","title":"  Fix\nthe bug  ","session_id":"x"}`))
	if err != nil {
		t.Fatal(err)
	}
	if obs.Title != "Fix the bug" || len(obs.Records) != 0 {
		t.Fatalf("obs = %+v, want only the title", obs)
	}
}
