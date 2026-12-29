package quality

import (
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"testing"
)

const (
	releaseJob    = "release"
	releaseOnly   = "    if: github.event_name == 'push' && github.ref_type == 'tag'\n"
	releaseSHA    = "0123456789abcdef0123456789abcdef01234567"
	releaseSuffix = "1.2.3-beta.4"
	asDraft       = "--draft"
	asPrerelease  = "--prerelease"
)

var (
	jobHeader = regexp.MustCompile(`(?m)^  ([A-Za-z_][A-Za-z0-9_-]*):\n`)
	needsLine = regexp.MustCompile(`(?m)^    needs: \[([A-Za-z0-9_, -]+)\]$`)
	writeKey  = regexp.MustCompile(`(?m)^\s*[a-z-]+:\s*write(-all)?\s*$`)
	runKey    = regexp.MustCompile(`^(\s*)(?:- )?run:\s*(.*)$`)
)

func jobNames(workflow string) []string {
	_, jobs, _ := strings.Cut(workflow, "\njobs:\n")
	headers := jobHeader.FindAllStringSubmatch(jobs, -1)
	out := make([]string, 0, len(headers))
	for _, m := range headers {
		out = append(out, m[1])
	}
	return out
}

// runTexts is the text of every run step of a workflow.
func runTexts(workflow string) []string {
	var out []string
	lines := strings.Split(workflow, "\n")
	for i := 0; i < len(lines); i++ {
		m := runKey.FindStringSubmatch(lines[i])
		if m == nil {
			continue
		}
		text := []string{m[2]}
		indent := strings.Index(lines[i], "run:")
		for i+1 < len(lines) && (lines[i+1] == "" || len(lines[i+1])-len(strings.TrimLeft(lines[i+1], " ")) > indent) {
			i++
			text = append(text, lines[i])
		}
		out = append(out, strings.Join(text, "\n"))
	}
	return out
}

// FUG-694: the release of a tag. Only its one job may write, it needs every
// other job of build.yml (the tests and both packages), and it runs for a pushed
// tag only, never for a run by hand. It is the one condition of the workflow.
func TestOnlyTheReleaseJobWritesAndItNeedsEveryOtherJob(t *testing.T) {
	t.Parallel()
	wf := readWorkflow(t, buildWorkflow)
	if !strings.Contains(wf, "\npermissions:\n  contents: read\n\n") {
		t.Error("build.yml must give contents: read and nothing else by default")
	}
	release := jobBody(wf, releaseJob) + "\n"
	if got := writeKey.FindAllString(wf, -1); len(got) != 1 || !strings.Contains(release, "\n    permissions:\n      contents: write\n    env:\n") {
		t.Errorf("only the release job may write, and only contents, got %v", got)
	}
	if strings.Count(wf, "permissions:") != 2 {
		t.Error("build.yml sets permissions elsewhere than at the top and in the release job")
	}
	if strings.Count(wf, jobCondition) != 1 || !strings.Contains(release, releaseOnly) {
		t.Errorf("the only condition of build.yml is that of the release job, %q", releaseOnly)
	}
	needs := needsLine.FindStringSubmatch(release)
	if needs == nil {
		t.Fatal("the release job needs no list of jobs")
	}
	got := strings.Split(needs[1], ", ")
	want := slices.DeleteFunc(jobNames(wf), func(job string) bool { return job == releaseJob })
	slices.Sort(got)
	slices.Sort(want)
	if len(want) < 6 || !slices.Equal(got, want) {
		t.Errorf("the release job needs %v, the other jobs are %v", got, want)
	}
}

