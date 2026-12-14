package hostapi

import (
	"context"
	"fmt"
	"math"

	"connectrpc.com/connect"
	"google.golang.org/protobuf/types/known/timestamppb"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/platform/errcode"
	databasev1 "github.com/syurodev/fugue/pkg/pb/fugue/database/v1"
)

// checked is unary with the principal check first: the caller must be the app
// before a request field is read or converted, so a refused caller learns
// nothing about how its request parsed.
func checked[Out, Res any](ctx context.Context, h *databaseHandler, call func(principal string, svc *app.DatabaseService) (Out, error), wrap func(Out) *Res) (*connect.Response[Res], error) {
	return unary(ctx, h, func(principal string, svc *app.DatabaseService) (Out, error) {
		if err := svc.CheckPrincipal(principal); err != nil {
			var zero Out
			return zero, fmt.Errorf("check the principal: %w", err)
		}
		return call(principal, svc)
	}, wrap)
}

func (h *databaseHandler) OpenSession(ctx context.Context, req *connect.Request[databasev1.OpenSessionRequest]) (*connect.Response[databasev1.OpenSessionResponse], error) {
	return checked(ctx, h, func(principal string, svc *app.DatabaseService) (app.DBSessionInfo, error) {
		return svc.OpenDatabaseSession(ctx, principal, req.Msg.GetConnectionId(), req.Msg.GetWorkspaceId(), req.Msg.GetDatabase())
	}, func(s app.DBSessionInfo) *databasev1.OpenSessionResponse {
		return &databasev1.OpenSessionResponse{SessionId: s.ID}
	})
}

func (h *databaseHandler) CloseSession(ctx context.Context, req *connect.Request[databasev1.CloseSessionRequest]) (*connect.Response[databasev1.CloseSessionResponse], error) {
	return checked(ctx, h, func(principal string, svc *app.DatabaseService) (struct{}, error) {
		return struct{}{}, svc.CloseSession(ctx, principal, req.Msg.GetSessionId(), req.Msg.GetWorkspaceId())
	}, wrapClosed)
}

func (h *databaseHandler) RunQuery(ctx context.Context, req *connect.Request[databasev1.RunQueryRequest]) (*connect.Response[databasev1.RunQueryResponse], error) {
	return checked(ctx, h, func(principal string, svc *app.DatabaseService) (app.DBRunOutput, error) {
		return svc.RunQuery(ctx, principal, &app.DBRunInput{
			SessionID: req.Msg.GetSessionId(), WorkspaceID: req.Msg.GetWorkspaceId(), SQL: req.Msg.GetSql(),
			PageRows: pageRows(req.Msg.GetPageRows()), Acknowledged: req.Msg.GetAcknowledgedWarning(), Source: "user",
		})
	}, func(o app.DBRunOutput) *databasev1.RunQueryResponse {
		results := make([]*databasev1.DbResult, len(o.Results))
		for i := range o.Results {
			results[i] = protoDBResult(&o.Results[i])
		}
		return &databasev1.RunQueryResponse{QueryId: o.QueryID, Results: results}
	})
}

func (h *databaseHandler) FetchPage(ctx context.Context, req *connect.Request[databasev1.FetchPageRequest]) (*connect.Response[databasev1.FetchPageResponse], error) {
	return checked(ctx, h, func(principal string, svc *app.DatabaseService) (app.DBResult, error) {
		return svc.FetchPage(ctx, principal, req.Msg.GetSessionId(), req.Msg.GetWorkspaceId(), req.Msg.GetQueryId(), pageRows(req.Msg.GetPageRows()))
	}, func(r app.DBResult) *databasev1.FetchPageResponse {
		return &databasev1.FetchPageResponse{Result: protoDBResult(&r)}
	})
}

func (h *databaseHandler) FetchCell(ctx context.Context, req *connect.Request[databasev1.FetchCellRequest]) (*connect.Response[databasev1.FetchCellResponse], error) {
	return checked(ctx, h, func(principal string, svc *app.DatabaseService) (app.DBCell, error) {
		row := req.Msg.GetRow()
		if row > math.MaxInt64 {
			row = math.MaxInt64
		}
		return svc.FetchCell(ctx, principal, req.Msg.GetSessionId(), req.Msg.GetWorkspaceId(), req.Msg.GetQueryId(),
			int(min(req.Msg.GetResultIndex(), math.MaxInt32)), int64(row), int(min(req.Msg.GetColumn(), math.MaxInt32)))
	}, func(c app.DBCell) *databasev1.FetchCellResponse {
		return &databasev1.FetchCellResponse{Kind: protoValueKind(c.Kind), Data: c.Data, Length: c.Length, Truncated: c.Truncated}
	})
}

