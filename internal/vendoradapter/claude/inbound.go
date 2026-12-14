package claude

// Inbound control requests (FUG-188, vendor-runtime §5.1): the CLI asks the
// host over the control channel — can_use_tool for a permission (with the
// permission suggestions it proposes for a session grant) and
// request_user_dialog for its own dialogs. Fugue relays both verbatim
// through the interaction owner (VR-05) and answers with the user's own
// choice as a control_response on stdin: allow once, allow for the session
// (the vendor's own suggestions scoped to it, never persisted to settings
// files), deny with the user's note verbatim, or a typed error when the
// host never obtained a decision. This is the approval surface (owner
// decision 2026-12-06). The CLI only sends can_use_tool when the argv carries
// --permission-prompt-tool stdio (FUG-232); no MCP approve tool exists.

import (
	"bytes"
	"context"
	"encoding/json"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
)

const (
	controlMethodCanUseTool = "can_use_tool"
	controlMethodUserDialog = "request_user_dialog"
	controlResponseFrame    = "control_response"

	// controlAllow and controlDeny are the vendor's own behavior labels;
	// controlAllowSession is the relay's option for a session grant.
	controlAllow          = "allow"
	controlAllowSession   = "allow_session"
	controlDeny           = "deny"
	sessionScopeHint      = "Allow for this session, per the vendor's own suggestion"
	inboundConfirmSummary = "Claude requests permission"
	inboundDialogSummary  = "Claude asks for input"
	cancelledAnswerText   = "the request was cancelled"
	controlDenyBehavior   = "deny"

	// maxInboundDetailBytes bounds what the normalizer relays as request
	// detail; the interaction owner enforces its own limit and fails closed
	// on anything larger (interaction §relay).
	maxInboundDetailBytes = 32 << 10

	// maxInboundSuggestions bounds unanswered can_use_tool suggestion entries
	// retained by a single session normalizer.
	maxInboundSuggestions = 64
)

type wireInboundControlRequest struct {
	RequestID string `json:"request_id"`
	Request   struct {
		Subtype                 string          `json:"subtype"`
		ToolName                string          `json:"tool_name"`
		Input                   json.RawMessage `json:"input"`
		ToolUseID               string          `json:"tool_use_id"`
		Suggestions             json.RawMessage `json:"permission_suggestions"`
		RequiresUserInteraction bool            `json:"requires_user_interaction"`
		Dialog                  json.RawMessage `json:"dialog"`
	} `json:"request"`
}

type wireControlResponseFrame struct {
	Type     string                  `json:"type"`
	Response wireControlResponseBody `json:"response"`
}

type wireControlResponseBody struct {
	Subtype   string          `json:"subtype"`
	RequestID string          `json:"request_id"`
	Error     string          `json:"error,omitempty"`
	Payload   json.RawMessage `json:"response,omitempty"`
}

// normalizeInboundControl maps a control_request the CLI sent: can_use_tool
// and request_user_dialog become relayed server requests with their verbatim
// subject; a subtype the adapter does not relay stays a notice. A frame
// without a request id can never be answered, so it stays a notice too.
func (n *Normalizer) normalizeInboundControl(line []byte, env *envelope) Observation {
	var w wireInboundControlRequest
	if json.Unmarshal(line, &w) != nil || w.RequestID == "" {
		return n.unsupported(env, "control_request")
	}
	switch w.Request.Subtype {
	case controlMethodCanUseTool:
		return n.inboundPermissionRequest(env, &w)
	case controlMethodUserDialog:
		return n.inboundDialogRequest(env, &w)
	default:
		return n.unsupported(env, "control_request/"+w.Request.Subtype)
	}
}