// FUG-694: a tag name is text of whoever pushes it. Scripts get it through env;
// an expression inside run would be pasted into the script itself.
func TestBuildWorkflowPutsNoExpressionInAScript(t *testing.T) {
	t.Parallel()
	texts := runTexts(readWorkflow(t, buildWorkflow))
	if len(texts) < 10 {
		t.Fatalf("found %d run steps of build.yml", len(texts))
	}
	for _, text := range texts {
		if strings.Contains(text, "${{") {
			t.Errorf("a run step of build.yml holds an expression:\n%s", text)
		}
	}
	if got := runTexts("      - run: |\n          echo ${{ github.ref_name }}\n"); len(got) != 1 || !strings.Contains(got[0], "${{") {
		t.Errorf("runTexts misses a block script: %q", got)
	}
}

// FUG-694: no action but GitHub's own, and each package job checks and starts
// what it built before it uploads it.
func TestPackageJobsCheckAndStartThePackages(t *testing.T) {
	t.Parallel()
	wf := readWorkflow(t, buildWorkflow)
	for _, m := range usesLine.FindAllStringSubmatch(wf, -1) {
		if !strings.HasPrefix(m[1], "actions/") && m[1] != "./.github/workflows/"+gpuiWorkflow {
			t.Errorf("build.yml uses %q: only actions of GitHub itself", m[1])
		}
	}
	// Whole lines: a step that is commented out or ends in `|| true` does not pass.
	for job, lines := range map[string][]string{
		"package-linux": {
			"    runs-on: ubuntu-22.04",
			`      - run: packaging/linux/build.sh "$VERSION" dist`,
			`      - run: packaging/linux/check.sh "$VERSION" dist`,
			`      - run: packaging/linux/smoke.sh tar "dist/Fugue-$VERSION-linux-x86_64.tar.gz"`,
			`      - run: packaging/linux/smoke.sh deb "dist/fugue-desktop_${VERSION}_amd64.deb"`,
			"          name: package-linux",
		},
		jobPackageMacOS: {
			"    runs-on: macos-latest",
			`      - run: packaging/macos/build.sh "$VERSION" dist`,
			`      - run: packaging/macos/check.sh "$VERSION" dist`,
			`      - run: packaging/macos/smoke.sh "dist/Fugue-$VERSION-arm64.dmg"`,
			"          name: package-macos",
			"      - run: go tool task core:build",
			"      - run: go tool task core:test",
		},
	} {
		body := "\n" + jobBody(wf, job) + "\n"
		at := 0
		for _, line := range lines {
			i := strings.Index(body[at:], "\n"+line+"\n")
			if i < 0 {
				t.Errorf("build.yml job %q lacks the line %q, or has it out of order", job, line)
				continue
			}
			at += i + 1
		}
		if strings.Contains(body, "/target\n") {
			t.Errorf("build.yml job %q takes compiled output from a cache", job)
		}
	}
	if strings.Count(wf, "runs-on: "+osMacOS) != 1 {
		t.Error("build.yml has one macOS job")
	}
}

// FUG-694: the programs are release builds of the lock file, and the macOS app
// is signed ad hoc and verified.
func TestPackageScriptsBuildAndSign(t *testing.T) {
	t.Parallel()
	common := readRepoFile(t, "packaging/common.sh")
	for _, want := range []string{
		"cargo build --release --locked --no-default-features -p fugue-app",
		"cargo build --release --locked -p fugue-hostd -p fugue-mcp-bridge",
	} {
		if !strings.Contains(common, want) {
			t.Errorf("packaging/common.sh lacks %q", want)
		}
	}
	sign := readRepoFile(t, "packaging/macos/build.sh")
	if !strings.Contains(sign, "codesign --force --sign - ") || strings.Contains(sign, "--options") {
		t.Error("the macOS app is signed ad hoc without the hardened runtime")
	}
	if !strings.Contains(readRepoFile(t, "packaging/macos/check.sh"), "codesign --verify --deep --strict") {
		t.Error("packaging/macos/check.sh does not verify the signature")
	}
}

