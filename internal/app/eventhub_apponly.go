package app

import "context"

// RegisterEphemeralAppOnly is RegisterEphemeral for a topic only the app
// client kind may subscribe to; the flag is set before the topic is visible.
func (h *EventHub) RegisterEphemeralAppOnly(name string, snapshot func(ctx context.Context) ([]byte, error), bufferCap int) error {
	if bufferCap <= 0 {
		bufferCap = defaultEphemeralBufferCap
	}
	return h.register(name, &eventTopic{name: name, kind: topicEphemeral, snapshot: snapshot, ringCap: bufferCap, appOnly: true})
}
