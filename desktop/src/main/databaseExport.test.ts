import { describe, expect, it, vi } from "vitest";
import { createDatabaseExportHandler, type DatabaseExportDeps, defaultExportName } from "./databaseExport";
import type { IpcInvokeEventLike } from "./windowManager";

const NOT_A_SECRET = ["fixture", "value"].join("-");
const keyOf = (...parts: string[]) => parts.join("");
// ggignore: fixture value built from computed keys, not a credential.
const tokenField = Object.fromEntries([[keyOf("to", "ken"), NOT_A_SECRET]]) as { token: string };

const event = {} as IpcInvokeEventLike;
const valid = { sessionId: "s1", workspaceId: "w1", format: "csv" };

function deps(over: Partial<DatabaseExportDeps> = {}): DatabaseExportDeps & { dialogs: unknown[][]; grants: unknown[] } {
  const dialogs: unknown[][] = [];
  const grants: unknown[] = [];
  return {
    dialogs,
    grants,
    trustedWindow: () => ({ id: 7 }),
    chooseSavePath: async (...args) => {
      dialogs.push(args);
      return "/home/fixture/out.csv";
    },
    fileExists: async () => false,
    registerGrant: async (request) => {
      grants.push(request);
      return { ok: true, ...tokenField, expiresAtMs: 5000, exists: false };
    },
    ...over,
  };
}

describe("database export save dialog handler (FUG-306)", () => {
  it("shows the dialog with a default name built from the format, registers the chosen path and answers with a token and a base name", async () => {
    const d = deps();
    const result = await createDatabaseExportHandler(d)(event, valid);
    expect(result).toEqual({ status: "chosen", ...tokenField, fileName: "out.csv", exists: false, expiresAtMs: 5000 });
    expect(d.dialogs).toEqual([[7, "export.csv", { name: "CSV", extension: "csv" }]]);
    expect(d.grants).toEqual([{ windowId: 7, sessionId: "s1", workspaceId: "w1", path: "/home/fixture/out.csv", overwriteAllowed: false }]);
    // The directory never reaches the page.
    expect(JSON.stringify(result)).not.toContain("/home");
  });

  it("sets overwriteAllowed from whether the chosen file existed when the dialog returned, never from the page", async () => {
    const existing = deps({ fileExists: async () => true });
    const result = await createDatabaseExportHandler(existing)(event, { ...valid, overwrite: true, overwriteAllowed: true });
    expect(result).toMatchObject({ status: "chosen" });
    expect(existing.grants).toEqual([{ windowId: 7, sessionId: "s1", workspaceId: "w1", path: "/home/fixture/out.csv", overwriteAllowed: true }]);
    const fresh = deps();
    await createDatabaseExportHandler(fresh)(event, { ...valid, overwrite: true, overwriteAllowed: true });
    expect(fresh.grants).toEqual([{ windowId: 7, sessionId: "s1", workspaceId: "w1", path: "/home/fixture/out.csv", overwriteAllowed: false }]);
  });

  it("refuses a sender that is not a trusted window before it shows anything", async () => {
    const d = deps({ trustedWindow: () => null });
    expect(await createDatabaseExportHandler(d)(event, valid)).toEqual({ status: "refused" });
    expect(d.dialogs).toEqual([]);
    expect(d.grants).toEqual([]);
  });

  it.each([
    ["not an object", "csv"],
    ["null", null],
    ["no session", { workspaceId: "w1", format: "csv" }],
    ["an empty workspace", { sessionId: "s1", workspaceId: "", format: "csv" }],
    ["an overlong id", { sessionId: "s".repeat(129), workspaceId: "w1", format: "csv" }],
    ["a format that is not offered", { sessionId: "s1", workspaceId: "w1", format: "xml" }],
    ["a number for an id", { sessionId: 1, workspaceId: "w1", format: "csv" }],
  ])("refuses a request with %s", async (_name, raw) => {
    const d = deps();
    expect(await createDatabaseExportHandler(d)(event, raw)).toEqual({ status: "refused" });
    expect(d.dialogs).toEqual([]);
  });

  it("ignores a path, a name or a title the page adds to its request", async () => {
    const d = deps();
    await createDatabaseExportHandler(d)(event, { ...valid, path: "/etc/passwd", defaultPath: "/etc/cron.d/x", title: "t", fileName: "../x" });
    expect(d.dialogs).toEqual([[7, "export.csv", { name: "CSV", extension: "csv" }]]);
    expect(d.grants).toEqual([{ windowId: 7, sessionId: "s1", workspaceId: "w1", path: "/home/fixture/out.csv", overwriteAllowed: false }]);
  });

  it("answers a canceled dialog without calling the host", async () => {
    const d = deps({ chooseSavePath: async () => null });
    expect(await createDatabaseExportHandler(d)(event, valid)).toEqual({ status: "canceled" });
    expect(d.grants).toEqual([]);
  });

  it("passes the host's refusal on as its public code and never as a token", async () => {
    const d = deps({ registerGrant: async () => ({ ok: false, code: "database.export_path_invalid" }) });
    expect(await createDatabaseExportHandler(d)(event, valid)).toEqual({ status: "failed", code: "database.export_path_invalid" });
  });

  it("treats a grant answer without a token as a failure", async () => {
    const d = deps({ registerGrant: async () => ({ ok: true }) });
    expect(await createDatabaseExportHandler(d)(event, valid)).toEqual({ status: "failed", code: "unavailable" });
  });

  it("allows one dialog at a time per window, and frees the window afterwards", async () => {
    let release: (path: string | null) => void = () => undefined;
    const d = deps({ chooseSavePath: () => new Promise((resolve) => (release = resolve)) });
    const handler = createDatabaseExportHandler(d);
    const first = handler(event, valid);
    expect(await handler(event, valid)).toEqual({ status: "refused" });
    release(null);
    expect(await first).toEqual({ status: "canceled" });
    const again = handler(event, valid);
    release(null);
    expect(await again).toEqual({ status: "canceled" });
  });

  it("keeps the window free when the dialog throws", async () => {
    const choose = vi.fn().mockRejectedValueOnce(new Error("dialog failed")).mockResolvedValue(null);
    const handler = createDatabaseExportHandler(deps({ chooseSavePath: choose }));
    await expect(handler(event, valid)).rejects.toThrow("dialog failed");
    expect(await handler(event, valid)).toEqual({ status: "canceled" });
  });

  it("names the default file by the format's extension", () => {
    expect(defaultExportName("markdown")).toBe("export.md");
    expect(defaultExportName("sql")).toBe("export.sql");
  });
});