// FUG-694: a release is built from a commit of main only.
func TestPackagesAreBuiltFromACommitOfMain(t *testing.T) {
	t.Parallel()
	wf := readWorkflow(t, buildWorkflow)
	body := jobBody(wf, "version") + "\n"
	for _, want := range []string{
		"          fetch-depth: 0\n",
		"      - name: A tagged commit is on main\n        run: |\n" +
			"          if [ \"$REF_TYPE\" = tag ] && ! git merge-base --is-ancestor \"$SHA\" origin/main; then\n" +
			"            echo \"::error::the tagged commit is not on main\"\n            exit 1\n          fi\n",
	} {
		if !strings.Contains(body, want) {
			t.Errorf("build.yml job version lacks %q", want)
		}
	}
	for _, job := range []string{"package-linux", jobPackageMacOS} {
		if !strings.Contains(jobBody(wf, job), "    needs: version\n") {
			t.Errorf("build.yml job %q does not wait for the check of the commit", job)
		}
	}
}

// FUG-694: only a version names a package or a release; a branch builds a
// development version.
func TestPackageVersionRefusesOtherTags(t *testing.T) {
	t.Parallel()
	run := func(refType, name string) (string, int) {
		return execIn(t.Context(), t, "..", nil, "env", "REF_TYPE="+refType, "REF_NAME="+name, "SHA="+releaseSHA, "packaging/version.sh")
	}
	for tag, want := range map[string]string{"v0.0.1": "0.0.1", "v0.0.1-beta.13": "0.0.1-beta.13", "v10.2.3-rc.1": "10.2.3-rc.1", "v1.0.0-alpha.0": "1.0.0-alpha.0"} {
		if out, code := run("tag", tag); code != 0 || out != "version="+want+"\n" {
			t.Errorf("tag %q: exit %d, %q", tag, code, out)
		}
	}
	for _, tag := range []string{
		"v1", "v1.2", "1.2.3", "v1.2.3-beta", "v1.2.3-dev.1", "v01.2.3", "v1.2.3 ", "v1.2.3\nv1.2.3",
		"v1.2.3;id", "v1.2.3-beta.1$(id)", "vx.y.z", "",
	} {
		if out, code := run("tag", tag); code == 0 || strings.Contains(out, "version=") {
			t.Errorf("tag %q was accepted: %q", tag, out)
		}
	}
	if out, code := run("branch", "ci/x"); code != 0 || out != "version=0.0.0-dev.0123456\n" {
		t.Errorf("a branch: exit %d, %q", code, out)
	}
}

