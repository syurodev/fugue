package appwin

import (
	"image"
	"strings"

	"gioui.org/layout"

	"github.com/syurodev/fugue/ui/internal/kit"
	"github.com/syurodev/fugue/ui/internal/session"
	"github.com/syurodev/fugue/ui/internal/theme"
)

// sessionChipSet holds the read-only chip states for a started session so
// tooltips keep their hover state across frames (UK-02).
type sessionChipSet struct {
	model  *kit.ComposerChipState
	effort *kit.ComposerChipState
	root   *kit.ComposerChipState
}

func newSessionChipSet() *sessionChipSet {
	return &sessionChipSet{
		model:  kit.NewComposerChipState(),
		effort: kit.NewComposerChipState(),
		root:   kit.NewComposerChipState(),
	}
}

func modelChipLabel(vendor, model string) string {
	name := vendorDisplayName(vendor)
	if strings.TrimSpace(model) == "" {
		return name + ": default"
	}
	return name + ": " + model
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
	items := []kit.ComposerChipItem{{
		State: cs.model,
		Props: kit.ComposerChipProps{
			Icon:     kit.IconCPU,
			Label:    modelChipLabel(sess.Vendor, sess.Model),
			ReadOnly: true,
			Tooltip:  readOnlyChipTooltip,
		},
	}}
	if c.caps[sess.Vendor].Effort || sess.Effort != "" {
		items = append(items, kit.ComposerChipItem{
			State: cs.effort,
			Props: kit.ComposerChipProps{
				Label:    "Effort: " + effortDisplay(sess.Effort),
				ReadOnly: true,
				Tooltip:  readOnlyChipTooltip,
			},
		})
	}
	if len(usableWorkspaceRoots(sc, sess.WorkspaceID)) > 1 || sess.RootName != "" {
		rootLabel := sess.RootName
		if rootLabel == "" {
			rootLabel = "default"
		}
		items = append(items, kit.ComposerChipItem{
			State: cs.root,
			Props: kit.ComposerChipProps{
				Icon:     kit.IconFolder,
				Label:    rootLabel,
				ReadOnly: true,
				Tooltip:  readOnlyChipTooltip,
			},
		})
	}
	return items
}

func (c *composer) layoutSessionChips(env *kit.Env, gtx *layout.Context, sc *screens, sess session.Session) layout.Dimensions {
	items := c.sessionChipItems(sc, sess)
	if len(items) == 0 {
		return layout.Dimensions{}
	}
	local := *gtx
	if _, err := kit.ComposerChipRow(env, &local, items); err != nil {
		sc.fail(err)
	}
	return layout.Dimensions{Size: image.Pt(gtx.Constraints.Max.X, max(gtx.Dp(theme.ControlXS), gtx.Dp(theme.HitMin)))}
}

func toggleMenu(m *kit.MenuState) {
	if m.IsOpen() {
		m.Close()
	} else {
		m.Open()
	}
}

func advanceWrappedChip(cur *image.Point, sz image.Point, maxW, lineH, gap int) image.Point {
	if cur.X > 0 && maxW > 0 && cur.X+sz.X > maxW {
		cur.X = 0
		cur.Y += lineH + gap
	}
	pos := *cur
	cur.X += sz.X + gap
	return pos
}

func drawDraftChip(env *kit.Env, gtx *layout.Context, sc *screens, st *kit.ComposerChipState, props *kit.ComposerChipProps, cur *image.Point, lineH, gap int, onClick func()) image.Rectangle {
	sz := st.Measure(env, gtx, props).Size
	pos := advanceWrappedChip(cur, sz, gtx.Constraints.Max.X, lineH, gap)
	anchor := image.Rectangle{Min: pos, Max: pos.Add(sz)}
	env.Offset(gtx, pos, func(g *layout.Context) {
		local := *g
		local.Constraints.Max = sz
		clicked, err := st.Layout(env, &local, props)
		if err != nil {
			sc.fail(err)
		}
		if clicked && onClick != nil {
			onClick()
		}
	})
	return anchor
}

func (c *composer) draftModelChipProps(disabled bool) *kit.ComposerChipProps {
	d := c.draft
	return &kit.ComposerChipProps{
		Icon:         kit.IconCPU,
		Label:        modelChipLabel(d.vendor, d.model),
		TrailingIcon: kit.IconChevronsUpDown,
		Active:       d.modelPop.IsOpen(),
		Disabled:     disabled,
	}
}

