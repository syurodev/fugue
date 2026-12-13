package database

import (
	"context"
	"encoding/json"
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// Limits of fugue_db_schema.
const (
	// agentSchemaMaxTables is the most tables one call describes.
	agentSchemaMaxTables = 200
	// agentSchemaMaxSchemas is the most schemas one call reads.
	agentSchemaMaxSchemas = 50
)

// AgentSchemaInput is a call of fugue_db_schema. Schema and Filter are optional:
// without a schema every schema the connection's filter shows is read, and a
// filter keeps the tables whose name contains it (case-insensitive).
type AgentSchemaInput struct {
	Connection  string
	WorkspaceID string
	Schema      string
	Filter      string
}

// AgentSchemaResult is the structure the agent asked for, within 32 KiB. All of
// it is names the server sent: untrusted text, shown with the hidden characters
// made visible.
type AgentSchemaResult struct {
	Tables    []AgentTable `json:"tables"`
	Truncated bool         `json:"truncated"`
	// Omitted counts the matching tables that did not fit.
	Omitted int `json:"omitted_tables,omitempty"`
	// RoleNote warns that the role is more powerful than an agent needs (dev only).
	RoleNote string `json:"role_note,omitempty"`
}

// AgentTable is one table or view.
type AgentTable struct {
	Schema      string        `json:"schema"`
	Name        string        `json:"name"`
	Kind        string        `json:"kind"`
	Comment     string        `json:"comment,omitempty"`
	Columns     []AgentSchema `json:"columns"`
	PrimaryKey  []string      `json:"primary_key,omitempty"`
	UniqueKeys  [][]string    `json:"unique_keys,omitempty"`
	Indexes     []AgentIndex  `json:"indexes,omitempty"`
	ForeignKeys []AgentFK     `json:"foreign_keys,omitempty"`
}

// AgentSchema is one column. Sensitive says the user marked it so: the agent
// sees that it exists and never its values.
type AgentSchema struct {
	Name      string `json:"name"`
	Type      string `json:"type"`
	Nullable  bool   `json:"nullable"`
	Default   string `json:"default,omitempty"`
	Generated string `json:"generated,omitempty"`
	Comment   string `json:"comment,omitempty"`
	Sensitive bool   `json:"sensitive,omitempty"`
}

// AgentIndex is one index.
type AgentIndex struct {
	Name    string   `json:"name"`
	Unique  bool     `json:"unique,omitempty"`
	Primary bool     `json:"primary,omitempty"`
	Method  string   `json:"method,omitempty"`
	Columns []string `json:"columns"`
}

// AgentFK is one foreign key of the table, outgoing or incoming. Schema and Table
// hold the key; Ref* is the table it points to.
type AgentFK struct {
	Name       string   `json:"name"`
	Direction  string   `json:"direction"`
	Schema     string   `json:"schema"`
	Table      string   `json:"table"`
	Columns    []string `json:"columns"`
	RefSchema  string   `json:"ref_schema"`
	RefTable   string   `json:"ref_table"`
	RefColumns []string `json:"ref_columns"`
}

type tableRef struct{ schema, name, kind string }

// AgentSchema reads tables, columns, keys and indexes of a connection through
// the catalog, on the pool and never on a user's session.
func (s *Service) AgentSchema(ctx context.Context, in *AgentSchemaInput) (AgentSchemaResult, error) {
	conn, err := s.agentConnection(ctx, in.WorkspaceID, in.Connection)
	if err != nil {
		return AgentSchemaResult{}, err
	}
	note, err := s.preflightRole(ctx, conn, in.WorkspaceID)
	if err != nil {
		return AgentSchemaResult{}, err
	}
	refs, err := s.schemaRefs(ctx, conn, in)
	if err != nil {
		return AgentSchemaResult{}, err
	}
	out := AgentSchemaResult{Tables: []AgentTable{}, RoleNote: note}
	used := 64
	for i, ref := range refs {
		d, descErr := s.DescribeTable(ctx, conn.ID, in.WorkspaceID, "", ref.schema, ref.name)
		if descErr != nil {
			if errcode.CodeOf(descErr) == errcode.NotFound {
				continue
			}
			return AgentSchemaResult{}, descErr
		}
		t := s.agentTable(d)
		raw, merr := json.Marshal(&t)
		if merr != nil || used+len(raw)+1 > AgentMaxBytes {
			out.Truncated, out.Omitted = true, len(refs)-i
			break
		}
		used += len(raw) + 1
		out.Tables = append(out.Tables, t)
	}
	return out, nil
}

// schemaRefs lists the tables and views a call asks about.
func (s *Service) schemaRefs(ctx context.Context, conn *Connection, in *AgentSchemaInput) ([]tableRef, error) {
	schemas, err := s.schemaNames(ctx, conn, in)
	if err != nil {
		return nil, err
	}
	needle := strings.ToLower(in.Filter)
	var refs []tableRef
	for _, schema := range schemas {
		objs, listErr := s.ListObjects(ctx, conn.ID, in.WorkspaceID, "", schema)
		if listErr != nil {
			return nil, listErr
		}
		for _, o := range objs.Objects {
			if !isTableLike(o.Kind) || (needle != "" && !strings.Contains(strings.ToLower(o.Name.Name), needle)) {
				continue
			}
			if len(refs) >= agentSchemaMaxTables {
				return refs, nil
			}
			refs = append(refs, tableRef{schema: schema, name: o.Name.Name, kind: string(o.Kind)})
		}
	}
	return refs, nil
}

// schemaNames is the schema asked for, or every schema the role may use.
func (s *Service) schemaNames(ctx context.Context, conn *Connection, in *AgentSchemaInput) ([]string, error) {
	if in.Schema != "" {
		return []string{in.Schema}, nil
	}
	list, err := s.ListSchemas(ctx, conn.ID, in.WorkspaceID, "")
	if err != nil {
		return nil, err
	}
	var names []string
	for i := range list.Schemas {
		if list.Schemas[i].Accessible && len(names) < agentSchemaMaxSchemas {
			names = append(names, list.Schemas[i].Name.Name)
		}
	}
	return names, nil
}

func isTableLike(k ObjectKind) bool {
	return k == KindTable || k == KindView || k == KindMaterializedView
}

func idents(list []Ident) []string {
	out := make([]string, len(list))
	for i := range list {
		out[i] = list[i].Display
	}
	return out
}

// agentTable shapes a described table for the agent. Free text (defaults,
// comments, index definitions) can hold a secret, so it passes the redaction.
func (s *Service) agentTable(d *TableDescription) AgentTable {
	t := AgentTable{Schema: d.Schema.Display, Name: d.Name.Display, Kind: string(d.Kind), Comment: s.maskText(d.Comment), Columns: []AgentSchema{}}
	for i := range d.Columns {
		c := &d.Columns[i]
		col := AgentSchema{Name: c.Name.Display, Type: c.Type, Nullable: c.Nullable, Generated: c.Generated, Comment: s.maskText(c.Comment), Sensitive: c.Sensitive}
		if c.HasDefault {
			col.Default = s.maskText(c.Default)
		}
		t.Columns = append(t.Columns, col)
	}
	if d.PrimaryKey != nil {
		t.PrimaryKey = idents(d.PrimaryKey.Columns)
	}
	for i := range d.UniqueKeys {
		t.UniqueKeys = append(t.UniqueKeys, idents(d.UniqueKeys[i].Columns))
	}
	for i := range d.Indexes {
		x := &d.Indexes[i]
		t.Indexes = append(t.Indexes, AgentIndex{Name: x.Name, Unique: x.Unique, Primary: x.Primary, Method: x.Method, Columns: x.Columns})
	}
	for i := range d.ForeignKeys {
		t.ForeignKeys = append(t.ForeignKeys, agentFK(&d.ForeignKeys[i]))
	}
	for i := range d.ReferencedBy {
		t.ForeignKeys = append(t.ForeignKeys, agentFK(&d.ReferencedBy[i]))
	}
	return t
}

func agentFK(fk *ForeignKey) AgentFK {
	return AgentFK{
		Name: fk.Name, Direction: string(fk.Direction), Schema: fk.Schema.Display, Table: fk.Table.Display, Columns: idents(fk.Columns),
		RefSchema: fk.RefSchema.Display, RefTable: fk.RefTable.Display, RefColumns: idents(fk.RefColumns),
	}
}
