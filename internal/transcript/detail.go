package transcript

// The detail of an opened row (FUG-547): the typed body a client draws when a row opens, and the host's wording
// around it. The rules that build it came from the renderer's tool-result registry and its tool-details
// component, so a client keeps none of them. Every text here is untrusted data: displayed, never acted on, and
// no URL in a body is ever fetched. Owner: transcript domain. Allowed callers: internal/app and application
// tests.

import (
	"strings"
	"time"
	"unicode/utf8"
)

// The caps of a detail (FUG-547). The renderer folds a block taller than LongBlockLines lines behind its own
// control, so the host sends ten blocks' worth: a preview is the first 400 lines or 32 KiB of a text, whichever
// ends first, and a full read is the first 1 MiB (the same bound as the stored content). Structured readers
// have their own bounds (detailguard.go) and the whole response has a backstop of MaxResponseBytes, far under
// the 32 MiB message cap of the link.
const (
	LongBlockLines = 40
	PreviewLines   = 10 * LongBlockLines
	PreviewBytes   = 32 << 10
	FullBytes      = 1 << 20
	// MaxEntries is the file references a listing or a search body carries.
	MaxEntries = 200
)

// The host's wording of a detail.
const (
	labelCopy         = "Copy"
	labelCopiedText   = "Copied"
	labelWrap         = "Wrap lines"
	labelShowFull     = "Show full output"
	labelInput        = "input"
	labelOutput       = "output"
	labelRowOne       = "1 row"
	notePrefixTooBig  = "This result is too large to show as a structured view. "
	commandPrefix     = "$ "
	labelLoading      = "Loading\u2026"
	labelLoadFailed   = "Could not load it."
	labelResult       = "result"
	titleShell        = "shell"
	labelCopyCSV      = "Copy CSV"
	labelCopiedCSV    = "Copied CSV"
	labelCopyJSON     = "Copy JSON"
	labelCopiedJSON   = "Copied JSON"
	labelTable        = "Table"
	labelRaw          = "Raw"
	labelError        = "Error"
	labelShowDetails  = "Show structured details"
	labelHideDetails  = "Hide structured details"
	labelDetails      = "Details"
	noteNoRows        = "No rows returned."
	noteLockedDetail  = "Locked. Unlock the vault to read this."
	toolJSONTitle     = "JSON"
	toolTableTitle    = "Table"
	toolMCPErrorTitle = "Error"
)

// DetailLabels is the wording of the controls of a body.
type DetailLabels struct{ Copy, Copied, Wrap string }

// DetailCut describes a shortened text. ShowFullLabel is empty when asking for the full text would show no more.
type DetailCut struct {
	OmittedBytes        uint64
	Note, ShowFullLabel string
}

// DetailText is a block of plain text under a header.
type DetailText struct{ Label, Text string }

// DiffBody is the files of an edit.
type DiffBody struct{ Files []DiffFile }

// TerminalBody is a command and its output with the escape sequences removed.
type TerminalBody struct {
	Command, Output, CommandPrefix string
	Spans                          []TerminalSpan
}

// DetailEntry is one file reference of a listing or a search; Line is 0 for none.
type DetailEntry struct {
	Path string
	Line int64
}

// EntriesBody is the file references of a search or a listing.
type EntriesBody struct {
	Entries []DetailEntry
	Total   int
	Note    string
}

// FetchedBody is a page the tool fetched. The URL is data only.
type FetchedBody struct{ URL, Output string }

// TableBody is a data table with its copies and wording.
type TableBody struct {
	Table
	CSV, JSON, Raw, Note, EmptyNote, RowsLabel, ColumnsNote, CopyNote string
	CopyCSV, CopiedCSV, CopyJSON, CopiedJSON, TableLabel, RawLabel    string
}

// JiraBody is the card of a Jira issue read. ReadLabel words when the result arrived ("Read 3 min ago"), made
// when the detail is; it is empty when the time is unknown.
type JiraBody struct {
	JiraCard
	ReadLabel string
}

// McpErrorBody is an error card with its wording.
type McpErrorBody struct {
	McpError
	Raw                                                          string
	ErrorLabel, ShowDetails, HideDetails, DetailsLabel, RawLabel string
}

// Detail is what a row shows when it opens. At most one body field is set; a locked detail has none.
type Detail struct {
	Locked     bool
	LockedNote string
	// Title is the heading of the card; Reason the first line of the output of a failed item.
	Title, Reason string
	Labels        DetailLabels
	Cut           *DetailCut
	// Input is the input block of a tool that has no verb of its own, shown above its result.
	Input *DetailText

	Diff     *DiffBody
	Terminal *TerminalBody
	Entries  *EntriesBody
	Report   *DetailText
	Fetched  *FetchedBody
	JSON     *DetailText
	Table    *TableBody
	Jira     *JiraBody
	McpError *McpErrorBody
	Text     *DetailText
}

// HasBody is true when a body is set.
func (d *Detail) HasBody() bool {
	return d.Diff != nil || d.Terminal != nil || d.Entries != nil || d.Report != nil || d.Fetched != nil ||
		d.JSON != nil || d.Table != nil || d.Jira != nil || d.McpError != nil || d.Text != nil
}

// LockedDetail is the answer while the vault is locked: no body and the host's reason.
func LockedDetail() Detail { return Detail{Locked: true, LockedNote: noteLockedDetail} }

