package main

import (
	"encoding/json"
	"slices"

	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
)

// Steer, the prompt queue, the live controls and the probe (FUG-621 part 2):
// the same calls on both hosts against the scripted vendor of the runtime cases.

const (
	flagControls = "contract-controls-flag"
	// mcpServer is the MCP server the controls name.
	mcpServer = "docs"
	// listingArg is in the argv of a model listing only.
	listingArg = "--strict-mcp-config"
)

type contractControlRequest struct {
	ID      string `json:"request_id"`
	Request struct {
		Subtype      string            `json:"subtype"`
		Mode         string            `json:"mode"`
		CancelQueued bool              `json:"cancel_queued"`
		Settings     map[string]string `json:"settings"`
	} `json:"request"`
}

// contractControlLine answers the control requests of the cases: those of a
// model listing, and those of a session in a workspace that asks for it. effort
// holds what the vendor was last told to use.
func contractControlLine(args []string, line string, holding *bool, effort *string) bool {
	listing := slices.Contains(args, listingArg)
	if !isControlRequestLine(line) || (!listing && !flagged(flagControls)) {
		return false
	}
	var request contractControlRequest
	if json.Unmarshal([]byte(line), &request) != nil {
		return false
	}
	body, ok := contractControlBody(&request, listing, *effort)
	if !ok {
		return false
	}
	if level := request.Request.Settings["effortLevel"]; level != "" {
		*effort = level
	}
	emitFailureUXLine(`{"type":"control_response","response":{"subtype":"success","request_id":` +
		quoted(request.ID) + `,"response":` + body + `}}`)
	if request.Request.Subtype == "interrupt" && *holding {
		*holding = false
		emitFailureUXLine(`{"type":"result","subtype":"error_during_execution","is_error":true,"result":"stopped",` +
			`"stop_reason":"end_turn","num_turns":1,"session_id":"3f2504e0-4f89-41d3-9a0c-0305e82c3301"}`)
	}
	return true
}

// contractControlBody is what a control request of the cases is answered with.
func contractControlBody(request *contractControlRequest, listing bool, effort string) (string, bool) {
	switch request.Request.Subtype {
	case "initialize":
		return `{"models":[{"value":"default","displayName":"Default","supportsEffort":true,` +
			`"supportedEffortLevels":["low","medium","high","xhigh","max"]}]}`, listing
	case "set_permission_mode":
		return `{"mode":` + quoted(request.Request.Mode) + `}`, true
	case "get_settings":
		return `{"applied":{"effort":` + quoted(effort) + `}}`, true
	case "interrupt":
		return `{"cancelled":["queued-1"],"still_queued":[]}`, request.Request.CancelQueued
	case "get_context_usage":
		return `{"model":"opus","totalTokens":10,"rawMaxTokens":100}`, true
	case "mcp_status":
		return `{"mcpServers":[{"name":"docs","status":"connected"}]}`, true
	case "mcp_authenticate":
		return `{"authUrl":"https://login.example/oauth","callbackExpected":true}`, true
	case "background_tasks":
		return `{"background":true}`, true
	case "set_model", "apply_flag_settings", "mcp_reconnect", "mcp_toggle", "mcp_oauth_callback_url", "stop_task":
		return `{}`, true
	}
	return "", false
}

// served stops the case when the last call was refused: two hosts that refuse a
// call alike would agree on nothing.
func (h *contractHost) served(refused bool) {
	h.t.Helper()
	if refused {
		last := h.seen[len(h.seen)-1]
		h.t.Fatalf("the %s host refused %q: %v", h.kind, last.Step, last.Value)
	}
}

// quoted is s as a JSON string. A string always encodes.
func quoted(s string) string {
	raw, err := json.Marshal(s)
	if err != nil {
		return `""`
	}
	return string(raw)
}

