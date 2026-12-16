# 아이콘

UI 아이콘은 [Lucide](https://lucide.dev)에서 필요한 것만 복사해서
[`crates/crew/ui/src/icons/index.tsx`](../crates/crew/ui/src/icons/index.tsx)에 두고 써요.
패키지(`lucide-react`)는 설치하지 않아요. 쓰는 아이콘이 곧 그 파일의 export 목록이에요.

## 라이센스

Lucide는 **ISC**, 그중 Feather에서 온 아이콘은 추가로 **MIT** (© 2013–present Cole Bemis)예요.
둘 다 복사·수정·배포를 허용하고, **저작권 문구와 허가 문구를 사본에 포함할 것**을 요구해요.

원문 전체가 [`crates/crew/ui/src/icons/LICENSE`](../crates/crew/ui/src/icons/LICENSE)에 있어요.
아이콘 파일을 옮기거나 복사할 때 이 파일도 같이 따라가야 해요. 어떤 아이콘이 Feather 계열인지는
그 파일 안 목록에 이름이 있는지로 확인해요.

## 추가하는 법

1. [lucide.dev](https://lucide.dev/icons)에서 아이콘을 찾아 SVG를 복사해요.
2. `<path>` 들만 떼어서 `icons/index.tsx`에 컴포넌트로 추가해요. 나머지 속성
   (`viewBox="0 0 24 24"`, `stroke="currentColor"`, `stroke-width="2"`, 둥근 캡)은
   공통 `Icon` 래퍼가 이미 갖고 있어요.

```tsx
export function Hash(props: Props) {
  return (
    <Icon {...props}>
      <line x1="4" x2="20" y1="9" y2="9" />
      ...
    </Icon>
  );
}
```

크기는 `size` prop (기본 16px), 색은 `currentColor`예요. 색을 줄 때는 아이콘에 직접 주지 말고
부모의 `color`를 쓰면 테마 토큰이 그대로 따라와요.

윤곽선이 의미를 흐리는 자리에서는 채워도 돼요. 중지 버튼(`StopSquare`)이 그런 경우로,
Lucide의 `square`를 그대로 두면 "정지"가 아니라 그냥 사각형으로 읽혀요.
말풍선의 피드백 버튼(`ThumbsUp`, `ThumbsDown`)도 채워서 써요. 작은 크기에서 윤곽선 손은 뭉개져 보이고,
누른 상태와 안 누른 상태는 모양이 아니라 색(흐림 ↔ 초록·빨강)으로 갈라요.

## AI 로고

봇이 어떤 AI로 도는지 보여 줄 때만 AI 로고를 써요. 지금은 채팅 헤더의 대체 표시(원래 AI → 대신 답하는 AI)에 있어요.
사이드바 목록에는 로고를 넣지 않고, 아바타 모서리의 ⇄ 배지만 둬요. API 키로 대신 답하는지는 툴팁 문장에만 적어요.

- 파일: [Lobe Icons](https://github.com/lobehub/lobe-icons)의 단색 SVG를 받은 그대로
  [`crates/crew/ui/src/assets/vendor/lobe-icons/`](../crates/crew/ui/src/assets/vendor/lobe-icons/)에 둬요.
  그 폴더의 `LICENSE`(MIT, LobeHub)와 `NOTICE.md`(출처·버전·상표 문구)가 늘 같이 다녀요.
  로고를 더 넣으면 NOTICE의 목록에도 적어요.
- 쓰는 법: `AiLogo`(`src/aiLogo.tsx`)에 CLI 이름을 넘겨요. 크기는 `size`(기본 14px), 색은 Lucide 아이콘처럼
  부모의 `color`를 따라가요. 브랜드 색은 쓰지 않아요. 로고가 없는 AI는 이름 글자로 대신 나와요.
- 로고는 각 회사의 상표라서 모양을 바꾸거나 다른 뜻(버튼, 장식)으로 쓰지 않아요.
