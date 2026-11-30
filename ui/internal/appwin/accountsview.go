package appwin

import (
	"time"

	"gioui.org/layout"

	"github.com/syurodev/fugue/pkg/client"

	"github.com/syurodev/fugue/ui/internal/accounts"
	"github.com/syurodev/fugue/ui/internal/cmdid"
	"github.com/syurodev/fugue/ui/internal/hostconn"
	"github.com/syurodev/fugue/ui/internal/kit"
	"github.com/syurodev/fugue/ui/internal/theme"
)

type accountCardWidgets struct {
	card          *kit.CardState
	stateTag      *kit.TagState
	loginBtn      *kit.ButtonState
	retryBtn      *kit.ButtonState
	cancelBtn     *kit.ButtonState
	dismissBtn    *kit.ButtonState
	submitCodeBtn *kit.ButtonState
	codeField     *kit.TextFieldState
	loginTag      *kit.TagState
	progress      map[string]*kit.ProgressState
	rowHover      map[string]*windowRowHover
	linkButtons   map[string]*kit.ButtonState
	headerH       int
}

// accountsView owns the vendor accounts, F9.10 quota windows, and CLI login
// flow pane (F10.5c, F10.22, desktop-app v0.8 §5.5). Until F10.20's slot grid
// lands, it occupies the right pane when selected from the sidebar or toggled
// with Ctrl/Cmd+Shift+A.
type accountsView struct {
	// refreshing is a check of every vendor in flight; checking holds the
	// vendors with a single-vendor check (Retry) in flight.
	refreshing       bool
	checking         map[string]bool
	drawn, wasDrawn  bool
	listErr          string
	openErr          string
	openURL          func(string) error
	newCodeCommandID func() string

	empty     *kit.EmptyStateState
	errBanner *kit.BannerState
	scroll    *kit.ScrollAreaState
	cards     map[string]*accountCardWidgets
}

func newAccountsView() *accountsView {
	return &accountsView{
		openURL:          openHTTPSURL,
		newCodeCommandID: cmdid.New(),
		empty:            kit.NewEmptyStateState(),
		errBanner:        kit.NewBannerState(),
		scroll:           kit.NewScrollAreaState(),
		cards:            map[string]*accountCardWidgets{},
		checking:         map[string]bool{},
	}
}

// beginFrame rotates the drawn marker, so layout can tell the frame that
// opens the pane from the frames that keep it open.
func (v *accountsView) beginFrame() {
	v.wasDrawn, v.drawn = v.drawn, false
}

func (v *accountsView) widgetsFor(vendor string) *accountCardWidgets {
	if w, ok := v.cards[vendor]; ok {
		return w
	}
	w := &accountCardWidgets{
		card:          kit.NewCardState(),
		stateTag:      kit.NewTagState(),
		loginBtn:      kit.NewButtonState(),
		retryBtn:      kit.NewButtonState(),
		cancelBtn:     kit.NewButtonState(),
		dismissBtn:    kit.NewButtonState(),
		submitCodeBtn: kit.NewButtonState(),
		codeField:     kit.NewTextFieldState(),
		loginTag:      kit.NewTagState(),
		progress:      map[string]*kit.ProgressState{},
		rowHover:      map[string]*windowRowHover{},
		linkButtons:   map[string]*kit.ButtonState{},
	}
	v.cards[vendor] = w
	return w
}

func (s *screens) applyAccountTopicDelivery(
	u hostconn.Update,
	applySnap func(string, []byte) error,
	applyEv func(string, []byte) error,
) {
	prevInc := s.accounts.Incarnation()
	if u.Snapshot != nil {
		s.fail(applySnap(u.Snapshot.Incarnation, u.Snapshot.State))
		if prevInc != "" && u.Snapshot.Incarnation != "" && prevInc != u.Snapshot.Incarnation && s.accountsWorker != nil {
			req := accounts.Request{Kind: accounts.OpListAccounts}
			s.accountsWorker.Do(&req)
		}
		return
	}
	if u.Event != nil {
		s.fail(applyEv(u.Event.Type, u.Event.Payload))
	}
}

func (s *screens) applyQuotaDelivery(u hostconn.Update) {
	s.applyAccountTopicDelivery(u, s.accounts.ApplyQuotaSnapshot, s.accounts.ApplyQuotaEvent)
}

func (s *screens) applyLoginDelivery(u hostconn.Update) {
	s.applyAccountTopicDelivery(u, s.accounts.ApplyLoginSnapshot, s.accounts.ApplyLoginEvent)
}

func (s *screens) applyAccountsResults(results []accounts.Result) {
	for i := range results {
		res := &results[i]
		switch res.Kind {
		case accounts.OpListAccounts, accounts.OpCheckAccounts:
			if res.Kind == accounts.OpCheckAccounts {
				s.accountsView.finishCheck(res.Vendor)
			}
			if res.Err != nil {
				s.accountsView.listErr = res.Err.Error()
				continue
			}
			s.accountsView.listErr = ""
			s.accounts.ApplyListAccounts(res.Incarnation, res.Accounts)
		case accounts.OpStartLogin:
			s.accounts.ApplyStartLoginResult(res)
		case accounts.OpCancelLogin:
			s.accounts.ApplyCancelLoginResult(res)
		case accounts.OpSubmitLoginCode:
			s.accounts.ApplySubmitLoginCodeResult(res)
		}
	}
}

