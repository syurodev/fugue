import { Banner } from "../../../kit";
import type { FailureActionKind, WindowFailureBanner } from "../../data";

export interface FailureBannerStackProps {
  readonly banners: readonly WindowFailureBanner[];
  readonly onAction?: (action: FailureActionKind) => void;
  readonly onDismiss?: (pinKey: string) => void;
}

/**
 * Stacked window-level failure banners (desktop-app §6, activation §3).
 * Renders each banner in priority order using `kit/Banner` and semantic tokens.
 */
export function FailureBannerStack({ banners, onAction, onDismiss }: FailureBannerStackProps) {
  if (banners.length === 0) return null;
  return (
    <div data-testid="failure-banner-stack" className="flex w-full flex-col gap-xs px-sm pt-xs">
      {banners.map((banner) => {
        const { action, pinKey } = banner;
        return (
          <div key={banner.id} data-testid={`failure-banner-${banner.id}`}>
            <Banner
              kind={banner.kind}
              title={banner.title}
              message={banner.message}
              actionLabel={banner.actionLabel}
              onAction={action && onAction ? () => onAction(action) : undefined}
              dismissible={banner.dismissible}
              onDismiss={pinKey && onDismiss ? () => onDismiss(pinKey) : undefined}
            />
          </div>
        );
      })}
    </div>
  );
}
