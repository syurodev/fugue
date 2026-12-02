package app

import (
	"cmp"
	"context"
	"math"
	"slices"
	"strings"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const (
	// maxTaskTools caps ToolUsage entries per task (FUG-164).
	maxTaskTools = 64
	// maxToolNameBytes bounds a normalized tool name.
	maxToolNameBytes = 64
	// maxTaskNameRunes bounds the short task name derived from the goal.
	maxTaskNameRunes = 80
	// usageCurrency is the currency of vendor-reported prices (USD).
	usageCurrency = "USD"
	// minorPerMajor converts the vendor's USD price to cents.
	minorPerMajor = 100
	// maxCostCents bounds the converted price well inside int64, so the
	// float-to-integer conversion can never overflow.
	maxCostCents    = 1e15
	toolKindBuiltin = "builtin"
	toolKindMCP     = "mcp"
)

// UsageView is the token and cost usage of a task or team. CostMinor is
// integer minor units of Currency; both are zero/empty when no price is
// reported (subscription accounts).
type UsageView struct {
	InputTokens  int64
	OutputTokens int64
	CachedTokens int64
	CostMinor    int64
	Currency     string
}

// ToolUsageView counts one tool or MCP tool a task called; the name is the
// normalized tool name only.
type ToolUsageView struct {
	Name  string
	Kind  string
	Calls uint32
}

// AccountUsageEstimateView estimates one vendor account's load for the team
// (DA-E07): the account's worst quota window, whether it is at the host quota
// gate, and what the team's tasks on it cost so far.
type AccountUsageEstimateView struct {
	Vendor                 string
	AccountID              string
	EstimatedQuotaFraction float64
	NearQuota              bool
	EstimatedCostMinor     int64
	Currency               string
}

// SetAccounts wires the account service the team read model estimates quota
// from; nil leaves estimated usage empty.
func (s *TasksService) SetAccounts(accounts *AccountsService) {
	s.board.accounts = accounts
}

// usageFromTotals converts stored session totals; a positive vendor price
// becomes integer cents, never a float on the wire.
func usageFromTotals(t *vendorstore.SessionUsageTotals) UsageView {
	u := UsageView{InputTokens: t.InputTokens, OutputTokens: t.OutputTokens, CachedTokens: t.CacheTokens}
	if t.Cost > 0 && !math.IsInf(t.Cost, 0) && !math.IsNaN(t.Cost) {
		cents := math.Round(t.Cost * minorPerMajor)
		if cents <= maxCostCents {
			u.CostMinor = int64(cents)
			u.Currency = usageCurrency
		}
	}
	return u
}

// addSaturating adds two non-negative totals and stops at math.MaxInt64
// instead of wrapping negative, as internal/kernel/budget.go does.
func addSaturating(a, b int64) int64 {
	if a > math.MaxInt64-b {
		return math.MaxInt64
	}
	return a + b
}

// sumUsage adds the tasks' usage. Cost is summed only when every priced task
// shares one currency; mixed currencies keep the token sums and no price.
func sumUsage(nodes []TaskNodeView) UsageView {
	var total UsageView
	currency, mixed := "", false
	for i := range nodes {
		u := &nodes[i].Usage
		total.InputTokens = addSaturating(total.InputTokens, u.InputTokens)
		total.OutputTokens = addSaturating(total.OutputTokens, u.OutputTokens)
		total.CachedTokens = addSaturating(total.CachedTokens, u.CachedTokens)
		if u.Currency == "" {
			continue
		}
		if currency != "" && currency != u.Currency {
			mixed = true
		}
		currency = u.Currency
		total.CostMinor = addSaturating(total.CostMinor, u.CostMinor)
	}
	if mixed || currency == "" {
		return UsageView{InputTokens: total.InputTokens, OutputTokens: total.OutputTokens, CachedTokens: total.CachedTokens}
	}
	total.Currency = currency
	return total
}

// normalizeToolName validates a recorded tool name for the wire: a bounded
// identifier made of letters, digits and `_ . : -`. Anything else (paths,
// arguments, free text) is dropped rather than shown (INV-09).
func normalizeToolName(raw string) (name, kind string, ok bool) {
	if raw == "" || len(raw) > maxToolNameBytes {
		return "", "", false
	}
	for i := range len(raw) {
		if !isToolNameByte(raw[i]) {
			return "", "", false
		}
	}
	if strings.HasPrefix(raw, "mcp__") || strings.HasPrefix(raw, "mcp:") {
		return raw, toolKindMCP, true
	}
	return raw, toolKindBuiltin, true
}

func isToolNameByte(c byte) bool {
	switch {
	case c >= 'a' && c <= 'z', c >= 'A' && c <= 'Z', c >= '0' && c <= '9':
		return true
	default:
		return c == '_' || c == '.' || c == ':' || c == '-'
	}
}

// aggregateTools turns per-name counts into the deterministic wire list:
// most-called first, name order on ties, at most maxTaskTools entries.
func aggregateTools(counts []vendorstore.ToolCallCount) []ToolUsageView {
	out := make([]ToolUsageView, 0, len(counts))
	for i := range counts {
		name, kind, ok := normalizeToolName(counts[i].Name)
		if !ok {
			continue
		}
		out = append(out, ToolUsageView{Name: name, Kind: kind, Calls: clampUint32(int(min(counts[i].Calls, math.MaxInt32)))})
	}
	slices.SortFunc(out, func(a, b ToolUsageView) int {
		if c := cmp.Compare(b.Calls, a.Calls); c != 0 {
			return c
		}
		return strings.Compare(a.Name, b.Name)
	})
	if len(out) > maxTaskTools {
		out = out[:maxTaskTools]
	}
	return out
}

// taskName derives the short task name from the first line of the sealed
// goal, so it is sealed with the goal (INV-09).
func taskName(goal string) string {
	line, _, _ := strings.Cut(strings.TrimSpace(goal), "\n")
	line = strings.TrimSpace(line)
	if utf8.RuneCountInString(line) <= maxTaskNameRunes {
		return line
	}
	return string([]rune(line)[:maxTaskNameRunes])
}

// attachTaskMetrics fills the metadata-only usage, tool, span and timing
// fields of every node; none of them carries user text, paths, arguments or
// secrets, so they are served while the vault is locked. Session metrics come
// from the sequence-keyed cache, so a refresh with nothing new reads no
// transcript rows.
func (s *TasksService) attachTaskMetrics(ctx context.Context, teamID string, view *TeamView, tasks []vendorstore.TaskRecord) error {
	starts, err := s.store.TeamTaskStartTimes(ctx, teamID)
	if err != nil {
		return boundaryError("read task start times", err)
	}
	var sessionIDs []string
	for i := range view.Tasks {
		if id := view.Tasks[i].SessionID; id != "" {
			sessionIDs = append(sessionIDs, id)
		}
	}
	metrics, err := s.sessionMetricsFor(ctx, sessionIDs)
	if err != nil {
		return err
	}
	budget := spansPerTask(len(sessionIDs))
	for i := range view.Tasks {
		node := &view.Tasks[i]
		node.StartedAt = starts[node.TaskID]
		node.EndedAt = tasks[i].EndedAt
		m, ok := metrics[node.SessionID]
		if !ok {
			continue
		}
		node.Usage, node.Tools, node.ToolCallCount = m.usage, m.tools, m.calls
		node.ToolSpans = m.spans[max(0, len(m.spans)-budget):]
	}
	view.TotalUsage = sumUsage(view.Tasks)
	view.EstimatedUsage = s.estimateAccountUsage(view)
	return nil
}

// estimateAccountUsage lists, per vendor the team's tasks use, each registered
// account with its worst quota window, whether it is at the host quota gate,
// and the cost the team's tasks on it have drawn so far (DA-E07).
func (s *TasksService) estimateAccountUsage(view *TeamView) []AccountUsageEstimateView {
	if s.board.accounts == nil || s.board.accounts.accounts == nil {
		return nil
	}
	var vendors []string
	for i := range view.Tasks {
		if v := view.Tasks[i].Vendor; v != "" && !slices.Contains(vendors, v) {
			vendors = append(vendors, v)
		}
	}
	slices.Sort(vendors)
	registry := s.board.accounts.accounts
	var out []AccountUsageEstimateView
	for _, vendorName := range vendors {
		accounts := registry.VendorAccounts(vendorName)
		for i := range accounts {
			acc := &accounts[i]
			est := AccountUsageEstimateView{Vendor: vendorName, AccountID: acc.ID}
			est.EstimatedQuotaFraction = worstWindow(acc)
			est.NearQuota = est.EstimatedQuotaFraction >= vendor.QuotaGateThreshold ||
				(acc.QuotaKnown && !registry.QuotaAllowsAccount(vendorName, acc.ID))
			est.EstimatedCostMinor, est.Currency = accountCost(view.Tasks, vendorName, acc.ID)
			out = append(out, est)
		}
	}
	return out
}

// worstWindow is the highest quota-window utilization clamped to [0, 1]; 0
// when the vendor reports no quota.
func worstWindow(acc *vendor.Account) float64 {
	if !acc.QuotaKnown {
		return 0
	}
	worst := 0.0
	for i := range acc.Windows {
		worst = max(worst, acc.Windows[i].Utilization)
	}
	if math.IsNaN(worst) {
		return 0
	}
	return min(1, max(0, worst))
}

// accountCost sums the priced usage of the tasks that ran on one account; a
// second currency voids the sum rather than mixing units.
func accountCost(nodes []TaskNodeView, vendorName, accountID string) (int64, string) {
	var total int64
	currency := ""
	for i := range nodes {
		n := &nodes[i]
		id := n.AccountID
		if id == "" {
			id = vendor.DefaultAccountID
		}
		if n.Vendor != vendorName || id != accountID || n.Usage.Currency == "" {
			continue
		}
		if currency != "" && currency != n.Usage.Currency {
			return 0, ""
		}
		currency = n.Usage.Currency
		total = addSaturating(total, n.Usage.CostMinor)
	}
	return total, currency
}
