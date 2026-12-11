package workspace

import (
	"slices"
	"testing"
)

func TestFilesExcludeMergesAndValidates(t *testing.T) {
	t.Parallel()
	base := DefaultConfig(t.TempDir(), "")
	if base.Files.Exclude == nil || len(base.Files.Exclude) != 0 || base.Provenance["files.exclude"] != TierDefault {
		t.Fatalf("default files.exclude = %v (%v)", base.Files.Exclude, base.Provenance["files.exclude"])
	}
	if _, err := decodeTier3TOML("fugue.toml", []byte("[files]\nexclude = [\"a\"]\nexclude_add = [\"b\"]\n"), ""); CodeOf(err) != ErrConfigInvalid {
		t.Fatalf("exclude with exclude_add on one tier must be refused, got %v", err)
	}
	t3, err := decodeTier3TOML("fugue.toml", []byte("[files]\nexclude = [\"vendor/\", \"*.snap\"]\n"), "")
	if err != nil {
		t.Fatal(err)
	}
	got := mergeConfigs(&base, nil, &t3, nil, "")
	if want := []string{"vendor/", "*.snap"}; !slices.Equal(got.Files.Exclude, want) || got.Provenance["files.exclude"] != TierWorkspace {
		t.Fatalf("merged files.exclude = %v, want %v", got.Files.Exclude, want)
	}
	add, err := decodeTier3TOML("fugue.toml", []byte("[files]\nexclude_add = [\"dist/\"]\n"), "")
	if err != nil {
		t.Fatal(err)
	}
	if got = mergeConfigs(&base, nil, &add, nil, ""); !slices.Equal(got.Files.Exclude, []string{"dist/"}) {
		t.Fatalf("files.exclude_add = %v", got.Files.Exclude)
	}
	if _, err = decodeTier3TOML("fugue.toml", []byte("[files]\nexclude = [\"\"]\n"), ""); CodeOf(err) != ErrConfigInvalid {
		t.Fatalf("an empty pattern must be refused, got %v", err)
	}
}

func TestFilesExcludeKeysArePatchable(t *testing.T) {
	t.Parallel()
	for _, key := range []string{"files.exclude", "files.exclude_add"} {
		if kind, ok := lookupAllowedPatchKey(key); !ok || kind != patchKindStringSlice {
			t.Fatalf("%s must be patchable as a string list", key)
		}
	}
}
