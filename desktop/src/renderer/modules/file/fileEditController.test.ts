import { describe, expect, it, vi } from "vitest";
import type { CodeEditorSnapshot } from "../../../kit";
import { type EditableFile, type FileChange, type TurnBaseline, WorkspaceFileError } from "../../data";
import { type BufferHandle, type ControllerDeps, FileTabController } from "./fileEditController";

const file = (content: string, version: string, extra: Partial<EditableFile> = {}): EditableFile => ({
  content,
  version,
  size: content.length,
  mtimeNs: 1,
  lineEnding: "lf",
  bom: false,
  finalNewline: true,
  readOnly: false,
  readOnlyReason: "",
  language: "go",
  ...extra,
});

const change = (version: string, extra: Partial<FileChange> = {}): FileChange => ({
  workspaceId: "w",
  rootName: "main",
  path: "a.go",
  version,
  size: 1,
  mtimeNs: 2,
  deleted: false,
  ...extra,
});

/** A buffer that records what the controller asked of it, standing in for the CodeMirror editor. */
class FakeBuffer implements BufferHandle {
  constructor(public value: string) {}
  calls: string[] = [];
  text = () => this.value;
  markSaved = (text: string) => {
    this.calls.push("markSaved");
    return this.value !== text;
  };
  replaceText = (text: string, asSaved: boolean) => {
    this.calls.push(`replace:${asSaved}`);
    this.value = text;
  };
  applyText = (text: string) => {
    this.calls.push("apply");
    this.value = text;
  };
  snapshot = (): CodeEditorSnapshot => ({ state: this.value, baseline: this.value, caret: 4, scrollTop: 30 });
  goTo = (line: number, column?: number) => {
    this.calls.push(`goTo:${line}:${column ?? 0}`);
  };
}

interface Disk {
  current: EditableFile | "gone";
  written: { base: string; content: string }[];
  /** The version the host would answer a save with. */
  nextVersion: string;
  /** When set, a save is refused as changed with this version. */
  conflict?: string;
  refreshed: number;
}

function setup(initial: EditableFile, baseline?: () => Promise<TurnBaseline>) {
  const disk: Disk = { current: initial, written: [], nextVersion: "v2", refreshed: 0 };
  const deps: ControllerDeps = {
    read: async () => {
      if (disk.current === "gone") throw new WorkspaceFileError("not_found");
      return disk.current;
    },
    write: async (base, content) => {
      if (disk.conflict !== undefined) throw new WorkspaceFileError("changed", disk.conflict);
      disk.written.push({ base, content });
      disk.current = file(content, disk.nextVersion);
      return { version: disk.nextVersion, size: content.length, mtimeNs: 3 };
    },
    refreshView: () => void disk.refreshed++,
    ...(baseline ? { readBaseline: baseline } : {}),
  };
  const controller = new FileTabController(deps);
  return { controller, disk };
}

async function editing(content = "one\ntwo", version = "v1") {
  const env = setup(file(content, version));
  await env.controller.startEdit();
  const buffer = new FakeBuffer(content);
  env.controller.attach(buffer);
  return { ...env, buffer };
}

/** Lets the controller's pending reads settle: they are promises, so a few turns of the microtask queue are enough. */
async function flush(): Promise<void> {
  for (let i = 0; i < 10; i++) await Promise.resolve();
}

describe("starting to edit", () => {
  it("reads the file and turns the tab to the editor on the text the host returned", async () => {
    const { controller } = setup(file("a", "v1", { lineEnding: "crlf" }));
    await controller.startEdit();
    expect(controller.getSnapshot()).toMatchObject({ phase: "edit", lineEnding: "crlf", start: { text: "a" }, disk: "synced", modified: false });
  });

  it("stays a viewer, with the reason, when the host says the file is read-only", async () => {
    const { controller } = setup(file("a", "v1", { readOnly: true, readOnlyReason: "root_read_only" }));
    await controller.startEdit();
    expect(controller.getSnapshot()).toMatchObject({ phase: "view", readOnlyReason: "root_read_only" });
  });

  it("stays a viewer and says why when the read fails", async () => {
    const deps: ControllerDeps = { read: async () => Promise.reject(new WorkspaceFileError("outside_root")), write: vi.fn(), refreshView: vi.fn() };
    const controller = new FileTabController(deps);
    await controller.startEdit();
    expect(controller.getSnapshot()).toMatchObject({ phase: "view", loadFailure: "outside_root", readOnlyReason: "outside_root" });
  });
});

