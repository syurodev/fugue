package codex

import (
	"encoding/json"
	"fmt"
)

// fakeThreadResult answers thread/start and thread/resume the way codex 0.167
// does: the response carries the approval policy and the sandbox policy now in
// effect (recorded in codex-0.167.0-session1.jsonl), here echoing the policy
// the request asked for.
func fakeThreadResult(id string, params json.RawMessage) string {
	var p struct {
		ApprovalPolicy string `json:"approvalPolicy"`
		Sandbox        string `json:"sandbox"`
	}
	if json.Unmarshal(params, &p) != nil {
		return `{"id":` + id + `,"error":{"code":-32600,"message":"bad params"}}` + "\n"
	}
	approval := approvalOnRequest
	if p.ApprovalPolicy != "" {
		approval = p.ApprovalPolicy
	}
	sandbox := `{"type":"workspaceWrite","writableRoots":[],"networkAccess":false}`
	switch p.Sandbox {
	case "read-only":
		sandbox = `{"type":"readOnly","networkAccess":false}`
	case "danger-full-access":
		sandbox = `{"type":"dangerFullAccess"}`
	}
	return fmt.Sprintf(`{"id":%s,"result":{"thread":{"id":"019a8000-0000-7000-8000-000000000001","name":null,"cwd":"/tmp"},"model":"gpt-5.4","approvalPolicy":%q,"approvalsReviewer":"user","sandbox":%s,"reasoningEffort":null}}`+"\n", id, approval, sandbox)
}
