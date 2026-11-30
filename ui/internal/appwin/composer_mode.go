package appwin

import (
	"image"
	"slices"
	"strings"

	"gioui.org/layout"

	"github.com/syurodev/fugue/pkg/client"

	"github.com/syurodev/fugue/ui/internal/kit"
	"github.com/syurodev/fugue/ui/internal/session"
)

// The permission mode chip (desktop-app §5.7, FUG-134) sits after the model
// chip. It names each vendor's own modes, starts a draft in the chosen one,
// switches a running session, and always shows the mode the vendor reports: a
// switch is pending until the vendor confirms it.

const (
	modeChipIdx        = 1
	modeMenuPrefix     = "mode:"
	modePendingSuffix  = "· pending"
	modeUnreportedText = "Mode"

	labelVendorDefaultMode = "Vendor default"
	modeFixedTooltip       = "This vendor cannot change the mode of a running session"
	modeNotRunningTooltip  = "The session is not running"
	modeAutoTooltip        = "Auto-approves actions; the vendor decides what still asks."
	modeChangeTooltip      = "Permission mode — click to change"
)

// autoTooltip is the row tooltip of an auto-approving mode, the same words as
// the chip's.
func autoTooltip(autoApproves bool) string {
	if autoApproves {
		return modeAutoTooltip
	}
	return ""
}

// pendingMode is a switch posted and not yet confirmed by the vendor.
type pendingMode struct{ mode, cmdID string }

// hasModes reports whether the vendor's probed capability lists permission
// modes, which is what makes the chip appear in a draft.
func (c *composer) hasModes(vendor string) bool {
	return len(c.caps[vendor].PermissionModeOptions) > 0 || len(c.caps[vendor].PermissionModes) > 0
}

// modeOptions is the vendor's selectable modes: the capability's list, cut to
// the ones this session advertises when the vendor lists them per session.
func (c *composer) modeOptions(vendor string, available []string) []client.PermissionModeOption {
	capab := c.caps[vendor]
	opts := capab.PermissionModeOptions
	if len(opts) == 0 {
		for _, id := range capab.PermissionModes {
			opts = append(opts, client.PermissionModeOption{ID: id, Label: id})
		}
	}
	if len(available) == 0 {
		return opts
	}
	out := make([]client.PermissionModeOption, 0, len(opts))
	for _, o := range opts {
		if slices.Contains(available, o.ID) {
			out = append(out, o)
		}
	}
	return out
}

// modeLabel is the vendor's name for a mode and whether the vendor
// auto-approves in it. A mode outside the list is shown as the vendor reported
// it, without a warning.
func (c *composer) modeLabel(vendor, mode string) (label string, autoApproves bool) {
	for _, o := range c.caps[vendor].PermissionModeOptions {
		if o.ID == mode {
			return o.Label, o.AutoApproves
		}
	}
	return mode, false
}

func (c *composer) offersMode(vendor string, available []string, mode string) bool {
	return mode != "" && slices.ContainsFunc(c.modeOptions(vendor, available), func(o client.PermissionModeOption) bool { return o.ID == mode })
}

// modeSwitchable reports whether a running session can take a mode change: the
// vendor switches a running session and the session is alive.
func (c *composer) modeSwitchable(sess *session.Session) bool {
	live := sess.State != stateClosed && sess.State != stateDetached && sess.State != stateStarting
	return c.caps[sess.Vendor].PermissionModeSwitch != "" && live
}

// showsSessionMode reports whether a started session shows the chip: the vendor
// reports a mode or lists modes to switch to.
func (c *composer) showsSessionMode(sess *session.Session) bool {
	return sess.PermissionMode != "" || c.hasModes(sess.Vendor)
}

// pendingModeOf returns the switch awaiting the vendor's confirmation, and
// drops it once the vendor reports that mode or the session ended.
func (c *composer) pendingModeOf(sess *session.Session) (pendingMode, bool) {
	p, ok := c.modePending[sess.ID]
	if !ok {
		return pendingMode{}, false
	}
	if sess.PermissionMode == p.mode || sess.State == stateClosed || sess.State == stateDetached {
		delete(c.modePending, sess.ID)
		return pendingMode{}, false
	}
	return p, true
}

