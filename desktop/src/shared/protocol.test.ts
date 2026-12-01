import { describe, expect, it } from "vitest";
import { MAX_CREDIT_GRANT_BYTES, parsePortRequest } from "./protocol";

describe("parsePortRequest", () => {
  it("accepts well-formed requests", () => {
    expect(parsePortRequest({ t: "open", id: 1, path: "/a/B", kind: "unary", body: new Uint8Array(2) })).toMatchObject({ t: "open", id: 1 });
    expect(parsePortRequest({ t: "credit", id: 1, bytes: 10 })).toEqual({ t: "credit", id: 1, bytes: 10 });
    expect(parsePortRequest({ t: "cancel", id: 3 })).toEqual({ t: "cancel", id: 3 });
  });

  it.each([
    ["not an object", 42],
    ["null", null],
    ["unknown type", { t: "hello", id: 1 }],
    ["missing id", { t: "cancel" }],
    ["fractional id", { t: "cancel", id: 1.5 }],
    ["zero id", { t: "cancel", id: 0 }],
    ["string id", { t: "cancel", id: "1" }],
    ["open with a non-string path", { t: "open", id: 1, path: 5, kind: "unary", body: new Uint8Array() }],
    ["open with a bad kind", { t: "open", id: 1, path: "/a", kind: "bidi", body: new Uint8Array() }],
    ["open with a body that is not bytes", { t: "open", id: 1, path: "/a", kind: "unary", body: "x" }],
    ["credit of zero", { t: "credit", id: 1, bytes: 0 }],
    ["negative credit", { t: "credit", id: 1, bytes: -5 }],
    ["credit above the cap", { t: "credit", id: 1, bytes: MAX_CREDIT_GRANT_BYTES + 1 }],
    ["credit that is NaN", { t: "credit", id: 1, bytes: Number.NaN }],
  ])("drops %s", (_name, raw) => {
    expect(parsePortRequest(raw)).toBeNull();
  });
});
