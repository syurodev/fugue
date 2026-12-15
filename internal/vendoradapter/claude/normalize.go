package claude

// The stream-json normalizer: one pure state machine per session that turns
// each stdout line into transcript records, updates and session observations
// (transcript §4, vendor-runtime §6). It never writes storage, never reads a
// clock and never panics on vendor output: the vendor stream is untrusted
// data. Every event it does not map becomes a notice(unsupported_event) with
// the raw event reference — never a silent drop (TR-06, VR-08).

import (
	"encoding/json"
	"fmt"
	"log/slog"
	"slices"
	"strings"
	"sync"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendor"
)

// Update pairs the stored item with its next revision.
type Update = vendor.Update

// Init is the system/init observation: identity, model, permission mode and
// the vendor's own slash command list with the terminal-only commands hidden
// (vendor-runtime §5.1, §9).
type Init = vendor.Init

// Partial is one stream_event delta, exposed as data: the session actor wires
// it to the transcript delta topic (transcript §5, F9.9).
type Partial = vendor.Partial

// UsageData is the turn usage the result event reports.
type UsageData = vendor.UsageData

// TurnEnd closes the active turn: outcome, failure code, usage and the
// credential expiry the CLI reported, if any.
type TurnEnd = vendor.TurnEnd

// Window is one quota window of a rate_limit_event.
type Window = vendor.Window

// RateLimit carries the full rate_limit_event data for the future quota owner
// (F9.10); the normalizer only reports it, it never acts on quota.
type RateLimit = vendor.RateLimit

// ControlResponse answers a control request the adapter itself sent, matched
// by request id (vendor-runtime §5.1); the session routes it to the handshake.
type ControlResponse = vendor.ControlResponse

// Observation is everything one event normalized into.
type Observation = vendor.Observation

// Turn outcomes (vendor-runtime §10).
const (
	OutcomeCompleted = string(vendor.OutcomeCompleted)
	OutcomeFailed    = string(vendor.OutcomeFailed)
)

// statusNotice is the open system/status notice: the repeats of the same
// status revise it, and a compact_boundary turns a compacting one into the
// compacted row (FUG-242).
type statusNotice struct {
	item   transcript.Item
	status string
}

type unsupportedNotice struct {
	item  *transcript.Item
	count int
}

// streamBlock is one streaming text or thinking block: the id and kind its
// item will be recorded with and the text accumulated so far.
type streamBlock struct {
	id   string
	kind transcript.Kind
	text strings.Builder
}

