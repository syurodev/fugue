import { describe, expect, it } from "vitest";
import { classifyImageSrc, type ImageSrcKind, isPublicImageUrl } from "./remoteImage";

describe("classifyImageSrc", () => {
  const cases: readonly { readonly raw: string; readonly expected: ImageSrcKind }[] = [
    { raw: "./a.png", expected: "local" },
    { raw: "../a.png", expected: "local" },
    { raw: "a.png", expected: "local" },
    { raw: "/tmp/a.png", expected: "local" },
    { raw: "~/a.png", expected: "local" },
    { raw: "file:///tmp/a.png", expected: "local" },
    { raw: "FILE:///tmp/a.png", expected: "local" },
    { raw: "https://example.com/a.png", expected: "remote" },
    { raw: "HTTPS://example.com/a.png", expected: "remote" },
    { raw: "https://192.168.1.1/a.png", expected: "remote" },
    { raw: "https://[::1]/a.png", expected: "remote" },
    { raw: "http://example.com/a.png", expected: "blocked" },
    { raw: "data:image/png;base64,AAAA", expected: "blocked" },
    { raw: "javascript:alert(1)", expected: "blocked" },
    { raw: "vbscript:msgbox(1)", expected: "blocked" },
    { raw: "ftp://example.com/a.png", expected: "blocked" },
    { raw: "blob:app://app/1", expected: "blocked" },
    { raw: "//example.com/a.png", expected: "blocked" },
    { raw: "https://", expected: "blocked" },
    { raw: "", expected: "blocked" },
    { raw: "   ", expected: "blocked" },
    { raw: "java\tscript:alert(1)", expected: "blocked" },
  ];

  it.each(cases)("classifies $raw as $expected", ({ raw, expected }) => {
    expect(classifyImageSrc(raw)).toBe(expected);
  });
});

