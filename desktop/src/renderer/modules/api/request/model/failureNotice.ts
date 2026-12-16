// What the screen says next to Send when the host refuses or stops a send (api-client.mdx §15). The host's own words never reach the
// renderer, so the variable a message names is found here: from the request, the environment and the secrets it points at.

import { type ApiFailure, type ApiRequestDraftVM, apiFailureText } from "../../../../data";
import { undefinedVariables, usedSecrets, type VariableIndex } from "./variables";

/** The place a refusal is fixed in. `none` has no place to go; `approve` opens the dialog again. */
export type NoticeFix = "environment" | "vault" | "approve" | "none";

export interface SendNotice {
  readonly message: string;
  /** The variable names the message is about, in order of use. */
  readonly names: readonly string[];
  readonly fix: NoticeFix;
}

export function noticeFor(failure: ApiFailure, draft: ApiRequestDraftVM, index: VariableIndex): SendNotice {
  const secrets = usedSecrets(draft, index).map((s) => s.name);
  switch (failure.kind) {
    case "missing_variable": {
      const names = undefinedVariables(draft, index);
      return {
        message:
          names.length === 0
            ? apiFailureText(failure)
            : `Not sent. ${names.length === 1 ? "This variable is" : "These variables are"} not defined${index.environment === "" ? ", and no environment is chosen" : ` in ${index.environment}`}:`,
        names,
        fix: "environment",
      };
    }
    case "vault_locked":
      return { message: "Not sent. The vault is locked, and this request uses a secret variable:", names: secrets, fix: "vault" };
    case "secret_not_found":
      return { message: "Not sent. The secret behind this variable does not exist:", names: secrets, fix: "environment" };
    case "secret_binding_unapproved":
      return { message: "Not sent. This secret has not been approved for this environment yet:", names: secrets, fix: "approve" };
    case "canceled":
      return { message: "Canceled. Nothing more was received.", names: [], fix: "none" };
    default:
      return { message: apiFailureText(failure), names: [], fix: "none" };
  }
}
