package hostapi

import (
	"context"
	"math"
	"net/http"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/platform/errcode"
	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1/vendorsv1connect"
)

// vendorHandler maps fugue.vendors.v1 onto the app vendor service. The
// principal comes from the connection's hello, never from a request field;
// the service checks it again.
type vendorHandler struct{ backend app.Backend }

type vendorProvider interface {
	VendorService() (*app.VendorService, error)
}

func (h *vendorHandler) auth(ctx context.Context) (*app.VendorService, string, error) {
	principal, authErr := localSessionPrincipal(ctx, h.backend, "vendor sessions")
	if authErr != nil {
		return nil, "", authErr
	}
	provider, ok := h.backend.(vendorProvider)
	if !ok {
		return nil, "", toConnectError(ctx, h.backend, errcode.New(errcode.Unavailable, "the vendor service is unavailable"))
	}
	svc, err := provider.VendorService()
	if err != nil {
		return nil, "", toConnectError(ctx, h.backend, err)
	}
	return svc, principal, nil
}

func (h *vendorHandler) ProbeVendors(ctx context.Context, req *connect.Request[vendorsv1.ProbeVendorsRequest]) (*connect.Response[vendorsv1.ProbeVendorsResponse], error) {
	svc, principal, err := h.auth(ctx)
	if err != nil {
		return nil, err
	}
	names := make([]string, 0, len(req.Msg.Vendors))
	for _, v := range req.Msg.Vendors {
		names = append(names, vendorName(v))
	}
	probe := svc.Probe
	if req.Msg.Refresh {
		probe = svc.ProbeFresh
	}
	probes, err := probe(ctx, principal, names)
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	out := &vendorsv1.ProbeVendorsResponse{}
	for i := range probes {
		p := &probes[i]
		c := p.Capability
		out.Probes = append(out.Probes, &vendorsv1.VendorProbe{
			Vendor: protoVendor(p.Vendor), Version: p.Version, Login: p.Login, Outcome: p.Outcome,
			Capability: &vendorsv1.Capability{
				PerRequestApproval: c.PerRequestApproval, BlockAllToolCalls: c.BlockAllToolCalls, Interrupt: c.Interrupt,
				Steer: c.Steer, Resume: c.Resume, PartialDeltas: c.PartialDeltas, VendorSlashCommands: c.VendorSlashCommands,
				DirectQuota: c.DirectQuota, ModelList: c.ModelList, Effort: c.Effort,
				ImageInput: c.ImageInput, FileInput: c.FileInput,
				PermissionModes: c.Mode.Modes, PermissionModeSwitch: protoModeSwitch(string(c.Mode.Switch)),
				PermissionModeOptions: protoModeOptions(c.Mode.Info),
				EffortSwitch:          protoEffortSwitch(c.EffortSwitch),
				LiveModelSwitch:       c.LiveModelSwitch,
				ContextUsage:          c.ContextUsage,
				LiveMcpControl:        c.LiveMCPControl,
				BackgroundTaskControl: c.BackgroundTaskControl,
			},
		})
	}
	return connect.NewResponse(out), nil
}

func (h *vendorHandler) StartSession(ctx context.Context, req *connect.Request[vendorsv1.StartSessionRequest]) (*connect.Response[vendorsv1.StartSessionResponse], error) {
	svc, principal, err := h.auth(ctx)
	if err != nil {
		return nil, err
	}
	m := req.Msg
	view, err := svc.Start(ctx, principal, &app.StartVendorSession{
		CommandID: m.CommandId, Vendor: vendorName(m.Vendor), WorkspaceID: m.WorkspaceId, RootName: m.RootName, Profile: vendorProfile(m.Profile),
	})
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	return connect.NewResponse(&vendorsv1.StartSessionResponse{Session: protoVendorSession(&view)}), nil
}

func (h *vendorHandler) Send(ctx context.Context, req *connect.Request[vendorsv1.SendRequest]) (*connect.Response[vendorsv1.SendResponse], error) {
	if err := h.input(ctx, false, app.VendorInput{CommandID: req.Msg.CommandId, SessionID: req.Msg.SessionId, Text: req.Msg.Text, Attachments: vendorAttachments(req.Msg.Attachments)}); err != nil {
		return nil, err
	}
	return connect.NewResponse(&vendorsv1.SendResponse{}), nil
}

func (h *vendorHandler) Steer(ctx context.Context, req *connect.Request[vendorsv1.SteerRequest]) (*connect.Response[vendorsv1.SteerResponse], error) {
	if err := h.input(ctx, true, app.VendorInput{CommandID: req.Msg.CommandId, SessionID: req.Msg.SessionId, Text: req.Msg.Text, Attachments: vendorAttachments(req.Msg.Attachments)}); err != nil {
		return nil, err
	}
	return connect.NewResponse(&vendorsv1.SteerResponse{}), nil
}

