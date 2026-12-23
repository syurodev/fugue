package claude

// Mapping of the tool-bearing events into transcript items (transcript §4):
// assistant text and thinking blocks, tool_use into tool_call, plan and
// subagent items, tool_result updates, and the file_change items the Edit,
// Write and MultiEdit tools produce on success. Item identity is the vendor's
// own id — the tool_use id for tools, the message id plus a per-message block
// counter for text and thinking — so updates match what the CLI reports.

import (
	"encoding/json"
	"strconv"

	"github.com/syurodev/fugue/internal/transcript"
)

// Tool statuses (transcript §3).
const (
	toolPending   = "pending"
	toolSucceeded = "succeeded"
	toolFailed    = "failed"
	toolDenied    = "denied"
)

// Tool names the normalizer maps specially (transcript §4).
const (
	toolEdit      = "Edit"
	toolWrite     = "Write"
	toolMultiEdit = "MultiEdit"
	toolTodoWrite = "TodoWrite"
	// toolSendMessage is the one call that can resume an ended subagent.
	toolSendMessage = "SendMessage"
)

func (n *Normalizer) normalizeAssistant(line []byte, env *envelope) Observation {
	var w wireAssistant
	if json.Unmarshal(line, &w) != nil {
		return n.unsupported(env, noticeLabel(env))
	}
	n.openUnsolicitedTurn(env)
	var obs Observation
	for i := range w.Message.Content {
		records, updates := n.recordBlock(w.Message, &w.Message.Content[i], env)
		obs.Records = append(obs.Records, records...)
		obs.Updates = append(obs.Updates, updates...)
	}
	return obs
}

// recordBlock maps one content block. A message can arrive as several events
// (one block each), so text and thinking ids count per message.
func (n *Normalizer) recordBlock(msg wireMessage, block *wireBlock, env *envelope) ([]transcript.Item, []Update) {
	switch block.Type {
	case contentTypeText:
		return []transcript.Item{n.textItem(msg, block, transcript.AssistantMessage,
			transcript.AssistantMessageMetadata{ModelID: msg.Model},
			transcript.AssistantMessageContent{Text: block.Text})}, nil
	case contentTypeThinking:
		return []transcript.Item{n.textItem(msg, block, transcript.Reasoning,
			transcript.ReasoningMetadata{Status: "plain"},
			transcript.ReasoningContent{Text: block.Thinking})}, nil
	case "tool_use":
		return n.recordToolUse(block, env)
	default:
		obs := n.unsupported(env, "assistant/"+block.Type)
		return obs.Records, obs.Updates
	}
}

// textItemID is the id of a message's nth text or thinking item. The stream
// path computes the same id before the item is recorded, so the live row and
// the stored item are one row.
func textItemID(msgID, blockType string, ordinal int) string {
	return msgID + "-" + blockType + "-" + strconv.Itoa(ordinal)
}

// textItem mints the per-message text/thinking item with a stable counter id.
func (n *Normalizer) textItem(msg wireMessage, block *wireBlock, kind transcript.Kind,
	metadata transcript.Metadata, content transcript.Content,
) transcript.Item {
	key := msg.ID + ":" + block.Type
	ordinal := n.countText(key)
	return transcript.Item{
		ID:        textItemID(msg.ID, block.Type, ordinal),
		SessionID: n.session,
		TurnID:    n.currentTurnID(),
		Kind:      kind,
		RawRef:    msg.ID,
		Metadata:  metadata,
		Content:   content,
	}
}

func (n *Normalizer) recordToolUse(block *wireBlock, env *envelope) ([]transcript.Item, []Update) {
	// Tool identity is the vendor's tool_use id; without one no update can
	// ever match the item, so the event becomes a notice instead of an
	// item with an empty id the transcript model rejects.
	if block.ID == "" {
		obs := n.unsupported(env, "assistant/tool_use")
		return obs.Records, obs.Updates
	}
	switch block.Name {
	case toolTodoWrite:
		return n.recordPlan(block, env)
	case toolTask, toolAgent:
		return []transcript.Item{n.subagentItem(block, env)}, nil
	default:
		return []transcript.Item{n.toolCallItem(block, env)}, nil
	}
}

func (n *Normalizer) toolCallItem(block *wireBlock, env *envelope) transcript.Item {
	item := transcript.Item{
		ID:        block.ID,
		SessionID: n.session,
		TurnID:    n.currentTurnID(),
		Kind:      transcript.ToolCall,
		RawRef:    n.rawRef(env),
		Metadata:  transcript.ToolCallMetadata{ToolName: block.Name, Status: toolPending},
		Content:   transcript.ToolCallContent{Title: block.Name, Input: string(block.Input)},
	}
	n.items[block.ID] = &item
	return item
}

