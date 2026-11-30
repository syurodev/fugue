package appwin

import (
	"image"
	"strconv"
	"strings"

	"gioui.org/layout"
	"gioui.org/op/clip"
	"gioui.org/op/paint"

	"github.com/syurodev/fugue/ui/internal/folderpicker"
	"github.com/syurodev/fugue/ui/internal/hostconn"
	"github.com/syurodev/fugue/ui/internal/kit"
	"github.com/syurodev/fugue/ui/internal/session"
	"github.com/syurodev/fugue/ui/internal/theme"
	"github.com/syurodev/fugue/ui/internal/workspace"
)

// The workspace sidebar (F10.14, desktop-app §5.3): the chat sidebar lists
// every workspace at once, the sessions under the workspace each is bound
// to, and a create-workspace affordance at the top. Each workspace's manage
// menu opens its settings dialog (the name and the roots, FUG-120), edits a
// root's typed form, removes a root, deletes the workspace, and opens the
// Q-64 card while a policy change waits for confirmation. There is no common
// workspace switcher: the user works in several workspaces at once.

// wsReader is the workspace-read side the screens arm: the list and the
// per-workspace detail reads, satisfied by session.Fetcher.
type wsReader interface {
	RequestWorkspaces()
	RequestWorkspace(id string, gen uint64)
}

// applyWorkspaceDelivery routes one workspaces-topic delivery into the
// model: a snapshot replaces the list, an event folds in.
func (s *screens) applyWorkspaceDelivery(u hostconn.Update) {
	switch {
	case u.Snapshot != nil:
		s.fail(s.workspaces.ApplySnapshot(u.Snapshot.State))
		s.pruneWorkspaceHeaders()
		s.reconcileWorkspaceDialogs()
	case u.Event != nil:
		s.applyWorkspaceEvent(u.Event.Type, u.Event.Payload)
	}
}

// applyWorkspaceEvent folds one workspaces-topic event into the model. Any
// event that deletes a workspace or drops its detail closes open dialogs that
// targeted that stale detail, and armWorkspaceReads queues the fresh read.
func (s *screens) applyWorkspaceEvent(eventType string, payload []byte) {
	if err := s.workspaces.ApplyEvent(eventType, payload); err != nil {
		s.fail(err)
		return
	}
	s.pruneWorkspaceHeaders()
	s.reconcileWorkspaceDialogs()
}

// reconcileWorkspaceDialogs closes any open workspace-targeted dialog whose
// workspace or detail was dropped (for example, deleted or invalidated by a
// config/root/policy event), so no dialog stays open on a stale hash. The
// create dialog targets no existing workspace and stays open; the create and
// settings dialogs keep their own compare-and-swap hash fresh from each
// step's answer, so a dropped detail does not stale a running chain (FUG-115,
// FUG-120), and the start dialog clears a gone workspace selection.
func (s *screens) reconcileWorkspaceDialogs() {
	hasDetail := func(id string) bool {
		_, ok := s.workspaces.DetailFor(id)
		return ok
	}
	s.closeDialogIfStale(s.dlg.root.dialog, s.dlg.root.wsID, false, hasDetail)
	s.closeDialogIfStale(s.dlg.set.dialog, s.dlg.set.wsID, s.dlg.set.chain.on, hasDetail)
	s.closeDialogIfStale(s.dlg.del.dialog, s.dlg.del.wsID, false, hasDetail)
	s.closeDialogIfStale(s.dlg.rmRoot.dialog, s.dlg.rmRoot.wsID, false, hasDetail)
	s.closeDialogIfStale(s.dlg.policy.dialog, s.dlg.policy.wsID, false, hasDetail)
	if s.composer != nil {
		s.reconcileDraft()
	}
}

// closeDialogIfStale closes one workspace-targeted dialog whose workspace's
// detail was dropped, unless a chain it runs keeps its own compare-and-swap
// hash fresh from each step's answer and stays open until the chain ends
// (FUG-115, FUG-120).
func (s *screens) closeDialogIfStale(dialog *kit.DialogState, wsID string, chainOn bool, hasDetail func(string) bool) {
	if !dialog.IsOpen() || chainOn || hasDetail(wsID) {
		return
	}
	dialog.Close()
}

