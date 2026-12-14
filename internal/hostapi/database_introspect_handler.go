package hostapi

import (
	"context"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/app"
	databasev1 "github.com/syurodev/fugue/pkg/pb/fugue/database/v1"
)

// The introspection RPCs (database.mdx §8). Each runs the principal check in the
// app service before it reads any field of the request.

func (h *databaseHandler) ListSchemas(ctx context.Context, req *connect.Request[databasev1.ListSchemasRequest]) (*connect.Response[databasev1.ListSchemasResponse], error) {
	return unary(ctx, h, func(principal string, svc *app.DatabaseService) (*app.DBSchemaList, error) {
		return svc.ListSchemas(ctx, principal, req.Msg.GetId(), req.Msg.GetWorkspaceId(), req.Msg.GetDatabase(), req.Msg.GetIgnoreFilter())
	}, protoSchemaList)
}

func protoSchemaList(l *app.DBSchemaList) *databasev1.ListSchemasResponse {
	out := &databasev1.ListSchemasResponse{Warnings: protoCatalogWarnings(l.Warnings), DatabaseName: l.Database}
	for i := range l.Schemas {
		s := &l.Schemas[i]
		out.Schemas = append(out.Schemas, &databasev1.DbSchema{Name: protoIdent(s.Name), Comment: s.Comment, Accessible: s.Accessible})
	}
	return out
}

func (h *databaseHandler) ListObjects(ctx context.Context, req *connect.Request[databasev1.ListObjectsRequest]) (*connect.Response[databasev1.ListObjectsResponse], error) {
	return unary(ctx, h, func(principal string, svc *app.DatabaseService) (*app.DBObjectList, error) {
		return svc.ListObjects(ctx, principal, req.Msg.GetId(), req.Msg.GetWorkspaceId(), req.Msg.GetDatabase(), req.Msg.GetSchema())
	}, func(l *app.DBObjectList) *databasev1.ListObjectsResponse {
		out := &databasev1.ListObjectsResponse{Warnings: protoCatalogWarnings(l.Warnings), Objects: make([]*databasev1.DbObject, 0, len(l.Objects))}
		for i := range l.Objects {
			o := &l.Objects[i]
			out.Objects = append(out.Objects, &databasev1.DbObject{Name: protoIdent(o.Name), Kind: protoObjectKind(string(o.Kind))})
		}
		return out
	})
}

func (h *databaseHandler) DescribeTable(ctx context.Context, req *connect.Request[databasev1.DescribeTableRequest]) (*connect.Response[databasev1.DescribeTableResponse], error) {
	return unary(ctx, h, func(principal string, svc *app.DatabaseService) (*app.DBTableDescription, error) {
		return svc.DescribeTable(ctx, principal, req.Msg.GetId(), req.Msg.GetWorkspaceId(), req.Msg.GetDatabase(), req.Msg.GetSchema(), req.Msg.GetTable())
	}, protoTableDescription)
}

func (h *databaseHandler) TableDdl(ctx context.Context, req *connect.Request[databasev1.TableDdlRequest]) (*connect.Response[databasev1.TableDdlResponse], error) {
	return unary(ctx, h, func(principal string, svc *app.DatabaseService) (*app.DBDDL, error) {
		return svc.TableDdl(ctx, principal, req.Msg.GetId(), req.Msg.GetWorkspaceId(), req.Msg.GetDatabase(), req.Msg.GetSchema(), req.Msg.GetTable())
	}, func(d *app.DBDDL) *databasev1.TableDdlResponse {
		return &databasev1.TableDdlResponse{Ddl: d.Text, HasHiddenCharacters: d.HiddenCharacters, Warnings: protoCatalogWarnings(d.Warnings)}
	})
}

func (h *databaseHandler) RefreshSchema(ctx context.Context, req *connect.Request[databasev1.RefreshSchemaRequest]) (*connect.Response[databasev1.RefreshSchemaResponse], error) {
	return unary(ctx, h, func(principal string, svc *app.DatabaseService) (struct{}, error) {
		return struct{}{}, svc.RefreshSchema(ctx, principal, req.Msg.GetId(), req.Msg.GetWorkspaceId(), req.Msg.GetDatabase(), req.Msg.GetSchema())
	}, func(struct{}) *databasev1.RefreshSchemaResponse { return &databasev1.RefreshSchemaResponse{} })
}

func (h *databaseHandler) CompletionSnapshot(ctx context.Context, req *connect.Request[databasev1.CompletionSnapshotRequest]) (*connect.Response[databasev1.CompletionSnapshotResponse], error) {
	return unary(ctx, h, func(principal string, svc *app.DatabaseService) (*app.DBCompletion, error) {
		return svc.CompletionSnapshot(ctx, principal, req.Msg.GetId(), req.Msg.GetWorkspaceId(), req.Msg.GetDatabase(), req.Msg.GetSchemas())
	}, func(c *app.DBCompletion) *databasev1.CompletionSnapshotResponse {
		out := &databasev1.CompletionSnapshotResponse{Truncated: c.Truncated, Warnings: protoCatalogWarnings(c.Warnings)}
		for i := range c.Schemas {
			s := &c.Schemas[i]
			ps := &databasev1.DbCompletionSchema{Name: protoIdent(s.Name)}
			for j := range s.Tables {
				t := &s.Tables[j]
				pt := &databasev1.DbCompletionTable{Name: protoIdent(t.Name), Kind: protoObjectKind(string(t.Kind)), Columns: make([]*databasev1.DbCompletionColumn, 0, len(t.Columns))}
				for k := range t.Columns {
					pt.Columns = append(pt.Columns, &databasev1.DbCompletionColumn{Name: protoIdent(t.Columns[k].Name), Type: t.Columns[k].Type})
				}
				ps.Tables = append(ps.Tables, pt)
			}
			out.Schemas = append(out.Schemas, ps)
		}
		return out
	})
}
