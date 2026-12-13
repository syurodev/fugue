package app

import (
	"context"
	"encoding/json"
	"log/slog"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// TopicSSH tells every app client that the SSH configurations changed, so one
// window's edit shows in another without waiting for its next read. Events
// carry the configuration id, its workspace and the kind of change; the
// clients read the list again, so no value of a configuration or a secret is
// ever in an event.
const TopicSSH = "ssh"

// The SSH topic's event types.
const (
	EventSSHSaved       = "config_saved"
	EventSSHDeleted     = "config_deleted"
	EventSSHDuplicated  = "config_duplicated"
	EventSSHHostTrusted = "host_key_trusted"
)

// sshEventWire names the configuration and its scope. WorkspaceID is the
// configuration's own workspace after Save, Duplicate and TrustHostKey. A
// Delete has no configuration left to read it from, so it carries the
// workspace the caller deleted from; a client only uses it to pick which list
// to read again.
type sshEventWire struct {
	ConfigID    string `json:"config_id"`
	WorkspaceID string `json:"workspace_id,omitempty"`
}

func registerSSHTopic(hub *EventHub) error {
	snapshot := func(context.Context) ([]byte, error) { return []byte("{}"), nil }
	return hub.RegisterEphemeralAppOnly(TopicSSH, snapshot, defaultEphemeralBufferCap)
}

// publishSSH reports one committed change. A failed publish cannot undo the
// change, so it is logged with its code only.
func publishSSH(hub *EventHub, eventType, configID, workspaceID string) {
	payload, err := json.Marshal(sshEventWire{ConfigID: configID, WorkspaceID: workspaceID})
	if err != nil {
		slog.Warn("marshal ssh event", "error_code", string(errcode.CodeOf(err)))
		return
	}
	if _, err := hub.Publish(TopicSSH, Event{Type: eventType, Payload: payload}); err != nil {
		slog.Warn("publish ssh event", "event", eventType, "error_code", string(errcode.CodeOf(err)))
	}
}
