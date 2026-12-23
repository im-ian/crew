# 화면 디자인 가이드

Crew 데스크톱 창과 휴대폰 웹은 같은 컴포넌트와 같은 CSS(`crates/crew/ui/src/styles.css`)를 써요.
새 화면이나 설정을 만들 때는 아래 규칙과 이미 있는 컴포넌트를 먼저 써요.
값은 숫자 대신 `styles.css`의 변수로 적어요. 라이트·다크·글래스 테마가 변수만 바꿔 끼우기 때문이에요.

아이콘은 [icons.md](icons.md), 휴대폰 화면 규칙 전체는 [mobile.md](mobile.md#휴대폰-화면-규칙)에 있어요.

## 설정 화면

### 줄 하나

설정 하나는 한 줄이에요. **이름 왼쪽 · 컨트롤 오른쪽 끝 · 설명은 그 아래**예요.

- 컨트롤은 줄 끝에 붙어요. 줄 가운데 떠 있거나, 일정 폭(예: 340px)에서 멈추지 않아요.
- 설명은 이름 아래 줄 전체 폭이에요. 빈칸을 만드는 `min-height`를 주지 않아요.
- 넓은 컨트롤(입력칸, 목록, 숫자 조절, 주소)은 이름 옆에 두지 않아요. **이름 → 컨트롤 → 설명** 순서로 쌓아요(`wide`).
- 좁은 화면에서 이름과 컨트롤이 한 줄에 안 들어가면, 그때만 컨트롤이 이름 아래로 내려가 줄을 채워요. 크기를 재는 코드는 없어요. `.set-head`의 flex 규칙이 해요(이름 `flex: 999 1 auto`, 컨트롤 `flex: 1 0 auto`).

```tsx
import { SettingRow, SettingSwitch, SettingsGroup } from "./Field";

<SettingsGroup title={t("settings.section.sending")}>
  <SettingRow label={t("settings.delivery")} note={deliveryNote}>
    <Seg value={delivery} options={deliveryOptions} onChange={onDelivery} />
  </SettingRow>
  <SettingSwitch
    id="settings-tools"
    label={t("settings.tools")}
    checked={showTools}
    title={showTools ? t("common.on") : t("common.off")}
    onChange={(e) => onShowTools(e.target.checked)}
    note={t("settings.tools.note")}
  />
  <SettingRow wide label={t("settings.font")} htmlFor="settings-font" note={fontNote} noteError={missing}>
    <input id="settings-font" className="textin" />
  </SettingRow>
</SettingsGroup>
```

| 컴포넌트 | 쓰는 곳 | 클래스 |
| --- | --- | --- |
| `SettingsGroup` | 관련 설정 묶음. `lede`는 제목 아래에 묶음 전체를 한 문장으로 설명해요(서브 봇 정리, 봇 복제) | `.set-group`, `.set-group-title`, `.set-group-lede`, `.set-box` |
| `SettingRow` | 줄 하나. `wide`, `note`, `noteError`, `after`(설명 아래 버튼·작은 폼) | `.set-row`, `.set-head`, `.set-name`, `.set-ctl`, `.set-note` |
| `SettingSwitch` | 켜기/끄기 줄. 이름 전체를 눌러도 바뀌어요 | `.set-row.is-switch`, `input.switch` |
| `Field`, `SwitchRow` | 설정이 아닌 대화상자의 칸(새 봇, 템플릿 등) | `.field-block`, `.settings-notify` |

### 그룹 박스

관련된 설정은 둥근 박스 하나에 묶어요(iOS 설정처럼).

- 섹션 제목은 박스 **위**에 작게(`--text-sm`, `--muted`) 둬요.
- 박스 안 줄 사이는 얇은 선 하나예요. 첫 줄 위에는 선이 없어요.
- 줄이 하나뿐이고 그 이름이 제목과 같으면(언어, 스킬, 업데이트) 제목 없이 박스만 둬요.
- 박스와 박스 사이는 `--space-22`예요(`.set-page`).
- 무엇끼리 묶는지는 "사용자가 같이 바꾸는 것"이 기준이에요. 예: 알림 켜기·대표 알림만·웹 알림·앱 안 알림은 한 박스예요.
- 하나를 켜야 보이는 설정(답 보내기 전 대기 → 대기 시간)은 같은 박스 바로 아래 줄에서 접혔다 펴져요.
- 같은 모양의 항목이 여러 개면(루틴) 항목마다 박스 하나예요. 머리 줄은 이름과 일정이 왼쪽, 켜기 스위치가 줄 끝이고, 그 항목의 다른 설정은 박스 안 다음 줄이에요(`.routine.set-box`).
- 사이드 패널(봇 정보·루틴)과 대화상자 안에서도 같은 박스와 줄을 써요.

### 고르는 컨트롤

- **켜기/끄기는 스위치**(`input.switch`, `role="switch"`)예요. 켬/끔·켜짐/꺼짐 두 칸짜리 세그먼트로 만들지 않아요. 스위치의 `title`은 `common.on`/`common.off`(켜짐/꺼짐)예요.
- **2~3개 중 하나는 세그먼트**(`Seg`)예요. 세그먼트는 줄 전체로 늘리지 않아요. 내용 폭이고, 한 세그먼트 안의 칸은 가장 긴 라벨에 맞춘 같은 폭이에요(`grid-auto-columns: 1fr`). 이름 아래로 내려가면 그 줄을 채워요.
- **4개 이상**은 폰에서 선택 시트(`SelectSheet`)로 바뀌어요(`Seg`의 `SHEET_FROM`). 데스크톱은 세그먼트 그대로예요.
- 목록에서 고르는 칸은 `Select`예요. 데스크톱은 기본 `<select>`, 폰은 시트를 여는 버튼이에요.
- 버튼은 `.ghost`(보통), `.primary`(그 화면에서 할 일 하나), `.danger`(지우기·끊기)예요. 작은 버튼은 `.sm`을 붙이고, 설정 안 버튼은 `button.settings-action`이에요.
- 질문 카드의 선택 창(선택지 7개 이상)은 질문에 붙은 그림도 보여 줘요(`SheetPictures`, 그림이 있는 질문만). 폰과 좁은 창은 검색칸 위의 작은 띠, 960px 이상 창은 920px로 넓혀 왼쪽에 큰 그림, 가로로 긴 그림 1장은 680px 창의 위쪽이에요. 그림을 누르면 카드와 같은 그림 보기가 열리고(그동안 창은 숨어요) 닫으면 고르던 창이 돌아와요. 띠는 목록에 한 줄 반도 안 남으면(폰 가로 화면, 낮은 폰에 키보드) 56px로 줄고, 그래도 모자라면 치워요. 폰 키보드가 올라오면 자리가 있어도 56px까지예요.

## 토큰

### 간격

`--space-2`·`4`·`6`·`8`·`10`·`12`·`14`·`16`·`18`·`20`·`22`·`24`·`32`·`40`(px)이 있어요.

- 줄 안 위아래: 11px(`.set-row`), 이름과 설명 사이 `--field-hint-gap`(6)
- 박스 안 좌우: `--space-14`
- 박스 사이: `--space-22`, 섹션 제목과 박스 사이 `--space-8`
- 설정 본문 여백: 데스크톱 `--space-20` `--space-24`, 폰 `--space-16`

### 라벨·입력칸·도움말 사이

입력칸이 있는 곳은 어디든 같은 세 간격을 써요. 설정, 대화상자, 시트, 질문 카드, 시크릿 카드, 페어링 화면이 다 같아요.

| 사이 | 토큰 | px |
| --- | --- | --- |
| 라벨이나 안내 문구 → 그 아래 입력칸(text input, textarea, select, 검색칸, 세그먼트, 목록) | `--field-label-gap` | 8 |
| 입력칸 → 그 아래 도움말·글자 수·오류 | `--field-hint-gap` | 6 |
| 필드 → 다음 필드 | `--field-gap` | 14 |

- 도움말은 자기 입력칸에 더 가깝고(6), 라벨은 조금 떨어지고(8), 다음 필드는 확실히 떨어져요(14). 도움말이 다음 라벨과 같은 거리에 있으면 어느 칸 설명인지 헷갈려요.
- 공용 클래스가 이 토큰을 써요. `.field-block`(`Field`), `.set-row`·`.set-head`(`SettingRow`), `.form-stack`이에요. 새 화면은 이 컴포넌트를 쓰고, 화면마다 `margin`을 덧대지 않아요.
- 손으로 쌓은 칸(질문 카드 `.choice-field`, 시크릿 `.secret-field`, 선택 시트의 검색칸 등)도 숫자 대신 이 토큰을 써요.
- 질문 카드(`.choice-q`)의 목록·칸·첨부는 저마다 아래 여백을 가져요. 바로 뒤에 무엇이 오는지로 그 여백을 정해요(`:has(+ …)`). 다음 칸이나 첨부가 오면 14, 오류가 오면 6이에요.
- 묶음 박스 사이(`--space-22`)와 섹션 제목 → 박스(`--space-8`)는 위 규칙과 따로예요.
- `.dialog p`·`.sheet p`는 `:where()`로 감싼 기본값이에요. 클래스가 있는 문단(도움말, 설명)은 자기 여백을 지켜요. 그래서 대화상자 안 도움말도 입력칸 아래 6이에요.

### 글자

| 변수 | 크기 | 쓰는 곳 |
| --- | --- | --- |
| `--text-xs` | 11px | 아주 작은 꼬리표 |
| `--text-sm` | 12px | 설명(`.set-note`), 섹션 제목, 칸 이름(`label.field`) |
| `--text-md` | 13px | 세그먼트 칸, 작은 버튼 |
| `--text-lg` | 14px | 설정 이름(`.set-name`), 본문, 버튼 |
| `--text-xl`·`2xl`·`3xl` | 15·16·18px | 페이지 제목(설정 `h4`는 `--text-2xl`) |

굵기는 숫자에 `--weight-shift`를 더해요: `font-weight: calc(600 + var(--weight-shift, 0))`. 사용자가 고른 글자 굵기를 따라가게 하려는 거예요.

### 색

| 변수 | 뜻 |
| --- | --- |
| `--bg`, `--elevated` | 창 바탕, 떠 있는 면(대화상자·메뉴) |
| `--ink`, `--muted`, `--faint` | 본문 글자, 설명 글자, 더 흐린 글자 |
| `--line` | 테두리·구분선 |
| `--hover`, `--active` | 마우스를 올렸을 때, 누른 것 |
| `--field`, `--input-bg`, `--input-line` | 입력칸 바탕·테두리 |
| `--track`, `--track-on`, `--track-on-ink`, `--track-on-shadow` | 세그먼트 바탕, 고른 칸 |
| `--working` | 파랑: 작업 중, 켜진 스위치, 할 일 하나(`.primary` 설정 버튼) |
| `--idle`, `--blocked`, `--exited`, `--lead` | 초록 대기, 빨강 답변 대기·오류, 회색 꺼짐, 노랑 대표 ★ |
| `--danger-line` | 지우기 버튼 테두리 |
| `--link` | 링크 |

- 색을 섞을 때는 `color-mix(in srgb, var(--ink) 4%, transparent)`처럼 변수로 섞어요. 새 hex를 쓰지 않아요.
- 그룹 박스 바탕은 다크·글래스에서 `--ink` 4%, 라이트에서 `--input-bg`예요. 라이트는 `html[data-theme="light"]`로 따로 줘요.
- 라이트 대비는 `lightContrast.test.ts`가 지켜요.

### 모서리·높이·움직임

- 모서리: `--radius-sm` 6 · `--radius-md` 8(버튼·입력칸) · `--radius-lg` 10(그룹 박스) · `--radius-xl` 14 · `--radius-pill` 24
- 높이: `--control-h` 32px(입력칸·선택칸), `--btn-h-sm` 30px(작은 버튼)
- 움직임: `--dur-fast` 0.12s, `--dur` 0.16s, `--ease`, `--ease-out`. 움직임은 `@media (prefers-reduced-motion: reduce)`에서 끄거나 줄여요.

## 데스크톱과 폰

폰 화면은 폭 640px 아래(`MOBILE_QUERY`, `useMobile()`)에서만 바뀌어요. 데스크톱 모양은 그대로예요.

| | 데스크톱 | 폰 |
| --- | --- | --- |
| 대화상자 | 가운데 창, Esc·자기 버튼으로 닫기 | 아래에서 올라오는 시트, 제목 줄에 `CloseButton`(X) |
| 설정 카테고리 | 왼쪽 목록 | 위쪽 가로 탭(아이콘+이름, 옆으로 밀기) |
| 설정 줄 | 이름과 컨트롤이 한 줄 | 안 들어갈 때만 컨트롤이 이름 아래 |
| 4개 이상 고르기 | 세그먼트 | 선택 시트 |
| 손가락 | 마우스 오버로 보이는 버튼 | 늘 보이게(`@media (hover: none)`) |
| 눌림 영역 | 그린 크기 그대로 | 44px 이상(그린 것보다 작으면 둘레를 넓혀요) |

- 폰에서 위쪽·아래쪽은 safe area(`--safe-top`, `--safe-bottom`)를 더해요.
- 폰 웹은 `__CREW_WEB__` 모드예요. 그 화면을 헤드리스로 찍을 때도 이 값을 켜고 찍어요.

## 창이 겹치는 순서

아래에서 위로예요. 새 창은 이 토큰 중 하나를 쓰고, z-index에 숫자를 새로 넣지 않아요.

| 토큰 | 데스크톱 | 폰 | 무엇 |
| --- | --- | --- | --- |
| `--z-window` | 25 | 50 | 설정·폼 같은 대화상자 |
| `--z-sheet` | 30 | 45 | 봇 정보 시트와 그 덮개. 폰에서는 시트가 화면을 채우고, 대화상자가 그 위로 올라와요 |
| `--z-confirm` | 100 | 100 | 확인 창. 데스크톱·폰이 같아요 |

- 확인 창(`ConfirmDialog`)은 항상 `document.body`로 나가요. 시트나 폰 루트의 transform 안에 두면 그 덮개 아래로 깔려요.
- 확인 창이 열려 있으면 시트·레일·다른 대화상자의 덮개는 투명해져요. 어두운 덮개는 확인 창의 것 하나이고, 질문은 그 바로 위에 밝게 떠요.
- 비밀 값 창(`.modal.vm-modal`, 60)은 폰 시트보다 위, 확인 창보다 아래예요.
- 그림 보기(80)와 파일 메뉴(90)도 확인 창보다 아래예요. 질문이 그 덮개에 가리지 않아요.

## 문구

- 끝나지 않은 문장을 쓰지 않아요. "채팅에서 안 쓰는 것만" 대신 "작업 완료된 파일 지우기"처럼 무엇을 하는지 바로 아는 완결된 문구로 써요.
- 버튼은 하는 일을 써요("연결 코드 만들기", "스킬 관리"). "확인"·"실행" 같은 말만 두지 않아요.
- 설명은 한두 문장으로, 켜면 무엇이 되는지를 써요.
- 문구는 `locales.ts`의 한글(`KO`)·영어(`EN`)에 같이 넣어요. 화면에 글자를 바로 쓰지 않아요.
- 짧은 상태는 글자 대신 점이나 아이콘으로 보이고, 문장은 `title`·`aria-label`에 둬요(헤더·봇 목록의 `StatusMark`).
  - 단, 봇 목록의 줄은 사용자가 바로 움직여야 하는 두 상태를 낱말로 보여요: 미리보기 앞의 '답변 대기'(노랑, `--wait-ink`)와 '멈춤'(회색). 서브 봇의 '서브'도 같은 자리·같은 모양(`.rail-word`)이에요. 접힌 그룹 머리는 '답변 대기 N'과 '● 작업 중 N'만 말해요.
- 삭제처럼 되돌릴 수 없는 동작은 `ConfirmDialog`로 확인하고, 두 번 누르기 확인은 쓰지 않아요.

## 채팅의 파일 칩

- 내 말풍선과 봇 답장의 파일 링크는 네모 칩이에요. 높이와 글자 크기는 멘션 칩과 같고(24px), 모서리는 6px, 앞에 종류 아이콘, 확장자는 흐리게 보여요.
- 긴 이름은 앞만 줄고, 끝 8글자와 확장자는 남아요. 줄임표와 뒷부분 사이에 틈을 두지 않아요. 복사하면 줄인 이름이 아니라 전체 이름이 나가요.
- 마우스를 올리면 전체 이름이 보여요. 폰에서 길게 누르면 메뉴 맨 위에 전체 이름이 나와요.
- 없는 파일은 점선 테두리에 취소선이고, 그 뒤에 "파일 없음"이 붙어요.
- `path:line` 인라인 코드, 그림·동영상 미리보기, 웹 링크는 칩으로 만들지 않아요.

## 새 화면을 만들 때

1. 이미 있는 컴포넌트(`SettingRow`, `Seg`, `Select`, `Modal`, `BottomSheet`, `SelectSheet`, `CloseButton`, `CopyButton`)로 만들 수 있는지 봐요.
2. 값은 토큰으로 써요. 새 토큰이 필요하면 다크 `:root`와 라이트 `html[data-theme="light"]`에 둘 다 넣어요.
3. 라이트·다크, 데스크톱·폰(640px 아래) 네 가지를 헤드리스로 찍어 봐요. 창을 띄우지 않아요.
