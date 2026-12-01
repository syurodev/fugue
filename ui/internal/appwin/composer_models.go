package appwin

import (
	"strings"
	"time"

	"github.com/syurodev/fugue/pkg/client"

	"github.com/syurodev/fugue/ui/internal/kit"
)

// The composer's model lists (FUG-125): the answers of ListVendorModels per
// (vendor, account), kept for the model menu. Nothing from a vendor's list is
// logged; it only reaches the screen as text.

const (
	modelsRecallEvery = 2 * time.Second
	modelIDSep        = "\x1f"
	customModelID     = "custom"

	labelDefaultModel = "Default"
	labelCustomModel  = "Custom model…"
	labelMoreModels   = "More models"
	labelModelSearch  = "Search models"
	labelNoModelMatch = "No matching model"
	labelLoadingList  = "Loading models…"
	labelRefreshing   = "Refreshing…"
	labelRecentGroup  = "Recent"
)

// modelsKey names one listing. The draft uses the vendor's default account, so
// account is empty today.
type modelsKey struct{ vendor, account string }

type modelsEntry struct {
	list     client.VendorModels
	err      error
	loaded   bool
	inflight bool
	calledAt time.Time
}

func (c *composer) modelsFor(k modelsKey) *modelsEntry {
	e, ok := c.models[k]
	if !ok {
		e = &modelsEntry{}
		c.models[k] = e
	}
	return e
}

// requestModels asks the worker for one vendor's list unless a call is in
// flight.
func (c *composer) requestModels(sc *screens, vendor string) {
	if sc.modelsWorker == nil {
		return
	}
	e := c.modelsFor(modelsKey{vendor: vendor})
	if e.inflight {
		return
	}
	e.inflight = true
	e.calledAt = c.frameNow
	sc.modelsWorker.Do(modelsRequest{Vendor: vendor})
}

// requestAllModels asks for every known vendor's list.
func (c *composer) requestAllModels(sc *screens) {
	for _, v := range knownVendors() {
		c.requestModels(sc, v)
	}
}

// applyModelsResults folds the worker's answers into the cache.
func (s *screens) applyModelsResults(results []modelsResult) {
	for i := range results {
		r := &results[i]
		e := s.composer.modelsFor(modelsKey{vendor: r.Vendor, account: r.Account})
		e.inflight = false
		e.err = r.Err
		if r.Err == nil {
			e.list = r.Models
			e.loaded = true
		}
	}
}

// tickModels re-calls a vendor that answered refreshing=true, at most every
// 2 s and only while the model menu is open; a closed menu never re-calls.
func (c *composer) tickModels(env *kit.Env, sc *screens) {
	c.frameNow = env.Now()
	if !c.draft.modelMenu.IsOpen() {
		return
	}
	for _, v := range knownVendors() {
		e := c.modelsFor(modelsKey{vendor: v})
		if !e.loaded || !e.list.Refreshing || e.inflight {
			continue
		}
		next := e.calledAt.Add(modelsRecallEvery)
		if c.frameNow.Before(next) {
			env.Driver.WakeAt(next)
			continue
		}
		c.requestModels(sc, v)
	}
}

func unavailableText(reason string) string {
	switch reason {
	case client.ModelUnavailableNotInstalled:
		return "Not installed"
	case client.ModelUnavailableLoggedOut:
		return "Signed out"
	case client.ModelUnavailableUnsupported:
		return "Model list not supported"
	case client.ModelUnavailableTimeout:
		return "Timed out"
	default:
		return "Could not list models"
	}
}

// vendorGroup builds one vendor's group: its default entry first, then its
// listed models, or the reason it has none.
func (c *composer) vendorGroup(sc *screens, vendor string) kit.GroupedMenuGroup {
	g := kit.GroupedMenuGroup{ID: vendor, Title: vendorDisplayName(vendor), Icon: vendorIcon(vendor), BusyLabel: labelLoadingList}
	if reason := c.vendorDisabledReason(sc, vendor); reason != "" {
		g.Note = reason
		return g
	}
	e := c.modelsFor(modelsKey{vendor: vendor})
	if e.loaded && vendorUnusable(e.list.UnavailableReason) {
		g.Note = unavailableText(e.list.UnavailableReason)
		return g
	}
	g.Items = c.vendorRows(vendor, e)
	g.Note, g.Busy, g.BusyLabel = listStatus(e, g.BusyLabel)
	return g
}

