package database

import (
	"encoding/hex"
	"strconv"
	"strings"
	"unicode/utf8"
)

// ValueKind is the type of a typed cell value (DB-14).
type ValueKind uint8

// The value kinds. BigInt carries an integer beyond 2^53 as text; Decimal and
// Float keep the server's own text, so no precision is lost.
const (
	KindNull ValueKind = iota
	KindBool
	KindInt
	KindBigInt
	KindDecimal
	KindFloat
	KindText
	KindBinary
	KindDate
	KindTime
	KindTimestamp
	KindJSON
	KindOther
)

// Limits on what one cell may carry. The server is untrusted: a cell may be any
// size, so what leaves the driver is cut here.
const (
	// MaxCellBytes is the text of a cell in a page (64 KiB).
	MaxCellBytes = 64 * 1024
	// MaxFetchCellBytes is the most FetchCell returns and an export writes for
	// one cell (16 MiB).
	MaxFetchCellBytes = 16 << 20
	// BinaryPreviewBytes is how much of a binary cell a page shows.
	BinaryPreviewBytes = 64
	// maxSafeInt is the largest integer a JavaScript number holds exactly.
	maxSafeInt = 1 << 53
)

// Value is one typed cell. Text holds the text of every kind except Null, Bool
// and Int; for Binary it is the hex of the first BinaryPreviewBytes bytes.
type Value struct {
	Kind ValueKind
	Bool bool
	Int  int64
	Text string
	// Len is the length in bytes of a text or binary cell before any cut.
	Len int64
	// Truncated says Text is shorter than the cell.
	Truncated bool
	// full holds the cell as far as the scan was asked to retain it, for
	// FetchCell; it never leaves the host as part of a page.
	full []byte
}

// ScanMode tells a RowSet how much of a cell to keep.
type ScanMode struct {
	// TextLimit cuts the text of a cell; zero means MaxCellBytes.
	TextLimit int
	// Retain keeps up to this many bytes of a cell that was cut, for FetchCell.
	Retain int
	// FullBinary returns the whole binary cell as hex (export).
	FullBinary bool
	// Reserve, when set, is asked for the bytes before a cut cell is copied for
	// FetchCell; false means the cell is not kept.
	Reserve func(n int) bool
}

// PageMode is how pages are scanned: cut at 64 KiB, the rest retained up to the
// FetchCell limit.
func PageMode() ScanMode { return ScanMode{TextLimit: MaxCellBytes, Retain: MaxFetchCellBytes} }

// ExportMode is how an export reads: whole cells up to the FetchCell limit.
func ExportMode() ScanMode { return ScanMode{TextLimit: MaxFetchCellBytes, FullBinary: true} }

func (m ScanMode) limit() int {
	if m.TextLimit <= 0 {
		return MaxCellBytes
	}
	return m.TextLimit
}

// textValue builds a text-like value of kind from the server's bytes.
func textValue(kind ValueKind, raw []byte, m ScanMode) Value {
	v := Value{Kind: kind, Len: int64(len(raw))}
	limit := m.limit()
	if len(raw) <= limit {
		v.Text = validUTF8(raw)
		return v
	}
	cut := limit
	for cut > 0 && !utf8.RuneStart(raw[cut]) {
		cut--
	}
	v.Text, v.Truncated = validUTF8(raw[:cut]), true
	v.retain(raw, m)
	return v
}

// validUTF8 returns raw as a string a proto field can carry: a server may send
// bytes in any encoding.
func validUTF8(raw []byte) string {
	return strings.ToValidUTF8(string(raw), "\uFFFD")
}

// retain keeps what FetchCell may return later.
func (v *Value) retain(raw []byte, m ScanMode) {
	keep := min(len(raw), m.Retain)
	if keep > 0 && (m.Reserve == nil || m.Reserve(keep)) {
		v.full = append([]byte(nil), raw[:keep]...)
	}
}

// binaryValue builds a binary value from the bytes themselves.
func binaryValue(raw []byte, m ScanMode) Value {
	v := Value{Kind: KindBinary, Len: int64(len(raw))}
	if m.FullBinary {
		keep := min(len(raw), MaxFetchCellBytes)
		v.Text, v.Truncated = hex.EncodeToString(raw[:keep]), keep < len(raw)
		return v
	}
	preview := min(len(raw), BinaryPreviewBytes)
	v.Text = hex.EncodeToString(raw[:preview])
	if len(raw) > BinaryPreviewBytes {
		v.Truncated = true
		v.retain(raw, m)
	}
	return v
}

// intValue parses an integer; one beyond 2^53 travels as text, and one the
// server sent in a form that is not an integer as other text.
func intValue(raw []byte, m ScanMode) Value {
	n, err := strconv.ParseInt(string(raw), 10, 64)
	switch {
	case err != nil:
		return textValue(KindBigInt, raw, m)
	case n > maxSafeInt || n < -maxSafeInt:
		return Value{Kind: KindBigInt, Text: strconv.FormatInt(n, 10)}
	}
	return Value{Kind: KindInt, Int: n}
}

// boolValue reads PostgreSQL's t and f, and MySQL's 0 and 1.
func boolValue(raw []byte, m ScanMode) Value {
	switch string(raw) {
	case "t", "true", "1":
		return Value{Kind: KindBool, Bool: true}
	case "f", "false", "0":
		return Value{Kind: KindBool}
	}
	return textValue(KindOther, raw, m)
}

// ResultColumn describes one result column. The source fields are empty when the
// driver does not know them. Names and types come from the server and are
// cleaned of control characters.
type ResultColumn struct {
	Name     string
	TypeName string
	// Nullable is nil when the server does not say.
	Nullable                                *bool
	SourceSchema, SourceTable, SourceColumn string
	// SourceRelKind is the pg_class.relkind of the source relation (PostgreSQL): r
	// and p are tables; v, m, f and the rest are not.
	SourceRelKind string
	// SourceAncestors are the partition parents and inheritance parents of the
	// source relation, all the way up (PostgreSQL).
	SourceAncestors []SourceTable
}

// SourceTable names a relation.
type SourceTable struct{ Schema, Table string }
