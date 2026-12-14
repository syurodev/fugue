// FUG-274: login-shell PATH resolution for a Finder-launched macOS app. The
// resolver is tested with an injected exec, fs check and platform.

import { describe, expect, it } from "vitest";
import { execShell, type LoginShellPathDeps, mergePathLists, parseSentinelOutput, pickShell, resolveHostPath, type ShellExecFn } from "./loginShellPath";

const HOME = "/Users/u";

/** Fake exec that answers with the sentinels it finds in the script. */
function echoingExec(pathValue: string, opts: { before?: string; after?: string } = {}): ShellExecFn {
  return async (_file, args) => {
    const script = args[3] ?? "";
    const open = /__FUGUE_PATH_[0-9a-f]+_BEGIN__/.exec(script)?.[0] ?? "";
    const close = /__FUGUE_PATH_[0-9a-f]+_END__/.exec(script)?.[0] ?? "";
    return `${opts.before ?? ""}${open}${pathValue}${close}${opts.after ?? ""}`;
  };
}

function deps(over: Partial<LoginShellPathDeps> = {}): LoginShellPathDeps {
  return {
    platform: "darwin",
    env: { PATH: "/usr/bin:/bin", SHELL: "/bin/zsh" },
    homeDir: HOME,
    exec: async () => {
      throw new Error("unexpected exec");
    },
    dirExists: async () => false,
    ...over,
  };
}

describe("parseSentinelOutput", () => {
  it("returns only the text between the sentinels", () => {
    expect(parseSentinelOutput("noise\nB/a:/bE\nmore", "B", "E")).toBe("/a:/b");
  });
  it("returns undefined when a sentinel is missing", () => {
    expect(parseSentinelOutput("noise", "B", "E")).toBeUndefined();
    expect(parseSentinelOutput("B/a", "B", "E")).toBeUndefined();
  });
});

describe("pickShell", () => {
  it("uses an absolute $SHELL", () => {
    expect(pickShell({ SHELL: "/opt/homebrew/bin/fish" })).toBe("/opt/homebrew/bin/fish");
  });
  it("falls back to /bin/zsh when unset, empty or relative", () => {
    expect(pickShell({})).toBe("/bin/zsh");
    expect(pickShell({ SHELL: "" })).toBe("/bin/zsh");
    expect(pickShell({ SHELL: "zsh" })).toBe("/bin/zsh");
    expect(pickShell({ SHELL: "./evil" })).toBe("/bin/zsh");
  });
});

describe("mergePathLists", () => {
  it("de-duplicates keeping the first occurrence and the order", () => {
    expect(
      mergePathLists([
        ["/a", "/b"],
        ["/b", "/c"],
        ["/a", "/d"],
      ]),
    ).toEqual(["/a", "/b", "/c", "/d"]);
  });
  it("drops empty, relative, dot, NUL and newline entries", () => {
    expect(mergePathLists([["", ".", "..", "bin", "./bin", "~/bin", "/ok", "/a\0b", "/a\nb", "/a\rb"]])).toEqual(["/ok"]);
  });
});

