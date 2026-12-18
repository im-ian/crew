import { Fragment } from "react";

/**
 * A title whose `·`-separated parts wrap as whole pieces: when the line is
 * full the break falls before a `· part`, so a lone "· 내 답변" never trails
 * on its own line after half of the part before it. A part wider than the line
 * still wraps inside itself. The words are unchanged (textContent is the
 * title as given).
 */
export function TitleParts({ text }: { text: string }) {
  const parts = text.split(" · ");
  return (
    <>
      {parts.map((part, i) => (
        <Fragment key={i}>
          {i === 0 ? null : " "}
          <span className="title-part">{i === 0 ? part : "· " + part}</span>
        </Fragment>
      ))}
    </>
  );
}
