package claude

// Session titles (FUG-215, vendor-runtime §5.1.1). The CLI titles a new
// session with a small model but announces nothing on stdout, so the adapter
// asks with the generate_session_title control request: at the prompt, with
// the prompt text, and at the turn end, with the session's own text, when the
// prompt gave nothing to title from. The answer is vendor data: it is
// sanitised to one plain line before it leaves the adapter, and a failure or a
// null answer is silent and releases the latch so a later prompt asks again.

import (
	"context"
	"encoding/json"
	"strings"
	"sync"
	"time"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendor"
)

const (
	controlGenerateTitle  = "generate_session_title"
	titleRequestIDPrefix  = "req-title-"
	systemSubtypeTitleSet = "session_title_changed"
	// titleTimeout bounds one generation: a small-model call takes about two
	// seconds, and the answer never blocks a prompt or a turn.
	titleTimeout = 30 * time.Second
	// maxTitleContext is how much session text a title is generated from, the
	// same trailing window the CLI uses for its own titles.
	maxTitleContext = 1000
	// minTitleContext is the shortest text worth asking about: below it the
	// CLI answers null without calling the model.
	minTitleContext = 10
)

type wireGenerateTitleRequest struct {
	Subtype     string `json:"subtype"`
	Description string `json:"description"`
	Persist     bool   `json:"persist"`
}

type wireTitleAnswer struct {
	Title *string `json:"title"`
}

type wireTitleChanged struct {
	Title string `json:"title"`
}

// titleAsker asks the vendor for a title from a description; it returns the
// raw answer, empty when the vendor has none.
type titleAsker func(ctx context.Context, description string) (string, error)

// titleSink publishes a sanitised title toward the host.
type titleSink func(title string)

// sessionTitler holds one session's title state: the rolling text a title is
// generated from, the latch that makes the session ask once, and whether this
// prompt already asked.
type sessionTitler struct {
	ask  titleAsker
	emit titleSink

	mu      sync.Mutex
	settled bool
	// askedAtPrompt keeps the turn end from asking again for a prompt that
	// already asked: a prompt that yields no title gets one try.
	askedAtPrompt bool
	context       string
	// epoch counts resets, so an answer that lands after a reset is dropped.
	epoch  int
	closed bool
	tasks  sync.WaitGroup
}

// newSessionTitler returns a titler; stored is the title the host already
// keeps for a resumed session, which latches it so the CLI is never asked.
func newSessionTitler(ask titleAsker, emit titleSink, stored string) *sessionTitler {
	return &sessionTitler{ask: ask, emit: emit, settled: stored != ""}
}

// appendTitleContext keeps only the trailing maxTitleContext bytes of the
// rolling text, cut on a rune boundary.
func appendTitleContext(previous, text string) string {
	next := previous + text
	if len(next) <= maxTitleContext {
		return next
	}
	next = next[len(next)-maxTitleContext:]
	for len(next) > 0 && !utf8.RuneStart(next[0]) {
		next = next[1:]
	}
	return next
}

// promptSent records a prompt's text and, when the session has no title and
// the prompt is long enough, asks right away without waiting for the turn end.
func (t *sessionTitler) promptSent(ctx context.Context, text string) {
	t.mu.Lock()
	defer t.mu.Unlock()
	t.askedAtPrompt = false
	if t.settled || t.closed {
		return
	}
	t.context = appendTitleContext(t.context, "\n"+text+"\n")
	description := strings.TrimSpace(text)
	if utf8.RuneCountInString(description) < minTitleContext {
		return
	}
	t.askedAtPrompt = true
	t.startLocked(ctx, description)
}

// assistantText adds the assistant's own words to the text a title is
// generated from.
func (t *sessionTitler) assistantText(text string) {
	t.mu.Lock()
	defer t.mu.Unlock()
	if t.settled {
		return
	}
	t.context = appendTitleContext(t.context, text)
}

// turnEnded asks for a title from the session's own text when none exists and
// this turn's prompt did not ask.
func (t *sessionTitler) turnEnded(ctx context.Context) {
	t.mu.Lock()
	defer t.mu.Unlock()
	if t.settled || t.closed || t.askedAtPrompt {
		return
	}
	description := strings.TrimSpace(t.context)
	if utf8.RuneCountInString(description) < minTitleContext {
		return
	}
	t.startLocked(ctx, description)
}

// adopt latches a title the vendor announced itself.
func (t *sessionTitler) adopt() {
	t.mu.Lock()
	defer t.mu.Unlock()
	t.settled = true
	t.context = ""
}