// release runs packaging/release.sh over a directory of package files with a
// `gh` that lists the releases of existing and records every other call.
func release(t *testing.T, version, existing, tagged string, files ...string) (calls, out string, code int) {
	t.Helper()
	bin, assets := t.TempDir(), t.TempDir()
	log, fake := filepath.Join(bin, "calls"), filepath.Join(bin, "gh.bash")
	// A shell function in the place of the program: bash reads BASH_ENV first.
	function := "gh() {\n" +
		"  case \"$*\" in\n" +
		// As GitHub: a commit is found by refs/tags/<name>; tags/<name> is answered 422
		// for an annotated tag, which is what docs/release.md makes.
		"    'api repos/o/r/commits/refs/tags/'\"$TAG\"' --jq .sha') echo \"$TAGGED\"; return 0 ;;\n" +
		"    'api repos/o/r/releases --paginate '*) [ \"$EXISTING\" != fail ] || return 1; echo \"$EXISTING\"; return 0 ;;\n" +
		"    api*) echo 'HTTP 422' >&2; return 1 ;;\n" +
		"  esac\n" +
		"  printf '%s\\n' \"$@\" >>\"$CALLS\"\n" +
		"}\n"
	if err := os.WriteFile(fake, []byte(function), 0o600); err != nil {
		t.Fatal(err)
	}
	for _, name := range files {
		if err := os.WriteFile(filepath.Join(assets, name), []byte(name), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	script, err := filepath.Abs("../packaging/release.sh")
	if err != nil {
		t.Fatal(err)
	}
	out, code = execIn(t.Context(), t, assets, nil, "env", "BASH_ENV="+fake, "CALLS="+log, "EXISTING="+existing, "TAGGED="+tagged, "GITHUB_SHA="+releaseSHA,
		"TAG=v"+version, "VERSION="+version, "GH_REPO=o/r", "GIT_CEILING_DIRECTORIES="+filepath.Dir(assets), script, ".")
	data, err := os.ReadFile(filepath.Clean(log))
	if err != nil && !os.IsNotExist(err) {
		t.Fatal(err)
	}
	return string(data), out, code
}

func packageFiles(version string) []string {
	return []string{
		"fugue-desktop_" + version + "_amd64.deb", "Fugue-" + version + "-linux-x86_64.tar.gz",
		"Fugue-" + version + "-arm64.dmg", "Fugue-" + version + "-arm64-mac.zip",
	}
}

// FUG-694: the release carries the four packages and SHA256SUMS. A version
// without a suffix is a draft, a release candidate a draft too (it is public only
// after release-check), another suffix a pre-release.
func TestReleaseCarriesEveryPackageAndTheSums(t *testing.T) {
	t.Parallel()
	for version, states := range map[string][]string{
		releaseSuffix: {asPrerelease},
		"1.2.3":       {asDraft},
		"1.2.3-rc.1":  {asDraft, asPrerelease},
	} {
		calls, out, code := release(t, version, "v1.0.0", releaseSHA, packageFiles(version)...)
		if code != 0 {
			t.Fatalf("release.sh exited %d: %s", code, out)
		}
		lines := strings.Split(calls, "\n")
		for _, want := range append(packageFiles(version), "release", "create", "v"+version, "--verify-tag", "SHA256SUMS") {
			if !slices.Contains(lines, want) {
				t.Errorf("version %s: gh was not given %q:\n%s", version, want, calls)
			}
		}
		for _, state := range []string{asDraft, asPrerelease} {
			if slices.Contains(lines, state) != slices.Contains(states, state) {
				t.Errorf("version %s: want %v:\n%s", version, states, calls)
			}
		}
		if slices.Contains(lines, "--clobber") {
			t.Error("a release must never be overwritten")
		}
	}
}

// FUG-694: a tag that has a release is refused, as are a list of releases that
// cannot be read, a missing package and a tag that was moved during the run.
func TestReleaseIsRefused(t *testing.T) {
	t.Parallel()
	all := packageFiles(releaseSuffix)
	for name, tc := range map[string]struct {
		existing string
		tagged   string
		files    []string
	}{
		"a release of the tag exists": {"v" + releaseSuffix, releaseSHA, all},
		"the list cannot be read":     {"fail", releaseSHA, all},
		"a package is missing":        {"v1.0.0", releaseSHA, all[:3]},
		"the tag was moved":           {"v1.0.0", strings.Repeat("f", 40), all},
	} {
		calls, out, code := release(t, releaseSuffix, tc.existing, tc.tagged, tc.files...)
		if code == 0 || calls != "" {
			t.Errorf("%s: exit %d, gh was called with %q\n%s", name, code, calls, out)
		}
	}
}

// FUG-694: a crate's lowercase `license` is its notice too, and Info.plist takes
// three numbers only.
func TestPackageLicenceFilesAndBundleVersion(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	for _, name := range []string{"license", "LICENCE-MIT", "Copying", "notice.txt", "README.md"} {
		if err := os.WriteFile(filepath.Join(dir, name), []byte(name), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	out, code := execIn(t.Context(), t, "..", nil, "bash", "-c", `. packaging/common.sh && licence_files "$1"`, "_", dir)
	want := dir + "/Copying\n" + dir + "/LICENCE-MIT\n" + dir + "/license\n" + dir + "/notice.txt\n"
	if code != 0 || out != want {
		t.Errorf("licence_files: exit %d, %q, want %q", code, out, want)
	}
	out, code = execIn(t.Context(), t, "..", nil, "bash", "-c", `. packaging/macos/common.sh && bundle_version 0.0.1-beta.13`)
	if code != 0 || out != "0.0.1\n" {
		t.Errorf("bundle_version: exit %d, %q", code, out)
	}
	if !strings.Contains(readRepoFile(t, "packaging/macos/build.sh"), `s/@VERSION@/$(bundle_version "$version")/g`) {
		t.Error("Info.plist must get the bundle version")
	}
}

// FUG-694: a path of the build machine fails the build, except the one the Metal
// compiler records for gpui's shaders, in either layout of cargo's build directory.
func TestPackageHomePaths(t *testing.T) {
	t.Parallel()
	program := filepath.Join(t.TempDir(), "program")
	const home = "/Users/someone"
	text := home + "/t/build/gpui_platform_apple/0123abcd/out/shaders.metal\x00" +
		home + "/t/build/gpui_platform_apple-0123abcd/out/shaders.air\x00" +
		home + "/src/leak.rs\x00"
	if err := os.WriteFile(program, []byte(text), 0o600); err != nil {
		t.Fatal(err)
	}
	out, code := execIn(t.Context(), t, "..", nil, "env", "HOME="+home, "bash", "-c", `. packaging/common.sh && home_paths "$1"`, "_", program)
	if code != 0 || out != home+"/src/leak.rs\n" {
		t.Errorf("home_paths: exit %d, %q", code, out)
	}
	out, code = execIn(t.Context(), t, "..", nil, "bash", "-c", `. packaging/common.sh && home_paths "$1"`, "_", program+".none")
	if code == 0 {
		t.Errorf("home_paths passed a program it could not read: %q", out)
	}
}

// FUG-694: a program may link only what its package declares (Linux) or what
// macOS itself holds.
func TestPackageLinkedLibraries(t *testing.T) {
	t.Parallel()
	const depends = "libc6 (>= 2.35), libgcc-s1, libxcb1"
	const linux = `. packaging/linux/libraries.sh && check_needed "$1" "$2"`
	const macos = `. packaging/macos/common.sh && system_libraries_only "$2"`
	for name, tc := range map[string]struct {
		command, list string
		ok            bool
	}{
		"declared":            {linux, "libc.so.6\nlibm.so.6\nlibgcc_s.so.1\nlibxcb.so.1", true},
		"known, not declared": {linux, "libc.so.6\nlibxkbcommon.so.0", false},
		"unknown":             {linux, "libssl.so.3", false},
		"of the system":       {macos, "p:\n\t/usr/lib/libSystem.B.dylib (x)\n\t/System/Library/Frameworks/AppKit.framework/AppKit (x)", true},
		"of Homebrew":         {macos, "p:\n\t/opt/homebrew/lib/libssl.dylib (x)", false},
		"beside the program":  {macos, "p:\n\t@rpath/libx.dylib (x)", false},
	} {
		out, code := execIn(t.Context(), t, "..", nil, "bash", "-c", tc.command, "_", depends, tc.list)
		if (code == 0) != tc.ok {
			t.Errorf("%s: exit %d\n%s", name, code, out)
		}
	}
	for file, call := range map[string]string{
		"packaging/linux/check.sh": `check_needed "$(dpkg-deb -f "$deb" Depends)"`,
		"packaging/macos/check.sh": `linked=$(otool -L "$file") || die`,
	} {
		if !strings.Contains(readRepoFile(t, file), call) {
			t.Errorf("%s does not check the linked libraries", file)
		}
	}
}

// FUG-694: a core test that hangs ends as a failed step, which keeps its log; a
// job cancelled by its own limit may keep none.
func TestCoreTestStepsOfAReleaseHaveALimit(t *testing.T) {
	t.Parallel()
	wf := readWorkflow(t, buildWorkflow)
	for job, minutes := range map[string]string{jobTest: "30", jobPackageMacOS: "45"} {
		if !strings.Contains(jobBody(wf, job)+"\n", coreTestLine(job)+"        timeout-minutes: "+minutes+"\n") {
			t.Errorf("build.yml job %q: the core tests need a limit of %s minutes", job, minutes)
		}
	}
}
