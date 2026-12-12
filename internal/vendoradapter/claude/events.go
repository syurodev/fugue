package claude

// Event handlers for the non-tool stream-json shapes: system/init and
// system/permission_denied, result (turn end and usage), rate_limit_event
// (quota windows) and stream_event (partial deltas). Each handler decodes its
// payload from the raw line; a payload that does not match the expected shape
// becomes a notice(unsupported_event) — vendor output is data, never a crash.

import (
	"encoding/json"
	"fmt"
	"net/http"
	"strconv"
	"strings"
	"time"

	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendor"
)

type wireSystemStatus struct {
	Status string `json:"status"`
}

func (n *Normalizer) normalizeSystem(line []byte, env *envelope) Observation {
	switch env.Subtype {
	case "init":
		return n.normalizeInit(line, env)
	case "permission_denied":
		return n.normalizePermissionDenied(line, env)
	case systemSubtypeStatus:
		return n.normalizeStatus(line, env)
	case "hook_started":
		return n.normalizeHookStarted(line, env)
	case "hook_response":
		return n.normalizeHookResponse(line, env)
	case "thinking_tokens":
		return n.normalizeThinkingTokens(line, env)
	case "permission_check_status":
		return n.normalizePermissionCheck(line, env)
	case "compact_boundary":
		return n.normalizeCompactBoundary(line, env)
	default:
		return n.normalizeSessionSystem(line, env)
	}
}

// normalizeSessionSystem maps the system frames about the session itself: the
// CLI's retry backoff, its command list and its title.
func (n *Normalizer) normalizeSessionSystem(line []byte, env *envelope) Observation {
	switch env.Subtype {
	case "api_retry":
		return n.normalizeAPIRetry(line, env)
	case "task_started", "task_progress", "task_notification":
		return n.normalizeTaskFrame(line, env)
	case "commands_changed":
		return n.normalizeCommandsChanged(line, env)
	case systemSubtypeTitleSet:
		return n.normalizeTitleChanged(line, env)
	default:
		return n.unhandledSystem(line, env)
	}
}

func (n *Normalizer) normalizeStatus(line []byte, env *envelope) Observation {
	var w wireSystemStatus
	if json.Unmarshal(line, &w) != nil {
		return n.unsupported(env, "system/status")
	}
	// A blank or "requesting" status is the live "calling the API" state, not
	// a transcript item; any other value is a notice and the activity while it
	// lasts (vendor-runtime §5.1.1). The CLI repeats a long status as a
	// heartbeat (every 30 s while it compacts): a repeat of the open status
	// revises its notice, it never adds a row.
	if w.Status == "" || w.Status == activityRequesting {
		n.status = nil
		n.setActivityName(activityRequesting)
		return Observation{}
	}
	n.setActivityName(w.Status)
	if s := n.status; s != nil && s.status == w.Status {
		// Across a turn boundary too: the notice keeps its first turn, so a
		// compaction that outlives its turn never leaves an orphan running row.
		before := s.item
		s.item = bumpRevision(&s.item)
		return Observation{Updates: []Update{{Before: before, After: s.item}}}
	}
	item := transcript.Item{
		ID:        "notice-" + n.rawRef(env),
		SessionID: n.session,
		TurnID:    n.currentTurnID(),
		Kind:      transcript.Notice,
		RawRef:    n.rawRef(env),
		Metadata:  transcript.NoticeMetadata{Level: noticeLevelInfo, Code: systemSubtypeStatus},
		Content:   transcript.NoticeContent{Text: w.Status},
	}
	n.status = &statusNotice{item: item, status: w.Status}
	return Observation{Records: []transcript.Item{item}}
}

func (n *Normalizer) normalizeInit(line []byte, env *envelope) Observation {
	var w wireInit
	if json.Unmarshal(line, &w) != nil {
		return n.unsupported(env, "system/init")
	}
	init := &Init{
		Version:        w.ClaudeCodeVersion,
		SessionID:      w.SessionID,
		Model:          w.Model,
		PermissionMode: w.PermissionMode,
		SlashCommands:  hideTerminalCommands(w.SlashCommands, w.TerminalSlashCommands),
	}
	n.init = init
	return Observation{Init: init, PermissionMode: normalizeMode(w.PermissionMode)}
}

// normalizeControlResponse maps the answer frame to an adapter-sent control
// request (vendor-runtime §5.1) into routing data; the session matches it by
// request id. A frame without a request id stays a notice, so an answer the
// adapter cannot route is never a silent drop.
func (n *Normalizer) normalizeControlResponse(line []byte, env *envelope) Observation {
	var w wireControlResponse
	if json.Unmarshal(line, &w) != nil || w.Response.RequestID == "" {
		return n.unsupported(env, "control_response")
	}
	n.rememberControlData(w.Response.RequestID, controlPayloadOf(w.Response.Payload))
	var payload wireControlPayload
	// An inner payload the typed decode cannot read is vendor data the adapter
	// does not map; its fields stay empty and the raw bytes still route (VR-02).
	if json.Unmarshal(w.Response.Payload, &payload) != nil {
		payload = wireControlPayload{}
	}
	mode := payload.Mode
	if mode == "" {
		mode = payload.CurrentPermissionMode
	}
	obs := Observation{ControlResponse: &ControlResponse{
		RequestID: w.Response.RequestID,
		Subtype:   w.Response.Subtype,
		Error:     w.Response.Error,
	}}
	if w.Response.Subtype == controlResponseSuccess {
		obs.PermissionMode = normalizeMode(mode)
	}
	return obs
}

