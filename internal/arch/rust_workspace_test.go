package arch

import (
	"path"
	"slices"
	"strings"
	"testing"
)

const (
	depsSection      = "dependencies"
	devDepsSection   = "dev-dependencies"
	buildDepsSection = "build-dependencies"
)

func tomlWorkspace(m map[string]any) bool {
	b, ok := m["workspace"].(bool)
	return ok && b
}

// tomlDependenciesFor collects the dependencies of every dependencies table in a
// manifest, whatever its section: [dependencies], [dev-dependencies],
// [build-dependencies], and the same under [target.<cfg>]. dir is the manifest's
// directory, from the repository root; workspace is the root's
// [workspace.dependencies], which a `dep.workspace = true` entry inherits from.
func tomlDependenciesFor(m map[string]any, dir, root string, workspace map[string]any) []gpuiDep {
	var out []gpuiDep
	for key, v := range m {
		table, ok := v.(map[string]any)
		if !ok {
			continue
		}
		if key == depsSection || key == devDepsSection || key == buildDepsSection {
			for dep, spec := range table {
				out = append(out, resolveDependencyFor(dep, spec, dir, root, workspace))
			}
			continue
		}
		out = append(out, tomlDependenciesFor(table, dir, root, workspace)...)
	}
	return out
}

// resolveDependencyFor names the crate an entry stands for. Cargo treats - and _ alike in names. A
// path dependency is resolved by the directory it points at, so renaming it cannot hide it.
func resolveDependencyFor(key string, spec any, dir, root string, workspace map[string]any) gpuiDep {
	t, ok := spec.(map[string]any)
	if ok && tomlWorkspace(t) {
		if inherited, found := workspace[key]; found {
			return resolvePlainDep(key, inherited, root)
		}
	}
	return resolvePlainDep(key, spec, dir)
}

func resolvePlainDep(key string, spec any, dir string) gpuiDep {
	dep := gpuiDep{pkg: key}
	t, ok := spec.(map[string]any)
	if !ok {
		dep.pkg = strings.ReplaceAll(key, "_", "-")
		return dep
	}
	if p := tomlString(t, "package"); p != "" {
		dep.pkg = p
	}
	if p := tomlString(t, "path"); p != "" {
		dep.dir = path.Join(dir, p)
	}
	dep.pkg = strings.ReplaceAll(dep.pkg, "_", "-")
	return dep
}

func workspaceManifests(r repo, root string) ([]string, error) {
	files, err := r.files("Cargo.toml")
	if err != nil {
		return nil, err
	}
	return slices.DeleteFunc(files, func(f string) bool {
		return path.Base(f) != "Cargo.toml" || !strings.HasPrefix(f, root+"/") || strings.HasPrefix(f, root+"/target/")
	}), nil
}

func workspaceCrates(r repo, root, cratesDir string) ([]gpuiCrate, error) {
	manifests, err := workspaceManifests(r, root)
	if err != nil {
		return nil, err
	}
	var workspace map[string]any
	if rootManifest, err := parseToml(r, root+"/Cargo.toml"); err == nil {
		workspace = tomlTable(tomlTable(rootManifest, "workspace"), "dependencies")
	}
	var out []gpuiCrate
	for _, f := range manifests {
		id, ok := strings.CutPrefix(f, cratesDir)
		if !ok {
			continue
		}
		m, err := parseToml(r, f)
		if err != nil {
			return nil, err
		}
		out = append(out, gpuiCrate{
			id:   path.Dir(id),
			name: tomlString(tomlTable(m, "package"), "name"),
			deps: tomlDependenciesFor(m, path.Dir(f), root, workspace),
			lint: tomlTable(m, "lints"),
		})
	}
	return out, nil
}

func runRustRule(t *testing.T, cleanFixture string, rule gpuiRule) {
	t.Helper()
	t.Run("repository", func(t *testing.T) {
		t.Parallel()
		got, err := rule.check(repo{root: repoRoot})
		if err != nil {
			t.Fatal(err)
		}
		expectNone(t, got)
	})
	t.Run("clean fixture", func(t *testing.T) {
		t.Parallel()
		got, err := rule.check(fixture(cleanFixture))
		if err != nil {
			t.Fatal(err)
		}
		expectNone(t, got)
	})
	t.Run("violations", func(t *testing.T) {
		t.Parallel()
		got, err := rule.check(fixture(rule.bad))
		if err != nil {
			t.Fatal(err)
		}
		expectViolations(t, got, rule.want...)
	})
}
