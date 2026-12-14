import { createRouterTransport } from "@connectrpc/connect";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { type SlotChrome, TooltipProvider } from "../../../kit";
import { createHostData, type HostDataOptions, HostDataProvider, type PendingInteractionVM, resolveCardConfirmAnswers, type SecretMetaVM } from "../../data";
import { type SlotActions, SlotActionsProvider, SlotChromeProvider, type SlotPane } from "../../slot";
import { createSlotShortcutRegistry } from "../../slot/shortcuts";
import { InboxCard } from "./InboxCard";
import { InboxList } from "./InboxList";
import { InboxProposalRow } from "./InboxProposalRow";
import { InboxSlot } from "./InboxSlot";
import {
  buildQuestionAnswers,
  canSubmitQuestions,
  clearSecretDrafts,
  createEmptyQuestionDraft,
  denyNoteError,
  dismissalNoticeForError,
  formatResourceErrorMessage,
  isTeamProposalRequest,
  questionTextError,
  resolveQuestionCancelAction,
  riskStatusOf,
  sessionPaneInputFor,
  shortcutAnswerFor,
} from "./inboxHelpers";

const NOOP_MANAGER = {
  addTopic: () => undefined,
  onTopicUpdate: () => () => undefined,
  onStateChange: () => () => undefined,
  forgetCursors: () => undefined,
} as unknown as HostDataOptions["manager"];

function createTestHostData() {
  return createHostData({
    transport: createRouterTransport(() => {}),
    manager: NOOP_MANAGER,
  });
}

const CHROME: SlotChrome = {
  ariaLabel: "Approvals Inbox slot",
  testId: "slot-inbox",
  active: true,
  onActivate: () => undefined,
  icon: createElement("span"),
  title: "Approvals Inbox",
  actions: createElement("span", null, "actions"),
};

const ACTIONS: SlotActions = {
  openInThisSlot: () => undefined,
  openInNewSlot: () => undefined,
  close: () => undefined,
  canClose: true,
  openLatestSession: null,
  newSession: () => undefined,
};

function makeVM(overrides: Partial<PendingInteractionVM> = {}): PendingInteractionVM {
  return {
    requestId: "req-1",
    incarnation: "inc-A",
    sessionId: "sess-1",
    tool: "bash",
    kind: "confirm",
    risk: "destructive",
    envTag: "prod",
    summary: "Run database migration",
    detail: "",
    body: "",
    offeredOutcomes: ["allowed_once", "allowed_session", "denied"],
    options: [],
    grantScopeLabel: "bash in prod",
    questions: [],
    ...overrides,
  };
}

