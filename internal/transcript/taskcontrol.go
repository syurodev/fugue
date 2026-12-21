package transcript

// The task control facts of a row (FUG-548): whether Stop and Background may show on a running tool or
// subagent. They are the row's half of the decision; the client also needs the session's
// background_task_control capability (ComposerSession) before it draws either button.

// applyTaskControl sets the control facts of a running row. A row that waits for the user (an approval or a
// question) is not a task to control, and a subagent already in the background cannot be sent there again.
func applyTaskControl(item *RowItem, spec *RowSpec) {
	if !spec.Running || spec.Action != "" || !isRunningStep(item) {
		return
	}
	spec.TaskID = item.Meta.TaskID
	spec.CanStop = item.Meta.TaskID != ""
	spec.CanBackground = SubagentPhase(item) != PhaseBackground
}
