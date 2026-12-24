package hostapi

import (
	"context"
	"errors"
	"unicode"
	"unicode/utf8"

	"connectrpc.com/connect"
	"google.golang.org/protobuf/types/known/timestamppb"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/platform/errcode"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/host/v1/hostv1connect"
)

// serviceHandler maps the proto contract to the app backend's domain types.
// It is mounted by Server.Start and satisfies the generated
// hostv1connect.HostServiceHandler interface.
type serviceHandler struct {
	backend app.Backend
}

// clientMessage carries an already-vetted public message to a Connect client.
// err113 forbids dynamic errors.New, and errcode.Expose has already decided
// the message is safe, so the message is a typed string.
type clientMessage string

func (m clientMessage) Error() string { return string(m) }

// genericInternalMessage is all a client learns of a hidden failure.
const genericInternalMessage = "internal error"

// connectCode maps a public errcode code to the Connect transport code. The
// transport has no version code of its own; unsupported_version keeps its
// public code and the host's versions in the typed detail.
func connectCode(c errcode.Code) connect.Code {
	switch c {
	case errcode.InvalidArgument, errcode.InteractionOptionNotOffered, errcode.WorkspaceConfigInvalid, errcode.WorkspaceRootInvalid, errcode.WorkspaceNotText, errcode.WorkspaceCreateInvalid, errcode.ImageUnsupportedType,
		errcode.VendorInvalidProfile, errcode.VendorUnknownCommand, errcode.VendorCommandUnavailable, errcode.VendorCommandConflict, errcode.VendorWorkspaceMismatch, errcode.VendorInvalidMode, errcode.VendorInvalidEffort,
		errcode.AppStateInvalidDocument, errcode.SecretsInvalidName,
		errcode.TasksProposalEditsEmpty, errcode.TasksProposalModelRequired, errcode.TasksProposalBudgetInvalid, errcode.TasksProposalTaskUnknown, errcode.TasksProposalRepoInvalid, errcode.TasksProposalAddedInvalid, errcode.TasksProposalValueInvalid,
		errcode.MemoryContainsSecret, errcode.MemoryLanguage, errcode.MemoryImportInvalid,
		errcode.WorkitemsInvalidKey, errcode.WorkitemsConfigInvalid, errcode.SSHInvalidConfig, errcode.SSHImportInvalid, errcode.SSHKeyFileInvalid,
		errcode.DatabaseInvalidConnection, errcode.DatabaseInvalidURL, errcode.DatabaseFileInvalid, errcode.DatabaseDBNotFound,
		errcode.DatabaseExportPathInvalid, errcode.DatabaseExportInvalid, errcode.DatabaseInvalidFilter,
		errcode.APIClientInvalid, errcode.APIClientUnsupportedProtocol, errcode.APIClientContainsSecret, errcode.APIClientMissingVariable, errcode.APIClientAliasBomb, errcode.APIClientUnknownField, errcode.APIClientSavePathInvalid,
		errcode.ArgoCDInvalidProfile:
		return connect.CodeInvalidArgument
	case errcode.NotFound, errcode.InteractionNotFound, errcode.WorkspaceNotFound, errcode.WorkspaceRootMissing, errcode.WorkspaceFileNotFound, errcode.ImageNotFound, errcode.ImageRemoteNotInSession, errcode.VendorSessionNotFound, errcode.TranscriptSessionNotFound, errcode.TranscriptItemNotFound,
		errcode.TasksTeamNotFound, errcode.TasksTaskNotFound, errcode.StoreRecordNotFound,
		errcode.WorkitemsNotFound, errcode.LangNoServer, errcode.SSHNotFound, errcode.SSHKeyFileNotFound, errcode.DatabaseNotFound, errcode.DatabaseSessionNotFound, errcode.DatabaseCursorExpired,
		errcode.APIClientNotFound, errcode.APIClientSecretNotFound, errcode.ArgoCDNotFound:
		return connect.CodeNotFound
	case errcode.AlreadyExists, errcode.WorkspaceAlreadyExists, errcode.WorkspaceFileExists, errcode.VaultAlreadyConfigured, errcode.MemoryLabelTaken, errcode.SSHNameTaken, errcode.DatabaseNameTaken, errcode.DatabaseExportExists,
		errcode.APIClientDuplicateID, errcode.ArgoCDNameTaken:
		return connect.CodeAlreadyExists
	case errcode.FailedPrecondition, errcode.UnsupportedVersion, errcode.InteractionAlreadyAnswered, errcode.InteractionStaleIncarnation, errcode.WorkspaceConfigChanged, errcode.WorkspaceFileChanged, errcode.WorkspaceConfigUnconfirmed,
		errcode.VendorUnsupported, errcode.VendorModeUnsupported, errcode.VendorEffortUnsupported, errcode.VendorSessionState, errcode.VendorTurnNotActive, errcode.VendorDeliveryUnknown, errcode.VendorVaultLocked, errcode.TranscriptItemNotOpenable, errcode.VaultNotConfigured, errcode.AppStateRevisionConflict, errcode.TasksTeamEnded, errcode.TasksTaskNotUnknown, errcode.TasksTaskNotDone, errcode.TasksTaskNotRunning, errcode.TasksTaskNotRestartable, errcode.TasksRevisionConflict, errcode.TasksProposalNotPending, errcode.TasksProposalChoiceNotOffered,
		errcode.MemoryRevisionConflict, errcode.MemoryImportStale,
		errcode.WorkitemsRevisionConflict, errcode.WorkitemsRootNotInWorkspace, errcode.LangConsentRequired,
		errcode.SSHHostKeyUnknown, errcode.SSHHostKeyChanged, errcode.SSHHostKeyRevoked, errcode.SSHKeyUnlockRequired, errcode.SSHPasswordRequired, errcode.DatabasePasswordRequired,
		errcode.DatabaseWarningRequired, errcode.DatabaseSessionBusy, errcode.DatabaseQueryFailed, errcode.DatabaseAgentRefused,
		errcode.APIClientUnsupportedSchema, errcode.APIClientVaultLocked, errcode.APIClientConflict,
		errcode.APIClientSecretBindingUnapproved, errcode.APIClientTooManyRedirects, errcode.APIClientDecompressionBomb,
		errcode.ArgoCDAuthRequired, errcode.ArgoCDModeUnsupported, errcode.ArgoCDClientError:
		return connect.CodeFailedPrecondition
	case errcode.FrameTooLarge, errcode.InteractionTextTooLarge, errcode.WorkspaceConfigTooLarge, errcode.WorkspaceFileTooLarge, errcode.ImageTooLarge, errcode.ImageRemoteRateLimited, errcode.VendorCapacity, errcode.VaultRateLimited,
		errcode.AppStateTooLarge, errcode.AppStateTooManyWindows, errcode.TasksSendRateLimited, errcode.TasksPostTooLarge, errcode.TasksProposalTooLarge, errcode.SecretsValueTooLarge, errcode.SecretsLimitExceeded,
		errcode.MemoryTooLarge, errcode.MemoryRateLimited, errcode.MemoryLimitReached, errcode.SSHForwardLimit, errcode.DatabaseSessionLimit, errcode.DatabaseSQLTooLarge, errcode.DatabaseExportTooLarge, errcode.DatabaseAgentRateLimited,
		errcode.APIClientLimitExceeded, errcode.ArgoCDRateLimited:
		return connect.CodeResourceExhausted
	case errcode.PermissionDenied, errcode.WorkspacePathDenied, errcode.WorkspacePathOutsideRoot, errcode.ImagePathNotAllowed, errcode.ImageRemoteBlocked, errcode.WorkspaceFileReadOnly, errcode.WorkspaceOwnershipInvalid, errcode.VaultInvalidPassphrase, errcode.SSHAuthFailed, errcode.DatabaseAuthFailed, errcode.DatabaseExportGrantInvalid, errcode.DatabaseAgentDenied, errcode.APIClientEgressBlocked, errcode.APIClientSaveGrantInvalid,
		errcode.ArgoCDAuthFailed, errcode.ArgoCDRedirectBlocked:
		return connect.CodePermissionDenied
	case errcode.Unavailable, errcode.ImageRemoteFailed, errcode.LangServerFailed, errcode.SSHConnectFailed,
		errcode.DatabaseTLSFailed, errcode.DatabaseTunnelFailed, errcode.DatabaseUnreachable,
		errcode.APIClientDNSFailed, errcode.APIClientConnectFailed, errcode.APIClientTLSFailed,
		errcode.ArgoCDTLSFailed, errcode.ArgoCDConnectFailed, errcode.ArgoCDRequestFailed, errcode.ArgoCDServerError:
		return connect.CodeUnavailable
	case errcode.Canceled, errcode.APIClientCanceled:
		return connect.CodeCanceled
	case errcode.DeadlineExceeded, errcode.LangTimeout, errcode.DatabaseTimeout, errcode.APIClientTimeout, errcode.ArgoCDTimeout:
		return connect.CodeDeadlineExceeded
	case errcode.Internal:
		return connect.CodeInternal
	default:
		return connect.CodeInternal
	}
}