func (n *Normalizer) normalizePermissionDenied(line []byte, env *envelope) Observation {
	var w wirePermissionDenied
	if json.Unmarshal(line, &w) != nil || w.ToolUseID == "" {
		return n.unsupported(env, "system/permission_denied")
	}
	item := n.items[w.ToolUseID]
	if item == nil && n.lateFrame(w.ToolUseID, "system/permission_denied") {
		return Observation{}
	}
	// Only a pending tool call can be denied; a denial naming anything else
	// (a plan id, a subagent id, an id never seen) is data about an event the
	// normalizer did not map, and becomes a notice.
	if item == nil || item.Kind != transcript.ToolCall {
		return n.unsupported(env, "system/permission_denied")
	}
	before := *item
	next := bumpRevision(item)
	if meta, ok := next.Metadata.(transcript.ToolCallMetadata); ok {
		meta.Status = toolDenied
		next.Metadata = meta
	}
	*item = next
	return Observation{Updates: []Update{{Before: before, After: next}}}
}

func (n *Normalizer) normalizeResult(line []byte, env *envelope) Observation {
	var w wireResult
	clear(n.streams)
	clear(n.streamOrdinals)
	clear(n.subagentEvents)
	currentTurn := n.currentTurnID()
	if json.Unmarshal(line, &w) != nil || currentTurn == "" {
		return n.unsupported(env, "result")
	}
	usage := UsageData{
		InputTokens:  w.Usage.InputTokens,
		OutputTokens: w.Usage.OutputTokens,
		CacheTokens:  w.Usage.CacheCreationInputTokens + w.Usage.CacheReadInputTokens,
		Cost:         w.TotalCostUSD,
	}
	item := transcript.Item{
		ID:        currentTurn + "-usage",
		SessionID: n.session,
		TurnID:    currentTurn,
		Kind:      transcript.Usage,
		RawRef:    n.rawRef(env),
		Metadata:  transcript.UsageMetadata{InputTokens: usage.InputTokens, OutputTokens: usage.OutputTokens, CacheTokens: usage.CacheTokens, Cost: usage.Cost},
		Content:   transcript.UsageContent{},
	}
	end := &TurnEnd{TurnID: currentTurn, Usage: usage, CredentialExpiresAt: expiryTime(w.CredentialExpiresAt)}
	if w.Subtype != "success" || w.IsError {
		end.Outcome, end.FailureCode = OutcomeFailed, w.Subtype
		end.Failure = n.failureClass(w.APIErrorStatus)
	} else {
		end.Outcome = OutcomeCompleted
	}
	// A hook that never answered before the turn ended still ran: it becomes an
	// "unknown" item ahead of the usage item. The turn's live activity ends too.
	records := append(n.abandonedHooks(), item)
	n.releaseTurn()
	n.resetActivity()
	n.finalizeTurnResult(currentTurn)
	return Observation{Records: records, TurnEnd: end}
}

// failureClass classifies a failed result by the HTTP status the CLI reports:
// 401 is a login problem; 429 is the plan running out only when the latest
// rate_limit_event rejected a window, and a passing limit otherwise.
func (n *Normalizer) failureClass(status *int) vendor.FailureClass {
	switch {
	case status == nil:
		return vendor.FailureNone
	case *status == http.StatusUnauthorized:
		return vendor.FailureAuth
	case *status == http.StatusTooManyRequests && n.planExhausted:
		return vendor.FailureQuota
	case *status == http.StatusTooManyRequests:
		return vendor.FailureRateLimited
	}
	return vendor.FailureNone
}

func (n *Normalizer) finalizeTurnResult(currentTurn string) {
	if n.vendorTurn != "" {
		n.vendorTurn = ""
		return
	}
	if n.hasPendingSteers(currentTurn) {
		if n.turnFinished == nil {
			n.turnFinished = map[string]bool{}
		}
		n.turnFinished[currentTurn] = true
	}
	n.turn = ""
}

func expiryTime(raw string) *time.Time {
	if raw == "" {
		return nil
	}
	t, err := time.Parse(time.RFC3339, raw)
	if err != nil {
		return nil
	}
	return &t
}

