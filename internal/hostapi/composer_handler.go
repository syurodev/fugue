package hostapi

import (
	"context"
	"math"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/platform/errcode"
	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1/vendorsv1connect"
)

// Input caps of the composer reads: a typed query, and the files one prompt can
// carry plus the ones a client probes beyond the limit to see the refusal.
const (
	composerMaxStringBytes = 256
	composerMaxFileField   = 512
	composerMaxFiles       = 64
)

// composerTooLong refuses a request whose strings are over the cap.
func composerTooLong(max int, fields ...string) bool {
	for _, f := range fields {
		if len(f) > max {
			return true
		}
	}
	return false
}

// composerVendor reads the vendor of a composer request: unspecified means Claude.
func composerVendor(v vendorsv1.Vendor) string {
	if name := vendorName(v); name != "" {
		return name
	}
	return app.VendorClaude
}

// composerHandler maps fugue.vendors.v1.ComposerService onto the vendor service
// (FUG-396). It is a separate service so the vendor one keeps its read limits.
type composerHandler struct{ vendorHandler }

func (h *composerHandler) GetDraftComposer(ctx context.Context, req *connect.Request[vendorsv1.GetDraftComposerRequest]) (*connect.Response[vendorsv1.GetDraftComposerResponse], error) {
	svc, principal, err := h.auth(ctx)
	if err != nil {
		return nil, err
	}
	m := req.Msg
	if composerTooLong(composerMaxStringBytes, m.WorkspaceId, m.Query) || (m.Choice != nil && composerTooLong(composerMaxStringBytes,
		m.Choice.Model, m.Choice.Effort, m.Choice.PermissionMode, m.Choice.WorkspaceId, m.Choice.RootName)) {
		return nil, toConnectError(ctx, h.backend, errcode.New(errcode.InvalidArgument, "a composer request value is too long"))
	}
	q := &app.DraftComposerQuery{WorkspaceID: m.WorkspaceId, Query: m.Query}
	if m.Choice != nil {
		c := draftChoice(m.Choice)
		q.Choice = &c
	}
	v, err := svc.DraftComposer(ctx, principal, q)
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	out := &vendorsv1.GetDraftComposerResponse{
		Defaults: protoDraftChoice(&v.Defaults), Choice: protoDraftChoice(&v.Choice), UsableRootNames: v.UsableRoots,
		SendBlocked: v.SendBlocked, SendHint: v.SendHint, RecentModels: v.RecentModels,
		ChipModel: v.ChipModel, ChipEffort: v.ChipEffort, EffortSupported: v.EffortSupported, EffortResetNote: v.EffortResetNote,
	}
	for i := range v.Groups {
		g := &v.Groups[i]
		out.Groups = append(out.Groups, &vendorsv1.ModelMenuGroup{
			Vendor: protoVendor(g.Vendor), Title: g.Title, Reason: g.Reason, Loading: g.Loading,
			Rows: protoMenuRows(g.Rows), More: protoMenuRows(g.More),
		})
	}
	for _, o := range v.EffortOptions {
		out.EffortOptions = append(out.EffortOptions, &vendorsv1.EffortOption{Id: o.ID, Label: o.Label})
	}
	out.PermissionOptions, out.PermissionChip = protoPermissions(v.PermissionOptions, &v.PermissionChip)
	out.WorkspaceId, out.WorkspaceName, out.FolderName = v.Choice.WorkspaceID, v.WorkspaceName, v.FolderName
	return connect.NewResponse(out), nil
}

func draftChoice(c *vendorsv1.DraftChoice) app.DraftChoice {
	return app.DraftChoice{
		Vendor: composerVendor(c.Vendor), Model: c.Model, Effort: c.Effort, PermissionMode: c.PermissionMode,
		WorkspaceID: c.WorkspaceId, RootName: c.RootName,
	}
}

func protoDraftChoice(c *app.DraftChoice) *vendorsv1.DraftChoice {
	return &vendorsv1.DraftChoice{
		Vendor: protoVendor(c.Vendor), Model: c.Model, Effort: c.Effort, PermissionMode: c.PermissionMode,
		WorkspaceId: c.WorkspaceID, RootName: c.RootName,
	}
}

func protoMenuRows(rows []app.ModelMenuRow) []*vendorsv1.ModelMenuRow {
	out := make([]*vendorsv1.ModelMenuRow, 0, len(rows))
	for i := range rows {
		r := &rows[i]
		out = append(out, &vendorsv1.ModelMenuRow{IsDefault: r.Default, Id: r.ID, Label: r.Label, Sub: r.Sub, Checked: r.Checked})
	}
	return out
}

