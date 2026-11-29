package appwin

import (
	"fmt"
	"image"
	"strings"

	"gioui.org/layout"

	"github.com/syurodev/fugue/pkg/client"

	"github.com/syurodev/fugue/ui/internal/kit"
	"github.com/syurodev/fugue/ui/internal/memory"
	"github.com/syurodev/fugue/ui/internal/theme"
)

func (v *memoryView) setSelectedForTest(e *client.MemoryEntry) {
	v.selected = e
	v.mode = memModeDetail
}

func (v *memoryView) openEntry(sc *screens, id string) {
	for i := range v.entries {
		if v.entries[i].ID == id {
			cp := v.entries[i]
			v.selected = &cp
			break
		}
	}
	v.mode = memModeDetail
	v.detailErr = ""
	v.history = nil
	v.requestEntryDetail(sc, id)
}

func (v *memoryView) requestEntryDetail(sc *screens, id string) {
	if sc.memoryWorker == nil || v.wsID == "" || id == "" {
		return
	}
	v.detailLoading = true
	sc.memoryWorker.Do(&memory.Request{Kind: memory.OpGetEntry, WorkspaceID: v.wsID, EntryID: id})
	sc.memoryWorker.Do(&memory.Request{Kind: memory.OpGetEntryHistory, WorkspaceID: v.wsID, EntryID: id})
}

func (v *memoryView) startCreate() {
	v.creating = true
	v.selected = nil
	v.editKind = client.MemoryKindFact
	v.editLabel.SetText("")
	v.editSummary.SetText("")
	v.editKeywords.SetText("")
	v.editBody.SetText("")
	v.detailErr = ""
	v.mode = memModeEdit
}

func (v *memoryView) startEdit() {
	if v.selected == nil {
		return
	}
	v.creating = false
	v.editKind = v.selected.Kind
	if v.editKind == "" {
		v.editKind = client.MemoryKindFact
	}
	v.editLabel.SetText(v.selected.Label)
	v.editSummary.SetText(v.selected.Summary)
	v.editKeywords.SetText(strings.Join(v.selected.Keywords, ", "))
	v.editBody.SetText(v.selected.Body)
	v.detailErr = ""
	v.mode = memModeEdit
}

func (v *memoryView) saveEdit(sc *screens) {
	if sc.memoryWorker == nil || v.detailBusy {
		return
	}
	v.detailBusy = true
	v.detailErr = ""
	var kw []string
	for _, raw := range strings.Split(v.editKeywords.Text(), ",") {
		if s := strings.TrimSpace(raw); s != "" {
			kw = append(kw, s)
		}
	}
	in := client.WriteMemoryInput{
		WorkspaceID: v.wsID,
		Op:          client.MemoryOpAdd,
		Kind:        v.editKind,
		Label:       strings.TrimSpace(v.editLabel.Text()),
		Summary:     strings.TrimSpace(v.editSummary.Text()),
		Body:        v.editBody.Text(),
		Keywords:    kw,
	}
	if !v.creating && v.selected != nil {
		in.Op = client.MemoryOpUpdate
		in.ID = v.selected.ID
		in.ExpectedRevision = v.selected.Revision
		anchors := make([]client.MemoryAnchorInput, 0, len(v.selected.Anchors))
		for _, a := range v.selected.Anchors {
			anchors = append(anchors, client.MemoryAnchorInput{RootName: a.RootName, RelPath: a.RelPath})
		}
		in.Anchors = anchors
	}
	sc.memoryWorker.Do(&memory.Request{Kind: memory.OpWriteEntry, WorkspaceID: v.wsID, Write: in})
}

func (v *memoryView) verifyCurrent(sc *screens) {
	if sc.memoryWorker == nil || v.detailBusy || v.selected == nil {
		return
	}
	v.detailBusy = true
	v.detailErr = ""
	sc.memoryWorker.Do(&memory.Request{
		Kind:        memory.OpVerifyEntry,
		WorkspaceID: v.wsID,
		EntryID:     v.selected.ID,
		Revision:    v.selected.Revision,
	})
}

func (v *memoryView) restoreRevision(sc *screens, restoreRev uint64) {
	if sc.memoryWorker == nil || v.detailBusy || v.selected == nil {
		return
	}
	v.detailBusy = true
	v.detailErr = ""
	sc.memoryWorker.Do(&memory.Request{
		Kind:            memory.OpRestoreEntry,
		WorkspaceID:     v.wsID,
		EntryID:         v.selected.ID,
		RestoreRevision: restoreRev,
		Revision:        v.selected.Revision,
	})
}