func runVendorControlRefusals(h *contractHost) {
	unhelloed := h.connect()
	contractCall(h, "probe before hello", vendorsOf(unhelloed).ProbeVendors, &vendorsv1.ProbeVendorsRequest{})
	conn, client := h.vendorClient()
	contractCall(h, "probe while locked", client.ProbeVendors, &vendorsv1.ProbeVendorsRequest{})
	contractCall(h, "steer while locked", client.Steer, &vendorsv1.SteerRequest{CommandId: "st0", SessionId: unknownSession, Text: "x"})
	h.unlock(conn)
	h.served(contractCall(h, "probe again", client.ProbeVendors, &vendorsv1.ProbeVendorsRequest{
		Vendors: []vendorsv1.Vendor{vendorsv1.Vendor_VENDOR_CLAUDE}, Refresh: true,
	}) == nil)
	contractCall(h, "probe of no vendor", client.ProbeVendors, &vendorsv1.ProbeVendorsRequest{
		Vendors: []vendorsv1.Vendor{vendorsv1.Vendor_VENDOR_UNSPECIFIED},
	})
	contractCall(h, "steer without a command id", client.Steer, &vendorsv1.SteerRequest{SessionId: unknownSession, Text: "x"})
	contractCall(h, "steer nobody", client.Steer, &vendorsv1.SteerRequest{CommandId: "st1", SessionId: unknownSession, Text: "x"})
	contractCall(h, "steer with nothing", client.Steer, &vendorsv1.SteerRequest{CommandId: "st2", SessionId: unknownSession})
	contractCall(h, "queue for nobody", client.QueuePrompt, &vendorsv1.QueuePromptRequest{
		CommandId: "q1", SessionId: unknownSession, Text: "x",
	})
	contractCall(h, "cancel prompts of nobody", client.CancelQueuedPrompts, &vendorsv1.CancelQueuedPromptsRequest{
		CommandId: "cq1", SessionId: unknownSession,
	})
	contractCall(h, "mode of nobody", client.SetSessionMode, &vendorsv1.SetSessionModeRequest{
		CommandId: "m1", SessionId: unknownSession, Mode: "plan",
	})
	contractCall(h, "model of nobody", client.SetSessionModel, &vendorsv1.SetSessionModelRequest{
		CommandId: "m2", SessionId: unknownSession, Model: "default",
	})
	contractCall(h, "effort of nobody", client.SetSessionEffort, &vendorsv1.SetSessionEffortRequest{
		CommandId: "m3", SessionId: unknownSession, Effort: "low",
	})
	contractCall(h, "usage of nobody", client.GetContextUsage, &vendorsv1.GetContextUsageRequest{SessionId: unknownSession})
	contractCall(h, "mcp of nobody", client.GetSessionMcpStatus, &vendorsv1.GetSessionMcpStatusRequest{SessionId: unknownSession})
	contractCall(h, "task of nobody", client.StopSessionTask, &vendorsv1.StopSessionTaskRequest{
		CommandId: "t1", SessionId: unknownSession, TaskId: "task-1",
	})
	contractCall(h, "cancel queued of nobody", client.CancelSessionQueued, &vendorsv1.CancelSessionQueuedRequest{
		CommandId: "c1", SessionId: unknownSession,
	})
}