// applyFolderPickerResults folds this frame's pick results into the open
// dialog's source-folder list: only one workspace dialog is open at a time,
// and only its list carries the picker.
func (s *screens) applyFolderPickerResults(results []folderpicker.Result) {
	for i := range results {
		res := results[i]
		if strings.HasPrefix(res.Tag, memoryPickerExportPrefix) || strings.HasPrefix(res.Tag, memoryPickerImportPrefix) {
			s.handleMemoryPickerResult(res)
			continue
		}
		if strings.HasPrefix(res.Tag, attachTagPrefix) {
			s.attachPicked(res)
			continue
		}
		switch {
		case s.dlg.create.dialog.IsOpen():
			s.dlg.create.folders.picked(res)
		case s.dlg.set.dialog.IsOpen():
			s.dlg.set.folders.picked(res)
		}
	}
}

// armWorkspaceReads arms one workspace detail read per workspace the model
// holds no detail for, once per generation, and drops the guards of the reads
// whose detail has landed.
func (s *screens) armWorkspaceReads() {
	for id := range s.wsDetailReq {
		if _, ok := s.workspaces.DetailFor(id); ok {
			delete(s.wsDetailReq, id)
		}
	}
	for _, id := range s.workspaces.NeedsDetail() {
		gen := s.workspaces.Generation(id)
		if armedGen, armed := s.wsDetailReq[id]; armed && armedGen == gen {
			continue
		}
		s.wsDetailReq[id] = gen
		s.wsReads.RequestWorkspace(id, gen)
	}
}

// wsGroup is one workspace's slice of the sidebar: the workspace and the
// sessions bound to it, in list order.
type wsGroup struct {
	ws workspace.Summary
	// sessions are the workspace's sessions; a session the list read has not
	// bound to a known workspace yet reaches the sidebar under the trailing
	// "Other sessions" header instead.
	sessions []session.Session
}

// wsGroups splits the session list by the workspace each session is bound
// to, in the workspaces' list order, and returns the sessions no known
// workspace claims.
func wsGroups(sessions []session.Session, workspaces []workspace.Summary) ([]wsGroup, []session.Session) {
	byWS := make(map[string]int, len(workspaces))
	groups := make([]wsGroup, 0, len(workspaces))
	for _, ws := range workspaces {
		byWS[ws.ID] = len(groups)
		groups = append(groups, wsGroup{ws: ws})
	}
	var other []session.Session
	for idx := range sessions {
		sess := &sessions[idx]
		i, ok := byWS[sess.WorkspaceID]
		if !ok {
			other = append(other, *sess)
			continue
		}
		groups[i].sessions = append(groups[i].sessions, *sess)
	}
	return groups, other
}

// layoutSidebarContent draws the workspace groups under the sidebar's top
// header: one collapsible section per workspace with its sessions, then the
// sessions no known workspace claims.
func (s *screens) layoutSidebarContent(env *kit.Env, gtx *layout.Context) layout.Dimensions {
	groups, other := wsGroups(s.sidebar.List(), s.workspaces.List())
	sections := make([]layout.FlexChild, 0, len(groups)+1)
	for i := range groups {
		group := groups[i]
		sections = append(sections, layout.Rigid(func(gtx layout.Context) layout.Dimensions {
			local := gtx
			return s.workspaceSection(env, &local, group)
		}))
	}
	if len(other) > 0 {
		sections = append(sections, layout.Rigid(func(gtx layout.Context) layout.Dimensions {
			local := gtx
			return layout.Inset{Top: theme.SpaceLG}.Layout(local, func(gtx layout.Context) layout.Dimensions {
				return s.otherSessionsSection(env, gtx, other)
			})
		}))
	}
	return layout.Flex{Axis: layout.Vertical}.Layout(*gtx, sections...)
}

// otherSessionsSection draws the trailing "Other sessions" section.
func (s *screens) otherSessionsSection(env *kit.Env, gtx layout.Context, other []session.Session) layout.Dimensions {
	header, _ := s.otherHeader.Layout(env, &gtx,
		&kit.SectionHeaderProps{Label: "Other sessions", Inset: theme.SpaceLG},
		func(gtx *layout.Context) layout.Dimensions {
			return layout.Flex{Axis: layout.Vertical}.Layout(*gtx, s.sessionRows(env, other)...)
		})
	return header
}

