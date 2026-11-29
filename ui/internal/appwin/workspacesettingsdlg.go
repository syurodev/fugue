package appwin

import (
	"errors"
	"image"
	"strings"

	"gioui.org/layout"

	"github.com/syurodev/fugue/pkg/client"

	"github.com/syurodev/fugue/ui/internal/kit"
	"github.com/syurodev/fugue/ui/internal/theme"
	"github.com/syurodev/fugue/ui/internal/workspace"
)

// The workspace settings dialog (FUG-120): the manage menu's "Workspace
// settings…" opens the workspace's name and every current root as the
// source-folder list's rows. Save runs one chain — the name first, then the
// removes, then the updates, then the adds, rows in list order within each
// group — each step a compare-and-swap on the hash the step before returned,
// starting at the detail's hash. The name rides the workspace's raw config:
// the mutator reads it, patches only the name line, and posts it through the
// same compare-and-swap path the settings screen uses, so no other field is
// rewritten and the name is never a policy change. ✕ on an existing root
// asks an inline danger confirmation first — the kit refuses a dialog on a
// dialog (§6.17) — and the confirmation only marks the row removed: Save
// alone applies it. A new row is removed without asking.

// setStepKind names one save step's kind.
type setStepKind uint8

// The save steps' kinds, in the order the chain runs them.
const (
	stepName setStepKind = iota
	stepRemove
	stepUpdate
	stepAdd
)

// setStep is one save step: a kind and the row it acts on, -1 for the name.
type setStep struct {
	kind setStepKind
	row  int
}

// settingsDialog is the dialog's long-lived state. It changes only on the
// window goroutine.
type settingsDialog struct {
	dialog       *kit.DialogState
	cancel, save *kit.ButtonState
	reloadBtn    *kit.ButtonState
	name         *kit.TextFieldState
	folders      sourceFolders
	// wsID names the workspace; origName and hash are the name and the
	// compare-and-swap the dialog opened on. The chain runs the plan one
	// step at a time, each against the hash the step before returned; idx
	// is the step that comes next — the failing one on a partway failure.
	wsID, origName, hash string
	plan                 []setStep
	chain                struct {
		on   bool
		hash string
		idx  int
	}
	// nameErr is the name step's failure, shown under the field; topErr is a
	// stale compare-and-swap, shown at the top with Reload, which refills
	// the dialog from the current detail once its read lands.
	nameErr, topErr string
	reloadPending   bool
	busy            bool
}

func newSettingsDialog() settingsDialog {
	return settingsDialog{
		dialog:    kit.NewDialogState(),
		cancel:    kit.NewButtonState(),
		save:      kit.NewButtonState(),
		reloadBtn: kit.NewButtonState(),
		name:      kit.NewTextFieldState(),
		folders:   newSourceFolders(),
	}
}

// openFor opens the dialog on a workspace's detail; the caller checks the
// detail first, because the chain starts at its hash.
func (d *settingsDialog) openFor(sc *screens, ws *workspace.Detail) {
	d.wsID = ws.ID
	d.folders.onRemove = func(i int) { d.beginRemove(i) }
	d.folders.rowExtra = func(env *kit.Env, s *folderStack, i int, row *sourceRow) {
		d.rowExtra(env, s, i, row)
	}
	d.folders.setPicker(sc.folderPicker)
	d.refill(ws)
	d.dialog.Open()
}

// refill resets the dialog to a detail: the name and hash it carries, and
// one row per root. Reload uses it after a stale compare-and-swap.
func (d *settingsDialog) refill(det *workspace.Detail) {
	d.origName, d.hash = det.Name, det.ConfigHash
	d.name.SetText(det.Name)
	d.plan = nil
	d.chain.on = false
	d.chain.hash, d.chain.idx = "", 0
	d.nameErr, d.topErr, d.reloadPending = "", "", false
	d.busy = false
	d.folders.seed(det.Roots)
}

// beginRemove is the ✕ step: an existing root's row asks the inline
// confirmation first, a new row goes at once (FUG-120).
func (d *settingsDialog) beginRemove(i int) {
	if i < 0 || i >= len(d.folders.rows) {
		return
	}
	row := d.folders.rows[i]
	if row.origin == nil {
		d.rowRemoved(i)
		return
	}
	if row.removed {
		return
	}
	if row.confirmRm == nil {
		row.confirmRm, row.keep, row.undo = kit.NewButtonState(), kit.NewButtonState(), kit.NewButtonState()
	}
	row.confirming = true
}

// confirmRemove applies the confirmation: the row is marked removed and the
// removal rides Save.
func (d *settingsDialog) confirmRemove(i int) {
	d.folders.markRemoved(i)
}

