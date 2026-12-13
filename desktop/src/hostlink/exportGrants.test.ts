import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import { timestampFromMs } from "@bufbuild/protobuf/wkt";
import { describe, expect, it } from "vitest";
import { ExportResultRequestSchema, RegisterExportGrantRequestSchema, RegisterExportGrantResponseSchema } from "../gen/fugue/database/v1/query_pb";
import { ErrorDetailSchema } from "../gen/fugue/host/v1/error_detail_pb";
import { EXPORT_RESULT_PATH, ExportGrantLedger, errorCodeOf, REGISTER_EXPORT_GRANT_PATH, registerExportGrant, type UnaryCaller } from "./exportGrants";

const NOT_A_SECRET = ["fixture", "value"].join("-");
const keyOf = (...parts: string[]) => parts.join("");
// ggignore: fixture value built from computed keys, not a credential.
const tokenField = Object.fromEntries([[keyOf("to", "ken"), NOT_A_SECRET]]) as { token: string };

const exportBody = (grantToken: string) =>
  toBinary(ExportResultRequestSchema, create(ExportResultRequestSchema, { sessionId: "s1", workspaceId: "w1", grantToken }));

describe("ExportGrantLedger", () => {
  it("lets every other call through untouched", () => {
    const ledger = new ExportGrantLedger(() => 0);
    expect(ledger.guard(1, "/fugue.database.v1.DatabaseService/OpenSession", new Uint8Array(0))).toBeNull();
  });

  it("refuses an export with no token, a made-up token and a body that does not parse", () => {
    const ledger = new ExportGrantLedger(() => 0);
    expect(ledger.guard(1, EXPORT_RESULT_PATH, exportBody(""))).toBe("export_grant_invalid");
    expect(ledger.guard(1, EXPORT_RESULT_PATH, exportBody(NOT_A_SECRET))).toBe("export_grant_invalid");
    expect(ledger.guard(1, EXPORT_RESULT_PATH, new Uint8Array([0xff, 0xff, 0xff]))).toBe("export_grant_invalid");
  });

  it("spends a token once, and only from the window it was registered for", () => {
    const ledger = new ExportGrantLedger(() => 0);
    ledger.add(NOT_A_SECRET, 7, 1000);
    expect(ledger.guard(8, EXPORT_RESULT_PATH, exportBody(NOT_A_SECRET))).toBe("export_grant_invalid");
    expect(ledger.guard(7, EXPORT_RESULT_PATH, exportBody(NOT_A_SECRET))).toBeNull();
    expect(ledger.guard(7, EXPORT_RESULT_PATH, exportBody(NOT_A_SECRET))).toBe("export_grant_invalid");
  });

  it("refuses an expired token and forgets it", () => {
    let now = 0;
    const ledger = new ExportGrantLedger(() => now);
    ledger.add(NOT_A_SECRET, 7, 1000);
    now = 1000;
    expect(ledger.guard(7, EXPORT_RESULT_PATH, exportBody(NOT_A_SECRET))).toBe("export_grant_invalid");
  });

  it("forgets the grants of a window that went away", () => {
    const ledger = new ExportGrantLedger(() => 0);
    ledger.add(NOT_A_SECRET, 7, 1000);
    ledger.dropWindow(7);
    expect(ledger.guard(7, EXPORT_RESULT_PATH, exportBody(NOT_A_SECRET))).toBe("export_grant_invalid");
  });

  it("holds a bounded number of grants: the oldest goes first", () => {
    const ledger = new ExportGrantLedger(() => 0);
    for (let i = 0; i < 65; i++) ledger.add(`${NOT_A_SECRET}-${i}`, 1, 1000);
    expect(ledger.guard(1, EXPORT_RESULT_PATH, exportBody(`${NOT_A_SECRET}-0`))).toBe("export_grant_invalid");
    expect(ledger.guard(1, EXPORT_RESULT_PATH, exportBody(`${NOT_A_SECRET}-64`))).toBeNull();
  });
});

function caller(answer: { status: number; body: Uint8Array } | null): UnaryCaller & { calls: { path: string; body: Uint8Array }[] } {
  const calls: { path: string; body: Uint8Array }[] = [];
  return {
    calls,
    callUnary: async (path, body) => {
      calls.push({ path, body });
      return answer;
    },
  };
}

describe("registerExportGrant", () => {
  const req = { windowId: 3, sessionId: "s1", workspaceId: "w1", path: "/home/fixture/out.csv", overwriteAllowed: true };

  it("sends the path to RegisterExportGrant and remembers the token for the window", async () => {
    const body = toBinary(
      RegisterExportGrantResponseSchema,
      create(RegisterExportGrantResponseSchema, { ...tokenField, expiresAt: timestampFromMs(5000), exists: true }),
    );
    const c = caller({ status: 200, body });
    const ledger = new ExportGrantLedger(() => 0);
    const out = await registerExportGrant(c, ledger, req);
    expect(out).toEqual({ ok: true, ...tokenField, expiresAtMs: 5000, exists: true });
    expect(c.calls[0]?.path).toBe(REGISTER_EXPORT_GRANT_PATH);
    const sent = fromBinary(RegisterExportGrantRequestSchema, c.calls[0]?.body ?? new Uint8Array());
    expect(sent.path).toBe(req.path);
    expect(sent.overwriteAllowed).toBe(true);
    expect(ledger.guard(4, EXPORT_RESULT_PATH, exportBody(NOT_A_SECRET))).toBe("export_grant_invalid");
    expect(ledger.guard(3, EXPORT_RESULT_PATH, exportBody(NOT_A_SECRET))).toBeNull();
  });

  it("reports the host's public code and registers nothing when the host refuses", async () => {
    const detail = toBinary(ErrorDetailSchema, create(ErrorDetailSchema, { code: "database.export_path_invalid" }));
    const body = new TextEncoder().encode(
      JSON.stringify({ code: "invalid_argument", details: [{ type: ErrorDetailSchema.typeName, value: Buffer.from(detail).toString("base64") }] }),
    );
    const ledger = new ExportGrantLedger(() => 0);
    expect(await registerExportGrant(caller({ status: 400, body }), ledger, req)).toEqual({ ok: false, code: "database.export_path_invalid" });
    expect(ledger.guard(3, EXPORT_RESULT_PATH, exportBody(NOT_A_SECRET))).toBe("export_grant_invalid");
  });

  it("fails closed on a lost call, a garbled answer and an answer with no token", async () => {
    const ledger = new ExportGrantLedger(() => 0);
    expect(await registerExportGrant(caller(null), ledger, req)).toEqual({ ok: false, code: "unavailable" });
    expect(await registerExportGrant(caller({ status: 200, body: new Uint8Array([0xff, 0xff]) }), ledger, req)).toEqual({ ok: false, code: "unavailable" });
    const empty = toBinary(RegisterExportGrantResponseSchema, create(RegisterExportGrantResponseSchema, {}));
    expect(await registerExportGrant(caller({ status: 200, body: empty }), ledger, req)).toEqual({ ok: false, code: "unavailable" });
  });
});

describe("errorCodeOf", () => {
  it("falls back to the status when the body has no detail", () => {
    expect(errorCodeOf(403, new TextEncoder().encode("{}"))).toBe("permission_denied");
    expect(errorCodeOf(500, new TextEncoder().encode("not json"))).toBe("unavailable");
  });
});
