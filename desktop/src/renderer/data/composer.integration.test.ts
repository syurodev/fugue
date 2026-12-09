// The composer's data against the fake host over the real transport: the
// first send of a draft session (StartSession, then Send with its own command
// id), a double send, a refusal that keeps the session for the retry, and the
// reads the chips use.

import { create } from "@bufbuild/protobuf";
import { Code } from "@connectrpc/connect";
import { describe, expect, it } from "vitest";
import {
  ListVendorModelsResponseSchema,
  ProbeVendorsResponseSchema,
  type SendRequest,
  SendResponseSchema,
  type StartSessionRequest,
  StartSessionResponseSchema,
  type SteerRequest,
  SteerResponseSchema,
  Vendor,
} from "../../gen/fugue/vendors/v1/vendors_pb";
import { GetWorkspaceResponseSchema, ListWorkspacesResponseSchema } from "../../gen/fugue/workspace/v1/workspace_pb";
import { hostError } from "../../testing/fakeHost";
import { DraftSendError, type DraftStartInput } from "./composerTypes";
import { startDataLayer } from "./testing/dataHarness";

const INPUT: DraftStartInput = { vendor: "codex", workspaceId: "ws1", rootName: "main", model: "gpt-5", effort: "high", permissionMode: "auto", text: "hello" };

function vendorHost(options: { failSendOnce?: boolean; failStart?: string } = {}) {
  const starts: StartSessionRequest[] = [];
  const sends: SendRequest[] = [];
  const steers: SteerRequest[] = [];
  let sendFailures = options.failSendOnce ? 1 : 0;
  return {
    starts,
    sends,
    steers,
    impl: {
      async startSession(req: StartSessionRequest) {
        starts.push(req);
        if (options.failStart) throw hostError("no capacity", Code.ResourceExhausted, options.failStart);
        await new Promise((r) => setTimeout(r, 20));
        return create(StartSessionResponseSchema, { session: { sessionId: "sess-1" } });
      },
      async send(req: SendRequest) {
        sends.push(req);
        if (sendFailures-- > 0) throw hostError("vault locked", Code.FailedPrecondition, "vendor.vault_locked");
        return create(SendResponseSchema, {});
      },
      async steer(req: SteerRequest) {
        steers.push(req);
        return create(SteerResponseSchema, {});
      },
      probeVendors: () =>
        create(ProbeVendorsResponseSchema, {
          probes: [
            {
              vendor: Vendor.CLAUDE,
              outcome: "ok",
              login: "logged_in",
              capability: { effort: true, permissionModeOptions: [{ id: "auto", label: "Auto", autoApproves: true }] },
            },
          ],
        }),
      listVendorModels: () =>
        create(ListVendorModelsResponseSchema, {
          models: [
            { id: "m1", label: "Model 1", isDefault: true, efforts: ["high", "medium"], effortsKnown: true },
            { id: "m2", label: "Model 2" },
          ],
          refreshing: true,
        }),
    },
  };
}

describe("draft session send", () => {
  it("starts the session with the chosen vendor, workspace, root and profile, then sends the prompt with a different command id", async () => {
    const host = vendorHost();
    const layer = await startDataLayer({ vendor: host.impl });
    const sessionId = await layer.data.composer.draftSender().send(INPUT);
    expect(sessionId).toBe("sess-1");
    expect(host.starts).toHaveLength(1);
    const start = host.starts[0];
    expect(start?.vendor).toBe(Vendor.CODEX);
    expect([start?.workspaceId, start?.rootName]).toEqual(["ws1", "main"]);
    expect(start?.profile).toMatchObject({ model: "gpt-5", effort: "high", permissionMode: "auto" });
    expect(host.sends).toHaveLength(1);
    expect(host.sends[0]).toMatchObject({ sessionId: "sess-1", text: "hello" });
    expect(host.sends[0]?.commandId).not.toBe(start?.commandId);
  });

  it("creates one session when send is pressed twice", async () => {
    const host = vendorHost();
    const layer = await startDataLayer({ vendor: host.impl });
    const sender = layer.data.composer.draftSender();
    const first = sender.send(INPUT);
    const second = sender.send(INPUT).catch((e: unknown) => e);
    expect(sender.busy).toBe(true);
    expect(await second).toBeInstanceOf(DraftSendError);
    await first;
    expect(host.starts).toHaveLength(1);
    expect(host.sends).toHaveLength(1);
  });

  it("reports the host's public code and keeps the session for a retry that only sends", async () => {
    const host = vendorHost({ failSendOnce: true });
    const layer = await startDataLayer({ vendor: host.impl });
    const sender = layer.data.composer.draftSender();
    const failure = await sender.send(INPUT).catch((e: unknown) => e);
    expect(failure).toBeInstanceOf(DraftSendError);
    expect((failure as DraftSendError).code).toBe("vendor.vault_locked");
    expect((failure as DraftSendError).sessionId).toBe("sess-1");
    expect(await sender.send(INPUT)).toBe("sess-1");
    expect(host.starts).toHaveLength(1);
    expect(host.sends).toHaveLength(2);
  });

  it("surfaces a start refusal such as vendor.capacity and starts again on the retry", async () => {
    const host = vendorHost({ failStart: "vendor.capacity" });
    const layer = await startDataLayer({ vendor: host.impl });
    const sender = layer.data.composer.draftSender();
    const failure = (await sender.send(INPUT).catch((e: unknown) => e)) as DraftSendError;
    expect(failure.code).toBe("vendor.capacity");
    expect(failure.sessionId).toBeUndefined();
    await sender.send(INPUT).catch(() => undefined);
    expect(host.starts).toHaveLength(2);
    expect(host.sends).toHaveLength(0);
  });
});

