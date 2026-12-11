import { describe, expect, it } from "vitest";
import {
  effortIdsForModel,
  effortIdsOf,
  type VendorCapabilityVM,
  type VendorModelsVM,
  type VendorProbeVM,
  type VendorSessionVM,
  type WorkspaceVM,
} from "../../../data";
import {
  AUTO_APPROVES_TOOLTIP,
  buildModelMenu,
  type DraftChoice,
  defaultChoice,
  draftSendGuard,
  effortResetNote,
  modelChipLabel,
  modelLacksEffort,
  permissionChip,
  permissionOptions,
  recentModels,
  seedOverrides,
  type VendorMenuInput,
} from "./draftModel";

const CAP: VendorCapabilityVM = {
  effort: true,
  steer: false,
  modelList: true,
  imageInput: false,
  fileInput: false,
  permissionModeSwitch: "immediate",
  permissionModeOptions: [
    { id: "default", label: "Ask", autoApproves: false },
    { id: "auto", label: "auto", autoApproves: true },
    { id: "plan", label: "Plan", autoApproves: false },
  ],
  liveModelSwitch: false,
  contextUsage: false,
  liveMcpControl: false,
  backgroundTaskControl: false,
};

const session = (over: Partial<VendorSessionVM>): VendorSessionVM => ({
  sessionId: "s",
  vendor: "codex",
  state: "idle",
  waitingReason: "",
  workspaceId: "ws1",
  rootName: "main",
  model: "gpt-5",
  effort: "high",
  title: "",
  permissionMode: "",
  pendingPermissionMode: "",
  closeReason: "",
  resumable: false,
  resumeBlock: "",
  lastTurnUnknown: false,
  activity: "",
  activityThinkingTokens: 0,
  subagentParentItemId: "",
  subagentEvents: 0,
  backgroundAgents: 0,
  teamId: "",
  leadSessionId: "",
  roleName: "",
  branch: "",
  worktreePath: "",
  availablePermissionModes: [],
  createdAt: "",
  updatedAt: "2026-12-01T10:00:00Z",
  ...over,
});

const WS: WorkspaceVM = {
  id: "ws1",
  name: "Fugue",
  roots: [
    { name: "main", missing: false },
    { name: "docs", missing: false },
    { name: "gone", missing: true },
  ],
};

describe("draft defaults", () => {
  it("takes vendor, model, effort and root from the workspace's latest session", () => {
    const choice = defaultChoice("ws1", WS, [
      session({ sessionId: "old", vendor: "claude", model: "sonnet", updatedAt: "2026-11-01T00:00:00Z" }),
      session({ sessionId: "new", rootName: "docs" }),
      session({ sessionId: "other", workspaceId: "ws2", vendor: "agy", updatedAt: "2027-01-01T00:00:00Z" }),
    ]);
    expect(choice).toMatchObject({ vendor: "codex", model: "gpt-5", effort: "high", rootName: "docs", permissionMode: "" });
  });

  it("uses Claude with the vendor defaults when the workspace has no session, and skips a missing root", () => {
    expect(defaultChoice("ws1", WS, [])).toMatchObject({ vendor: "claude", model: "", effort: "", rootName: "main" });
    expect(defaultChoice("ws1", WS, [session({ rootName: "gone" })]).rootName).toBe("main");
  });
});

describe("model chip label", () => {
  it("reads model and effort, the vendor default when the model is empty, and no effort for a vendor without it", () => {
    expect(modelChipLabel("claude", "sonnet", "high", true)).toEqual({ model: "sonnet", effort: "high" });
    expect(modelChipLabel("claude", "", "", true).model).toBe("Claude default");
    expect(modelChipLabel("codex", "gpt-5", "high", false).effort).toBe("");
  });
});

const models = (ids: string[], over: Partial<VendorModelsVM> = {}): VendorModelsVM => ({
  models: ids.map((id, i) => ({ id, label: id.toUpperCase(), isDefault: i === 0, efforts: [], effortsKnown: false })),
  unavailableReason: "",
  refreshing: false,
  ...over,
});
const probe = (vendor: VendorProbeVM["vendor"], over: Partial<VendorProbeVM> = {}): VendorProbeVM => ({
  vendor,
  outcome: "ok",
  login: "logged_in",
  version: "1",
  capability: CAP,
  ...over,
});
const CHOICE: DraftChoice = { vendor: "claude", model: "sonnet", effort: "", permissionMode: "", workspaceId: "ws1", rootName: "main" };