// finishCheck ends the in-flight check of vendor, or of every vendor for "".
func (v *accountsView) finishCheck(vendor string) {
	if vendor == "" {
		v.refreshing = false
		return
	}
	delete(v.checking, vendor)
}

// requestRefreshAccounts checks every vendor's login. The old chips stay until
// the host answers; only the Refresh icon spins.
func (s *screens) requestRefreshAccounts() {
	if s.accountsWorker == nil || s.accountsView.refreshing {
		return
	}
	s.accountsView.refreshing = true
	req := accounts.Request{Kind: accounts.OpCheckAccounts}
	s.accountsWorker.Do(&req)
}

// requestCheckVendor checks one vendor's login, for the Retry button.
func (s *screens) requestCheckVendor(vendor string) {
	if s.accountsWorker == nil || s.accountsView.checking[vendor] {
		return
	}
	s.accountsView.checking[vendor] = true
	req := accounts.Request{Kind: accounts.OpCheckAccounts, Vendor: vendor}
	s.accountsWorker.Do(&req)
}

// checkOnOpen checks every vendor when the pane opens, if the newest check is
// older than accountStaleAfter. It runs on the frame that opens the pane only,
// so a failed check never re-runs by itself.
func (v *accountsView) checkOnOpen(sc *screens, now time.Time) {
	v.drawn = true
	if v.wasDrawn || !accountsStale(sc.accounts.NewestCheck(), now) {
		return
	}
	sc.requestRefreshAccounts()
}

func (v *accountsView) layout(gtx *layout.Context, env *kit.Env, sc *screens) {
	v.checkOnOpen(sc, gtx.Now)
	layoutSlotContent(gtx, env, func(gtx *layout.Context) layout.Dimensions {
		return v.layoutBody(gtx, env, sc)
	})
}

func (v *accountsView) layoutBody(gtx *layout.Context, env *kit.Env, sc *screens) layout.Dimensions {
	bannerErr := v.listErr
	if bannerErr == "" {
		bannerErr = v.openErr
	}
	accs := sc.accounts.Accounts()
	if !sc.accounts.HasSnapshot() && len(accs) == 0 {
		return v.layoutEmpty(gtx, env, sc, bannerErr)
	}
	children := make([]layout.FlexChild, 0, len(accs)*2+2)
	if bannerErr != "" {
		children = append(children, v.rigidBanner(env, sc, bannerErr), spacerH(theme.SpaceSM))
	}
	for i := range accs {
		acc := accs[i]
		children = append(children, rigidWidget(func(gtx *layout.Context) layout.Dimensions {
			return v.layoutAccountCard(gtx, env, sc, &acc)
		}))
		if i < len(accs)-1 {
			children = append(children, spacerH(theme.SpaceMD))
		}
	}
	return v.scroll.Layout(env, gtx, kit.ScrollAreaProps{Axis: layout.Vertical}, func(gtx *layout.Context) layout.Dimensions {
		return layout.Flex{Axis: layout.Vertical}.Layout(*gtx, children...)
	})
}

func (v *accountsView) layoutEmpty(gtx *layout.Context, env *kit.Env, sc *screens, bannerErr string) layout.Dimensions {
	primary := ""
	if sc.accountsWorker != nil {
		primary = "Refresh"
	}
	var children []layout.FlexChild
	if bannerErr != "" {
		children = append(children, v.rigidBanner(env, sc, bannerErr), spacerH(theme.SpaceMD))
	}
	children = append(children, layout.Flexed(1, func(gtx layout.Context) layout.Dimensions {
		return layout.Center.Layout(gtx, func(gtx layout.Context) layout.Dimensions {
			local := gtx
			dims, ev, err := v.empty.Layout(env, &local, &kit.EmptyStateProps{
				Icon:          kit.IconHelp,
				Title:         "Account status unknown",
				Description:   "Refresh to read vendor login status and rate-limit windows from the host.",
				PrimaryAction: primary,
			})
			sc.fail(err)
			if ev.PrimaryClicked {
				sc.requestRefreshAccounts()
			}
			return dims
		})
	}))
	return layout.Flex{Axis: layout.Vertical}.Layout(*gtx, children...)
}

func (v *accountsView) rigidBanner(env *kit.Env, sc *screens, msg string) layout.FlexChild {
	return rigidWidget(func(gtx *layout.Context) layout.Dimensions {
		dims, _, err := v.errBanner.Layout(env, gtx, kit.BannerProps{
			Kind: kit.BannerDanger, Title: "Accounts error", Message: msg, Visible: true,
		})
		sc.fail(err)
		return dims
	})
}

// The account card's padding and the gap under its header (desktop-app §5.5:
// vendor name space.md above the first line row). Named so the hover tests
// derive row positions from the same values the layout uses.
const (
	accountCardPadding = theme.SpaceLG
	accountHeaderGap   = theme.SpaceMD
)

