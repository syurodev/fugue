import "./frame.css";
import { useEffect, useState } from "react";
import { cn } from "../../kit";
import type { WindowControlsBridge, WindowPlatform } from "../../shared/windowControls";
import { WindowControls } from "./TitleBar";

export interface GateTitleBarProps {
  readonly platform: WindowPlatform;
  readonly bridge?: WindowControlsBridge;
}

/**
 * The bar of a window that shows a screen in place of the app frame (the vault gate): a region to drag
 * the window by and the window buttons, nothing that acts on a frame that is not there.
 */
export function GateTitleBar({ platform, bridge }: GateTitleBarProps) {
  const isMac = platform === "darwin";
  const [isMaximized, setIsMaximized] = useState(false);
  useEffect(() => {
    if (!bridge) return;
    let active = true;
    void bridge.isMaximized().then((max) => {
      if (active) setIsMaximized(max);
    });
    const unsubscribe = bridge.onMaximizedChange((max) => {
      if (active) setIsMaximized(max);
    });
    return () => {
      active = false;
      unsubscribe();
    };
  }, [bridge]);

  return (
    <header
      data-testid="gate-titlebar"
      data-platform={platform}
      className={cn("flex h-9 w-full shrink-0 items-center bg-app-bg select-none", isMac ? "pl-[var(--mac-traffic-inset)] pr-1" : "px-1")}
    >
      <div
        role="none"
        data-testid="titlebar-drag-region"
        className="app-drag h-full min-w-[48px] flex-1"
        onDoubleClick={!isMac ? () => void bridge?.toggleMaximize() : undefined}
      />
      {!isMac ? (
        <div className="app-no-drag flex shrink-0 items-center gap-xxs">
          <WindowControls
            isMaximized={isMaximized}
            onMinimize={() => void bridge?.minimize()}
            onToggleMaximize={() => void bridge?.toggleMaximize()}
            onClose={() => void bridge?.close()}
          />
        </div>
      ) : null}
    </header>
  );
}