describe("saving", () => {
  it("writes exactly the buffer on the version it was read at and takes the new version as its base", async () => {
    const { controller, disk, buffer } = await editing("one\ntwo", "v1");
    buffer.value = "one \ntwo";
    controller.modifiedChanged(true);
    expect(controller.dirty).toBe(true);
    await expect(controller.save()).resolves.toBe("saved");
    expect(disk.written).toEqual([{ base: "v1", content: "one \ntwo" }]);
    expect(buffer.calls).toContain("markSaved");
    expect(controller.getSnapshot()).toMatchObject({ saving: false, modified: false, disk: "synced" });
    buffer.value = "three";
    await controller.save();
    expect(disk.written[1]?.base).toBe("v2");
  });

  it("keeps what was typed while the save was in flight unsaved", async () => {
    const buffer = new FakeBuffer("one");
    // The write is pending; the user types more before it answers.
    let answer: (v: { version: string; size: number; mtimeNs: number }) => void = () => undefined;
    const controller = new FileTabController({
      read: async () => file("one", "v1"),
      write: () => new Promise((resolve) => (answer = resolve)),
      refreshView: () => undefined,
    });
    await controller.startEdit();
    controller.attach(buffer);
    controller.modifiedChanged(true);
    const saving = controller.save();
    buffer.value = "one two three";
    answer({ version: "v2", size: 13, mtimeNs: 3 });
    await expect(saving).resolves.toBe("saved");
    expect(controller.dirty).toBe(true);
    expect(controller.getSnapshot()).toMatchObject({ modified: true, saving: false, disk: "synced" });
  });

  it("ignores the event of its own save, wherever it arrives", async () => {
    const { controller, disk, buffer } = await editing();
    buffer.value = "x";
    controller.modifiedChanged(true);
    const saving = controller.save();
    // The host announces the write before the answer reaches the editor.
    controller.onDiskChange(change("v2"));
    await saving;
    controller.onDiskChange(change("v2"));
    await flush();
    expect(controller.getSnapshot()).toMatchObject({ disk: "synced", updatedByAgent: false, modified: false });
    expect(buffer.calls).toEqual(["markSaved"]);
    expect(disk.written).toHaveLength(1);
  });

  it("shows the banner and writes nothing when the disk moved under a save, and reads the disk version for Compare", async () => {
    const { controller, disk, buffer } = await editing();
    buffer.value = "mine";
    controller.modifiedChanged(true);
    disk.conflict = "v9";
    disk.current = file("theirs", "v9");
    await expect(controller.save()).resolves.toBe("blocked");
    await flush();
    expect(disk.written).toEqual([]);
    expect(controller.getSnapshot()).toMatchObject({ disk: "changed", diskText: "theirs", modified: true });
    expect(buffer.value).toBe("mine");
  });

  it("turns to Deleted when the save finds the file gone", async () => {
    const { controller, disk, buffer } = await editing();
    buffer.value = "mine";
    controller.modifiedChanged(true);
    disk.conflict = "";
    await controller.save();
    expect(controller.getSnapshot()).toMatchObject({ disk: "deleted" });
    await expect(controller.save()).resolves.toBe("blocked");
    expect(buffer.value).toBe("mine");
  });
});

describe("a tab in the background", () => {
  it("saves its unsaved buffer from the text it kept, and starts again from what it saved", async () => {
    const { controller, disk, buffer } = await editing();
    buffer.value = "typed in the background";
    controller.modifiedChanged(true);
    controller.detach();
    expect(controller.dirty).toBe(true);
    await expect(controller.save()).resolves.toBe("saved");
    expect(disk.written).toEqual([{ base: "v1", content: "typed in the background" }]);
    expect(controller.dirty).toBe(false);
    expect(controller.getSnapshot().start).toMatchObject({ text: "typed in the background", snapshot: undefined });
  });
});

describe("a change on disk under a clean tab", () => {
  it("reloads silently with the smallest change, and shows the Updated by agent chip until the user types", async () => {
    const { controller, disk, buffer } = await editing();
    disk.current = file("one\ntwo\nthree", "v7");
    controller.onDiskChange(change("v7"));
    await flush();
    expect(buffer.calls).toEqual(["replace:true"]);
    expect(buffer.value).toBe("one\ntwo\nthree");
    expect(controller.getSnapshot()).toMatchObject({ disk: "synced", updatedByAgent: true, modified: false });
    controller.userEdited();
    expect(controller.getSnapshot().updatedByAgent).toBe(false);
  });

  it("does nothing when only the stamp moved and the bytes are the ones it holds", async () => {
    const { controller, buffer } = await editing();
    controller.onDiskChange(change("v1", { mtimeNs: 99 }));
    await flush();
    expect(buffer.calls).toEqual([]);
    expect(controller.getSnapshot()).toMatchObject({ updatedByAgent: false, disk: "synced" });
  });

  it("follows a change that went back to an earlier version", async () => {
    const { controller, disk, buffer } = await editing();
    buffer.value = "x";
    controller.modifiedChanged(true);
    await controller.save();
    controller.modifiedChanged(false);
    disk.current = file("agent", "v5");
    controller.onDiskChange(change("v5"));
    await flush();
    disk.current = file("x", "v2");
    controller.onDiskChange(change("v2"));
    await flush();
    expect(buffer.value).toBe("x");
    expect(controller.getSnapshot().updatedByAgent).toBe(true);
  });

  it("applies a reload that arrives while the tab is in the background to the state it will mount from", async () => {
    const { controller, disk } = await editing();
    controller.detach();
    expect(controller.getSnapshot().start.snapshot).toBeDefined();
    disk.current = file("new text", "v3");
    controller.onDiskChange(change("v3"));
    await flush();
    expect(controller.getSnapshot().start).toMatchObject({ text: "new text", snapshot: undefined, caret: 4, scrollTop: 30 });
  });
});

