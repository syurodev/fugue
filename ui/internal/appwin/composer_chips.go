package appwin

import (
	"image"
	"strings"

	"gioui.org/layout"

	"github.com/syurodev/fugue/ui/internal/kit"
	"github.com/syurodev/fugue/ui/internal/session"
	"github.com/syurodev/fugue/ui/internal/theme"
)

// The composer's chip row holds two chips (FUG-121): the model and its effort
// in one, the workspace and its root in the other. A started session shows
// both read-only; the draft makes them interactive.

const (
	modelChipIdx = 0
	placeChipIdx = 1

	labelPickWorkspace = "Pick workspace"
	lockedPlaceTooltip = "Opened from this workspace — it has a single root"
)

// sessionChipSet holds the read-only chip states for a started session so
// tooltips keep their hover state across frames (UK-02).
type sessionChipSet struct {
	row   *kit.ComposerChipRowState
	model *kit.ComposerChipState
	mode  *kit.ComposerChipState
	place *kit.ComposerChipState
	// modeMenu is the started session's mode menu (composer_mode.go).
	modeMenu *kit.MenuState
}

func newSessionChipSet() *sessionChipSet {
	return &sessionChipSet{
		row:      kit.NewComposerChipRowState(),
		model:    kit.NewComposerChipState(),
		mode:     kit.NewComposerChipState(),
		place:    kit.NewComposerChipState(),
		modeMenu: kit.NewMenuState(),
	}
}

// modelLabel is the model part of the model chip: the model, or the vendor's
// default when none was chosen. The vendor's own name lives in the icon, the
// popover and the tooltip.
func modelLabel(vendor, model string) string {
	if strings.TrimSpace(model) == "" {
		return vendorDisplayName(vendor) + " default"
	}
	return model
}

// effortSuffix is the muted effort part of the model chip; empty when the
// vendor has no effort or none was chosen.
func effortSuffix(effort string, supported bool) string {
	if !supported || effort == "" {
		return ""
	}
	return "· " + effort
}

func modelChipTooltip(vendor, model, effort string, supported bool) string {
	parts := []string{vendorDisplayName(vendor), modelLabel(vendor, model)}
	if supported && effort != "" {
		parts = append(parts, "effort "+effort)
	}
	return strings.Join(parts, " · ")
}

// placeLabels splits the workspace › root chip: the muted "ws ›" prefix and the
// root as the label, or the workspace alone when there is no root to show.
func placeLabels(ws, root string) (prefix, label string) {
	if root == "" {
		return "", ws
	}
	return ws + " ›", root
}

func (c *composer) workspaceName(sc *screens, wsID string) string {
	if ws, ok := sc.workspaces.Lookup(wsID); ok && ws.Name != "" {
		return ws.Name
	}
	return wsID
}

func (c *composer) sessionChipsFor(id string) *sessionChipSet {
	cs, ok := c.sessionChips[id]
	if !ok {
		cs = newSessionChipSet()
		c.sessionChips[id] = cs
	}
	return cs
}

func (c *composer) sessionChipItems(sc *screens, sess session.Session) []kit.ComposerChipItem {
	cs := c.sessionChipsFor(sess.ID)
	supported := c.caps[sess.Vendor].Effort
	items := make([]kit.ComposerChipItem, 0, 3)
	items = append(items, kit.ComposerChipItem{
		State:  cs.model,
		Shrink: true,
		Props: kit.ComposerChipProps{
			Icon:     vendorIcon(sess.Vendor),
			Label:    modelLabel(sess.Vendor, sess.Model),
			Suffix:   effortSuffix(sess.Effort, supported),
			ReadOnly: true,
			Tooltip:  readOnlyChipTooltip,
		},
	})
	if c.showsSessionMode(&sess) {
		props := c.sessionModeChipProps(&sess)
		props.Active = cs.modeMenu.IsOpen()
		items = append(items, kit.ComposerChipItem{State: cs.mode, Props: *props})
	}
	// A session without a workspace (a team lead) has no place to show.
	if sess.WorkspaceID == "" {
		return items
	}
	prefix, label := placeLabels(c.workspaceName(sc, sess.WorkspaceID), sess.RootName)
	return append(items, kit.ComposerChipItem{
		State: cs.place,
		Props: kit.ComposerChipProps{
			Icon:     kit.IconAppWindow,
			Prefix:   prefix,
			Label:    label,
			ReadOnly: true,
			Tooltip:  readOnlyChipTooltip,
		},
	})
}