describe("resolveHostPath", () => {
  it("leaves PATH untouched on win32 and never runs a shell", async () => {
    const exec: ShellExecFn = async () => {
      throw new Error("must not run");
    };
    expect(await resolveHostPath(deps({ platform: "win32", exec, env: { PATH: "/usr/bin:.:rel" } }))).toBe("/usr/bin:.:rel");
    expect(await resolveHostPath(deps({ platform: "win32", exec, env: {} }))).toBeUndefined();
  });

  it("parses the shell PATH between sentinels, ignoring rc noise before and after", async () => {
    const exec = echoingExec("/Users/u/.local/bin:/opt/homebrew/bin:/usr/bin", { before: "Welcome!\nnvm: loaded\n", after: "\nbye PATH=/evil\n" });
    expect(await resolveHostPath(deps({ exec }))).toBe("/Users/u/.local/bin:/opt/homebrew/bin:/usr/bin:/bin");
  });

  it("runs the shell with -l -i -c and the chosen $SHELL", async () => {
    let call: { file: string; args: readonly string[] } | undefined;
    const exec: ShellExecFn = async (file, args, options) => {
      call = { file, args };
      expect(options.timeoutMs).toBe(3000);
      return echoingExec("/x")(file, args, options);
    };
    await resolveHostPath(deps({ exec, env: { PATH: "/usr/bin", SHELL: "/bin/bash" } }));
    expect(call?.file).toBe("/bin/bash");
    expect(call?.args.slice(0, 3)).toEqual(["-l", "-i", "-c"]);
    expect(call?.args[3]).toMatch(/_BEGIN__\$\{PATH\}__FUGUE/);
  });

  it("uses fish syntax for fish", async () => {
    let script = "";
    const exec: ShellExecFn = async (file, args, options) => {
      script = args[3] ?? "";
      return echoingExec("/x")(file, args, options);
    };
    await resolveHostPath(deps({ exec, env: { PATH: "/usr/bin", SHELL: "/opt/homebrew/bin/fish" } }));
    expect(script).toContain("(string join : $PATH)");
  });

  it("falls back to /bin/zsh when $SHELL is unset or relative", async () => {
    const files: string[] = [];
    const exec: ShellExecFn = async (file, args, options) => {
      files.push(file);
      return echoingExec("/x")(file, args, options);
    };
    await resolveHostPath(deps({ exec, env: { PATH: "/usr/bin" } }));
    await resolveHostPath(deps({ exec, env: { PATH: "/usr/bin", SHELL: "sh" } }));
    expect(files).toEqual(["/bin/zsh", "/bin/zsh"]);
  });

  it("falls back to the inherited PATH on a timeout", async () => {
    const exec: ShellExecFn = async () => {
      throw new Error("login shell timed out");
    };
    expect(await resolveHostPath(deps({ exec }))).toBe("/usr/bin:/bin");
  });

  it("falls back to the inherited PATH on a non-zero exit", async () => {
    const exec: ShellExecFn = async () => {
      throw Object.assign(new Error("exit 1"), { code: 1 });
    };
    expect(await resolveHostPath(deps({ exec }))).toBe("/usr/bin:/bin");
  });

  it("falls back when the sentinels are missing", async () => {
    const exec: ShellExecFn = async () => "/evil/bin:/usr/bin";
    expect(await resolveHostPath(deps({ exec }))).toBe("/usr/bin:/bin");
  });

  it("de-duplicates across shell, inherited and well-known dirs, shell first", async () => {
    const exec = echoingExec("/usr/bin:/opt/homebrew/bin:/usr/bin");
    const result = await resolveHostPath(deps({ exec, dirExists: async () => true }));
    expect(result).toBe(["/usr/bin", "/opt/homebrew/bin", "/bin", "/usr/local/bin", "/Users/u/.local/bin"].join(":"));
  });

  it("drops relative, empty and dot entries from both shell and inherited PATH", async () => {
    const exec = echoingExec(".::bin:/Users/u/go/bin");
    const result = await resolveHostPath(deps({ exec, env: { PATH: "/usr/bin:.:tools:" } }));
    expect(result).toBe("/Users/u/go/bin:/usr/bin");
  });

  it("adds well-known dirs only when they exist", async () => {
    const exec = echoingExec("/usr/bin");
    const existing = new Set(["/opt/homebrew/bin", "/Users/u/.local/bin"]);
    const result = await resolveHostPath(deps({ exec, env: { PATH: "/usr/bin" }, dirExists: async (d) => existing.has(d) }));
    expect(result).toBe("/usr/bin:/opt/homebrew/bin:/Users/u/.local/bin");
  });

  it("keeps the inherited PATH when nothing usable remains", async () => {
    const exec: ShellExecFn = async () => {
      throw new Error("x");
    };
    expect(await resolveHostPath(deps({ exec, env: { PATH: "rel:." } }))).toBe("rel:.");
  });
});