// sessionModeMenuItems is the running session's menu: the vendor's modes with
// a check on the one it reports. A reported mode outside the list is shown
// first, disabled and checked, so it is never selectable.
func (c *composer) sessionModeMenuItems(sess *session.Session) []kit.MenuItem {
	opts := c.modeOptions(sess.Vendor, sess.AvailablePermissionModes)
	items := make([]kit.MenuItem, 0, len(opts)+2)
	if sess.PermissionMode != "" && !slices.ContainsFunc(opts, func(o client.PermissionModeOption) bool { return o.ID == sess.PermissionMode }) {
		items = append(items, kit.MenuItem{ID: modeMenuPrefix + sess.PermissionMode, Label: sess.PermissionMode, Icon: kit.IconCheck, Disabled: true}, kit.MenuSeparator())
	}
	for _, o := range opts {
		item := kit.MenuItem{ID: modeMenuPrefix + o.ID, Label: o.Label, Warning: o.AutoApproves, Tooltip: autoTooltip(o.AutoApproves)}
		if o.ID == sess.PermissionMode {
			item.Icon = kit.IconCheck
		}
		items = append(items, item)
	}
	return items
}

// sessionModeChipProps is the chip of a started session. A pending switch shows
// the asked mode marked pending; otherwise the chip shows what the vendor
// reports.
func (c *composer) sessionModeChipProps(sess *session.Session) *kit.ComposerChipProps {
	shown, suffix := sess.PermissionMode, ""
	pending, isPending := c.pendingModeOf(sess)
	if isPending {
		shown, suffix = pending.mode, modePendingSuffix
	}
	label := modeUnreportedText
	warn := false
	if shown != "" {
		label, warn = c.modeLabel(sess.Vendor, shown)
	}
	props := &kit.ComposerChipProps{Icon: kit.IconLock, Label: label, Suffix: suffix, Warning: warn}
	interactive := c.modeSwitchable(sess)
	props.ReadOnly = !interactive
	if interactive {
		props.TrailingIcon = kit.IconChevronsUpDown
	}
	props.Tooltip = sessionModeTooltip(sess.Vendor, warn, isPending, interactive, c.caps[sess.Vendor].PermissionModeSwitch != "")
	return props
}

func sessionModeTooltip(vendor string, warn, pending, interactive, vendorSwitches bool) string {
	var parts []string
	if pending {
		parts = append(parts, "Waiting for "+vendorDisplayName(vendor)+" to confirm")
	}
	if warn {
		parts = append(parts, modeAutoTooltip)
	}
	switch {
	case interactive && len(parts) == 0:
		parts = append(parts, modeChangeTooltip)
	case !interactive && !vendorSwitches:
		parts = append(parts, modeFixedTooltip)
	case !interactive:
		parts = append(parts, modeNotRunningTooltip)
	}
	return strings.Join(parts, " · ")
}

// requestMode posts a switch of a running session. A mode the vendor does not
// offer for the session never leaves the app, and a second switch waits for the
// first to be confirmed.
func (c *composer) requestMode(_ *screens, sess *session.Session, mode string) {
	if !c.modeSwitchable(sess) || !c.offersMode(sess.Vendor, sess.AvailablePermissionModes, mode) || mode == sess.PermissionMode {
		return
	}
	if _, busy := c.pendingModeOf(sess); busy {
		return
	}
	c.stateFor(sess.ID).lastErr = ""
	c.modePending[sess.ID] = pendingMode{mode: mode, cmdID: c.poster.SetSessionMode(sess.ID, mode)}
}