describe("a change on disk under a dirty tab (FE-E04)", () => {
  async function dirty() {
    const env = await editing();
    env.buffer.value = "mine";
    env.controller.modifiedChanged(true);
    env.disk.current = file("theirs", "v7");
    env.controller.onDiskChange(change("v7"));
    await flush();
    return env;
  }

  it("keeps the buffer and shows the Changed-on-disk banner", async () => {
    const { controller, buffer } = await dirty();
    expect(buffer.value).toBe("mine");
    expect(buffer.calls).toEqual([]);
    expect(controller.getSnapshot()).toMatchObject({ disk: "changed", diskText: "theirs", keptMine: false, modified: true });
  });

  it("does not save over the change: Save is blocked, and Overwrite is not offered before Keep mine", async () => {
    const { controller, disk } = await dirty();
    await expect(controller.save()).resolves.toBe("blocked");
    await expect(controller.overwrite()).resolves.toBe("idle");
    expect(disk.written).toEqual([]);
  });

  it("Reload drops the user's changes for what is on disk", async () => {
    const { controller, buffer } = await dirty();
    controller.reload();
    expect(buffer.value).toBe("theirs");
    expect(buffer.calls).toEqual(["replace:true"]);
    expect(controller.getSnapshot()).toMatchObject({ disk: "synced", modified: false });
  });

  it("Keep mine keeps the buffer, plain Save stays blocked, and Overwrite saves on top of the version that was shown", async () => {
    const { controller, disk, buffer } = await dirty();
    controller.keepMine();
    expect(controller.getSnapshot().keptMine).toBe(true);
    await expect(controller.save()).resolves.toBe("blocked");
    expect(disk.written).toEqual([]);
    await expect(controller.overwrite()).resolves.toBe("saved");
    expect(disk.written).toEqual([{ base: "v7", content: "mine" }]);
    expect(buffer.value).toBe("mine");
    expect(controller.getSnapshot()).toMatchObject({ disk: "synced", keptMine: false, modified: false });
  });

  it("a newer change after Keep mine asks again", async () => {
    const { controller, disk } = await dirty();
    controller.keepMine();
    disk.current = file("newer", "v8");
    controller.onDiskChange(change("v8"));
    await flush();
    expect(controller.getSnapshot()).toMatchObject({ disk: "changed", keptMine: false, diskText: "newer" });
  });

  it("Compare puts its result in the buffer as an edit; the save after it is still an explicit Overwrite", async () => {
    const { controller, buffer, disk } = await dirty();
    controller.openCompare();
    expect(controller.getSnapshot().compare).toBe(true);
    controller.applyCompare("merged");
    expect(buffer.calls).toEqual(["apply"]);
    expect(controller.getSnapshot()).toMatchObject({ compare: false, keptMine: true, disk: "changed" });
    await expect(controller.save()).resolves.toBe("blocked");
    await controller.overwrite();
    expect(disk.written).toEqual([{ base: "v7", content: "merged" }]);
  });

  it("does not ask again about a change it already showed", async () => {
    const { controller } = await dirty();
    controller.keepMine();
    controller.onDiskChange(change("v7"));
    await flush();
    expect(controller.getSnapshot().keptMine).toBe(true);
  });
});

describe("a file deleted on disk", () => {
  it("shows the banner, keeps the buffer, and disables Save", async () => {
    const { controller, buffer, disk } = await editing();
    buffer.value = "mine";
    controller.modifiedChanged(true);
    controller.onDiskChange(change("", { deleted: true }));
    expect(controller.getSnapshot()).toMatchObject({ disk: "deleted", modified: true });
    await expect(controller.save()).resolves.toBe("blocked");
    expect(buffer.value).toBe("mine");
    expect(disk.written).toEqual([]);
  });

  it("comes back to synced when the file is restored with the bytes it holds", async () => {
    const { controller } = await editing();
    controller.onDiskChange(change("", { deleted: true }));
    controller.onDiskChange(change("v1"));
    expect(controller.getSnapshot().disk).toBe("synced");
  });
});

