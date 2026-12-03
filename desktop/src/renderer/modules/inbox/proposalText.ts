import type { TeamFailure } from "../../data";

/** The words of a failed team read, from the failure's kind; the host's own text is never shown. */
export function teamFailureMessage(failure: TeamFailure): string {
  switch (failure.kind) {
    case "vault_locked":
      return "The vault is locked. Unlock it to read the team.";
    case "team_not_found":
      return "The host no longer has this team.";
    case "team_ended":
      return "This team has ended.";
    case "unavailable":
      return "The host connection is unavailable.";
    case "busy":
      return "Another request is still running.";
    default:
      return "The host could not read the team.";
  }
}