describe("composer reads", () => {
  it("maps probes, model lists and workspaces to view models", async () => {
    const host = vendorHost();
    const layer = await startDataLayer({
      vendor: host.impl,
      workspace: {
        listWorkspaces: () => create(ListWorkspacesResponseSchema, { workspaces: [{ id: "ws1", name: "Fugue" }] }),
        getWorkspace: () =>
          create(GetWorkspaceResponseSchema, { workspace: { id: "ws1", name: "Fugue", roots: [{ name: "main", path: "/x", access: "rw", missing: false }] } }),
      },
    });
    const probes = await layer.data.composer.probeVendors();
    expect(probes[0]).toMatchObject({
      vendor: "claude",
      outcome: "ok",
      capability: { effort: true, permissionModeOptions: [{ id: "auto", autoApproves: true }] },
    });
    expect(await layer.data.composer.listVendorModels("claude", "", false)).toEqual({
      models: [
        { id: "m1", label: "Model 1", isDefault: true, efforts: ["high", "medium"], effortsKnown: true },
        // A listing without effort data decodes as unknown, so the vendor capability applies.
        { id: "m2", label: "Model 2", isDefault: false, efforts: [], effortsKnown: false },
      ],
      unavailableReason: "",
      refreshing: true,
    });
    expect(await layer.data.composer.listWorkspaces()).toEqual([{ id: "ws1", name: "Fugue" }]);
    expect(await layer.data.composer.getWorkspace("ws1")).toEqual({ id: "ws1", name: "Fugue", roots: [{ name: "main", missing: false }] });
  });

  it("forwards prompt attachments in both send and draftSender", async () => {
    const host = vendorHost();
    const layer = await startDataLayer({ vendor: host.impl });
    const bytes = new Uint8Array([1, 2, 3]);
    const attachments = [{ name: "note.txt", mediaType: "text/plain", data: bytes }];

    await layer.data.composer.send("sess-1", "hi", attachments);
    await layer.data.composer.draftSender().send({ ...INPUT, attachments });

    expect(host.sends).toHaveLength(2);
    expect(host.sends[0]?.attachments).toMatchObject([{ name: "note.txt", mediaType: "text/plain" }]);
    expect(Array.from(host.sends[0]?.attachments[0]?.data ?? [])).toEqual([1, 2, 3]);
    expect(host.sends[1]?.attachments).toMatchObject([{ name: "note.txt", mediaType: "text/plain" }]);
  });

  it("forwards prompt text and attachments in steer", async () => {
    const host = vendorHost();
    const layer = await startDataLayer({ vendor: host.impl });
    const bytes = new Uint8Array([4, 5]);
    await layer.data.composer.steer("sess-1", "redirect now", [{ name: "diff.txt", mediaType: "text/plain", data: bytes }]);

    expect(host.steers).toHaveLength(1);
    expect(host.steers[0]).toMatchObject({ sessionId: "sess-1", text: "redirect now" });
    expect(Array.from(host.steers[0]?.attachments[0]?.data ?? [])).toEqual([4, 5]);
  });
});
