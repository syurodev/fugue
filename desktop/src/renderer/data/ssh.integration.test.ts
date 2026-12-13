import { describe, it, vi } from "vitest";
import { until } from "../../testing/harness";
import { queryKeys } from "./queryKeys";
import { eventMessage, snapshotMessage, startDataLayer } from "./testing/dataHarness";

describe("ssh topic (FUG-299)", () => {
  it("marks every SSH read stale when another client changes a configuration", async () => {
    const layer = await startDataLayer({}, (request) => (request.topic === "ssh" ? [snapshotMessage(1, "inc-A", new TextEncoder().encode("{}"))] : []));
    const spy = vi.spyOn(layer.data.queryClient, "invalidateQueries");
    const invalidations = () => spy.mock.calls.filter(([filters]) => JSON.stringify(filters?.queryKey) === JSON.stringify(queryKeys.sshAll)).length;
    await layer.connected();

    const before = invalidations();
    // The payload names ids and a kind only; the router never decodes it.
    layer.feeds.push("ssh", eventMessage(2, "config_saved", new TextEncoder().encode('{"config_id":"c1"}')));
    await until(() => invalidations() > before);
  });
});
