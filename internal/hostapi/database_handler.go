package hostapi

import (
	"context"
	"fmt"
	"net/http"
	"strings"
	"sync"

	"connectrpc.com/connect"
	"google.golang.org/protobuf/types/known/timestamppb"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
	databasev1 "github.com/syurodev/fugue/pkg/pb/fugue/database/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/database/v1/databasev1connect"
)

// databaseRequestMaxBytes bounds a request: the largest is a RunQuery or an export
// with 1 MiB of SQL (the host refuses more with database.sql_too_large) and its
// framing; a connection with 256 column patterns of 512 bytes, a 4 KiB path or
// three and two 4 KiB secrets is far smaller.
const databaseRequestMaxBytes = (1 << 20) + 64*1024

type databaseHandler struct{ backend app.Backend }

// databaseServiceRoute mounts DatabaseService with its request read limit.
func databaseServiceRoute(backend app.Backend) (string, http.Handler) {
	return databasev1connect.NewDatabaseServiceHandler(
		&databaseHandler{backend: backend},
		connect.WithReadMaxBytes(databaseRequestMaxBytes),
	)
}

type databaseServiceProvider interface {
	DatabaseService() (*app.DatabaseService, error)
}

// registerModuleServices mounts the SSH, Database, API client and ArgoCD module services.
func registerModuleServices(handler *http.ServeMux, backend app.Backend) {
	handler.Handle(sshServiceRoute(backend))
	handler.Handle(databaseServiceRoute(backend))
	handler.Handle(apiClientServiceRoute(backend))
	handler.Handle(argocdServiceRoute(backend))
	handler.Handle(uiactionsServiceRoute(backend))
}

// resolve returns the local session's principal and the database service, or
// the Connect error that refuses the call.
func (h *databaseHandler) resolve(ctx context.Context) (principal string, svc *app.DatabaseService, err error) {
	if principal, err = localSessionPrincipal(ctx, h.backend, "database connections"); err != nil {
		return "", nil, err
	}
	if provider, ok := h.backend.(databaseServiceProvider); ok {
		svc, err = provider.DatabaseService()
	} else {
		err = errcode.New(errcode.Unavailable, "the database service is unavailable")
	}
	if err != nil {
		return "", nil, toConnectError(ctx, h.backend, err)
	}
	return principal, svc, nil
}

// unary runs one call of the database service for the local principal and maps
// its result, or its error to a Connect error.
func unary[Out, Res any](ctx context.Context, h *databaseHandler, call func(principal string, svc *app.DatabaseService) (Out, error), wrap func(Out) *Res) (*connect.Response[Res], error) {
	principal, svc, err := h.resolve(ctx)
	if err != nil {
		return nil, err
	}
	out, err := call(principal, svc)
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	return connect.NewResponse(wrap(out)), nil
}

func (h *databaseHandler) ListConnections(ctx context.Context, req *connect.Request[databasev1.ListConnectionsRequest]) (*connect.Response[databasev1.ListConnectionsResponse], error) {
	return unary(ctx, h, func(principal string, svc *app.DatabaseService) (app.DBListing, error) {
		return svc.List(ctx, principal, req.Msg.GetWorkspaceId())
	}, func(l app.DBListing) *databasev1.ListConnectionsResponse {
		out := make([]*databasev1.DbConnection, 0, len(l.Connections))
		for i := range l.Connections {
			out = append(out, protoDBConnection(&l.Connections[i], l.DetailsWithheld))
		}
		return &databasev1.ListConnectionsResponse{Connections: out, DetailsWithheld: l.DetailsWithheld}
	})
}

func (h *databaseHandler) GetConnection(ctx context.Context, req *connect.Request[databasev1.GetConnectionRequest]) (*connect.Response[databasev1.GetConnectionResponse], error) {
	return unary(ctx, h, func(principal string, svc *app.DatabaseService) (app.DBConnection, error) {
		return svc.Get(ctx, principal, req.Msg.GetId(), req.Msg.GetWorkspaceId())
	}, func(c app.DBConnection) *databasev1.GetConnectionResponse {
		return &databasev1.GetConnectionResponse{Connection: protoDBConnection(&c, false)}
	})
}