func (v *memoryView) applyWriteResult(sc *screens, res *memory.Result) {
	v.detailBusy = false
	if v.invDlg.dialog.IsOpen() {
		v.invDlg.applied(res, v)
	}
	if res.Err != nil {
		v.detailErr = hostErrorMessage(res.Err)
		if code, ok := client.MemoryCodeOf(res.Err); ok && code == client.MemoryCodeRevisionConflict && v.selected != nil {
			v.requestEntryDetail(sc, v.selected.ID)
		}
		return
	}
	v.detailErr = ""
	e := res.Entry
	v.selected = &e
	v.creating = false
	v.mode = memModeDetail
	v.requestEntryDetail(sc, e.ID)
	v.requestQuery(sc)
}

func (v *memoryView) layoutDetail(gtx *layout.Context, env *kit.Env, sc *screens) layout.Dimensions {
	c := env.Th.Chrome()
	return v.scroll.Layout(env, gtx, kit.ScrollAreaProps{Axis: layout.Vertical}, func(gtx *layout.Context) layout.Dimensions {
		children := make([]layout.FlexChild, 0, 16)
		children = append(children, rigidWidget(func(gtx *layout.Context) layout.Dimensions {
			return v.layoutDetailActions(gtx, env, sc)
		}), spacerH(theme.SpaceMD))
		if v.detailErr != "" {
			children = append(children, v.layoutDetailErrBanner(env, sc, "Update failed"))
		}
		if v.selected == nil {
			children = append(children, rigidWidget(func(gtx *layout.Context) layout.Dimensions {
				return kit.Label(env, gtx, theme.TypeBody(), c.FgMuted, "Loading entry…")
			}))
			return layout.Flex{Axis: layout.Vertical}.Layout(*gtx, children...)
		}
		children = append(children, v.layoutDetailEntryChildren(env, sc, v.selected)...)
		return layout.Flex{Axis: layout.Vertical}.Layout(*gtx, children...)
	})
}

func (v *memoryView) layoutDetailErrBanner(env *kit.Env, sc *screens, title string) layout.FlexChild {
	return rigidWidget(func(gtx *layout.Context) layout.Dimensions {
		d, ev, err := v.errBanner.Layout(env, gtx, kit.BannerProps{
			Kind: kit.BannerDanger, Title: title, Message: v.detailErr, Dismissible: true, Visible: true,
		})
		sc.fail(err)
		if ev.Dismissed {
			v.detailErr = ""
		}
		return d
	})
}

func (v *memoryView) layoutDetailEntryChildren(env *kit.Env, sc *screens, e *client.MemoryEntry) []layout.FlexChild {
	c := env.Th.Chrome()
	meta := fmt.Sprintf("kind: %s · author: %s · r%d · updated %s", e.Kind, e.Author, e.Revision, formatLocalTime(e.UpdatedAt))
	children := []layout.FlexChild{
		rigidWidget(func(gtx *layout.Context) layout.Dimensions {
			return kit.Label(env, gtx, theme.TypeHeading(), c.Fg, e.Label)
		}),
		spacerH(theme.SpaceXS),
		rigidWidget(func(gtx *layout.Context) layout.Dimensions {
			return v.layoutDetailTags(gtx, env, sc, e)
		}),
		spacerH(theme.SpaceSM),
		rigidWidget(func(gtx *layout.Context) layout.Dimensions {
			return kit.Paragraph(env, gtx, theme.TypeSmall(), c.FgMuted, meta)
		}),
		spacerH(theme.SpaceMD),
	}
	if e.InvalidReason != "" || e.SupersededBy != "" {
		children = append(children, v.layoutDetailInvalidNote(env, e), spacerH(theme.SpaceSM))
	}
	children = append(children,
		rigidWidget(func(gtx *layout.Context) layout.Dimensions {
			return kit.Paragraph(env, gtx, theme.TypeLabel(), c.Fg, e.Summary)
		}),
		spacerH(theme.SpaceSM),
		rigidWidget(func(gtx *layout.Context) layout.Dimensions {
			return kit.Paragraph(env, gtx, theme.TypeBody(), c.Fg, e.Body)
		}),
		spacerH(theme.SpaceMD),
	)
	if len(e.Keywords) > 0 {
		children = append(children, rigidWidget(func(gtx *layout.Context) layout.Dimensions {
			return kit.Paragraph(env, gtx, theme.TypeSmall(), c.FgMuted, "Keywords: "+strings.Join(e.Keywords, ", "))
		}), spacerH(theme.SpaceMD))
	}
	children = append(children,
		rigidWidget(func(gtx *layout.Context) layout.Dimensions { return v.layoutAnchors(gtx, env, sc, e) }),
		spacerH(theme.SpaceLG),
		rigidWidget(func(gtx *layout.Context) layout.Dimensions { return v.layoutHistorySection(gtx, env, sc, e) }),
	)
	return children
}

