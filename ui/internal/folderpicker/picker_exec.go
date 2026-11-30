package folderpicker

import (
	"context"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"unicode"
)

const (
	osascriptChooseFolder = `POSIX path of (choose folder with prompt "Choose a folder")`
	osascriptChooseOpen   = "on run argv\nPOSIX path of (choose file of type {item 1 of argv} with prompt \"Import memory\")\nend run"
	osascriptChooseAny    = `POSIX path of (choose file with prompt "Attach a file")`
	osascriptChooseSave   = "on run argv\nPOSIX path of (choose file name with prompt \"Export memory\" default name (item 1 of argv))\nend run"
)

func sanitizeFilterExt(ext string) string {
	ext = strings.TrimPrefix(strings.TrimSpace(ext), ".")
	var b strings.Builder
	for _, r := range ext {
		if unicode.IsLetter(r) || unicode.IsDigit(r) {
			b.WriteRune(unicode.ToLower(r))
		}
	}
	if b.Len() == 0 {
		return "md"
	}
	return b.String()
}

func sanitizeSaveFileName(name string) string {
	name = strings.ReplaceAll(name, "\\", "/")
	name = filepath.Base(strings.TrimSpace(name))
	var b strings.Builder
	for _, r := range name {
		if r < 0x20 || r == 0x7f || r == '/' || r == '\\' {
			continue
		}
		b.WriteRune(r)
	}
	clean := strings.TrimSpace(b.String())
	if clean == "" || clean == "." || clean == ".." {
		return "memory.md"
	}
	return clean
}

// helperCommand builds one CLI helper's run with literal program names and
// sanitized argv (no shell interpolation).
func helperCommand(ctx context.Context, h Helper, req Request) (*exec.Cmd, bool) {
	ext := sanitizeFilterExt(req.FilterExt)
	saveName := sanitizeSaveFileName(req.DefaultName)
	switch h {
	case HelperOSAScript:
		return osascriptCommand(ctx, req.Mode, ext, saveName), true
	case HelperZenity:
		return zenityCommand(ctx, req.Mode, ext, saveName), true
	case HelperKDialog:
		return kdialogCommand(ctx, req.Mode, ext, saveName)
	case HelperNone, HelperPortal:
		return nil, false
	}
	return nil, false
}

func osascriptCommand(ctx context.Context, mode Mode, ext, saveName string) *exec.Cmd {
	cmd := exec.CommandContext(ctx, "osascript")
	switch mode {
	case ModeOpenFile:
		cmd.Args = append(cmd.Args, "-e", osascriptChooseOpen, "--", ext)
	case ModeOpenAnyFile:
		cmd.Args = append(cmd.Args, "-e", osascriptChooseAny)
	case ModeSaveFile:
		cmd.Args = append(cmd.Args, "-e", osascriptChooseSave, "--", saveName)
	case ModeFolder:
		cmd.Args = append(cmd.Args, "-e", osascriptChooseFolder)
	}
	return cmd
}

func zenityCommand(ctx context.Context, mode Mode, ext, saveName string) *exec.Cmd {
	cmd := exec.CommandContext(ctx, "zenity")
	switch mode {
	case ModeOpenFile:
		cmd.Args = append(cmd.Args, "--file-selection", "--file-filter=Markdown files | *."+ext)
	case ModeOpenAnyFile:
		cmd.Args = append(cmd.Args, "--file-selection")
	case ModeSaveFile:
		cmd.Args = append(cmd.Args, "--file-selection", "--save", "--confirm-overwrite", "--filename="+saveName)
	case ModeFolder:
		cmd.Args = append(cmd.Args, "--file-selection", "--directory")
	}
	return cmd
}

func kdialogCommand(ctx context.Context, mode Mode, ext, saveName string) (*exec.Cmd, bool) {
	home, err := os.UserHomeDir()
	if err != nil {
		return nil, false
	}
	cmd := exec.CommandContext(ctx, "kdialog")
	switch mode {
	case ModeOpenFile:
		cmd.Args = append(cmd.Args, "--getopenfilename", ".", "*."+ext)
	case ModeOpenAnyFile:
		cmd.Args = append(cmd.Args, "--getopenfilename", ".")
	case ModeSaveFile:
		cmd.Args = append(cmd.Args, "--getsavefilename", saveName, "*."+ext)
	case ModeFolder:
		cmd.Args = append(cmd.Args, "--getexistingdirectory", ".")
	}
	cmd.Dir = home
	return cmd, true
}

// execRunner runs helpers through exec.
type execRunner struct{}

func (execRunner) Run(ctx context.Context, h Helper, req Request) (string, error) {
	cmd, ok := helperCommand(ctx, h, req)
	if !ok {
		return "", errNoPicker
	}
	out, err := cmd.Output()
	if err == nil {
		return strings.TrimSpace(string(out)), nil
	}
	var eerr *exec.ExitError
	if errors.As(err, &eerr) {
		return "", &exitError{code: eerr.ExitCode(), err: errHelperFailed}
	}
	return "", fmt.Errorf("%w: %s", errHelperRun, helperName(h))
}