func (v *accountsView) layoutAccountCard(gtx *layout.Context, env *kit.Env, sc *screens, acc *client.Account) layout.Dimensions {
	w := v.widgetsFor(acc.Vendor)
	chip := accountLoginChip(acc, gtx.Now, v.refreshing || v.checking[acc.Vendor], v.listErr != "")
	local := *gtx
	local.Constraints.Min.X = local.Constraints.Max.X
	dims, _, err := w.card.Layout(env, &local, kit.CardProps{Padding: accountCardPadding}, func(gtx layout.Context) layout.Dimensions {
		children := []layout.FlexChild{
			rigidWidget(func(gtx *layout.Context) layout.Dimensions {
				d := v.layoutCardHeader(gtx, env, sc, w, acc, &chip)
				w.headerH = d.Size.Y
				return d
			}),
			spacerH(accountHeaderGap),
		}
		if chip.Hint != "" {
			children = append(children, rigidWidget(func(gtx *layout.Context) layout.Dimensions {
				tok, col := accountWindowLabelStyle(env.Th)
				return kit.Paragraph(env, gtx, tok, col, chip.Hint)
			}))
		} else {
			children = append(children, layoutQuotaWindows(env, w, acc, gtx.Now)...)
		}
		if login, ok := sc.accounts.Login(acc.Vendor); ok && (login.Active() || login.State == client.LoginStateFailed) {
			children = append(children, v.layoutLoginSection(env, sc, w, acc.Vendor, &login)...)
		}
		return layout.Flex{Axis: layout.Vertical}.Layout(gtx, children...)
	})
	sc.fail(err)
	return dims
}

func (v *accountsView) layoutCardHeader(gtx *layout.Context, env *kit.Env, sc *screens, w *accountCardWidgets, acc *client.Account, chip *loginChip) layout.Dimensions {
	vendorTok, vendorCol := accountVendorNameStyle(env.Th)
	items := []kit.FlowItem{
		flowTitle(env, gtx, vendorTok, vendorCol, acc.Vendor),
	}
	items = append(items, flowTag(env, gtx, sc.fail, w.stateTag, chip.Tag))
	if txt := checkedLabel(acc, gtx.Now); txt != "" {
		tok, col := accountWindowLabelStyle(env.Th)
		items = append(items, atEnd(kit.FlowItem{
			Size: kit.MeasureLabel(env, gtx, tok, txt),
			Draw: func(g *layout.Context) { kit.Label(env, g, tok, col, txt) },
		}))
	}
	if act, ok := v.headerAction(gtx, env, sc, w, acc, chip); ok {
		items = append(items, atEnd(act))
	}
	return flowHeader(gtx, items...)
}

// headerAction is the one button at the end of the card header: Cancel while a
// login runs, else Retry for a failed check, else Sign in when sign-in is needed.
func (v *accountsView) headerAction(gtx *layout.Context, env *kit.Env, sc *screens, w *accountCardWidgets, acc *client.Account, chip *loginChip) (kit.FlowItem, bool) {
	login, hasLogin := sc.accounts.Login(acc.Vendor)
	switch {
	case hasLogin && login.Active():
		return flowButton(env, gtx, sc.fail, w.cancelBtn, kit.ButtonProps{
			Text: labelCancel, Variant: kit.Danger, Size: kit.SizeSM, Busy: login.Cancelling, Disabled: sc.accountsWorker == nil,
		}, func() {
			if sc.accountsWorker == nil {
				return
			}
			sc.accounts.BeginCancelLogin(acc.Vendor)
			req := accounts.Request{Kind: accounts.OpCancelLogin, Vendor: acc.Vendor}
			sc.accountsWorker.Do(&req)
		}), true
	case chip.Retry:
		return flowButton(env, gtx, sc.fail, w.retryBtn, kit.ButtonProps{
			Text: "Retry", Variant: kit.Secondary, Size: kit.SizeSM,
			Busy: v.checking[acc.Vendor], Disabled: sc.accountsWorker == nil,
		}, func() { sc.requestCheckVendor(acc.Vendor) }), true
	case chip.SignIn:
		return flowButton(env, gtx, sc.fail, w.loginBtn, kit.ButtonProps{
			Text: signInButtonLabel(hasLogin, &login), Variant: kit.Secondary, Size: kit.SizeSM, Disabled: sc.accountsWorker == nil,
		}, func() {
			if sc.accountsWorker == nil || sc.accounts.IsLoginRunning(acc.Vendor) {
				return
			}
			sc.accounts.BeginStartLogin(acc.Vendor)
			req := accounts.Request{Kind: accounts.OpStartLogin, Vendor: acc.Vendor}
			sc.accountsWorker.Do(&req)
		}), true
	default:
		return kit.FlowItem{}, false
	}
}

func signInButtonLabel(hasLogin bool, login *accounts.LoginEntry) string {
	if hasLogin && login.State == client.LoginStateFailed {
		return claudeSignInAgainLabel
	}
	return "Sign in"
}