// modePosted folds the host's answer to a switch. A refusal drops the pending
// mode and says so; a confirmed answer records the mode the vendor reports; an
// answer that holds the switch for the vendor's next turn stays pending until
// the vendor's own report of the mode arrives on the session topic.
func (c *composer) modePosted(sc *screens, p *session.PostResult) {
	pending, ok := c.modePending[p.Session]
	if !ok || pending.cmdID != p.CommandID {
		return
	}
	if p.Err != nil {
		delete(c.modePending, p.Session)
		c.stateFor(p.Session).lastErr = hostErrorMessage(p.Err)
		return
	}
	answered := p.StartedSession
	if answered.PermissionMode != "" {
		sc.sidebar.SetPermissionMode(p.Session, answered.PermissionMode)
	}
	if answered.PendingPermissionMode == "" {
		delete(c.modePending, p.Session)
	}
}

// chooseDraftMode picks the draft's mode; the empty mode keeps the vendor's
// default. A mode the vendor does not list is ignored.
func (c *composer) chooseDraftMode(mode string) {
	d := c.draft
	if mode != "" && !c.offersMode(d.vendor, nil, mode) {
		return
	}
	d.mode = mode
	d.touched = true
}

func (c *composer) draftModeMenuItems() []kit.MenuItem {
	d := c.draft
	first := kit.MenuItem{ID: modeMenuPrefix, Label: labelVendorDefaultMode}
	if d.mode == "" {
		first.Icon = kit.IconCheck
	}
	opts := c.modeOptions(d.vendor, nil)
	items := make([]kit.MenuItem, 0, len(opts)+1)
	items = append(items, first)
	for _, o := range opts {
		item := kit.MenuItem{ID: modeMenuPrefix + o.ID, Label: o.Label, Warning: o.AutoApproves, Tooltip: autoTooltip(o.AutoApproves)}
		if o.ID == d.mode {
			item.Icon = kit.IconCheck
		}
		items = append(items, item)
	}
	return items
}

func (c *composer) draftModeChipProps(disabled bool) *kit.ComposerChipProps {
	d := c.draft
	label, warn := labelVendorDefaultMode, false
	if d.mode != "" {
		label, warn = c.modeLabel(d.vendor, d.mode)
	}
	tooltip := modeChangeTooltip
	if warn {
		tooltip = modeAutoTooltip
	}
	return &kit.ComposerChipProps{
		Icon: kit.IconLock, Label: label, Warning: warn, Tooltip: tooltip,
		TrailingIcon: kit.IconChevronsUpDown, Active: d.modeMenu.IsOpen(), Disabled: disabled,
	}
}

// layoutDraftModeMenu draws the draft's mode menu and applies a choice.
func (c *composer) layoutDraftModeMenu(env *kit.Env, gtx *layout.Context, sc *screens) {
	d := c.draft
	res, err := d.modeMenu.Layout(env, gtx, kit.MenuProps{Items: c.draftModeMenuItems(), Anchor: d.modeAnchor})
	if err != nil {
		sc.fail(err)
	}
	if mode, ok := strings.CutPrefix(res.Chosen, modeMenuPrefix); ok && res.Chosen != "" {
		c.chooseDraftMode(mode)
	}
}

// layoutSessionModeMenu draws a started session's mode menu at the chip and
// posts a choice; the chip's own result opens and closes it.
func (c *composer) layoutSessionModeMenu(env *kit.Env, gtx *layout.Context, sc *screens, sess *session.Session, cs *sessionChipSet, anchor image.Rectangle) {
	if !c.modeSwitchable(sess) {
		cs.modeMenu.Close()
		return
	}
	res, err := cs.modeMenu.Layout(env, gtx, kit.MenuProps{Items: c.sessionModeMenuItems(sess), Anchor: anchor})
	if err != nil {
		sc.fail(err)
	}
	if mode, ok := strings.CutPrefix(res.Chosen, modeMenuPrefix); ok && res.Chosen != "" {
		c.requestMode(sc, sess, mode)
	}
}

// toggleSessionModeMenu opens or closes the started session's mode menu.
func (cs *sessionChipSet) toggleModeMenu() {
	if cs.modeMenu.IsOpen() {
		cs.modeMenu.Close()
		return
	}
	cs.modeMenu.Open()
}
