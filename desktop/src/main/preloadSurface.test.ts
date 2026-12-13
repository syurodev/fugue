import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

// The preload script is the whole surface a page can reach the main process through. It is not loadable under Node, so
// this reads its source: the agent request bridge exposes one function, and it sends one fixed channel and nothing else.
const source = fs.readFileSync(path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "preload", "index.ts"), "utf8");

describe("preload surface for agent requests (FUG-303)", () => {
  it("exposes `agentUi` with a claim that sends the request id on the fixed channel and takes only `true` as yes", () => {
    expect(source).toMatch(
      /const agentUi: AgentUiBridge = \{\s*claim: async \(requestId\) => \(await ipcRenderer\.invoke\(AGENT_UI_CLAIM_CHANNEL, requestId\)\) === true,\s*\};/,
    );
    expect(source).toMatch(/exposeInMainWorld\("fugue", \{[^}]*\bagentUi,/s);
  });

  it("gives the page no raw ipcRenderer", () => {
    expect(source).not.toMatch(/exposeInMainWorld\([^)]*ipcRenderer/);
  });
});

describe("preload surface for the database export (FUG-306)", () => {
  it("exposes `databaseExport` whose one call sends the fixed channel with the three fields of a request and checks the answer", () => {
    expect(source).toMatch(
      /const databaseExport: DatabaseExportBridge = \{\s*\/\/[^\n]*\n\s*chooseFile: async \(request: ExportChooseRequest\) =>\s*parseExportChooseResult\(/,
    );
    expect(source).toMatch(
      /ipcRenderer\.invoke\(DB_EXPORT_CHOOSE_CHANNEL, \{ sessionId: request\.sessionId, workspaceId: request\.workspaceId, format: request\.format \}\)/,
    );
    expect(source).toMatch(/exposeInMainWorld\("fugue", \{[^}]*\bdatabaseExport,/s);
  });
});
