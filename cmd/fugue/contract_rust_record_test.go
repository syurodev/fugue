package main

import (
	"bytes"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"maps"
	"path/filepath"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"

	"connectrpc.com/connect"
	"google.golang.org/protobuf/encoding/protojson"
	"google.golang.org/protobuf/proto"
	"google.golang.org/protobuf/reflect/protoreflect"

	"github.com/syurodev/fugue/internal/testutil"
	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
)

// What a case observes of one host, and how the observations of the two are
// compared. Everything is compared as it is, but for the volatile values that
// normalise lists.

// observation is one step of a case on one host.
type observation struct {
	Step  string
	Value any
}

// The fields of an observation of an RPC.
const (
	fieldMessage = "message"
	fieldCode    = "code"
	fieldDetails = "details"
	fieldUnknown = "unknownFields"
	fieldEnd     = "end"
)

// seededIncarnation is the incarnation of the migrated database template both
// hosts start from.
const seededIncarnation = "template-1"

// volatile holds the values of one host that differ between runs.
type volatile struct {
	pid             int
	socket, version string
	// since is when the case started; a host's instants lie between it and now.
	since time.Time
	// workspaces says that the case shows what the workspace and app state
	// services make, whose ids and times are then replaced as well.
	workspaces bool
	// memory says that the case shows what the memory service makes, whose own
	// times are then replaced.
	memory bool
	// workitems says that the case shows what the work item service makes.
	workitems bool
	// database says that the case shows what the database service makes.
	database bool
	// seen numbers incarnations and instants in the order they appear, so that
	// two of them are equal for one host only if they are for the other.
	seen map[string][]string
}

func (v *volatile) ordinal(what, value string) string {
	if v.seen == nil {
		v.seen = map[string][]string{}
	}
	at := slices.Index(v.seen[what], value)
	if at < 0 {
		at = len(v.seen[what])
		v.seen[what] = append(v.seen[what], value)
	}
	return "<" + what + ":" + strconv.Itoa(at+1) + ">"
}

// The fields and columns that hold volatile values.
const (
	keyIncarnation   = "incarnationId"
	keyIncarnationDB = "incarnation_id"
	// keyVaultIncarnation names one run of a host's vault.
	keyVaultIncarnation = "incarnation"
	keyAcquiredAt       = "acquired_at"
	keyStartedAt        = "startedAt"
	keyStartedAtJSON    = "started_at"
	keyPID              = "pid"
	keySocket           = "socketPath"
	keySocketJSON       = "socket_path"
	keyVersion          = "hostVersion"
	keyVersionJSON      = "host_version"
	keyPayload          = "payload"
	// The account answers (protojson) and topics (JSON).
	keyLoginID       = "loginId"
	keyLoginIDJSON   = "login_id"
	keyUpdatedAt     = "updatedAt"
	keyUpdatedAtJSON = "updated_at"
	keyCheckedAt     = "checkedAt"
	keyCheckedAtJSON = "checked_at"
	// The secret answers, topic and journal.
	keySecretID      = "secretId"
	keySecretIDJSON  = "secret_id"
	keyCreatedAt     = "createdAt"
	keyCreatedAtJSON = "created_at"
	keyRecordedAt    = "recorded_at"
)

// markerPID stands for the pid of the host under test.
const markerPID = "<pid>"

// field is the list of volatile values: by the name of a field or column, each
// replaced only when it is what it should be. Anything else, an empty or a
// foreign value, stays and shows in the comparison.
func (v *volatile) field(name string, value any) (any, bool) {
	// Empty for a value that is no string.
	text := ""
	if s, ok := value.(string); ok {
		text = s
	}
	switch name {
	case keyIncarnation, keyIncarnationDB, keyVaultIncarnation:
		return v.incarnation(name, text)
	case keyStartedAt, keyStartedAtJSON:
		return v.instant("time", text)
	case keyAcquiredAt:
		// Numbered apart: a case may or may not have shown a start time.
		return v.instant("acquired", text)
	case keyPID:
		if number, ok := value.(json.Number); ok && number.String() == strconv.Itoa(v.pid) {
			return markerPID, true
		}
	case fieldAdded:
		return keyringShape(value)
	case keySocket, keySocketJSON:
		return "<socket>", text == v.socket
	case keyVersion, keyVersionJSON:
		return "<version>", text == v.version
	}
	return v.stored(name, value, text)
}