func (n *Normalizer) normalizeRateLimit(line []byte, env *envelope) Observation {
	var w wireRateLimit
	if json.Unmarshal(line, &w) != nil {
		return n.unsupported(env, "rate_limit_event")
	}
	info := w.RateLimitInfo
	quota := &RateLimit{}
	if info.UnifiedWindows.FiveHour != nil {
		quota.Windows = append(quota.Windows, window("five_hour", info.UnifiedWindows.FiveHour))
	}
	if info.UnifiedWindows.SevenDay != nil {
		quota.Windows = append(quota.Windows, window("seven_day", info.UnifiedWindows.SevenDay))
	}
	if len(quota.Windows) == 0 {
		quota.Windows = []Window{{
			Name:     info.RateLimitType,
			ResetsAt: time.Unix(info.ResetsAt, 0).UTC(),
			Status:   info.Status,
		}}
	}
	obs := Observation{Quota: quota}
	n.planExhausted = false
	for _, win := range quota.Windows {
		n.planExhausted = n.planExhausted || win.Status == "rejected"
		obs.Records = append(obs.Records, transcript.Item{
			ID:        "quota-" + n.rawRef(env) + "-" + win.Name,
			SessionID: n.session,
			TurnID:    n.currentTurnID(),
			Kind:      transcript.Quota,
			RawRef:    n.rawRef(env),
			// Account stays empty until the quota owner exists (F9.10).
			Metadata: transcript.QuotaMetadata{Window: win.Name, Used: win.Utilization, ResetsAt: win.ResetsAt},
			Content:  transcript.QuotaContent{},
		})
	}
	return obs
}

func window(name string, w *wireWindow) Window {
	return Window{
		Name:        name,
		Utilization: w.Utilization,
		ResetsAt:    time.Unix(w.ResetsAt, 0).UTC(),
		Status:      w.Status,
	}
}

// normalizeStream turns stream_event deltas into live partials. Assistant text
// and thinking stream, each with the kind its item is recorded with; tool input
// is shown when the tool call is recorded, so input_json deltas are dropped. The
// adapter accumulates per content block because the vendor sends fragments and
// the delta contract wants the full text under the id the item will be
// recorded with.
func (n *Normalizer) normalizeStream(line []byte, env *envelope) Observation {
	var w wireStream
	if json.Unmarshal(line, &w) != nil || w.Event.Type == "" {
		return n.unsupported(env, "stream_event")
	}
	if w.APIMessageID == "" {
		return Observation{}
	}
	key := streamKey(w.APIMessageID, w.Event.Index)
	switch w.Event.Type {
	case "content_block_start":
		n.startStreamBlock(w.APIMessageID, key, w.Event.ContentBlock)
	case "content_block_stop":
		delete(n.streams, key)
	case "message_stop":
		n.dropStreamMessage(w.APIMessageID)
	case "content_block_delta":
		return n.streamDelta(key, w.Event.Delta)
	}
	return Observation{}
}

// startStreamBlock opens accumulation for a text or thinking block. The
// ordinal counts per block type, as the recorded item ids do.
func (n *Normalizer) startStreamBlock(msgID, key string, block *wireBlock) {
	if block == nil {
		return
	}
	var kind transcript.Kind
	switch block.Type {
	case contentTypeText:
		kind = transcript.AssistantMessage
	case contentTypeThinking:
		kind = transcript.Reasoning
	default:
		return
	}
	ordKey := msgID + ":" + block.Type
	n.streamOrdinals[ordKey]++
	n.streams[key] = &streamBlock{id: textItemID(msgID, block.Type, n.streamOrdinals[ordKey]), kind: kind}
}

func (n *Normalizer) streamDelta(key string, d *wireDelta) Observation {
	block := n.streams[key]
	if d == nil || block == nil {
		return Observation{}
	}
	switch {
	case d.Type == "text_delta" && block.kind == transcript.AssistantMessage:
		block.text.WriteString(d.Text)
	case d.Type == "thinking_delta" && block.kind == transcript.Reasoning:
		block.text.WriteString(d.Thinking)
	default:
		return Observation{}
	}
	return Observation{Partial: &Partial{ItemID: block.id, Kind: block.kind, Text: block.text.String()}}
}

func streamKey(msgID string, index int) string { return msgID + "#" + strconv.Itoa(index) }

// dropStreamMessage forgets a finished message's live-stream state.
func (n *Normalizer) dropStreamMessage(msgID string) {
	for key := range n.streamOrdinals {
		if strings.HasPrefix(key, msgID+":") {
			delete(n.streamOrdinals, key)
		}
	}
	for key := range n.streams {
		if strings.HasPrefix(key, msgID+"#") {
			delete(n.streams, key)
		}
	}
}

// hideTerminalCommands removes the terminal-only commands from the vendor's
// own list, preserving the vendor's order (vendor-runtime §9).
func hideTerminalCommands(commands, terminal []string) []string {
	if len(terminal) == 0 {
		return commands
	}
	hidden := make(map[string]bool, len(terminal))
	for _, name := range terminal {
		hidden[name] = true
	}
	out := make([]string, 0, len(commands))
	for _, name := range commands {
		if !hidden[name] {
			out = append(out, name)
		}
	}
	return out
}

// bumpRevision clones the item with the next revision for an update.
func bumpRevision(item *transcript.Item) transcript.Item {
	next := *item
	next.Revision++
	return next
}

// noticeText builds the unsupported-event label.
func noticeLabel(env *envelope) string {
	if env.Subtype == "" {
		return env.Type
	}
	return fmt.Sprintf("%s/%s", env.Type, env.Subtype)
}
