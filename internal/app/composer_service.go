package app

// The composer's rules (FUG-396): host-computed answers the prompt composer
// draws, so a client only renders them. Each method is a read that changes
// nothing. The rules themselves are pure and live in internal/vendor
// (composer_*.go); this file gathers their inputs from the stores, the
// workspace service, the probes and the model listings.

import (
	"context"
	"slices"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/vendor"
)

// The rule types the Host API maps; internal/hostapi reaches the vendor rules
// only through the application layer.
type (
	// DraftChoice is what a draft starts a session with.
	DraftChoice = vendor.DraftChoice
	// ModelMenuGroup is one vendor's section of the model menu.
	ModelMenuGroup = vendor.MenuGroup
	// ModelMenuRow is one row of a model menu group.
	ModelMenuRow = vendor.MenuRow
	// AttachmentCandidate is what a client knows about a file before reading it.
	AttachmentCandidate = vendor.AttachmentCandidate
	// AttachmentVerdict is the host's reading of one candidate.
	AttachmentVerdict = vendor.AttachmentVerdict
	// PermissionChip is what the permission chip shows.
	PermissionChip = vendor.PermissionChip
	// AttachmentKind is how an adapter carries an attachment.
	AttachmentKind = vendor.AttachmentKind
	// EnterDecision is what Enter does in a session's composer.
	EnterDecision = vendor.EnterDecision
	// ContextRefreshPolicy is the host's hint for re-reading the context usage.
	ContextRefreshPolicy = vendor.ContextRefreshPolicy
)

// The limits and fixed lines the composer reads carry.
const (
	RefreshOnTurnEnd        = vendor.RefreshOnTurnEnd
	RefreshOnCompaction     = vendor.RefreshOnCompaction
	RefreshOnModelChange    = vendor.RefreshOnModelChange
	AttachmentMaxCount      = vendor.MaxAttachments
	AttachmentMaxFileBytes  = vendor.MaxAttachmentBytes
	AttachmentMaxTotalBytes = vendor.MaxAttachmentTotalBytes
	AttachmentMaxTextBytes  = vendor.MaxInlineTextBytes
	AttachmentKindImage     = vendor.AttachmentImage
	AttachmentKindPDF       = vendor.AttachmentPDF
	AttachmentKindText      = vendor.AttachmentText
	AttachmentKindUnknown   = vendor.AttachmentUnknown
	EnterSend               = vendor.EnterSend
	EnterSteer              = vendor.EnterSteer
	EnterQueue              = vendor.EnterQueue
	EnterBlocked            = vendor.EnterBlocked
	StoppedQuietHint        = vendor.QuietStopHint
	StoppedResumingHint     = vendor.ResumingHint
	CommandNoteNoList       = vendor.NoteNoList
	CommandNoteFromLast     = vendor.NoteFromLastSession
)

// DraftComposerQuery asks for the draft composer's answers. A nil Choice reads
// the defaults of the workspace's latest session instead.
type DraftComposerQuery struct {
	WorkspaceID string
	Choice      *DraftChoice
	Query       string
}

// DraftComposerView is the draft composer's answer.
type DraftComposerView struct {
	Defaults, Choice DraftChoice
	UsableRoots      []string
	SendBlocked      bool
	SendHint         string
	Groups           []ModelMenuGroup
	RecentModels     []string
	ChipModel        string
	ChipEffort       string
	EffortSupported  bool
	EffortOptions    []EffortOptionView
	EffortResetNote  string
	// PermissionOptions and PermissionChip are the choice's vendor modes and the
	// chip for the draft's chosen mode (a draft has not started).
	PermissionOptions []vendor.ModeInfo
	PermissionChip    vendor.PermissionChip
	// WorkspaceName and FolderName are the draft's workspace and the folder it
	// would run in; FolderName is empty when the user must pick one.
	WorkspaceName string
	FolderName    string
}

// EffortOptionView is one level of the effort menu.
type EffortOptionView struct{ ID, Label string }