// stored is the volatile values of what a host keeps: accounts, secrets, memory,
// and sessions or workspaces. A case of one of the last two has no rule of the
// other, and only a memory case has those of memory, so that none hides a
// difference in what another shows.
func (v *volatile) stored(name string, value any, text string) (any, bool) {
	if v.database {
		if out, ok := v.databaseValue(name, text); ok {
			return out, true
		}
	}
	if v.memory {
		if out, ok := v.memoryValue(name, value, text); ok {
			return out, true
		}
	}
	if v.workitems {
		if out, ok := v.workItemValue(name, value, text); ok {
			return out, true
		}
	}
	if v.workspaces {
		if out, ok := v.workspaceField(name, value, text); ok {
			return out, true
		}
	}
	if out, ok := v.account(name, text); ok {
		return out, true
	}
	if out, ok := v.secret(name, value, text); ok || v.workspaces {
		return out, ok
	}
	return v.sessionField(name, value)
}

// secret replaces the volatile values of the secret answers, topic and journal.
func (v *volatile) secret(name string, value any, text string) (any, bool) {
	switch name {
	case keySecretID, keySecretIDJSON:
		if text == "" {
			return nil, false
		}
		return v.ordinal("secret", text), true
	case keyCreatedAt, keyCreatedAtJSON:
		return v.observed(text)
	case keyRecordedAt:
		// A column of Unix milliseconds.
		number, isNumber := value.(json.Number)
		ms, err := number.Int64()
		if !isNumber || err != nil {
			return nil, false
		}
		return v.observed(time.UnixMilli(ms).UTC().Format(time.RFC3339Nano))
	}
	return nil, false
}

// account replaces the volatile values of the account answers and topics.
func (v *volatile) account(name, text string) (any, bool) {
	switch name {
	case keyLoginID, keyLoginIDJSON:
		if text == "" {
			return nil, false
		}
		return v.ordinal("login", text), true
	case keyUpdatedAt, keyUpdatedAtJSON, keyCheckedAt, keyCheckedAtJSON:
		return v.observed(text)
	}
	return nil, false
}

// underHome replaces the Fugue home in a directory of the effective
// configuration, and the identifiers in what follows it.
func (v *volatile) underHome(text string) (any, bool) {
	// The data directory, which holds the socket, lies next to the home.
	home := filepath.Join(filepath.Dir(filepath.Dir(v.socket)), "f")
	rest, ok := strings.CutPrefix(text, home+"/")
	if v.socket == "" || !ok {
		return nil, false
	}
	parts := strings.Split(rest, "/")
	for i, part := range parts {
		if id, made := v.madeID(part); made {
			parts[i] = fmt.Sprint(id)
		}
	}
	return "<home>/" + strings.Join(parts, "/"), true
}

// workspaceField is the part of field for what the workspace and app state
// services make. A name is matched in either of its spellings. Times of a
// millisecond clock and of files are not numbered: two can fall on one tick on
// one host and not on the other.
func (v *volatile) workspaceField(name string, value any, text string) (any, bool) {
	number, isNumber := value.(json.Number)
	if isNumber {
		text = number.String()
	}
	switch strings.ToLower(strings.ReplaceAll(name, "_", "")) {
	case "id", "workspaceid":
		return v.madeID(text)
	case "createdat":
		if isNumber {
			return v.within("<millis>", text, time.UnixMilli)
		}
		return v.instant("time", text)
	case "updatedat", "recordedat":
		if isNumber {
			return v.within("<millis>", text, time.UnixMilli)
		}
		at, err := time.Parse(time.RFC3339Nano, text)
		return "<updated>", err == nil && strings.HasSuffix(text, "Z") && v.during(at)
	case "workspacesdir", "scratchdir":
		return v.underHome(text)
	case "mtimens":
		return v.within("<mtime>", text, func(n int64) time.Time { return time.Unix(0, n) })
	}
	return nil, false
}

