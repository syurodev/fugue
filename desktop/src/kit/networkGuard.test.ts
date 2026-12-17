import { describe, expect, it } from "vitest";
import { NETWORK_API } from "./networkGuard";

describe("network guard patterns", () => {
  it.each([
    'await fetch("/x")',
    "const r = fetch (url)",
    "globalThis.fetch(url)",
    "self.fetch(url)",
    "window.fetch(url)",
    "new WebSocket(url)",
    "new window.WebSocket(url)",
    "new XMLHttpRequest()",
    "new EventSource(url)",
    "navigator.sendBeacon(url, data)",
    'import http from "node:http"',
    'import { request } from "https"',
    'import net from "node:net"',
    'const h = await import("node:http")',
    'const h = require("http")',
    "const h = require( 'node:https' )",
  ])("matches %s", (text) => {
    expect(NETWORK_API.test(text)).toBe(true);
  });

  it.each([
    "queryClient.refetch()",
    "await prefetch(key)",
    "data.fetchedAt",
    "const fetched = true",
    "// a fetch of the rows",
    "fetchQuery(key)",
    'import { x } from "./http"',
    'import path from "node:path"',
    'const h = require("./http")',
    "WebSockets are not used",
  ])("leaves %s alone", (text) => {
    expect(NETWORK_API.test(text)).toBe(false);
  });
});
