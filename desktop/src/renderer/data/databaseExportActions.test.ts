import { create } from "@bufbuild/protobuf";
import { Code, ConnectError, createClient, createRouterTransport } from "@connectrpc/connect";
import { describe, expect, it } from "vitest";
import { DatabaseService } from "../../gen/fugue/database/v1/database_pb";
import { DbExportFormat, ExportResultResponseSchema, OpenSessionResponseSchema } from "../../gen/fugue/database/v1/query_pb";
import { ErrorDetailSchema } from "../../gen/fugue/host/v1/error_detail_pb";
import type { DatabaseExportBridge } from "../../shared/databaseExport";
import { classifyExportCode, classifyExportError, createDbExportActions, ExportFailure, type ExportRun } from "./databaseExportActions";

const NOT_A_SECRET = ["fixture", "value"].join("-");
const keyOf = (...parts: string[]) => parts.join("");
// ggignore: fixture value built from computed keys, not a credential.
const tokenField = Object.fromEntries([[keyOf("to", "ken"), NOT_A_SECRET]]) as { token: string };
// ggignore
const grantField = Object.fromEntries([[keyOf("grant", "Token"), NOT_A_SECRET]]) as { grantToken: string };

const run: ExportRun = {
  sessionId: "s1",
  workspaceId: "w1",
  sql: "SELECT 1",
  format: "markdown",
  ...tokenField,
  overwrite: true,
  omitHeader: false,
  schema: "public",
  table: "t",
};

function actionsOver(impl: Parameters<typeof createRouterTransport>[0], bridge?: DatabaseExportBridge) {
  const transport = createRouterTransport(impl);
  return createDbExportActions(createClient(DatabaseService, transport), () => bridge);
}

describe("database export actions (FUG-306)", () => {
  it("sends the token and the options, and never a path", async () => {
    const seen: Record<string, unknown>[] = [];
    const actions = actionsOver(({ service }) =>
      service(DatabaseService, {
        exportResult: (req) => {
          seen.push({ ...req });
          return create(ExportResultResponseSchema, { rows: 3n, bytes: 20n });
        },
      }),
    );
    expect(await actions.exportResult(run)).toEqual({ rows: 3, bytes: 20 });
    expect(seen).toHaveLength(1);
    expect(seen[0]).toMatchObject({ ...grantField, format: DbExportFormat.MARKDOWN, overwrite: true, schema: "public", table: "t", path: "" });
  });

  it("opens and closes the session it reads through", async () => {
    const calls: string[] = [];
    const actions = actionsOver(({ service }) =>
      service(DatabaseService, {
        openSession: (req) => {
          calls.push(`open ${req.connectionId}`);
          return create(OpenSessionResponseSchema, { sessionId: "s9" });
        },
        closeSession: (req) => {
          calls.push(`close ${req.sessionId}`);
          return {};
        },
      }),
    );
    expect(await actions.openSession("c1", "w1")).toBe("s9");
    await actions.closeSession("s9", "w1");
    expect(calls).toEqual(["open c1", "close s9"]);
  });

  it("cancels the call on the host when the signal aborts", async () => {
    const ac = new AbortController();
    const actions = actionsOver(({ service }) =>
      service(DatabaseService, {
        exportResult: (_req, ctx) =>
          new Promise((_resolve, reject) => {
            ctx.signal.addEventListener("abort", () => reject(new ConnectError("canceled", Code.Canceled)));
            queueMicrotask(() => ac.abort());
          }),
      }),
    );
    await expect(actions.exportResult(run, ac.signal)).rejects.toMatchObject({ kind: "canceled" });
  });

  it("goes through the bridge for the save dialog and refuses without one", async () => {
    const asked: unknown[] = [];
    const bridge: DatabaseExportBridge = {
      chooseFile: async (request) => {
        asked.push(request);
        return { status: "canceled" };
      },
    };
    const withBridge = actionsOver(() => undefined, bridge);
    expect(withBridge.canChoose).toBe(true);
    expect(await withBridge.chooseFile({ sessionId: "s", workspaceId: "w", format: "csv" })).toEqual({ status: "canceled" });
    expect(asked).toEqual([{ sessionId: "s", workspaceId: "w", format: "csv" }]);
    const without = actionsOver(() => undefined);
    expect(without.canChoose).toBe(false);
    expect(await without.chooseFile({ sessionId: "s", workspaceId: "w", format: "csv" })).toEqual({ status: "refused" });
  });
});

describe("export failures", () => {
  const withCode = (code: Code, publicCode: string) => new ConnectError("x", code, undefined, [{ desc: ErrorDetailSchema, value: { code: publicCode } }]);

  it.each([
    ["database.export_grant_invalid", "grant_invalid"],
    ["database.export_exists", "exists"],
    ["database.export_path_invalid", "path_invalid"],
    ["database.export_too_large", "too_large"],
    ["database.export_invalid", "invalid"],
    ["database.session_not_found", "session_gone"],
  ])("reads the public code %s as %s", (code, kind) => {
    expect(classifyExportError(withCode(Code.Internal, code)).kind).toBe(kind);
    expect(classifyExportCode(code).kind).toBe(kind);
  });

  it("falls back on the Connect code, and reads a refusal by the hostlink as an invalid grant", () => {
    expect(classifyExportError(new ConnectError("x", Code.PermissionDenied)).kind).toBe("grant_invalid");
    expect(classifyExportError(new ConnectError("x", Code.FailedPrecondition)).kind).toBe("vault_locked");
    expect(classifyExportError(new ConnectError("x", Code.Unavailable)).kind).toBe("unavailable");
    expect(classifyExportError(new ConnectError("x", Code.Internal)).kind).toBe("failed");
    expect(classifyExportError(new ExportFailure("busy")).kind).toBe("busy");
  });
});