describe("inbox helpers", () => {
  it("validates question submission, clears secret drafts, and builds answers", () => {
    const req = makeVM({
      kind: "question",
      questions: [
        {
          questionId: "q1",
          prompt: "Choose modes",
          header: "",
          options: [
            { id: "o1", label: "Fast", description: "" },
            { id: "o2", label: "Safe", description: "" },
          ],
          multiSelect: true,
          allowText: false,
          secret: false,
        },
        {
          questionId: "q2",
          prompt: "API key",
          header: "",
          options: [],
          multiSelect: false,
          allowText: false,
          secret: true,
        },
      ],
    });

    const empty = [createEmptyQuestionDraft(), createEmptyQuestionDraft()];
    expect(canSubmitQuestions(req, empty)).toBe(false);

    const ready = [
      { ...createEmptyQuestionDraft(), multiOptionIds: ["o2"] },
      { ...createEmptyQuestionDraft(), secretText: "sk-123", saveSecret: true, saveSecretName: "  MY_KEY ", saveScopeKind: "workspace" as const },
    ];
    expect(canSubmitQuestions(req, ready)).toBe(true);

    const built = buildQuestionAnswers(req, ready, "ws-42");
    expect(built.usedManualSecret).toBe(true);
    expect(built.answers[0]).toEqual({ questionId: "q1", optionIds: ["o2"], text: "" });
    expect(built.answers[1]).toMatchObject({
      questionId: "q2",
      saveSecretName: "MY_KEY",
      saveScopeKind: "workspace",
      saveScopeId: "ws-42",
    });
    expect(new TextDecoder().decode(built.answers[1]?.secretValue)).toBe("sk-123");

    const cleared = clearSecretDrafts(ready);
    expect(cleared[1]?.secretText).toBe("");
  });

  it("enforces size bounds, proposal detection, risk tones, error notices, and session navigation payloads", () => {
    expect(denyNoteError("x".repeat(4097))).toContain("4 KiB");
    expect(denyNoteError("ok")).toBeUndefined();
    expect(
      questionTextError(
        { questionId: "q", prompt: "p", header: "", options: [], multiSelect: false, allowText: true, secret: false },
        { ...createEmptyQuestionDraft(), text: "x".repeat(16 * 1024 + 1) },
      ),
    ).toContain("16 KiB");
    expect(
      questionTextError(
        { questionId: "q", prompt: "p", header: "", options: [], multiSelect: false, allowText: false, secret: true },
        { ...createEmptyQuestionDraft(), secretText: "x".repeat(64 * 1024 + 1) },
      ),
    ).toContain("64 KiB");

    expect(dismissalNoticeForError("already_answered").message).toContain("already answered");
    expect(dismissalNoticeForError("expired").message).toContain("no longer pending");
    expect(dismissalNoticeForError("stale_incarnation").message).toContain("Host restarted");

    expect(isTeamProposalRequest({ tool: "fugue_team_propose", kind: "question" })).toBe(true);
    expect(isTeamProposalRequest({ tool: "bash", kind: "confirm" })).toBe(false);
    expect(riskStatusOf("read")).toBe("info");
    expect(riskStatusOf("destructive")).toBe("danger");
    expect(riskStatusOf("write")).toBe("warning");
    expect(resolveQuestionCancelAction(makeVM({ offeredOutcomes: ["answered", "denied"] }))).toEqual({ label: "Deny", outcome: "denied" });
    expect(sessionPaneInputFor(makeVM({ sessionId: "s9" }), { sessionId: "s9", workspaceId: "ws-1", vendor: "claude", model: "sonnet" })).toEqual({
      kind: "session",
      title: "claude · sonnet",
      subtitle: "ws-1",
      sessionId: "s9",
      workspaceId: "ws-1",
    });
  });
});

