// The frame's data against the fake host over the real transport: what the sidebar reads (workspaces,
// sessions, pending requests) and how it follows the host's `vendor-sessions` and `workspaces` topics.
// It reads through a QueryObserver on the hooks' own keys, which is what `useQuery` does.

import { create } from "@bufbuild/protobuf";
import { QueryObserver } from "@tanstack/react-query";
import { describe, expect, it } from "vitest";
import { ListWindowsResponseSchema, type PutWindowRequest, PutWindowResponseSchema } from "../../gen/fugue/appstate/v1/appstate_pb";
import { ListSessionsResponseSchema, Vendor, type VendorSession, VendorSessionSchema } from "../../gen/fugue/vendors/v1/vendors_pb";
import { ListWorkspacesResponseSchema } from "../../gen/fugue/workspace/v1/workspace_pb";
import { until } from "../../testing/harness";
import { deriveFrameSessions, deriveFrameWorkspaces, type FrameSessionVM } from "./frameModel";
import { queryKeys } from "./queryKeys";
import { jsonBytes, pendingObject } from "./testing/dataFixtures";
import { eventMessage, snapshotMessage, startDataLayer } from "./testing/dataHarness";

const wire = (id: string, workspaceId: string, state = "ready", updatedAt = "2026-12-01T00:00:00Z"): VendorSession =>
  create(VendorSessionSchema, { sessionId: id, vendor: Vendor.CLAUDE, state, workspaceId, rootName: "desktop", model: "m", updatedAt });

/** A host whose session and workspace lists the test changes. */
function frameHost() {
  const sessions: VendorSession[] = [wire("s1", "ws1", "ready", "2026-12-01T00:00:00Z"), wire("s2", "ws2", "running", "2026-12-02T00:00:00Z")];
  let workspaces = [
    { id: "ws1", name: "fugue" },
    { id: "ws2", name: "base-doc" },
  ];
  return {
    sessions,
    setWorkspaces: (next: typeof workspaces) => {
      workspaces = next;
    },
    options: {
      vendor: { listSessions: () => create(ListSessionsResponseSchema, { sessions: [...sessions] }) },
      workspace: { listWorkspaces: () => create(ListWorkspacesResponseSchema, { workspaces }) },
    },
  };
}

async function observe(layer: Awaited<ReturnType<typeof startDataLayer>>) {
  const { queryClient, composer, store } = layer.data;
  const sessions = new QueryObserver(queryClient, { queryKey: queryKeys.vendorSessions, queryFn: () => composer.listSessions() });
  const workspaces = new QueryObserver(queryClient, { queryKey: queryKeys.workspaces, queryFn: () => composer.listWorkspaces() });
  const stopSessions = sessions.subscribe(() => undefined);
  const stopWorkspaces = workspaces.subscribe(() => undefined);
  await until(() => sessions.getCurrentResult().isSuccess && workspaces.getCurrentResult().isSuccess);
  return {
    frameSessions: (): readonly FrameSessionVM[] => deriveFrameSessions(sessions.getCurrentResult().data ?? [], store.getState().interactions.items),
    frameWorkspaces: () => deriveFrameWorkspaces(workspaces.getCurrentResult().data ?? []),
    stop: () => {
      stopSessions();
      stopWorkspaces();
    },
  };
}