describe("model menu", () => {
  const inputs = (over: Partial<Record<string, VendorMenuInput>> = {}): VendorMenuInput[] => [
    over.claude ?? { vendor: "claude", probe: probe("claude"), models: models(["sonnet", "opus"]), loading: false },
    over.codex ?? { vendor: "codex", probe: probe("codex"), models: models(["gpt-5", "o4"]), loading: false },
    over.agy ?? { vendor: "agy", probe: probe("agy"), models: models(["gemini"]), loading: false },
  ];

  it("starts each vendor with Default, checks the current model and notes the default model's name", () => {
    const [claude] = buildModelMenu(inputs(), CHOICE, "");
    expect(claude?.rows.map((r) => [r.kind, r.id, r.checked])).toEqual([
      ["default", "", false],
      ["model", "sonnet", true],
      ["model", "opus", false],
    ]);
    expect(claude?.rows[0]?.sub).toBe("SONNET");
  });

  const aliasModels = (): VendorModelsVM => ({
    models: [
      { id: "default", label: "Default (recommended)", isDefault: true, efforts: [], effortsKnown: false },
      { id: "opus", label: "Opus", isDefault: false, efforts: [], effortsKnown: false },
    ],
    unavailableReason: "",
    refreshing: false,
  });

  it("shows one default row for a vendor that lists its own default entry, with no note", () => {
    const [claude] = buildModelMenu(inputs({ claude: { vendor: "claude", probe: probe("claude"), models: aliasModels(), loading: false } }), CHOICE, "");
    expect(claude?.rows.map((r) => [r.kind, r.id, r.label, r.sub])).toEqual([
      ["default", "", "Default", ""],
      ["model", "opus", "Opus", ""],
    ]);
    expect(claude?.rows.some((r) => r.label === "Default (recommended)")).toBe(false);
  });

  it("keeps one default row for a vendor without a default entry", () => {
    const [, , agy] = buildModelMenu(
      inputs({
        agy: {
          vendor: "agy",
          probe: probe("agy"),
          models: models(["gemini"], { models: [{ id: "gemini", label: "Gemini", isDefault: false, efforts: [], effortsKnown: false }] }),
          loading: false,
        },
      }),
      CHOICE,
      "",
    );
    expect(agy?.rows.map((r) => [r.kind, r.id, r.sub])).toEqual([
      ["default", "", ""],
      ["model", "gemini", ""],
    ]);
  });

  it("finds the default entry by label or id while searching, as a row that selects its own id", () => {
    const claudeInput = { vendor: "claude" as const, probe: probe("claude"), models: aliasModels(), loading: false };
    for (const q of ["default", "recommended"]) {
      const [claude] = buildModelMenu(inputs({ claude: claudeInput }), CHOICE, q);
      expect(claude?.rows.map((r) => [r.kind, r.id])).toEqual([["model", "default"]]);
    }
    expect(buildModelMenu(inputs({ claude: claudeInput }), CHOICE, "opus")[0]?.rows.map((r) => r.id)).toEqual(["opus"]);
  });

  it("filters across every vendor without regard to case, on id and label, and hides Default while searching", () => {
    const groups = buildModelMenu(inputs(), CHOICE, "GPT");
    expect(groups.map((g) => g.rows.map((r) => r.id))).toEqual([[], ["gpt-5"], []]);
    expect(buildModelMenu(inputs(), CHOICE, "opus")[0]?.rows.map((r) => r.id)).toEqual(["opus"]);
  });

  it("shows the first eight rows and the rest under More models", () => {
    const many = Array.from({ length: 12 }, (_, i) => `m${i}`);
    const [group] = buildModelMenu(inputs({ claude: { vendor: "claude", probe: probe("claude"), models: models(many), loading: false } }), CHOICE, "");
    expect(group?.rows).toHaveLength(8);
    expect(group?.more).toHaveLength(5);
  });

  it("dims a vendor that cannot be used, with its reason and no rows", () => {
    const groups = buildModelMenu(
      inputs({
        claude: { vendor: "claude", probe: probe("claude", { outcome: "not_installed" }), models: undefined, loading: false },
        codex: { vendor: "codex", probe: probe("codex", { login: "logged_out" }), models: models([]), loading: false },
      }),
      CHOICE,
      "",
    );
    expect(groups[0]).toMatchObject({ reason: "Not installed", rows: [] });
    expect(groups[1]).toMatchObject({ reason: "Signed out", rows: [] });
  });

  it("shows one dim line for a vendor that is not installed and keeps the others selectable", () => {
    const groups = buildModelMenu(
      inputs({ codex: { vendor: "codex", probe: probe("codex", { outcome: "not_installed" }), models: models([]), loading: false } }),
      CHOICE,
      "",
    );
    const codex = groups.find((g) => g.vendor === "codex");
    expect(codex).toMatchObject({ reason: "Not installed", rows: [], more: [] });
    for (const g of groups.filter((x) => x.vendor !== "codex")) {
      expect(g.reason).toBeNull();
      expect(g.rows.length).toBeGreaterThan(0);
    }
  });

  it("words a not-installed model listing the same as a not-installed probe", () => {
    const [group] = buildModelMenu(
      inputs({ claude: { vendor: "claude", probe: undefined, models: { ...models([]), unavailableReason: "not_installed" }, loading: false } }),
      CHOICE,
      "",
    );
    expect(group).toMatchObject({ reason: "Not installed", rows: [] });
  });

  it("keeps Default selectable when listing is unsupported, timed out or failed", () => {
    for (const [reason, text] of [
      ["listing_unsupported", "Model list not supported"],
      ["timeout", "Timed out"],
      ["failed", "Could not list models"],
    ] as const) {
      const [group] = buildModelMenu(
        inputs({ claude: { vendor: "claude", probe: probe("claude"), models: models([], { unavailableReason: reason }), loading: false } }),
        CHOICE,
        "",
      );
      expect(group).toMatchObject({ reason: text });
      expect(group?.rows.map((r) => r.kind)).toEqual(["default"]);
    }
  });

  it("an empty list leaves only Default, and a refreshing list shows loading", () => {
    const [group] = buildModelMenu(
      inputs({ claude: { vendor: "claude", probe: probe("claude"), models: models([], { refreshing: true }), loading: false } }),
      CHOICE,
      "",
    );
    expect(group?.rows.map((r) => r.kind)).toEqual(["default"]);
    expect(group?.loading).toBe(true);
  });
});

