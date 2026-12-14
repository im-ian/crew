import { useEffect, useState } from "react";
import { api } from "../api";

/** One ask per site while the app runs; the daemon side keeps them on disk. */
const icons = new Map<string, Promise<string | null>>();

function iconOf(site: string): Promise<string | null> {
  const key = site.trim().toLowerCase();
  let got = icons.get(key);
  if (!got) {
    got = Promise.resolve()
      .then(() => api.siteIcon(key))
      .catch(() => null);
    icons.set(key, got);
  }
  return got;
}

/** Tests start each case with nothing asked. */
export function forgetSiteIcons() {
  icons.clear();
}

/**
 * A site's own icon (asked of that site alone, never with an account or a
 * secret), on the same tile as its first letter, which shows until the icon
 * comes and stays when there is none.
 */
export function SiteIcon({ site, big, className }: { site: string; big?: boolean; className?: string }) {
  const [src, setSrc] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    setSrc(null);
    if (site) void iconOf(site).then((url) => live && setSrc(url));
    return () => {
      live = false;
    };
  }, [site]);
  let hue = 0;
  for (const ch of site) hue = (hue * 31 + ch.charCodeAt(0)) % 360;
  const cls = "vault-tile" + (big ? " is-big" : "") + (src ? " is-icon" : "") + (className ? ` ${className}` : "");
  return (
    <span className={cls} style={{ background: src || !site ? undefined : `hsl(${hue} 45% 40%)` }} aria-hidden="true">
      {src ? <img src={src} alt="" draggable={false} onError={() => setSrc(null)} /> : (site[0] ?? "?").toUpperCase()}
    </span>
  );
}
