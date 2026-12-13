package database

import (
	"context"
	"slices"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// completionRowOverhead is what a name or a type costs in the snapshot besides
// its bytes, so the byte cap tracks what is sent.
const completionRowOverhead = 16

// CompletionSnapshot returns the tables and columns of the chosen schemas for
// the editor's completion, capped at MaxCompletionColumns columns or
// MaxCompletionBytes bytes with Truncated set. schemas empty means every schema
// the connection's schema filter shows and the role may use.
func (s *Service) CompletionSnapshot(ctx context.Context, id, workspaceID, database string, schemas []string) (*Completion, error) {
	if len(schemas) > MaxFilterEntries {
		return nil, errcode.New(errcode.InvalidArgument, "too many schemas")
	}
	if err := checkNames(schemas...); err != nil {
		return nil, err
	}
	cc, err := s.catalogFor(ctx, id, workspaceID, database)
	if err != nil {
		return nil, err
	}
	defer cc.lease.Release()
	chosen, warns, err := s.completionSchemas(ctx, cc, database, schemas)
	if err != nil {
		return nil, err
	}
	out := &Completion{Warnings: warns}
	sizes := completionBudget{}
	for _, schema := range chosen {
		set, err := cachedRead(ctx, s, cc, cc.key(schema), func(e *catalogEntry) *columnSet { return e.columns },
			func(e *catalogEntry, v *columnSet) bool { return setOnce(&e.columns, v) }, columnSetSize,
			func(ctx context.Context) (*columnSet, error) {
				refs, w, err := cc.cat.ReadColumns(ctx, schema)
				if err != nil {
					return nil, catalogErr(err, "read completion columns")
				}
				// Cleaned before it is cached: the cache holds only capped text.
				for i := range refs {
					refs[i].Type = catalogText(refs[i].Type, MaxCatalogCommentBytes)
				}
				return &columnSet{refs: refs, warnings: cleanWarnings(w)}, nil
			})
		if err != nil {
			return nil, err
		}
		out.Warnings = append(out.Warnings, set.warnings...)
		if !sizes.addSchema(out, schema, set.refs) {
			out.Truncated = true
			out.Warnings = append(out.Warnings, Warning{Code: WarnTruncated, Schema: displayName(schema)})
			break
		}
	}
	return out, nil
}

// completionSchemas picks the schemas to read: the ones asked for that the
// filter shows, or all shown and usable ones.
func (s *Service) completionSchemas(ctx context.Context, cc *catalogCtx, database string, asked []string) ([]string, []Warning, error) {
	var warns []Warning
	if len(asked) > 0 {
		var out []string
		for _, a := range asked {
			if cc.requireSchema(a) != nil {
				warns = append(warns, Warning{Code: WarnNotVisible, Schema: displayName(a)})
				continue
			}
			out = append(out, a)
		}
		return out, warns, nil
	}
	list, err := s.ListSchemas(ctx, cc.conn.ID, cc.workspaceID, database)
	if err != nil {
		return nil, nil, err
	}
	var out []string
	for i := range list.Schemas {
		if list.Schemas[i].Accessible {
			out = append(out, list.Schemas[i].Name.Name)
		}
	}
	// The list is shared with the cache: its warnings are copied before the caller appends.
	return out, slices.Clone(list.Warnings), nil
}

// completionBudget counts the columns and bytes a snapshot holds.
type completionBudget struct{ columns, bytes int }

// addSchema adds one schema's tables to out; refs come grouped by table, as
// the drivers read them, and are not changed (the cache shares them). It reports false when a cap
// stopped it: the tables added before the cap stay, a table cut half way does
// not appear with a partial column list.
func (b *completionBudget) addSchema(out *Completion, schema string, refs []ColumnRef) bool {
	sch, ok := catalogIdent(schema)
	if !ok {
		return true
	}
	cs := CompletionSchema{Name: sch}
	b.bytes += len(sch.Name) + len(sch.Display) + completionRowOverhead
	complete := true
	for i := 0; i < len(refs) && complete; {
		j := i
		for j < len(refs) && refs[j].Table == refs[i].Table {
			j++
		}
		t, ok := b.table(refs[i:j])
		switch {
		case !ok:
			complete = false
		case t != nil:
			cs.Tables = append(cs.Tables, *t)
		}
		i = j
	}
	out.Schemas = append(out.Schemas, cs)
	return complete
}

// table builds one table of the snapshot, or nil when its name is unusable, or
// reports false when it does not fit the caps.
func (b *completionBudget) table(refs []ColumnRef) (*CompletionTable, bool) {
	name, ok := catalogIdent(refs[0].Table)
	if !ok {
		return nil, true
	}
	t := &CompletionTable{Name: name, Kind: refs[0].Kind}
	cols, bytes := 0, len(name.Name)+len(name.Display)+completionRowOverhead
	for i := range refs {
		col, ok := catalogIdent(refs[i].Column)
		if !ok {
			continue
		}
		typ := catalogText(refs[i].Type, MaxCatalogCommentBytes)
		t.Columns = append(t.Columns, CompletionColumn{Name: col, Type: typ})
		cols++
		bytes += len(col.Name) + len(col.Display) + len(typ) + completionRowOverhead
	}
	if b.columns+cols > MaxCompletionColumns || b.bytes+bytes > MaxCompletionBytes {
		return nil, false
	}
	b.columns += cols
	b.bytes += bytes
	return t, true
}