func (h *databaseHandler) BrowseTable(ctx context.Context, req *connect.Request[databasev1.BrowseTableRequest]) (*connect.Response[databasev1.BrowseTableResponse], error) {
	return checked(ctx, h, func(principal string, svc *app.DatabaseService) (app.DBBrowseOutput, error) {
		m := req.Msg
		in := &app.DBBrowseInput{
			SessionID: m.GetSessionId(), WorkspaceID: m.GetWorkspaceId(), Schema: m.GetSchema(), Table: m.GetTable(),
			Filter: m.GetFilter(), SortColumn: -1, SortDesc: m.GetSortDesc(), PageRows: pageRows(m.GetPageRows()),
			Acknowledged: m.GetAcknowledgedWarning(), FK: fkJump(m.GetFkJump()),
		}
		if m.SortColumnIndex != nil {
			in.SortColumn = pageRows(m.GetSortColumnIndex())
		}
		return svc.BrowseTable(ctx, principal, in)
	}, func(o app.DBBrowseOutput) *databasev1.BrowseTableResponse {
		return &databasev1.BrowseTableResponse{QueryId: o.QueryID, Result: protoDBResult(&o.Result), AppliedFilter: o.AppliedFilter, NoBackslashEscapes: o.NoBackslashEscapes}
	})
}

func (h *databaseHandler) CountRows(ctx context.Context, req *connect.Request[databasev1.CountRowsRequest]) (*connect.Response[databasev1.CountRowsResponse], error) {
	return checked(ctx, h, func(principal string, svc *app.DatabaseService) (app.DBCountOutput, error) {
		m := req.Msg
		return svc.CountRows(ctx, principal, &app.DBCountInput{
			SessionID: m.GetSessionId(), WorkspaceID: m.GetWorkspaceId(), Schema: m.GetSchema(), Table: m.GetTable(), Filter: m.GetFilter(),
		})
	}, func(o app.DBCountOutput) *databasev1.CountRowsResponse {
		out := &databasev1.CountRowsResponse{Rows: o.Rows}
		if o.Err != nil {
			out.Error = protoStatementError(o.Err)
		}
		return out
	})
}

func (h *databaseHandler) CancelQuery(ctx context.Context, req *connect.Request[databasev1.CancelQueryRequest]) (*connect.Response[databasev1.CancelQueryResponse], error) {
	return checked(ctx, h, func(principal string, svc *app.DatabaseService) (bool, error) {
		return svc.CancelQuery(ctx, principal, req.Msg.GetSessionId(), req.Msg.GetWorkspaceId())
	}, wrapCanceled)
}

// txOp is a transaction call of the service: TransactionState, Commit or Rollback.
type txOp func(svc *app.DatabaseService, ctx context.Context, principal, sessionID, workspaceID string) (app.DBTxInfo, error)

func txRPC[Res any](ctx context.Context, h *databaseHandler, op txOp, sessionID, workspaceID string, wrap func(*databasev1.DbTransactionState) *Res) (*connect.Response[Res], error) {
	return checked(ctx, h, func(principal string, svc *app.DatabaseService) (app.DBTxInfo, error) {
		return op(svc, ctx, principal, sessionID, workspaceID)
	}, func(t app.DBTxInfo) *Res { return wrap(protoTxState(&t)) })
}

func (h *databaseHandler) TransactionState(ctx context.Context, req *connect.Request[databasev1.TransactionStateRequest]) (*connect.Response[databasev1.TransactionStateResponse], error) {
	return txRPC(ctx, h, (*app.DatabaseService).TransactionState, req.Msg.GetSessionId(), req.Msg.GetWorkspaceId(), wrapTxState)
}

func (h *databaseHandler) Commit(ctx context.Context, req *connect.Request[databasev1.CommitRequest]) (*connect.Response[databasev1.CommitResponse], error) {
	return txRPC(ctx, h, (*app.DatabaseService).Commit, req.Msg.GetSessionId(), req.Msg.GetWorkspaceId(), wrapCommit)
}

func (h *databaseHandler) Rollback(ctx context.Context, req *connect.Request[databasev1.RollbackRequest]) (*connect.Response[databasev1.RollbackResponse], error) {
	return txRPC(ctx, h, (*app.DatabaseService).Rollback, req.Msg.GetSessionId(), req.Msg.GetWorkspaceId(), wrapRollback)
}

