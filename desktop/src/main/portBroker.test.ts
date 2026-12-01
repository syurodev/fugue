import type { MessagePortMain } from "electron";
import { describe, expect, it } from "vitest";
import { isTrustedSender, PortBroker } from "./portBroker";

const frame = (url: string) => ({ url });

describe("isTrustedSender", () => {
  const main = frame("app://app/");
  it("accepts the main frame showing app://app/", () => {
    expect(isTrustedSender(main, main)).toBe(true);
  });
  it("refuses a missing frame", () => {
    expect(isTrustedSender(null, main)).toBe(false);
    expect(isTrustedSender(undefined, main)).toBe(false);
  });
  it("refuses a subframe even on the app URL", () => {
    expect(isTrustedSender(frame("app://app/"), main)).toBe(false);
  });
  it.each(["https://evil.example/", "app://other/", "app://app/other.html", "app://app/?x=1", "app://app/#h", "file:///etc/passwd", "not a url", ""])(
    "refuses a main frame at %s",
    (url) => {
      const f = frame(url);
      expect(isTrustedSender(f, f)).toBe(false);
    },
  );
});

function setup() {
  const sent: { message: unknown; ports?: unknown[] }[] = [];
  let running = true;
  const hostlink = { postMessage: (message: unknown, ports?: unknown[]) => sent.push({ message, ports }) };
  let channels = 0;
  const broker = new PortBroker({
    hostlink: () => hostlink,
    runningHostlink: () => (running ? hostlink : null),
    newChannel: () => {
      channels++;
      return { port1: `h${channels}` as unknown as MessagePortMain, port2: `r${channels}` as unknown as MessagePortMain };
    },
  });
  return { broker, sent, stop: () => (running = false) };
}

describe("PortBroker", () => {
  it("gives one end to the hostlink and the other to the renderer", () => {
    const { broker, sent } = setup();
    const main = frame("app://app/");
    const delivered: unknown[] = [];
    expect(broker.grant(7, main, main, (p) => delivered.push(p))).toBe(true);
    expect(sent).toEqual([{ message: { t: "attach", windowId: 7 }, ports: ["h1"] }]);
    expect(delivered).toEqual(["r1"]);
  });

  it("sends nothing for an untrusted sender", () => {
    const { broker, sent } = setup();
    const delivered: unknown[] = [];
    expect(broker.grant(7, frame("https://evil.example/"), frame("app://app/"), (p) => delivered.push(p))).toBe(false);
    expect(sent).toEqual([]);
    expect(delivered).toEqual([]);
  });

  it("attaches again for the same window, which revokes the old port in the hostlink", () => {
    const { broker, sent } = setup();
    const main = frame("app://app/");
    broker.grant(7, main, main, () => undefined);
    broker.grant(7, main, main, () => undefined);
    expect(sent.map((s) => s.message)).toEqual([
      { t: "attach", windowId: 7 },
      { t: "attach", windowId: 7 },
    ]);
  });

  it("tells a running hostlink to drop a closed window and never starts one for it", () => {
    const { broker, sent, stop } = setup();
    broker.release(7);
    expect(sent).toEqual([{ message: { t: "detach", windowId: 7 }, ports: undefined }]);
    stop();
    broker.release(8);
    expect(sent).toHaveLength(1);
  });
});
