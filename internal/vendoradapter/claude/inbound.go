package claude

// Inbound control requests (FUG-188, vendor-runtime §5.1): the CLI can ask
// the host over the control channel — can_use_tool for a permission, and
// request_user_dialog for its own dialogs. Fugue relays both verbatim
// through the interaction owner (VR-05) and answers with the user's own
// choice as a control_response on stdin. The permission surface stays the
// MCP approve relay: --permission-prompt-tool is unchanged, and a control
// channel answer only ever happens for a request the CLI itself sent here.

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

	// controlAllow and controlDeny are the vendor's own behavior labels.
	controlAllow = "allow"
	controlDeny  = "deny"

	inboundConfirmSummary = "Claude requests permission"
	inboundDialogSummary  = "Claude asks for input"
	cancelledAnswerText   = "the request was cancelled"

	// maxInboundDetailBytes bounds what the normalizer relays as request
	// detail; the interaction owner enforces its own limit and fails closed
	// on anything larger (interaction §relay).
	maxInboundDetailBytes = 32 << 10
)

type wireInboundControlRequest struct {
	RequestID string `json:"request_id"`
	Request   struct {
		Subtype                 string          `json:"subtype"`
		ToolName                string          `json:"tool_name"`
		Input                   json.RawMessage `json:"input"`
		ToolUseID               string          `json:"tool_use_id"`
		AgentID                 string          `json:"agent_id"`
		RequiresUserInteraction bool            `json:"requires_user_interaction"`
		Dialog                  json.RawMessage `json:"dialog"`
	} `json:"request"`
}

type wireControlResponseFrame struct {
	Type     string `json:"type"`
	Response wireControlResponseBody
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
	if w.Request.RequiresUserInteraction {
		// A tool whose card is the person's answer (AskUserQuestion,
		// ExitPlanMode) is a question, not a permission: it is relayed as one
		// and never auto-answered.
		kind = vendor.ServerRequestQuestion
	}
	return Observation{ServerRequest: &vendor.ServerRequest{
		RequestID: w.RequestID,
		TurnID:    n.currentTurnID(),
		ItemID:    w.Request.ToolUseID,
		Method:    controlMethodCanUseTool,
		Kind:      kind,
		Summary:   summary,
		Detail:    detail,
		// The vendor's own behavior labels are the relay's two choices; the
		// user's note rides the deny answer verbatim (VR-05).
		Options:       []string{controlAllow, controlDeny},
		OptionDetails: []vendor.ServerRequestOption{{ID: controlAllow, Name: "Allow"}, {ID: controlDeny, Name: "Deny"}},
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
// payload that is not valid JSON.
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

// Resolve answers an inbound control request with the user's verbatim
// decision (VR-05): allow or deny with the user's note, the dialog answers
// on an allow, and a typed error response when the host never obtained a
// decision (relay unavailable, turn cancelled). The vendor's own error text
// and the tool input never enter the answer.
func (s *Session) Resolve(ctx context.Context, req vendor.ApprovalRef, d vendor.Decision) error {
	if req.ID == "" {
		return errcode.New(errcode.InvalidArgument, "claude control request id is empty")
	}
	if err := ctx.Err(); err != nil {
		return errcode.Wrap(errcode.Canceled, "claude control answer canceled", err)
	}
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
	raw, err := encodeControlAnswer(req.ID, d)
	if err != nil {
		return err
	}
	return s.writeControl(ctx, raw, controlResponseFrame)
}

// encodeControlAnswer builds the control_response frame: a success carries
// the behavior payload, an unset decision an error the CLI reads as a failed
// request rather than a choice the user never made.
func encodeControlAnswer(id string, d vendor.Decision) ([]byte, error) {
	body := wireControlResponseBody{RequestID: id}
	switch {
	case d.Error != nil:
		body.Subtype = levelError
		body.Error = "claude control request failed"
	case d.Cancelled:
		body.Subtype = levelError
		body.Error = cancelledAnswerText
	case d.Allow && len(d.Answers) > 0:
		payload, err := json.Marshal(struct {
			Behavior string              `json:"behavior"`
			Answers  map[string][]string `json:"answers"`
		}{Behavior: controlAllow, Answers: d.Answers})
		if err != nil {
			return nil, errcode.Wrap(errcode.Internal, "encode claude control answer", err)
		}
		body.Subtype = controlResponseSuccess
		body.Payload = payload
	case d.Allow:
		body.Subtype = controlResponseSuccess
		body.Payload = json.RawMessage(`{"behavior":"allow"}`)
	default:
		payload, err := json.Marshal(struct {
			Behavior string `json:"behavior"`
			Message  string `json:"message"`
		}{Behavior: controlDeny, Message: d.Message})
		if err != nil {
			return nil, errcode.Wrap(errcode.Internal, "encode claude control answer", err)
		}
		body.Subtype = controlResponseSuccess
		body.Payload = payload
	}
	raw, err := json.Marshal(wireControlResponseFrame{Type: controlResponseFrame, Response: body})
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "encode claude control answer", err)
	}
	return raw, nil
}