func (h *databaseHandler) SaveConnection(ctx context.Context, req *connect.Request[databasev1.SaveConnectionRequest]) (*connect.Response[databasev1.SaveConnectionResponse], error) {
	// The wire bytes are zeroed as soon as the handler is done with them.
	defer clear(req.Msg.GetPassword())
	defer clear(req.Msg.GetKeyPassword())
	return unary(ctx, h, func(principal string, svc *app.DatabaseService) (app.DBConnection, error) {
		// Only after the caller is known to be the app: a refused caller must
		// learn nothing about how its request parsed.
		if err := svc.CheckPrincipal(principal); err != nil {
			return app.DBConnection{}, fmt.Errorf("check the principal: %w", err)
		}
		cfg, err := dbConnectionFromProto(req.Msg.GetConnection())
		if err != nil {
			return app.DBConnection{}, err
		}
		return svc.Save(ctx, principal, &app.DBSaveInput{
			Config:           cfg,
			Secrets:          dbSecretsFromProto(req.Msg.GetPassword(), req.Msg.GetKeyPassword()),
			ClearPassword:    req.Msg.GetClearPassword(),
			ClearKeyPassword: req.Msg.GetClearKeyPassword(),
			PendingID:        req.Msg.GetPendingId(),
		})
	}, func(c app.DBConnection) *databasev1.SaveConnectionResponse {
		return &databasev1.SaveConnectionResponse{Connection: protoDBConnection(&c, false)}
	})
}

func (h *databaseHandler) DeleteConnection(ctx context.Context, req *connect.Request[databasev1.DeleteConnectionRequest]) (*connect.Response[databasev1.DeleteConnectionResponse], error) {
	return unary(ctx, h, func(principal string, svc *app.DatabaseService) (struct{}, error) {
		return struct{}{}, svc.Delete(ctx, principal, req.Msg.GetId(), req.Msg.GetWorkspaceId())
	}, func(struct{}) *databasev1.DeleteConnectionResponse { return &databasev1.DeleteConnectionResponse{} })
}

func (h *databaseHandler) DuplicateConnection(ctx context.Context, req *connect.Request[databasev1.DuplicateConnectionRequest]) (*connect.Response[databasev1.DuplicateConnectionResponse], error) {
	return unary(ctx, h, func(principal string, svc *app.DatabaseService) (app.DBConnection, error) {
		return svc.Duplicate(ctx, principal, req.Msg.GetId(), req.Msg.GetWorkspaceId(), req.Msg.GetName())
	}, func(c app.DBConnection) *databasev1.DuplicateConnectionResponse {
		return &databasev1.DuplicateConnectionResponse{Connection: protoDBConnection(&c, false)}
	})
}

func (h *databaseHandler) ParseConnectionURL(ctx context.Context, req *connect.Request[databasev1.ParseConnectionURLRequest]) (*connect.Response[databasev1.ParseConnectionURLResponse], error) {
	return unary(ctx, h, func(principal string, svc *app.DatabaseService) (app.DBParsedURL, error) {
		return svc.ParseURL(principal, req.Msg.GetUrl())
	}, func(p app.DBParsedURL) *databasev1.ParseConnectionURLResponse {
		return &databasev1.ParseConnectionURLResponse{
			Connection: protoDBConnection(&p.Connection, false), PasswordPresent: p.PasswordPresent, PendingId: p.PendingID,
		}
	})
}

