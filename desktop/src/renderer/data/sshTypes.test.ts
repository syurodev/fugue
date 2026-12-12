import { Code, ConnectError } from "@connectrpc/connect";
import { describe, expect, it } from "vitest";
import { ErrorDetailSchema } from "../../gen/fugue/host/v1/error_detail_pb";
import { classifySshError, SshFailure, sshFailureText } from "./sshTypes";

const withCode = (code: Code, publicCode?: string) =>
  new ConnectError("host refusal", code, undefined, publicCode ? [{ desc: ErrorDetailSchema, value: { code: publicCode } }] : undefined);

describe("classifySshError (FUG-287)", () => {
  it("reads a locked vault from FailedPrecondition: the host sets no SSH code for it", () => {
    const failure = classifySshError(withCode(Code.FailedPrecondition));
    expect(failure.kind).toBe("vault_locked");
    expect(sshFailureText(failure)).toBe("The vault is locked. Unlock it to manage SSH configurations.");
  });

  it("keeps the SSH public codes", () => {
    expect(classifySshError(withCode(Code.AlreadyExists, "ssh.name_taken")).kind).toBe("name_taken");
    expect(classifySshError(withCode(Code.InvalidArgument, "ssh.invalid_config")).kind).toBe("invalid_config");
    expect(classifySshError(withCode(Code.InvalidArgument, "ssh.import_invalid")).kind).toBe("import_invalid");
    expect(classifySshError(withCode(Code.NotFound, "ssh.not_found")).kind).toBe("not_found");
  });

  it("tells a cancellation and a timeout from an unreachable host", () => {
    expect(classifySshError(withCode(Code.Canceled)).kind).toBe("canceled");
    expect(classifySshError(withCode(Code.DeadlineExceeded)).kind).toBe("timeout");
    expect(classifySshError(withCode(Code.Unavailable)).kind).toBe("unavailable");
    for (const kind of ["canceled", "timeout", "import_invalid", "invalid_config"] as const) {
      expect(sshFailureText(new SshFailure(kind))).not.toBe("The request failed.");
    }
  });

  it("reads anything else as a plain failure, and passes a classified failure through", () => {
    expect(classifySshError(new Error("boom")).kind).toBe("failed");
    const done = new SshFailure("busy");
    expect(classifySshError(done)).toBe(done);
  });
});