func (n *Normalizer) inboundPermissionRequest(env *envelope, w *wireInboundControlRequest) Observation {
	detail, ok := compactJSON(w.Request.Input)
	if !ok {
		return n.unsupported(env, "control_request/can_use_tool")
	}
	summary := w.Request.ToolName
	if summary == "" {
		summary = inboundConfirmSummary
	}
	kind := vendor.ServerRequestConfirm
	var (
		questions []vendor.ServerRequestQuestionItem
		askKey    *askAnswerKey
	)
	if w.Request.RequiresUserInteraction {
		// A tool whose card is the person's answer (AskUserQuestion,
		// ExitPlanMode) is a question, not a permission: it is relayed as one
		// and never auto-answered.
		kind = vendor.ServerRequestQuestion
		if w.Request.ToolName == toolAskUserQuestion {
			// The card carries the model's own questions and options; a list
			// that cannot be parsed keeps the generic card.
			if items, key, parsed := parseAskUserQuestion(w.Request.Input); parsed {
				questions, askKey = items, key
				summary = askSummary(items)
				n.rememberInboundAsk(w.RequestID, key)
			}
		}
	}
	// The vendor's own suggestions make the session grant offerable: without
	// a readable suggestion list the relay offers allow-once and deny only.
	suggestions, suggestionsOK := compactJSON(w.Request.Suggestions)
	options := []string{controlAllow, controlDeny}
	details := []vendor.ServerRequestOption{{ID: controlAllow, Name: "Allow"}, {ID: controlDeny, Name: "Deny"}}
	if suggestionsOK && suggestions != "{}" {
		options = []string{controlAllow, controlAllowSession, controlDeny}
		details = []vendor.ServerRequestOption{
			{ID: controlAllow, Name: "Allow"},
			{ID: controlAllowSession, Name: "Allow for session", Kind: sessionScopeHint},
			{ID: controlDeny, Name: "Deny"},
		}
		n.rememberInboundSuggestions(w.RequestID, suggestions)
	}
	return Observation{ServerRequest: &vendor.ServerRequest{
		RequestID: w.RequestID,
		TurnID:    n.currentTurnID(),
		ItemID:    w.Request.ToolUseID,
		Method:    controlMethodCanUseTool,
		Kind:      kind,
		Summary:   summary,
		Detail:    detail,
		// The vendor's own behavior labels are the relay's choices; the
		// user's note rides the deny answer verbatim (VR-05).
		Options:       options,
		OptionDetails: details,
		Questions:     questions,
		AllowFreeText: askKey != nil,
	}}
}

func (n *Normalizer) inboundDialogRequest(env *envelope, w *wireInboundControlRequest) Observation {
	detail, ok := compactJSON(w.Request.Dialog)
	if !ok {
		return n.unsupported(env, "control_request/request_user_dialog")
	}
	return Observation{ServerRequest: &vendor.ServerRequest{
		RequestID: w.RequestID,
		TurnID:    n.currentTurnID(),
		ItemID:    w.Request.ToolUseID,
		Method:    controlMethodUserDialog,
		Kind:      vendor.ServerRequestQuestion,
		Summary:   inboundDialogSummary,
		Detail:    detail,
	}}
}

// compactJSON trims and compacts one raw vendor JSON payload for the relayed
// detail; an empty payload is the empty object. It reports false for a
// payload that is not valid JSON or too large to relay whole.
func compactJSON(raw []byte) (string, bool) {
	trimmed := bytes.TrimSpace(raw)
	if len(trimmed) == 0 {
		return "{}", true
	}
	var buf bytes.Buffer
	if json.Compact(&buf, trimmed) != nil {
		return "", false
	}
	if buf.Len() > maxInboundDetailBytes {
		// An oversized subject is not relayed truncated: the caller fails
		// closed instead of showing the user a cropped request.
		return "", false
	}
	return buf.String(), true
}

// rememberInboundSuggestions stores the vendor's own permission suggestions
// of one relayed can_use_tool so Resolve can scope them to the session in
// the answer; it runs under the normalizer lock and bounds retained entries.
func (n *Normalizer) rememberInboundSuggestions(id, suggestions string) {
	if suggestions == "" || suggestions == "{}" {
		return
	}
	if n.inboundSuggestions == nil {
		n.inboundSuggestions = map[string]string{}
	}
	if _, exists := n.inboundSuggestions[id]; !exists {
		n.inboundSuggestionOrder = append(n.inboundSuggestionOrder, id)
	}
	n.inboundSuggestions[id] = suggestions
	for len(n.inboundSuggestions) > maxInboundSuggestions && len(n.inboundSuggestionOrder) > 0 {
		oldest := n.inboundSuggestionOrder[0]
		n.inboundSuggestionOrder = n.inboundSuggestionOrder[1:]
		delete(n.inboundSuggestions, oldest)
	}
}

