import { useEffect, useState } from "react";

/** True while the window is the key window; follows the page's focus and blur events. */
export function useWindowActive(): boolean {
  const [active, setActive] = useState(() => typeof document === "undefined" || document.hasFocus());
  useEffect(() => {
    const onFocus = () => setActive(true);
    const onBlur = () => setActive(false);
    window.addEventListener("focus", onFocus);
    window.addEventListener("blur", onBlur);
    return () => {
      window.removeEventListener("focus", onFocus);
      window.removeEventListener("blur", onBlur);
    };
  }, []);
  return active;
}