func (c *composer) layoutSessionChips(env *kit.Env, gtx *layout.Context, sc *screens, sess session.Session) layout.Dimensions {
	cs := c.sessionChipsFor(sess.ID)
	props := &kit.ComposerChipRowProps{
		Items:  c.sessionChipItems(sc, sess),
		FadeTo: env.Th.Chrome().SurfaceBase,
	}
	res, err := cs.row.Layout(env, gtx, props)
	if err != nil {
		sc.fail(err)
	}
	if c.showsSessionMode(&sess) && len(res.Rects) > modeChipIdx {
		if res.Clicked == modeChipIdx {
			cs.toggleModeMenu()
		}
		c.layoutSessionModeMenu(env, gtx, sc, &sess, cs, res.Rects[modeChipIdx])
	}
	return cs.row.Measure(env, gtx, props)
}

func (c *composer) draftModelChipProps(disabled bool) *kit.ComposerChipProps {
	d := c.draft
	supported := c.draftShowsEffort()
	return &kit.ComposerChipProps{
		Icon:         vendorIcon(d.vendor),
		Label:        modelLabel(d.vendor, d.model),
		Suffix:       effortSuffix(d.effort, supported),
		TrailingIcon: kit.IconChevronsUpDown,
		Active:       d.modelMenu.IsOpen() || d.modelPop.IsOpen(),
		Disabled:     disabled,
		Tooltip:      modelChipTooltip(d.vendor, strings.TrimSpace(d.model), d.effort, supported),
	}
}

// draftPlaceLocked reports a draft whose workspace cannot change (opened from
// a workspace) and whose single root leaves nothing else to pick.
func (c *composer) draftPlaceLocked(sc *screens) bool {
	return !c.draft.fromStartScreen && len(usableWorkspaceRoots(sc, c.draft.wsID)) <= 1
}

func (c *composer) draftPlaceChipProps(sc *screens, disabled bool) *kit.ComposerChipProps {
	d := c.draft
	name := labelPickWorkspace
	if d.wsID != "" {
		name = c.workspaceName(sc, d.wsID)
	}
	prefix, label := placeLabels(name, d.resolvedRootName(sc))
	props := &kit.ComposerChipProps{
		Icon:     kit.IconAppWindow,
		Prefix:   prefix,
		Label:    label,
		Disabled: disabled,
	}
	if c.draftPlaceLocked(sc) {
		props.ReadOnly = true
		props.Tooltip = lockedPlaceTooltip
		return props
	}
	props.TrailingIcon = kit.IconChevronsUpDown
	props.Active = d.placeMenu.IsOpen()
	return props
}

func (c *composer) draftChipItems(sc *screens, disabled bool) []kit.ComposerChipItem {
	d := c.draft
	items := []kit.ComposerChipItem{{State: d.modelChip, Shrink: true, Props: *c.draftModelChipProps(disabled)}}
	if c.hasModes(d.vendor) {
		items = append(items, kit.ComposerChipItem{State: d.modeChip, Props: *c.draftModeChipProps(disabled)})
	}
	return append(items, kit.ComposerChipItem{State: d.placeChip, Props: *c.draftPlaceChipProps(sc, disabled)})
}

// layoutDraftChipRow draws the draft's one-line chip row and records the chip
// boxes the popover and menu anchor to.
func (c *composer) layoutDraftChipRow(env *kit.Env, gtx *layout.Context, sc *screens, disabled bool) layout.Dimensions {
	d := c.draft
	props := &kit.ComposerChipRowProps{
		Items:  c.draftChipItems(sc, disabled),
		FadeTo: env.Th.Chrome().SurfaceBase,
	}
	res, err := d.chipRow.Layout(env, gtx, props)
	if err != nil {
		sc.fail(err)
	}
	placeIdx := placeChipIdx
	if c.hasModes(d.vendor) {
		placeIdx = placeChipIdx + 1
		d.modeAnchor = res.Rects[modeChipIdx]
	}
	d.modelAnchor = res.Rects[modelChipIdx]
	d.placeAnchor = res.Rects[placeIdx]
	switch res.Clicked {
	case modelChipIdx:
		d.placeMenu.Close()
		d.modeMenu.Close()
		d.modelPop.Close()
		if d.modelMenu.IsOpen() {
			d.modelMenu.Close()
		} else {
			d.modelTab = d.vendor
			d.modelMenu.Open()
			c.requestAllModels(sc)
		}
	case placeIdx:
		d.modelMenu.Close()
		d.modelPop.Close()
		d.modeMenu.Close()
		if d.placeMenu.IsOpen() {
			d.placeMenu.Close()
		} else {
			d.placeMenu.Open()
		}
	}
	if res.Clicked == modeChipIdx && placeIdx == placeChipIdx+1 {
		d.modelMenu.Close()
		d.modelPop.Close()
		d.placeMenu.Close()
		if d.modeMenu.IsOpen() {
			d.modeMenu.Close()
		} else {
			d.modeMenu.Open()
		}
	}
	return layout.Dimensions{Size: image.Pt(gtx.Constraints.Max.X, max(gtx.Dp(theme.ControlXS), gtx.Dp(theme.HitMin)))}
}