// TestConnection streams the steps of a connection test and ends with its
// result. The host calls emit from the test's goroutine, so sends and the first
// send error are guarded.
func (h *databaseHandler) TestConnection(ctx context.Context, req *connect.Request[databasev1.TestConnectionRequest], stream *connect.ServerStream[databasev1.TestConnectionResponse]) error {
	defer clear(req.Msg.GetPassword())
	defer clear(req.Msg.GetKeyPassword())
	principal, svc, authErr := h.resolve(ctx)
	if authErr != nil {
		return authErr
	}
	if err := svc.CheckPrincipal(principal); err != nil {
		return toConnectError(ctx, h.backend, err)
	}
	cfg, err := dbConnectionFromProto(req.Msg.GetConnection())
	if err != nil {
		return toConnectError(ctx, h.backend, err)
	}
	var (
		mu      sync.Mutex
		sendErr error
	)
	res, err := svc.Test(ctx, principal, &app.DBTestInput{
		Config: cfg, WorkspaceID: req.Msg.GetWorkspaceId(), PendingID: req.Msg.GetPendingId(),
		Secrets: dbSecretsFromProto(req.Msg.GetPassword(), req.Msg.GetKeyPassword()),
	}, func(ev app.DBStepEvent) {
		mu.Lock()
		defer mu.Unlock()
		if sendErr == nil {
			sendErr = stream.Send(&databasev1.TestConnectionResponse{Event: &databasev1.TestConnectionResponse_Step{Step: protoDBStep(&ev)}})
		}
	})
	if err != nil {
		return toConnectError(ctx, h.backend, err)
	}
	out := &databasev1.DbTestResult{Ok: res.OK, ServerVersion: res.ServerVersion, ServerMessage: res.ServerMessage}
	if res.Failed != nil {
		out.Failed = protoDBStep(res.Failed)
	}
	mu.Lock()
	defer mu.Unlock()
	if sendErr == nil {
		sendErr = stream.Send(&databasev1.TestConnectionResponse{Event: &databasev1.TestConnectionResponse_Result{Result: out}})
	}
	if sendErr != nil {
		return toConnectError(ctx, h.backend, errcode.Wrap(errcode.Unavailable, "stream database test result", sendErr))
	}
	return nil
}

func (h *databaseHandler) ListDatabases(ctx context.Context, req *connect.Request[databasev1.ListDatabasesRequest]) (*connect.Response[databasev1.ListDatabasesResponse], error) {
	return unary(ctx, h, func(principal string, svc *app.DatabaseService) ([]string, error) {
		return svc.ListDatabases(ctx, principal, req.Msg.GetId(), req.Msg.GetWorkspaceId())
	}, func(names []string) *databasev1.ListDatabasesResponse {
		return &databasev1.ListDatabasesResponse{Databases: names}
	})
}

func (h *databaseHandler) ProvidePassword(ctx context.Context, req *connect.Request[databasev1.ProvidePasswordRequest]) (*connect.Response[databasev1.ProvidePasswordResponse], error) {
	defer clear(req.Msg.GetPassword())
	defer clear(req.Msg.GetKeyPassword())
	return unary(ctx, h, func(principal string, svc *app.DatabaseService) (struct{}, error) {
		secrets := dbSecretsFromProto(req.Msg.GetPassword(), req.Msg.GetKeyPassword())
		return struct{}{}, svc.ProvidePassword(ctx, principal, req.Msg.GetId(), req.Msg.GetWorkspaceId(), secrets)
	}, func(struct{}) *databasev1.ProvidePasswordResponse { return &databasev1.ProvidePasswordResponse{} })
}

func dbSecretsFromProto(password, keyPassword []byte) app.DBSecrets {
	return app.DBSecrets{Password: redact.NewSecret(string(password)), KeyPassword: redact.NewSecret(string(keyPassword))}
}

func protoDBStep(e *app.DBStepEvent) *databasev1.DbTestStep {
	return &databasev1.DbTestStep{
		Step:            databasev1.DbStep(databasev1.DbStep_value["DB_STEP_"+string(e.Step)]),
		Status:          databasev1.DbStepStatus(databasev1.DbStepStatus_value["DB_STEP_STATUS_"+strings.ToUpper(string(e.Status))]),
		ErrorCode:       string(e.Code),
		TunnelErrorCode: e.TunnelCode,
	}
}

