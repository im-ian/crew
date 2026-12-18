import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import { TitleParts } from "./TitleParts";

it("keeps the words and wraps each · part as one piece", () => {
  const html = renderToStaticMarkup(<TitleParts text="입력칸 · 다음 말 정하기 · 내 답변" />);
  expect(html.replace(/<[^>]+>/g, "")).toBe("입력칸 · 다음 말 정하기 · 내 답변");
  expect(html.match(/class="title-part"/g)?.length).toBe(3);
  expect(html).toContain('<span class="title-part"><span class="title-dot">· </span>내 답변</span>');
});

it("leaves a title without a dot as one part", () => {
  expect(renderToStaticMarkup(<TitleParts text="배포 순서" />)).toBe('<span><span class="title-part">배포 순서</span></span>');
});
