import { create } from "@bufbuild/protobuf";
import { Code, ConnectError, createRouterTransport } from "@connectrpc/connect";
import { useEffect, useMemo } from "react";
import { ErrorDetailSchema } from "../../gen/fugue/host/v1/error_detail_pb";
import { SubscribeResponseSchema } from "../../gen/fugue/host/v1/event_pb";
import { HostService } from "../../gen/fugue/host/v1/host_pb";
import { HostStatusResponseSchema } from "../../gen/fugue/host/v1/status_pb";
import {
  type AnswerRequest,
  AnswerResponseSchema,
  InteractionService,
  ListPendingResponseSchema,
  type PendingRequest,
  PendingRequestSchema,
} from "../../gen/fugue/interaction/v1/interaction_pb";
import { ListSecretsResponseSchema, SecretMetaSchema, SecretScopeKind, SecretService } from "../../gen/fugue/secrets/v1/secrets_pb";
import { GetStatusResponseSchema, VaultService, VaultStatusSchema } from "../../gen/fugue/vault/v1/vault_pb";
import { ListSessionsResponseSchema, Vendor, VendorService, VendorSessionSchema } from "../../gen/fugue/vendors/v1/vendors_pb";
import type { ThemeMode } from "../../kit";
import { createHostData, HostDataProvider } from "../data";
import { AppFrame } from "../frame/AppFrame";
import type { FrameData } from "../frame/frameData";
import { SAMPLE_SESSIONS, SAMPLE_WORKSPACES } from "../frame/sampleData";
import { HostConnectionManager } from "../rpc/hostConnection";

type InboxScene =
  | "empty"
  | "approvals"
  | "questions"
  | "claude-ask"
  | "secret"
  | "failed"
  | "resource-error"
  | "relayed-claude"
  | "relayed-agy-worker"
  | "native-and-relayed"
  | "all";

function parseThemeParam(): ThemeMode {
  const param = new URLSearchParams(window.location.search).get("theme");
  return param === "dark" ? "dark" : "light";
}

function parseSceneParam(): InboxScene {
  const param = new URLSearchParams(window.location.search).get("scene");
  if (
    param === "empty" ||
    param === "approvals" ||
    param === "questions" ||
    param === "claude-ask" ||
    param === "secret" ||
    param === "failed" ||
    param === "resource-error" ||
    param === "relayed-claude" ||
    param === "relayed-agy-worker" ||
    param === "native-and-relayed" ||
    param === "all"
  ) {
    return param;
  }
  return "all";
}

function parsePresetParam(): "1-up" | "2-up" {
  const param = new URLSearchParams(window.location.search).get("preset");
  return param === "2-up" ? "2-up" : "1-up";
}

function hostError(message: string, code: Code, publicCode: string): ConnectError {
  return new ConnectError(message, code, undefined, [{ desc: ErrorDetailSchema, value: { code: publicCode } }]);
}

