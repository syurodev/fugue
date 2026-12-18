package hostapi

import (
	"context"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/platform/errcode"
	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1/vendorsv1connect"
)

// Input caps of the composer reads: a typed query, and the files one prompt can
// carry plus the ones a client probes beyond the limit to see the refusal.
const (
	composerMaxQueryBytes = 256
	composerMaxFiles      = 64
)

// composerHandler maps fugue.vendors.v1.ComposerService onto the vendor service
// (FUG-396). It is a separate service so the vendor one keeps its read limits.
type composerHandler struct{ vendorHandler }

func (h *composerHandler) GetDraftComposer(ctx context.Context, req *connect.Request[vendorsv1.GetDraftComposerRequest]) (*connect.Response[vendorsv1.GetDraftComposerResponse], error) {
	svc, principal, err := h.auth(ctx)
	if err != nil {
		return nil, err
	}
	m := req.Msg
	if len(m.Query) > composerMaxQueryBytes {
		return nil, toConnectError(ctx, h.backend, errcode.New(errcode.InvalidArgument, "the model search is too long"))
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
	return connect.NewResponse(out), nil
}

func draftChoice(c *vendorsv1.DraftChoice) app.DraftChoice {
	return app.DraftChoice{
		Vendor: vendorName(c.Vendor), Model: c.Model, Effort: c.Effort, PermissionMode: c.PermissionMode,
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
	if len(m.Query) > composerMaxQueryBytes {
		return nil, toConnectError(ctx, h.backend, errcode.New(errcode.InvalidArgument, "the command search is too long"))
	}
	v, err := svc.CommandMenu(ctx, principal, &app.CommandMenuQuery{
		SessionID: m.SessionId, Vendor: vendorName(m.Vendor), WorkspaceID: m.WorkspaceId, RootName: m.RootName,
		Query: m.Query, MidPrompt: m.MidPrompt,
	})
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	out := &vendorsv1.GetCommandMenuResponse{Note: v.Menu.Note, Show: v.Menu.Show, CommandsRevision: v.Revision}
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
	var exit *int
	if req.Msg.VendorExitCode != nil {
		code := int(*req.Msg.VendorExitCode)
		exit = &code
	}
	v, err := svc.ComposerState(ctx, principal, req.Msg.SessionId, exit)
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	p := v.ContextPolicy
	out := &vendorsv1.GetComposerStateResponse{
		Stopped: v.Stopped, SendResumes: v.SendResumes, MultiAgentCommands: v.MultiAgent,
		ContextRefresh: &vendorsv1.ContextRefreshPolicy{
			TurnStates: p.TurnStates, OnTurnEnd: p.OnTurnEnd, OnCompaction: p.OnCompaction, OnModelChange: p.OnModelChange,
			Coalesce: p.Coalesce, FirstSignalsRefresh: p.FirstSignalsRefresh,
		},
	}
	if v.Stopped {
		b := &v.Banner
		out.Banner = &vendorsv1.StoppedBanner{
			Title: b.Title, Reason: b.Reason, Next: b.Next, NeedsBanner: b.NeedsBanner, LockedText: b.LockedText,
			QuietHint: app.StoppedQuietHint, ResumingHint: app.StoppedResumingHint,
		}
	}
	return connect.NewResponse(out), nil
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
		files = append(files, app.AttachmentCandidate{Name: f.Name, MediaType: f.MediaType, Size: f.Size})
	}
	verdicts, err := svc.CheckAttachments(ctx, principal, vendorName(req.Msg.Vendor), files)
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	out := &vendorsv1.CheckAttachmentsResponse{
		MaxAttachments: app.AttachmentMaxCount, MaxFileBytes: app.AttachmentMaxFileBytes,
		MaxTotalBytes: app.AttachmentMaxTotalBytes, MaxInlineTextBytes: app.AttachmentMaxTextBytes,
	}
	for i := range verdicts {
		v := &verdicts[i]
		out.Verdicts = append(out.Verdicts, &vendorsv1.AttachmentVerdict{Name: v.Name, MediaType: v.MediaType, Kind: v.Kind.String(), Error: v.Err})
	}
	return connect.NewResponse(out), nil
}

var _ vendorsv1connect.ComposerServiceHandler = (*composerHandler)(nil)
