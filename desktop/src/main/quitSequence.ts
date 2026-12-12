// Tracks an explicit quit (Cmd+Q, the Quit menu item, SIGTERM) across the window close guards. Pure state, no Electron: index.ts feeds
// it the app events and the window manager feeds it the guards' answers.
//
// Why it exists: `app.quit()` closes every window, and a window whose `close` event is prevented (the unsaved-buffers gate, CloseGuard
// asking about running work) cancels the quit for good. The guards then close the window themselves once the user agrees or nothing is
// running, but nothing asks the app to quit again, and on macOS `window-all-closed` does not quit. Remembering that a quit was asked for
// lets the last window's closure finish it, and lets Cancel forget it so a later red-button close stays an ordinary close.

export type AllWindowsClosedAction = "quit" | "keep";

export class QuitSequence {
  private quitting = false;

  /** The app began to quit (`before-quit`). Idempotent: a second Cmd+Q while a dialog is open changes nothing. */
  begin(): void {
    this.quitting = true;
  }

  /** The user cancelled a guard, or the renderer that would have answered is gone: the quit is void. */
  cancel(): void {
    this.quitting = false;
  }

  isQuitting(): boolean {
    return this.quitting;
  }

  /**
   * What `window-all-closed` should do. A quit in progress always finishes, even in background mode; otherwise macOS keeps the app in
   * the Dock and the other platforms exit unless background mode keeps the host reachable.
   */
  onAllWindowsClosed(platform: NodeJS.Platform, backgroundActive: boolean): AllWindowsClosedAction {
    if (this.quitting) return "quit";
    if (backgroundActive) return "keep";
    return platform === "darwin" ? "keep" : "quit";
  }
}
