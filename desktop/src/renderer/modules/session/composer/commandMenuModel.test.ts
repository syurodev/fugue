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
  pickedEdit,
  rankNames,
  slashToken,
} from "./commandMenuModel";

const LIST: SessionCommandsVM = {
  revision: 3,
  vendor: [
    { name: "compact", description: "Free up context" },
    { name: "review", description: "" },
    { name: "swarm", description: "(Preview & Quota Heavy) Run a swarm" },
    { name: "recompile", description: "" },
    { name: "init", description: "" },
  ],
  fugue: [
    { name: "fugue:team", available: false },
    { name: "fugue:account", available: true },
  ],
};

/** The token for a caret written as `|` inside the text. */
const at = (marked: string) => {
  const caret = marked.indexOf("|");
  return slashToken(marked.replace("|", ""), caret);
};

describe("slashToken", () => {
  it("opens at the start of the prompt, with the text up to the caret as the query", () => {
    expect(at("/|")).toEqual({ start: 0, end: 1, query: "", atStart: true });
    expect(at("/com|")).toEqual({ start: 0, end: 4, query: "com", atStart: true });
  });
  it("opens after a space, a tab or a newline, and is not at the start", () => {
    expect(at("hello /com|")).toEqual({ start: 6, end: 10, query: "com", atStart: false });
    expect(at("hello\t/c|")).toMatchObject({ start: 6, query: "c", atStart: false });
    expect(at("line one\n/|")).toEqual({ start: 9, end: 10, query: "", atStart: false });
    expect(at(" /c|")).toMatchObject({ start: 1, atStart: false });
  });
  it("opens after another command", () => {
    expect(at("/code-review /|")).toEqual({ start: 13, end: 14, query: "", atStart: false });
    expect(at("/a /b|")).toEqual({ start: 3, end: 5, query: "b", atStart: false });
  });
  it("closes once the caret is past a trailing space, and for an empty prompt", () => {
    expect(at("/compact |")).toBeUndefined();
    expect(at("|")).toBeUndefined();
    expect(at("hello |")).toBeUndefined();
  });
  it("opens nothing for a / inside a word: a path, a URL, a fraction", () => {
    expect(at("see src/|")).toBeUndefined();
    expect(at("src/fo|o")).toBeUndefined();
    expect(at("open https://|")).toBeUndefined();
    expect(at("take 1/|2")).toBeUndefined();
    expect(at("a/b /|")).toMatchObject({ start: 4 });
  });
  it("opens nothing for an absolute path, whose query would hold a second /", () => {
    expect(at("cat /usr/bi|n")).toBeUndefined();
  });
  it("reads the word around a caret in its middle: the query stops at the caret and the word runs on", () => {
    expect(at("/com|pact more")).toEqual({ start: 0, end: 8, query: "com", atStart: true });
    expect(at("a /re|view b")).toEqual({ start: 2, end: 9, query: "re", atStart: false });
  });
  it("needs the caret past the slash, and a collapsed caret inside the text", () => {
    expect(at("|/com")).toBeUndefined();
    expect(slashToken("/com", undefined)).toBeUndefined();
    expect(slashToken("/com", 9)).toBeUndefined();
    expect(slashToken("/com", -1)).toBeUndefined();
  });
});

describe("rankNames", () => {
  it("lists names that start with the text first, then names that contain it, keeping vendor order in each tier", () => {
    expect(rankNames(LIST.vendor, (c) => c.name, "com").map((c) => c.name)).toEqual(["compact", "recompile"]);
    expect(rankNames(["xa", "ab", "ya", "aa"], (n) => n, "a")).toEqual(["ab", "aa", "xa", "ya"]);
  });
  it("matches without regard to case", () => {
    expect(rankNames(["Compact"], (n) => n, "COM")).toEqual(["Compact"]);
  });
  it("lists everything for an empty query and nothing when no name matches", () => {
    expect(rankNames(LIST.vendor, (c) => c.name, "")).toEqual(LIST.vendor);
    expect(rankNames(LIST.vendor, (c) => c.name, "zzz")).toEqual([]);
  });
});

