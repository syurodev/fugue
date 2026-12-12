package lang

import (
	"path/filepath"
	"strings"
)

// LSP language ids that more than one table entry names.
const (
	idTypeScript = "typescript"
	idJavaScript = "javascript"
	idPython     = "python"
	idCpp        = "cpp"
)

// Spec is one row of the table of known language servers. The command and its
// arguments are fixed here; no workspace content or user text reaches them.
type Spec struct {
	// Language names the server's language group, as ListLanguageServers
	// reports it ("typescript" also serves JavaScript).
	Language string
	// Command is the executable name looked up in PATH.
	Command string
	// Args are the fixed arguments.
	Args []string
	// Files maps a lower-case file extension to the LSP language id.
	Files map[string]string
}

// DefaultServers is the table of servers the host knows (file editor §5.3).
// Adding a row needs no design change.
func DefaultServers() []Spec {
	return []Spec{
		{Language: "go", Command: "gopls", Files: map[string]string{".go": "go"}},
		{Language: idTypeScript, Command: "typescript-language-server", Args: []string{"--stdio"}, Files: map[string]string{
			".ts": idTypeScript, ".mts": idTypeScript, ".cts": idTypeScript, ".tsx": "typescriptreact",
			".js": idJavaScript, ".mjs": idJavaScript, ".cjs": idJavaScript, ".jsx": "javascriptreact",
		}},
		{Language: idPython, Command: "pyright-langserver", Args: []string{"--stdio"}, Files: map[string]string{".py": idPython, ".pyi": idPython}},
		{Language: "rust", Command: "rust-analyzer", Files: map[string]string{".rs": "rust"}},
		{Language: "c", Command: "clangd", Files: map[string]string{
			".c": "c", ".h": "c", ".cc": idCpp, ".cpp": idCpp, ".cxx": idCpp, ".hpp": idCpp, ".hh": idCpp,
		}},
	}
}

// find returns the table row that serves path and the LSP language id of the
// file, or nil when no row does.
func find(table []Spec, path string) (*Spec, string) {
	ext := strings.ToLower(filepath.Ext(path))
	for i := range table {
		if id, ok := table[i].Files[ext]; ok {
			return &table[i], id
		}
	}
	return nil, ""
}