func (h *composerHandler) GetCommandMenu(ctx context.Context, req *connect.Request[vendorsv1.GetCommandMenuRequest]) (*connect.Response[vendorsv1.GetCommandMenuResponse], error) {
	svc, principal, err := h.auth(ctx)
	if err != nil {
		return nil, err
	}
	m := req.Msg
	if composerTooLong(composerMaxStringBytes, m.SessionId, m.WorkspaceId, m.RootName, m.Query) {
		return nil, toConnectError(ctx, h.backend, errcode.New(errcode.InvalidArgument, "a composer request value is too long"))
	}
	v, err := svc.CommandMenu(ctx, principal, &app.CommandMenuQuery{
		SessionID: m.SessionId, Vendor: composerVendor(m.Vendor), WorkspaceID: m.WorkspaceId, RootName: m.RootName,
		Query: m.Query, MidPrompt: m.MidPrompt,
	})
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	out := &vendorsv1.GetCommandMenuResponse{Note: v.Menu.Note, Show: v.Menu.Show, CommandsRevision: v.Revision, SeenRevision: v.SeenRevision}
	for i := range v.Menu.Groups {
		g := &v.Menu.Groups[i]
		group := &vendorsv1.CommandMenuGroup{Id: g.ID, Label: g.Label}
		for j := range g.Rows {
			r := &g.Rows[j]
			group.Rows = append(group.Rows, &vendorsv1.CommandMenuRow{Key: r.Key, Name: r.Name, Description: r.Description, Disabled: r.Disabled, Reason: r.Reason})
		}
		out.Groups = append(out.Groups, group)
	}
	return connect.NewResponse(out), nil
}

func (h *composerHandler) GetComposerState(ctx context.Context, req *connect.Request[vendorsv1.GetComposerStateRequest]) (*connect.Response[vendorsv1.GetComposerStateResponse], error) {
	svc, principal, err := h.auth(ctx)
	if err != nil {
		return nil, err
	}
	if composerTooLong(composerMaxStringBytes, req.Msg.SessionId) {
		return nil, toConnectError(ctx, h.backend, errcode.New(errcode.InvalidArgument, "a composer request value is too long"))
	}
	var exit *int
	if req.Msg.VendorExitCode != nil {
		code := int(*req.Msg.VendorExitCode)
		exit = &code
	}
	v, err := svc.ComposerState(ctx, principal, req.Msg.SessionId, exit)
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	out := &vendorsv1.GetComposerStateResponse{
		Stopped: v.Stopped, SendResumes: v.SendResumes, MultiAgentCommands: v.MultiAgent,
		ContextRefresh: protoContextPolicy(&v.ContextPolicy),
	}
	out.PermissionOptions, out.PermissionChip = protoPermissions(v.PermissionOptions, &v.PermissionChip)
	out.EnterAction, out.BlockedReason = protoEnterAction(v.Enter)
	for i := range v.EffortOptions {
		out.EffortOptions = append(out.EffortOptions, &vendorsv1.EffortOption{Id: v.EffortOptions[i].ID, Label: v.EffortOptions[i].Label})
	}
	if c := v.EffortChip; c != nil {
		out.EffortChip = &vendorsv1.EffortChip{Label: c.Label, Pending: c.Pending, ReadOnly: c.ReadOnly, Tooltip: c.Tooltip}
	}
	out.EffortResetNote = v.EffortResetNote
	out.Session = &vendorsv1.ComposerSession{
		Vendor: protoVendor(v.Session.Vendor), State: v.Session.State, Activity: v.Session.Activity,
		Model: v.Session.Model, WorkspaceId: v.Session.WorkspaceID, PermissionMode: v.Session.PermissionMode,
		ActivityLabel: v.Session.ActivityLabel, ActivityThinkingTokens: v.Session.ActivityThinkingTokens,
		ActivityThinkingTokensLabel: v.Session.ThinkingTokensLabel,
		RootName:                    v.Session.RootName,
		Effort:                      v.Session.Effort, Resumable: v.Session.Resumable, Closable: v.Session.Closable,
		BackgroundTaskControl: v.Session.BackgroundTaskControl, TaskBackgroundLabel: v.Session.TaskBackgroundLabel,
		TaskStopLabel: v.Session.TaskStopLabel, BackgroundAgentsLabel: v.Session.BackgroundAgentsLabel,
	}
	for i := range v.Queue {
		out.Queue = append(out.Queue, protoQueuedPrompt(&v.Queue[i]))
	}
	out.QueueNotice = v.QueueNotice
	out.QueueMax = int32(min(max(v.QueueMax, 0), math.MaxInt32))
	if v.Stopped {
		b := &v.Banner
		out.Banner = &vendorsv1.StoppedBanner{
			Title: b.Title, Reason: b.Reason, Next: b.Next, NeedsBanner: b.NeedsBanner, LockedText: v.LockedText,
			QuietHint: app.StoppedQuietHint, ResumingHint: app.StoppedResumingHint,
		}
	}
	return connect.NewResponse(out), nil
}

