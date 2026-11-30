package client

import (
	"errors"
	"os"
	"path/filepath"
	"testing"
)

func TestReadAttachmentFileRefusesWhatTheHostWould(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	big := filepath.Join(dir, "big.png")
	if err := os.WriteFile(big, nil, 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Truncate(big, AttachmentMaxBytes+1); err != nil {
		t.Fatal(err)
	}
	if _, err := ReadAttachmentFile(big); !errors.Is(err, ErrAttachmentTooLarge) {
		t.Fatalf("a file over the limit read as %v", err)
	}
	if _, err := ReadAttachmentFile(dir); !errors.Is(err, ErrAttachmentNotFile) {
		t.Fatalf("a folder read as %v", err)
	}
	bin := filepath.Join(dir, "x.bin")
	if err := os.WriteFile(bin, []byte{0, 1, 2, 3}, 0o600); err != nil {
		t.Fatal(err)
	}
	if _, err := ReadAttachmentFile(bin); !errors.Is(err, ErrAttachmentType) {
		t.Fatalf("an unknown type read as %v", err)
	}
}

func TestReadAttachmentFileNamesTheTypeAndKeepsTheBytes(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	png := filepath.Join(dir, "Shot.PNG")
	want := []byte{0x89, 'P', 'N', 'G', 0x0d, 0x0a, 0x1a, 0x0a}
	if err := os.WriteFile(png, want, 0o600); err != nil {
		t.Fatal(err)
	}
	att, err := ReadAttachmentFile(png)
	if err != nil {
		t.Fatal(err)
	}
	if att.Name != "Shot.PNG" || att.MediaType != mediaPNG || string(att.Data) != string(want) {
		t.Fatalf("attachment = %+v", att)
	}
	noExt := filepath.Join(dir, "README")
	if writeErr := os.WriteFile(noExt, []byte("plain words"), 0o600); writeErr != nil {
		t.Fatal(writeErr)
	}
	if att, err = ReadAttachmentFile(noExt); err != nil || att.MediaType != mediaPlain {
		t.Fatalf("a text file without extension = %+v, %v", att, err)
	}
}