describe("resolveHostPath on linux (FUG-319)", () => {
  const linux = (over: Partial<LoginShellPathDeps> = {}): LoginShellPathDeps =>
    deps({ platform: "linux", homeDir: "/home/u", env: { PATH: "/usr/bin:/bin", SHELL: "/usr/bin/zsh" }, ...over });

  it("uses the login-shell PATH first and merges the inherited PATH", async () => {
    const exec = echoingExec("/home/u/.local/bin:/usr/bin", { before: "motd\n" });
    expect(await resolveHostPath(linux({ exec }))).toBe("/home/u/.local/bin:/usr/bin:/bin");
  });

  it("appends only the existing linux well-known dirs, never /opt/homebrew/bin", async () => {
    const exec = echoingExec("/usr/bin");
    const existing = new Set(["/opt/homebrew/bin", "/home/u/.local/bin", "/snap/bin", "/home/u/.npm-global/bin", "/home/linuxbrew/.linuxbrew/bin"]);
    const result = await resolveHostPath(linux({ exec, env: { PATH: "/usr/bin" }, dirExists: async (d) => existing.has(d) }));
    expect(result).toBe("/usr/bin:/home/u/.local/bin:/snap/bin:/home/u/.npm-global/bin:/home/linuxbrew/.linuxbrew/bin");
  });

  it("skips well-known dirs that do not exist", async () => {
    const exec = echoingExec("/usr/bin");
    const result = await resolveHostPath(linux({ exec, env: { PATH: "/usr/bin" }, dirExists: async (d) => d === "/usr/local/bin" }));
    expect(result).toBe("/usr/bin:/usr/local/bin");
  });

  it("falls back to the inherited PATH plus well-known dirs on a timeout or failure", async () => {
    const exec: ShellExecFn = async () => {
      throw new Error("login shell timed out");
    };
    expect(await resolveHostPath(linux({ exec }))).toBe("/usr/bin:/bin");
    expect(await resolveHostPath(linux({ exec: async () => "no sentinels", dirExists: async (d) => d === "/snap/bin" }))).toBe("/usr/bin:/bin:/snap/bin");
  });

  it("asks /bin/sh when $SHELL is missing or relative, and keeps an absolute $SHELL", async () => {
    const files: string[] = [];
    const exec: ShellExecFn = async (file, args, options) => {
      files.push(file);
      return echoingExec("/x")(file, args, options);
    };
    await resolveHostPath(linux({ exec, env: { PATH: "/usr/bin" } }));
    await resolveHostPath(linux({ exec, env: { PATH: "/usr/bin", SHELL: "zsh" } }));
    await resolveHostPath(linux({ exec }));
    expect(files).toEqual(["/bin/sh", "/bin/sh", "/usr/bin/zsh"]);
    expect(pickShell({}, "linux")).toBe("/bin/sh");
    expect(pickShell({}, "darwin")).toBe("/bin/zsh");
  });
});

describe("execShell (real /bin/sh)", () => {
  it("returns stdout with stdin closed", async () => {
    const out = await execShell("/bin/sh", ["-c", "cat; printf ok"], { timeoutMs: 3000 });
    expect(out).toBe("ok");
  });

  it("rejects on a non-zero exit", async () => {
    await expect(execShell("/bin/sh", ["-c", "exit 3"], { timeoutMs: 3000 })).rejects.toThrow();
  });

  it("kills the process tree on timeout", async () => {
    const started = Date.now();
    await expect(execShell("/bin/sh", ["-c", "sleep 30 & sleep 30"], { timeoutMs: 200 })).rejects.toThrow(/timed out/);
    expect(Date.now() - started).toBeLessThan(3000);
  });
});