// reset drops the title state on a conversation reset, so the next prompt
// asks afresh.
func (t *sessionTitler) reset() {
	t.mu.Lock()
	defer t.mu.Unlock()
	t.settled = false
	t.askedAtPrompt = false
	t.context = ""
	t.epoch++
}

// close stops new generations and waits for the ones running.
func (t *sessionTitler) close() {
	t.mu.Lock()
	t.closed = true
	t.mu.Unlock()
	t.tasks.Wait()
}

// startLocked latches the title and runs one generation in the background.
// The caller holds t.mu.
func (t *sessionTitler) startLocked(ctx context.Context, description string) {
	t.settled = true
	epoch := t.epoch
	t.tasks.Add(1)
	supervise.Go(context.WithoutCancel(ctx), "claude.session-title", func(taskCtx context.Context) error {
		defer t.tasks.Done()
		t.generate(taskCtx, description, epoch)
		return nil
	})
}

// generate asks, then publishes the title or releases the latch.
func (t *sessionTitler) generate(ctx context.Context, description string, epoch int) {
	raw, err := t.ask(ctx, description)
	title := ""
	if err == nil {
		title = vendor.SanitizeTitle(raw)
	}
	t.mu.Lock()
	if t.epoch != epoch {
		t.mu.Unlock()
		return
	}
	if title == "" {
		t.settled = false
		t.mu.Unlock()
		return
	}
	t.context = ""
	t.mu.Unlock()
	t.emit(title)
}

// askGenerateTitle sends generate_session_title and returns the title the
// vendor answered, empty for a null answer.
func (s *Session) askGenerateTitle(ctx context.Context, description string) (string, error) {
	got, err := s.requestControlWith(ctx, titleRequestIDPrefix, wireGenerateTitleRequest{
		Subtype: controlGenerateTitle, Description: description, Persist: true,
	}, titleTimeout, "session title request")
	if err != nil {
		return "", err
	}
	var answer wireTitleAnswer
	if json.Unmarshal(got.payload.raw, &answer) != nil {
		return "", errcode.New(errcode.FailedPrecondition, "claude returned no session title")
	}
	if answer.Title == nil {
		return "", nil
	}
	return *answer.Title, nil
}

// emitObservation hands the actor an observation the adapter produced itself
// rather than read from stdout. It never blocks past the session's closure and
// never sends on the closed channel: the reader closes it under the write lock.
func (s *Session) emitObservation(obs *Observation) {
	s.obsMu.RLock()
	defer s.obsMu.RUnlock()
	if s.obsClosed {
		return
	}
	select {
	case s.obsCh <- *obs:
	case <-s.closeNotify:
	}
}

// closeObservations closes the observation channel once no emitter is sending.
func (s *Session) closeObservations() {
	s.obsMu.Lock()
	defer s.obsMu.Unlock()
	s.obsClosed = true
	close(s.obsCh)
}

// observeTitleFlow feeds one normalized observation to the titler: the
// assistant's text, a conversation boundary, a title the CLI announced, and
// the turn end.
func (s *Session) observeTitleFlow(ctx context.Context, obs *Observation) {
	if obs.Title != "" {
		s.titles.adopt()
	}
	for i := range obs.Records {
		s.observeTitleRecord(&obs.Records[i])
	}
	if obs.TurnEnd != nil {
		s.titles.turnEnded(ctx)
	}
}

// observeTitleRecord feeds one recorded item to the titler.
func (s *Session) observeTitleRecord(rec *transcript.Item) {
	if content, ok := rec.Content.(transcript.AssistantMessageContent); ok && rec.Kind == transcript.AssistantMessage {
		s.titles.assistantText(content.Text)
		return
	}
	if meta, ok := rec.Metadata.(transcript.NoticeMetadata); ok && rec.Kind == transcript.Notice && meta.Code == noticeCodeConversationReset {
		s.titles.reset()
	}
}

// normalizeTitleChanged maps system/session_title_changed, which the CLI sends
// only in bridge mode: a usable title becomes the session's title, anything
// else is bookkeeping.
func (n *Normalizer) normalizeTitleChanged(line []byte, env *envelope) Observation {
	var w wireTitleChanged
	if json.Unmarshal(line, &w) != nil {
		return n.unsupported(env, "system/"+systemSubtypeTitleSet)
	}
	return Observation{Title: vendor.SanitizeTitle(w.Title)}
}
