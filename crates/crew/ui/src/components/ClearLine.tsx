import { useEffect, useState } from "react";
import { useT } from "../LocaleContext";
import { minutesToClear } from "../subBots";

/** Says when Crew clears a resting sub bot away, and keeps saying it as the minutes go. */
export function ClearLine({ at }: { at: number }) {
  const t = useT();
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), 15_000);
    return () => window.clearInterval(timer);
  }, [at]);
  const n = minutesToClear(at, now);
  return (
    <div className="agent-preview clear-line">
      {n ? t("sidebar.subClears", { n }) : t("sidebar.subClearsSoon")}
    </div>
  );
}
