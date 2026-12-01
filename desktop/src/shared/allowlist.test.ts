import { describe, expect, it } from "vitest";
import { ALLOWED_RULES, checkRequest, methodOf, procedureOf } from "./allowlist";

const HOST = "/fugue.host.v1.HostService";

describe("allowlist", () => {
  it("allows listed methods with the right kind", () => {
    expect(checkRequest(`${HOST}/HostStatus`, "unary", 0)).toBeNull();
    expect(checkRequest(`${HOST}/Subscribe`, "stream", 100)).toBeNull();
  });

  it.each(["Hello", "Shutdown", "AcquireHeavySlot", "NoSuchMethod"])("refuses %s", (name) => {
    expect(checkRequest(`${HOST}/${name}`, "unary", 0)).toBe("not_allowlisted");
    expect(checkRequest(`${HOST}/${name}`, "stream", 0)).toBe("not_allowlisted");
  });

  it("refuses services that are not listed", () => {
    expect(checkRequest("/fugue.vault.v1.VaultService/Unlock", "unary", 0)).toBe("not_allowlisted");
    expect(checkRequest("/other.Service/Method", "unary", 0)).toBe("not_allowlisted");
    expect(checkRequest("", "unary", 0)).toBe("not_allowlisted");
    expect(checkRequest(`${HOST}/hoststatus`, "unary", 0)).toBe("not_allowlisted");
    expect(checkRequest(`${HOST}/HostStatus/`, "unary", 0)).toBe("not_allowlisted");
  });

  it("refuses the wrong call kind", () => {
    expect(checkRequest(`${HOST}/Subscribe`, "unary", 0)).toBe("kind_mismatch");
    expect(checkRequest(`${HOST}/HostStatus`, "stream", 0)).toBe("kind_mismatch");
  });

  it("refuses an oversized request", () => {
    for (const rule of ALLOWED_RULES) {
      expect(checkRequest(procedureOf(rule.method), rule.kind, rule.maxRequestBytes + 1)).toBe("request_too_large");
    }
  });

  it("finds the method of an allowed path only", () => {
    expect(methodOf(`${HOST}/HostStatus`)?.name).toBe("HostStatus");
    expect(methodOf(`${HOST}/Hello`)).toBeUndefined();
  });
});