// vendorUnusable reports a listing reason that also means no session can
// start: the other reasons only mean the list is missing.
func vendorUnusable(reason string) bool {
	return reason == client.ModelUnavailableNotInstalled || reason == client.ModelUnavailableLoggedOut
}

// vendorRows are a usable vendor's rows: the default entry, then the list.
func (c *composer) vendorRows(vendor string, e *modelsEntry) []kit.GroupedMenuItem {
	d := c.draft
	current := d.vendor == vendor
	def := kit.GroupedMenuItem{
		ID: vendor + modelIDSep, Label: labelDefaultModel, Search: labelDefaultModel,
		Checked: current && strings.TrimSpace(d.model) == "",
	}
	rows := []kit.GroupedMenuItem{def}
	for _, m := range e.list.Models {
		if m.IsDefault {
			rows[0].Secondary = defaultNote(m.Label)
			if m.ID == "default" {
				continue
			}
		}
		label := m.Label
		if label == "" {
			label = m.ID
		}
		rows = append(rows, kit.GroupedMenuItem{
			ID: vendor + modelIDSep + m.ID, Label: label, Search: m.ID,
			Checked: current && d.model == m.ID,
		})
	}
	return rows
}

// defaultNote is the muted text of the Default entry: the vendor's default
// model name, unless it only repeats the entry's own label.
func defaultNote(name string) string {
	n, l := strings.ToLower(strings.TrimSpace(name)), strings.ToLower(labelDefaultModel)
	if n == l || strings.HasPrefix(n, l) {
		return ""
	}
	return name
}

// listStatus is what a vendor's list says besides its rows: a reason, or a
// spinner while the list loads or refreshes.
func listStatus(e *modelsEntry, busyLabel string) (note string, busy bool, label string) {
	switch {
	case !e.loaded && e.err == nil:
		return "", true, busyLabel
	case e.err != nil:
		return unavailableText(""), false, busyLabel
	case e.list.UnavailableReason != "":
		return unavailableText(e.list.UnavailableReason), false, busyLabel
	case e.list.Refreshing:
		return "", true, labelRefreshing
	}
	return "", false, busyLabel
}

// modelMenuGroups is the menu's content: the recents of the workspace, one
// group per vendor, and the custom entry.
func (c *composer) modelMenuGroups(sc *screens) []kit.GroupedMenuGroup {
	d := c.draft
	var groups []kit.GroupedMenuGroup
	if recent := c.recentModels(sc, d.wsID, d.vendor); len(recent) > 0 {
		g := kit.GroupedMenuGroup{ID: "recent", Title: labelRecentGroup, HideOnSearch: true}
		for _, m := range recent {
			g.Items = append(g.Items, kit.GroupedMenuItem{
				ID: d.vendor + modelIDSep + m, Label: m, Search: m, Checked: d.model == m,
			})
		}
		groups = append(groups, g)
	}
	for _, v := range knownVendors() {
		groups = append(groups, c.vendorGroup(sc, v))
	}
	return append(groups, kit.GroupedMenuGroup{
		ID: customModelID, Pinned: true,
		Items: []kit.GroupedMenuItem{{ID: customModelID, Label: labelCustomModel, Search: "custom"}},
	})
}

// chooseModelItem applies a choice of the model menu: a vendor and model, or
// the custom entry, which opens the free-text field.
func (c *composer) chooseModelItem(sc *screens, id string) {
	d := c.draft
	if id == customModelID {
		d.modelPop.Open()
		return
	}
	vendor, model, ok := strings.Cut(id, modelIDSep)
	if !ok || c.vendorDisabledReason(sc, vendor) != "" {
		return
	}
	d.vendor = vendor
	d.model = model
	d.modelField.SetText(model)
	d.touched = true
	if !c.caps[vendor].Effort {
		d.effort = ""
	}
}