// DraftComposer reads the workspace's sessions and roots, probes every vendor
// and reads its model listing (from the cache when fresh), then applies the
// draft rules.
func (s *VendorService) DraftComposer(ctx context.Context, principal string, q *DraftComposerQuery) (DraftComposerView, error) {
	if err := authorizeVendor(principal); err != nil {
		return DraftComposerView{}, err
	}
	ctx, cancel := context.WithTimeout(ctx, VendorUnaryLimit)
	defer cancel()
	name, roots, known, err := s.usableRoots(ctx, q.WorkspaceID)
	if err != nil {
		return DraftComposerView{}, err
	}
	sessions, err := s.draftSessions(ctx)
	if err != nil {
		return DraftComposerView{}, err
	}
	view := DraftComposerView{UsableRoots: roots, WorkspaceName: name}
	view.Defaults = vendor.DefaultDraftChoice(q.WorkspaceID, roots, sessions)
	view.Choice = effectiveChoice(q, &view.Defaults)
	view.SendBlocked, view.SendHint = vendor.DraftSendGuard(known, roots, view.Choice.RootName)
	if known && slices.Contains(roots, view.Choice.RootName) {
		view.FolderName = view.Choice.RootName
	}

	inputs := s.menuInputs(ctx, principal)
	view.Groups = vendor.BuildModelMenu(inputs, &view.Choice, q.Query)
	view.RecentModels = vendor.RecentModels(sessions, view.Choice.Vendor, q.WorkspaceID)

	view.fillEffort(inputs)
	view.fillPermission(inputs)
	return view, nil
}

// fillPermission sets the choice's vendor modes and the chip for its mode.
func (v *DraftComposerView) fillPermission(inputs []vendor.MenuVendorInput) {
	for i := range inputs {
		if inputs[i].Vendor == v.Choice.Vendor {
			v.PermissionOptions = vendor.PermissionOptions(inputs[i].Modes, nil)
			v.PermissionChip = vendor.NewPermissionChip(inputs[i].Modes, inputs[i].ModeSwitch, v.Choice.PermissionMode, "", false)
		}
	}
}

// effectiveChoice is the request's choice, or the defaults when it names none.
func effectiveChoice(q *DraftComposerQuery, defaults *DraftChoice) DraftChoice {
	if q.Choice == nil {
		return *defaults
	}
	c := *q.Choice
	c.WorkspaceID = q.WorkspaceID
	if c.Vendor == "" {
		c.Vendor = VendorClaude
	}
	return c
}

// fillEffort sets the model chip's texts and the effort menu for the choice's
// vendor: a vendor without effort, or one whose probe failed, offers none.
func (v *DraftComposerView) fillEffort(inputs []vendor.MenuVendorInput) {
	var cur *vendor.MenuVendorInput
	for i := range inputs {
		if inputs[i].Vendor == v.Choice.Vendor {
			cur = &inputs[i]
		}
	}
	v.EffortSupported = cur != nil && cur.ProbeKnown && cur.HasEffort
	v.ChipModel, v.ChipEffort = vendor.ModelChipLabel(v.Choice.Vendor, v.Choice.Model, v.Choice.Effort, v.EffortSupported)
	if !v.EffortSupported {
		return
	}
	offered := vendor.EffortsForModel(vendor.CapabilityEfforts(true), cur.Listing, v.Choice.Model)
	for _, l := range vendor.EffortLevels() {
		if l.ID == "" || slices.Contains(offered, l.ID) {
			v.EffortOptions = append(v.EffortOptions, EffortOptionView{ID: l.ID, Label: l.Label})
		}
	}
	v.EffortResetNote = vendor.EffortResetNote(v.Choice.Effort, v.Choice.Model, offered)
}

// usableRoots names the workspace and its roots that exist on disk. known is
// false when no workspace is named: nothing is blocked then.
func (s *VendorService) usableRoots(ctx context.Context, workspaceID string) (name string, roots []string, known bool, err error) {
	if workspaceID == "" {
		return "", nil, false, nil
	}
	ws, err := s.workspaces.GetWorkspace(ctx, workspaceID)
	if err != nil {
		return "", nil, false, publicWorkspaceError(err)
	}
	for _, r := range ws.Roots {
		if !slices.Contains(ws.MissingRoots, r.Name) {
			roots = append(roots, r.Name)
		}
	}
	return ws.Name, roots, true, nil
}

func (s *VendorService) draftSessions(ctx context.Context) ([]vendor.DraftSession, error) {
	ctx, cancel := context.WithTimeout(ctx, VendorUnaryLimit)
	defer cancel()
	rows, _, err := s.store.SessionList(ctx)
	if err != nil {
		return nil, publicVendorError(err)
	}
	out := make([]vendor.DraftSession, 0, len(rows))
	for i := range rows {
		r := &rows[i]
		out = append(out, vendor.DraftSession{
			Vendor: r.Vendor, WorkspaceID: r.WorkspaceID, RootName: r.WorkspaceRoot,
			Model: r.Model, Effort: r.Effort, UpdatedAt: r.UpdatedAt,
		})
	}
	return out, nil
}

