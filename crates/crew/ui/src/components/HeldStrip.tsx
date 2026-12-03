import { useLocale } from "../LocaleContext";
import type { HeldLine } from "../types";

/**
 * The lines waiting for a sleeping bot's limit to end, above the composer.
 * They are not in the chat yet: each says what it is and can be taken back.
 */
export function HeldStrip({
  lines,
  onCancel,
}: {
  lines: readonly HeldLine[];
  onCancel: (id: string) => void;
}) {
  const { t } = useLocale();
  if (!lines.length) return null;
  return (
    <div className="held-strip" role="status">
      <div className="held-title">{t("rest.held.title")}</div>
      {lines.map((line) => (
        <div className="held-line" key={line.id}>
          <span className="held-text" title={line.text}>
            {line.text}
          </span>
          <button type="button" className="held-cancel" onClick={() => onCancel(line.id)}>
            {t("rest.held.cancel")}
          </button>
        </div>
      ))}
    </div>
  );
}