// workspaceSection draws one workspace: its header with the manage action
// and, folded under it, the workspace's sessions. While the manage menu of
// this workspace is open, the menu lays out anchored at the header's action.
func (s *screens) workspaceBadge(wsID string) string {
	if s.memory == nil {
		return ""
	}
	if n := s.memory.UnverifiedCount(wsID); n > 0 {
		return strconv.Itoa(n)
	}
	return ""
}

func (s *screens) workspaceSection(env *kit.Env, gtx *layout.Context, group wsGroup) layout.Dimensions {
	header := s.wsHeader(group.ws.ID)
	props := &kit.SectionHeaderProps{
		Label:       group.ws.Name,
		Icon:        kit.IconFolder,
		Inset:       theme.SpaceLG,
		Collapsible: true,
		Badge:       s.workspaceBadge(group.ws.ID),
		Action:      &kit.IconButtonProps{Icon: kit.IconEllipsis, Label: "Manage workspace"},
	}
	dims, ev := header.Layout(env, gtx, props, func(gtx *layout.Context) layout.Dimensions {
		// Sessions sit under the folder glyph, one step in from the header.
		return layout.Inset{Left: theme.SpaceXL}.Layout(*gtx, func(gtx layout.Context) layout.Dimensions {
			return layout.Flex{Axis: layout.Vertical}.Layout(gtx, s.sessionRows(env, group.sessions)...)
		})
	})
	if ev.ActionClick {
		s.wsMenuFor = group.ws.ID
		s.wsMenu.Open()
	}
	if s.wsMenu.IsOpen() && s.wsMenuFor == group.ws.ID {
		s.wsMenu.SetOpener(header.Tag())
		res, err := s.wsMenu.Layout(env, gtx, kit.MenuProps{Items: s.manageItems(group.ws), Anchor: s.wsMenuAnchor(gtx, dims.Size.Y)})
		if err != nil {
			s.fail(err)
		}
		s.chooseManage(group.ws, res.Chosen)
	}
	return dims
}

// wsMenuAnchor is the manage menu's anchor: the header's action button box,
// in the section's own coordinates.
func (s *screens) wsMenuAnchor(gtx *layout.Context, headerH int) image.Rectangle {
	btn := gtx.Dp(theme.ControlXS)
	x := gtx.Constraints.Max.X - gtx.Dp(theme.SpaceXS) - btn
	y := (headerH - btn) / 2
	return image.Rectangle{Min: image.Pt(x, y), Max: image.Pt(x+btn, y+btn)}
}

// wsHeader returns the workspace's section header state, building it on
// first use, and drops the states of workspaces the list no longer names.
func (s *screens) wsHeader(id string) *kit.SectionHeaderState {
	header, ok := s.wsHeaders[id]
	if !ok {
		header = kit.NewSectionHeaderState(true)
		s.wsHeaders[id] = header
	}
	return header
}

// pruneWorkspaceHeaders drops the header states of workspaces that left the
// list, so a deleted workspace's fold state does not outlive it.
func (s *screens) pruneWorkspaceHeaders() {
	known := map[string]bool{}
	for _, ws := range s.workspaces.List() {
		known[ws.ID] = true
	}
	for id := range s.wsHeaders {
		if !known[id] {
			delete(s.wsHeaders, id)
		}
	}
}

// wsMenuReview is the manage menu item that opens the policy card.
const (
	wsMenuReview   = "review"
	wsMenuMemory   = "memory"
	wsMenuSettings = "settings"
)