// menuInputs probes and lists every menu vendor in parallel. A vendor without
// an adapter reads as not installed; a listing that fails reads as failed, so
// one slow or broken vendor never blocks the others' groups.
func (s *VendorService) menuInputs(ctx context.Context, principal string) []vendor.MenuVendorInput {
	return s.menuInputsFor(ctx, principal, vendor.MenuVendors())
}

// menuInputsFor probes and lists the named vendors; the team proposal draft
// reads it for the vendors of its plan.
func (s *VendorService) menuInputsFor(ctx context.Context, principal string, names []string) []vendor.MenuVendorInput {
	inputs := make([]vendor.MenuVendorInput, len(names))
	tasks := make([]*supervise.Task, len(names))
	for i, name := range names {
		inputs[i] = vendor.MenuVendorInput{Vendor: name}
		tasks[i] = supervise.Go(ctx, "app.composer-menu:"+name, func(taskCtx context.Context) error {
			inputs[i] = s.menuInput(taskCtx, principal, name)
			return nil
		})
	}
	for _, task := range tasks {
		<-task.Done()
	}
	return inputs
}

func (s *VendorService) menuInput(ctx context.Context, principal, name string) vendor.MenuVendorInput {
	in := vendor.MenuVendorInput{Vendor: name, ProbeKnown: true, Outcome: CheckNotInstalled}
	if _, err := s.adapterFor(name); err != nil {
		return in
	}
	probes, err := s.Probe(ctx, principal, []string{name})
	if err != nil || len(probes) != 1 {
		in.Outcome = CheckFailed
		return in
	}
	in.Outcome, in.Login, in.HasEffort = probes[0].Outcome, probes[0].Login, probes[0].Capability.Effort
	in.Modes, in.ModeSwitch = probes[0].Capability.Mode.Info, probes[0].Capability.Mode.Switch
	if in.Outcome == CheckNotInstalled {
		return in
	}
	models, err := s.ListModels(ctx, principal, name, "", false)
	if code := errcode.CodeOf(err); code == errcode.Canceled || code == errcode.DeadlineExceeded {
		// The listing outlives this call and fills the cache: the group says it
		// is loading and the client asks again, as it does for a stale cache.
		in.Listing = &vendor.Listing{Refreshing: true}
		return in
	}
	if err != nil {
		in.Listing = &vendor.Listing{UnavailableReason: ModelUnavailableFailed}
		return in
	}
	listing := vendor.Listing{UnavailableReason: models.UnavailableReason, Refreshing: models.Refreshing}
	for i := range models.Models {
		m := &models.Models[i]
		listing.Models = append(listing.Models, vendor.Model{ID: m.ID, Label: m.Label, IsDefault: m.IsDefault, Efforts: m.Efforts, EffortsKnown: m.EffortsKnown})
	}
	in.Listing = &listing
	return in
}

// CommandMenuQuery asks for the slash menu of a session, or of a draft pane
// when SessionID is empty.
type CommandMenuQuery struct {
	SessionID   string
	Vendor      string
	WorkspaceID string
	RootName    string
	Query       string
	MidPrompt   bool
}

// CommandMenuView is the slash menu plus the revision of the list it used: the
// session's commands revision, or for a draft the seen revision.
type CommandMenuView struct {
	Menu         vendor.CommandMenu
	Revision     uint64
	SeenRevision uint64
}

// CommandMenu builds the slash menu. A session pane reads its live session's
// list; a draft pane reads the list last seen for its vendor, workspace and
// root, or none before the first send.
func (s *VendorService) CommandMenu(ctx context.Context, principal string, q *CommandMenuQuery) (CommandMenuView, error) {
	if err := authorizeVendor(principal); err != nil {
		return CommandMenuView{}, err
	}
	opts := vendor.CommandMenuOptions{Draft: q.SessionID == "", MidPrompt: q.MidPrompt}
	if q.SessionID != "" {
		groups, rev, err := s.Commands(ctx, principal, q.SessionID)
		if err != nil {
			return CommandMenuView{}, err
		}
		menu := vendor.BuildCommandMenu(groups[0].VendorCommands, fugueEntries(groups[1].FugueCommands), true, q.Query, opts)
		return CommandMenuView{Menu: menu, Revision: rev}, nil
	}
	var (
		list []vendor.SlashCommand
		seen uint64
		have bool
	)
	if s.sessions != nil {
		list, seen, have = s.sessions.seen.get(seenKey(q.Vendor, q.WorkspaceID, q.RootName))
	}
	menu := vendor.BuildCommandMenu(list, fugueEntries(fugueCommandRegistry()), have, q.Query, opts)
	return CommandMenuView{Menu: menu, SeenRevision: seen}, nil
}