func (h *vendorHandler) input(ctx context.Context, steer bool, cmd app.VendorInput) error {
	svc, principal, err := h.auth(ctx)
	if err != nil {
		return err
	}
	deliver := svc.Send
	if steer {
		deliver = svc.Steer
	}
	if deliverErr := deliver(ctx, principal, cmd); deliverErr != nil {
		return toConnectError(ctx, h.backend, deliverErr)
	}
	return nil
}

func (h *vendorHandler) QueuePrompt(ctx context.Context, req *connect.Request[vendorsv1.QueuePromptRequest]) (*connect.Response[vendorsv1.QueuePromptResponse], error) {
	svc, principal, err := h.auth(ctx)
	if err != nil {
		return nil, err
	}
	m := req.Msg
	view, err := svc.QueuePrompt(ctx, principal, app.VendorInput{CommandID: m.CommandId, SessionID: m.SessionId, Text: m.Text, Attachments: vendorAttachments(m.Attachments)})
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	return connect.NewResponse(&vendorsv1.QueuePromptResponse{Prompt: protoQueuedPrompt(&view)}), nil
}

func (h *vendorHandler) CancelQueuedPrompts(ctx context.Context, req *connect.Request[vendorsv1.CancelQueuedPromptsRequest]) (*connect.Response[vendorsv1.CancelQueuedPromptsResponse], error) {
	svc, principal, err := h.auth(ctx)
	if err != nil {
		return nil, err
	}
	res, err := svc.CancelQueuedPrompts(ctx, principal, req.Msg.CommandId, req.Msg.SessionId, req.Msg.PromptId)
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	return connect.NewResponse(&vendorsv1.CancelQueuedPromptsResponse{Cancelled: int32(min(max(res.Cancelled, 0), math.MaxInt32)), Message: res.Message}), nil
}

func protoQueuedPrompt(v *app.QueuedPromptView) *vendorsv1.QueuedPrompt {
	return &vendorsv1.QueuedPrompt{Id: v.ID, Preview: v.Preview, AttachmentCount: int32(min(max(v.AttachmentCount, 0), math.MaxInt32))}
}

func (h *vendorHandler) Interrupt(ctx context.Context, req *connect.Request[vendorsv1.InterruptRequest]) (*connect.Response[vendorsv1.InterruptResponse], error) {
	status, err := h.stop(ctx, false, app.VendorStop{CommandID: req.Msg.CommandId, SessionID: req.Msg.SessionId})
	if err != nil {
		return nil, err
	}
	return connect.NewResponse(&vendorsv1.InterruptResponse{Status: status}), nil
}

func (h *vendorHandler) CloseSession(ctx context.Context, req *connect.Request[vendorsv1.CloseSessionRequest]) (*connect.Response[vendorsv1.CloseSessionResponse], error) {
	status, err := h.stop(ctx, true, app.VendorStop{CommandID: req.Msg.CommandId, SessionID: req.Msg.SessionId})
	if err != nil {
		return nil, err
	}
	return connect.NewResponse(&vendorsv1.CloseSessionResponse{Status: status}), nil
}

func (h *vendorHandler) stop(ctx context.Context, closeSession bool, cmd app.VendorStop) (vendorsv1.OperationStatus, error) {
	svc, principal, err := h.auth(ctx)
	if err != nil {
		return vendorsv1.OperationStatus_OPERATION_STATUS_UNSPECIFIED, err
	}
	stop := svc.Interrupt
	if closeSession {
		stop = svc.Close
	}
	done, err := stop(ctx, principal, cmd)
	if err != nil {
		return vendorsv1.OperationStatus_OPERATION_STATUS_UNSPECIFIED, toConnectError(ctx, h.backend, err)
	}
	if done {
		return vendorsv1.OperationStatus_OPERATION_STATUS_DONE, nil
	}
	return vendorsv1.OperationStatus_OPERATION_STATUS_PENDING, nil
}

func (h *vendorHandler) ResumeSession(ctx context.Context, req *connect.Request[vendorsv1.ResumeSessionRequest]) (*connect.Response[vendorsv1.ResumeSessionResponse], error) {
	svc, principal, err := h.auth(ctx)
	if err != nil {
		return nil, err
	}
	m := req.Msg
	view, err := svc.Resume(ctx, principal, &app.ResumeVendorSession{
		CommandID: m.CommandId, SessionID: m.SessionId, WorkspaceID: m.WorkspaceId, RootName: m.RootName, Profile: vendorProfile(m.Profile),
	})
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	return connect.NewResponse(&vendorsv1.ResumeSessionResponse{Session: protoVendorSession(&view)}), nil
}