// connectError turns err into a Connect error. A public code keeps its
// message and carries the typed ErrorDetail with the public code; hidden
// codes become a generic internal error with no detail (host-api §4).
func (h *serviceHandler) connectError(ctx context.Context, err error) error {
	return toConnectError(ctx, h.backend, err)
}

func toConnectError(ctx context.Context, backend app.Backend, err error) error {
	if err == nil {
		return nil
	}
	code, msg := errcode.Expose(err)
	if !code.IsPublic() {
		return connect.NewError(connect.CodeInternal, clientMessage(genericInternalMessage))
	}
	cerr := connect.NewError(connectCode(code), clientMessage(msg))
	detail := &hostv1.ErrorDetail{Code: string(code), UserMessage: boundedUserMessage(errcode.UserMessageOf(err))}
	if code == errcode.UnsupportedVersion && backend != nil {
		if st, serr := backend.Status(ctx); serr == nil {
			detail.SupportedApiVersions = st.SupportedAPIVersions
		}
	}
	var raErr interface{ RetryAfterSeconds() int64 }
	if errors.As(err, &raErr) {
		detail.RetryAfterSeconds = raErr.RetryAfterSeconds()
	}
	var crErr interface{ CurrentRevision() uint64 }
	if errors.As(err, &crErr) {
		detail.CurrentRevision = crErr.CurrentRevision()
	}
	var cvErr interface{ CurrentVersion() string }
	if errors.As(err, &cvErr) {
		detail.CurrentVersion = cvErr.CurrentVersion()
	}
	var wrErr interface{ WarningReasons() []string }
	if errors.As(err, &wrErr) {
		detail.WarningReasons = wrErr.WarningReasons()
	}
	var capErr interface {
		RunningSessions() int64
		SessionLimit() int64
		SessionLimitScope() string
	}
	if errors.As(err, &capErr) {
		detail.RunningSessions = capErr.RunningSessions()
		detail.SessionLimit = capErr.SessionLimit()
		detail.SessionLimitScope = capErr.SessionLimitScope()
	}
	d, derr := connect.NewErrorDetail(detail)
	if derr != nil {
		// Marshalling a plain message cannot fail; if it ever does, the
		// client sees the generic internal error instead of a wrong reply.
		return connect.NewError(connect.CodeInternal, clientMessage(genericInternalMessage))
	}
	cerr.AddDetail(d)
	return cerr
}

