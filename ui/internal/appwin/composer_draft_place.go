package appwin

import (
	"strings"

	"gioui.org/layout"

	"github.com/syurodev/fugue/ui/internal/kit"
)

const (
	placeWorkspacePrefix = "ws:"
	placeRootPrefix      = "root:"
	placeHeaderWorkspace = "hdr-ws"
	placeHeaderRoot      = "hdr-root"
)

// placeMenuItems is the workspace › root menu: the workspace list with a check
// on the current one (only when the draft came from the start screen), then
// the roots of that workspace when it has several. The section headers are
// disabled rows.
func (c *composer) placeMenuItems(sc *screens) []kit.MenuItem {
	d := c.draft
	var items []kit.MenuItem
	if d.fromStartScreen {
		items = append(items, kit.MenuItem{ID: placeHeaderWorkspace, Label: labelWorkspace, Disabled: true})
		for _, ws := range sc.workspaces.List() {
			item := kit.MenuItem{ID: placeWorkspacePrefix + ws.ID, Label: ws.Name}
			if ws.ID == d.wsID {
				item.Icon = kit.IconCheck
			}
			items = append(items, item)
		}
	}
	roots := usableWorkspaceRoots(sc, d.wsID)
	if len(roots) > 1 {
		if len(items) > 0 {
			items = append(items, kit.MenuSeparator())
		}
		items = append(items, kit.MenuItem{ID: placeHeaderRoot, Label: "Root in " + c.workspaceName(sc, d.wsID), Disabled: true})
		current := d.resolvedRootName(sc)
		for _, r := range roots {
			item := kit.MenuItem{ID: placeRootPrefix + r.Name, Label: r.Name}
			if r.Name == current {
				item.Icon = kit.IconCheck
			}
			items = append(items, item)
		}
	}
	return items
}

func (c *composer) layoutPlaceMenu(env *kit.Env, gtx *layout.Context, sc *screens) {
	d := c.draft
	if c.draftPlaceLocked(sc) {
		d.placeMenu.Close()
		return
	}
	res, err := d.placeMenu.Layout(env, gtx, kit.MenuProps{
		Items:  c.placeMenuItems(sc),
		Anchor: d.placeAnchor,
	})
	if err != nil {
		sc.fail(err)
	}
	switch {
	case strings.HasPrefix(res.Chosen, placeWorkspacePrefix):
		if id := strings.TrimPrefix(res.Chosen, placeWorkspacePrefix); id != d.wsID {
			d.wsID = id
			d.lastErr = ""
			d.refused = false
			c.applyDraftDefaults(sc, id)
		}
	case strings.HasPrefix(res.Chosen, placeRootPrefix):
		d.rootSel = strings.TrimPrefix(res.Chosen, placeRootPrefix)
		d.touched = true
	}
}