func (h *vendorHandler) SetSessionMode(ctx context.Context, req *connect.Request[vendorsv1.SetSessionModeRequest]) (*connect.Response[vendorsv1.SetSessionModeResponse], error) {
	svc, principal, err := h.auth(ctx)
	if err != nil {
		return nil, err
	}
	m := req.Msg
	view, err := svc.SetMode(ctx, principal, &app.SetVendorSessionMode{CommandID: m.CommandId, SessionID: m.SessionId, Mode: m.Mode})
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	return connect.NewResponse(&vendorsv1.SetSessionModeResponse{Session: protoVendorSession(&view)}), nil
}

func protoModeOptions(info []app.VendorModeInfo) []*vendorsv1.PermissionModeOption {
	out := make([]*vendorsv1.PermissionModeOption, 0, len(info))
	for i := range info {
		out = append(out, &vendorsv1.PermissionModeOption{Id: info[i].ID, Label: info[i].Label, AutoApproves: info[i].AutoApproves})
	}
	return out
}

func protoEffortSwitch(kind app.VendorEffortSwitch) vendorsv1.EffortSwitch {
	switch kind {
	case app.VendorEffortSwitchImmediate:
		return vendorsv1.EffortSwitch_EFFORT_SWITCH_IMMEDIATE
	case app.VendorEffortSwitchNextTurn:
		return vendorsv1.EffortSwitch_EFFORT_SWITCH_NEXT_TURN
	default:
		return vendorsv1.EffortSwitch_EFFORT_SWITCH_UNSPECIFIED
	}
}

func protoModeSwitch(kind string) vendorsv1.PermissionModeSwitch {
	switch kind {
	case app.VendorModeSwitchImmediate:
		return vendorsv1.PermissionModeSwitch_PERMISSION_MODE_SWITCH_IMMEDIATE
	case app.VendorModeSwitchNextTurn:
		return vendorsv1.PermissionModeSwitch_PERMISSION_MODE_SWITCH_NEXT_TURN
	default:
		return vendorsv1.PermissionModeSwitch_PERMISSION_MODE_SWITCH_UNSPECIFIED
	}
}

func (h *vendorHandler) ListSessions(ctx context.Context, _ *connect.Request[vendorsv1.ListSessionsRequest]) (*connect.Response[vendorsv1.ListSessionsResponse], error) {
	svc, principal, err := h.auth(ctx)
	if err != nil {
		return nil, err
	}
	views, seq, err := svc.List(ctx, principal)
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	out := &vendorsv1.ListSessionsResponse{Sequence: seq}
	for i := range views {
		out.Sessions = append(out.Sessions, protoVendorSession(&views[i]))
	}
	return connect.NewResponse(out), nil
}

func (h *vendorHandler) ListCommands(ctx context.Context, req *connect.Request[vendorsv1.ListCommandsRequest]) (*connect.Response[vendorsv1.ListCommandsResponse], error) {
	svc, principal, err := h.auth(ctx)
	if err != nil {
		return nil, err
	}
	groups, revision, err := svc.Commands(ctx, principal, req.Msg.SessionId)
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	response := &vendorsv1.ListCommandsResponse{CommandsRevision: revision}
	for i := range groups {
		group := &vendorsv1.CommandGroup{Name: groups[i].Name}
		for _, command := range groups[i].VendorCommands {
			group.VendorCommands = append(group.VendorCommands, &vendorsv1.VendorCommand{Name: command.Name, Description: command.Description})
		}
		for _, command := range groups[i].FugueCommands {
			group.FugueCommands = append(group.FugueCommands, &vendorsv1.FugueCommand{
				Name: command.Name, Owner: command.Owner, Available: command.Available,
			})
		}
		response.Groups = append(response.Groups, group)
	}
	return connect.NewResponse(response), nil
}

func (h *vendorHandler) ListVendorModels(ctx context.Context, req *connect.Request[vendorsv1.ListVendorModelsRequest]) (*connect.Response[vendorsv1.ListVendorModelsResponse], error) {
	svc, principal, err := h.auth(ctx)
	if err != nil {
		return nil, err
	}
	view, err := svc.ListModels(ctx, principal, vendorName(req.Msg.Vendor), req.Msg.AccountId, req.Msg.Refresh)
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	out := &vendorsv1.ListVendorModelsResponse{
		UnavailableReason: view.UnavailableReason,
		Refreshing:        view.Refreshing,
	}
	for i := range view.Models {
		out.Models = append(out.Models, &vendorsv1.VendorModel{
			Id: view.Models[i].ID, Label: view.Models[i].Label, IsDefault: view.Models[i].IsDefault,
			Efforts: view.Models[i].Efforts, EffortsKnown: view.Models[i].EffortsKnown,
		})
	}
	return connect.NewResponse(out), nil
}