func (v *memoryView) layoutDetailInvalidNote(env *kit.Env, e *client.MemoryEntry) layout.FlexChild {
	msg := "Invalidated"
	if e.InvalidReason != "" {
		msg += ": " + e.InvalidReason
	}
	if e.SupersededBy != "" {
		msg += " (superseded by " + e.SupersededBy + ")"
	}
	return rigidWidget(func(gtx *layout.Context) layout.Dimensions {
		return kit.Paragraph(env, gtx, theme.TypeSmall(), env.Th.Status().Danger, msg)
	})
}

func memBtnChild(env *kit.Env, sc *screens, btn *kit.ButtonState, props kit.ButtonProps, onClick func()) layout.FlexChild {
	return rigidWidget(func(g *layout.Context) layout.Dimensions {
		d, clicked, err := memButton(env, g, btn, props)
		sc.fail(err)
		if clicked && onClick != nil {
			onClick()
		}
		return d
	})
}

func memButton(env *kit.Env, g *layout.Context, btn *kit.ButtonState, props kit.ButtonProps) (layout.Dimensions, bool, error) {
	clicked, err := btn.Layout(env, g, props)
	if err != nil {
		return layout.Dimensions{}, false, fmt.Errorf("layout memory button: %w", err)
	}
	return btn.Measure(env, g, props), clicked, nil
}

func (v *memoryView) layoutDetailActions(gtx *layout.Context, env *kit.Env, sc *screens) layout.Dimensions {
	children := []layout.FlexChild{
		memBtnChild(env, sc, v.backBtn, kit.ButtonProps{
			Text: memLabelBack, Icon: kit.IconArrowLeft, Variant: kit.Ghost, Size: kit.SizeSM,
		}, func() { v.mode = memModeList }),
		layout.Flexed(1, func(layout.Context) layout.Dimensions { return layout.Dimensions{} }),
	}
	if v.selected != nil {
		children = v.appendSelectedActions(env, sc, v.selected, children)
	}
	return layout.Flex{Axis: layout.Horizontal, Alignment: layout.Middle}.Layout(*gtx, children...)
}

func (v *memoryView) appendSelectedActions(env *kit.Env, sc *screens, e *client.MemoryEntry, children []layout.FlexChild) []layout.FlexChild {
	valid := e.Validity == client.MemoryValidityValid
	children = append(children, memBtnChild(env, sc, v.editBtn, kit.ButtonProps{
		Text: "Edit", Icon: kit.IconPencil, Variant: kit.Secondary, Size: kit.SizeSM, Disabled: v.detailBusy || !valid,
	}, v.startEdit))
	if valid && !e.Verified {
		children = append(children, spacerW(theme.SpaceSM), memBtnChild(env, sc, v.verifyBtn, kit.ButtonProps{
			Text: "Verify", Icon: kit.IconCheck, Variant: kit.Primary, Size: kit.SizeSM, Busy: v.detailBusy,
		}, func() { v.verifyCurrent(sc) }))
	}
	if valid {
		children = append(children, spacerW(theme.SpaceSM), rigidWidget(func(g *layout.Context) layout.Dimensions {
			return v.layoutDetailMoreMenu(g, env, sc, e)
		}))
	}
	return children
}

func (v *memoryView) layoutDetailMoreMenu(gtx *layout.Context, env *kit.Env, sc *screens, e *client.MemoryEntry) layout.Dimensions {
	props := kit.IconButtonProps{
		Icon: kit.IconEllipsis, Label: "More actions", Variant: kit.IconButtonGhost, Size: kit.SizeSM, Disabled: v.detailBusy,
	}
	clicked, err := v.moreBtn.Layout(env, gtx, &props)
	sc.fail(err)
	dims := v.moreBtn.Measure(env, gtx, &props)
	v.moreMenu.SetOpener(v.moreBtn.Tag())
	if clicked {
		if v.moreMenu.IsOpen() {
			v.moreMenu.Close()
		} else {
			v.moreMenu.Open()
		}
	}
	res, merr := v.moreMenu.Layout(env, gtx, kit.MenuProps{
		Items:    []kit.MenuItem{{ID: "invalidate", Label: "Invalidate…", Danger: true, Disabled: v.detailBusy}},
		Anchor:   image.Rectangle{Max: dims.Size},
		AlignEnd: true,
	})
	sc.fail(merr)
	if res.Chosen == "invalidate" {
		v.invDlg.open(v.wsID, e)
	}
	return dims
}

