import { describe, expect, it } from "vitest";
import { checkWorkspaceName, patchConfigName, quoteTomlString } from "./tomlName";
import { WorkspaceFailure } from "./workspaceTypes";

describe("patchConfigName (DA-E20)", () => {
  it("replaces the top-level name line and keeps every other line byte for byte", () => {
    const raw = '# a comment\nname = "old"\nmode = "strict"\n\n[teams]\nmax_agents = 3\nname = "not the workspace"\n';
    expect(patchConfigName(raw, "new")).toBe('# a comment\nname = "new"\nmode = "strict"\n\n[teams]\nmax_agents = 3\nname = "not the workspace"\n');
  });

  it("adds the name as the first line when the file has none", () => {
    expect(patchConfigName('mode = "strict"\n', "api")).toBe('name = "api"\nmode = "strict"\n');
    expect(patchConfigName("", "api")).toBe('name = "api"\n');
  });

  it("does not take a key that only starts with name", () => {
    expect(patchConfigName('namespace = "x"\n', "api")).toBe('name = "api"\nnamespace = "x"\n');
  });

  it("keeps CRLF line endings", () => {
    expect(patchConfigName('name = "old"\r\nmode = "x"\r\n', "new")).toBe('name = "new"\r\nmode = "x"\r\n');
  });

  it("escapes quotes and backslashes in the name", () => {
    expect(quoteTomlString('a"b\\c')).toBe('"a\\"b\\\\c"');
    expect(patchConfigName('name = "old"\n', 'a"b')).toBe('name = "a\\"b"\n');
  });

  it("refuses a name that is blank or carries control characters", () => {
    expect(checkWorkspaceName("   ")).not.toBeNull();
    expect(checkWorkspaceName("a\nb")).not.toBeNull();
    expect(checkWorkspaceName("fine name")).toBeNull();
    expect(() => patchConfigName('name = "old"\n', " ")).toThrow(WorkspaceFailure);
  });

  it.each([
    ['"name" = "old"\n', "a quoted key"],
    ["'name' = \"old\"\n", "a single-quoted key"],
    ['name.first = "old"\n', "a dotted key"],
    ['name = "a"\nname = "b"\n', "two name keys"],
    ['name = """\nold\n"""\n', "a multi-line name"],
  ])("refuses %j (%s) instead of half applying the edit", (raw) => {
    expect(() => patchConfigName(raw, "new")).toThrowError(expect.objectContaining({ kind: "name_patch" }));
  });

  it("does not read a name line inside a multi-line string as the key", () => {
    const raw = 'notes = """\nname = "inside"\n"""\nmode = "x"\n';
    expect(patchConfigName(raw, "api")).toBe(`name = "api"\n${raw}`);
  });
  it("refuses a file that mixes CRLF and LF line endings", () => {
    expect(() => patchConfigName('name = "old"\r\nmode = "x"\ny = 1\n', "api")).toThrow(WorkspaceFailure);
  });

  it("keeps a CRLF file CRLF", () => {
    expect(patchConfigName('name = "old"\r\nmode = "x"\r\n', "api")).toBe('name = "api"\r\nmode = "x"\r\n');
  });

  it("ignores triple quotes inside a trailing comment", () => {
    const raw = 'foo = "bar" # use """ here\nname = "old"\n';
    expect(patchConfigName(raw, "api")).toBe('foo = "bar" # use """ here\nname = "api"\n');
  });

  it("keeps a hash inside a string from hiding triple quotes", () => {
    const raw = 'notes = "a # b" ; x\nnotes2 = """\nname = "inside"\n"""\n';
    expect(patchConfigName(raw, "api")).toBe(`name = "api"\n${raw}`);
  });
});
