import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { makeT } from "../i18n";
import { NewGroupFoot } from "./NewGroupModal";

const t = makeT("ko");
const foot = (props: Partial<Parameters<typeof NewGroupFoot>[0]>) =>
  renderToStaticMarkup(
    <NewGroupFoot t={t} making={false} failure={null} canCreate onClose={() => {}} onCreate={() => {}} {...props} />,
  );

describe("the New group dialog's foot", () => {
  it("offers to create the group", () => {
    const html = foot({});
    expect(html).toContain("그룹 만들기");
    expect(html).not.toContain("disabled");
  });

  it("locks both buttons while the group and its lead are made", () => {
    const html = foot({ making: true });
    expect(html).toContain("만드는 중");
    expect(html).toContain('aria-busy="true"');
    expect(html.match(/disabled=""/g)?.length).toBe(2);
  });

  it("says why in a whole sentence and lets the user try again, since nothing was made", () => {
    const html = foot({ failure: "데몬 없음." });
    expect(html).toContain("그룹을 만들지 못했어요: 데몬 없음. 아무것도 만들지 않았으니 다시 눌러도 돼요.");
    expect(html).toContain('role="alert"');
    expect(html).toContain("그룹 만들기");
    expect(html).toContain("취소");
  });

  it("waits for a group name", () => {
    expect(foot({ canCreate: false })).toMatch(/disabled=""[^>]*>그룹 만들기|그룹 만들기/);
    expect(foot({ canCreate: false }).match(/disabled=""/g)?.length).toBe(1);
  });
});
