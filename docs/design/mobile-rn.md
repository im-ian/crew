# Crew 휴대폰 앱(React Native)과 모노레포 — 설계 초안

> 상태: 초안, 코드 변경 없음. 대호님 결정이 필요한 것은 끝의 [정할 것](#8-정할-것)에 모았어요.

## 1. 요약

- **추천: RN(Expo) 껍데기 + WebView.** 휴대폰 앱은 지금처럼 Mac의 데몬이 내보내는 같은 웹 UI를 WebView로 띄워요. 네이티브는 연결(QR), 푸시 알림, 키보드·공유 같은 "웹으로는 안 되는 것"만 맡아요.
- 그래서 [mobile.md](../mobile.md)가 네이티브 앱을 고르지 않은 이유 두 가지가 거의 사라져요.
  - **화면 두 벌**: 화면은 지금 그대로 한 벌이에요. UI를 고치면 Mac이 업데이트될 때 휴대폰 화면도 같이 바뀌어요.
  - **서명·배포**: 앱으로 내보내는 것은 얇은 껍데기라 자주 바뀌지 않아요. Apple 팀(3Q67WDU8Z3)으로 TestFlight 내부 배포를 쓰면 심사 없이 깔 수 있어요.
- **연결은 지금과 똑같아요.** Tailscale(127.0.0.1과 Tailscale IPv4만), `tailscale whois` + 연결 코드로 받은 기기 토큰, `web.rs`의 디스패치(창의 `invoke`와 같은 명령). 데몬과 `web.rs`는 거의 그대로이고, 푸시를 넣을 때 명령 몇 개만 더해요.
- **모노레포는 나눠서.** 먼저 옮기지 않고 npm workspaces로 `apps/mobile`을 더하고, UI를 `packages/ui`로 옮기는 것은 앱이 자리 잡은 뒤 따로 해요.

## 2. 연결: 지금과 똑같이

| 항목 | 지금(홈 화면 웹) | RN 앱 |
| --- | --- | --- |
| 네트워크 | Tailscale. 데몬은 127.0.0.1과 Tailscale IPv4에서만 들음 | 같음. 휴대폰에 Tailscale 앱이 켜져 있어야 함 |
| 주소 | `http://<Mac>.<tailnet>.ts.net:47823` | 같음. 앱이 마지막 주소를 기억 |
| 사용자 확인 | 요청마다 `tailscale whois` | 같음(데몬이 함) |
| 기기 토큰 | 연결 코드로 받은 `crew_device` 쿠키(HttpOnly, 1년) | 같음. WebView(WKWebView)의 영구 쿠키 저장소에 들어감 |
| 연결 | QR을 카메라로 찍으면 Safari가 `?pair=` 주소로 열림 | 앱 안에서 QR을 찍어 같은 `?pair=` 주소를 WebView로 엶. 코드 직접 입력도 같음 |
| 명령 | `POST /api/invoke/<cmd>` (`web_dispatch.rs`) | 같음. WebView 안의 UI가 그대로 부름 |
| 파일·업로드 | `/api/file`(Range), `/api/upload` | 같음 |

달라지는 것은 휴대폰 쪽 두 가지예요.

- **평문 HTTP 허용**: Safari는 http 주소를 그냥 열지만, 앱은 OS에 허락을 받아야 해요. iOS는 Info.plist에 `NSAllowsArbitraryLoadsInWebContent`(WebView 안에서만), Android는 `network_security_config`에 tailnet 이름·주소의 cleartext를 허용해요. 내용은 지금처럼 Tailscale(WireGuard)이 암호화해요. (공개 App Store에 낼 때만 심사에서 이유를 물을 수 있어요. 내부 배포는 상관없어요.)
- **쿠키 자리**: 홈 화면 웹 앱과 Safari가 쿠키를 따로 두듯, RN 앱도 자기 저장소를 따로 가져요. 앱에서 한 번 연결하면 돼요(그 뒤로는 지금처럼 1년, 열 때마다 연장).

### 데몬·web.rs에 더할 것(푸시를 넣을 때만)

- `push_register(platform, token)`: 연결된 기기가 자기 푸시 토큰을 알려 줘요. 기기 토큰으로 인증된 요청만 받고, `mobile-devices.json`의 그 기기 항목에 붙여 둬요. 연결 해제하면 같이 지워요.
- 알림을 보내는 곳: 지금 창이 OS 알림을 띄우는 사건(완료·차단·루틴 실패·질문 카드)을 데몬에서 같은 기준으로 골라 APNs로 보내요(5장).
- 앱 껍데기가 UI에 알려 줄 것은 WebView의 `postMessage` 다리로만 주고받아요(3.3). 새 명령은 `push_register` 하나이고, 지금처럼 `/api/invoke`로 들어와요.

## 3. UI 방식 비교

### 3.1 세 안

| | (a) 껍데기 + WebView **(추천)** | (b) 네이티브 화면 새로 작성 | (c) 섞기 |
| --- | --- | --- | --- |
| 화면 | 지금 웹 UI 그대로(한 벌) | RN 컴포넌트로 다시(두 벌). 로직만 `packages/shared`로 공유 | 대화 목록·채팅만 네이티브, 나머지(설정·보관함·루틴 등)는 WebView |
| 처음 작업량 | 1~2주(푸시 포함) | 2~3달. 지금 UI는 TS/TSX 약 3.5만 줄, 컴포넌트 70개 | 1~1.5달 |
| 유지 비용 | 낮음. UI 수정은 지금처럼 한 곳 | 높음. 기능마다 데스크톱·모바일 두 번 | 중간. 경계에서 상태 맞추기가 계속 일 |
| UI 업데이트 | Mac이 업데이트되면 휴대폰 화면도 바로 같은 버전 | 앱을 새로 배포(또는 OTA)해야 함. 데몬과 버전 엇갈림 관리 필요 | 섞인 만큼 둘 다 |
| 키보드·스크롤 | 지금 웹과 같은 바탕. 네이티브 설정으로 일부 개선(아래) | 가장 좋음(네이티브 리스트·키보드) | 채팅은 좋아짐 |
| 푸시·백그라운드 | 됨(네이티브 껍데기가 받음) | 됨 | 됨 |
| 위험 | WebView 안 iOS 키보드 버릇은 남음 | 기능 공백 기간이 김, 두 UI가 어긋남 | 두 세계의 경계 버그 |

**(a)를 추천하는 이유**: 대호님이 원하는 것("홈 화면에 추가" 대신 진짜 앱으로 설치, 연결 방식 그대로)을 가장 적은 비용으로 줘요. 화면이 한 벌이라 지금까지 맞춰 온 휴대폰 화면 규칙(서랍·시트·밀어서 답장·safe area 등)이 그대로 살아요. 나중에 특정 화면이 정말 네이티브여야 하면 (c)로 한 화면씩 옮길 수 있어요.

### 3.2 (a)에서 껍데기가 맡는 것

| 기능 | 내용 | 웹으로는 |
| --- | --- | --- |
| 연결 | 첫 화면에서 QR 스캔(카메라) 또는 주소+코드. 연결한 Mac 주소를 기억, 여러 Mac은 나중에 | 카메라 앱 → Safari로 넘어감 |
| 푸시 알림 | 봇이 끝냄·막힘·질문 카드·루틴 실패. 누르면 그 대화로 | 안 됨(http라 Web Push 불가) |
| 끊김 화면 | Tailscale이 꺼져 있으면 "Tailscale 켜기" 버튼(앱 열기), Mac이 안 닿으면 다시 시도 | 브라우저 오류 화면 |
| 키보드 | WKWebView의 입력 보조 막대 숨김, `keyboardDisplayRequiresUserAction` 끔, 스크롤 튐 방지 설정 | `visualViewport`로 버팀(지금) |
| 공유 | 다른 앱에서 "Crew로 공유" → 봇 고르고 보내기(사진·링크·텍스트). 2단계 | 안 됨 |
| 링크 열기 | 외부 링크는 Safari로, 앱 안 링크는 WebView에 | 같은 탭에서 열림 |
| 햅틱·생체 잠금 | 밀어서 답장 햅틱, 원하면 Face ID로 앱 잠금 | 제한적 |

### 3.3 웹 ↔ 껍데기 다리

- UI는 지금 `window.__CREW_WEB__`로 웹 여부를 알아요. 앱 안에서는 껍데기가 `window.__CREW_SHELL__ = { version, platform }`을 먼저 넣어요.
- 주고받기는 `window.ReactNativeWebView.postMessage(JSON)` ↔ `window.dispatchEvent(new MessageEvent(...))` 한 통로. 메시지 종류는 `packages/bridge`에 타입으로 정해요(`openUrl`, `haptic`, `pushToken`, `openChat`, `share` …).
- UI는 기능이 있으면 쓰고 없으면 지금처럼 동작해요(feature detection). 그래서 껍데기가 옛 버전이어도, 홈 화면 웹으로 열어도 깨지지 않아요.

## 4. 모노레포 구조

### 4.1 목표 모습

```
crew/
├── package.json            # npm workspaces 루트 (새로)
├── Cargo.toml              # Rust workspace (그대로)
├── crates/crew/            # 데몬 + 데스크톱(Tauri) Rust 크레이트 (그대로)
├── apps/
│   └── mobile/             # Expo(RN) 껍데기 (새로)
├── packages/
│   ├── ui/                 # 지금 crates/crew/ui (2단계에서 옮김, 선택)
│   └── bridge/             # 웹↔껍데기 메시지 타입 (새로, 작음)
├── docs/  scripts/  .github/
```

- **Rust는 옮기지 않아요.** `crates/crew`를 `apps/desktop`으로 옮기면 Cargo 경로, `build.rs`의 UI 경로, Tauri 설정, 릴리스 워크플로, 봇 작업 폴더의 Cargo 캐시 정리(저장소별 `cargo-target`), 워크플로·스크립트의 경로 39곳과 여러 문서가 한꺼번에 바뀌는데 얻는 것이 이름뿐이에요.
- **UI 이동은 선택.** `crates/crew/ui` → `packages/ui`는 "Rust 크레이트 안에 웹 앱이 있는" 어색함을 없애지만, 바꿀 곳이 많아요: `tauri.conf.json`의 `frontendDist`·`beforeBuildCommand`, `build.rs`의 `ui/package.json` 감시·`npm install`, `release.yml`·`ci.yml`의 `working-directory`·캐시 경로, `docs/readme/render.sh`, `scripts/mobile-e2e`, `AGENTS.md`·`docs/*.md`. 앱이 자리 잡은 뒤 한 PR로 따로 해요.
- 껍데기(a)는 UI 코드를 import하지 않아요. 그래서 UI를 옮기든 말든 `apps/mobile`은 같은 날 시작할 수 있어요.

### 4.2 패키지 매니저

| | npm workspaces **(추천)** | pnpm |
| --- | --- | --- |
| 지금과 차이 | 이미 npm + `package-lock.json`. 루트에 `workspaces`만 더함 | lockfile·CI·`build.rs`의 `npm install`·설치 스크립트까지 바꿈 |
| Expo | 최근 Expo는 npm·pnpm·yarn 모노레포를 자동 인식 | 같음(`node-linker=hoisted` 필요할 수 있음) |
| React 버전 | (a)에서는 RN 앱이 UI를 import하지 않아 React 버전이 서로 묶이지 않음 | 같음 |

### 4.3 CI·릴리스·문서 영향

| 대상 | 1단계(옮기지 않음) | 2단계(UI 이동 시) |
| --- | --- | --- |
| `ci.yml` | `apps/mobile`의 `tsc`·테스트·`expo-doctor` 작업 하나 추가 | UI 작업의 경로 변경 |
| `release.yml` | 그대로(데스크톱만) | `working-directory`·캐시·`frontend-dist` 경로 |
| 새 `mobile-release.yml` | 태그 `mobile-vX.Y.Z` → iOS 빌드·TestFlight 업로드, Android APK/AAB | 같음 |
| `docs` | `docs/mobile.md`에 "앱으로 설치" 절, 이 설계 문서 | 경로 일괄 수정 |
| 봇 작업 습관 | `AGENTS.md`에 `apps/mobile` 한 줄 | `crates/crew/ui` → `packages/ui` 안내 |

## 5. 배포·업데이트·푸시

### 5.1 iOS

| 방식 | 내용 | 맞는 경우 |
| --- | --- | --- |
| **TestFlight 내부 테스트 (추천)** | 팀 3Q67WDU8Z3의 App Store Connect에 앱 등록 → 빌드 업로드 → 내부 테스터(대호님)는 심사 없이 설치. 빌드는 90일 뒤 만료라 그 안에 새 빌드를 올려야 함(워크플로로 자동화 가능) | 개인·팀 사용 |
| 개발/Ad Hoc 설치 | 기기 UDID 등록, 프로비저닝 1년. Xcode나 링크로 설치 | TestFlight를 원치 않을 때 |
| App Store 공개 | 심사(평문 HTTP·외부 서버 의존 설명 필요) | 다른 사람에게 배포할 때. 지금은 범위 밖 |

- 번들 ID 예: `com.imian.crew.mobile`(데스크톱 `com.imian.crew`와 구분).
- 빌드: EAS Build(Expo 클라우드)나 GitHub의 macOS 러너에서 `xcodebuild`. 인증서·프로비저닝은 Secrets로(데스크톱 서명과 같은 방식, [release.md](../release.md)).

### 5.2 Android

- 서명한 APK를 직접 설치(가장 간단) 또는 Play Console 내부 테스트.
- 푸시는 FCM이라 Firebase 프로젝트와 서비스 계정 키가 필요해요(5.4).

### 5.3 앱 업데이트

- **화면**: (a)에서는 Mac의 Crew가 업데이트되면 끝이에요. 휴대폰 앱은 다시 깔 필요 없어요.
- **껍데기**: 바뀌는 일이 드물어요(알림·다리 기능 추가 때). TestFlight 새 빌드 또는 Expo의 OTA(EAS Update, JS만 바꿀 때). OTA를 쓰면 Expo 서버를 거치니, 쓸지 말지는 정할 것에 넣었어요.
- **버전 엇갈림**: 다리 메시지는 기능 확인 방식이라 껍데기·UI 어느 쪽이 먼저 바뀌어도 깨지지 않게 해요.

### 5.4 푸시 알림

지금은 휴대폰에 알림이 없어요(http 웹 앱은 Web Push를 못 받아요). 앱이 되면 가장 크게 얻는 것이에요.

```
봇 사건(완료·막힘·질문·루틴 실패)
  → 데몬이 알림 대상인지 판단(노트북 창과 같은 규칙, '대표만 알림' 포함)
  → 연결된 휴대폰의 푸시 토큰으로
  → APNs(iOS) / FCM(Android)   ← Mac에서 인터넷으로 직접
  → 휴대폰 알림 → 누르면 앱이 그 대화를 엶
```

| 경로 | 내용 | 장단 |
| --- | --- | --- |
| **데몬 → APNs 직접 (추천, iOS)** | 팀의 APNs 인증 키(.p8, Key ID, 팀 ID)를 Mac의 Crew 홈에 0600으로 둠. 데몬이 HTTP/2로 `api.push.apple.com`에 보냄 | 중간 서버 없음. 키 관리가 Mac에 |
| 데몬 → FCM 직접 (Android) | Firebase 서비스 계정 키를 Mac에 둠 | 같음 |
| Expo Push 서비스 | 데몬이 Expo 서버에 보내면 Expo가 APNs/FCM으로 | 가장 쉬움. 대신 알림 내용이 Expo를 거침 |

- **내용**: 기본은 봇 이름과 사건만("리뷰어가 끝냈어요"). 메시지 본문 미리보기는 켜는 사람만(알림은 Apple·Google 서버를 거치기 때문).
- **조건**: Mac이 깨어 있고 인터넷에 닿아야 해요(지금 연결과 같은 전제). Tailscale이 꺼진 휴대폰도 알림은 받아요(APNs는 인터넷 경로). 누른 뒤 화면을 보려면 Tailscale이 켜져 있어야 해요.
- **노트북을 보고 있을 때**: 창이 앞에 떠 있으면 휴대폰 알림을 건너뛰는 옵션(중복 알림 방지).

## 6. 단계별 계획

| 단계 | 내용 | 대략 규모 |
| --- | --- | --- |
| 0 | 결정(8장) | — |
| 1 | 모노레포 바탕: 루트 `package.json` workspaces, `apps/mobile` Expo 프로젝트 생성, CI 작업 추가. 기존 경로 그대로 | 0.5~1일 |
| 2 | 껍데기 MVP: 연결 화면(QR·주소+코드), WebView로 Mac UI 열기, 끊김·Tailscale 안내 화면, 평문 HTTP 허용, safe area·키보드 설정, 외부 링크. 내부 TestFlight 첫 빌드 | 3~4일 |
| 3 | 다리: `packages/bridge`, UI의 기능 확인, 햅틱·링크·알림에서 대화 열기 | 1~2일 |
| 4 | iOS 푸시: 데몬 `push_register`·APNs 보내기, 알림 설정(내용·노트북 보고 있을 때), 테스트 | 3~5일 |
| 5 | 배포 자동화: `mobile-release.yml`, TestFlight 90일 갱신, 문서(`docs/mobile.md` 앱 설치 절) | 1~2일 |
| 6 | Android(선택): cleartext 설정, FCM, APK 서명·배포 | 3~4일 |
| 7 | 공유 확장(선택): 다른 앱에서 Crew로 보내기 | 2~3일 |
| 8 | UI를 `packages/ui`로 이동(선택) | 1~2일(경로·CI·문서) |

iOS만, 푸시 포함 1~5단계가 대략 **2주**예요. 홈 화면 웹 방식은 그대로 두니, 언제든 앱 없이도 쓸 수 있어요.

## 7. 위험

| 위험 | 영향 | 줄이는 법 |
| --- | --- | --- |
| 평문 HTTP 허용 | 공개 App Store 심사에서 질문 | 내부 배포만. 필요해지면 Tailscale HTTPS 인증서(`tailscale cert`)로 데몬이 https를 받게(연결 방식의 큰 변경이라 별도 결정) |
| WebView 안 iOS 키보드 버릇 | 지금 웹과 같은 수준에서 출발 | 네이티브 설정으로 일부 개선, 남는 것은 지금 쓰는 `visualViewport` 보정 그대로 |
| TestFlight 90일 만료 | 갱신을 잊으면 앱이 안 열림 | 워크플로가 주기적으로 새 빌드 업로드, 만료 전 알림 |
| APNs 키를 Mac에 둠 | 키가 새면 남이 이 앱에 알림을 보낼 수 있음 | 0600 파일, 앱 전용 키, 언제든 폐기·재발급 |
| 푸시 내용이 외부 서버를 거침 | 메시지 내용 노출 | 기본은 이름·사건만, 본문은 켜는 사람만 |
| Expo SDK 올리기 | 1년에 몇 번 RN·Expo 업그레이드 | 껍데기가 얇아 영향 작음. 버전 고정 후 필요할 때만 |
| 두 앱 툴체인(Xcode·Android SDK) | CI 시간·설정 | iOS 먼저, Android는 선택 |

## 8. 정할 것

1. **UI 방식**: (a) 껍데기 + WebView(추천) / (b) 네이티브로 새로 / (c) 섞기.
2. **플랫폼**: iOS만 먼저(추천) / iOS + Android 함께.
3. **iOS 배포**: TestFlight 내부(추천) / Ad Hoc·개발 설치 / App Store 공개.
4. **푸시**: 넣기(추천) / 나중에. 넣는다면 경로: 데몬 → APNs 직접(추천) / Expo Push.
5. **알림 내용**: 이름·사건만(추천) / 본문 미리보기까지.
6. **OTA 업데이트(EAS Update)**: 안 씀(추천, 화면은 어차피 Mac에서 옴) / 씀.
7. **모노레포**: 지금은 옮기지 않고 `apps/mobile`만 더함(추천) / UI를 `packages/ui`로 바로 옮김. 패키지 매니저: npm workspaces(추천) / pnpm.
8. **HTTP 유지**: 지금처럼 http + 앱 예외(추천, 연결 방식 그대로) / Tailscale 인증서로 https로 바꾸기(별도 작업).
9. **번들 ID·이름**: `com.imian.crew.mobile`, 앱 이름 "Crew"(추천) / 다른 이름.
10. **홈 화면 웹**: 앱과 함께 계속 지원(추천) / 앱만.