func fugueEntries(in []FugueCommand) []vendor.FugueCommandEntry {
	out := make([]vendor.FugueCommandEntry, 0, len(in))
	for _, c := range in {
		out = append(out, vendor.FugueCommandEntry{Name: c.Name, Available: c.Available})
	}
	return out
}

// ComposerStateView is what a session's composer needs besides its draft.
type ComposerStateView struct {
	Stopped bool
	// SendResumes is true when Send on a stopped session resumes it.
	SendResumes bool
	Banner      vendor.StoppedNotice
	// LockedText is the line above a composer that cannot send; empty while Send
	// works or resumes the session.
	LockedText        string
	ContextPolicy     vendor.ContextRefreshPolicy
	MultiAgent        []string
	PermissionOptions []vendor.ModeInfo
	PermissionChip    vendor.PermissionChip
	// Enter is what Enter does and why it is blocked (FUG-414).
	Enter vendor.EnterDecision
	// Session carries the facts the composer reads about the open session.
	Session ComposerSessionView
	// Queue is the session's held prompts and QueueMax the most it holds.
	Queue    []QueuedPromptView
	QueueMax int
	// QueueNotice is the host's line about prompts it dropped without sending.
	QueueNotice string
}

// ComposerSessionView is the open session's facts for the composer.
type ComposerSessionView struct {
	Vendor, State, Activity, Model, WorkspaceID, PermissionMode string
	// ActivityLabel and ThinkingTokensLabel are the host's wording of the live
	// turn line; ActivityThinkingTokens is the count behind the second.
	ActivityLabel, ThinkingTokensLabel string
	ActivityThinkingTokens             int64
	// RootName names the workspace root the session runs in, never a path.
	RootName string
	// Effort is the session's effort level, empty for the vendor's default.
	Effort string
	// Resumable is the host's reading of the stored resume id (see VendorSessionView).
	Resumable bool
	// Closable is set when Close is offered: the session is detached, so Close records it closed.
	Closable bool
	// BackgroundTaskControl is set when the vendor can stop and background a task and the session is live; the
	// two labels are the host's wording of those buttons and stay empty otherwise (FUG-548).
	BackgroundTaskControl              bool
	TaskBackgroundLabel, TaskStopLabel string
}

// Wording of the task control buttons of a running tool or subagent row.
const (
	taskBackgroundLabel = "Background"
	taskStopLabel       = "Stop"
)

// ComposerState reads one session and applies the stopped-session rules. The
// exit code is the client's reading of the transcript's vendor_exit notice.
func (s *VendorService) ComposerState(ctx context.Context, principal, sessionID string, exitCode *int) (ComposerStateView, error) {
	if err := authorizeVendor(principal); err != nil {
		return ComposerStateView{}, err
	}
	if sessionID == "" {
		return ComposerStateView{}, errcode.New(errcode.InvalidArgument, "the composer state needs a session")
	}
	ctx, cancel := context.WithTimeout(ctx, VendorUnaryLimit)
	defer cancel()
	v, err := s.view(ctx, sessionID)
	if err != nil {
		return ComposerStateView{}, err
	}
	// A vendor whose probe did not succeed has no modes to offer.
	var modes vendor.ModeCapability
	if probes, probeErr := s.Probe(ctx, principal, []string{v.Vendor}); probeErr == nil && len(probes) == 1 {
		modes = probes[0].Capability.Mode
	}
	out := composerStateOf(&v, exitCode, modes)
	out.Queue = s.sessions.prompts.List(sessionID)
	out.QueueNotice = s.sessions.prompts.Notice(sessionID)
	out.fillEnter(&v, s.steerCapable(v.Vendor))
	out.fillTaskControl(s.taskControlCapable(v.Vendor))
	return out, nil
}

// steerCapable reads the vendor's capability.steer; a vendor with no adapter
// cannot steer.
func (s *VendorService) steerCapable(vendorName string) bool {
	adapter, err := s.adapterFor(vendorName)
	return err == nil && capabilityOf(adapter).Steer
}

