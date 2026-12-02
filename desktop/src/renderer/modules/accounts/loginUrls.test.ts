import { describe, expect, it, vi } from "vitest";
import { BLOCKED_HTTPS_URL_ERROR, extractHttpsUrls, extractLoginUrls, isSafeHttpsUrl, openSafeHttpsUrl } from "./loginUrls";

describe("loginUrls (DA-E18, ES-04 external URL boundary)", () => {
  it("allows public https URLs including OAuth URLs with localhost redirect_uri query params", () => {
    expect(isSafeHttpsUrl("https://claude.ai/oauth/authorize?code=true")).toBe(true);
    expect(isSafeHttpsUrl("HTTPS://claude.ai/oauth/authorize?redirect_uri=http://localhost:54545/callback&state=abc")).toBe(true);
    expect(isSafeHttpsUrl("https://auth.openai.com/device")).toBe(true);
  });

  it.each([
    "",
    "http://claude.ai/login",
    "javascript:alert(1)",
    "file:///etc/passwd",
    "data:text/html,<script>1</script>",
    "vscode://open",
    "https://localhost/login",
    "https://localhost:8443/login",
    "https://sub.localhost/login",
    "https://127.0.0.1/login",
    "https://127.0.0.1:8443/callback",
    "https://[::1]/login",
    "https://[::ffff:127.0.0.1]/login",
    "https://10.0.0.1/admin",
    "https://172.16.0.5/login",
    "https://192.168.1.1/router",
    "https://169.254.169.254/latest/meta-data/",
    "https://100.64.0.1/internal",
    "https://[fe80::1]/login",
    "https://[fc00::1]/login",
    "https://intranet/login",
    "https://printer.local/login",
    "https://service.internal/login",
    "https://box.home.arpa/login",
    "https://user@claude.ai/login",
    "https://claude.ai\\path",
    "https://claude.ai/\u202Espoof",
    "https://claude.ai/\nline",
    "not a url",
  ])("rejects unsafe or non-public URL: %s", (unsafe) => {
    expect(isSafeHttpsUrl(unsafe)).toBe(false);
  });

  it("extracts only deduplicated public https URLs with hostnames in order", () => {
    const prompt = [
      'Visit "https://claude.ai/oauth/authorize?redirect_uri=http://localhost:54545/cb."',
      "Blocked loopback: https://127.0.0.1:8080/steal",
      "Blocked private: https://192.168.1.10/login",
      "Blocked scheme: http://claude.ai/insecure javascript:alert(1) file:///etc/passwd",
      "Second host: (https://console.anthropic.com/login)",
      "Duplicate: https://claude.ai/oauth/authorize?redirect_uri=http://localhost:54545/cb",
    ].join("\n");

    expect(extractLoginUrls(prompt)).toEqual([
      { url: "https://claude.ai/oauth/authorize?redirect_uri=http://localhost:54545/cb", hostname: "claude.ai" },
      { url: "https://console.anthropic.com/login", hostname: "console.anthropic.com" },
    ]);
    expect(extractHttpsUrls(prompt)).toEqual([
      "https://claude.ai/oauth/authorize?redirect_uri=http://localhost:54545/cb",
      "https://console.anthropic.com/login",
    ]);
  });

  it("refuses opening non-public or non-https URLs and opens valid public https URLs", () => {
    const opener = vi.fn();
    expect(openSafeHttpsUrl("javascript:alert(1)", opener)).toEqual({ ok: false, error: BLOCKED_HTTPS_URL_ERROR });
    expect(openSafeHttpsUrl("https://127.0.0.1:8443/steal", opener)).toEqual({ ok: false, error: BLOCKED_HTTPS_URL_ERROR });
    expect(openSafeHttpsUrl("https://169.254.169.254/latest/meta-data/", opener)).toEqual({ ok: false, error: BLOCKED_HTTPS_URL_ERROR });
    expect(openSafeHttpsUrl("http://claude.ai/login", opener)).toEqual({ ok: false, error: BLOCKED_HTTPS_URL_ERROR });
    expect(opener).not.toHaveBeenCalled();

    expect(openSafeHttpsUrl("https://claude.ai/oauth/authorize?code=true", opener)).toEqual({ ok: true });
    expect(opener).toHaveBeenCalledWith("https://claude.ai/oauth/authorize?code=true");
  });
});