// protoDBConnection maps a connection to proto. With summaryOnly it fills only
// id, name and scope, which is all a locked vault may show.
func protoDBConnection(c *app.DBConnection, summaryOnly bool) *databasev1.DbConnection {
	out := &databasev1.DbConnection{
		Id: c.ID, Name: c.Name, ScopeKind: dbScopeToProto(c.Scope.Kind), WorkspaceId: c.Scope.WorkspaceID,
	}
	if summaryOnly {
		return out
	}
	warn := c.WarnBeforeProdWrites
	out.Engine = databasev1.DbEngine(databasev1.DbEngine_value["DB_ENGINE_"+strings.ToUpper(string(c.Engine))])
	out.Host, out.Port, out.Database, out.User = c.Host, safeUint32(c.Port), c.Database, c.User
	out.Auth = databasev1.DbAuth(databasev1.DbAuth_value["DB_AUTH_"+strings.ToUpper(string(c.Auth))])
	out.SaveMode = databasev1.DbSaveMode(databasev1.DbSaveMode_value["DB_SAVE_MODE_"+string(c.SaveMode)])
	out.SshConfigId = c.SSHConfigID
	out.Ssl = &databasev1.DbSsl{
		Mode:   databasev1.DbSslMode(databasev1.DbSslMode_value["DB_SSL_MODE_"+strings.ToUpper(strings.ReplaceAll(string(c.SSL.Mode), "-", "_"))]),
		CaPath: c.SSL.CAPath, CertPath: c.SSL.CertPath, KeyPath: c.SSL.KeyPath,
	}
	out.EnvLabel, out.Color, out.Comment = c.EnvLabel, c.Color, c.Comment
	out.SchemaFilter = append([]string(nil), c.SchemaFilter...)
	out.SensitiveColumns = append([]string(nil), c.SensitiveColumns...)
	out.WarnBeforeProdWrites = &warn
	out.HasPassword, out.HasKeyPassword, out.ProdLike = c.HasPassword, c.HasKeyPassword, c.ProdLike()
	out.CreatedAt, out.UpdatedAt = timestamppb.New(c.CreatedAt), timestamppb.New(c.UpdatedAt)
	return out
}

func dbConnectionFromProto(m *databasev1.DbConnection) (app.DBConnection, error) {
	if m == nil {
		return app.DBConnection{}, errcode.New(errcode.InvalidArgument, "connection is required")
	}
	if m.GetPort() > 65535 {
		return app.DBConnection{}, errcode.New(errcode.DatabaseInvalidConnection, "port must be between 1 and 65535")
	}
	warn := true
	if m.WarnBeforeProdWrites != nil {
		warn = m.GetWarnBeforeProdWrites()
	}
	ssl := m.GetSsl()
	return app.DBConnection{
		ID: m.GetId(), Name: m.GetName(), Host: m.GetHost(), Port: int(m.GetPort()), Database: m.GetDatabase(), User: m.GetUser(),
		Engine:      app.DBEngine(strings.ToLower(enumSuffix(m.GetEngine().String(), "DB_ENGINE_"))),
		Auth:        app.DBAuth(strings.ToLower(enumSuffix(m.GetAuth().String(), "DB_AUTH_"))),
		SaveMode:    app.DBSaveMode(enumSuffix(m.GetSaveMode().String(), "DB_SAVE_MODE_")),
		SSHConfigID: m.GetSshConfigId(),
		SSL: app.DBSSL{
			Mode:   app.DBSSLMode(strings.ReplaceAll(strings.ToLower(enumSuffix(ssl.GetMode().String(), "DB_SSL_MODE_")), "_", "-")),
			CAPath: ssl.GetCaPath(), CertPath: ssl.GetCertPath(), KeyPath: ssl.GetKeyPath(),
		},
		EnvLabel: m.GetEnvLabel(), Color: m.GetColor(), Comment: m.GetComment(),
		SchemaFilter: m.GetSchemaFilter(), SensitiveColumns: m.GetSensitiveColumns(), WarnBeforeProdWrites: warn,
		Scope: app.DBScope{
			Kind:        app.DBScopeKind(strings.ToLower(enumSuffix(m.GetScopeKind().String(), "DB_SCOPE_KIND_"))),
			WorkspaceID: m.GetWorkspaceId(),
		},
	}, nil
}

func dbScopeToProto(k app.DBScopeKind) databasev1.DbScopeKind {
	return databasev1.DbScopeKind(databasev1.DbScopeKind_value["DB_SCOPE_KIND_"+strings.ToUpper(string(k))])
}

var _ databasev1connect.DatabaseServiceHandler = (*databaseHandler)(nil)