function buildSceneRequests(scene: InboxScene): PendingRequest[] {
  const reqApproval = create(PendingRequestSchema, {
    requestId: "req-appr-1",
    incarnation: "inc-preview",
    sessionId: "sess-claude-frame",
    tool: "bash",
    kind: "confirm",
    risk: "destructive",
    envTag: "prod",
    summary: "Run database migration against staging replica",
    offeredOutcomes: ["allowed_once", "allowed_session", "denied"],
    grantScopeLabel: "bash in prod",
  });

  const reqRelayed = create(PendingRequestSchema, {
    requestId: "req-relay-1",
    incarnation: "inc-preview",
    sessionId: "sess-codex-ipc",
    tool: "codex.exec",
    kind: "confirm",
    risk: "exec",
    envTag: "stg",
    summary: "Execute build verification command",
    body: "Relayed verbatim from vendor.",
    detail: '{"command":"bun run build && bun run typecheck","cwd":"/workspace/fugue/desktop","env":{"NODE_ENV":"staging"}}',
    offeredOutcomes: ["allowed_once", "denied"],
  });

  const reqProposal = create(PendingRequestSchema, {
    requestId: "req-prop-1",
    incarnation: "inc-preview",
    sessionId: "sess-claude-frame",
    tool: "fugue_team_propose",
    kind: "question",
    risk: "read",
    envTag: "dev",
    summary: "Assemble 3-agent team for Gate E1 approvals inbox and verification",
    offeredOutcomes: ["answered", "cancelled"],
  });

  const reqQuestionOptions = create(PendingRequestSchema, {
    requestId: "req-q-opts",
    incarnation: "inc-preview",
    sessionId: "sess-claude-frame",
    kind: "question",
    summary: "Choose rollout strategy for the desktop update",
    offeredOutcomes: ["answered", "cancelled"],
    questions: [
      {
        questionId: "q-strategy",
        prompt: "Which rollout track should we target first?",
        multiSelect: false,
        allowText: false,
        secret: false,
        options: [
          { id: "canary", label: "Canary (10%)", description: "Gradual staged rollout to internal testers" },
          { id: "full", label: "General availability", description: "Release immediately to all users" },
        ],
      },
    ],
  });

  const reqQuestionText = create(PendingRequestSchema, {
    requestId: "req-q-text",
    incarnation: "inc-preview",
    sessionId: "sess-gemini-tokens",
    kind: "question",
    summary: "Confirm rollback plan before applying schema patch",
    offeredOutcomes: ["answered", "cancelled"],
    questions: [
      {
        questionId: "q-reason",
        prompt: "Summarize the verification steps to run after migration:",
        multiSelect: false,
        allowText: true,
        secret: false,
        options: [],
      },
    ],
  });

  const reqQuestionSecret = create(PendingRequestSchema, {
    requestId: "req-q-secret",
    incarnation: "inc-preview",
    sessionId: "sess-claude-frame",
    kind: "question",
    envTag: "prod",
    summary: "Vendor requests deployment API credential",
    offeredOutcomes: ["answered", "cancelled"],
    questions: [
      {
        questionId: "q-api-token",
        prompt: "Provide the deployment API token (never stored in transcript or logs)",
        multiSelect: false,
        allowText: false,
        secret: true,
        options: [],
      },
    ],
  });

  const reqQuestionMulti = create(PendingRequestSchema, {
    requestId: "req-q-multi",
    incarnation: "inc-preview",
    sessionId: "sess-claude-frame",
    kind: "question",
    summary: "Configure canary verification checks",
    offeredOutcomes: ["answered", "cancelled"],
    questions: [
      {
        questionId: "q-checks",
        prompt: "Select checks and add optional deployment notes:",
        multiSelect: true,
        allowText: true,
        secret: false,
        options: [
          { id: "smoke", label: "Smoke suite", description: "Run Playwright inbox checks" },
          { id: "arch", label: "Arch invariants", description: "Run task arch line/import checks" },
        ],
      },
      {
        questionId: "q-owner",
        prompt: "Who should review this release?",
        multiSelect: false,
        allowText: true,
        secret: false,
        options: [],
      },
    ],
  });

  // A Claude AskUserQuestion as the adapter relays it (FUG-321): two
  // questions with headers, one single-select and one multi-select; "Other"
  // is the free-text field.
  const reqClaudeAsk = create(PendingRequestSchema, {
    requestId: "req-claude-ask",
    incarnation: "inc-preview",
    sessionId: "sess-claude-frame",
    kind: "question",
    summary: "How should I format the output?; Which sections should I include?",
    offeredOutcomes: ["answered", "denied"],
    questions: [
      {
        questionId: "q1",
        header: "Format",
        prompt: "How should I format the output?",
        multiSelect: false,
        allowText: true,
        secret: false,
        options: [
          { id: "Summary", label: "Summary", description: "Brief overview of key points" },
          { id: "Detailed", label: "Detailed", description: "Full explanation with examples" },
        ],
      },
      {
        questionId: "q2",
        header: "Sections",
        prompt: "Which sections should I include?",
        multiSelect: true,
        allowText: true,
        secret: false,
        options: [
          { id: "Introduction", label: "Introduction", description: "Opening context" },
          { id: "Conclusion", label: "Conclusion", description: "Final summary" },
        ],
      },
    ],
  });

  switch (scene) {
    case "empty":
      return [];
    case "claude-ask":
      return [reqClaudeAsk];
    case "approvals":
      return [reqApproval, reqRelayed, reqProposal];
    case "questions":
      return [reqQuestionOptions, reqQuestionText, reqQuestionMulti];
    case "secret":
      return [reqQuestionSecret];
    case "resource-error":
      return [reqQuestionSecret];
    case "failed":
      return [
        create(PendingRequestSchema, {
          ...reqApproval,
          requestId: "req-fail-1",
          summary: "Push release tag to origin (triggers transient error for Retry verification)",
        }),
        create(PendingRequestSchema, {
          ...reqRelayed,
          requestId: "req-already-1",
          summary: "Already-answered request in another client",
        }),
      ];
    case "relayed-claude":
      // As the host relays a Claude permission request: no tool name or risk, allow and deny as options (FUG-178).
      return [
        create(PendingRequestSchema, {
          requestId: "req-claude-relay-1",
          incarnation: "inc-preview",
          sessionId: "sess-claude-frame",
          kind: "confirm",
          summary: 'Bash: {"command":"git push origin main"}',
          detail: '{"command":"git push origin main"}',
          offeredOutcomes: ["answered", "denied"],
          options: [
            { id: "allow", label: "Allow" },
            { id: "deny", label: "Deny" },
          ],
        }),
      ];
    case "native-and-relayed":
      // A native confirm first, a relayed Claude one second: the shortcut must answer only the selected one (FUG-263).
      return [
        reqApproval,
        create(PendingRequestSchema, {
          requestId: "req-claude-relay-1",
          incarnation: "inc-preview",
          sessionId: "sess-claude-frame",
          kind: "confirm",
          summary: 'Bash: {"command":"git push origin main"}',
          detail: '{"command":"git push origin main"}',
          offeredOutcomes: ["answered", "denied"],
          options: [
            { id: "allow", label: "Allow" },
            { id: "deny", label: "Deny" },
          ],
        }),
      ];
    case "relayed-agy-worker":
      // A relayed agy permission request raised by a swarm worker (FUG-184).
      return [
        create(PendingRequestSchema, {
          requestId: "req-agy-worker-1",
          incarnation: "inc-preview",
          sessionId: "sess-gemini-tokens",
          kind: "confirm",
          summary: "run_command: git push origin main",
          detail: '{"command":"git push origin main"}',
          workerId: "3f2a9c1e-7b64-4d08-9e15-a0c2b7d4e6f1",
          offeredOutcomes: ["answered", "denied"],
          options: [
            { id: "allow", label: "Allow" },
            { id: "deny", label: "Deny" },
          ],
        }),
      ];
    case "all":
      return [reqApproval, reqQuestionOptions, reqQuestionText, reqQuestionSecret, reqRelayed, reqProposal];
  }
}