describe("buildMenu", () => {
  it("puts the vendor group first and the fugue group second", () => {
    const { groups } = buildMenu(LIST, "", { draft: false });
    expect(groups.map((g) => g.id)).toEqual(["vendor", "fugue"]);
    expect(groups[0]?.items.map((i) => i.name)).toEqual(LIST.vendor.map((c) => c.name));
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
  it("disables a host command that is not at the start of the prompt, with the reason", () => {
    const fugue = buildMenu(LIST, "fugue:", { draft: false, midPrompt: true }).groups.find((g) => g.id === "fugue");
    expect(fugue?.items.map((i) => [i.name, i.disabled, i.reason])).toEqual([
      ["fugue:team", true, "Only at the start of the prompt"],
      ["fugue:account", true, "Only at the start of the prompt"],
    ]);
    expect(buildMenu(LIST, "com", { draft: false, midPrompt: true }).groups[0]?.items.every((i) => !i.disabled)).toBe(true);
  });
  it("keeps the draft reason in a draft pane mid-prompt", () => {
    const fugue = buildMenu(LIST, "fugue:", { draft: true, midPrompt: true }).groups.find((g) => g.id === "fugue");
    expect(fugue?.items.every((i) => i.reason === "Needs a running session")).toBe(true);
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
  it("carries each vendor description to its row, and the fugue group has none", () => {
    const { groups } = buildMenu(LIST, "", { draft: false });
    expect(groups[0]?.items.map((i) => [i.name, i.description])).toEqual([
      ["compact", "Free up context"],
      ["review", ""],
      ["swarm", "(Preview & Quota Heavy) Run a swarm"],
      ["recompile", ""],
      ["init", ""],
    ]);
    expect(groups[1]?.items.every((i) => i.description === "")).toBe(true);
  });
  it("ranks by name only: a word in a description never matches", () => {
    expect(buildMenu(LIST, "preview", { draft: false }).show).toBe(false);
  });
  it("keeps names and descriptions as plain strings", () => {
    const hostile: SessionCommandsVM = {
      revision: 1,
      vendor: [
        { name: "<img src=x onerror=1>", description: "**bold** <b>x</b>" },
        { name: "**bold**", description: "" },
      ],
      fugue: [],
    };
    const items = flatItems(buildMenu(hostile, "", { draft: false }).groups);
    expect(items.map((i) => i.name)).toEqual(["<img src=x onerror=1>", "**bold**"]);
    expect(items[0]?.description).toBe("**bold** <b>x</b>");
  });
});

describe("pickedEdit", () => {
  const pick = (marked: string, name: string) => {
    const token = at(marked);
    if (!token) throw new Error("no token");
    return pickedEdit(marked.replace("|", ""), token, { name });
  };
  it("makes a lone command the whole prompt, with a space for arguments and the caret after it", () => {
    expect(pick("/co|", "compact")).toEqual({ text: "/compact ", caret: 9 });
  });
  it("replaces only the caret word and keeps the text before and after", () => {
    expect(pick("explain /co| the diff", "compact")).toEqual({ text: "explain /compact the diff", caret: 17 });
    expect(pick("first line\n/re|\nlast line", "review")).toEqual({ text: "first line\n/review \nlast line", caret: 19 });
  });
  it("replaces the whole word when the caret is in its middle", () => {
    expect(pick("/co|mpact rest", "init")).toEqual({ text: "/init rest", caret: 6 });
  });
  it("keeps an earlier command and puts the pick after it", () => {
    expect(pick("/code-review /|", "swarm")).toEqual({ text: "/code-review /swarm ", caret: 20 });
  });
  it("does not double a space that already follows the word", () => {
    const edit = pick("a /c| b", "compact");
    expect(edit).toEqual({ text: "a /compact b", caret: 11 });
    expect(edit.text.charAt(edit.caret - 1)).toBe(" ");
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
