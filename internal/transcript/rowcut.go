package transcript

// GroupHead is the id of the item that truly starts the work group a window cut in two. older holds the
// items before the window, oldest first, and ends where the window starts; only metadata is read, so they
// need no view. It walks back through the items a group takes in (work, approvals, hooks, and the thoughts
// and invisible items between them) and stops at the first message or notice: the earliest work item it
// passed is the head. It is empty when the group does not reach back past the cut.
func GroupHead(older []RowItem) string {
	head := ""
	for i := len(older) - 1; i >= 0; i-- {
		item := &older[i]
		switch {
		case isWorkKind(item.Kind) || isHookNotice(item) || item.Kind == Approval:
			head = item.ID
		case item.Kind == Reasoning || isInvisible(item):
		case item.Kind == AssistantMessage && item.Meta.TaskID != "":
		default:
			return head
		}
	}
	return head
}