func (h *databaseHandler) ListHistory(ctx context.Context, req *connect.Request[databasev1.ListHistoryRequest]) (*connect.Response[databasev1.ListHistoryResponse], error) {
	return checked(ctx, h, func(principal string, svc *app.DatabaseService) ([]app.DBHistoryEntry, error) {
		return svc.ListHistory(ctx, principal, req.Msg.GetConnectionId(), req.Msg.GetWorkspaceId(), req.Msg.GetSearch(), pageRows(req.Msg.GetLimit()))
	}, func(entries []app.DBHistoryEntry) *databasev1.ListHistoryResponse {
		out := make([]*databasev1.DbHistoryEntry, len(entries))
		for i := range entries {
			e := &entries[i]
			out[i] = &databasev1.DbHistoryEntry{
				Id: e.ID, ConnectionId: e.ConnectionID, Sql: e.SQL, SqlTruncated: e.SQLTruncated, Redacted: e.Redacted, StartedAt: timestamppb.New(e.StartedAt),
				DurationMs: e.Duration.Milliseconds(), Rows: e.Rows, ErrorCode: e.ErrorCode, Source: protoHistorySource(e.Source),
			}
		}
		return &databasev1.ListHistoryResponse{Entries: out}
	})
}

func (h *databaseHandler) ClearHistory(ctx context.Context, req *connect.Request[databasev1.ClearHistoryRequest]) (*connect.Response[databasev1.ClearHistoryResponse], error) {
	return checked(ctx, h, func(principal string, svc *app.DatabaseService) (int64, error) {
		return svc.ClearHistory(ctx, principal, req.Msg.GetConnectionId(), req.Msg.GetWorkspaceId())
	}, wrapCleared)
}

// connectionOwner names the host connection of the call. An export grant is
// bound to it: the hostlink's connection registers and spends the grant, so
// another process that dials the socket cannot.
func connectionOwner(ctx context.Context) (string, error) {
	st, err := connectionState(ctx)
	if err != nil {
		return "", fmt.Errorf("read the connection: %w", err)
	}
	return st.id, nil
}

func (h *databaseHandler) RegisterExportGrant(ctx context.Context, req *connect.Request[databasev1.RegisterExportGrantRequest]) (*connect.Response[databasev1.RegisterExportGrantResponse], error) {
	return checked(ctx, h, func(principal string, svc *app.DatabaseService) (app.DBExportGrant, error) {
		owner, err := connectionOwner(ctx)
		if err != nil {
			return app.DBExportGrant{}, err
		}
		return svc.RegisterExportGrant(ctx, principal, &app.DBExportGrantInput{
			SessionID: req.Msg.GetSessionId(), WorkspaceID: req.Msg.GetWorkspaceId(), Path: req.Msg.GetPath(), Owner: owner, OverwriteAllowed: req.Msg.GetOverwriteAllowed(),
		})
	}, func(g app.DBExportGrant) *databasev1.RegisterExportGrantResponse {
		return &databasev1.RegisterExportGrantResponse{Token: g.Token, ExpiresAt: timestamppb.New(g.Expires), Exists: g.Exists}
	})
}

func (h *databaseHandler) ExportResult(ctx context.Context, req *connect.Request[databasev1.ExportResultRequest]) (*connect.Response[databasev1.ExportResultResponse], error) {
	return checked(ctx, h, func(principal string, svc *app.DatabaseService) (app.DBExportOutput, error) {
		// The raw path field only survives for wire compatibility: a request that
		// names a path is refused, whatever else it carries.
		if rawPath(req.Msg) != "" {
			return app.DBExportOutput{}, errcode.New(errcode.InvalidArgument, "an export names its file through a grant, not a path")
		}
		owner, err := connectionOwner(ctx)
		if err != nil {
			return app.DBExportOutput{}, err
		}
		return svc.ExportResult(ctx, principal, &app.DBExportInput{
			SessionID: req.Msg.GetSessionId(), WorkspaceID: req.Msg.GetWorkspaceId(), SQL: req.Msg.GetSql(),
			Format: exportFormat(req.Msg.GetFormat()), GrantToken: req.Msg.GetGrantToken(), Owner: owner,
			Overwrite: req.Msg.GetOverwrite(), OmitHeader: req.Msg.GetOmitHeader(),
			Schema: req.Msg.GetSchema(), Table: req.Msg.GetTable(),
		})
	}, func(o app.DBExportOutput) *databasev1.ExportResultResponse {
		return &databasev1.ExportResultResponse{Rows: o.Rows, Bytes: o.Bytes}
	})
}

// rawPath reads the deprecated path field by reflection, so the one place that
// refuses it does not call its generated getter.
func rawPath(msg *databasev1.ExportResultRequest) string {
	m := msg.ProtoReflect()
	return m.Get(m.Descriptor().Fields().ByName("path")).String()
}