// The fields of a session that differ between two runs of it.
const (
	keySessionID    = "session_id"
	keyTurnID       = "turn_id"
	keyTimeLabel    = "timeLabel"
	keyProcessPID   = "process_pid"
	keyProcessToken = "process_start_token"
)

// sessionField is the volatile values of a vendor session: when it happened and
// which process ran it. Its times are not numbered: one host may stamp two rows
// in the same instant where the other does not. A time that account or secret
// knows by its name is replaced there.
func (v *volatile) sessionField(name string, value any) (any, bool) {
	text, isText := value.(string)
	if !isText {
		text = ""
	}
	switch name {
	case keyRecordedAt:
		_, ok := v.instant("session", text)
		return "<instant>", ok
	case keyTimeLabel:
		return "<time label>", clockLabel.MatchString(text)
	case "footer":
		// The model and how long the turn took.
		return turnDuration.ReplaceAllString(text, "<duration>"), turnDuration.MatchString(text)
	case "timeFull":
		return "<full time>", fullTimeLabel.MatchString(text)
	case keyProcessPID:
		number, ok := value.(json.Number)
		return "<vendor pid>", ok && number.String() != "0" && !strings.HasPrefix(number.String(), "-")
	case keyProcessToken:
		return "<start token>", text != ""
	}
	return nil, false
}

// uuidV7 is the whole of an id as both hosts write one.
var uuidV7 = regexp.MustCompile(`^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$`)

// madeID numbers a UUIDv7 made while the case ran. One a case chose itself, a
// seeded one, which has an older time, and one that is not well formed stay.
func (v *volatile) madeID(text string) (any, bool) {
	if !uuidV7.MatchString(text) {
		return nil, false
	}
	millis, err := strconv.ParseInt(text[:8]+text[9:13], 16, 64)
	if err != nil || !v.during(time.UnixMilli(millis)) {
		return nil, false
	}
	return v.ordinal("id", text), true
}

// within replaces a time written as a number, from the time of the case.
func (v *volatile) within(marker, text string, at func(int64) time.Time) (any, bool) {
	number, err := strconv.ParseInt(text, 10, 64)
	return marker, err == nil && v.during(at(number))
}

func (v *volatile) during(at time.Time) bool {
	return !at.Before(v.since) && !at.After(testutil.OSClock().Now())
}

var (
	turnDuration  = regexp.MustCompile(`\d+(ms|(\.\d)?s)$`)
	clockLabel    = regexp.MustCompile(`^\d{2}:\d{2}$`)
	fullTimeLabel = regexp.MustCompile(`^[A-Z][a-z]{2} \d{1,2}, \d{4}, \d{2}:\d{2}$`)
	// hostID is the shape of an identity a host makes: a UUIDv7.
	hostID = regexp.MustCompile(`[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}`)
)

// ids numbers the identities the host made, wherever one stands in text, so
// that two places name the same one on one host only if they do on the other.
func (v *volatile) ids(text string) string {
	return hostID.ReplaceAllStringFunc(text, func(id string) string { return v.ordinal("id", id) })
}

// incarnation numbers a host's or a vault's incarnation. The one the database
// was seeded with stays as it is.
func (v *volatile) incarnation(name, text string) (any, bool) {
	switch {
	case text == "" || text == seededIncarnation && name != keyVaultIncarnation:
		return nil, false
	case name == keyVaultIncarnation:
		return v.ordinal("vault", text), true
	default:
		return v.ordinal("incarnation", text), true
	}
}

// keyringShape opens the keyring a vault setup added, so that the two hosts
// compare its parameters; the random values keep only their length. Anything
// that is not such a row stays.
func keyringShape(value any) (any, bool) {
	row, ok := value.(map[string]any)
	if !ok || row["id"] != "keyring" {
		return nil, false
	}
	text, ok := row["data"].(string)
	if !ok {
		return nil, false
	}
	raw, err := base64.StdEncoding.DecodeString(text)
	if err != nil {
		return nil, false
	}
	keyring, err := decodeJSON(raw)
	if err != nil {
		return nil, false
	}
	out := maps.Clone(row)
	out["data"] = withoutRandom(keyring)
	return out, true
}

