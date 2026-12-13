package hostapi

import (
	"strings"

	"github.com/syurodev/fugue/internal/app"
	databasev1 "github.com/syurodev/fugue/pkg/pb/fugue/database/v1"
)

func protoIdent(i app.DBIdent) *databasev1.DbIdent {
	return &databasev1.DbIdent{Name: i.Name, Display: i.Display}
}

func protoIdents(in []app.DBIdent) []*databasev1.DbIdent {
	out := make([]*databasev1.DbIdent, 0, len(in))
	for _, i := range in {
		out = append(out, protoIdent(i))
	}
	return out
}

func protoObjectKind(kind string) databasev1.DbObjectKind {
	return databasev1.DbObjectKind(databasev1.DbObjectKind_value["DB_OBJECT_KIND_"+strings.ToUpper(kind)])
}

func protoCatalogWarnings(in []app.DBCatalogWarning) []*databasev1.DbCatalogWarning {
	out := make([]*databasev1.DbCatalogWarning, 0, len(in))
	for _, w := range in {
		out = append(out, &databasev1.DbCatalogWarning{Code: w.Code, Schema: w.Schema, Object: w.Object})
	}
	return out
}

func protoKey(k *app.DBKey) *databasev1.DbKey {
	return &databasev1.DbKey{Name: k.Name, Columns: protoIdents(k.Columns)}
}

func protoForeignKeys(in []app.DBForeignKey) []*databasev1.DbForeignKey {
	out := make([]*databasev1.DbForeignKey, 0, len(in))
	for i := range in {
		fk := &in[i]
		out = append(out, &databasev1.DbForeignKey{
			Name: fk.Name, Outgoing: fk.Direction == "outgoing", Schema: protoIdent(fk.Schema), Table: protoIdent(fk.Table),
			Columns: protoIdents(fk.Columns), RefSchema: protoIdent(fk.RefSchema), RefTable: protoIdent(fk.RefTable),
			RefColumns: protoIdents(fk.RefColumns), OnUpdate: fk.OnUpdate, OnDelete: fk.OnDelete,
		})
	}
	return out
}

func protoTableDescription(d *app.DBTableDescription) *databasev1.DescribeTableResponse {
	out := &databasev1.DescribeTableResponse{
		Schema: protoIdent(d.Schema), Name: protoIdent(d.Name), Kind: protoObjectKind(string(d.Kind)), Comment: d.Comment,
		EstimatedRows: d.EstimatedRows, Warnings: protoCatalogWarnings(d.Warnings),
		ForeignKeys: protoForeignKeys(d.ForeignKeys), ReferencedBy: protoForeignKeys(d.ReferencedBy),
	}
	for i := range d.Columns {
		c := &d.Columns[i]
		out.Columns = append(out.Columns, &databasev1.DbColumn{
			Name: protoIdent(c.Name), Ordinal: safeUint32(c.Ordinal), Type: c.Type, Nullable: c.Nullable,
			DefaultExpression: c.Default, HasDefault: c.HasDefault, Generated: c.Generated, Comment: c.Comment, Sensitive: c.Sensitive,
		})
	}
	if d.PrimaryKey != nil {
		out.PrimaryKey = protoKey(d.PrimaryKey)
	}
	for i := range d.UniqueKeys {
		out.UniqueKeys = append(out.UniqueKeys, protoKey(&d.UniqueKeys[i]))
	}
	for i := range d.Indexes {
		ix := &d.Indexes[i]
		out.Indexes = append(out.Indexes, &databasev1.DbIndex{
			Name: ix.Name, Method: ix.Method, Unique: ix.Unique, Primary: ix.Primary, Constraint: ix.Constraint,
			Columns: ix.Columns, Definition: ix.Definition,
		})
	}
	return out
}
