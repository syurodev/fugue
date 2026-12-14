package database

import (
	"context"
	"errors"
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"
	"github.com/jackc/pgx/v5/pgtype"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

var errPlain = errors.New("something else")

func TestPgValueEncoding(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name string
		oid  uint32
		raw  string
		want Value
	}{
		{"bool true", pgtype.BoolOID, "t", Value{Kind: KindBool, Bool: true}},
		{"bool false", pgtype.BoolOID, "f", Value{Kind: KindBool}},
		{"int", pgtype.Int4OID, "-12", Value{Kind: KindInt, Int: -12}},
		{"int at the safe limit", pgtype.Int8OID, "9007199254740992", Value{Kind: KindInt, Int: 1 << 53}},
		{"int beyond the safe limit", pgtype.Int8OID, "9007199254740993", Value{Kind: KindBigInt, Text: "9007199254740993"}},
		{"negative beyond the safe limit", pgtype.Int8OID, "-9007199254740993", Value{Kind: KindBigInt, Text: "-9007199254740993"}},
		{"numeric", pgtype.NumericOID, "1.50", textOf(KindDecimal, "1.50")},
		{"float", pgtype.Float8OID, textNaN, textOf(KindFloat, textNaN)},
		{"date", pgtype.DateOID, "2026-12-13", textOf(KindDate, "2026-12-13")},
		{"timetz", pgtype.TimetzOID, "10:20:30+07", textOf(KindTime, "10:20:30+07")},
		{"timestamptz keeps its zone", pgtype.TimestamptzOID, "2026-12-13 10:20:30+07", textOf(KindTimestamp, "2026-12-13 10:20:30+07")},
		{"json", pgtype.JSONBOID, `{"a":1}`, textOf(KindJSON, `{"a":1}`)},
		{"text", pgtype.TextOID, "hi", textOf(KindText, "hi")},
		{"bytea", pgtype.ByteaOID, `\xdead`, Value{Kind: KindBinary, Text: "dead", Len: 2}},
		{"bytea in escape format", pgtype.ByteaOID, `abc`, textOf(KindOther, "abc")},
		{"bad bytea hex", pgtype.ByteaOID, `\xzz`, textOf(KindOther, `\xzz`)},
		{"uuid", pgtype.UUIDOID, "550e8400-e29b-41d4-a716-446655440000", textOf(KindOther, "550e8400-e29b-41d4-a716-446655440000")},
		{"unknown type", 999999, "x", textOf(KindOther, "x")},
		{"a bool the server wrote oddly", pgtype.BoolOID, "maybe", textOf(KindOther, "maybe")},
		{"an int the server wrote oddly", pgtype.Int4OID, "1e3", textOf(KindBigInt, "1e3")},
	}
	for _, tc := range cases {
		if diff := cmp.Diff(tc.want, pgValue(tc.oid, []byte(tc.raw), PageMode()), ignoreFull()); diff != "" {
			t.Errorf("%s (-want +got):\n%s", tc.name, diff)
		}
	}
}

func TestMyValueEncoding(t *testing.T) {
	t.Parallel()
	cases := []struct {
		typ, raw string
		want     Value
	}{
		{"int", "7", Value{Kind: KindInt, Int: 7}},
		{"unsigned bigint", "18446744073709551615", textOf(KindBigInt, "18446744073709551615")},
		{"year", "2026", Value{Kind: KindInt, Int: 2026}},
		{"decimal", "1.50", textOf(KindDecimal, "1.50")},
		{"double", "1.5", textOf(KindFloat, "1.5")},
		{"date", "2026-12-13", textOf(KindDate, "2026-12-13")},
		{"time", "10:20:30", textOf(KindTime, "10:20:30")},
		{"datetime", "2026-12-13 10:20:30", textOf(KindTimestamp, "2026-12-13 10:20:30")},
		{"timestamp", "2026-12-13 10:20:30", textOf(KindTimestamp, "2026-12-13 10:20:30")},
		{"json", `{"a": 1}`, textOf(KindJSON, `{"a": 1}`)},
		{"varchar", "x", textOf(KindText, "x")},
		{"text", "x", textOf(KindText, "x")},
		{"varbinary", "ab", Value{Kind: KindBinary, Text: "6162", Len: 2}},
		{"blob", "ab", Value{Kind: KindBinary, Text: "6162", Len: 2}},
		{"enum", "a", textOf(KindOther, "a")},
		{"geometry", "ab", Value{Kind: KindBinary, Text: "6162", Len: 2}},
	}
	for _, tc := range cases {
		if diff := cmp.Diff(tc.want, myValue(tc.typ, []byte(tc.raw), PageMode()), ignoreFull()); diff != "" {
			t.Errorf("%s (-want +got):\n%s", tc.typ, diff)
		}
	}
}

