package appwin

import (
	"errors"
	"fmt"
	"image"
	"strconv"
	"strings"

	"gioui.org/layout"

	"github.com/syurodev/fugue/pkg/client"

	"github.com/syurodev/fugue/ui/internal/folderpicker"
	"github.com/syurodev/fugue/ui/internal/kit"
	"github.com/syurodev/fugue/ui/internal/theme"
)

// Attachments (FUG-121). The "+" button opens the desktop's file chooser; the
// chosen file is read off the window goroutine, held in memory as a tile above
// the text, and sent with the prompt. The host checks the type and size again
// and treats the bytes as untrusted data. A file the chosen vendor cannot take
// blocks Send with the reason.
const (
	attachTagPrefix = "attach:"
	attachDraftTag  = attachTagPrefix + "draft"
	// attachMaxBytes and client.AttachmentMaxCount mirror the host's limits (vendor-runtime
	// §9.1), so the UI reports early what the host would refuse.

	labelAttach = "Attach files"
	mediaPDF    = "application/pdf"
	mediaPNG    = "image/png"
	megabyte    = 1 << 20
)

// uiAttachment is one picked file held in memory.
type uiAttachment struct {
	name      string
	mediaType string
	data      []byte
}

// attachSet is one composer input's attachments and the tile row that shows
// them.
type attachSet struct {
	items []uiAttachment
	tiles []*kit.ComposerChipState
	row   *kit.ComposerChipRowState
	plus  *kit.IconButtonState
	// err is the last pick or read failure, shown under the input.
	err string
}

func newAttachSet() *attachSet {
	return &attachSet{row: kit.NewComposerChipRowState(), plus: kit.NewIconButtonState()}
}

func (a *attachSet) add(item uiAttachment) {
	if len(a.items) >= client.AttachmentMaxCount {
		a.err = "At most " + strconv.Itoa(client.AttachmentMaxCount) + " attachments."
		return
	}
	a.items = append(a.items, item)
	a.tiles = append(a.tiles, kit.NewComposerChipState())
	a.err = ""
}

func (a *attachSet) remove(i int) {
	if i < 0 || i >= len(a.items) {
		return
	}
	a.items = append(a.items[:i], a.items[i+1:]...)
	a.tiles = append(a.tiles[:i], a.tiles[i+1:]...)
}

// restore puts back the attachments of a refused first send, so the user keeps
// them with the text.
func (a *attachSet) restore(sent []client.Attachment) {
	for i := range sent {
		a.add(uiAttachment{name: sent[i].Name, mediaType: sent[i].MediaType, data: sent[i].Data})
	}
}

func (a *attachSet) clear() {
	a.items, a.tiles, a.err = nil, nil, ""
}

// wire returns the attachments as the client sends them.
func (a *attachSet) wire() []client.Attachment {
	out := make([]client.Attachment, 0, len(a.items))
	for i := range a.items {
		out = append(out, client.Attachment{Name: a.items[i].name, MediaType: a.items[i].mediaType, Data: a.items[i].data})
	}
	return out
}

// attachBlockReason says why the attachments cannot be sent to the vendor, or
// is empty. Capabilities not yet probed block nothing: the host refuses then.
func (c *composer) attachBlockReason(vendor string, items []uiAttachment) string {
	total := 0
	for i := range items {
		total += len(items[i].data)
	}
	if total > client.AttachmentMaxTotalBytes {
		return "The attachments total " + formatAttachSize(total) + ", over the 25 MB limit: remove one to send."
	}
	if !c.knowsVendor(vendor) {
		return ""
	}
	caps := c.caps[vendor]
	name := vendorDisplayName(vendor)
	for i := range items {
		switch mt := items[i].mediaType; {
		case strings.HasPrefix(mt, "image/") && !caps.ImageInput:
			return name + " does not accept images: remove " + items[i].name + " to send."
		case mt == mediaPDF && !caps.FileInput:
			return name + " does not accept PDF files: remove " + items[i].name + " to send."
		}
	}
	return ""
}

// attachSetFor resolves the input an attachment read belongs to.
func (c *composer) attachSetFor(tag string) *attachSet {
	if tag == attachDraftTag {
		return c.draft.attach
	}
	if st, ok := c.states[strings.TrimPrefix(tag, attachTagPrefix)]; ok {
		return st.attach
	}
	return nil
}