// Normalizer is one session's stream state. The actor calls BeginTurn with the
// turn id it minted before sending the user line; events attach to the active
// turn and the result event closes it.
type Normalizer struct {
	mu         sync.Mutex
	logger     *slog.Logger
	session    string
	turn       string
	prevTurn   string
	vendorTurn string
	// sent is set by the first BeginTurn: until the host has sent something,
	// output without a turn is startup output (hooks wait for the first turn),
	// not a turn the vendor opened by itself.
	sent         bool
	sendTurns    map[string]string
	steerTurns   map[string]string
	turnFinished map[string]bool
	items        map[string]*transcript.Item
	msgCounts    map[string]int
	msgOrder     []string
	// released remembers recently released item ids (release.go).
	released releasedIDs
	// planID is the id of the one plan item still tracked.
	planID string
	// streams and streamOrdinals hold live text accumulation for the message
	// being streamed; they are dropped at block stop, message stop and turn end.
	streams            map[string]*streamBlock
	streamOrdinals     map[string]int
	unsupportedNotices map[string]*unsupportedNotice
	// published holds the change notices already shown in publishedTurn, by
	// repository, number and action (FUG-217); a turn change replaces it.
	published     map[string]struct{}
	publishedTurn string
	init          *Init
	// terminalCommands is the terminal-only list of the last system/init (or
	// commands_changed that carried one); frames without it reuse it.
	terminalCommands []string
	nested           int
	line             int
	// hooks holds the hook runs that started and have not answered yet, by
	// hook id; pendingHooks holds finished hook items that wait for the first
	// turn to exist (startup hooks run before the first send).
	hooks        map[string]*hookRun
	pendingHooks []transcript.Item
	// activity is the live state of the running turn and reported is the last
	// value an observation carried; they differ only inside one event.
	activity vendor.Activity
	reported vendor.Activity
	// compacted is the latest compacted notice; the summary that follows the
	// boundary extends it.
	compacted *compactedNotice
	// status is the open status notice; output, a blank status or a new
	// status ends it.
	status *statusNotice
	// retry is the session's single api_retry notice: repeats bump its counter
	// instead of adding rows (the unsupported-notice dedupe, TR-06 v0.4).
	retry *unsupportedNotice
	// controlData holds the decoded response payload of a control answer until
	// the session routes it to the waiter of its request id (FUG-187); the
	// entries live for the moment between decode and route.
	controlData map[string]controlPayload
	// commandDescriptions maps a command name to its cleaned description, from
	// the initialize answer; it can arrive before or after system/init.
	commandDescriptions map[string]string
	// subagentEvents counts the nested events each live Task subagent has
	// produced (FUG-188); the tally rides the observation and clears with the
	// turn, it is never stored.
	subagentEvents map[string]int
	// subagentRuns holds the run state of every subagent the stream started,
	// by tool_use id (FUG-238); it outlives the turn so a background
	// subagent's later frames still find their item.
	subagentRuns map[string]*subagentRun
	// parentSubagent maps nested subagent tool_use ids back to their owning
	// top-level subagent item id so recursive subagents attach cleanly.
	parentSubagent map[string]string
	// subagentAlias maps the tool_use id a resume (SendMessage) runs under to
	// the original subagent id; resumable keeps the ended subagents a resume
	// can reopen (subagent_resume.go, FUG-333).
	subagentAlias map[string]string
	resumable     resumableSubagents
	// inboundSuggestions holds the vendor's own permission suggestions of a
	// relayed can_use_tool until its answer scopes them to the session
	// (FUG-188); bounded and cleared on close.
	inboundSuggestions     map[string]string
	inboundSuggestionOrder []string
	// inboundAsks holds what the answer of a relayed AskUserQuestion needs
	// (FUG-321); bounded like the suggestions and cleared on close.
	inboundAsks     map[string]*askAnswerKey
	inboundAskOrder []string
	// authFailed is set while the vendor's sign-in is reported failing: a
	// repeated failure adds no second notice or account signal, and an
	// auth_status without an error clears it (FUG-189).
	authFailed bool
	// planExhausted is set when the last rate_limit_event rejected a window:
	// a following HTTP 429 is then the plan running out, not a passing limit.
	planExhausted bool
}

// NewNormalizer builds the per-session normalizer using the default logger.
func NewNormalizer(sessionID string) *Normalizer {
	return NewNormalizerWithLogger(sessionID, nil)
}

// NewNormalizerWithLogger builds the per-session normalizer with an explicit logger.
func NewNormalizerWithLogger(sessionID string, logger *slog.Logger) *Normalizer {
	return &Normalizer{
		logger:             logger,
		session:            sessionID,
		sendTurns:          map[string]string{},
		steerTurns:         map[string]string{},
		turnFinished:       map[string]bool{},
		items:              map[string]*transcript.Item{},
		msgCounts:          map[string]int{},
		streams:            map[string]*streamBlock{},
		streamOrdinals:     map[string]int{},
		unsupportedNotices: map[string]*unsupportedNotice{},
	}
}

func (n *Normalizer) effectiveLogger() *slog.Logger {
	if n.logger != nil {
		return n.logger
	}
	return slog.Default()
}

// RegisterSend records a send message UUID associated with a turn ID.
func (n *Normalizer) RegisterSend(turnID, uuid string) {
	n.mu.Lock()
	defer n.mu.Unlock()
	if n.sendTurns == nil {
		n.sendTurns = map[string]string{}
	}
	n.sendTurns[uuid] = turnID
}