func withoutRandom(value any) any {
	fields, ok := value.(map[string]any)
	if !ok {
		return value
	}
	out := make(map[string]any, len(fields))
	for name, field := range fields {
		out[name] = withoutRandom(field)
		if name != "salt" && name != "nonce" && name != "ciphertext" {
			continue
		}
		text, isText := field.(string)
		if raw, err := base64.StdEncoding.DecodeString(text); isText && err == nil && len(raw) > 0 {
			out[name] = fmt.Sprintf("<%d random bytes>", len(raw))
		}
	}
	return out
}

// observed replaces a time the host read its clock for during the case. These
// are whole seconds, so two of one step may or may not be equal: they are not
// numbered.
func (v *volatile) observed(text string) (any, bool) {
	at, err := time.Parse(time.RFC3339, text)
	// The stored times are whole milliseconds, which may lie just before since.
	since := v.since.Truncate(time.Second)
	if err != nil || !strings.HasSuffix(text, "Z") || at.Before(since) || at.After(testutil.OSClock().Now()) {
		return nil, false
	}
	return "<observed>", true
}

// instant replaces a UTC time, in the Z form, from the time of the case. Any
// other, the epoch of the seeded rows included, stays.
func (v *volatile) instant(what, text string) (any, bool) {
	at, err := time.Parse(time.RFC3339Nano, text)
	if err != nil || !strings.HasSuffix(text, "Z") || !v.during(at) {
		return nil, false
	}
	return v.ordinal(what, at.UTC().Format(time.RFC3339Nano)), true
}

// normalise applies field through a decoded JSON value. The bytes of an event
// stream that hold JSON are opened, so that they compare as JSON.
func (v *volatile) normalise(name string, value any) any {
	if out, ok := v.field(name, value); ok {
		return out
	}
	switch typed := value.(type) {
	case map[string]any:
		out := make(map[string]any, len(typed))
		// In key order, so that ordinals do not depend on map iteration.
		for _, key := range slices.Sorted(maps.Keys(typed)) {
			out[key] = v.normalise(key, typed[key])
		}
		return out
	case []any:
		out := make([]any, len(typed))
		for i := range typed {
			out[i] = v.normalise(name, typed[i])
		}
		return out
	case string:
		return v.text(name, typed)
	}
	return value
}

// text is a string that no field rule replaced.
func (v *volatile) text(name, text string) any {
	// A raw value in the shape of a marker must not equal one.
	if strings.HasPrefix(text, "<") {
		return "literal " + text
	}
	if name == "state" || name == keyPayload {
		if opened := v.opened(text); opened != any(text) {
			return opened
		}
	}
	// A worktree path, and a key of the session tree, hold the host's own scratch directory.
	text = v.underScratch(text)
	// A workspace case names its ids by their fields: see madeID.
	if v.workspaces {
		return text
	}
	return v.ids(text)
}

// underScratch replaces the directory of the host, resolved as git answers it or as it is.
func (v *volatile) underScratch(text string) string {
	if v.socket == "" {
		return text
	}
	dirs := []string{filepath.Dir(filepath.Dir(v.socket))}
	if resolved, err := filepath.EvalSymlinks(dirs[0]); err == nil && resolved != dirs[0] {
		dirs = []string{resolved, dirs[0]}
	}
	for _, dir := range dirs {
		text = strings.ReplaceAll(text, dir+"/", "<scratch>/")
	}
	return text
}

func (v *volatile) opened(text string) any {
	raw, err := base64.StdEncoding.DecodeString(text)
	if err != nil {
		return text
	}
	out, err := decodeJSON(raw)
	if err != nil {
		return text
	}
	return map[string]any{"json": v.normalise("", out)}
}

// decoded is any value as decoded JSON.
func decoded(t *testing.T, value any) any {
	t.Helper()
	raw, err := json.Marshal(value)
	if err != nil {
		t.Fatalf("encode an observation: %v", err)
	}
	out, err := decodeJSON(raw)
	if err != nil {
		t.Fatalf("decode an observation: %v", err)
	}
	return out
}

