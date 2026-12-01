import { expect, test } from "bun:test";
import { checkRequest } from "./allowlist";

test("allows only listed procedures with the right kind and size", () => {
  expect(checkRequest("/fugue.host.v1.HostService/Subscribe", "stream", 10)).toBeNull();
  expect(checkRequest("/fugue.host.v1.HostService/Subscribe", "unary", 10)).toBe("kind_mismatch");
  expect(checkRequest("/fugue.host.v1.HostService/Hello", "unary", 10)).toBe("not_allowlisted");
  expect(checkRequest("/fugue.host.v1.HostService/Shutdown", "unary", 0)).toBe("not_allowlisted");
  expect(checkRequest("/fugue.host.v1.HostService/AcquireHeavySlot", "stream", 0)).toBe("not_allowlisted");
  expect(checkRequest("/fugue.vault.v1.VaultService/Unlock", "unary", 0)).toBe("not_allowlisted");
  expect(checkRequest("/fugue.workspace.v1.WorkspaceService/ReadWorkspaceFile", "unary", 1 << 20)).toBe("request_too_large");
  expect(checkRequest(42, "unary", 0)).toBe("path");
});
