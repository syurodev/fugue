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
	out := &SchemaList{Warnings: cleanWarnings(raw.Warnings)}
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
			out.Warnings = append(out.Warnings, Warning{Code: WarnPermissionDenied, Schema: s.Name.Name})
		}
		if len(out.Schemas) >= MaxSchemas {
			out.Warnings = append(out.Warnings, Warning{Code: WarnTruncated})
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
			out.Warnings = append(out.Warnings, Warning{Code: WarnSkippedName, Schema: schema})
			continue
		}
		if len(out.Objects) >= MaxObjects {
			out.Warnings = append(out.Warnings, Warning{Code: WarnTruncated, Schema: schema})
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
		w.Schema = strings.ToValidUTF8(cutBytes(w.Schema, MaxCatalogNameBytes), "\uFFFD")
		w.Object = strings.ToValidUTF8(cutBytes(w.Object, MaxCatalogNameBytes), "\uFFFD")
		out = append(out, w)
	}
	return out
}

func cleanTable(d *TableDescription, c *Connection) *TableDescription {
	repairIdent(&d.Schema)
	repairIdent(&d.Name)
	d.Comment = catalogText(d.Comment, MaxCatalogCommentBytes)
	d.Warnings = cleanWarnings(d.Warnings)
	cols := d.Columns[:0]
	for i := range d.Columns {
		col := d.Columns[i]
		raw := col.Name.Name
		if !fillIdent(&col.Name) {
			d.Warnings = append(d.Warnings, Warning{Code: WarnSkippedName, Schema: d.Schema.Name, Object: d.Name.Name})
			continue
		}
		col.Type = catalogText(col.Type, MaxCatalogCommentBytes)
		col.Default = catalogText(col.Default, MaxCatalogCommentBytes)
		col.Comment = catalogText(col.Comment, MaxCatalogCommentBytes)
		col.Sensitive = columnSensitive(c.SensitiveColumns, d.Schema.Name, d.Name.Name, raw)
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
		ix.Definition = catalogText(ix.Definition, MaxCatalogCommentBytes)
		for j := range ix.Columns {
			ix.Columns[j] = catalogText(ix.Columns[j], MaxCatalogCommentBytes)
		}
	}
	for _, list := range [][]ForeignKey{d.ForeignKeys, d.ReferencedBy} {
		for i := range list {
			cleanFK(&list[i])
		}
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

// cleanDDL cuts the text at the cap and flags hidden characters. The text keeps
// identifiers exactly, hidden characters included: they are part of the name,
// and the client shows them visibly.
func cleanDDL(d *DDL, schema, table string) *DDL {
	d.Warnings = cleanWarnings(d.Warnings)
	d.Text = strings.ToValidUTF8(d.Text, "\uFFFD")
	if len(d.Text) > MaxDDLBytes {
		d.Text = cutBytes(d.Text, MaxDDLBytes)
		d.Warnings = append(d.Warnings, Warning{Code: WarnTruncated, Schema: schema, Object: table})
	}
	d.HiddenCharacters = hasHidden(d.Text)
	return d
}
