// Logos from Lobe Icons (MIT). The files, their LICENSE and a NOTICE with the
// source and version live in ./assets/vendor/lobe-icons — see docs/icons.md.
import antigravity from "./assets/vendor/lobe-icons/antigravity.svg?raw";
import claude from "./assets/vendor/lobe-icons/claude.svg?raw";
import codex from "./assets/vendor/lobe-icons/codex.svg?raw";
import grok from "./assets/vendor/lobe-icons/grok.svg?raw";
import { useT } from "./LocaleContext";
import { cliLabel } from "./options";
import type { CliKind } from "./types";

// The files are kept as they came. Their <title> would put a second tooltip
// over the one the mark sits in, and their 1em size is set by the wrapper.
const strip = (svg: string) => svg.replace(/<title>[^<]*<\/title>/, "");

const LOGOS: Partial<Record<string, string>> = {
  claude: strip(claude),
  codex: strip(codex),
  grok: strip(grok),
  agy: strip(antigravity),
};

export function hasAiLogo(cli: string): boolean {
  return !!LOGOS[cli];
}

/**
 * An AI's logo, one colour, in the colour of the text around it. An AI with
 * no logo here is its name instead, so the mark still says which one.
 */
export function AiLogo({ cli, size = 14 }: { cli: string; size?: number }) {
  const t = useT();
  const label = cliLabel(cli as CliKind, t);
  const svg = LOGOS[cli];
  if (!svg) return <span className="ai-logo is-text">{label}</span>;
  return (
    <span
      className="ai-logo"
      role="img"
      aria-label={label}
      style={{ fontSize: size }}
      // Our own files, bundled at build time: nothing from a user or a bot.
      dangerouslySetInnerHTML={{ __html: svg }}
    />
  );
}
