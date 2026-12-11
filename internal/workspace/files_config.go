package workspace

// rawFiles is the [files] table (workspace §5.2): gitignore-style patterns the
// file tree and Quick open treat as ignored.
type rawFiles struct {
	Exclude    *[]string `toml:"exclude,omitempty"`
	ExcludeAdd *[]string `toml:"exclude_add,omitempty"`
}

func validateFiles(file string, files *rawFiles) error {
	if files == nil {
		return nil
	}
	return validateAddPair(file, "files.exclude", files.Exclude, files.ExcludeAdd, false)
}