// connectionState returns the per-connection state the server attached at
// accept time.
func connectionState(ctx context.Context) (*connState, error) {
	st, ok := ctx.Value(connStateKey{}).(*connState)
	if !ok || st == nil || st.id == "" {
		return nil, ErrConnectionStateMissing
	}
	return st, nil
}

func (h *serviceHandler) Hello(ctx context.Context, req *connect.Request[hostv1.HelloRequest]) (*connect.Response[hostv1.HelloResponse], error) {
	st, serr := connectionState(ctx)
	if serr != nil {
		return nil, h.connectError(ctx, serr)
	}
	if err := localPeerAllowed(ctx, h.backend, st.peerPID); err != nil {
		return nil, h.connectError(ctx, err)
	}
	// The state machine serializes concurrent hellos on one multiplexed
	// connection: exactly one moves none to acquiring, the rest are rejected.
	if err := st.beginHello(); err != nil {
		return nil, h.connectError(ctx, err)
	}
	kind, err := kindFromProto(req.Msg.ClientKind)
	if err != nil {
		st.failHello()
		return nil, h.connectError(ctx, err)
	}
	res, err := h.backend.Hello(ctx, app.HelloParams{
		Kind:                 kind,
		Name:                 req.Msg.ClientName,
		ClientVersion:        req.Msg.ClientVersion,
		SupportedAPIVersions: req.Msg.SupportedApiVersions,
	})
	if err != nil {
		// A failed hello returns the connection to none: it stays lease-less
		// and the client is free to retry.
		st.failHello()
		return nil, h.connectError(ctx, err)
	}
	// Negotiation first, then the lease: a failed registration returns the
	// connection to none as well.
	if err := h.backend.LeaseAcquired(ctx, st.id, kind); err != nil {
		st.failHello()
		return nil, h.connectError(ctx, err)
	}
	// If the connection closed while the backend calls ran, the close hook
	// has marked it closed without releasing — the hello releases the lease
	// itself. WithoutCancel keeps the release working past the dead request
	// context.
	st.leaseHello(kind, func() { h.backend.LeaseReleased(context.WithoutCancel(ctx), st.id) })
	return connect.NewResponse(&hostv1.HelloResponse{
		ApiVersion:  res.APIVersion,
		HostVersion: res.HostVersion,
	}), nil
}