describe("frame data against the fake host", () => {
  it("lists workspaces and sessions grouped by workspace id, newest activity first", async () => {
    const host = frameHost();
    const layer = await startDataLayer(host.options);
    const frame = await observe(layer);
    expect(frame.frameWorkspaces().map((w) => w.name)).toEqual(["fugue", "base-doc"]);
    const sessions = frame.frameSessions();
    expect(sessions.map((s) => s.id)).toEqual(["s2", "s1"]);
    expect(sessions.filter((s) => s.workspaceId === "ws1").map((s) => s.id)).toEqual(["s1"]);
    expect(sessions.filter((s) => s.workspaceId === "ws2").map((s) => s.id)).toEqual(["s2"]);
    expect(sessions[0]?.status).toBe("running");
    frame.stop();
  });

  it("subscribes to the host's session and workspace topics", async () => {
    const layer = await startDataLayer(frameHost().options);
    await until(() => layer.feeds.subscribedTo("vendor-sessions") > 0 && layer.feeds.subscribedTo("workspaces") > 0);
  });

  it("shows a session the host created without a reload", async () => {
    const host = frameHost();
    const layer = await startDataLayer(host.options);
    const frame = await observe(layer);
    await until(() => layer.feeds.subscribedTo("vendor-sessions") > 0);
    host.sessions.push(wire("s3", "ws1", "ready", "2026-12-03T00:00:00Z"));
    layer.feeds.push("vendor-sessions", eventMessage(5, "vendor_session.created", jsonBytes({ session_id: "s3", state: "ready" })));
    await until(() => frame.frameSessions().some((s) => s.id === "s3"));
    expect(frame.frameSessions()[0]?.id).toBe("s3");
    frame.stop();
  });

  it("follows a state change to running and back", async () => {
    const host = frameHost();
    const layer = await startDataLayer(host.options);
    const frame = await observe(layer);
    await until(() => layer.feeds.subscribedTo("vendor-sessions") > 0);
    const s1 = host.sessions[0] as VendorSession;
    s1.state = "running";
    layer.feeds.push("vendor-sessions", eventMessage(6, "vendor_session.state_changed", jsonBytes({ session_id: "s1", state: "running" })));
    await until(() => frame.frameSessions().find((s) => s.id === "s1")?.status === "running");
    s1.state = "ready";
    layer.feeds.push("vendor-sessions", eventMessage(7, "vendor_session.state_changed", jsonBytes({ session_id: "s1", state: "ready" })));
    await until(() => frame.frameSessions().find((s) => s.id === "s1")?.status === "ready");
    frame.stop();
  });

  it("drops a session that is gone once the topic resyncs", async () => {
    const host = frameHost();
    const layer = await startDataLayer(host.options, (request) =>
      request.topic === "vendor-sessions" ? [snapshotMessage(1, "inc-A", jsonBytes({ sessions: [] }))] : [],
    );
    const frame = await observe(layer);
    await until(() => layer.feeds.subscribedTo("vendor-sessions") > 0);
    host.sessions.splice(0, 1);
    layer.feeds.resync("vendor-sessions");
    await until(() => frame.frameSessions().length === 1);
    expect(frame.frameSessions().map((s) => s.id)).toEqual(["s2"]);
    frame.stop();
  });

  it("marks a session as needing approval while a request of it is pending, and clears it when resolved", async () => {
    const host = frameHost();
    const layer = await startDataLayer(host.options, (request) =>
      request.topic === "interaction" ? [snapshotMessage(1, "inc-A", jsonBytes([pendingObject("r1", { session_id: "s2" })]))] : [],
    );
    const frame = await observe(layer);
    await until(() => frame.frameSessions().find((s) => s.id === "s2")?.status === "needs_approval");
    expect(frame.frameSessions().find((s) => s.id === "s2")?.pendingCount).toBe(1);
    layer.feeds.push("interaction", eventMessage(2, "resolved", jsonBytes({ request_id: "r1", outcome: "answered" })));
    await until(() => frame.frameSessions().find((s) => s.id === "s2")?.status === "running");
    frame.stop();
  });

  it("reads the workspace list again when the host reports a change", async () => {
    const host = frameHost();
    const layer = await startDataLayer(host.options);
    const frame = await observe(layer);
    await until(() => layer.feeds.subscribedTo("workspaces") > 0);
    host.setWorkspaces([{ id: "ws1", name: "fugue" }]);
    layer.feeds.push("workspaces", eventMessage(3, "deleted", jsonBytes({ id: "ws2" })));
    await until(() => frame.frameWorkspaces().length === 1);
    frame.stop();
  });
});

describe("window layout against the fake host", () => {
  it("restores this window's record and writes the layout back under CAS, through the allowlisted calls", async () => {
    const puts: PutWindowRequest[] = [];
    const text = new TextEncoder();
    const layer = await startDataLayer({
      appstate: {
        listWindows: () =>
          create(ListWindowsResponseSchema, {
            windows: [
              {
                windowId: "7d4c1c1e-2b4a-4a39-9a0e-3a5d3d0f6a11",
                revision: 3n,
                layout: text.encode('{"schema_version":1,"columns":[]}'),
                updatedAt: { seconds: 1000n, nanos: 0 },
              },
            ],
          }),
        putWindow: (req) => {
          puts.push(req);
          return create(PutWindowResponseSchema, { revision: req.expectedRevision + 1n });
        },
      },
    });
    const claimed = await layer.data.windowLayout.load();
    expect(claimed).toMatchObject({ windowId: "7d4c1c1e-2b4a-4a39-9a0e-3a5d3d0f6a11", layout: '{"schema_version":1,"columns":[]}', revision: 3n });
    layer.data.windowLayout.save('{"schema_version":1,"columns":[{"weight":1,"slots":[{"kind":"empty"}]}]}');
    await layer.data.windowLayout.flush();
    expect(puts).toHaveLength(1);
    expect(puts[0]?.windowId).toBe("7d4c1c1e-2b4a-4a39-9a0e-3a5d3d0f6a11");
    expect(puts[0]?.expectedRevision).toBe(3n);
    expect(new TextDecoder().decode(puts[0]?.layout)).toContain('"kind":"empty"');
    expect(puts[0]?.commandId).not.toBe("");
  });
});