describe("recent models", () => {
  it("lists at most five distinct models of the vendor and workspace, newest first", () => {
    const sessions = ["a", "b", "a", "c", "d", "e", "f"].map((model, i) => session({ model, updatedAt: `2026-12-0${7 - i}T00:00:00Z` }));
    expect(recentModels([...sessions, session({ vendor: "claude", model: "x" })], "codex", "ws1")).toEqual(["a", "b", "c", "d", "e"]);
  });
});

describe("permission chip", () => {
  it("lists the vendor's own modes, cut to the ones the session offers", () => {
    expect(permissionOptions(CAP, []).map((o) => o.id)).toEqual(["default", "auto", "plan"]);
    expect(permissionOptions(CAP, ["plan", "default"]).map((o) => o.id)).toEqual(["default", "plan"]);
  });

  it("shows Vendor default for a draft that chose nothing and warns on an auto-approving mode", () => {
    expect(permissionChip(CAP, "", "", false)).toMatchObject({ label: "Vendor default", autoApproves: false, readOnly: false });
    expect(permissionChip(CAP, "auto", "", false)).toMatchObject({ label: "auto", autoApproves: true, tooltip: AUTO_APPROVES_TOOLTIP });
  });

  it("shows a pending mode faint with an ellipsis, and a mode outside the options as its raw text", () => {
    expect(permissionChip(CAP, "default", "plan", true)).toMatchObject({ label: "Plan…", pending: true });
    expect(permissionChip(CAP, "bypass", "", true).label).toBe("bypass");
  });

  it("is read only after start when the vendor cannot switch mid-session", () => {
    const fixed = { ...CAP, permissionModeSwitch: "none" as const };
    expect(permissionChip(fixed, "default", "", true).readOnly).toBe(true);
    expect(permissionChip(fixed, "default", "", false).readOnly).toBe(false);
  });
});

