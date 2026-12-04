import { describe, expect, it } from "vitest";
import type { SessionCommandsVM } from "../../../data";
import {
  buildMenu,
  firstEnabled,
  flatItems,
  menuKeyAction,
  moveActive,
  NOTE_FROM_LAST_SESSION,
  NOTE_NO_LIST,
  pickedText,
  rankNames,
  slashQuery,
} from "./commandMenuModel";

const LIST: SessionCommandsVM = {
  revision: 3,
  vendor: ["compact", "review", "swarm", "recompile", "init"],
  fugue: [
    { name: "fugue:team", available: false },
    { name: "fugue:account", available: true },
  ],
};

describe("slashQuery", () => {
  it("opens only for a prompt that is a bare command name", () => {
    expect(slashQuery("/")).toBe("");
    expect(slashQuery("/com")).toBe("com");
    expect(slashQuery("hello /com")).toBeUndefined();
    expect(slashQuery(" /com")).toBeUndefined();
    expect(slashQuery("")).toBeUndefined();
  });
  it("closes once the command has an argument or a trailing space", () => {
    expect(slashQuery("/compact ")).toBeUndefined();
    expect(slashQuery("/review src\nmore")).toBeUndefined();
  });
});

describe("rankNames", () => {
  it("lists names that start with the text first, then names that contain it, keeping vendor order in each tier", () => {
    expect(rankNames(LIST.vendor, (n) => n, "com")).toEqual(["compact", "recompile"]);
    expect(rankNames(["xa", "ab", "ya", "aa"], (n) => n, "a")).toEqual(["ab", "aa", "xa", "ya"]);
  });
  it("matches without regard to case", () => {
    expect(rankNames(["Compact"], (n) => n, "COM")).toEqual(["Compact"]);
  });
  it("lists everything for an empty query and nothing when no name matches", () => {
    expect(rankNames(LIST.vendor, (n) => n, "")).toEqual(LIST.vendor);
    expect(rankNames(LIST.vendor, (n) => n, "zzz")).toEqual([]);
  });
});

describe("buildMenu", () => {
  it("puts the vendor group first and the fugue group second", () => {
    const { groups } = buildMenu(LIST, "", { draft: false });
    expect(groups.map((g) => g.id)).toEqual(["vendor", "fugue"]);
    expect(groups[0]?.items.map((i) => i.name)).toEqual(LIST.vendor);
  });
  it("filters both groups and drops an empty group", () => {
    const { groups } = buildMenu(LIST, "fugue:t", { draft: false });
    expect(groups.map((g) => g.id)).toEqual(["fugue"]);
    expect(buildMenu(LIST, "swa", { draft: false }).groups.map((g) => g.id)).toEqual(["vendor"]);
  });
  it("disables a fugue command that is not available, with a reason that names no spec ID", () => {
    const fugue = buildMenu(LIST, "fugue:", { draft: false }).groups.find((g) => g.id === "fugue");
    expect(fugue?.items.map((i) => [i.name, i.disabled, i.reason])).toEqual([
      ["fugue:team", true, "Not available yet"],
      ["fugue:account", false, ""],
    ]);
  });
  it("disables every fugue command in a draft pane", () => {
    const fugue = buildMenu(LIST, "fugue:", { draft: true }).groups.find((g) => g.id === "fugue");
    expect(fugue?.items.every((i) => i.disabled && i.reason === "Needs a running session")).toBe(true);
  });
  it("shows a session without a list no menu", () => {
    expect(buildMenu(undefined, "", { draft: false })).toEqual({ note: "", groups: [], show: false });
  });
  it("tells a draft without a list that commands load after the first send, with no row to pick", () => {
    expect(buildMenu(undefined, "co", { draft: true })).toEqual({ note: NOTE_NO_LIST, groups: [], show: true });
    expect(NOTE_NO_LIST).toBe("Commands load after the first send");
  });
  it("names the source of a draft's remembered list", () => {
    const menu = buildMenu(LIST, "", { draft: true });
    expect(menu.note).toBe(NOTE_FROM_LAST_SESSION);
    expect(menu.note).toBe("from last session");
    expect(menu.show).toBe(true);
    expect(buildMenu(LIST, "", { draft: false }).note).toBe("");
  });
  it("closes a draft's menu when its remembered list has no match", () => {
    expect(buildMenu(LIST, "zzz", { draft: true }).show).toBe(false);
  });
  it("keeps names as plain strings", () => {
    const hostile: SessionCommandsVM = { revision: 1, vendor: ["<img src=x onerror=1>", "**bold**"], fugue: [] };
    expect(flatItems(buildMenu(hostile, "", { draft: false }).groups).map((i) => i.name)).toEqual(["<img src=x onerror=1>", "**bold**"]);
  });
});

describe("pickedText", () => {
  it("makes the command the whole prompt, with a space for arguments", () => {
    expect(pickedText({ name: "compact" })).toBe("/compact ");
  });
});

describe("moveActive", () => {
  const rows = [{ disabled: false }, { disabled: true }, { disabled: false }, { disabled: false }];
  it("steps over disabled rows and wraps at both ends", () => {
    expect(moveActive(rows, 0, "ArrowDown")).toBe(2);
    expect(moveActive(rows, 3, "ArrowDown")).toBe(0);
    expect(moveActive(rows, 0, "ArrowUp")).toBe(3);
    expect(moveActive(rows, 2, "ArrowUp")).toBe(0);
  });
  it("jumps to the first and last enabled row on Home and End", () => {
    expect(moveActive(rows, 2, "Home")).toBe(0);
    expect(moveActive([{ disabled: false }, { disabled: true }], 0, "End")).toBe(0);
    expect(moveActive(rows, 0, "End")).toBe(3);
  });
  it("starts from an end when nothing is highlighted", () => {
    expect(moveActive(rows, -1, "ArrowDown")).toBe(0);
    expect(moveActive(rows, -1, "ArrowUp")).toBe(3);
  });
  it("returns -1 when every row is disabled", () => {
    expect(moveActive([{ disabled: true }], 0, "ArrowDown")).toBe(-1);
    expect(firstEnabled([{ disabled: true }])).toBe(-1);
  });
});

describe("menuKeyAction", () => {
  it("maps the menu keys", () => {
    expect(menuKeyAction("ArrowDown", false)).toBe("move");
    expect(menuKeyAction("Home", false)).toBe("move");
    expect(menuKeyAction("Enter", false)).toBe("pick");
    expect(menuKeyAction("Tab", false)).toBe("pick");
    expect(menuKeyAction("Escape", false)).toBe("close");
    expect(menuKeyAction("a", false)).toBeUndefined();
  });
  it("takes no key while an IME composes", () => {
    for (const key of ["ArrowDown", "Enter", "Tab", "Escape", "Home"]) expect(menuKeyAction(key, true)).toBeUndefined();
  });
});