func (c *composer) draftEffortChipProps(disabled bool) *kit.ComposerChipProps {
	d := c.draft
	return &kit.ComposerChipProps{
		Label:        "Effort: " + effortDisplay(d.effort),
		TrailingIcon: kit.IconChevronsUpDown,
		Active:       d.effortMenu.IsOpen(),
		Disabled:     disabled,
	}
}

func (c *composer) draftRootChipProps(sc *screens, disabled bool) *kit.ComposerChipProps {
	d := c.draft
	return &kit.ComposerChipProps{
		Icon:         kit.IconFolder,
		Label:        d.resolvedRootName(sc),
		TrailingIcon: kit.IconChevronsUpDown,
		Active:       d.rootMenu.IsOpen(),
		Disabled:     disabled,
	}
}

func (c *composer) draftWorkspaceChipProps(sc *screens, disabled bool) *kit.ComposerChipProps {
	d := c.draft
	wsLabel := "Pick workspace"
	if ws, ok := sc.workspaces.Lookup(d.wsID); ok && ws.Name != "" {
		wsLabel = ws.Name
	}
	return &kit.ComposerChipProps{
		Icon:         kit.IconAppWindow,
		Label:        wsLabel,
		TrailingIcon: kit.IconChevronsUpDown,
		Active:       d.wsMenu.IsOpen(),
		Disabled:     disabled,
	}
}

func (c *composer) measureDraftChipRowHeight(env *kit.Env, gtx *layout.Context, sc *screens, maxW int) int {
	d := c.draft
	lineH := max(gtx.Dp(theme.ControlXS), gtx.Dp(theme.HitMin))
	gap := gtx.Dp(theme.SpaceXS)
	cur := image.Point{}
	advanceWrappedChip(&cur, d.modelChip.Measure(env, gtx, c.draftModelChipProps(false)).Size, maxW, lineH, gap)
	if c.draftShowsEffort() {
		advanceWrappedChip(&cur, d.effortChip.Measure(env, gtx, c.draftEffortChipProps(false)).Size, maxW, lineH, gap)
	}
	if c.draftShowsRoot(sc) {
		advanceWrappedChip(&cur, d.rootChip.Measure(env, gtx, c.draftRootChipProps(sc, false)).Size, maxW, lineH, gap)
	}
	if d.fromStartScreen {
		advanceWrappedChip(&cur, d.wsChip.Measure(env, gtx, c.draftWorkspaceChipProps(sc, false)).Size, maxW, lineH, gap)
	}
	return cur.Y + lineH
}

func (c *composer) layoutDraftChipRow(env *kit.Env, gtx *layout.Context, sc *screens, disabled bool) layout.Dimensions {
	d := c.draft
	gap := gtx.Dp(theme.SpaceXS)
	lineH := max(gtx.Dp(theme.ControlXS), gtx.Dp(theme.HitMin))
	cur := image.Point{}

	d.modelAnchor = drawDraftChip(env, gtx, sc, d.modelChip, c.draftModelChipProps(disabled), &cur, lineH, gap, func() {
		if d.modelPop.IsOpen() {
			d.modelPop.Close()
			return
		}
		d.effortMenu.Close()
		d.rootMenu.Close()
		d.wsMenu.Close()
		d.modelPop.Open()
	})
	d.effortAnchor = image.Rectangle{}
	if c.draftShowsEffort() {
		d.effortAnchor = drawDraftChip(env, gtx, sc, d.effortChip, c.draftEffortChipProps(disabled), &cur, lineH, gap, func() {
			d.modelPop.Close()
			d.rootMenu.Close()
			d.wsMenu.Close()
			toggleMenu(d.effortMenu)
		})
	}
	d.rootAnchor = image.Rectangle{}
	if c.draftShowsRoot(sc) {
		d.rootAnchor = drawDraftChip(env, gtx, sc, d.rootChip, c.draftRootChipProps(sc, disabled), &cur, lineH, gap, func() {
			d.modelPop.Close()
			d.effortMenu.Close()
			d.wsMenu.Close()
			toggleMenu(d.rootMenu)
		})
	}
	d.wsAnchor = image.Rectangle{}
	if d.fromStartScreen {
		d.wsAnchor = drawDraftChip(env, gtx, sc, d.wsChip, c.draftWorkspaceChipProps(sc, disabled), &cur, lineH, gap, func() {
			d.modelPop.Close()
			d.effortMenu.Close()
			d.rootMenu.Close()
			toggleMenu(d.wsMenu)
		})
	}
	return layout.Dimensions{Size: image.Pt(gtx.Constraints.Max.X, cur.Y+lineH)}
}