// protoEnterAction maps the host's decision; only a blocked composer carries a reason.
func protoEnterAction(d app.EnterDecision) (vendorsv1.ComposerAction, string) {
	switch d.Action {
	case app.EnterSend:
		return vendorsv1.ComposerAction_COMPOSER_ACTION_SEND, ""
	case app.EnterSteer:
		return vendorsv1.ComposerAction_COMPOSER_ACTION_STEER, ""
	case app.EnterQueue:
		return vendorsv1.ComposerAction_COMPOSER_ACTION_QUEUE, ""
	case app.EnterBlocked:
		return vendorsv1.ComposerAction_COMPOSER_ACTION_BLOCKED, d.Reason
	}
	return vendorsv1.ComposerAction_COMPOSER_ACTION_BLOCKED, d.Reason
}

func protoContextPolicy(p *app.ContextRefreshPolicy) *vendorsv1.ContextRefreshPolicy {
	out := &vendorsv1.ContextRefreshPolicy{}
	for _, s := range p.TurnStates {
		switch s {
		case "running":
			out.TurnStates = append(out.TurnStates, vendorsv1.ComposerTurnState_COMPOSER_TURN_STATE_RUNNING)
		case "awaiting_approval":
			out.TurnStates = append(out.TurnStates, vendorsv1.ComposerTurnState_COMPOSER_TURN_STATE_AWAITING_APPROVAL)
		}
	}
	for _, e := range p.Events {
		switch e {
		case app.RefreshOnTurnEnd:
			out.RefreshOn = append(out.RefreshOn, vendorsv1.ContextRefreshEvent_CONTEXT_REFRESH_EVENT_TURN_END)
		case app.RefreshOnCompaction:
			out.RefreshOn = append(out.RefreshOn, vendorsv1.ContextRefreshEvent_CONTEXT_REFRESH_EVENT_COMPACTION)
		case app.RefreshOnModelChange:
			out.RefreshOn = append(out.RefreshOn, vendorsv1.ContextRefreshEvent_CONTEXT_REFRESH_EVENT_MODEL_CHANGE)
		}
	}
	return out
}

func protoPermissions(options []app.VendorModeInfo, chip *app.PermissionChip) ([]*vendorsv1.PermissionMode, *vendorsv1.PermissionChip) {
	out := make([]*vendorsv1.PermissionMode, 0, len(options))
	for i := range options {
		out = append(out, &vendorsv1.PermissionMode{Id: options[i].ID, Label: options[i].Label, AutoApproves: options[i].AutoApproves})
	}
	return out, &vendorsv1.PermissionChip{
		Label: chip.Label, AutoApproves: chip.AutoApproves, Pending: chip.Pending, ReadOnly: chip.ReadOnly, Tooltip: chip.Tooltip,
	}
}

func (h *composerHandler) CheckAttachments(ctx context.Context, req *connect.Request[vendorsv1.CheckAttachmentsRequest]) (*connect.Response[vendorsv1.CheckAttachmentsResponse], error) {
	svc, principal, err := h.auth(ctx)
	if err != nil {
		return nil, err
	}
	if len(req.Msg.Files) > composerMaxFiles {
		return nil, toConnectError(ctx, h.backend, errcode.New(errcode.InvalidArgument, "too many files to check at once"))
	}
	files := make([]app.AttachmentCandidate, 0, len(req.Msg.Files))
	for _, f := range req.Msg.Files {
		if composerTooLong(composerMaxFileField, f.Name, f.MediaType) {
			return nil, toConnectError(ctx, h.backend, errcode.New(errcode.InvalidArgument, "a file name or media type is too long"))
		}
		files = append(files, app.AttachmentCandidate{Name: f.Name, MediaType: f.MediaType, Size: f.Size})
	}
	verdicts, err := svc.CheckAttachments(ctx, principal, composerVendor(req.Msg.Vendor), files)
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	out := &vendorsv1.CheckAttachmentsResponse{
		MaxAttachments: app.AttachmentMaxCount, MaxFileBytes: app.AttachmentMaxFileBytes,
		MaxTotalBytes: app.AttachmentMaxTotalBytes, MaxInlineTextBytes: app.AttachmentMaxTextBytes,
	}
	for i := range verdicts {
		v := &verdicts[i]
		out.Verdicts = append(out.Verdicts, &vendorsv1.AttachmentVerdict{Name: v.Name, MediaType: v.MediaType, Kind: protoAttachmentKind(v.Kind), Error: v.Err})
	}
	return connect.NewResponse(out), nil
}

var _ vendorsv1connect.ComposerServiceHandler = (*composerHandler)(nil)

func protoAttachmentKind(k app.AttachmentKind) vendorsv1.AttachmentKind {
	switch k {
	case app.AttachmentKindImage:
		return vendorsv1.AttachmentKind_ATTACHMENT_KIND_IMAGE
	case app.AttachmentKindPDF:
		return vendorsv1.AttachmentKind_ATTACHMENT_KIND_PDF
	case app.AttachmentKindText:
		return vendorsv1.AttachmentKind_ATTACHMENT_KIND_TEXT
	case app.AttachmentKindUnknown:
		return vendorsv1.AttachmentKind_ATTACHMENT_KIND_UNSUPPORTED
	}
	return vendorsv1.AttachmentKind_ATTACHMENT_KIND_UNSUPPORTED
}