// UnregisterSend removes a registered send message UUID on write failure.
func (n *Normalizer) UnregisterSend(uuid string) {
	n.mu.Lock()
	defer n.mu.Unlock()
	delete(n.sendTurns, uuid)
}

// RegisterSteer records a steer message UUID associated with a turn ID.
func (n *Normalizer) RegisterSteer(turnID, uuid string) {
	n.mu.Lock()
	defer n.mu.Unlock()
	if n.steerTurns == nil {
		n.steerTurns = map[string]string{}
	}
	n.steerTurns[uuid] = turnID
}

// UnregisterSteer removes a registered steer message UUID on write failure.
func (n *Normalizer) UnregisterSteer(uuid string) {
	n.mu.Lock()
	defer n.mu.Unlock()
	delete(n.steerTurns, uuid)
}

func (n *Normalizer) hasPendingSteers(turnID string) bool {
	for _, tID := range n.steerTurns {
		if tID == turnID {
			return true
		}
	}
	return false
}

// BeginTurn activates a turn; the actor calls it right before each Send.
func (n *Normalizer) BeginTurn(turnID string) {
	n.mu.Lock()
	defer n.mu.Unlock()
	n.prevTurn = n.turn
	n.turn = turnID
	n.sent = true
	if n.turnFinished != nil {
		delete(n.turnFinished, turnID)
	}
}

// RollbackTurn restores the normalizer turn to its previous state.
func (n *Normalizer) RollbackTurn() {
	n.mu.Lock()
	defer n.mu.Unlock()
	n.turn = n.prevTurn
	n.prevTurn = ""
	n.vendorTurn = ""
}

// openUnsolicitedTurn gives assistant output the vendor produces with no turn
// open (for example after a background task finished) a vendor-origin turn of
// its own, named after the frame's uuid. The result frame closes it like any
// turn. A frame without a uuid keeps the old behavior: nothing opens.
func (n *Normalizer) openUnsolicitedTurn(env *envelope) {
	if !n.sent || n.currentTurnID() != "" || !ids.IsUUID(env.UUID) {
		return
	}
	n.vendorTurn = "vendor-" + env.UUID
}

func (n *Normalizer) currentTurnID() string {
	if n.vendorTurn != "" {
		return n.vendorTurn
	}
	return n.turn
}

// SlashCommands returns the latest vendor slash command list, terminal-only
// commands hidden, vendor order kept (vendor-runtime §9).
func (n *Normalizer) SlashCommands() []vendor.SlashCommand {
	n.mu.Lock()
	defer n.mu.Unlock()
	if n.init == nil {
		return nil
	}
	return slices.Clone(n.init.SlashCommands)
}

// Normalize maps one stream-json line. A line that is not JSON at all is a
// protocol violation and fails typed; JSON the decoder does not recognize —
// wrong shapes included — becomes a notice(unsupported_event), never an error
// and never a panic.
func (n *Normalizer) Normalize(line []byte) (Observation, error) {
	n.mu.Lock()
	defer n.mu.Unlock()
	n.line++
	var env envelope
	if err := json.Unmarshal(line, &env); err != nil {
		return Observation{}, errcode.Wrap(errcode.InvalidArgument,
			fmt.Sprintf("claude stream line %d is not JSON", n.line), err)
	}
	if env.ParentToolUseID != "" {
		return n.normalizeNested(line, &env), nil
	}
	return n.normalizeTop(line, &env), nil
}

func (n *Normalizer) normalizeTop(line []byte, env *envelope) Observation {
	n.clearActivityOnOutput(env)
	obs := n.dispatch(line, env)
	n.attachPendingHooks(&obs)
	n.reportActivity(&obs)
	return obs
}