// cancelRemove closes a row's confirmation, leaving the row as it was.
func (d *settingsDialog) cancelRemove(i int) {
	if i < 0 || i >= len(d.folders.rows) {
		return
	}
	d.folders.rows[i].confirming = false
}

// undoRemoved restores a row whose removal was confirmed but not saved.
func (d *settingsDialog) undoRemoved(i int) {
	d.folders.undoRemoved(i)
}

// rowRemoved drops a new row from the list and keeps the waiting chain
// pointing at the step that took the removed one's place (FUG-115).
func (d *settingsDialog) rowRemoved(i int) {
	d.folders.remove(i)
	if !d.chain.on {
		return
	}
	kept := make([]setStep, 0, len(d.plan))
	next := 0
	for si, st := range d.plan {
		if st.row == i {
			continue
		}
		if st.row > i {
			st.row--
		}
		if si < d.chain.idx {
			next++
		}
		kept = append(kept, st)
	}
	d.plan, d.chain.idx = kept, next
}

// changed reports unsaved input: a changed name, a confirmed removal, an
// edited root, or a new row. It arms Save and makes Escape ask.
func (d *settingsDialog) changed() bool {
	if strings.TrimSpace(d.name.Text()) != d.origName {
		return true
	}
	for _, row := range d.folders.rows {
		if row.origin == nil || row.removed {
			return true
		}
		if strings.TrimSpace(row.name.Text()) != row.origin.Name || row.accessSel != row.origin.Access {
			return true
		}
	}
	return false
}

// buildPlan reads the save sequence off the rows: the name, then the
// removes, then the updates, then the adds, rows in list order within each
// group (FUG-120).
func (d *settingsDialog) buildPlan() []setStep {
	var plan []setStep
	if strings.TrimSpace(d.name.Text()) != d.origName {
		plan = append(plan, setStep{kind: stepName, row: -1})
	}
	for i, row := range d.folders.rows {
		if row.origin != nil && row.removed {
			plan = append(plan, setStep{kind: stepRemove, row: i})
		}
	}
	for i, row := range d.folders.rows {
		if row.origin == nil || row.removed {
			continue
		}
		if strings.TrimSpace(row.name.Text()) != row.origin.Name || row.accessSel != row.origin.Access {
			plan = append(plan, setStep{kind: stepUpdate, row: i})
		}
	}
	for i, row := range d.folders.rows {
		if row.origin == nil {
			plan = append(plan, setStep{kind: stepAdd, row: i})
		}
	}
	return plan
}

// submit starts or resumes the chain: a fresh submit builds the plan and
// posts its first step, a retry after a partway failure posts the failing
// step alone.
func (d *settingsDialog) submit(sc *screens) {
	if d.busy {
		return
	}
	if d.chain.on {
		if d.chain.idx >= len(d.plan) {
			d.chain.on = false
			d.dialog.Close()
			return
		}
		d.postStep(sc)
		return
	}
	if strings.TrimSpace(d.hash) == "" {
		d.topErr = errDialogNeedsDetail.Error()
		return
	}
	if name := strings.TrimSpace(d.name.Text()); name != d.origName && name == "" {
		d.name.MarkSubmitted()
		return
	}
	d.plan = d.buildPlan()
	if len(d.plan) == 0 {
		return
	}
	d.nameErr, d.topErr = "", ""
	d.chain.on, d.chain.hash, d.chain.idx = true, d.hash, 0
	d.postStep(sc)
}

// postStep posts the plan's next step against the hash the step before
// returned.
func (d *settingsDialog) postStep(sc *screens) {
	st := d.plan[d.chain.idx]
	mut := workspace.Mutation{WorkspaceID: d.wsID, ExpectedHash: d.chain.hash}
	switch st.kind {
	case stepName:
		mut.Kind = workspace.MutRename
		mut.Name = strings.TrimSpace(d.name.Text())
	case stepRemove:
		mut.Kind = workspace.MutRemoveRoot
		mut.Name = d.folders.rows[st.row].origin.Name
	case stepUpdate:
		row := d.folders.rows[st.row]
		mut.Kind = workspace.MutUpdateRoot
		mut.Name, mut.NewName = row.origin.Name, strings.TrimSpace(row.name.Text())
		mut.Path, mut.Access = row.origin.Path, row.accessSel
	case stepAdd:
		row := d.folders.rows[st.row]
		mut.Kind = workspace.MutAddRoot
		mut.Name, mut.Path, mut.Access = strings.TrimSpace(row.name.Text()), row.path, row.accessSel
	}
	sc.wsMut.Do(&mut)
	d.busy = true
}

