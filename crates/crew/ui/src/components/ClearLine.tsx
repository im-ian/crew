import { useEffect, useState } from "react";
import { useT } from "../LocaleContext";
import { clearLineText, clearSpan, clearTickMs } from "../subBots";

/** Says when Crew clears a resting sub bot away. Hours and days are not redrawn every minute. */
export function ClearLine({ at }: { at: number }) {
  const t = useT();
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    let timer = 0;
    const arm = (from: number) => {
      timer = window.setTimeout(() => {
        const next = Date.now();
        setNow(next);
        arm(next);
      }, clearTickMs(at, from));
    };
    const start = Date.now();
    setNow(start);
    arm(start);
    return () => window.clearTimeout(timer);
  }, [at]);
  const span = clearSpan(at, now);
  return <div className="agent-preview clear-line">{span ? clearLineText(span, t) : ""}</div>;
}
