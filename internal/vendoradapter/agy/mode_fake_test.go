package agy

import (
	"encoding/json"
	"fmt"
	"strings"
)

// The FUG-134 fake: an ACP server that advertises the modes agy 1.5.20 reported
// on session/new (default, accept-edits and plan; auto only where the account
// offers it, measured on the real CLI with no prompt sent) and answers
// session/set_mode with the empty result agy returns, or -32602 for a mode it
// does not advertise.
const (
	fakeModeRefuseConfigDir = "/session/mode-refuse"
	fakeAdvertisedModes     = `[{"id":"default","name":"Default"},{"id":"accept-edits","name":"Accept edits"},{"id":"plan","name":"Plan"}]`
)

func fakeSessionModes() string {
	return fmt.Sprintf(`{"currentModeId":"default","availableModes":%s}`, fakeAdvertisedModes)
}

func answerFakeSetMode(home string, msg *wireMessage) {
	id := string(msg.ID)
	var p struct {
		ModeID string `json:"modeId"`
	}
	if json.Unmarshal(msg.Params, &p) != nil {
		return
	}
	switch {
	case strings.HasPrefix(home, fakeModeRefuseConfigDir+":"):
		writeOut(fmt.Sprintf(`{"jsonrpc":"2.0","id":%s,"error":{"code":-32603,"message":"vendor-says-secret-detail"}}`+"\n", id))
	case !strings.Contains(fakeAdvertisedModes, `"id":"`+p.ModeID+`"`):
		writeOut(fmt.Sprintf(`{"jsonrpc":"2.0","id":%s,"error":{"code":-32602,"message":"Unknown mode"}}`+"\n", id))
	default:
		writeOut(fmt.Sprintf(`{"jsonrpc":"2.0","id":%s,"result":{}}`+"\n", id))
	}
}