func (h *serviceHandler) HostStatus(ctx context.Context, _ *connect.Request[hostv1.HostStatusRequest]) (*connect.Response[hostv1.HostStatusResponse], error) {
	if err := requireHelloed(ctx); err != nil {
		return nil, h.connectError(ctx, err)
	}
	view, err := h.backend.Status(ctx)
	if err != nil {
		return nil, h.connectError(ctx, err)
	}
	return connect.NewResponse(&hostv1.HostStatusResponse{
		HostVersion:          view.HostVersion,
		SupportedApiVersions: view.SupportedAPIVersions,
		IncarnationId:        view.Incarnation.IncarnationID,
		StartedAt:            timestamppb.New(view.StartedAt),
		Clients: &hostv1.ClientCounts{
			Tui:           view.Clients.TUI,
			Cli:           view.Clients.CLI,
			App:           view.Clients.App,
			AppBackground: view.Clients.AppBackground,
			Total:         view.Clients.Total,
		},
	}), nil
}

func (h *serviceHandler) Shutdown(ctx context.Context, req *connect.Request[hostv1.ShutdownRequest]) (*connect.Response[hostv1.ShutdownResponse], error) {
	if err := requireHelloed(ctx); err != nil {
		return nil, h.connectError(ctx, err)
	}
	// command_id is mandatory even while draining (host-api §5).
	if req.Msg.CommandId == "" {
		return nil, h.connectError(ctx, errcode.New(errcode.InvalidArgument, "command_id is required"))
	}
	err := h.backend.Shutdown(ctx, app.ShutdownCommand{ID: req.Msg.CommandId, Force: req.Msg.Force})
	if err != nil {
		return nil, h.connectError(ctx, err)
	}
	return connect.NewResponse(&hostv1.ShutdownResponse{}), nil
}

// requireHelloed rejects any rpc that arrives before the connection's hello.
func requireHelloed(ctx context.Context) error {
	st, err := connectionState(ctx)
	if err != nil {
		return err
	}
	return st.requireLeased()
}