func (v *memoryView) layoutDetailTags(gtx *layout.Context, env *kit.Env, sc *screens, e *client.MemoryEntry) layout.Dimensions {
	var tags []kit.FlowItem
	verProps := kit.TagProps{Variant: kit.TagStatus, Status: theme.StatusSuccess, Text: "verified"}
	if !e.Verified {
		verProps = kit.TagProps{Variant: kit.TagStatus, Status: theme.StatusWarning, Text: "unverified"}
	}
	tags = appendTagItem(tags, env, gtx, sc, v.verTag, verProps)
	if e.Freshness == client.MemoryFreshnessStale {
		tags = appendTagItem(tags, env, gtx, sc, v.staleTag, kit.TagProps{Variant: kit.TagStatus, Status: theme.StatusDanger, Text: memTagStale})
	}
	if e.Validity != client.MemoryValidityValid {
		tags = appendTagItem(tags, env, gtx, sc, v.valTag, kit.TagProps{Variant: kit.TagStatus, Status: theme.StatusDanger, Text: e.Validity})
	}
	return kit.FlowRow(gtx, gtx.Dp(theme.SpaceXS), gtx.Dp(theme.SpaceXS), tags)
}

func (v *memoryView) layoutAnchors(gtx *layout.Context, env *kit.Env, sc *screens, e *client.MemoryEntry) layout.Dimensions {
	c := env.Th.Chrome()
	children := []layout.FlexChild{
		rigidWidget(func(gtx *layout.Context) layout.Dimensions {
			return kit.Label(env, gtx, theme.TypeLabel(), c.Fg, "Anchors")
		}),
		spacerH(theme.SpaceXS),
	}
	if len(e.AnchorStatuses) == 0 {
		children = append(children, rigidWidget(func(gtx *layout.Context) layout.Dimensions {
			return kit.Label(env, gtx, theme.TypeSmall(), c.FgMuted, "No file anchors attached.")
		}))
		return layout.Flex{Axis: layout.Vertical}.Layout(*gtx, children...)
	}
	for len(v.anchorTags) < len(e.AnchorStatuses) {
		v.anchorTags = append(v.anchorTags, kit.NewTagState())
	}
	for i, a := range e.AnchorStatuses {
		idx, anc := i, a
		statusText, statusKind := anchorStatusBadge(anc.Freshness)
		children = append(children, rigidWidget(func(gtx *layout.Context) layout.Dimensions {
			return layout.Flex{Axis: layout.Horizontal, Alignment: layout.Middle}.Layout(*gtx,
				layout.Flexed(1, func(gtx layout.Context) layout.Dimensions {
					return kit.Label(env, &gtx, theme.TypeCodeSmall(), c.Fg, anc.RootName+":"+anc.RelPath)
				}),
				spacerW(theme.SpaceSM),
				layout.Rigid(func(gtx layout.Context) layout.Dimensions {
					tp := kit.TagProps{Variant: kit.TagStatus, Status: statusKind, Text: statusText}
					d, err := v.anchorTags[idx].Layout(env, &gtx, tp)
					sc.fail(err)
					return d
				}),
			)
		}), spacerH(theme.SpaceXXS))
	}
	return layout.Flex{Axis: layout.Vertical}.Layout(*gtx, children...)
}

func anchorStatusBadge(freshness string) (string, theme.StatusKind) {
	switch freshness {
	case client.MemoryFreshnessFresh:
		return "fresh", theme.StatusSuccess
	case client.MemoryFreshnessStale:
		return memTagStale, theme.StatusDanger
	default:
		return "unknown", theme.StatusWarning
	}
}

func (v *memoryView) layoutHistorySection(gtx *layout.Context, env *kit.Env, sc *screens, e *client.MemoryEntry) layout.Dimensions {
	c := env.Th.Chrome()
	rows := make([]RevisionRow, 0, len(v.history))
	for i := len(v.history) - 1; i >= 0; i-- {
		h := v.history[i]
		rows = append(rows, RevisionRow{
			Revision:   h.Revision,
			Time:       h.WrittenAt,
			Author:     h.Author,
			Operation:  h.Op,
			Summary:    h.Summary,
			Current:    h.Revision == e.Revision,
			CanRestore: e.Validity == client.MemoryValidityValid && h.Revision != e.Revision,
		})
	}
	return layout.Flex{Axis: layout.Vertical}.Layout(*gtx,
		rigidWidget(func(gtx *layout.Context) layout.Dimensions {
			return kit.Label(env, gtx, theme.TypeLabel(), c.Fg, "Revision history")
		}),
		spacerH(theme.SpaceXS),
		rigidWidget(func(gtx *layout.Context) layout.Dimensions {
			if len(rows) == 0 {
				return kit.Label(env, gtx, theme.TypeSmall(), c.FgMuted, "No revision history loaded.")
			}
			rev, ok, dims := v.revHistory.Layout(env, gtx, rows, v.detailBusy, sc.fail)
			if ok {
				v.restoreRevision(sc, rev)
			}
			return dims
		}),
	)
}

