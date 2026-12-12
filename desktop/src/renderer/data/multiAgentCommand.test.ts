import { describe, expect, it } from "vitest";
import { multiAgentCommand } from "./multiAgentCommand";

describe("multiAgentCommand (FUG-185)", () => {
  it.each(["swarm", "teamwork", "run-workflow"])("matches /%s in an agy session", (name) => {
    expect(multiAgentCommand("agy", `/${name}`)).toBe(name);
  });

  it("matches only the exact command name, never a prefix or a longer word", () => {
    for (const text of [
      "/swarmish",
      "/swarm2",
      "/swarms",
      "/team",
      "/teamwork-x",
      "/run",
      "/run-workflows",
      "/run_workflow",
      "/Swarm",
      "/SWARM",
      "/",
      "/ swarm",
    ]) {
      expect(multiAgentCommand("agy", text), text).toBeUndefined();
    }
  });

  it("needs the slash: the bare word is plain text", () => {
    expect(multiAgentCommand("agy", "swarm")).toBeUndefined();
    expect(multiAgentCommand("agy", "run-workflow now")).toBeUndefined();
  });

  it("never matches for another vendor, or when the vendor is unknown", () => {
    for (const vendor of ["claude", "codex", "", undefined, "AGY", "agy "]) {
      expect(multiAgentCommand(vendor, "/swarm do it"), String(vendor)).toBeUndefined();
    }
  });

  it("ignores leading whitespace, including a newline", () => {
    expect(multiAgentCommand("agy", "  /swarm")).toBe("swarm");
    expect(multiAgentCommand("agy", "\n\t /teamwork plan")).toBe("teamwork");
  });

  it("ignores the arguments after the command, whatever they hold", () => {
    expect(multiAgentCommand("agy", "/swarm split the migration across workers")).toBe("swarm");
    expect(multiAgentCommand("agy", "/run-workflow\nscript body")).toBe("run-workflow");
    expect(multiAgentCommand("agy", "/swarm /compact")).toBe("swarm");
    expect(multiAgentCommand("agy", "/compact /swarm")).toBeUndefined();
  });

  it("does not match the command inside the prompt or after text", () => {
    expect(multiAgentCommand("agy", "please run /swarm")).toBeUndefined();
    expect(multiAgentCommand("agy", "see\n/swarm")).toBeUndefined();
  });

  it("matches nothing for an empty or blank prompt", () => {
    expect(multiAgentCommand("agy", "")).toBeUndefined();
    expect(multiAgentCommand("agy", "   \n")).toBeUndefined();
  });

  it("does not match a command stuck to punctuation", () => {
    expect(multiAgentCommand("agy", "/swarm,")).toBeUndefined();
    expect(multiAgentCommand("agy", "/swarm:go")).toBeUndefined();
  });
});