// vendorPeerChecker is the backend's answer to "does this process belong to
// a live vendor session". A backend without vendor sessions does not
// implement it.
type vendorPeerChecker interface {
	VendorOwnsPeer(ctx context.Context, pid int) (bool, error)
}

// localPeerAllowed decides whether the peer may become a local principal
// (roadmap Q-41 A). A process of a live vendor session may not: it could
// otherwise answer its own approval requests or reach the vault. An unknown
// PID, an unreadable process tree, and a timeout/cancellation while waiting
// for in-flight spawns all fail closed with a typed denial.
func localPeerAllowed(ctx context.Context, backend app.Backend, pid int) error {
	checker, ok := backend.(vendorPeerChecker)
	if !ok {
		return nil
	}
	if pid <= 0 {
		return ErrVendorPeerDenied
	}
	if owned, err := checker.VendorOwnsPeer(ctx, pid); err != nil || owned {
		return ErrVendorPeerDenied
	}
	return nil
}

// Subscribe streams one topic's events: an optional snapshot (missing or
// unusable cursor), then the events the cursor has not seen yet, in strict
// sequence order (host-api §6). The stream ends with resync_required when the
// client fell too far behind, and cleanly when the host drains.
func (h *serviceHandler) Subscribe(ctx context.Context, req *connect.Request[hostv1.SubscribeRequest], stream *connect.ServerStream[hostv1.SubscribeResponse]) error {
	st, stateErr := connectionState(ctx)
	if stateErr != nil {
		return h.connectError(ctx, stateErr)
	}
	// Only a client that completed hello may subscribe; its negotiated kind is
	// the principal the topic authorization decides on.
	if err := requireHelloed(ctx); err != nil {
		return h.connectError(ctx, err)
	}
	var cursor *app.EventCursor
	if c := req.Msg.Cursor; c != nil {
		cursor = &app.EventCursor{Topic: c.Topic, Incarnation: c.IncarnationId, Sequence: c.Sequence}
	}
	sub, err := h.backend.Subscribe(ctx, app.SubscribeParams{
		Principal: string(st.principal()),
		Topic:     req.Msg.Topic,
		Cursor:    cursor,
	})
	if err != nil {
		return h.connectError(ctx, err)
	}
	defer sub.Close()
	if openErr := h.openTopicStream(ctx, req.Msg.Topic, sub, stream); openErr != nil {
		return openErr
	}
	for {
		ev, ok := sub.Next(ctx)
		if !ok {
			// The stream ended server-side (drain or resync): the client
			// always gets the end message naming the reason. If the client's
			// own context is gone the send fails and returns.
			serr := stream.Send(&hostv1.SubscribeResponse{Kind: &hostv1.SubscribeResponse_End{
				End: &hostv1.StreamEnd{ResyncRequired: sub.ResyncRequired()},
			}})
			if serr != nil {
				return errcode.Wrap(errcode.Internal, "send the stream end", serr)
			}
			return nil
		}
		if sendErr := h.sendTopicEvent(ctx, req.Msg.Topic, ev, stream); sendErr != nil {
			return sendErr
		}
	}
}

// openTopicStream starts a topic's stream: the response headers, then the snapshot when the subscribe has
// one. A resumed subscribe with nothing missed sends no message for as long as the topic is quiet, and
// connect-go writes the headers with the first message; a nil send writes the headers and no envelope, so
// a client that bounds its wait for headers does not take a quiet stream for a dead connection. Catch-up
// from a valid cursor sends no snapshot: the events the client has not seen start immediately (host-api §6).
func (h *serviceHandler) openTopicStream(ctx context.Context, topic string, sub *app.Subscription, stream *connect.ServerStream[hostv1.SubscribeResponse]) error {
	if err := stream.Send(nil); err != nil {
		return errcode.Wrap(errcode.Internal, "send the stream headers", err)
	}
	if state, seq, ok := sub.Snapshot(); ok {
		return h.sendTopicSnapshot(ctx, topic, seq, sub.Incarnation(), state, stream)
	}
	return nil
}

