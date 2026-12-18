package transcript

// turnFooters is the quiet footer of a completed assistant turn (FUG-201): "model · 12s · 1.2k tokens".
// Only the last assistant message of a turn carries it, and only once the turn is over: an item still
// streaming, or the newest turn of a running session, has none. Every field is optional; a missing one is
// left out rather than guessed. A skipped turn, one a window cut at either end, has none.
func turnFooters(items []RowItem, running bool, skip map[string]bool) map[string]string {
	byTurn := map[string][]*RowItem{}
	var order []string
	for i := range items {
		turn := items[i].TurnID
		if _, seen := byTurn[turn]; !seen {
			order = append(order, turn)
		}
		byTurn[turn] = append(byTurn[turn], &items[i])
	}
	out := map[string]string{}
	if len(items) == 0 {
		return out
	}
	newest := items[len(items)-1].TurnID
	for _, turnID := range order {
		if running && turnID == newest || skip[turnID] {
			continue
		}
		if id, label := footerOf(byTurn[turnID]); label != "" {
			out[id] = label
		}
	}
	return out
}

func footerOf(turn []*RowItem) (string, string) {
	var last *RowItem
	var tokens int64
	for _, item := range turn {
		if item.Streaming {
			return "", ""
		}
		if item.Kind == AssistantMessage {
			last = item
		}
		if item.Kind == Usage {
			tokens += item.Meta.InputTokens + item.Meta.OutputTokens
		}
	}
	if last == nil {
		return "", ""
	}
	model := last.Meta.Model
	for i := 0; model == "" && i < len(turn); i++ {
		model = turn[i].Meta.Model
	}
	return last.ID, turnMetaLabel(model, workedMillis(turn), tokens)
}

// compactCount is a token count short enough for a footer: "850", "1.2k", "12k", "1.5M".
func compactCount(count int64) string {
	switch {
	case count <= 0:
		return ""
	case count < 1000:
		return itoa(count)
	case count < 10_000:
		return trimTenth(float64((count+50)/100)/10) + "k"
	case count < 1_000_000:
		return itoa((count+500)/1000) + "k"
	}
	return trimTenth(float64((count+50_000)/100_000)/10) + "M"
}

func turnMetaLabel(model string, durationMillis, tokens int64) string {
	fields := []string{model}
	if durationMillis > 0 {
		fields = append(fields, FormatDuration(durationMillis))
	}
	if tokens > 0 {
		fields = append(fields, compactCount(tokens)+" tokens")
	}
	fields[0] = first(fields[0])
	return joinNonEmpty(fields, " · ")
}
