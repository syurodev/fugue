// Go to definition from a File tab (FUG-268, file editor §6): ask the host, then open the answer, or say why there is
// none. The host decides what a location may be; this hook only opens what it returns. A buffer with unsaved changes is
// sent to the language server first, so the answer is about the text on screen, and the server lets go of it again once
// the buffer is saved or the tab leaves the editor.

import { useCallback, useRef, useState } from "react";
import type { DefinitionAt } from "../../../kit";
import { type DefinitionLocation, LangError, type LanguageServerVM, languageName, serverForFile, useLang } from "../../data";
import type { FileTabController } from "./fileEditController";

/** What the notice above the file says after a request that did not end in a jump. */
export type DefinitionNotice =
  | { readonly kind: "consent" }
  | { readonly kind: "no_server"; readonly language: string; readonly command: string }
  | { readonly kind: "message"; readonly text: string }
  | { readonly kind: "choices"; readonly locations: readonly DefinitionLocation[] };

interface Wiring {
  readonly workspaceId: string;
  readonly rootName: string;
  /** The file's path inside the root; empty when it is outside every root, which has no language server. */
  readonly path: string;
  readonly fileName: string;
  readonly controller: FileTabController;
  /** A definition was found: open it. `from` is where the user asked. */
  readonly onOpen: (location: DefinitionLocation, from: DefinitionAt) => void;
}

export interface Definition {
  readonly notice: DefinitionNotice | undefined;
  request(at: DefinitionAt): void;
  /** The user allowed language servers for the workspace; ask again. */
  allow(): void;
  dismiss(): void;
  choose(location: DefinitionLocation): void;
}

const noDefinition = (text = "No definition found there."): DefinitionNotice => ({ kind: "message", text });

export function useDefinition(wiring: Wiring): Definition {
  const lang = useLang();
  const [notice, setNotice] = useState<DefinitionNotice | undefined>();
  const latest = useRef(wiring);
  latest.current = wiring;
  const asked = useRef<DefinitionAt | undefined>(undefined);
  const version = useRef(0);
  const synced = useRef(new Set<string>());

  /** The language server holds the buffer while it has unsaved changes, and the disk's text otherwise. */
  const syncBuffer = useCallback(async () => {
    const { workspaceId, rootName, path, controller } = latest.current;
    if (!lang) return;
    const text = controller.dirty ? controller.bufferText() : undefined;
    const base = { workspaceId, rootName, path };
    if (text !== undefined) {
      synced.current.add(path);
      await lang.sync({ ...base, version: ++version.current, content: text, closed: false }).catch(() => undefined);
    } else if (synced.current.delete(path)) {
      await lang.sync({ ...base, version: ++version.current, content: "", closed: true }).catch(() => undefined);
    }
  }, [lang]);

  const run = useCallback(
    async (at: DefinitionAt) => {
      const { workspaceId, rootName, path, fileName, onOpen } = latest.current;
      if (!lang || path === "") return;
      asked.current = at;
      setNotice(undefined);
      try {
        await syncBuffer();
        const found = await lang.definition({ workspaceId, rootName, path, line: at.line, character: at.character });
        if (found.length === 0) setNotice(noDefinition());
        else if (found.length === 1 && found[0]) onOpen(found[0], at);
        else setNotice({ kind: "choices", locations: found });
      } catch (error) {
        setNotice(await explain(error, lang, workspaceId, fileName));
      }
    },
    [lang, syncBuffer],
  );

  return {
    notice,
    request: (at) => void run(at),
    allow: () => {
      const { workspaceId } = latest.current;
      const again = asked.current;
      if (!lang) return;
      void lang
        .setConsent(workspaceId, true)
        .then(() => (again ? run(again) : undefined))
        .catch(() => setNotice({ kind: "message", text: "The setting could not be saved. Try again in a moment." }));
    },
    dismiss: () => setNotice(undefined),
    choose: (location) => {
      const from = asked.current;
      setNotice(undefined);
      if (from) latest.current.onOpen(location, from);
    },
  };
}

async function explain(error: unknown, lang: NonNullable<ReturnType<typeof useLang>>, workspaceId: string, fileName: string): Promise<DefinitionNotice> {
  const reason = error instanceof LangError ? error.reason : "failed";
  if (reason === "consent_required") return { kind: "consent" };
  if (reason === "no_server") {
    const servers: readonly LanguageServerVM[] = await lang.list(workspaceId).catch(() => []);
    const server = serverForFile(servers, fileName);
    if (server) return { kind: "no_server", language: languageName(server.language), command: server.server };
    return noDefinition("There is no language server for this kind of file.");
  }
  if (reason === "timeout") return noDefinition("The language server did not answer in time. Try again in a moment.");
  if (reason === "server_failed") return noDefinition("The language server stopped working and is not restarted for now.");
  return noDefinition("Go to definition is not available right now.");
}