var errTrailingJSON = errors.New("data after the JSON value")

// decodeJSON keeps numbers as written, so that large integers that differ do
// not compare equal.
func decodeJSON(raw []byte) (any, error) {
	decoder := json.NewDecoder(bytes.NewReader(raw))
	decoder.UseNumber()
	var out any
	if err := decoder.Decode(&out); err != nil {
		return nil, fmt.Errorf("decode JSON: %w", err)
	}
	if _, err := decoder.Token(); !errors.Is(err, io.EOF) {
		return nil, errTrailingJSON
	}
	return out, nil
}

// messageJSON is a protobuf message as decoded JSON. A field the message does
// not set is absent.
func messageJSON(t *testing.T, m proto.Message) any {
	t.Helper()
	raw, err := protojson.Marshal(m)
	if err != nil {
		t.Fatalf("encode a message: %v", err)
	}
	return decoded(t, json.RawMessage(raw))
}

// unknownFields is what m and the messages in it carry that this side has no
// field for. protojson drops it, so it is compared on its own.
func unknownFields(m protoreflect.Message) []string {
	var out []string
	if raw := m.GetUnknown(); len(raw) > 0 {
		out = append(out, fmt.Sprintf("%s:%x", m.Descriptor().FullName(), []byte(raw)))
	}
	m.Range(func(field protoreflect.FieldDescriptor, value protoreflect.Value) bool {
		switch {
		case field.Message() == nil || field.IsMap():
		case field.IsList():
			for i := range value.List().Len() {
				out = append(out, unknownFields(value.List().Get(i).Message())...)
			}
		default:
			out = append(out, unknownFields(value.Message())...)
		}
		return true
	})
	return out
}

// answer is the observation of an RPC that returned m.
func answer(t *testing.T, m proto.Message) map[string]any {
	t.Helper()
	if tree, ok := m.(*vendorsv1.ListSessionTreeResponse); ok {
		m = unpaged(tree)
	}
	out := map[string]any{fieldMessage: messageJSON(t, m)}
	if unknown := unknownFields(m.ProtoReflect()); len(unknown) > 0 {
		out[fieldUnknown] = unknown
	}
	return out
}

// unpaged is a tree without the fields of fugue-hostd's paging (docs/ports.md, FUG-690), which the
// Go host has not, and without the words of an idle row, which only the Go host says (FUG-692). No
// case compares a tree with a closed session: the hosts differ there on purpose.
func unpaged(tree *vendorsv1.ListSessionTreeResponse) *vendorsv1.ListSessionTreeResponse {
	out, ok := proto.Clone(tree).(*vendorsv1.ListSessionTreeResponse)
	if !ok {
		return tree
	}
	out.Remaining, out.ShownFloor, out.RowsAbove, out.NewSessionBlocked = 0, "", 0, ""
	out.StartSessionId, out.StartAtWork = "", false
	for _, node := range out.GetOpen() {
		if row := node.GetSession(); row.GetRowState() == vendorsv1.SessionRowState_SESSION_ROW_STATE_READY {
			row.StatusLine, row.StatusDetail = "", ""
		}
	}
	return out
}

// refusal is the observation of an RPC that failed: its code, message and
// typed details.
func refusal(t *testing.T, err error) map[string]any {
	t.Helper()
	var failed *connect.Error
	if !errors.As(err, &failed) {
		t.Fatalf("not an RPC error: %v", err)
	}
	details := make([]any, 0, len(failed.Details()))
	for _, detail := range failed.Details() {
		value, derr := detail.Value()
		if derr != nil {
			t.Fatalf("decode the error detail %s: %v", detail.Type(), derr)
		}
		entry := answer(t, value)
		entry["type"] = detail.Type()
		details = append(details, entry)
	}
	return map[string]any{fieldCode: failed.Code().String(), fieldMessage: failed.Message(), fieldDetails: details}
}

func unmarshalInto(t *testing.T, raw []byte, into any) {
	t.Helper()
	if err := json.Unmarshal(raw, into); err != nil {
		t.Fatalf("decode %q: %v", raw, err)
	}
}