func runVendorControls(h *contractHost) {
	conn, client := h.vendorClient()
	h.unlock(conn)
	started := contractCall(h, "start", client.StartSession, startOf("start-1", vendorsv1.Vendor_VENDOR_CLAUDE, contractWorkspace))
	id := started.GetSession().GetSessionId()
	if id == "" {
		h.t.Fatalf("the %s host started nothing: %v", h.kind, h.seen[len(h.seen)-1].Value)
	}
	h.releaseInit(client)
	steer := func(step, command, text string) *vendorsv1.SteerResponse {
		return contractCall(h, step, client.Steer, &vendorsv1.SteerRequest{CommandId: command, SessionId: id, Text: text})
	}
	mode := func(step, command, value string) *vendorsv1.SetSessionModeResponse {
		return contractCall(h, step, client.SetSessionMode, &vendorsv1.SetSessionModeRequest{CommandId: command, SessionId: id, Mode: value})
	}
	steer("steer with no turn", "steer-0", "too early")
	cancelQueued := &vendorsv1.CancelSessionQueuedRequest{CommandId: "cancel-0", SessionId: id}
	contractCall(h, "cancel queued with no turn", client.CancelSessionQueued, cancelQueued)
	mode("a mode that is never offered", "mode-0", "bypassPermissions")
	h.served(mode("mode", "mode-1", "plan") == nil)
	mode("the same mode command", "mode-1", "plan")
	contractCall(h, "effort that is none", client.SetSessionEffort, &vendorsv1.SetSessionEffortRequest{
		CommandId: "effort-0", SessionId: id, Effort: "extreme",
	})
	h.served(contractCall(h, "effort", client.SetSessionEffort, &vendorsv1.SetSessionEffortRequest{CommandId: "effort-1", SessionId: id, Effort: "high"}) == nil)
	h.served(contractCall(h, "model", client.SetSessionModel, &vendorsv1.SetSessionModelRequest{CommandId: "model-1", SessionId: id, Model: "default"}) == nil)
	h.served(contractCall(h, "context usage", client.GetContextUsage, &vendorsv1.GetContextUsageRequest{SessionId: id}) == nil)
	h.runVendorMcp(client, id)
	contractCall(h, "queue for a vendor that steers", client.QueuePrompt, &vendorsv1.QueuePromptRequest{
		CommandId: "queue-1", SessionId: id, Text: "later",
	})
	contractCall(h, "cancel all prompts", client.CancelQueuedPrompts, &vendorsv1.CancelQueuedPromptsRequest{
		CommandId: "drop-1", SessionId: id,
	})
	contractCall(h, "cancel one prompt", client.CancelQueuedPrompts, &vendorsv1.CancelQueuedPromptsRequest{
		CommandId: "drop-2", SessionId: id, PromptId: "prompt-1",
	})
	h.served(contractCall(h, "send and hold", client.Send, &vendorsv1.SendRequest{CommandId: "held-1", SessionId: id, Text: contractHold}) == nil)
	h.served(steer("steer", "steer-1", "contract more") == nil)
	steer("the same steer", "steer-1", "contract more")
	steer("the same command for another message", "steer-1", "contract other")
	cancelQueued = &vendorsv1.CancelSessionQueuedRequest{CommandId: "cancel-1", SessionId: id}
	h.served(contractCall(h, "cancel queued", client.CancelSessionQueued, cancelQueued) == nil)
	h.awaitState(client, "ready")
	contractCall(h, "list", client.ListSessions, &vendorsv1.ListSessionsRequest{})
	h.readSteered(conn, "controlled", id)
	h.served(contractCall(h, "close", client.CloseSession, &vendorsv1.CloseSessionRequest{CommandId: "controls-close", SessionId: id}) == nil)
	h.awaitState(client, "closed")
	steer("steer when closed", "steer-2", "too late")
	mode("mode when closed", "mode-2", "auto")
}

// runVendorMcp records the MCP controls and the task controls of id.
func (h *contractHost) runVendorMcp(client vendorServiceClient, id string) {
	h.t.Helper()
	h.served(contractCall(h, "mcp status", client.GetSessionMcpStatus, &vendorsv1.GetSessionMcpStatusRequest{SessionId: id}) == nil)
	h.served(contractCall(h, "mcp reconnect", client.ReconnectSessionMcp, &vendorsv1.ReconnectSessionMcpRequest{
		CommandId: "mcp-1", SessionId: id, Name: mcpServer,
	}) == nil)
	contractCall(h, "mcp reconnect of no name", client.ReconnectSessionMcp, &vendorsv1.ReconnectSessionMcpRequest{
		CommandId: "mcp-0", SessionId: id,
	})
	h.served(contractCall(h, "mcp toggle", client.ToggleSessionMcp, &vendorsv1.ToggleSessionMcpRequest{
		CommandId: "mcp-2", SessionId: id, Name: mcpServer,
	}) == nil)
	h.served(contractCall(h, "mcp authenticate", client.AuthenticateSessionMcp, &vendorsv1.AuthenticateSessionMcpRequest{
		CommandId: "mcp-3", SessionId: id, Name: mcpServer,
	}) == nil)
	h.served(contractCall(h, "mcp callback", client.SubmitSessionMcpOAuthCallback, &vendorsv1.SubmitSessionMcpOAuthCallbackRequest{
		CommandId: "mcp-4", SessionId: id, Name: mcpServer, CallbackUrl: "http://localhost/callback?code=contract-code",
	}) == nil)
	h.served(contractCall(h, "stop task", client.StopSessionTask, &vendorsv1.StopSessionTaskRequest{
		CommandId: "task-1", SessionId: id, TaskId: "bg-1",
	}) == nil)
	h.served(contractCall(h, "background task", client.BackgroundSessionTask, &vendorsv1.BackgroundSessionTaskRequest{
		CommandId: "task-2", SessionId: id, ToolUseId: "toolu-1",
	}) == nil)
}