// manageItems builds the workspace's manage menu: the policy card first
// while a change waits, then Memory, then the workspace settings, then the
// per-root typed forms, then deletion.
func (s *screens) manageItems(ws workspace.Summary) []kit.MenuItem {
	items := make([]kit.MenuItem, 0, 5)
	det, hasDetail := s.workspaces.DetailFor(ws.ID)
	ready := hasDetail && det.ConfigHash != ""
	if ws.PendingPolicyConfirmation {
		items = append(items, kit.MenuItem{ID: wsMenuReview, Label: "Review policy change…", Disabled: !ready})
	}
	items = append(items, kit.MenuItem{ID: wsMenuMemory, Label: memLabelMemory})
	items = append(items, kit.MenuItem{ID: wsMenuSettings, Label: "Workspace settings…", Disabled: !ready})
	if ready && len(det.Roots) > 0 {
		sub := make([]kit.MenuItem, 0, 2*len(det.Roots))
		for _, r := range det.Roots {
			sub = append(sub, kit.MenuItem{ID: "edit:" + r.Name, Label: "Edit " + r.Name + "…"})
			sub = append(sub, kit.MenuItem{ID: "remove:" + r.Name, Label: "Remove " + r.Name + "…"})
		}
		items = append(items, kit.MenuItem{ID: "roots", Label: "Roots", Sub: sub})
	}
	items = append(items, kit.MenuItem{ID: "delete", Label: "Delete workspace…", Disabled: !ready})
	return items
}

// chooseManage acts on the manage menu's choice; an empty choice is a close
// or a stray click, which acts on nothing.
func (s *screens) chooseManage(ws workspace.Summary, chosen string) {
	if chosen == "" {
		return
	}
	s.wsMenuFor = ""
	det, hasDetail := s.workspaces.DetailFor(ws.ID)
	ready := hasDetail && det.ConfigHash != ""
	switch {
	case chosen == wsMenuReview:
		if !ready {
			s.fail(errDialogNeedsDetail)
			return
		}
		s.dlg.policy.openFor(&det)
	case chosen == wsMenuMemory:
		s.grid.openCompanion(SlotRef{Kind: KindMemory, ID: ws.ID})
	case chosen == wsMenuSettings:
		if !ready {
			s.fail(errDialogNeedsDetail)
			return
		}
		s.dlg.set.openFor(s, &det)
	case chosen == "delete":
		if !ready {
			s.fail(errDialogNeedsDetail)
			return
		}
		s.dlg.del.openFor(&det)
	case strings.HasPrefix(chosen, "edit:"):
		s.openRootEdit(det, ready, strings.TrimPrefix(chosen, "edit:"))
	case strings.HasPrefix(chosen, "remove:"):
		s.openRootRemove(det, ready, strings.TrimPrefix(chosen, "remove:"))
	}
}

// openRootEdit opens the root dialog on the named root of the detail.
func (s *screens) openRootEdit(det workspace.Detail, hasDetail bool, name string) {
	if !hasDetail {
		s.fail(errDialogNeedsDetail)
		return
	}
	for i := range det.Roots {
		if det.Roots[i].Name == name {
			s.dlg.root.openFor(&det, &det.Roots[i])
			return
		}
	}
}

// openRootRemove opens the remove-root confirm on the named root.
func (s *screens) openRootRemove(det workspace.Detail, hasDetail bool, name string) {
	if !hasDetail {
		s.fail(errDialogNeedsDetail)
		return
	}
	for i := range det.Roots {
		if det.Roots[i].Name == name {
			s.dlg.rmRoot.openFor(&det, det.Roots[i])
			return
		}
	}
}

// layoutPolicyBanner draws the sidebar's pending-policy banner, shown while
// any workspace waits for a policy decision; the action opens the first
// pending workspace's card.
func (s *screens) layoutPolicyBanner(env *kit.Env, gtx *layout.Context) layout.Dimensions {
	pending := ""
	for _, ws := range s.workspaces.List() {
		if ws.PendingPolicyConfirmation {
			pending = ws.ID
			break
		}
	}
	props := &kit.BannerProps{
		Kind:        kit.BannerWarning,
		Title:       "Policy change needs confirmation",
		Message:     "A workspace's policy changed outside Fugue; sessions there wait for your decision.",
		ActionLabel: "Review",
		Visible:     pending != "",
	}
	dims, ev, err := s.policyBanner.Layout(env, gtx, *props)
	if err != nil {
		s.fail(err)
	}
	if ev.ActionClicked && pending != "" {
		if det, ok := s.workspaces.DetailFor(pending); ok && det.ConfigHash != "" {
			s.dlg.policy.openFor(&det)
		} else {
			s.fail(errDialogNeedsDetail)
		}
	}
	return dims
}

