package database

import "strings"

// The functions here turn what a driver read into what the service returns and
// caches: every name gets its display form, every text is cleaned and cut, every
// list is held under its cap, and the connection's schema filter and sensitive
// column patterns are applied. Server data is untrusted (database.mdx §8).

// fillIdent completes a raw name. ok is false when the name cannot be kept.
func fillIdent(id *Ident) bool {
	v, ok := catalogIdent(id.Name)
	if ok {
		*id = v
	}
	return ok
}

// repairIdent is fillIdent for a name that only refers to a column elsewhere: a
// bad one is repaired rather than dropped, so a key keeps its shape.
func repairIdent(id *Ident) {
	if fillIdent(id) {
		return
	}
	name := strings.ToValidUTF8(id.Name, "�")
	name = strings.ReplaceAll(cutBytes(name, MaxCatalogNameBytes), "\x00", "")
	id.Name, id.Display = name, displayName(name)
}

func repairIdents(ids []Ident) {
	for i := range ids {
		repairIdent(&ids[i])
	}
}

func cleanSchemas(raw *SchemaList, c *Connection, db string) *SchemaList {
	out := &SchemaList{Warnings: cleanWarnings(raw.Warnings), Database: catalogText(raw.Database, MaxCatalogNameBytes)}
	// The drivers read one schema more than the cap, and the filter applies
	// after that read: more raw rows than the cap means some may be missing.
	if len(raw.Schemas) > MaxSchemas {
		out.Warnings = append(out.Warnings, Warning{Code: WarnTruncated})
	}
	for i := range raw.Schemas {
		s := raw.Schemas[i]
		if !fillIdent(&s.Name) {
			out.Warnings = append(out.Warnings, Warning{Code: WarnSkippedName})
			continue
		}
		if !schemaAllowed(c.SchemaFilter, db, s.Name.Name) {
			continue
		}
		s.Comment = catalogText(s.Comment, MaxCatalogCommentBytes)
		if !s.Accessible {
			out.Warnings = append(out.Warnings, Warning{Code: WarnPermissionDenied, Schema: displayName(s.Name.Name)})
		}
		if len(out.Schemas) >= MaxSchemas {
			break
		}
		out.Schemas = append(out.Schemas, s)
	}
	return out
}

func cleanObjects(raw *ObjectList, schema string) *ObjectList {
	out := &ObjectList{Schema: Ident{Name: schema}, Warnings: cleanWarnings(raw.Warnings)}
	repairIdent(&out.Schema)
	for i := range raw.Objects {
		o := raw.Objects[i]
		if !fillIdent(&o.Name) {
			out.Warnings = append(out.Warnings, Warning{Code: WarnSkippedName, Schema: displayName(schema)})
			continue
		}
		if len(out.Objects) >= MaxObjects {
			out.Warnings = append(out.Warnings, Warning{Code: WarnTruncated, Schema: displayName(schema)})
			break
		}
		out.Objects = append(out.Objects, o)
	}
	return out
}

// cleanWarnings keeps the codes and the names a warning points at, cleaned. A
// warning names a schema or object the server listed; it never carries server
// text.
func cleanWarnings(in []Warning) []Warning {
	out := make([]Warning, 0, len(in))
	for _, w := range in {
		// A warning points at a name the server sent: it carries the display form.
		w.Schema, w.Object = displayName(w.Schema), displayName(w.Object)
		out = append(out, w)
	}
	return out
}

func cleanTable(d *TableDescription, c *Connection) *TableDescription {
	repairIdent(&d.Schema)
	repairIdent(&d.Name)
	cut := false
	d.Comment = limitText(d.Comment, &cut)
	d.Warnings = cleanWarnings(d.Warnings)
	cols := d.Columns[:0]
	for i := range d.Columns {
		col := d.Columns[i]
		raw := col.Name.Name
		if !fillIdent(&col.Name) {
			d.Warnings = append(d.Warnings, Warning{Code: WarnSkippedName, Schema: displayName(d.Schema.Name), Object: displayName(d.Name.Name)})
			continue
		}
		col.Type = limitText(col.Type, &cut)
		col.Default = limitText(col.Default, &cut)
		col.Comment = limitText(col.Comment, &cut)
		col.Sensitive = columnSensitive(c.SensitiveColumns, c.Engine == EngineMySQL, d.Schema.Name, d.Name.Name, raw)
		cols = append(cols, col)
	}
	d.Columns = cols
	if d.PrimaryKey != nil {
		cleanKey(d.PrimaryKey)
	}
	for i := range d.UniqueKeys {
		cleanKey(&d.UniqueKeys[i])
	}
	for i := range d.Indexes {
		ix := &d.Indexes[i]
		ix.Name = catalogText(ix.Name, MaxCatalogNameBytes)
		ix.Method = catalogText(ix.Method, MaxCatalogNameBytes)
		ix.Definition = limitText(ix.Definition, &cut)
		for j := range ix.Columns {
			ix.Columns[j] = limitText(ix.Columns[j], &cut)
		}
	}
	for _, list := range [][]ForeignKey{d.ForeignKeys, d.ReferencedBy} {
		for i := range list {
			cleanFK(&list[i])
		}
	}
	if cut {
		// A default, comment or definition that hit its cap is cut: say so.
		d.Warnings = append(d.Warnings, Warning{Code: WarnTruncated, Schema: displayName(d.Schema.Name), Object: displayName(d.Name.Name)})
	}
	return d
}

func cleanKey(k *Key) {
	k.Name = catalogText(k.Name, MaxCatalogNameBytes)
	repairIdents(k.Columns)
}

func cleanFK(fk *ForeignKey) {
	fk.Name = catalogText(fk.Name, MaxCatalogNameBytes)
	fk.OnUpdate, fk.OnDelete = catalogText(fk.OnUpdate, 32), catalogText(fk.OnDelete, 32)
	repairIdent(&fk.Schema)
	repairIdent(&fk.Table)
	repairIdent(&fk.RefSchema)
	repairIdent(&fk.RefTable)
	repairIdents(fk.Columns)
	repairIdents(fk.RefColumns)
}

// cleanDDL drops a text over the cap (a cut text is never returned) and flags
// hidden characters. The text keeps
// identifiers exactly, hidden characters included: they are part of the name,
// and the client shows them visibly.
func cleanDDL(d *DDL, schema, table string) *DDL {
	d.Warnings = cleanWarnings(d.Warnings)
	d.Text = strings.ToValidUTF8(d.Text, "\uFFFD")
	if len(d.Text) > MaxDDLBytes {
		// Never partial SQL: a cut could end inside a literal.
		d.Text = ""
		d.Warnings = append(d.Warnings, Warning{Code: WarnTruncated, Schema: displayName(schema), Object: displayName(table)})
	}
	d.HiddenCharacters = hasHidden(d.Text)
	return d
}