function makePreviewFrameData(scene: InboxScene, preset: "1-up" | "2-up"): FrameData {
  const count = buildSceneRequests(scene).length;
  const inboxPane = {
    kind: "inbox" as const,
    title: "Approvals Inbox",
    subtitle: count === 0 ? "No pending requests" : `${count} pending requests`,
  };
  const sessionPane = {
    kind: "session" as const,
    title: "Claude Sonnet · App Frame",
    subtitle: "fugue-harness",
    sessionId: "sess-claude-frame",
    workspaceId: "ws-fugue",
  };
  return {
    workspaces: SAMPLE_WORKSPACES,
    sessions: SAMPLE_SESSIONS,
    initialPanes: preset === "1-up" ? [inboxPane] : [sessionPane, inboxPane],
    fillPanes: [sessionPane, inboxPane],
  };
}

export function InboxPreview() {
  const theme = parseThemeParam();
  const scene = parseSceneParam();
  const preset = parsePresetParam();

  const { hostData, manager } = useMemo(() => {
    let requests = buildSceneRequests(scene);
    let seq = 1n;
    let failOnce = scene === "failed";
    const recordedAnswers: Array<{ requestId: string; outcome: string; optionId: string; text: string }> = [];

    (window as unknown as { __inboxPreviewRecorded?: typeof recordedAnswers }).__inboxPreviewRecorded = recordedAnswers;

    const removeRequest = (requestId: string) => {
      requests = requests.filter((r) => r.requestId !== requestId);
      seq += 1n;
    };

    const transport = createRouterTransport(({ service }) => {
      service(HostService, {
        hostStatus: () => create(HostStatusResponseSchema, { hostVersion: "preview-1", incarnationId: "inc-preview" }),
        async *subscribe(req, ctx) {
          if (req.topic === "interaction") {
            yield create(SubscribeResponseSchema, {
              kind: {
                case: "snapshot",
                value: {
                  sequence: seq,
                  incarnationId: "inc-preview",
                  state: new TextEncoder().encode(
                    JSON.stringify(
                      requests.map((r) => ({
                        request_id: r.requestId,
                        incarnation: r.incarnation,
                        session_id: r.sessionId,
                        tool: r.tool,
                        kind: r.kind,
                        risk: r.risk,
                        env_tag: r.envTag,
                        summary: r.summary,
                        detail: r.detail,
                        body: r.body,
                        offered_outcomes: r.offeredOutcomes,
                        options: r.options.map((o) => ({ id: o.id, label: o.label, description: o.description })),
                        grant_scope_label: r.grantScopeLabel,
                        worker_id: r.workerId,
                        questions: r.questions.map((q) => ({
                          question_id: q.questionId,
                          prompt: q.prompt,
                          header: q.header,
                          options: q.options.map((o) => ({ id: o.id, label: o.label, description: o.description })),
                          multi_select: q.multiSelect,
                          allow_text: q.allowText,
                          secret: q.secret,
                        })),
                      })),
                    ),
                  ),
                },
              },
            });
          } else {
            yield create(SubscribeResponseSchema, {
              kind: {
                case: "snapshot",
                value: { sequence: 1n, incarnationId: "inc-preview", state: new Uint8Array() },
              },
            });
          }
          await new Promise<void>((resolve) => {
            if (ctx.signal.aborted) {
              resolve();
              return;
            }
            ctx.signal.addEventListener("abort", () => resolve(), { once: true });
          });
        },
      });

      service(InteractionService, {
        listPending: () => create(ListPendingResponseSchema, { requests, sequence: seq }),
        answer: (req: AnswerRequest) => {
          if (req.requestId === "req-fail-1" && failOnce) {
            failOnce = false;
            throw new ConnectError("Host connection timed out while recording decision", Code.Unavailable);
          }
          if (req.requestId === "req-already-1") {
            removeRequest(req.requestId);
            throw hostError("already answered", Code.FailedPrecondition, "interaction.already_answered");
          }
          removeRequest(req.requestId);
          recordedAnswers.push({
            requestId: req.requestId,
            outcome: req.outcome,
            optionId: req.optionId ?? "",
            text: req.text ?? "",
          });
          return create(AnswerResponseSchema, { requestId: req.requestId, outcome: req.outcome });
        },
      });

      service(SecretService, {
        listSecrets: () => {
          if (scene === "resource-error") {
            throw hostError("vault is locked", Code.FailedPrecondition, "vault.locked");
          }
          return create(ListSecretsResponseSchema, {
            secrets: [
              create(SecretMetaSchema, { secretId: "sec-global", scopeKind: SecretScopeKind.GLOBAL, name: "OPENAI_API_KEY" }),
              create(SecretMetaSchema, { secretId: "sec-ws", scopeKind: SecretScopeKind.WORKSPACE, scopeId: "ws-fugue", name: "STAGING_TOKEN" }),
            ],
          });
        },
      });

      service(VaultService, {
        getStatus: () =>
          create(GetStatusResponseSchema, {
            status: create(VaultStatusSchema, { state: "unlocked", revision: 1n, incarnation: "inc-preview" }),
          }),
      });

      service(VendorService, {
        listSessions: () =>
          create(ListSessionsResponseSchema, {
            sessions: [
              create(VendorSessionSchema, { sessionId: "sess-claude-frame", workspaceId: "ws-fugue", vendor: Vendor.CLAUDE, model: "Claude Sonnet 4" }),
              create(VendorSessionSchema, { sessionId: "sess-codex-ipc", workspaceId: "ws-fugue", vendor: Vendor.CODEX, model: "GPT-5" }),
              create(VendorSessionSchema, { sessionId: "sess-gemini-tokens", workspaceId: "ws-desktop", vendor: Vendor.AGY, model: "Gemini 2.5 Pro" }),
            ],
          }),
      });
    });

    const mgr = new HostConnectionManager({ transport });
    const data = createHostData({ transport, manager: mgr });
    return { hostData: data, manager: mgr };
  }, [scene]);

  useEffect(() => {
    manager.start();
    return () => {
      void manager.stop();
    };
  }, [manager]);

  const frameData = useMemo(() => makePreviewFrameData(scene, preset), [scene, preset]);

  return (
    <HostDataProvider data={hostData}>
      <AppFrame initialTheme={theme} platformOverride="linux" initialPreset={preset} data={frameData} />
    </HostDataProvider>
  );
}