// layoutSidebarPanel draws the Sidebar Island's contents (§5.3, FUG-93): a
// 32 dp header bar aligned with the slot headers, followed by the selected rail
// mode's list — workspaces and sessions for Chat, teams for Team, or modules
// for Modules — without utility rows.
func (s *screens) layoutSidebarPanel(gtx *layout.Context, env *kit.Env) layout.Dimensions {
	gtx.Constraints.Max.X = min(gtx.Constraints.Max.X, gtx.Dp(theme.SidebarWidth))
	return layout.Flex{Axis: layout.Vertical}.Layout(*gtx,
		layout.Rigid(func(gtx layout.Context) layout.Dimensions {
			local := gtx
			return s.layoutSidebarIslandHeader(env, &local)
		}),
		layout.Flexed(1, func(gtx layout.Context) layout.Dimensions {
			local := gtx
			switch s.grid.rail {
			case railChat:
				return layout.Flex{Axis: layout.Vertical}.Layout(local,
					layout.Rigid(func(gtx layout.Context) layout.Dimensions {
						bannerGtx := gtx
						return s.layoutPolicyBanner(env, &bannerGtx)
					}),
					layout.Rigid(func(gtx layout.Context) layout.Dimensions {
						insetGtx := gtx
						return layout.Inset{Top: theme.SpaceXS}.Layout(insetGtx, func(gtx layout.Context) layout.Dimensions {
							contentGtx := gtx
							return s.layoutSidebarContent(env, &contentGtx)
						})
					}),
				)
			case railTeam:
				return s.layoutTeamsSidebar(&local, env)
			case railModules:
				return s.layoutSidebarSoon(env, &local, modulesLabel, "Registered modules list here in install order.")
			}
			return layout.Dimensions{}
		}),
	)
}

func (s *screens) layoutSidebarIslandHeader(env *kit.Env, gtx *layout.Context) layout.Dimensions {
	w := gtx.Constraints.Max.X
	h := gtx.Dp(theme.SlotHeaderHeight)
	if w <= 0 || h <= 0 {
		return layout.Dimensions{}
	}
	title := "Workspaces"
	switch s.grid.rail {
	case railChat:
	case railTeam:
		title = teamLabel
	case railModules:
		title = modulesLabel
	}
	c := env.Th.Chrome()
	padL := gtx.Dp(theme.SpaceMD)
	padR := gtx.Dp(theme.SpaceXS)
	btnSize := gtx.Dp(theme.ControlXS)
	hasAdd := s.grid.rail == railChat
	rightW := 0
	if hasAdd {
		rightW = btnSize
	}
	titleH := gtx.Sp(theme.TypeSmall().Line)
	titleMaxW := max(w-padL-padR-rightW-gtx.Dp(theme.SpaceXS), 0)
	if titleMaxW > 0 {
		env.Offset(gtx, image.Pt(padL, max((h-titleH)/2, 0)), func(gtx *layout.Context) {
			local := *gtx
			local.Constraints = layout.Constraints{Max: image.Pt(titleMaxW, titleH)}
			kit.Label(env, &local, theme.TypeSmall(), c.Fg, title)
		})
	}
	if hasAdd && w >= padL+rightW+padR {
		env.Offset(gtx, image.Pt(w-padR-btnSize, max((h-btnSize)/2, 0)), func(gtx *layout.Context) {
			local := *gtx
			props := kit.IconButtonProps{Icon: kit.IconPlus, Label: "New workspace", Variant: kit.IconButtonGhost, Size: kit.SizeXS}
			clicked, err := s.wsAddBtn.Layout(env, &local, &props)
			s.fail(err)
			if clicked {
				s.dlg.create.open(s)
			}
		})
	}
	line := max(gtx.Dp(theme.Hairline), 1)
	paint.FillShape(gtx.Ops, c.BorderSubtle, clip.Rect(image.Rect(0, h-line, w, h)).Op())
	return layout.Dimensions{Size: image.Pt(w, h)}
}

// layoutSidebarSoon is a rail's sidebar before its screens land.
func (s *screens) layoutSidebarSoon(env *kit.Env, gtx *layout.Context, title, desc string) layout.Dimensions {
	dims, _, err := s.slotSoonSidebar.Layout(env, gtx, &kit.EmptyStateProps{Icon: kit.IconHelp, Title: title, Description: desc})
	s.fail(err)
	return dims
}
