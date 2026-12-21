package app

// The detail of an opened transcript row (FUG-547): one stored item at its latest revision, redacted at the
// host, projected into the typed body a client draws. The rules live in internal/transcript; this file reads the
// store, applies the lock and redaction rules of TranscriptItem and hands over the full text. Owner: application
// layer. Allowed callers: hostapi and application tests.

import (
	"context"
	"errors"
	"fmt"
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// Aliases of the detail types, so hostapi maps them without importing the domain package.
type (
	// TranscriptDetailBody is the projection of one opened row.
	TranscriptDetailBody = transcript.Detail
	// TranscriptDiffFile is one file of an edit.
	TranscriptDiffFile = transcript.DiffFile
)

// TranscriptItemDetailResult is TranscriptItemDetail's answer: the item's identity and its detail.
type TranscriptItemDetailResult struct {
	ID       string
	Revision uint64
	Detail   transcript.Detail
}

// TranscriptItemDetail returns what the row of one item shows when it opens. While the vault is locked or its
// state is unknown the detail has no body and says why. A thought the vendor redacted and an item whose row does
// not open answer transcript.item_not_openable.
func (t *Transcripts) TranscriptItemDetail(ctx context.Context, session, id string, full bool) (TranscriptItemDetailResult, error) {
	snapshot, err := t.deps.Store.Snapshot(ctx, session)
	if err != nil {
		return TranscriptItemDetailResult{}, transcriptSessionError(err)
	}
	stored, err := t.deps.Store.StoredItemMeta(ctx, session, id)
	if err != nil {
		if errors.Is(err, vendorstore.ErrItemNotFound) {
			return TranscriptItemDetailResult{}, errcode.New(errcode.TranscriptItemNotFound, "the transcript item does not exist in this session")
		}
		return TranscriptItemDetailResult{}, fmt.Errorf("read the transcript item: %w", err)
	}
	locked := !t.unlocked()
	entry, err := entryFromStored(&stored, locked)
	if err != nil {
		return TranscriptItemDetailResult{}, err
	}
	result := TranscriptItemDetailResult{ID: entry.ID, Revision: entry.Revision}
	if locked {
		result.Detail = transcript.LockedDetail()
		return result, nil
	}
	if stored.PayloadID == "" || hidesText(entry.Kind, &stored.Metadata) {
		return TranscriptItemDetailResult{}, notOpenable()
	}
	data, err := t.deps.Store.OpenPayload(ctx, session, stored.PayloadID)
	if err != nil {
		return TranscriptItemDetailResult{}, fmt.Errorf("open the transcript content: %w", err)
	}
	content, err := decodeContent(entry.Kind, data)
	if err != nil {
		return TranscriptItemDetailResult{}, err
	}
	// The row's own view is built from the unredacted content, like TranscriptItem's: the view redacts the full
	// fields before it shortens them. The detail text is the same redaction without the shortening.
	entry.View = buildItemView(content, entry.Kind, t.redactor)
	item := rowItemOf(&entry)
	text, input := detailFields(redactContent(content, t.redactor))
	detail, ok := transcript.BuildDetail(&transcript.DetailSource{
		Item: &item, Vendor: snapshot.Vendor, Text: text, Input: input, Full: full, Now: t.deps.Clock.Now(), Redactor: t.redactor,
	})
	if !ok {
		return TranscriptItemDetailResult{}, notOpenable()
	}
	result.Detail = detail
	return result, nil
}

func notOpenable() error {
	return errcode.New(errcode.TranscriptItemNotOpenable, "the transcript item has no detail to open")
}

// TranscriptItemDetailFor applies the Host API principal check before reading.
func (t *Transcripts) TranscriptItemDetailFor(ctx context.Context, principal, session, id string, full bool) (TranscriptItemDetailResult, error) {
	if !IsLocalPrincipal(principal) {
		return TranscriptItemDetailResult{}, errcode.New(errcode.PermissionDenied, "only local principals may read transcripts")
	}
	return t.TranscriptItemDetail(ctx, session, id, full)
}

// detailFields are the full text and the full input of redacted content, shaped like the display view's text
// (tabs as spaces) so the row's verdict on whether it opens is the detail's.
func detailFields(content transcript.Content) (text, input string) {
	switch v := content.(type) {
	case transcript.ToolCallContent:
		return untab(v.Output), v.Input
	case transcript.FileChangeContent:
		return untab(v.Diff), ""
	case transcript.SubagentContent:
		return untab(v.Result), ""
	case transcript.NoticeContent:
		return untab(v.Text), ""
	case transcript.CommandContent:
		return untab(strings.TrimSpace(v.Name + " " + strings.Join(v.Args, " "))), ""
	case transcript.PlanContent:
		return untab(strings.Join(v.Steps, "\n")), ""
	}
	fields, _ := contentStrings(content)
	if field := largest(fields); field != nil {
		return untab(*field), ""
	}
	return "", ""
}

func untab(text string) string { return strings.ReplaceAll(text, "\t", "    ") }

// Aliases of the detail's bodies, for hostapi's mapping.
type (
	// TranscriptDetailText is a block of plain text under a header.
	TranscriptDetailText = transcript.DetailText
	// TranscriptTableBody is a data table with its copies and wording.
	TranscriptTableBody = transcript.TableBody
	// TranscriptMcpErrorBody is an error card with its wording.
	TranscriptMcpErrorBody = transcript.McpErrorBody
)

type (
	// TranscriptDiffBody is the files of an edit.
	TranscriptDiffBody = transcript.DiffBody
	// TranscriptTerminalBody is a command and its output.
	TranscriptTerminalBody = transcript.TerminalBody
	// TranscriptEntriesBody is the file references of a search or a listing.
	TranscriptEntriesBody = transcript.EntriesBody
	// TranscriptDiffLineKind is how a diff line changed the file.
	TranscriptDiffLineKind = transcript.DiffLineKind
	// TranscriptCellKind is the JSON type of a table cell.
	TranscriptCellKind = transcript.CellKind
)

// The kinds of a diff line and of a table cell.
const (
	TranscriptDiffContext = transcript.DiffContext
	TranscriptDiffAdd     = transcript.DiffAdd
	TranscriptDiffDel     = transcript.DiffDel
	TranscriptCellNull    = transcript.CellNull
	TranscriptCellBool    = transcript.CellBool
	TranscriptCellNumber  = transcript.CellNumber
	TranscriptCellString  = transcript.CellString
	TranscriptCellJSON    = transcript.CellJSON
)

type (
	// TranscriptDiffHunk is one hunk of a diff file.
	TranscriptDiffHunk = transcript.DiffHunk
	// TranscriptDiffLine is one line of a hunk.
	TranscriptDiffLine = transcript.DiffLine
	// TranscriptTerminalSpan styles a range of terminal output.
	TranscriptTerminalSpan = transcript.TerminalSpan
	// TranscriptDetailEntry is one file reference of a listing or a search.
	TranscriptDetailEntry = transcript.DetailEntry
	// TranscriptFetchedBody is a page the tool fetched.
	TranscriptFetchedBody = transcript.FetchedBody
	// TranscriptJiraBody is the card of a Jira issue read.
	TranscriptJiraBody = transcript.JiraBody
	// TranscriptJiraCard is the fields of a Jira issue.
	TranscriptJiraCard = transcript.JiraCard
	// TranscriptMcpError is the error a failed tool result carries.
	TranscriptMcpError = transcript.McpError
	// TranscriptDetailCut describes a shortened text.
	TranscriptDetailCut = transcript.DetailCut
	// TranscriptTable is a normalised dataset.
	TranscriptTable = transcript.Table
	// TranscriptTableCell is one cell of a table.
	TranscriptTableCell = transcript.TableCell
)