// rememberInboundAsk stores the answer key of one relayed AskUserQuestion;
// it runs under the normalizer lock and bounds retained entries.
func (n *Normalizer) rememberInboundAsk(id string, key *askAnswerKey) {
	if n.inboundAsks == nil {
		n.inboundAsks = map[string]*askAnswerKey{}
	}
	if _, exists := n.inboundAsks[id]; !exists {
		n.inboundAskOrder = append(n.inboundAskOrder, id)
	}
	n.inboundAsks[id] = key
	for len(n.inboundAsks) > maxInboundSuggestions && len(n.inboundAskOrder) > 0 {
		oldest := n.inboundAskOrder[0]
		n.inboundAskOrder = n.inboundAskOrder[1:]
		delete(n.inboundAsks, oldest)
	}
}

// takeInboundAsk removes and returns the answer key of one inbound request.
func (n *Normalizer) takeInboundAsk(id string) *askAnswerKey {
	n.mu.Lock()
	defer n.mu.Unlock()
	key := n.inboundAsks[id]
	delete(n.inboundAsks, id)
	return key
}

// clearInboundSuggestions releases any unanswered can_use_tool suggestions,
// question answer keys and the nested-subagent ownership links when the
// session closes.
func (n *Normalizer) clearInboundSuggestions() {
	n.mu.Lock()
	n.inboundSuggestions = nil
	n.inboundSuggestionOrder = nil
	n.inboundAsks = nil
	n.inboundAskOrder = nil
	n.parentSubagent = nil
	n.mu.Unlock()
}

// takeInboundSuggestions removes and returns the stored suggestions of one
// inbound request.
func (n *Normalizer) takeInboundSuggestions(id string) string {
	n.mu.Lock()
	defer n.mu.Unlock()
	suggestions := n.inboundSuggestions[id]
	delete(n.inboundSuggestions, id)
	return suggestions
}

// Resolve answers an inbound control request with the user's verbatim
// decision (VR-05): allow once, allow for the session with the vendor's own
// suggestions scoped to it, deny with the user's note, the dialog answers on
// an allow, and a typed error response when the host never obtained a
// decision (relay unavailable, turn cancelled). The vendor's own error text
// and the tool input never enter the answer.
func (s *Session) Resolve(ctx context.Context, req vendor.ApprovalRef, d vendor.Decision) error {
	if req.ID == "" {
		return errcode.New(errcode.InvalidArgument, "claude control request id is empty")
	}
	if err := ctx.Err(); err != nil {
		return errcode.Wrap(errcode.Canceled, "claude control answer canceled", err)
	}
	pending := s.normalizer.takeInboundSuggestions(req.ID)
	ask := s.normalizer.takeInboundAsk(req.ID)
	s.mu.Lock()
	closed := s.state == stateClosed
	answered := s.answeredControls[req.ID]
	if !closed && !answered {
		if s.answeredControls == nil {
			s.answeredControls = map[string]bool{}
		}
		s.answeredControls[req.ID] = true
	}
	s.mu.Unlock()
	if closed {
		return s.closedErr()
	}
	if answered {
		return errcode.New(errcode.FailedPrecondition, "claude control request already answered")
	}
	raw, err := encodeControlAnswer(req.ID, d, pending, ask)
	if err != nil {
		return err
	}
	// The CLI echoes an accepted answer but not an error answer (recorded
	// against CLI 2.1.345), so only a success answer is waited on.
	if d.Error != nil || d.Cancelled {
		return s.writeControl(ctx, raw, controlResponseFrame)
	}
	acked := s.prepareEcho(req.ID)
	if err := s.writeControl(ctx, raw, controlResponseFrame); err != nil {
		s.dropEcho(req.ID)
		return err
	}
	s.watchEcho(ctx, req.ID, acked)
	return nil
}