// DetailSource is one stored item at its latest revision, redacted.
type DetailSource struct {
	// Item is the item as its row reads it: the metadata and the display view (cut like the rows' view).
	Item *RowItem
	// Vendor names the session's vendor process for the exit notice.
	Vendor string
	// Text is the full redacted text of the item (the tool output, the diff, the report, the notice text); the
	// view's Text is a cut of it. Input is the full redacted input of a tool call.
	Text, Input string
	// Full asks for the text up to FullBytes instead of the preview.
	Full bool
	// Now is the time of the response, for the wording of when a result arrived.
	Now time.Time
	// Redactor, when set, masks the strings the host decodes or normalises (a JSON-escaped secret is plain only
	// after decoding): at decode time, before any cut, and once more on those fields after it. Text that is a
	// raw piece of Text or Input is not run again: the caller redacts it before it is cut.
	Redactor Redactor
	// Budget replaces MaxResponseBytes when above zero.
	Budget int
}

type detailBuilder struct {
	src  *DetailSource
	item RowItem
	spec RowSpec
	// text is the sanitised full text and work its first FullBytes: structured readers parse the work text, so a
	// preview still reads a table or a JSON whose end lies past the preview.
	text, input, work string
	omitted           uint64
	tooBig            bool
	d                 Detail
}

// BuildDetail projects one item into its detail. It is false when the item does not open: the same verdict as
// RowSpec.Opens, because the row spec is computed here by the same rules from the same item.
func BuildDetail(src *DetailSource) (Detail, bool) {
	b := &detailBuilder{src: src, item: *src.Item}
	// A tool name and a title come from a vendor and need not be UTF-8.
	b.item.Meta.Tool, b.item.View.Title = cleanDetailText(b.item.Meta.Tool), cleanDetailText(b.item.View.Title)
	b.text = cleanDetailText(src.Text)
	// The input is cut before anything reads it, so a huge one costs no more than the cap.
	var cutInput int
	b.input, cutInput = cutText(cleanDetailText(src.Input), FullBytes, 0)
	b.omitted += uint64(max(cutInput, 0))
	b.item.View.Text = b.text
	b.spec = InspectRow(&b.item)
	b.spec.fillDetail(&b.item, src.Vendor)
	if !b.spec.Opens {
		return Detail{}, false
	}
	b.work, _ = cutText(b.text, FullBytes, 0)
	b.d.Labels = DetailLabels{Copy: labelCopy, Copied: labelCopiedText, Wrap: labelWrap}
	if b.item.Meta.Status == statusFailed {
		b.d.Reason = reasonLine(b.text)
	}
	b.build()
	if b.d.Size() > cmpOr(src.Budget, MaxResponseBytes) {
		b.degrade()
	}
	b.d.Title = cleanDetailText(b.d.Title)
	redactDetail(&b.d, src.Redactor)
	if b.omitted > 0 || b.tooBig {
		note := ""
		if b.omitted > 0 {
			note = "Showing the first part (" + formatCount(int(min(b.omitted, 1<<31))) + " bytes cut)."
		}
		if b.tooBig {
			note = strings.TrimSpace(notePrefixTooBig + note)
		}
		b.d.Cut = &DetailCut{OmittedBytes: b.omitted, Note: note}
		if !src.Full && b.omitted > 0 {
			b.d.Cut.ShowFullLabel = labelShowFull
		}
	}
	return b.d, b.d.HasBody()
}

// cleanDetailText makes a text safe for the wire: invalid UTF-8 becomes U+FFFD.
func cleanDetailText(text string) string {
	if utf8.ValidString(text) {
		return text
	}
	return strings.ToValidUTF8(text, "\uFFFD")
}

// cmpOr is value, or fallback when value is not above zero.
func cmpOr(value, fallback int) int {
	if value > 0 {
		return value
	}
	return fallback
}

// degrade is the backstop: a response over the budget becomes a cut text body, with the structured body gone.
func (b *detailBuilder) degrade() {
	b.d = Detail{Title: b.d.Title, Reason: b.d.Reason, Labels: b.d.Labels}
	shown, omitted := cutText(b.text, PreviewBytes, PreviewLines)
	b.omitted, b.tooBig = uint64(max(omitted, 0)), true
	b.d.Text = &DetailText{Label: labelOutput, Text: shown}
}

// cutText returns the first part of text within maxBytes and, when maxLines is above zero, maxLines lines, and
// the bytes it left out. A cut never splits a character.
func cutText(text string, maxBytes, maxLines int) (string, int) {
	end := len(text)
	if end > maxBytes {
		end = utf8Prefix(text, maxBytes)
	}
	if maxLines > 0 {
		offset := 0
		for range maxLines {
			next := strings.IndexByte(text[offset:end], '\n')
			if next < 0 {
				offset = end
				break
			}
			offset += next + 1
		}
		end = offset
	}
	if end >= len(text) {
		return text, 0
	}
	return strings.Clone(text[:end]), len(text) - end
}

// preview cuts a text to the cap of this request and counts what it left out.
func (b *detailBuilder) preview(text string) string {
	shown, omitted := cutText(text, b.byteCap(), b.lineCap())
	b.omitted += uint64(max(omitted, 0))
	return shown
}

func (b *detailBuilder) byteCap() int {
	if b.src.Full {
		return FullBytes
	}
	return PreviewBytes
}

func (b *detailBuilder) lineCap() int {
	if b.src.Full {
		return 0
	}
	return PreviewLines
}