describe("inbox component markup & DOM contract", () => {
  it("renders list/listitem semantics and VirtualList container", () => {
    const secrets: SecretMetaVM[] = [{ secretId: "sec-1", scopeKind: "global", scopeId: "", name: "GH_TOKEN", description: "" }];
    const items: PendingInteractionVM[] = [
      makeVM({
        requestId: "req-relayed",
        tool: "bash",
        kind: "confirm",
        risk: "exec",
        envTag: "prod",
        summary: "Execute command",
        body: "Relayed verbatim from vendor.",
        detail: '{"cmd":"echo ok"}\nTAIL_MARKER',
      }),
      makeVM({
        requestId: "req-prop",
        tool: "fugue_team_propose",
        kind: "question",
        risk: "read",
        envTag: "dev",
        summary: "Build auth feature team",
      }),
    ];

    const listHtml = renderToStaticMarkup(
      createElement(
        TooltipProvider,
        null,
        createElement(InboxList, {
          items,
          selectedKey: "inc-A/req-relayed",
          busyKey: null,
          failuresByKey: {},
          sessionsById: { "sess-1": { sessionId: "sess-1", workspaceId: "ws-1", vendor: "codex", model: "gpt-5" } },
          secrets,
          vaultUnlocked: true,
          onSelect: () => undefined,
          onOpenSession: () => undefined,
          onSubmit: () => undefined,
        }),
      ),
    );

    expect(listHtml).toContain('data-part="inbox-list"');
    expect(listHtml).toContain('data-testid="inbox-list"');
    expect(listHtml).toContain('data-part="virtual-list"');
  });

  it("renders individual card variants cleanly with write-only secret input, Retry banner, and escapes untrusted HTML", () => {
    const cardHtml = renderToStaticMarkup(
      createElement(
        TooltipProvider,
        null,
        createElement(InboxCard, {
          item: makeVM({
            summary: "Summary <img src=x onerror=alert(1)>",
            detail: '{"command":"ls"}\nTAIL_DETAIL',
            body: "Relayed body",
          }),
          secrets: [],
          vaultUnlocked: true,
          failure: {
            message: "transient failure",
            retryInput: { requestId: "req-1", incarnation: "inc-A", outcome: "allowed_once" },
            requiresSecretReentry: false,
          },
          onSelect: () => undefined,
          onOpenSession: () => undefined,
          onSubmit: () => undefined,
        }),
      ),
    );
    expect(cardHtml).toContain("TAIL_DETAIL");
    expect(cardHtml).toContain("Session scope: bash in prod");
    expect(cardHtml).toContain("Open session");
    expect(cardHtml).toContain("transient failure");
    expect(cardHtml).toContain("Retry");
    expect(cardHtml).not.toContain("<img src=x");

    const secretCardHtml = renderToStaticMarkup(
      createElement(
        TooltipProvider,
        null,
        createElement(InboxCard, {
          item: makeVM({
            kind: "question",
            tool: "",
            risk: "",
            envTag: "",
            offeredOutcomes: ["answered", "cancelled"],
            questions: [{ questionId: "qs", prompt: "Paste token", header: "", options: [], multiSelect: false, allowText: false, secret: true }],
          }),
          secrets: [{ secretId: "s1", scopeKind: "global", scopeId: "", name: "API_TOKEN", description: "" }],
          vaultUnlocked: true,
          onSelect: () => undefined,
          onOpenSession: () => undefined,
          onSubmit: () => undefined,
        }),
      ),
    );
    expect(secretCardHtml).toContain("Model output");
    expect(secretCardHtml).toContain('type="password"');
    expect(secretCardHtml).toContain("Save to Secret Store");
    expect(secretCardHtml).toContain("From Secret Store");
    expect(secretCardHtml).not.toContain("Reveal secret");

    // The proposal row reads the proposed team from the host; before that read finishes it shows the request and a loading line.
    const proposalHtml = renderToStaticMarkup(
      createElement(
        HostDataProvider,
        { data: createTestHostData() },
        createElement(InboxProposalRow, {
          item: makeVM({ tool: "fugue_team_propose", kind: "question", summary: "Refactor team" }),
          onSelect: () => undefined,
          onOpenSession: () => undefined,
          onSubmit: () => undefined,
        }),
      ),
    );
    expect(proposalHtml).toContain('data-part="inbox-proposal-row"');
    expect(proposalHtml).toContain("Refactor team");
    expect(proposalHtml).toContain("Open session");
    expect(proposalHtml).toContain("Loading the proposed team");

    const pane: SlotPane = { id: "s-in", kind: "inbox", title: "Approvals Inbox" };
    expect(() =>
      renderToStaticMarkup(
        createElement(SlotActionsProvider, { actions: ACTIONS }, createElement(SlotChromeProvider, { chrome: CHROME }, createElement(InboxSlot, { pane }))),
      ),
    ).toThrow("useHostData needs a HostDataProvider above it");

    const hostData = createTestHostData();
    const wrappedSlot = createElement(
      SlotActionsProvider,
      { actions: ACTIONS },
      createElement(SlotChromeProvider, { chrome: CHROME }, createElement(InboxSlot, { pane })),
    );
    const loadingHtml = renderToStaticMarkup(createElement(HostDataProvider, { data: hostData }, wrappedSlot));
    expect(loadingHtml).toContain('data-layout="full"');
    expect(loadingHtml).toContain('data-scroll="virtual"');
    expect(loadingHtml).toContain('aria-label="Loading"');
  });

  it("renders shadcn Questionnaire primitives for non-secret options and multi-question items", () => {
    const html = renderToStaticMarkup(
      createElement(
        TooltipProvider,
        null,
        createElement(InboxCard, {
          item: makeVM({
            kind: "question",
            tool: "",
            risk: "",
            offeredOutcomes: ["answered", "cancelled"],
            questions: [
              {
                questionId: "q1",
                prompt: "Pick deployment track",
                header: "",
                options: [{ id: "canary", label: "Canary", description: "10% traffic" }],
                multiSelect: false,
                allowText: true,
                secret: false,
              },
              {
                questionId: "q2",
                prompt: "Enter verification note",
                header: "",
                options: [],
                multiSelect: false,
                allowText: true,
                secret: false,
              },
            ],
          }),
          secrets: [],
          vaultUnlocked: true,
          onSelect: () => undefined,
          onOpenSession: () => undefined,
          onSubmit: () => undefined,
        }),
      ),
    );
    expect(html).toContain('data-slot="questionnaire"');
    expect(html).toContain('data-slot="questionnaire-progress"');
    expect(html).toContain('data-slot="questionnaire-choice"');
    expect(html).toContain('data-slot="questionnaire-input"');
    expect(html).toContain('data-slot="questionnaire-next"');
    expect(html).toContain('data-slot="questionnaire-submit"');
  });

  it("renders a Claude AskUserQuestion like a Codex question: header, text, options, multi-select and Other (FUG-321)", () => {
    const html = renderToStaticMarkup(
      createElement(
        TooltipProvider,
        null,
        createElement(InboxCard, {
          item: makeVM({
            kind: "question",
            tool: "can_use_tool",
            risk: "",
            summary: "How should I format the output?; Which sections should I include?",
            offeredOutcomes: ["answered", "denied"],
            questions: [
              {
                questionId: "q1",
                header: "Format",
                prompt: "How should I format the output?",
                options: [{ id: "Summary", label: "Summary", description: "Brief overview" }],
                multiSelect: false,
                allowText: true,
                secret: false,
              },
              {
                questionId: "q2",
                header: "Sections",
                prompt: "Which sections should I include?",
                options: [{ id: "Introduction", label: "Introduction", description: "Opening context" }],
                multiSelect: true,
                allowText: true,
                secret: false,
              },
            ],
          }),
          secrets: [],
          vaultUnlocked: true,
          onSelect: () => undefined,
          onOpenSession: () => undefined,
          onSubmit: () => undefined,
        }),
      ),
    );
    expect(html).toContain("Agent question");
    expect(html).toContain("Format");
    expect(html).toContain("How should I format the output?");
    expect(html).toContain("Brief overview");
    expect(html).toContain('data-slot="questionnaire-choice"');
    expect(html).toContain('data-slot="questionnaire-input"');
  });

  it("formats resource errors by public code and kind rather than message text", () => {
    expect(formatResourceErrorMessage({ kind: "permission_denied", publicCode: "vault.locked" }, "Secret store")).toContain("Vault is locked");
    expect(formatResourceErrorMessage({ kind: "unavailable", publicCode: "host.unavailable" }, "Vault status")).toContain("Host connection is unavailable");
    expect(formatResourceErrorMessage({ kind: "unimplemented" }, "Sessions")).toContain("does not implement");
    expect(formatResourceErrorMessage({ kind: "failed", publicCode: "custom.failure" }, "Secret store")).toContain("custom.failure");
  });
});