describe("isPublicImageUrl", () => {
  const allowed: readonly { readonly reason: string; readonly url: string }[] = [
    { reason: "public domain", url: "https://example.com/a.png" },
    { reason: "public domain with trailing dot", url: "https://example.com./a.png" },
    { reason: "public IPv4", url: "https://1.1.1.1/x.png" },
    { reason: "public IPv6", url: "https://[2606:4700::1]/x.png" },
    { reason: "public IPv4-mapped IPv6", url: "https://[::ffff:1.1.1.1]/x.png" },
    { reason: "public NAT64 64:ff9b::1.1.1.1", url: "https://[64:ff9b::101:101]/x.png" },
    { reason: "public 6to4 2002:101:101::1", url: "https://[2002:101:101::1]/x.png" },
    { reason: "just below CGNAT 100.64.0.0/10", url: "https://100.63.255.255/x.png" },
    { reason: "just above CGNAT 100.64.0.0/10", url: "https://100.128.0.0/x.png" },
    { reason: "just below RFC1918 172.16.0.0/12", url: "https://172.15.255.255/x.png" },
    { reason: "just above RFC1918 172.16.0.0/12", url: "https://172.32.0.0/x.png" },
  ];

  const blocked: readonly { readonly reason: string; readonly url: string }[] = [
    // Hostname rules
    { reason: "localhost", url: "https://localhost/a.png" },
    { reason: "uppercase localhost", url: "https://LOCALHOST/a.png" },
    { reason: "trailing-dot localhost", url: "https://localhost./a.png" },
    { reason: "subdomain of localhost", url: "https://sub.localhost/a.png" },
    { reason: "uppercase trailing-dot subdomain localhost", url: "https://sub.LOCALHOST./a.png" },
    { reason: ".local mDNS domain", url: "https://printer.local/a.png" },
    { reason: ".local with trailing dot", url: "https://printer.local./a.png" },
    { reason: ".internal domain", url: "https://metadata.google.internal/a.png" },
    { reason: ".home.arpa domain", url: "https://nas.home.arpa/a.png" },
    { reason: "single-label hostname", url: "https://router/a.png" },
    { reason: "single-label hostname with trailing dot", url: "https://router./a.png" },

    // IPv4 ranges and bypass encodings
    { reason: "0.0.0.0/8 zero host", url: "https://0.0.0.0/a.png" },
    { reason: "0.0.0.0/8 shorthand 0", url: "https://0/a.png" },
    { reason: "0.0.0.0/8 non-zero", url: "https://0.10.20.30/a.png" },
    { reason: "10.0.0.0/8", url: "https://10.0.0.1/a.png" },
    { reason: "100.64.0.0/10 start", url: "https://100.64.0.1/a.png" },
    { reason: "100.64.0.0/10 end", url: "https://100.127.255.254/a.png" },
    { reason: "127.0.0.0/8 dotted", url: "https://127.0.0.1/a.png" },
    { reason: "127.0.0.0/8 decimal", url: "https://2130706433/a.png" },
    { reason: "127.0.0.0/8 hex", url: "https://0x7f.1/a.png" },
    { reason: "127.0.0.0/8 shorthand", url: "https://127.1/a.png" },
    { reason: "127.0.0.0/8 octal", url: "https://0177.0.0.1/a.png" },
    { reason: "169.254.0.0/16 link-local", url: "https://169.254.169.254/a.png" },
    { reason: "172.16.0.0/12 start", url: "https://172.16.0.1/a.png" },
    { reason: "172.16.0.0/12 end", url: "https://172.31.255.254/a.png" },
    { reason: "192.168.0.0/16", url: "https://192.168.1.1/a.png" },
    { reason: "224.0.0.0/4 multicast", url: "https://224.0.0.1/a.png" },
    { reason: "224.0.0.0/4 upper multicast", url: "https://239.255.255.250/a.png" },
    { reason: "255.255.255.255 broadcast", url: "https://255.255.255.255/a.png" },

    // IPv6 ranges and IPv4-mapped IPv6
    { reason: "IPv6 unspecified ::", url: "https://[::]/a.png" },
    { reason: "IPv6 loopback ::1", url: "https://[::1]/a.png" },
    { reason: "IPv6 loopback expanded", url: "https://[0:0:0:0:0:0:0:1]/a.png" },
    { reason: "IPv6 unique local fc00::/7", url: "https://[fc00::1]/a.png" },
    { reason: "IPv6 unique local fd00::/8", url: "https://[fd12:3456:789a::1]/a.png" },
    { reason: "IPv6 link-local fe80::/10", url: "https://[fe80::1]/a.png" },
    { reason: "IPv6 link-local upper febf::", url: "https://[febf:ffff::1]/a.png" },
    { reason: "IPv6 multicast ff00::/8", url: "https://[ff02::1]/a.png" },
    { reason: "IPv4-mapped loopback dotted", url: "https://[::ffff:127.0.0.1]/a.png" },
    { reason: "IPv4-mapped loopback hex", url: "https://[::ffff:7f00:1]/a.png" },
    { reason: "IPv4-mapped private 192.168.1.1", url: "https://[::ffff:192.168.1.1]/a.png" },
    { reason: "IPv4-mapped private 10.0.0.1", url: "https://[::ffff:10.0.0.1]/a.png" },
    { reason: "IPv4-mapped link-local 169.254.169.254", url: "https://[::ffff:169.254.169.254]/a.png" },
    { reason: "IPv4-mapped CGNAT 100.64.0.1", url: "https://[::ffff:100.64.0.1]/a.png" },
    { reason: "IPv4-mapped multicast 224.0.0.1", url: "https://[::ffff:224.0.0.1]/a.png" },
    { reason: "NAT64 private 192.168.1.1", url: "https://[64:ff9b::c0a8:101]/a.png" },
    { reason: "IPv4-compatible loopback ::7f00:1", url: "https://[::7f00:1]/a.png" },
    { reason: "6to4 private 192.168.1.1", url: "https://[2002:c0a8:101::1]/a.png" },

    // Scheme, credentials, invalid URLs
    { reason: "http scheme", url: "http://example.com/a.png" },
    { reason: "data URL", url: "data:image/png;base64,AAAA" },
    { reason: "file URL", url: "file:///tmp/a.png" },
    { reason: "URL with user:pass@", url: "https://user:pass@example.com/a.png" },
    { reason: "URL with user@", url: "https://user@example.com/a.png" },
    { reason: "URL with :pass@", url: "https://:pass@example.com/a.png" },
    { reason: "invalid URL", url: "not a url" },
    { reason: "empty string", url: "" },
  ];

  it.each(allowed)("allows $reason ($url)", ({ url }) => {
    expect(isPublicImageUrl(url)).toBe(true);
  });

  it.each(blocked)("blocks $reason ($url)", ({ url }) => {
    expect(isPublicImageUrl(url)).toBe(false);
  });
});
