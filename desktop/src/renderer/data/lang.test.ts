import { Code, ConnectError } from "@connectrpc/connect";
import { describe, expect, it, vi } from "vitest";
import { ErrorDetailSchema } from "../../gen/fugue/host/v1/error_detail_pb";
import { createLangActions, type LangClient, LangError, languageName, serverForFile } from "./lang";

const refusal = (publicCode: string, code: Code) => new ConnectError("refused", code, undefined, [{ desc: ErrorDetailSchema, value: { code: publicCode } }]);
const actions = (client: unknown) => createLangActions(client as LangClient, () => "cmd-1");

describe("language servers through the host (FUG-268)", () => {
  it("maps the server list and falls back on a state or consent it does not know", async () => {
    const listLanguageServers = vi.fn().mockResolvedValue({
      servers: [
        { language: "go", server: "gopls", installed: true, state: "ready", consent: "allow" },
        { language: "rust", server: "rust-analyzer", installed: false, state: "weird", consent: "weird" },
      ],
    });
    const servers = await actions({ listLanguageServers }).list("ws1");
    expect(servers).toEqual([
      { language: "go", server: "gopls", installed: true, state: "ready", consent: "allow" },
      { language: "rust", server: "rust-analyzer", installed: false, state: "stopped", consent: "ask" },
    ]);
    expect(listLanguageServers).toHaveBeenCalledWith({ workspaceId: "ws1" });
  });

  it("sends the consent with a command id and the sync with its version as a bigint", async () => {
    const setLanguageConsent = vi.fn().mockResolvedValue({});
    const syncDocument = vi.fn().mockResolvedValue({});
    const lang = actions({ setLanguageConsent, syncDocument });
    await lang.setConsent("ws1", true);
    await lang.sync({ workspaceId: "ws1", rootName: "main", path: "a.go", version: 3, content: "x", closed: false });
    expect(setLanguageConsent).toHaveBeenCalledWith({ commandId: "cmd-1", workspaceId: "ws1", allowed: true });
    expect(syncDocument).toHaveBeenCalledWith({ workspaceId: "ws1", rootName: "main", path: "a.go", version: 3n, content: "x", closed: false });
  });

  it("maps a definition answer and sends the position as given", async () => {
    const goToDefinition = vi.fn().mockResolvedValue({
      locations: [{ insideRoot: true, rootName: "main", path: "a.go", absolutePath: "/w/a.go", line: 4, character: 2 }],
    });
    const found = await actions({ goToDefinition }).definition({ workspaceId: "ws1", rootName: "main", path: "b.go", line: 9, character: 1 });
    expect(found).toEqual([{ insideRoot: true, rootName: "main", path: "a.go", absolutePath: "/w/a.go", line: 4, character: 2 }]);
    expect(goToDefinition).toHaveBeenCalledWith({ workspaceId: "ws1", rootName: "main", path: "b.go", line: 9, character: 1 });
  });

  it("turns each typed host refusal into its reason, and anything else into failed", async () => {
    const cases: [string, Code, string][] = [
      ["lang.consent_required", Code.FailedPrecondition, "consent_required"],
      ["lang.no_server", Code.NotFound, "no_server"],
      ["lang.timeout", Code.DeadlineExceeded, "timeout"],
      ["lang.server_failed", Code.Unavailable, "server_failed"],
      ["workspace.path_denied", Code.PermissionDenied, "failed"],
    ];
    for (const [publicCode, code, reason] of cases) {
      const goToDefinition = vi.fn().mockRejectedValue(refusal(publicCode, code));
      const error = await actions({ goToDefinition })
        .definition({ workspaceId: "w", rootName: "r", path: "p", line: 0, character: 0 })
        .catch((e: unknown) => e);
      expect(error).toBeInstanceOf(LangError);
      expect((error as LangError).reason).toBe(reason);
    }
    const plain = await actions({ listLanguageServers: vi.fn().mockRejectedValue(new Error("boom")) })
      .list("ws1")
      .catch((e: unknown) => e);
    expect((plain as LangError).reason).toBe("failed");
  });

  it("names the language of a file and finds its server row by extension", () => {
    const rows = [
      { language: "go", server: "gopls", installed: false, state: "stopped", consent: "ask" },
      { language: "typescript", server: "typescript-language-server", installed: true, state: "stopped", consent: "ask" },
    ] as const;
    expect(serverForFile(rows, "guard.go")?.server).toBe("gopls");
    expect(serverForFile(rows, "App.TSX")?.server).toBe("typescript-language-server");
    expect(serverForFile(rows, "notes.md")).toBeUndefined();
    expect(serverForFile(rows, "Makefile")).toBeUndefined();
    expect(languageName("go")).toBe("Go");
    expect(languageName("zig")).toBe("zig");
  });
});