func (c *composer) layoutDraftOverlays(env *kit.Env, gtx *layout.Context, sc *screens, chipOrigin image.Point) {
	d := c.draft
	if !d.active {
		return
	}
	env.Offset(gtx, chipOrigin, func(gtx *layout.Context) {
		c.layoutModelPopover(env, gtx, sc)
		c.layoutEffortMenu(env, gtx, sc)
		c.layoutRootMenu(env, gtx, sc)
		c.layoutWorkspaceMenu(env, gtx, sc)
	})
}

func (c *composer) layoutModelPopover(env *kit.Env, gtx *layout.Context, sc *screens) {
	d := c.draft
	popW := gtx.Dp(theme.SidebarWidth + theme.SpaceXXL + theme.SpaceXL)
	recent := c.recentModels(sc, d.wsID, d.vendor)
	_, err := d.modelPop.Layout(env, gtx, &kit.PopoverProps{
		Anchor:      d.modelAnchor,
		Title:       "Vendor & model",
		Width:       popW,
		FocusOnOpen: d.modelField.Tag(),
		Measure: func(mg *layout.Context) image.Point {
			return c.measureModelPopover(env, mg, recent)
		},
		Content: func(cg *layout.Context) {
			c.layoutModelPopoverContent(env, cg, sc, recent)
		},
	})
	if err != nil {
		sc.fail(err)
	}
}

func (c *composer) measureModelPopover(env *kit.Env, gtx *layout.Context, recent []string) image.Point {
	d := c.draft
	rowH := gtx.Dp(theme.Row)
	gap := gtx.Dp(theme.SpaceSM)
	lineH := gtx.Sp(theme.TypeSmall().Line)

	y := lineH + gtx.Dp(theme.SpaceXS)
	y += len(knownVendors()) * rowH
	y += gap
	tfProps := c.modelTextFieldProps()
	y += d.modelField.Measure(env, gtx, tfProps).Size.Y
	if len(recent) > 0 {
		y += gap + lineH + gtx.Dp(theme.SpaceXS)
		y += len(recent) * rowH
	}
	return image.Pt(gtx.Constraints.Max.X, y)
}

func (c *composer) modelTextFieldProps() *kit.TextFieldProps {
	return &kit.TextFieldProps{
		Label:       "Model",
		Placeholder: labelVendorDefault,
		Helper:      "Empty uses the vendor default.",
	}
}

func (c *composer) layoutModelPopoverContent(env *kit.Env, gtx *layout.Context, sc *screens, recent []string) {
	d := c.draft
	gap := gtx.Dp(theme.SpaceSM)
	w := gtx.Constraints.Max.X
	y := c.layoutPopoverVendorSection(env, gtx, sc, w, 0) + gap
	y += c.layoutPopoverModelField(env, gtx, sc, w, y)
	if len(recent) > 0 {
		c.layoutPopoverRecentSection(env, gtx, d, recent, w, y+gap)
	}
}

func (c *composer) layoutPopoverVendorSection(env *kit.Env, gtx *layout.Context, sc *screens, w, y int) int {
	d := c.draft
	rowH := gtx.Dp(theme.Row)
	lineH := gtx.Sp(theme.TypeSmall().Line)
	env.Offset(gtx, image.Pt(0, y), func(g *layout.Context) {
		kit.Label(env, g, theme.TypeSmall(), env.Th.Chrome().FgSubtle, "Vendor")
	})
	y += lineH + gtx.Dp(theme.SpaceXS)

	for _, v := range knownVendors() {
		vendor := v
		reason := c.vendorDisabledReason(sc, vendor)
		row := d.vendorRows[vendor]
		env.Offset(gtx, image.Pt(0, y), func(g *layout.Context) {
			lg := *g
			lg.Constraints = layout.Constraints{Min: image.Pt(w, rowH), Max: image.Pt(w, rowH)}
			_, ev := row.Layout(env, &lg, &kit.ListRowProps{
				Icon:      kit.IconCPU,
				Label:     vendorDisplayName(vendor),
				Secondary: reason,
				Selected:  d.vendor == vendor,
				Disabled:  reason != "",
			})
			if ev.Clicked && reason == "" {
				c.chooseDraftVendor(sc, vendor)
			}
		})
		y += rowH
	}
	return y
}