// subagentItem records a Task or Agent tool call as a subagent item (§4);
// nested events under it are counted on the observation and its task frames
// revise it (subagent_tasks.go).
func (n *Normalizer) subagentItem(block *wireBlock, env *envelope) transcript.Item {
	var input struct {
		SubagentType    string `json:"subagent_type"`
		Description     string `json:"description"`
		RunInBackground bool   `json:"run_in_background"`
	}
	// A Task input the decoder cannot read still records the subagent with
	// the fields it has; the raw event keeps the rest (TR-05).
	if err := json.Unmarshal(block.Input, &input); err != nil {
		input.SubagentType, input.Description, input.RunInBackground = "", "", false
	}
	item := transcript.Item{
		ID:        block.ID,
		SessionID: n.session,
		TurnID:    n.currentTurnID(),
		Kind:      transcript.Subagent,
		RawRef:    n.rawRef(env),
		Metadata:  transcript.SubagentMetadata{Status: toolPending, Background: input.RunInBackground},
		Content:   transcript.SubagentContent{Name: input.SubagentType, Description: input.Description},
	}
	n.items[block.ID] = &item
	n.registerSubagent(block.ID, input.RunInBackground)
	return item
}

// recordPlan maps a TodoWrite call: the plan item carries the whole list and
// every later call in the same turn updates it (§4).
func (n *Normalizer) recordPlan(block *wireBlock, env *envelope) ([]transcript.Item, []Update) {
	var input struct {
		Todos []struct {
			Content    string `json:"content"`
			Status     string `json:"status"`
			ActiveForm string `json:"activeForm"`
		} `json:"todos"`
	}
	if json.Unmarshal(block.Input, &input) != nil {
		obs := n.unsupported(env, "assistant/TodoWrite")
		return obs.Records, obs.Updates
	}
	steps := make([]string, 0, len(input.Todos))
	current := 0
	for i, todo := range input.Todos {
		steps = append(steps, todo.Content)
		if todo.Status == "in_progress" {
			current = i + 1
		}
	}
	meta := transcript.PlanMetadata{Steps: len(steps), Current: current}
	content := transcript.PlanContent{Steps: steps}
	planID := n.currentTurnID() + "-plan"
	if n.planID != planID {
		delete(n.items, n.planID)
		n.planID = planID
	}
	if item, ok := n.items[planID]; ok {
		next := bumpRevision(item)
		next.Metadata = meta
		next.Content = content
		return nil, []Update{{Before: *item, After: next}}
	}
	item := transcript.Item{
		ID:        planID,
		SessionID: n.session,
		TurnID:    n.currentTurnID(),
		Kind:      transcript.Plan,
		RawRef:    n.rawRef(env),
		Metadata:  meta,
		Content:   content,
	}
	n.items[planID] = &item
	return []transcript.Item{item}, nil
}

func (n *Normalizer) normalizeUser(line []byte, env *envelope) Observation {
	var w wireUser
	if json.Unmarshal(line, &w) != nil {
		return n.unsupported(env, noticeLabel(env))
	}
	if isInterruptEcho(w.Message.Content) {
		return Observation{}
	}
	if out, ok := localCommandOutput(w.Message.Content); ok {
		return n.localCommandEcho(env, out)
	}
	if w.IsSynthetic {
		return n.compactSummary(env, &w)
	}
	if w.IsReplay {
		return n.handleUserReplay(env, &w)
	}
	blocks := toolResultBlocks(w.Message.Content)
	if len(blocks) == 0 {
		return n.unsupported(env, noticeLabel(env))
	}
	var obs Observation
	receipt := launchReceipt(w.ToolUseResult)
	for _, result := range blocks {
		records, updates := n.applyToolResult(result, receipt, env)
		obs.Records = append(obs.Records, records...)
		obs.Updates = append(obs.Updates, updates...)
	}
	return obs
}

func (n *Normalizer) handleUserReplay(env *envelope, w *wireUser) Observation {
	if sendTurn, isSend := n.sendTurns[w.UUID]; isSend {
		delete(n.sendTurns, w.UUID)
		if n.vendorTurn != "" {
			n.vendorTurn = ""
			return n.absorbedSendNotice(env, sendTurn)
		}
		return Observation{}
	}
	return n.handleSteerReplay(env, w)
}

func (n *Normalizer) handleSteerReplay(env *envelope, w *wireUser) Observation {
	targetTurn, isSteer := n.steerTurns[w.UUID]
	if !isSteer {
		return Observation{}
	}
	delete(n.steerTurns, w.UUID)
	wasFinished := n.turnFinished[targetTurn]
	if !n.hasPendingSteers(targetTurn) {
		delete(n.turnFinished, targetTurn)
	}
	if !wasFinished {
		return Observation{}
	}
	vendorTurnID := "vendor-" + w.UUID
	n.vendorTurn = vendorTurnID
	item := transcript.Item{
		ID:        "notice-" + n.rawRef(env),
		SessionID: n.session,
		TurnID:    vendorTurnID,
		Kind:      transcript.Notice,
		RawRef:    n.rawRef(env),
		Metadata:  transcript.NoticeMetadata{Level: noticeLevelInfo, Code: "late_steer"},
		Content:   transcript.NoticeContent{Text: "vendor opened separate turn for late steer"},
	}
	return Observation{Records: []transcript.Item{item}}
}