// vendorName maps the enum to the app's vendor name; an unspecified value
// maps to the empty name, which the service rejects as unsupported.
func vendorName(v vendorsv1.Vendor) string {
	switch v {
	case vendorsv1.Vendor_VENDOR_CLAUDE:
		return app.VendorClaude
	case vendorsv1.Vendor_VENDOR_CODEX:
		return "codex"
	case vendorsv1.Vendor_VENDOR_AGY:
		return app.VendorAGY
	case vendorsv1.Vendor_VENDOR_UNSPECIFIED:
		return ""
	default:
		return ""
	}
}

func vendorProfile(p *vendorsv1.SessionProfile) app.VendorProfile {
	if p == nil {
		return app.VendorProfile{}
	}
	return app.VendorProfile{Model: p.Model, Effort: p.Effort, ResumeSessionID: p.ResumeSessionId, PermissionMode: p.PermissionMode}
}

func protoVendor(name string) vendorsv1.Vendor {
	switch name {
	case app.VendorClaude:
		return vendorsv1.Vendor_VENDOR_CLAUDE
	case app.VendorCodex:
		return vendorsv1.Vendor_VENDOR_CODEX
	case app.VendorAGY:
		return vendorsv1.Vendor_VENDOR_AGY
	default:
		return vendorsv1.Vendor_VENDOR_UNSPECIFIED
	}
}

func protoVendorSession(v *app.VendorSessionView) *vendorsv1.VendorSession {
	return &vendorsv1.VendorSession{
		SessionId: v.ID, Vendor: protoVendor(v.Vendor), State: v.State, WaitingReason: v.WaitingReason,
		CreatedAt: v.CreatedAt, UpdatedAt: v.UpdatedAt, WorkspaceId: v.WorkspaceID,
		Model: v.Model, Effort: v.Effort, RootName: v.RootName, CloseReason: v.CloseReason, Resumable: v.Resumable, ResumeBlock: v.ResumeBlock,
		PermissionMode: v.PermissionMode, PendingPermissionMode: v.PendingPermissionMode,
		AvailablePermissionModes: v.AvailablePermissionModes,
		Activity:                 v.Activity, ActivityThinkingTokens: v.ActivityThinkingTokens,
		SubagentParentItemId: v.SubagentParentItemID, SubagentEvents: clampInt32(v.SubagentEvents), BackgroundAgents: clampInt32(v.BackgroundAgents),
		Title: v.Title, TeamId: v.TeamID, LeadSessionId: v.LeadSessionID, RoleName: v.RoleName,
		Branch: v.Branch, WorktreePath: v.WorktreePath, LastTurnUnknown: v.LastTurnUnknown,
	}
}

var _ vendorsv1connect.VendorServiceHandler = (*vendorHandler)(nil)

// vendorAttachments maps the wire attachments onto the host's. The bytes are
// untrusted data; the service checks them before anything uses them.
func vendorAttachments(in []*vendorsv1.Attachment) []app.VendorAttachment {
	out := make([]app.VendorAttachment, 0, len(in))
	for _, a := range in {
		out = append(out, app.VendorAttachment{Name: a.GetName(), MediaType: a.GetMediaType(), Data: a.GetData()})
	}
	return out
}

// vendorServiceRoute mounts the vendor service with two read limits: Send and
// Steer and QueuePrompt may carry attachments and get app.VendorInputMaxBytes, every other
// vendor procedure keeps app.VendorRequestMaxBytes. Connect's read limit is
// per handler, so the service is built twice and the path picks one.
func vendorServiceRoute(h *vendorHandler) (string, http.Handler) {
	path, small := vendorsv1connect.NewVendorServiceHandler(h, connect.WithReadMaxBytes(app.VendorRequestMaxBytes))
	_, large := vendorsv1connect.NewVendorServiceHandler(h, connect.WithReadMaxBytes(app.VendorInputMaxBytes))
	return path, http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == vendorsv1connect.VendorServiceSendProcedure || r.URL.Path == vendorsv1connect.VendorServiceSteerProcedure || r.URL.Path == vendorsv1connect.VendorServiceQueuePromptProcedure {
			large.ServeHTTP(w, r)
			return
		}
		small.ServeHTTP(w, r)
	})
}