// DB-14: text is cut at a rune boundary, bytes that are not UTF-8 never reach a
// proto string, and the whole cell stays available up to the retain limit.
func TestTextValueCutsAndRepairs(t *testing.T) {
	t.Parallel()
	whole := strings.Repeat("é", MaxCellBytes) // 2 bytes each: the limit falls inside none
	v := textValue(KindText, []byte(whole+"é"), PageMode())
	if !v.Truncated || len(v.Text) > MaxCellBytes || len(v.Text)%2 != 0 || int(v.Len) != len(whole)+2 || len(v.full) != len(whole)+2 {
		t.Fatalf("cut = %d bytes, truncated %v, len %d, kept %d", len(v.Text), v.Truncated, v.Len, len(v.full))
	}
	odd := textValue(KindText, []byte("a"+strings.Repeat("é", MaxCellBytes)), PageMode())
	if len(odd.Text)%2 != 1 {
		t.Fatalf("cut inside a rune: %d bytes", len(odd.Text))
	}
	bad := textValue(KindText, []byte("ok\xff\xfe"), PageMode())
	if bad.Text != "ok�" {
		t.Fatalf("invalid UTF-8 became %q", bad.Text)
	}
	small := textValue(KindText, []byte(whole), ScanMode{TextLimit: 10, Retain: 20})
	if len(small.full) != 20 || small.Text != strings.Repeat("é", 5) {
		t.Fatalf("limits = %d kept, %q", len(small.full), small.Text)
	}
}

func TestBinaryValueModes(t *testing.T) {
	t.Parallel()
	raw := make([]byte, 100)
	page := binaryValue(raw, PageMode())
	if len(page.Text) != 2*BinaryPreviewBytes || !page.Truncated || page.Len != 100 || len(page.full) != 100 {
		t.Fatalf("page binary = %d hex chars, %+v", len(page.Text), page)
	}
	full := binaryValue(raw, ExportMode())
	if len(full.Text) != 200 || full.Truncated {
		t.Fatalf("export binary = %d hex chars, truncated %v", len(full.Text), full.Truncated)
	}
	if small := binaryValue(raw[:10], PageMode()); small.Truncated || small.full != nil {
		t.Fatalf("a short binary was cut: %+v", small)
	}
}

func TestMySQLInfersTransactionState(t *testing.T) {
	t.Parallel()
	steps := []struct {
		sql  string
		want bool
	}{
		{sqlBegin, true},
		{"INSERT INTO t VALUES (1)", true},
		{"SAVEPOINT a", true},
		{"ROLLBACK TO a", true},
		{sqlCommit, false},
		{sqlStartTx, true},
		{sqlRollback, false},
		{sqlBegin, true},
		{"CREATE VIEW v AS SELECT 1", false},
		{sqlBegin, true},
		{"SET autocommit = 1", false},
		{sqlStartTx, true},
		{sqlTwo, true},
	}
	c := &myLink{}
	for _, st := range steps {
		c.observe(st.sql)
		if c.TxState().Open != st.want {
			t.Fatalf("after %q open = %v, want %v", st.sql, c.TxState().Open, st.want)
		}
	}
	if c.AbortsTxOnCancel() {
		t.Fatal("KILL QUERY does not abort a MySQL transaction")
	}
}

func TestTransportQueryErrors(t *testing.T) {
	t.Parallel()
	spec := &Spec{User: "u", Password: []byte("p")}
	cases := []struct {
		err  error
		want errcode.Code
	}{
		{context.Canceled, errcode.Canceled},
		{context.DeadlineExceeded, errcode.DatabaseTimeout},
		{errPlain, errcode.DatabaseUnreachable},
	}
	for _, tc := range cases {
		err := transportQueryError(tc.err, spec)
		if errcode.CodeOf(err) != tc.want {
			t.Errorf("%v = %s, want %s", tc.err, errcode.CodeOf(err), tc.want)
		}
		var qe *QueryError
		if !errors.As(err, &qe) || strings.Contains(err.Error(), "something") {
			t.Errorf("%v: not a QueryError or it repeats the cause: %v", tc.err, err)
		}
	}
	if got := statementError(errPlain); got.Code != errcode.Internal || got.Message != "" {
		t.Fatalf("a plain error = %+v", got)
	}
}

func TestQueryErrorScrubsTheServerText(t *testing.T) {
	t.Parallel()
	spec := &Spec{User: "app_user", Password: []byte("hunter2-secret")}
	e := newQueryError(errcode.DatabaseQueryFailed, "28P01\x00", "password hunter2-secret for app_user\x1b[31m failed "+strings.Repeat("x", 5000), -3, spec)
	if strings.Contains(e.Detail.Message, "hunter2-secret") || !strings.Contains(e.Detail.Message, "app_user") || !strings.Contains(e.Detail.Message, passwordMarker) || strings.ContainsRune(e.Detail.Message, 0x1b) ||
		len(e.Detail.Message) > MaxServerMessageBytes || e.Detail.SQLState != "28P01" || e.Detail.Position != 0 {
		t.Fatalf("detail = %q (%d bytes), state %q, position %d", e.Detail.Message, len(e.Detail.Message), e.Detail.SQLState, e.Detail.Position)
	}
}

func TestNoticeListIsBounded(t *testing.T) {
	t.Parallel()
	var n noticeList
	for range 3 * maxNotices {
		n.add("note\x00 " + strings.Repeat("z", 4*maxNoticeBytes))
	}
	if len(n.items) != maxNotices || len(n.items[0]) > MaxServerMessageBytes || strings.ContainsRune(n.items[0], 0) {
		t.Fatalf("%d notices, first %d bytes", len(n.items), len(n.items[0]))
	}
}
