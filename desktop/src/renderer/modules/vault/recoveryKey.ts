/**
 * The key a screen holds after the next one replaces it (or after it is dismissed, with `null`): the old
 * bytes are zeroed first, so no copy of a recovery key outlives its screen. Safe to call from a state updater.
 */
export function replaceRecoveryKey(held: Uint8Array | null, next: Uint8Array | null): Uint8Array | null {
  if (held !== null && held !== next) held.fill(0);
  return next;
}
