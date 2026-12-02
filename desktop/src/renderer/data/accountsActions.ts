// The accounts reads and mutations: ListAccounts, CheckAccounts, StartLogin,
// CancelLogin, and SubmitLoginCode (fugue.accounts.v1). Every RPC feeds the
// shared live store alongside the `quota` and `login` topics.
//
// Failures are classified strictly by the host's public error code and Connect
// code — raw host/transport messages are never exposed to the DOM (FUG-146).

import { type Client, Code, ConnectError } from "@connectrpc/connect";
import type { AccountService } from "../../gen/fugue/accounts/v1/accounts_pb";
import { publicCodeOf } from "../rpc/errorDetails";
import { accountFromProto, vendorProtoFromString } from "./accountsMappers";
import { isLoginActive, type LoginRpcFailure } from "./accountsModel";
import type { LiveStore } from "./liveStore";

export interface AccountsActions {
  /** Reads the accounts as last observed by the host (never spawns a vendor CLI). */
  listAccounts(): Promise<void>;
  /**
   * Runs the vendor CLI checks in parallel on the host (every vendor when
   * `vendors` is omitted/empty, or only the named vendors for per-vendor Retry).
   */
  checkAccounts(vendors?: readonly string[]): Promise<void>;
  /** Starts one vendor CLI's login command; progress streams on the `login` topic. */
  startLogin(vendor: string): Promise<void>;
  /** Stops the running login process of one vendor. */
  cancelLogin(vendor: string): Promise<void>;
  /**
   * Relays one pasted login code to the running login process's stdin (DA-E18).
   * Reuses the same `command_id` across transient retries until accepted or the
   * login attempt changes/ends. Never logs or stores the code value.
   */
  submitLoginCode(vendor: string, loginId: string, code: string): Promise<boolean>;
  /** Dismisses a finished (non-running) login entry from view. */
  dismissLogin(vendor: string): void;
}

interface Deps {
  readonly client: Client<typeof AccountService>;
  readonly store: LiveStore;
  readonly newCommandId?: () => string;
}

export type AccountsOpKind = "list" | "check" | "start_login" | "cancel_login" | "submit_code";

function connectCodeName(code: Code): string {
  switch (code) {
    case Code.InvalidArgument:
      return "invalid_argument";
    case Code.DeadlineExceeded:
      return "deadline_exceeded";
    case Code.NotFound:
      return "not_found";
    case Code.AlreadyExists:
      return "already_exists";
    case Code.PermissionDenied:
      return "permission_denied";
    case Code.FailedPrecondition:
      return "failed_precondition";
    case Code.Unavailable:
      return "unavailable";
    default:
      return "";
  }
}

/**
 * Maps an accounts RPC failure strictly by public code / Connect code to a
 * fixed, safe user-facing message. Never forwards `rawMessage` to the UI.
 */
export function classifyAccountsError(error: unknown, op: AccountsOpKind, vendor = ""): LoginRpcFailure {
  const failure = ConnectError.from(error);
  const pub = publicCodeOf(failure);
  const code = pub || connectCodeName(failure.code);

  switch (code) {
    case "unavailable":
    case "host.unavailable":
      return { code: "unavailable", message: "Host is unavailable. Check the connection and try again." };
    case "deadline_exceeded":
      return { code: "deadline_exceeded", message: "The request timed out. Try again." };
    case "permission_denied":
      return { code: "permission_denied", message: "Permission denied by the host." };
    case "invalid_argument":
      return {
        code: "invalid_argument",
        message: op === "submit_code" ? "Invalid code. Paste printable ASCII characters up to 1 KiB." : "Invalid request.",
      };
    case "failed_precondition":
    case "login.unsupported":
      if (op === "start_login") {
        return {
          code,
          message: vendor ? `${vendor} has no login command; sign in from the ${vendor} app.` : "This vendor has no CLI login command.",
        };
      }
      if (op === "submit_code") {
        return { code: "failed_precondition", message: "The login is no longer accepting a code." };
      }
      return { code: "failed_precondition", message: "The operation could not be completed right now." };
    case "already_exists":
      return {
        code: "already_exists",
        message: vendor ? `A login is already running for ${vendor}.` : "A login is already running.",
      };
    case "not_found":
      return {
        code: "not_found",
        message: vendor ? `No login is running for ${vendor}.` : "No login is running.",
      };
    default:
      if (op === "list") return { code, message: "Could not read accounts from the host. Try again." };
      if (op === "check") return { code, message: "Could not check vendor accounts. Try again." };
      if (op === "start_login") return { code, message: "Could not start sign-in. Try again." };
      if (op === "cancel_login") return { code, message: "Could not cancel sign-in. Try again." };
      return { code, message: "Could not submit the login code. Try again." };
  }
}

export function createAccountsActions({ client, store, newCommandId = () => crypto.randomUUID() }: Deps): AccountsActions {
  return {
    async listAccounts() {
      try {
        const res = await client.listAccounts({});
        store.getState().accountsSnapshot("", res.accounts.map(accountFromProto));
      } catch (error) {
        const failure = classifyAccountsError(error, "list");
        store.getState().accountsListError(failure.message);
        throw error;
      }
    },

    async checkAccounts(vendors) {
      const live = store.getState();
      const target = vendors && vendors.length > 0 ? vendors : undefined;
      if (!target && live.accounts.refreshing) return;
      if (target?.every((v) => Boolean(live.accounts.checking[v]))) return;

      live.accountsBeginCheck(target);
      try {
        const res = await client.checkAccounts({
          vendors: target ? target.map(vendorProtoFromString) : [],
        });
        store.getState().accountsFinishCheck(target, { accounts: res.accounts.map(accountFromProto) });
      } catch (error) {
        const failure = classifyAccountsError(error, "check");
        store.getState().accountsFinishCheck(target, { error: failure.message });
      }
    },

    async startLogin(vendor) {
      if (!vendor) return;
      const cur = store.getState().accounts.logins[vendor];
      if (isLoginActive(cur)) return;

      store.getState().accountsBeginStartLogin(vendor);
      try {
        const res = await client.startLogin({ vendor: vendorProtoFromString(vendor) });
        store.getState().accountsFinishStartLogin(vendor, { loginId: res.loginId });
      } catch (error) {
        store.getState().accountsFinishStartLogin(vendor, { error: classifyAccountsError(error, "start_login", vendor) });
      }
    },

    async cancelLogin(vendor) {
      if (!vendor) return;
      store.getState().accountsBeginCancelLogin(vendor);
      try {
        await client.cancelLogin({ vendor: vendorProtoFromString(vendor) });
        store.getState().accountsFinishCancelLogin(vendor);
      } catch (error) {
        store.getState().accountsFinishCancelLogin(vendor, classifyAccountsError(error, "cancel_login", vendor));
      }
    },

    async submitLoginCode(vendor, loginId, code) {
      const trimmed = code.trim();
      if (!vendor || !loginId || !trimmed) return false;
      const cur = store.getState().accounts.logins[vendor];
      if (cur?.submittingCode) return false;

      const commandId = store.getState().accountsBeginSubmitLoginCode(vendor, cur?.pendingCodeCommandId || newCommandId());
      try {
        await client.submitLoginCode({ commandId, loginId, code: trimmed });
        store.getState().accountsFinishSubmitLoginCode(vendor);
        return true;
      } catch (error) {
        store.getState().accountsFinishSubmitLoginCode(vendor, classifyAccountsError(error, "submit_code", vendor));
        return false;
      }
    },

    dismissLogin(vendor) {
      store.getState().accountsDismissLogin(vendor);
    },
  };
}
