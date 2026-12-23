package claude

// Nested subagent frame normalization (FUG-254): maps stream-json frames
// carrying parent_tool_use_id into child transcript items linked to their
// owning Subagent item via Metadata.TaskID without mutating lead-turn state.

import (
	"encoding/json"

	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendor"
)

const (
	maxSubagentNestDepth = 16
	roleAssistant        = "assistant"
)

func (n *Normalizer) normalizeNested(line []byte, env *envelope) Observation {
	n.nested++
	obs := Observation{Nested: n.nested}
	parent := n.resolveParentSubagent(env.ParentToolUseID)
	if parent == nil {
		n.logIgnoredFrame(env)
		return obs
	}
	if n.subagentEvents == nil {
		n.subagentEvents = map[string]int{}
	}
	n.subagentEvents[parent.ID]++
	obs.Subagent = &vendor.SubagentObservation{
		ParentItemID: parent.ID,
		Events:       n.subagentEvents[parent.ID],
	}

	switch env.Type {
	case roleAssistant:
		obs.Records, obs.Updates = n.normalizeNestedAssistant(line, env, parent)
	case roleUser:
		obs.Records, obs.Updates = n.normalizeNestedUser(line, parent)
	}
	return obs
}

// resolveParentSubagent walks parentSubagent links to find the owning
// top-level transcript.Subagent item for id.
func (n *Normalizer) resolveParentSubagent(id string) *transcript.Item {
	curr := id
	for range maxSubagentNestDepth {
		if curr == "" {
			return nil
		}
		if original, ok := n.subagentAlias[curr]; ok {
			curr = original
		}
		if item := n.items[curr]; item != nil && item.Kind == transcript.Subagent {
			return item
		}
		next, ok := n.parentSubagent[curr]
		if !ok || next == curr {
			return nil
		}
		curr = next
	}
	return nil
}

func (n *Normalizer) normalizeNestedAssistant(line []byte, env *envelope, parent *transcript.Item) ([]transcript.Item, []Update) {
	var w wireAssistant
	if json.Unmarshal(line, &w) != nil {
		return nil, nil
	}
	updates := n.recordSubagentModel(env.ParentToolUseID, parent, w.Message.Model)
	rawRef := n.rawRef(env)
	records := make([]transcript.Item, 0, len(w.Message.Content))
	for i := range w.Message.Content {
		if item, ok := n.nestedAssistantBlock(w.Message, &w.Message.Content[i], parent, rawRef); ok {
			records = append(records, item)
		}
	}
	return records, updates
}

// recordSubagentModel keeps on the subagent item the model its own frames name: a run that only calls tools
// has no message to read it from. The item is revised only when the model changes, and a frame of a subagent
// nested deeper names another agent's model.
func (n *Normalizer) recordSubagentModel(from string, parent *transcript.Item, model string) []Update {
	if original, ok := n.subagentAlias[from]; ok {
		from = original
	}
	meta, ok := parent.Metadata.(transcript.SubagentMetadata)
	if model = transcript.KnownModel(model); !ok || model == "" || model == meta.ModelID || from != parent.ID {
		return nil
	}
	meta.ModelID = model
	return []Update{n.reviseSubagent(parent, &meta, nil)}
}

func (n *Normalizer) nestedAssistantBlock(msg wireMessage, block *wireBlock, parent *transcript.Item, rawRef string) (transcript.Item, bool) {
	switch block.Type {
	case contentTypeText:
		item := n.textItem(msg, block, transcript.AssistantMessage,
			transcript.AssistantMessageMetadata{ModelID: msg.Model, TaskID: parent.ID},
			transcript.AssistantMessageContent{Text: block.Text})
		item.TurnID = parent.TurnID
		return item, true
	case contentTypeThinking:
		item := n.textItem(msg, block, transcript.Reasoning,
			transcript.ReasoningMetadata{Status: "plain", TaskID: parent.ID},
			transcript.ReasoningContent{Text: block.Thinking})
		item.TurnID = parent.TurnID
		return item, true
	case "tool_use":
		return n.nestedToolUseItem(block, parent, rawRef)
	default:
		return transcript.Item{}, false
	}
}

func (n *Normalizer) nestedToolUseItem(block *wireBlock, parent *transcript.Item, rawRef string) (transcript.Item, bool) {
	if block.ID == "" {
		return transcript.Item{}, false
	}
	item := transcript.Item{
		ID:        block.ID,
		SessionID: n.session,
		TurnID:    parent.TurnID,
		Kind:      transcript.ToolCall,
		RawRef:    rawRef,
		Metadata:  transcript.ToolCallMetadata{ToolName: block.Name, Status: toolPending, TaskID: parent.ID},
		Content:   transcript.ToolCallContent{Title: block.Name, Input: string(block.Input)},
	}
	n.items[block.ID] = &item
	n.adoptChild(parent.ID, block.ID)
	if block.Name == toolTask || block.Name == toolAgent {
		if n.parentSubagent == nil {
			n.parentSubagent = map[string]string{}
		}
		n.parentSubagent[block.ID] = parent.ID
	}
	return item, true
}

func (n *Normalizer) normalizeNestedUser(line []byte, parent *transcript.Item) ([]transcript.Item, []Update) {
	var w wireUser
	if json.Unmarshal(line, &w) != nil {
		return nil, nil
	}
	blocks := toolResultBlocks(w.Message.Content)
	if len(blocks) == 0 {
		return nil, nil
	}
	var records []transcript.Item
	updates := make([]Update, 0, len(blocks))
	for _, result := range blocks {
		item := n.items[result.ToolUseID]
		if item == nil || item.Kind != transcript.ToolCall {
			continue
		}
		updates = append(updates, n.toolCallUpdate(item, result.IsError, toolResultText(result.Content)))
		fileChanges := n.fileChangeOnSuccess(item, result.IsError)
		for i := range fileChanges {
			fc := &fileChanges[i]
			if meta, ok := fc.Metadata.(transcript.FileChangeMetadata); ok {
				meta.TaskID = parent.ID
				fc.Metadata = meta
			}
			records = append(records, *fc)
		}
		n.releaseToolCall(result.ToolUseID)
	}
	return records, updates
}