func (v *memoryView) layoutEdit(gtx *layout.Context, env *kit.Env, sc *screens) layout.Dimensions {
	return v.scroll.Layout(env, gtx, kit.ScrollAreaProps{Axis: layout.Vertical}, func(gtx *layout.Context) layout.Dimensions {
		children := make([]layout.FlexChild, 0, 14)
		if v.detailErr != "" {
			children = append(children, v.layoutDetailErrBanner(env, sc, "Could not save entry"), spacerH(theme.SpaceSM))
		}
		children = append(children, v.layoutEditFields(env, sc)...)
		children = append(children, spacerH(theme.SpaceLG), rigidWidget(func(gtx *layout.Context) layout.Dimensions {
			return v.layoutEditButtons(gtx, env, sc)
		}))
		return layout.Flex{Axis: layout.Vertical}.Layout(*gtx, children...)
	})
}

func (v *memoryView) layoutEditFields(env *kit.Env, sc *screens) []layout.FlexChild {
	return []layout.FlexChild{
		rigidWidget(func(gtx *layout.Context) layout.Dimensions {
			pr := &kit.SelectProps{
				Label: memLabelKind, Block: true, Value: v.editKind, Disabled: v.detailBusy,
				Options: memoryKindFilterOptions()[1:],
			}
			res, err := v.editKindSel.Layout(env, gtx, pr)
			sc.fail(err)
			if res.Changed {
				v.editKind = res.Value
			}
			return v.editKindSel.Measure(env, gtx, &kit.SelectProps{Label: memLabelKind, Block: true, Value: v.editKind, Options: memoryKindFilterOptions()[1:]})
		}),
		spacerH(theme.SpaceMD),
		editTextFieldRow(env, sc, v.editLabel, &kit.TextFieldProps{Label: "Label", Placeholder: "short-unique-label", Disabled: v.detailBusy}),
		spacerH(theme.SpaceMD),
		editTextFieldRow(env, sc, v.editSummary, &kit.TextFieldProps{Label: "Summary", Placeholder: "One-line summary (max 200 chars)", Disabled: v.detailBusy}),
		spacerH(theme.SpaceMD),
		editTextFieldRow(env, sc, v.editKeywords, &kit.TextFieldProps{Label: "Keywords (comma-separated)", Placeholder: "auth, vault, tokens", Disabled: v.detailBusy}),
		spacerH(theme.SpaceMD),
		rigidWidget(func(gtx *layout.Context) layout.Dimensions {
			pr := &kit.TextAreaProps{Label: "Body (Markdown)", Placeholder: "Detailed explanation…", MaxLines: 12, Disabled: v.detailBusy}
			_ = v.editBody.Layout(env, gtx, pr)
			return v.editBody.Measure(env, gtx, pr)
		}),
	}
}

func editTextFieldRow(env *kit.Env, sc *screens, field *kit.TextFieldState, pr *kit.TextFieldProps) layout.FlexChild {
	return rigidWidget(func(gtx *layout.Context) layout.Dimensions {
		_, err := field.Layout(env, gtx, pr)
		sc.fail(err)
		return field.Measure(env, gtx, pr)
	})
}

func (v *memoryView) layoutEditButtons(gtx *layout.Context, env *kit.Env, sc *screens) layout.Dimensions {
	canSave := !v.detailBusy && strings.TrimSpace(v.editLabel.Text()) != "" && strings.TrimSpace(v.editSummary.Text()) != ""
	return layout.Flex{Axis: layout.Horizontal, Alignment: layout.Middle}.Layout(*gtx,
		memBtnChild(env, sc, v.saveBtn, kit.ButtonProps{
			Text: "Save & verify", Variant: kit.Primary, Size: kit.SizeMD, Busy: v.detailBusy, Disabled: !canSave,
		}, func() { v.saveEdit(sc) }),
		spacerW(theme.SpaceSM),
		memBtnChild(env, sc, v.cancelEditBtn, kit.ButtonProps{
			Text: labelCancel, Variant: kit.Secondary, Size: kit.SizeMD, Disabled: v.detailBusy,
		}, func() {
			if v.selected != nil {
				v.mode = memModeDetail
			} else {
				v.mode = memModeList
			}
		}),
	)
}