func (h *serviceHandler) sendTopicSnapshot(ctx context.Context, topic string, sequence uint64, incarnation string, state []byte, stream *connect.ServerStream[hostv1.SubscribeResponse]) error {
	encoded, err := transcriptSnapshotProto(topic, state)
	if err != nil {
		return h.connectError(ctx, errcode.Wrap(errcode.Internal, "encode transcript snapshot", err))
	}
	response := &hostv1.SubscribeResponse{Kind: &hostv1.SubscribeResponse_Snapshot{
		Snapshot: &hostv1.SnapshotEvent{Sequence: sequence, State: encoded, IncarnationId: incarnation},
	}}
	if err := stream.Send(response); err != nil {
		return errcode.Wrap(errcode.Internal, "send the snapshot", err)
	}
	return nil
}

func (h *serviceHandler) sendTopicEvent(ctx context.Context, topic string, event app.Event, stream *connect.ServerStream[hostv1.SubscribeResponse]) error {
	encoded, err := transcriptEventProto(topic, event.Type, event.Payload)
	if err != nil {
		return h.connectError(ctx, errcode.Wrap(errcode.Internal, "encode transcript event", err))
	}
	response := &hostv1.SubscribeResponse{Kind: &hostv1.SubscribeResponse_Event{
		Event: &hostv1.HostEvent{Sequence: event.Seq, Type: event.Type, Payload: encoded},
	}}
	if err := stream.Send(response); err != nil {
		return errcode.Wrap(errcode.Internal, "send the event", err)
	}
	return nil
}

// AcquireHeavySlot waits for a §7 heavy-command semaphore slot and holds it
// until the caller closes the stream or the host begins draining.
func (h *serviceHandler) AcquireHeavySlot(
	ctx context.Context,
	_ *connect.Request[hostv1.AcquireHeavySlotRequest],
	stream *connect.ServerStream[hostv1.AcquireHeavySlotResponse],
) error {
	if err := requireHelloed(ctx); err != nil {
		return h.connectError(ctx, err)
	}
	return acquireAndHoldHeavySlot(ctx, h.backend, func() error {
		return stream.Send(&hostv1.AcquireHeavySlotResponse{Acquired: true})
	})
}

// kindFromProto maps the proto client kind to the domain kind; an
// unspecified or unknown kind is invalid_argument, never a guess.
func kindFromProto(k hostv1.ClientKind) (app.ClientKind, error) {
	switch k {
	case hostv1.ClientKind_CLIENT_KIND_UNSPECIFIED:
		return "", errcode.New(errcode.InvalidArgument, "client_kind is missing or unknown")
	case hostv1.ClientKind_CLIENT_KIND_TUI:
		return app.KindTUI, nil
	case hostv1.ClientKind_CLIENT_KIND_CLI:
		return app.KindCLI, nil
	case hostv1.ClientKind_CLIENT_KIND_APP:
		return app.KindApp, nil
	case hostv1.ClientKind_CLIENT_KIND_APP_BACKGROUND:
		return app.KindAppBackground, nil
	default:
		return "", errcode.New(errcode.InvalidArgument, "client_kind is missing or unknown")
	}
}

// compile-time check that the handler satisfies the generated interface.
var _ hostv1connect.HostServiceHandler = (*serviceHandler)(nil)

// maxUserMessageBytes bounds the sentence a refusal carries for the user.
const maxUserMessageBytes = 256

// boundedUserMessage keeps a user message only when it is short, valid text with no control
// characters; anything else is dropped and the client words the code itself.
func boundedUserMessage(msg string) string {
	if len(msg) > maxUserMessageBytes || !utf8.ValidString(msg) {
		return ""
	}
	for _, r := range msg {
		if unicode.IsControl(r) {
			return ""
		}
	}
	return msg
}