// applied folds one chain step in: a stale compare-and-swap goes to the top
// with Reload, because no later step can succeed against the old hash; any
// other failure stays on the row it belongs to (or under the name field) and
// a retry resumes there; the last success closes the dialog.
func (d *settingsDialog) applied(sc *screens, res *workspace.MutResult) {
	d.busy = false
	if res.Err != nil {
		if errors.Is(res.Err, client.ErrWorkspaceConfigChanged) {
			d.topErr = hostErrorMessage(res.Err)
			return
		}
		if st := d.plan[d.chain.idx]; st.kind == stepName {
			d.nameErr = hostErrorMessage(res.Err)
		} else {
			d.folders.rows[st.row].err = hostErrorMessage(res.Err)
		}
		return
	}
	if st := d.plan[d.chain.idx]; st.kind != stepName {
		d.folders.rows[st.row].err = ""
	} else {
		d.nameErr = ""
	}
	d.chain.hash = res.NewHash
	d.chain.idx++
	if d.chain.idx >= len(d.plan) {
		d.chain.on = false
		d.dialog.Close()
		return
	}
	d.postStep(sc)
}

// reload refills the dialog from the current detail. The read arms on its
// own after the detail-affecting event that dropped it, so a click before it
// lands reports that the dialog waits and keeps the error showing.
func (d *settingsDialog) reload(sc *screens) bool {
	det, ok := sc.workspaces.DetailFor(d.wsID)
	if !ok {
		d.reloadPending = true
		return false
	}
	d.refill(&det)
	return true
}

func (d *settingsDialog) layout(env *kit.Env, gtx *layout.Context, sc *screens) {
	if !d.dialog.IsOpen() {
		return
	}
	if d.reloadPending {
		if det, ok := sc.workspaces.DetailFor(d.wsID); ok {
			d.refill(&det)
		}
	}
	res, err := d.dialog.Layout(env, gtx, &kit.DialogProps{
		Variant:         kit.DialogForm,
		Title:           "Workspace settings",
		Description:     "Name the workspace and choose the folders it can use.",
		Cancel:          d.cancel,
		Primary:         d.save,
		PrimaryLabel:    "Save",
		PrimaryVariant:  kit.Primary,
		PrimaryDisabled: !d.changed(),
		Dirty:           d.changed() || d.busy,
		Busy:            d.busy,
		Body: func(gtx *layout.Context, bands *kit.DialogBands) image.Point {
			return d.body(env, gtx, bands, sc)
		},
	})
	if err != nil {
		sc.fail(err)
	}
	if res.Cancelled {
		// Cancelling a chain mid-flight stops its results folding into this
		// closed dialog afterwards.
		d.chain.on = false
	}
	if res.Submitted {
		d.submit(sc)
	}
}

// body draws the dialog: the stale-hash error with Reload, the name field
// with its failure, and the source-folder list of the workspace's roots.
func (d *settingsDialog) body(env *kit.Env, gtx *layout.Context, bands *kit.DialogBands, sc *screens) image.Point {
	body := newWSBody(env, gtx, bands, sc.fail)
	if d.topErr != "" {
		body.field(nil, func(gtx *layout.Context) (layout.Dimensions, error) {
			return d.layoutTopError(env, gtx, sc)
		})
	}
	body.field(d.name.Tag(), func(gtx *layout.Context) (layout.Dimensions, error) {
		props := &kit.TextFieldProps{
			Label:       "Workspace name",
			Placeholder: "for example fsap",
			Helper:      "How the workspace is named in the sidebar.",
			Error:       "Name the workspace",
			Icon:        kit.IconFolder,
		}
		ev, ferr := d.name.Layout(env, gtx, props)
		if ferr == nil && ev.Submitted {
			d.dialog.Submit()
		}
		return d.name.Measure(env, gtx, props), ferr
	})
	if d.nameErr != "" {
		body.label(d.nameErr, env.Th.Status().Danger)
	}
	d.folders.layout(env, body)
	return body.size()
}

// layoutTopError draws the stale-hash answer with the Reload action under
// it; a click refills the dialog from the current detail.
func (d *settingsDialog) layoutTopError(env *kit.Env, gtx *layout.Context, sc *screens) (layout.Dimensions, error) {
	w := gtx.Constraints.Max.X
	gap := gtx.Dp(theme.SpaceXS)
	msg := kit.Paragraph(env, gtx, theme.TypeSmall(), env.Th.Status().Danger, d.topErr)
	props := kit.ButtonProps{Text: "Reload", Icon: kit.IconRestart, Variant: kit.Link, Size: kit.SizeSM}
	var err error
	env.Offset(gtx, image.Pt(0, msg.Size.Y+gap), func(gtx *layout.Context) {
		local := *gtx
		local.Constraints.Min.X, local.Constraints.Max.X = 0, w
		clicked, lerr := d.reloadBtn.Layout(env, &local, props)
		keepDrawErr(&err, lerr)
		if clicked {
			d.reload(sc)
		}
	})
	dims := d.reloadBtn.Measure(env, gtx, props)
	return layout.Dimensions{Size: image.Pt(w, msg.Size.Y + gap + dims.Size.Y)}, err
}