func (n *Normalizer) absorbedSendNotice(env *envelope, sendTurn string) Observation {
	item := transcript.Item{
		ID:        "notice-" + n.rawRef(env),
		SessionID: n.session,
		TurnID:    sendTurn,
		Kind:      transcript.Notice,
		RawRef:    n.rawRef(env),
		Metadata:  transcript.NoticeMetadata{Level: noticeLevelInfo, Code: "absorbed_into_vendor_turn"},
		Content:   transcript.NoticeContent{Text: "send absorbed into vendor turn"},
	}
	return Observation{Records: []transcript.Item{item}}
}

// applyToolResult resolves a pending item by the tool_use id: tool calls take
// status and output, subagents take result and status. A successful file-edit
// tool also records its file_change item, with the diff computed from the tool
// input (§4). A tool result no pending item waits for becomes a notice.
func (n *Normalizer) applyToolResult(result wireToolResult, receipt bool, env *envelope) ([]transcript.Item, []Update) {
	item := n.items[result.ToolUseID]
	if item == nil && n.lateFrame(result.ToolUseID, "user/tool_result") {
		return nil, nil
	}
	if item == nil {
		obs := n.unsupported(env, "user/tool_result")
		return obs.Records, obs.Updates
	}
	output := toolResultText(result.Content)
	// The kind decides the update shape; plan items update from TodoWrite
	// inputs, not from tool results.
	if item.Kind == transcript.Subagent {
		if update, ok := n.subagentResult(item, result.IsError, receipt, output); ok {
			return nil, []Update{update}
		}
		return nil, nil
	}
	if item.Kind == transcript.ToolCall {
		updates := []Update{n.toolCallUpdate(item, result.IsError, output)}
		records := n.fileChangeOnSuccess(item, result.IsError)
		n.releaseToolCall(result.ToolUseID)
		return records, updates
	}
	return nil, nil
}

// subagentResult settles a subagent from its tool result. A subagent that
// already ended through its task_notification keeps that outcome (the result
// only wraps the same report). A launch receipt (the frame's tool_use_result
// says so, whatever order the task frames come in and whether or not the input
// asked for it) marks the run as background and keeps it running; the receipt
// text carries the agent id and an output path and is never copied. A failed
// call still fails the item.
func (n *Normalizer) subagentResult(item *transcript.Item, isError, receipt bool, output string) (Update, bool) {
	_, run, meta, open := n.openSubagent(item.ID)
	if !open {
		return Update{}, false
	}
	if receipt && !isError {
		run.background = true
		n.activity.BackgroundAgents = n.backgroundAgents()
		if meta.Background && meta.Status == subagentRunning {
			return Update{}, false
		}
		meta.Background, meta.Status = true, subagentRunning
		return n.reviseSubagent(item, &meta, nil), true
	}
	if run.background && !isError {
		return Update{}, false
	}
	meta.Status = toolSucceeded
	if isError {
		meta.Status = toolFailed
	}
	run.done = true
	update := n.reviseSubagent(item, &meta, &output)
	n.releaseSubagent(item.ID)
	n.activity.BackgroundAgents = n.backgroundAgents()
	return update, true
}

func (n *Normalizer) toolCallUpdate(item *transcript.Item, isError bool, output string) Update {
	before := *item
	next := bumpRevision(item)
	status := toolSucceeded
	if isError {
		status = toolFailed
	}
	if meta, ok := next.Metadata.(transcript.ToolCallMetadata); ok {
		// A denial keeps its status when the error tool result follows it:
		// the CLI refused to run the tool, it did not fail running (VR-04).
		if meta.Status != toolDenied {
			meta.Status = status
		}
		next.Metadata = meta
	}
	if content, ok := next.Content.(transcript.ToolCallContent); ok && output != "" {
		content.Output = output
		next.Content = content
	}
	*item = next
	return Update{Before: before, After: next}
}

// fileChangeOnSuccess records the file_change item of a successful Edit, Write
// or MultiEdit call, with the diff computed from the recorded tool input.
func (n *Normalizer) fileChangeOnSuccess(item *transcript.Item, isError bool) []transcript.Item {
	meta, ok := item.Metadata.(transcript.ToolCallMetadata)
	if isError || !ok || (meta.ToolName != toolEdit && meta.ToolName != toolWrite && meta.ToolName != toolMultiEdit) {
		return nil
	}
	content, hasContent := item.Content.(transcript.ToolCallContent)
	if !hasContent {
		return nil
	}
	change, path, diff, added, removed := fileChange(meta.ToolName, []byte(content.Input))
	return []transcript.Item{{
		ID:        item.ID + "-file",
		SessionID: n.session,
		TurnID:    item.TurnID,
		Kind:      transcript.FileChange,
		RawRef:    item.RawRef,
		Metadata:  transcript.FileChangeMetadata{Change: change, Added: added, Removed: removed},
		Content:   transcript.FileChangeContent{Path: path, Diff: diff},
	}}
}