// taskControlCapable reads the vendor's capability.background_task_control; a vendor with no adapter cannot
// control a task.
func (s *VendorService) taskControlCapable(vendorName string) bool {
	adapter, err := s.adapterFor(vendorName)
	return err == nil && capabilityOf(adapter).BackgroundTaskControl
}

// fillTaskControl offers Stop and Background only on a session that is live: a stopped one has no task left to
// control, whatever the vendor can do.
func (v *ComposerStateView) fillTaskControl(capable bool) {
	if !capable || v.Stopped {
		return
	}
	v.Session.BackgroundTaskControl = true
	v.Session.TaskBackgroundLabel, v.Session.TaskStopLabel = taskBackgroundLabel, taskStopLabel
}

// fillEnter sets what Enter does, the session facts and the queue's limit.
func (v *ComposerStateView) fillEnter(sess *VendorSessionView, steer bool) {
	v.QueueMax = vendor.MaxQueuedPrompts
	v.Session = ComposerSessionView{
		Vendor: sess.Vendor, State: sess.State, Activity: sess.Activity, Model: sess.Model, WorkspaceID: sess.WorkspaceID, PermissionMode: sess.PermissionMode,
		ActivityLabel: ActivityLabel(sess.Activity), ActivityThinkingTokens: sess.ActivityThinkingTokens,
		ThinkingTokensLabel: ThinkingTokensLabel(sess.ActivityThinkingTokens),
		RootName:            sess.RootName,
		Effort:              sess.Effort, Resumable: sess.Resumable,
		Closable: sess.State == string(vendor.StateDetached),
	}
	v.Enter = vendor.DecideEnter(&vendor.ComposerFacts{
		State: sess.State, WaitingReason: sess.WaitingReason, Steer: steer,
		Stopped: v.Stopped, SendResumes: v.SendResumes, LockedText: v.LockedText, Queued: len(v.Queue),
	})
}

// composerStateOf applies the composer rules to one session view. Whether Send
// resumes a stopped session decides the locked line: a session Send cannot
// resume is locked, whatever the host's resumable flag says (a team member
// keeps following orchestration).
func composerStateOf(v *VendorSessionView, exitCode *int, modes vendor.ModeCapability) ComposerStateView {
	out := ComposerStateView{
		ContextPolicy: vendor.DefaultContextRefreshPolicy(), MultiAgent: vendor.MultiAgentCommands(v.Vendor),
		PermissionOptions: vendor.PermissionOptions(modes.Info, v.AvailablePermissionModes),
	}
	out.PermissionChip = vendor.NewPermissionChip(modes.Info, modes.Switch, v.PermissionMode, v.PendingPermissionMode, true)
	if !vendor.IsStoppedState(v.State) {
		return out
	}
	out.Stopped = true
	out.SendResumes = vendor.SendResumes(v.Resumable, v.ID, v.TeamID, v.LeadSessionID)
	if !out.SendResumes {
		out.LockedText = vendor.LockedText(v.ResumeBlock)
	}
	out.Banner = vendor.NewStoppedNotice(&vendor.StoppedSession{
		State: v.State, CloseReason: v.CloseReason, Resumable: v.Resumable, ResumeBlock: v.ResumeBlock,
		LastTurnUnknown: v.LastTurnUnknown, ExitCode: exitCode, DisplayName: vendor.DisplayName(v.Vendor),
	})
	return out
}

// CheckAttachments judges the files a client means to attach, in order, against
// the vendor's capability and the host's limits, before any byte is read.
func (s *VendorService) CheckAttachments(ctx context.Context, principal, vendorName string, files []vendor.AttachmentCandidate) ([]vendor.AttachmentVerdict, error) {
	if err := authorizeVendor(principal); err != nil {
		return nil, err
	}
	ctx, cancel := context.WithTimeout(ctx, VendorUnaryLimit)
	defer cancel()
	probes, err := s.Probe(ctx, principal, []string{vendorName})
	if err != nil {
		return nil, err
	}
	// A vendor whose probe did not succeed has no known capability: say so
	// instead of claiming it lacks image or PDF support.
	if probes[0].Outcome != CheckOK {
		return vendor.UnavailableAttachmentVerdicts(files), nil
	}
	return vendor.CheckAttachmentCandidates(files, &probes[0].Capability), nil
}