// rowExtra draws the settings dialog's block under a row: the removal
// confirmation, or the removed marker with Undo while the chain waits.
func (d *settingsDialog) rowExtra(env *kit.Env, s *folderStack, i int, row *sourceRow) {
	if row.confirming {
		s.line(func(y0, y1 int) {
			s.body.bands.Focusable(row.confirmRm.Tag(), y0, y1)
			s.body.bands.Focusable(row.keep.Tag(), y0, y1)
		}, func(gtx *layout.Context) (layout.Dimensions, error) {
			return d.layoutConfirmRemove(env, gtx, i, row)
		})
		return
	}
	s.line(func(y0, y1 int) {
		s.body.bands.Focusable(row.undo.Tag(), y0, y1)
	}, func(gtx *layout.Context) (layout.Dimensions, error) {
		return d.layoutRemovedRow(env, gtx, i, row)
	})
}

// layoutConfirmRemove draws the inline removal confirmation: what removal
// does to the root's sessions, history and grants (workspace §4.1–§4.2),
// with Remove and Keep on one line under it.
func (d *settingsDialog) layoutConfirmRemove(env *kit.Env, gtx *layout.Context, i int, row *sourceRow) (layout.Dimensions, error) {
	w := gtx.Constraints.Max.X
	gap := gtx.Dp(theme.SpaceXS)
	msg := kit.Paragraph(env, gtx, theme.TypeSmall(), env.Th.Status().Danger,
		"Remove "+row.origin.Name+"? Sessions stop reaching the folder at their next step and its grants are dropped. Its session and task history stays.")
	rmProps := kit.ButtonProps{Text: "Remove", Variant: kit.Danger, Size: kit.SizeSM}
	keepProps := kit.ButtonProps{Text: "Keep", Variant: kit.Secondary, Size: kit.SizeSM}
	rmDims := row.confirmRm.Measure(env, gtx, rmProps)
	keepDims := row.keep.Measure(env, gtx, keepProps)
	btnY := msg.Size.Y + gap
	var err error
	env.Offset(gtx, image.Pt(0, btnY), func(gtx *layout.Context) {
		local := *gtx
		clicked, rerr := row.confirmRm.Layout(env, &local, rmProps)
		keepDrawErr(&err, rerr)
		if clicked {
			d.confirmRemove(i)
		}
	})
	env.Offset(gtx, image.Pt(rmDims.Size.X+gap, btnY), func(gtx *layout.Context) {
		local := *gtx
		clicked, kerr := row.keep.Layout(env, &local, keepProps)
		keepDrawErr(&err, kerr)
		if clicked {
			d.cancelRemove(i)
		}
	})
	return layout.Dimensions{Size: image.Pt(w, btnY + max(rmDims.Size.Y, keepDims.Size.Y))}, err
}

// layoutRemovedRow draws the removed marker with Undo; the link hides while
// the save chain waits, because its plan already carries the removal.
func (d *settingsDialog) layoutRemovedRow(env *kit.Env, gtx *layout.Context, i int, row *sourceRow) (layout.Dimensions, error) {
	w := gtx.Constraints.Max.X
	gap := gtx.Dp(theme.SpaceXS)
	msg := kit.Paragraph(env, gtx, theme.TypeSmall(), env.Th.Status().Danger,
		"Removed — Fugue applies it when you save.")
	var err error
	h := msg.Size.Y
	if !d.chain.on {
		props := kit.ButtonProps{Text: "Undo", Icon: kit.IconRestart, Variant: kit.Link, Size: kit.SizeSM}
		env.Offset(gtx, image.Pt(0, msg.Size.Y+gap), func(gtx *layout.Context) {
			local := *gtx
			local.Constraints.Min.X, local.Constraints.Max.X = 0, w
			clicked, uerr := row.undo.Layout(env, &local, props)
			keepDrawErr(&err, uerr)
			if clicked {
				d.undoRemoved(i)
			}
		})
		dims := row.undo.Measure(env, gtx, props)
		h = msg.Size.Y + gap + dims.Size.Y
	}
	return layout.Dimensions{Size: image.Pt(w, h)}, err
}
