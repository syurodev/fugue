package database

// The cache holds what a server sent, so it is sized, not just counted: these
// functions estimate the bytes of a cached value (the text it holds plus a flat
// cost per item for the structs around it).

const itemOverhead = 64

func identSize(i *Ident) int { return len(i.Name) + len(i.Display) }

func identsSize(ids []Ident) int {
	n := 0
	for i := range ids {
		n += identSize(&ids[i]) + itemOverhead
	}
	return n
}

func warningsSize(ws []Warning) int {
	n := 0
	for i := range ws {
		n += len(ws[i].Schema) + len(ws[i].Object) + itemOverhead
	}
	return n
}

func schemaListSize(l *SchemaList) int {
	n := warningsSize(l.Warnings) + len(l.Database)
	for i := range l.Schemas {
		n += identSize(&l.Schemas[i].Name) + len(l.Schemas[i].Comment) + itemOverhead
	}
	return n
}

func objectListSize(l *ObjectList) int {
	n := warningsSize(l.Warnings) + identSize(&l.Schema)
	for i := range l.Objects {
		n += identSize(&l.Objects[i].Name) + itemOverhead
	}
	return n
}

func columnSetSize(s *columnSet) int {
	n := warningsSize(s.warnings)
	for i := range s.refs {
		n += len(s.refs[i].Table) + len(s.refs[i].Column) + len(s.refs[i].Type) + itemOverhead
	}
	return n
}

func foreignKeysSize(fks []ForeignKey) int {
	n := 0
	for i := range fks {
		fk := &fks[i]
		n += len(fk.Name) + identSize(&fk.Schema) + identSize(&fk.Table) + identSize(&fk.RefSchema) + identSize(&fk.RefTable) +
			identsSize(fk.Columns) + identsSize(fk.RefColumns) + itemOverhead
	}
	return n
}

func tableSize(d *TableDescription) int {
	n := identSize(&d.Schema) + identSize(&d.Name) + len(d.Comment) + warningsSize(d.Warnings) +
		foreignKeysSize(d.ForeignKeys) + foreignKeysSize(d.ReferencedBy)
	for i := range d.Columns {
		c := &d.Columns[i]
		n += identSize(&c.Name) + len(c.Type) + len(c.Default) + len(c.Comment) + itemOverhead
	}
	if d.PrimaryKey != nil {
		n += len(d.PrimaryKey.Name) + identsSize(d.PrimaryKey.Columns)
	}
	for i := range d.UniqueKeys {
		n += len(d.UniqueKeys[i].Name) + identsSize(d.UniqueKeys[i].Columns) + itemOverhead
	}
	for i := range d.Indexes {
		ix := &d.Indexes[i]
		n += len(ix.Name) + len(ix.Method) + len(ix.Definition) + itemOverhead
		for _, col := range ix.Columns {
			n += len(col) + itemOverhead
		}
	}
	return n
}