describe("view-only tabs and lost events", () => {
  it("asks the viewer to read again when its file changed, and the chip goes up once the new text shows", () => {
    const { controller, disk } = setup(file("a", "v1"));
    controller.onDiskChange(change("v2"));
    expect(disk.refreshed).toBe(1);
    controller.markViewUpdated("a");
    expect(controller.getSnapshot().updatedByAgent).toBe(true);
  });

  it("checks the disk when events were lost", async () => {
    const { controller, disk, buffer } = await editing();
    disk.current = file("changed meanwhile", "v4");
    controller.recheck();
    await flush();
    expect(buffer.value).toBe("changed meanwhile");
  });
});

describe("the diff baseline (FE-14)", () => {
  const turn = (content: string, turnId = "t1", existed = true): TurnBaseline => ({ status: "available", turnId, content, existed });

  it("has no baseline until the host or a change gives one", () => {
    const { controller } = setup(file("a", "v1"));
    expect(controller.getSnapshot().diffBase).toEqual({ kind: "none" });
  });

  it("takes the host's start-of-turn copy, and starts the diff over when a later turn replaces it", async () => {
    let answer: TurnBaseline = turn("before", "t1");
    const { controller } = setup(file("a", "v1"), async () => answer);
    await controller.refreshBaseline();
    expect(controller.getSnapshot().diffBase).toMatchObject({ kind: "turn", text: "before", turnId: "t1", existed: true });
    const first = controller.getSnapshot().diffBase;
    await controller.refreshBaseline();
    expect(controller.getSnapshot().diffBase).toEqual(first);
    answer = turn("after", "t2");
    await controller.refreshBaseline();
    const next = controller.getSnapshot().diffBase;
    expect(next).toMatchObject({ kind: "turn", text: "after", turnId: "t2" });
    expect(next.kind === "turn" && first.kind === "turn" && next.revision !== first.revision).toBe(true);
  });

  it("falls back to the last version a clean editing tab showed before it followed the agent, and the turn copy wins once the host has one", async () => {
    let answer: TurnBaseline = { status: "none", turnId: "" };
    const { controller, disk } = setup(file("one", "v1"), async () => answer);
    await controller.startEdit();
    controller.attach(new FakeBuffer("one"));
    disk.current = file("one\ntwo", "v2");
    controller.onDiskChange(change("v2"));
    await flush();
    expect(controller.getSnapshot().diffBase).toMatchObject({ kind: "seen", text: "one" });
    answer = turn("start", "t3");
    await controller.refreshBaseline();
    expect(controller.getSnapshot().diffBase).toMatchObject({ kind: "turn", text: "start" });
  });

  it("falls back to what a view-only tab showed before the agent's change", () => {
    const { controller } = setup(file("a", "v1"));
    controller.markViewUpdated("old text");
    expect(controller.getSnapshot()).toMatchObject({ updatedByAgent: true, diffBase: { kind: "seen", text: "old text" } });
  });

  it("says too_large when the host kept no copy, and treats a failing read as none", async () => {
    const big = setup(file("a", "v1"), async () => ({ status: "too_large", turnId: "t1" }));
    await big.controller.refreshBaseline();
    expect(big.controller.getSnapshot().diffBase).toEqual({ kind: "too_large" });
    const failing = setup(file("a", "v1"), async () => Promise.reject(new Error("down")));
    await failing.controller.refreshBaseline();
    expect(failing.controller.getSnapshot().diffBase).toEqual({ kind: "none" });
  });

  it("ignores an answer that arrives after a newer question", async () => {
    const answers: ((b: TurnBaseline) => void)[] = [];
    const { controller } = setup(file("a", "v1"), () => new Promise<TurnBaseline>((resolve) => answers.push(resolve)));
    const stale = controller.refreshBaseline();
    const fresh = controller.refreshBaseline();
    answers[1]?.(turn("fresh", "t2"));
    await fresh;
    answers[0]?.(turn("stale", "t1"));
    await stale;
    expect(controller.getSnapshot().diffBase).toMatchObject({ text: "fresh" });
  });
});

describe("go to definition (FUG-268)", () => {
  it("hands the buffer text and the caret move to the mounted editor, and nothing when none is mounted", async () => {
    const { controller, buffer } = await editing("alpha\nbeta");
    buffer.value = "alpha\nbeta // typed";
    expect(controller.bufferText()).toBe("alpha\nbeta // typed");
    controller.goTo(2, 3);
    expect(buffer.calls).toContain("goTo:2:3");
    controller.detach();
    expect(controller.bufferText()).toBeUndefined();
    controller.goTo(1, 1);
    expect(buffer.calls.filter((c) => c.startsWith("goTo"))).toHaveLength(1);
  });
});