describe("seedOverrides (FUG-170)", () => {
  it("starts a new session with the stopped session's vendor, model, effort and root", () => {
    expect(seedOverrides({ vendor: "codex", model: "gpt-5", effort: "high", rootName: "api" })).toEqual({
      vendor: "codex",
      model: "gpt-5",
      effort: "high",
      rootName: "api",
    });
  });

  it("leaves the root to the default when the session had none, and ignores a vendor the app does not know", () => {
    expect(seedOverrides({ vendor: "claude", model: "", effort: "", rootName: "" })).toEqual({ vendor: "claude", model: "", effort: "" });
    expect(seedOverrides({ vendor: "nobody", model: "x", effort: "", rootName: "main" })).toEqual({});
    expect(seedOverrides(undefined)).toEqual({});
  });
});

describe("draft send guard (FUG-191)", () => {
  const ws = (roots: WorkspaceVM["roots"]): WorkspaceVM => ({ id: "ws1", name: "Fugue", roots });

  it("blocks nothing while the workspace is loading or absent", () => {
    expect(draftSendGuard(undefined, "")).toEqual({ blocked: false, hint: null });
  });

  it("blocks a workspace with no source folder and tells the user to add one in Workspace settings", () => {
    expect(draftSendGuard(ws([]), "")).toEqual({
      blocked: true,
      hint: "This workspace has no source folder. Add one in Workspace settings before starting a session.",
    });
  });

  it("blocks a workspace whose only root is missing on disk", () => {
    const guard = draftSendGuard(ws([{ name: "gone", missing: true }]), "");
    expect(guard.blocked).toBe(true);
    expect(guard.hint).toContain("no source folder");
  });

  it("passes when the draft selects one of the usable roots, skipping a missing one", () => {
    expect(draftSendGuard(WS, "docs")).toEqual({ blocked: false, hint: null });
    expect(
      draftSendGuard(
        ws([
          { name: "main", missing: false },
          { name: "gone", missing: true },
        ]),
        "main",
      ).blocked,
    ).toBe(false);
  });

  it("blocks when the selected root is not one of the usable roots and says to pick one", () => {
    const guard = draftSendGuard(WS, "gone");
    expect(guard.blocked).toBe(true);
    expect(guard.hint).toContain("Pick one of its folders in the Workspace chip");
    expect(draftSendGuard(WS, "").hint).toContain("Pick one of its folders in the Workspace chip");
  });
});

describe("per-model effort levels (FUG-222)", () => {
  const entry = (id: string, efforts: string[], effortsKnown: boolean, isDefault = false) => ({ id, label: id, isDefault, efforts, effortsKnown });
  const listing = (...entries: ReturnType<typeof entry>[]): VendorModelsVM => ({ models: entries, unavailableReason: "", refreshing: false });
  const base = effortIdsOf(CAP);

  it("offers exactly the levels the listing gives each model", () => {
    const list = listing(entry("a", ["high"], true), entry("b", ["high", "medium"], true));
    expect(effortIdsForModel(base, list, "a")).toEqual(["high"]);
    expect(effortIdsForModel(base, list, "b")).toEqual(["high", "medium"]);
  });

  it("falls back to the vendor capability for an older listing, an unlisted model and a missing listing", () => {
    const list = listing(entry("old", [], false));
    expect(effortIdsForModel(base, list, "old")).toEqual(base);
    expect(effortIdsForModel(base, list, "unlisted")).toEqual(base);
    expect(effortIdsForModel(base, undefined, "old")).toEqual(base);
    expect(effortIdsForModel(base, { ...list, unavailableReason: "failed" }, "old")).toEqual(base);
  });

  it("offers none for a model the listing says has no effort, and never more than the capability", () => {
    expect(effortIdsForModel(base, listing(entry("n", [], true)), "n")).toEqual([]);
    expect(effortIdsForModel(base, listing(entry("x", ["high", "ultra"], true)), "x")).toEqual(["high"]);
    expect(effortIdsForModel([], listing(entry("x", ["high"], true)), "x")).toEqual([]);
  });

  it("reads the vendor's default entry for an empty model id", () => {
    const list = listing(entry("default", ["high"], true, true), entry("b", ["high", "medium"], true));
    expect(effortIdsForModel(base, list, "")).toEqual(["high"]);
  });

  it("resets an effort the new model lacks and says so, keeps Auto and offered levels", () => {
    expect(modelLacksEffort("medium", ["high"])).toBe(true);
    expect(modelLacksEffort("high", ["high"])).toBe(false);
    expect(modelLacksEffort("", ["high"])).toBe(false);
    expect(effortResetNote("medium", "opus")).toBe("medium is not available for opus; effort reset to the default.");
    expect(effortResetNote("medium", "")).toContain("the vendor default");
  });
});