func (c *composer) layoutPopoverModelField(env *kit.Env, gtx *layout.Context, sc *screens, w, y int) int {
	d := c.draft
	tfProps := c.modelTextFieldProps()
	tfH := d.modelField.Measure(env, gtx, tfProps).Size.Y
	env.Offset(gtx, image.Pt(0, y), func(g *layout.Context) {
		lg := *g
		lg.Constraints.Min.X = w
		lg.Constraints.Max.X = w
		ev, err := d.modelField.Layout(env, &lg, tfProps)
		if err != nil {
			sc.fail(err)
		}
		if ev.Changed {
			d.model = d.modelField.Text()
			d.touched = true
		}
		if ev.Submitted {
			d.touched = true
			d.model = strings.TrimSpace(d.modelField.Text())
			d.modelPop.Close()
		}
	})
	return tfH
}

func (c *composer) layoutPopoverRecentSection(env *kit.Env, gtx *layout.Context, d *draftSession, recent []string, w, y int) {
	rowH := gtx.Dp(theme.Row)
	lineH := gtx.Sp(theme.TypeSmall().Line)
	env.Offset(gtx, image.Pt(0, y), func(g *layout.Context) {
		kit.Label(env, g, theme.TypeSmall(), env.Th.Chrome().FgSubtle, "Recent in workspace")
	})
	y += lineH + gtx.Dp(theme.SpaceXS)
	for i, m := range recent {
		modelName := m
		row := d.recentRows[i]
		env.Offset(gtx, image.Pt(0, y), func(g *layout.Context) {
			lg := *g
			lg.Constraints = layout.Constraints{Min: image.Pt(w, rowH), Max: image.Pt(w, rowH)}
			_, ev := row.Layout(env, &lg, &kit.ListRowProps{
				Label:    modelName,
				Selected: d.model == modelName,
			})
			if ev.Clicked {
				d.model = modelName
				d.touched = true
				d.modelField.SetText(modelName)
				d.modelPop.Close()
			}
		})
		y += rowH
	}
}

func (c *composer) layoutEffortMenu(env *kit.Env, gtx *layout.Context, sc *screens) {
	d := c.draft
	if !c.draftShowsEffort() {
		return
	}
	res, err := d.effortMenu.Layout(env, gtx, kit.MenuProps{
		Items:  effortMenuItems(),
		Anchor: d.effortAnchor,
	})
	if err != nil {
		sc.fail(err)
	}
	if res.Chosen != "" {
		d.touched = true
		if res.Chosen == effortDefaultID {
			d.effort = ""
		} else {
			d.effort = res.Chosen
		}
	}
}

func (c *composer) layoutRootMenu(env *kit.Env, gtx *layout.Context, sc *screens) {
	d := c.draft
	roots := usableWorkspaceRoots(sc, d.wsID)
	if len(roots) <= 1 {
		return
	}
	items := make([]kit.MenuItem, 0, len(roots))
	for _, r := range roots {
		items = append(items, kit.MenuItem{ID: r.Name, Label: r.Name, Icon: kit.IconFolder})
	}
	res, err := d.rootMenu.Layout(env, gtx, kit.MenuProps{
		Items:  items,
		Anchor: d.rootAnchor,
	})
	if err != nil {
		sc.fail(err)
	}
	if res.Chosen != "" {
		d.rootSel = res.Chosen
		d.touched = true
	}
}

func (c *composer) layoutWorkspaceMenu(env *kit.Env, gtx *layout.Context, sc *screens) {
	d := c.draft
	if !d.fromStartScreen {
		return
	}
	wss := sc.workspaces.List()
	items := make([]kit.MenuItem, 0, len(wss))
	for _, ws := range wss {
		items = append(items, kit.MenuItem{ID: ws.ID, Label: ws.Name, Icon: kit.IconAppWindow})
	}
	res, err := d.wsMenu.Layout(env, gtx, kit.MenuProps{
		Items:  items,
		Anchor: d.wsAnchor,
	})
	if err != nil {
		sc.fail(err)
	}
	if res.Chosen != "" && res.Chosen != d.wsID {
		d.wsID = res.Chosen
		d.lastErr = ""
		d.refused = false
		c.applyDraftDefaults(sc, d.wsID)
	}
}
