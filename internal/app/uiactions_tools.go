package app

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"log/slog"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/uiactions"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const (
	uiListScreensToolName = "fugue_ui_list_screens"
	uiOpenToolName        = "fugue_ui_open"
	uiPrefillToolName     = "fugue_ui_prefill"
)

const uiToolGuidance = " The screen is opened for the user, who completes and saves it; you cannot save, delete, trust or test anything, " +
	"and you never see or send a secret."

// uiTools returns the three fugue_ui_* tools. They are read tools that never ask
// (UIA-18): a prefill saves nothing and the user is the last to confirm. Only a
// solo session and a lead session have them; the role comes from the store, never
// from the session's claims (orchestration §6.6).
func uiTools(svc *uiactions.Service, roleOf func(ctx context.Context, sessionID string) (vendorstore.TeamRole, error)) []*FugueTool {
	avail := func(ctx context.Context, info vendorstore.Session) bool {
		if info.WorkspaceID == "" {
			return false
		}
		role, err := roleOf(ctx, info.ID)
		// "" is a session the user opened; RoleSolo is a root task Fugue spawned itself, which the user did not open, so it gets no tools.
		return err == nil && (role == "" || role == vendorstore.RoleLead)
	}
	// risk = read, so Decide runs them in every mode; the vendor must not
	// prompt on each call.
	approved := func(tool *FugueTool) *FugueTool {
		tool.PreApproved = true
		return tool
	}
	// Arguments that are not even JSON count against the limits like any
	// other call; the answer stays the framework's invalid_argument.
	charge := func(kind uiactions.Kind) func(context.Context, string) {
		return func(ctx context.Context, sessionID string) {
			if err := svc.Malformed(ctx, sessionID, kind); err != nil {
				slog.Debug("a ui tool call with invalid arguments was charged", "kind", string(kind))
			}
		}
	}
	tools := []*FugueTool{
		approved(readTool(uiListScreensToolName,
			"List the Fugue app screens you may open and the non-secret fields you may prefill on each."+uiToolGuidance,
			`{"type":"object","additionalProperties":false}`, avail,
			func(_ context.Context, _ string, raw json.RawMessage) (string, error) {
				var none struct{}
				if err := decodeStrictArgs(raw, &none); err != nil {
					return "", err
				}
				return marshalUIResult(map[string]any{"screens": svc.ListScreens()})
			})),
		chargedTool(approved(readTool(uiOpenToolName,
			"Open a Fugue app screen for the user, on an existing item when item_id is given. The result says whether a window received it."+uiToolGuidance,
			`{"type":"object","properties":{"screen":{"type":"string"},"item_id":{"type":"string"}},"required":["screen"],"additionalProperties":false}`, avail,
			func(ctx context.Context, sessionID string, raw json.RawMessage) (string, error) {
				var a struct {
					Screen string `json:"screen"`
					ItemID string `json:"item_id"`
				}
				if err := decodeUIArgs(raw, &a); err != nil {
					return "", uiToolError(svc.Malformed(ctx, sessionID, uiactions.KindOpen))
				}
				res, err := svc.Open(ctx, sessionID, a.Screen, a.ItemID)
				return uiToolResult(&res, err)
			})), charge(uiactions.KindOpen)),
		chargedTool(approved(readTool(uiPrefillToolName,
			"Open a Fugue app screen and fill it with a draft of non-secret field values for the user to review. Fields not listed by fugue_ui_list_screens are refused, and so is the whole draft if one value is invalid."+uiToolGuidance,
			`{"type":"object","properties":{"screen":{"type":"string"},"draft":{"type":"object","additionalProperties":{"type":["string","integer","boolean"]}}},"required":["screen","draft"],"additionalProperties":false}`, avail,
			func(ctx context.Context, sessionID string, raw json.RawMessage) (string, error) {
				var a struct {
					Screen string          `json:"screen"`
					Draft  uiactions.Draft `json:"draft"`
				}
				if err := decodeUIArgs(raw, &a); err != nil || a.Draft == nil {
					return "", uiToolError(svc.Malformed(ctx, sessionID, uiactions.KindPrefill))
				}
				res, err := svc.Prefill(ctx, sessionID, a.Screen, a.Draft)
				return uiToolResult(&res, err)
			})), charge(uiactions.KindPrefill)),
	}
	return tools
}

// chargedTool sets what runs after a call whose arguments were not valid JSON
// for the tool, so each tool carries its own charge.
func chargedTool(tool *FugueTool, onInvalid func(context.Context, string)) *FugueTool {
	tool.OnInvalidArgs = onInvalid
	return tool
}

// decodeUIArgs decodes the arguments strictly and keeps numbers as written, so
// an int field sees the agent's own digits.
func decodeUIArgs(raw json.RawMessage, dst any) error {
	dec := json.NewDecoder(bytes.NewReader(raw))
	dec.DisallowUnknownFields()
	dec.UseNumber()
	if err := dec.Decode(dst); err != nil {
		return errcode.New(errcode.InvalidArgument, "tool arguments do not match the tool schema")
	}
	return nil
}

type uiToolAnswer struct {
	Status         string `json:"status"`
	RequestID      string `json:"request_id,omitempty"`
	Note           string `json:"note,omitempty"`
	Code           string `json:"code,omitempty"`
	Field          string `json:"field,omitempty"`
	RetryAfterSecs int    `json:"retry_after_seconds,omitempty"`
}

func marshalUIResult(v any) (string, error) {
	out, err := json.Marshal(v)
	if err != nil {
		return "", errcode.Wrap(errcode.Internal, "encode the ui tool result", err)
	}
	return string(out), nil
}

// uiToolResult answers the agent: a delivery result, or a refusal that names a
// registered field at most and never repeats a value.
func uiToolResult(res *uiactions.Result, err error) (string, error) {
	if err != nil {
		return "", uiToolError(err)
	}
	answer := uiToolAnswer{Status: string(res.Status), RequestID: res.RequestID}
	switch res.Status {
	case uiactions.StatusNoWindow:
		answer.Note = "no Fugue window of this workspace is open; nothing was kept. Ask the user to open the app."
	case uiactions.StatusDeclined:
		answer.Note = "the user declined an earlier draft for this screen; do not send another for ten minutes."
	case uiactions.StatusDelivered:
		answer.Note = "delivered to the app; the user has not necessarily seen or accepted it."
	}
	return marshalUIResult(answer)
}

// uiToolError turns a refusal into the typed text the agent reads.
func uiToolError(err error) error {
	var refused *uiactions.Error
	if !errors.As(err, &refused) {
		return err
	}
	text, mErr := marshalUIResult(uiToolAnswer{
		Status: "error", Code: string(refused.Code), Field: refused.Field, RetryAfterSecs: int(refused.RetryAfter.Seconds()),
	})
	if mErr != nil {
		return mErr
	}
	return errcode.New(errcode.InvalidArgument, text)
}