// applyAttachResult folds a finished attachment read into its input.
func (c *composer) applyAttachResult(res *fileResult) {
	set := c.attachSetFor(res.Tag)
	if set == nil {
		return
	}
	if res.Err != nil {
		set.err = attachErrorMessage(res.Err)
		return
	}
	set.add(uiAttachment{name: res.Attachment.Name, mediaType: res.Attachment.MediaType, data: res.Attachment.Data})
}

// attachErrorMessage words a failed attachment for the user, without the path
// the read failed on.
func attachErrorMessage(err error) string {
	switch {
	case errors.Is(err, client.ErrAttachmentTooLarge):
		return "That file is over the 20 MB attachment limit."
	case errors.Is(err, client.ErrAttachmentType):
		return "Only images, PDFs and text files can be attached."
	case errors.Is(err, client.ErrAttachmentNotFile):
		return "Choose a file, not a folder."
	}
	return "The file could not be read."
}

// attachPicked handles a finished file chooser: the read goes to the worker.
func (s *screens) attachPicked(res folderpicker.Result) {
	set := s.composer.attachSetFor(res.Tag)
	if set == nil || res.Cancelled {
		return
	}
	if res.Err != nil {
		set.err = "The file chooser could not open."
		return
	}
	if res.Path == "" || s.viewerWorker == nil {
		return
	}
	s.viewerWorker.Do(fileRequest{Op: fileOpAttach, Path: res.Path, Tag: res.Tag})
}

func formatAttachSize(n int) string {
	if n >= megabyte {
		return fmt.Sprintf("%.1f MB", float64(n)/megabyte)
	}
	return strconv.Itoa(max(n/1024, 1)) + " KB"
}

// attachRowHeight is the tile row's height, zero when there is nothing
// attached; the gap to the input below it belongs to the row.
func attachRowHeight(gtx *layout.Context, set *attachSet) int {
	if len(set.items) == 0 {
		return 0
	}
	return max(gtx.Dp(theme.ControlXS), gtx.Dp(theme.HitMin)) + gtx.Dp(theme.SpaceSM)
}

// layoutAttachRow draws the attachment tiles above the text, each with a ×
// that removes it. A tile for a file the vendor cannot take says so.
func (c *composer) layoutAttachRow(env *kit.Env, gtx *layout.Context, sc *screens, set *attachSet, vendor string) layout.Dimensions {
	h := attachRowHeight(gtx, set)
	if h == 0 {
		return layout.Dimensions{Size: image.Pt(gtx.Constraints.Max.X, 0)}
	}
	blocked := c.attachBlockReason(vendor, set.items) != ""
	items := make([]kit.ComposerChipItem, 0, len(set.items))
	for i := range set.items {
		it := &set.items[i]
		suffix := "· " + formatAttachSize(len(it.data))
		if blocked && c.attachBlockReason(vendor, set.items[i:i+1]) != "" {
			suffix = "· not supported"
		}
		items = append(items, kit.ComposerChipItem{
			State: set.tiles[i], Shrink: i == 0,
			Props: kit.ComposerChipProps{
				Icon: kit.IconFileText, Label: it.name, Suffix: suffix, TrailingIcon: kit.IconClose,
				Tooltip: "Remove " + it.name, AccessibleLabel: "Remove " + it.name,
			},
		})
	}
	res, err := set.row.Layout(env, gtx, &kit.ComposerChipRowProps{Items: items, FadeTo: env.Th.Chrome().SurfaceBase})
	if err != nil {
		sc.fail(err)
	}
	if res.Clicked >= 0 {
		set.remove(res.Clicked)
	}
	return layout.Dimensions{Size: image.Pt(gtx.Constraints.Max.X, h)}
}

// layoutAttachButton draws the "+" at the start of the chip row and opens the
// chooser on a click.
func (c *composer) layoutAttachButton(env *kit.Env, gtx *layout.Context, sc *screens, set *attachSet, tag string, disabled bool) layout.Dimensions {
	props := attachButtonProps(disabled)
	clicked, err := set.plus.Layout(env, gtx, props)
	if err != nil {
		sc.fail(err)
	}
	if clicked && sc.folderPicker != nil {
		sc.folderPicker.PickAnyFile(tag)
	}
	return set.plus.Measure(env, gtx, props)
}

func attachButtonProps(disabled bool) *kit.IconButtonProps {
	return &kit.IconButtonProps{
		Icon: kit.IconPlus, Label: labelAttach, Variant: kit.IconButtonSecondary,
		Size: kit.SizeXS, Round: true, Disabled: disabled,
	}
}
