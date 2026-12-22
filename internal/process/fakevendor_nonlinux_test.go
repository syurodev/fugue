//go:build unix && !linux

package process

func platformModes() map[string]func() { return nil }