describe("resolveCardConfirmAnswers (FUG-178)", () => {
  const base: PendingInteractionVM = {
    requestId: "r1",
    incarnation: "i1",
    sessionId: "s1",
    tool: "",
    kind: "confirm",
    risk: "",
    envTag: "",
    summary: "Bash: {}",
    detail: "",
    body: "",
    offeredOutcomes: [],
    options: [],
    grantScopeLabel: "",
    questions: [],
  };

  it("allows a relayed confirm by answering with its allow option and denies with denied", () => {
    const relayed = {
      ...base,
      offeredOutcomes: ["answered", "denied"],
      options: [
        { id: "allow", label: "Allow", description: "" },
        { id: "deny", label: "Deny", description: "" },
      ],
    };
    expect(resolveCardConfirmAnswers(relayed)).toEqual({ allow: { outcome: "answered", optionId: "allow" }, allowSession: false, deny: true });
  });

  it("keeps allowed_once and allowed_session for a native confirm", () => {
    const native = { ...base, offeredOutcomes: ["allowed_once", "allowed_session", "denied"] };
    expect(resolveCardConfirmAnswers(native)).toEqual({ allow: { outcome: "allowed_once" }, allowSession: true, deny: true });
  });
});

describe("relayed vendor approval card (FUG-182)", () => {
  const renderCard = (item: PendingInteractionVM) =>
    renderToStaticMarkup(
      createElement(
        TooltipProvider,
        null,
        createElement(InboxCard, {
          item,
          secrets: [],
          vaultUnlocked: true,
          onSelect: () => undefined,
          onOpenSession: () => undefined,
          onSubmit: () => undefined,
        }),
      ),
    );

  it("shows the vendor tool and the command with no risk badge, and keeps the raw input behind Show full", () => {
    const html = renderCard(
      makeVM({ tool: "Bash", risk: "", envTag: "", detail: '{"command":"git push origin main","timeout":9000}', summary: "Bash: git push origin main" }),
    );
    expect(html).toContain("Bash");
    expect(html).toContain("git push origin main");
    expect(html).toContain("Show full");
    expect(html).not.toContain("timeout");
    expect(html).not.toContain("risk");
  });

  it("still shows the whole input when it has no command or path to extract", () => {
    const html = renderCard(makeVM({ tool: "Grep", risk: "", detail: '{"pattern":"TODO"}' }));
    expect(html).toContain("Pattern");
    expect(html).toContain("TODO");
    expect(html).not.toContain("Show full");
  });
});