func (n *Normalizer) dispatch(line []byte, env *envelope) Observation {
	if obs, quiet := n.quietTopLevelFrame(line, env); quiet {
		return obs
	}
	switch env.Type {
	case "system":
		return n.normalizeSystem(line, env)
	case roleAssistant:
		return n.normalizeAssistant(line, env)
	case roleUser:
		return n.normalizeUser(line, env)
	case "result":
		return n.normalizeResult(line, env)
	case "rate_limit_event":
		return n.normalizeRateLimit(line, env)
	case "stream_event":
		return n.normalizeStream(line, env)
	case "control_response":
		return n.normalizeControlResponse(line, env)
	case "control_request":
		return n.normalizeInboundControl(line, env)
	case controlCancelFrame:
		return n.normalizeControlCancel(line, env)
	default:
		return n.unsupported(env, env.Type)
	}
}

// quietTopLevelFrame maps the top-level frames whose payload the transcript
// never needs: command lifecycle bookkeeping and progress ticks, and the
// conversation boundary. It reports false for any other frame.
func (n *Normalizer) quietTopLevelFrame(line []byte, env *envelope) (Observation, bool) {
	switch env.Type {
	case "command_lifecycle":
		return n.normalizeCommandLifecycle(line, env), true
	case "tool_progress":
		// Progress ticks for a tool call the transcript already records; the
		// live activity stays untouched.
		return Observation{}, true
	case "conversation_reset":
		return n.normalizeConversationReset(env), true
	case "tool_use_summary", "prompt_suggestion":
		// FUG-189. Both are text a model wrote about the turn: a one-line recap
		// of a tool batch the rows already show, and a guess at the next prompt
		// (only sent when the host opts in, which Fugue never does). Neither is
		// text the owner approved showing, and no surface renders either.
		return Observation{}, true
	case "auth_status":
		return n.normalizeAuthStatus(line, env), true
	}
	return Observation{}, false
}

// rawRef references the raw event payload (TR-05): the CLI's event uuid, or
// the line number when the event carries none.
func (n *Normalizer) rawRef(env *envelope) string {
	if env.UUID != "" {
		return env.UUID
	}
	return fmt.Sprintf("line-%d", n.line)
}

func unsupportedNoticeKey(env *envelope, label string) string {
	return env.Type + "\x00" + env.Subtype + "\x00" + label
}

func (n *Normalizer) logUnsupportedDebug(label, rawRef string, count int) {
	n.effectiveLogger().Debug("claude normalizer: unsupported event",
		"session_id", n.session,
		"event_type", label,
		"raw_ref", rawRef,
		"count", count,
	)
}

// unsupported turns an event the normalizer does not map into at most one
// notice(unsupported_event) per (type, subtype) per session (TR-06 v0.4).
// Repeats update that same notice with an incrementing counter and log every
// occurrence's raw reference at DEBUG.
func (n *Normalizer) unsupported(env *envelope, label string) Observation {
	rawRef := n.rawRef(env)
	key := unsupportedNoticeKey(env, label)
	if existing, ok := n.unsupportedNotices[key]; ok {
		existing.count++
		n.logUnsupportedDebug(label, rawRef, existing.count)
		before := *existing.item
		next := bumpRevision(existing.item)
		next.Content = transcript.NoticeContent{Text: fmt.Sprintf("%s ×%d", label, existing.count)}
		*existing.item = next
		return Observation{Updates: []Update{{Before: before, After: next}}}
	}
	n.logUnsupportedDebug(label, rawRef, 1)
	turnID := n.currentTurnID()
	item := transcript.UnsupportedEvent("notice-"+rawRef, n.session, turnID, rawRef)
	item.Content = transcript.NoticeContent{Text: label}
	if turnID != "" {
		if n.unsupportedNotices == nil {
			n.unsupportedNotices = map[string]*unsupportedNotice{}
		}
		stored := item
		n.unsupportedNotices[key] = &unsupportedNotice{item: &stored, count: 1}
	}
	return Observation{Records: []transcript.Item{item}}
}