// encodeControlAnswer builds the control_response frame: a success carries
// the behavior payload, an unset decision an error the CLI reads as a failed
// request rather than a choice the user never made. A session grant scopes
// the vendor's own suggestions to the session; without suggestions it
// degrades to the plain allow.
func encodeControlAnswer(id string, d vendor.Decision, suggestions string, ask *askAnswerKey) ([]byte, error) {
	body, err := controlAnswerBody(d, suggestions, ask)
	if err != nil {
		return nil, err
	}
	body.RequestID = id
	raw, err := json.Marshal(wireControlResponseFrame{Type: controlResponseFrame, Response: body})
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "encode claude control answer", err)
	}
	return raw, nil
}

// controlAnswerBody picks the response body of one decision: the behavior
// payload on a success, the fixed host error otherwise.
func controlAnswerBody(d vendor.Decision, suggestions string, ask *askAnswerKey) (wireControlResponseBody, error) {
	var (
		body wireControlResponseBody
		err  error
	)
	switch {
	case d.Error != nil:
		body = wireControlResponseBody{Subtype: levelError, Error: "claude control request failed"}
	case d.Cancelled:
		body = wireControlResponseBody{Subtype: levelError, Error: cancelledAnswerText}
	case d.Allow && ask != nil:
		// An AskUserQuestion answers with its questions and the answers keyed
		// by question text; the dialog answers below keep their own shape.
		var payload json.RawMessage
		payload, err = askAnswerPayload(ask, d.Answers)
		body = wireControlResponseBody{Subtype: controlResponseSuccess, Payload: payload}
	case d.Allow && len(d.Answers) > 0:
		body, err = marshalAnswerBody(behaviorPayload{Behavior: controlAllow, Answers: d.Answers})
	case d.Allow && d.AllowSession:
		var payload json.RawMessage
		payload, err = sessionScopedAnswer(suggestions)
		body = wireControlResponseBody{Subtype: controlResponseSuccess, Payload: payload}
	case d.Allow:
		body = wireControlResponseBody{Subtype: controlResponseSuccess, Payload: json.RawMessage(`{"behavior":"allow"}`)}
	default:
		body, err = marshalAnswerBody(denyPayload{Behavior: controlDenyBehavior, Message: d.Message})
	}
	return body, err
}

// behaviorPayload is the allow answer: dialog answers ride it as answers.
type behaviorPayload struct {
	Behavior string              `json:"behavior"`
	Answers  map[string][]string `json:"answers,omitempty"`
	Message  string              `json:"message,omitempty"`
}

// denyPayload is the deny answer: the user's note verbatim.
type denyPayload struct {
	Behavior string `json:"behavior"`
	Message  string `json:"message"`
}

func marshalAnswerBody(payload any) (wireControlResponseBody, error) {
	raw, err := json.Marshal(payload)
	if err != nil {
		return wireControlResponseBody{}, errcode.Wrap(errcode.Internal, "encode claude control answer", err)
	}
	return wireControlResponseBody{Subtype: controlResponseSuccess, Payload: raw}, nil
}

// sessionScopedAnswer builds the allow payload of a session grant: the
// vendor's own suggestions with every update scoped to this session, so
// nothing lands in settings files. Without suggestions the grant degrades
// to the plain allow.
func sessionScopedAnswer(suggestions string) (json.RawMessage, error) {
	var updates []map[string]json.RawMessage
	if suggestions != "" && suggestions != "{}" &&
		json.Unmarshal([]byte(suggestions), &updates) == nil && len(updates) > 0 {
		return sessionScopedPayload(updates)
	}
	// Without readable suggestions the grant degrades to the plain allow.
	return json.RawMessage(`{"behavior":"allow"}`), nil
}

func sessionScopedPayload(updates []map[string]json.RawMessage) (json.RawMessage, error) {
	scoped := make([]map[string]json.RawMessage, 0, len(updates))
	for _, update := range updates {
		if update == nil {
			continue
		}
		update["destination"] = json.RawMessage(`"session"`)
		scoped = append(scoped, update)
	}
	payload, err := json.Marshal(struct {
		Behavior           string                       `json:"behavior"`
		UpdatedPermissions []map[string]json.RawMessage `json:"updatedPermissions"`
	}{Behavior: controlAllow, UpdatedPermissions: scoped})
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "encode claude control answer", err)
	}
	return payload, nil
}
