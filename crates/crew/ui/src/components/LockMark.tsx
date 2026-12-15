import { Lock } from "../icons";
import { useT } from "../LocaleContext";

/** The small lock a locked file wears. `corner` sits it on a picture. */
export function LockMark({ corner = false }: { corner?: boolean }) {
  const t = useT();
  return (
    <span className={"lock-mark" + (corner ? " is-corner" : "")} role="img" aria-label={t("lock.locked")} title={t("lock.locked")}>
      <Lock size={12} />
    </span>
  );
}