describe("Inbox approve and deny shortcuts (FUG-263)", () => {
  const base: PendingInteractionVM = {
    requestId: "r1",
    incarnation: "i1",
    sessionId: "s1",
    tool: "",
    kind: "confirm",
    risk: "",
    envTag: "",
    summary: "Bash: {}",
    detail: "",
    body: "",
    offeredOutcomes: [],
    options: [],
    grantScopeLabel: "",
    questions: [],
  };
  const relayed: PendingInteractionVM = {
    ...base,
    requestId: "relay-1",
    offeredOutcomes: ["answered", "denied"],
    options: [
      { id: "allow", label: "Allow", description: "" },
      { id: "deny", label: "Deny", description: "" },
    ],
  };
  const native: PendingInteractionVM = { ...base, requestId: "native-1", offeredOutcomes: ["allowed_once", "allowed_session", "denied"] };

  it("approves a relayed vendor request with its allow option, like the card", () => {
    expect(shortcutAnswerFor(relayed, "approve")).toEqual({ requestId: "relay-1", incarnation: "i1", outcome: "answered", optionId: "allow" });
  });

  it("approves a native confirm with allowed_once", () => {
    expect(shortcutAnswerFor(native, "approve")).toEqual({ requestId: "native-1", incarnation: "i1", outcome: "allowed_once" });
  });

  it("denies both kinds with denied", () => {
    expect(shortcutAnswerFor(relayed, "deny")).toEqual({ requestId: "relay-1", incarnation: "i1", outcome: "denied" });
    expect(shortcutAnswerFor(native, "deny")).toEqual({ requestId: "native-1", incarnation: "i1", outcome: "denied" });
  });

  it("never approves a request that offers no allow answer, a question or a team proposal", () => {
    expect(shortcutAnswerFor({ ...base, offeredOutcomes: ["denied"] }, "approve")).toBeNull();
    expect(shortcutAnswerFor({ ...relayed, options: [{ id: "deny", label: "Deny", description: "" }] }, "approve")).toBeNull();
    expect(shortcutAnswerFor({ ...base, kind: "question", offeredOutcomes: ["answered", "cancelled"] }, "approve")).toBeNull();
    expect(shortcutAnswerFor({ ...base, tool: "fugue_team_propose", kind: "question" }, "approve")).toBeNull();
  });

  it("answers only the selected item, does nothing without one, and ignores a text input", () => {
    const sent: unknown[] = [];
    const registry = createSlotShortcutRegistry();
    let selected: PendingInteractionVM | undefined = relayed;
    registry.register("inbox", {
      keys: "mod+shift+a",
      options: {},
      handler: () => {
        const input = selected ? shortcutAnswerFor(selected, "approve") : null;
        if (input) sent.push(input);
      },
    });
    const press = (target: unknown) =>
      registry.dispatch({ key: "A", ctrlKey: true, shiftKey: true, metaKey: false, altKey: false, isComposing: false, target } as unknown as KeyboardEvent, {
        activeSlotId: "inbox",
        overlayOpen: false,
      });
    press({ tagName: "INPUT" });
    press({ tagName: "TEXTAREA" });
    expect(sent).toEqual([]);
    press({ tagName: "DIV" });
    expect(sent).toEqual([{ requestId: "relay-1", incarnation: "i1", outcome: "answered", optionId: "allow" }]);
    selected = undefined;
    press({ tagName: "DIV" });
    expect(sent).toHaveLength(1);
  });
});
