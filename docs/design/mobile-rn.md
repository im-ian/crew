# Crew 휴대폰 앱(React Native)과 모노레포 — 설계 초안

> 상태: 초안. 대호님 결정(2026-11-30)을 반영했어요: Expo 앱 + 웹 화면 그대로, iOS·Android 함께, 홈 화면 웹 계속 지원, `apps/mobile`만 더하는 npm workspaces, http + 앱 예외, 이름 Crew, OTA 없음. Crew는 오픈 소스라 **누구나 자기 폰에 설치해 자기 Mac에 붙일 수 있어야** 하고, iOS는 **각자 Xcode로 빌드해 설치**해요. 남은 결정은 [정할 것](#9-정할-것)에 있어요.

## 1. 요약

- **추천: RN(Expo) 껍데기 + WebView.** 휴대폰 앱은 지금처럼 Mac의 데몬이 내보내는 같은 웹 UI를 WebView로 띄워요. 네이티브는 연결(QR), 푸시 알림, 키보드·공유 같은 "웹으로는 안 되는 것"만 맡아요.
- 그래서 [mobile.md](../mobile.md)가 네이티브 앱을 고르지 않은 이유 두 가지가 거의 사라져요.
  - **화면 두 벌**: 화면은 지금 그대로 한 벌이에요. UI를 고치면 Mac이 업데이트될 때 휴대폰 화면도 같이 바뀌어요.
  - **서명·배포**: 앱은 얇은 껍데기라 자주 바뀌지 않아요. iOS는 각자 Xcode로 자기 팀(무료 Apple ID도 됨)·자기 번들 ID로 빌드해 깔고, Android는 우리가 서명한 APK를 GitHub Release로 누구나 받아요. 저장소에는 팀 ID·번들 ID·키 같은 값이 하나도 없어요.
- **푸시는 선택 기능.** 앱은 푸시 없이 모두 동작해요. 푸시는 자기 자격 증명을 넣은 사람만 켜져요(5.4).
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

- **평문 HTTP 허용**: Safari는 http 주소를 그냥 열지만, 앱은 OS에 허락을 받아야 해요. iOS는 Info.plist에 `NSAllowsArbitraryLoadsInWebContent`(WebView 안에서만), Android는 `network_security_config`에 tailnet 이름·주소의 cleartext를 허용해요. 내용은 지금처럼 Tailscale(WireGuard)이 암호화해요. (스토어에 내지 않으니 심사 문제는 없어요.)
- **쿠키 자리**: 홈 화면 웹 앱과 Safari가 쿠키를 따로 두듯, RN 앱도 자기 저장소를 따로 가져요. 앱에서 한 번 연결하면 돼요(그 뒤로는 지금처럼 1년, 열 때마다 연장).

### 데몬·web.rs에 더할 것(푸시를 켤 때만)

- `push_register(kind, token, key)`: 연결된 기기가 자기 푸시 주소(Expo 토큰이나 APNs 기기 토큰)와 본문 암호화 키를 알려 줘요. 기기 토큰으로 인증된 요청만 받고, `mobile-devices.json`의 그 기기 항목에 붙여 둬요. 연결 해제하면 같이 지워요.
- 알림을 보내는 곳: 데몬이 지금 OS 알림을 띄우는 자리(`notify.rs`의 `maybe_status_notify`, `routine_failed`)에서 같은 기준(알림 켜기, 대표 알림만 받기, `finish_quiet`)으로 골라 보내요(5.4).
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
| 푸시 알림(선택) | 봇이 끝냄·막힘·질문 카드·루틴 실패. 누르면 그 대화로. 자격 증명을 넣은 빌드에서만 | 안 됨(http라 Web Push 불가) |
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
| `release.yml` 또는 새 작업 | Android 서명 APK를 빌드해 Crew Release에 첨부(iOS는 각자 빌드라 CI는 빌드 확인만) | 같음 |
| `docs` | `docs/mobile.md`에 "앱으로 설치" 절, 이 설계 문서 | 경로 일괄 수정 |
| 봇 작업 습관 | `AGENTS.md`에 `apps/mobile` 한 줄 | `crates/crew/ui` → `packages/ui` 안내 |

## 5. 설치·배포·푸시

### 5.1 원칙

- **저장소에 비밀 값·개인 식별 값이 없어요.** Apple 팀 ID, 번들 ID 접두사, Expo 프로젝트 ID, Firebase 설정, 서명 키는 모두 각자의 로컬 설정 파일(`.gitignore`)이나 우리 CI Secrets에만 있어요. 저장소의 기본값으로 빌드하면 푸시 없는 앱이 나와요.
- **푸시 없이 완전히 동작해요.** 앱을 연 동안은 지금 웹과 같아요(아일랜드 알림·안 읽음 표시). 푸시는 닫혀 있을 때 알려 주는 덤이에요.
- **공유 바이너리에는 우리 비밀이 들어가지 않아요.** 남의 데몬이 우리 키를 가질 수 없으니, 공유 APK의 푸시는 비밀 없이 보낼 수 있는 길만 써요(5.4).

### 5.2 iOS: 각자 Xcode로 빌드해 설치

App Store·TestFlight에 올리지 않아요. 저장소를 받은 개발자가 자기 Mac의 Xcode로 빌드해 자기 폰에 깔아요.

| 계정 | 설치 유지 | 푸시 |
| --- | --- | --- |
| 무료 Apple ID(Personal Team) | **7일**. 7일마다 Xcode로 다시 설치. 앱은 3개까지 | **안 됨**. Personal Team은 Push Notifications 권한을 쓸 수 없어요 |
| 유료 Apple Developer Program(연 $99) | **1년** | 됨(자기 APNs 키) |

**네이티브 프로젝트**: `ios/`·`android/`는 커밋하지 않아요(Expo의 Continuous Native Generation). `npm run ios:prepare`가 `expo prebuild`로 만들고, 설정 플러그인이 Xcode 프로젝트의 빌드 설정을 `apps/mobile/ios.local.xcconfig`(커밋 안 함)에서 읽게 해요.

```
# apps/mobile/ios.local.xcconfig  (ios.local.example.xcconfig를 복사)
CREW_TEAM_ID = ABCDE12345             // Xcode › Settings › Accounts의 팀
CREW_BUNDLE_ID = com.example.crew     // 무료 계정은 남과 겹치지 않는 아무 값
CREW_PUSH = NO                        // 유료 팀이고 푸시를 켤 때만 YES
```

- `CREW_PUSH = NO`면 푸시 권한(`aps-environment`)을 넣지 않아요. 무료 팀이 그 권한 때문에 서명에 실패하지 않게 하려는 거예요.
- prebuild를 다시 해도 로컬 설정은 그대로 남아요(파일이 `ios/` 밖에 있음).

**설치 안내(새 문서 `docs/mobile-app.md`에 들어갈 순서)**

1. 준비: Xcode(최신), Xcode Command Line Tools, CocoaPods(`brew install cocoapods`), Node 20+. 폰은 USB나 같은 와이파이로 Mac에 연결.
2. `git clone` → `npm install`(저장소 루트).
3. `cp apps/mobile/ios.local.example.xcconfig apps/mobile/ios.local.xcconfig`, 팀 ID·번들 ID 적기.
4. `npm run ios:prepare --workspace apps/mobile` → `open apps/mobile/ios/Crew.xcworkspace`.
5. Xcode에서 기기를 고르고 Run. 처음이면 폰의 설정 › 개인정보 보호 및 보안 › **개발자 모드**를 켜고 재시동.
6. 무료 계정이면 폰의 설정 › 일반 › **VPN 및 기기 관리**에서 내 개발자 앱을 **신뢰**.
7. 앱을 열고 Mac의 Crew 설정 › 모바일 › **연결 코드 만들기**의 QR을 앱에서 찍거나 주소+코드를 넣어 연결(Tailscale은 휴대폰·Mac 모두 켜져 있어야 해요).
8. 무료 계정은 7일 뒤 앱이 안 열리면 5번을 다시 해요(데이터·연결은 남아요).

### 5.3 Android: 우리가 서명한 APK + 직접 빌드

- **배포**: Crew 릴리스와 함께 GitHub Release에 서명된 APK를 올려요(누구나 받아 설치, "알 수 없는 앱 설치" 허용 필요). 서명 키(keystore)는 우리 것 하나이고 CI Secrets에만 있어요. 키를 잃으면 업데이트 설치가 막히니 따로 보관해요.
- **업데이트**: 새 APK를 받아 덮어 설치(같은 키라 데이터 유지). 앱이 새 버전을 알려 주는 정도는 나중에.
- **직접 빌드**: `android.local.properties`(커밋 안 함)에 자기 applicationId·keystore 경로를 적고 `npm run android:build`. 우리 APK와 applicationId가 다르면 둘 다 깔 수 있어요.
- Play 스토어는 지금 범위 밖이에요.

### 5.4 푸시

**누가 무엇을 가져야 하나**

| 빌드 | 푸시 경로 | 필요한 것 | 비밀이 있는 곳 |
| --- | --- | --- | --- |
| 우리 APK(Android) | 데몬 → **Expo Push**(우리 Expo 프로젝트, enhanced security 끔) → FCM → 폰 | 사용자는 없음. 앱이 Expo 토큰을 받아 `push_register` | 우리: Firebase 서비스 계정을 Expo 프로젝트에(EAS). 사용자 데몬에는 비밀 없음 |
| 직접 빌드 iOS(유료 팀) | 데몬 → **APNs 직접**(자기 .p8 키) → 폰 **(추천)** / 또는 자기 Expo 프로젝트 | 자기 APNs 키(.p8, Key ID, 팀 ID) | 자기 Mac의 Crew 홈(0600). `crew mobile push-key set < AuthKey.p8` |
| 직접 빌드 Android | 자기 Expo 프로젝트(또는 끔) | 자기 Expo 계정·Firebase | 자기 Mac·자기 Expo |
| 무료 Apple ID iOS | 없음 | — | — |

**왜 이렇게 나누나**

- **Expo access token을 데몬에 넣을 수 없어요.** 공개 저장소의 데몬이 우리 토큰을 가지면 누구나 꺼내 쓸 수 있어요. 그래서 우리 APK는 Expo의 enhanced push security(보낼 때 access token 요구)를 **꺼야** 각자의 데몬이 보낼 수 있어요. 켜면 우리만 보낼 수 있어서 남의 데몬은 못 보내요.
- **꺼 두면**: Expo 토큰(`ExponentPushToken[…]`)을 아는 누구나 그 폰에 알림을 보낼 수 있어요. 토큰은 폰과 그 사람 Mac의 데몬(`mobile-devices.json`)에만 있고 Tailscale 안에서만 오가서, 훔치지 않는 한 남이 알 수 없어요. 대신 Expo 프로젝트의 발송 한도·남용 책임이 우리 계정에 걸려요. 남용이 보이면 그 토큰만 막을 수 없으니, 그때는 직접 빌드나 중계 서버로 옮겨요.
- **iOS 직접 빌드는 APNs 직접이 더 짧아요.** Expo 경유면 각자 Expo 계정, EAS 프로젝트, APNs 키 업로드, (enhanced security를 켜면) access token까지 필요해요. 직접 APNs는 Apple 키 하나를 자기 Mac에 넣으면 끝이고, 본문이 Expo를 거치지 않아요. 데몬의 APNs 보내기는 HTTP/2 + JWT 한 가지 코드예요.

**본문 미리보기(대호님 결정: 넣기)**

- 미리보기는 기기 설정에서 켜요(기본 켬, 끌 수 있음). 켜면 알림에 봇 이름 + 메시지 앞부분(최대 120자)이 나와요. 질문 카드의 입력값·비밀 필드는 절대 넣지 않아요.
- 그 글은 Expo(우리 APK) 또는 Apple(iOS)과 Google(FCM) 서버를 거쳐요. 줄이는 법:
  1. **본문 암호화(추천, 2단계)**: `push_register` 때 폰이 만든 키로 데몬이 본문을 암호화해 보내고, 앱이 받아서 풀어 보여 줘요. Android는 데이터 메시지를 앱이 받아 직접 알림을 띄우고, iOS는 Notification Service Extension이 풀어요. 그러면 Expo·Apple·Google에는 암호문만 지나가요.
  2. 암호화 전까지는 설정 화면에 "알림 내용이 Expo/Apple/Google 서버를 거쳐요"를 적고, 이름·사건만 보내는 선택지를 둬요.

**대안 비교(채택 안 함)**

| 안 | 이유 |
| --- | --- |
| 우리 중계 서버(우리 자격 증명으로 대신 발송) | 서버를 운영·보안해야 하고, 모든 사용자의 알림이 우리 서버를 지나요 |
| Expo enhanced security 켜고 우리 토큰 배포 | 공개 저장소에 비밀을 넣는 것과 같아요 |
| UnifiedPush(ntfy) | Android에서 비밀 없이 되지만 사용자가 ntfy 앱을 더 깔아야 해요. Expo 경로가 막히면 다음 후보 |

### 5.5 저장소에 남는 것·남지 않는 것

| 값 | 어디에 |
| --- | --- |
| 앱 이름 Crew, 기본 번들 ID 예시 `com.example.crew` | 저장소(예시 파일) |
| 우리 번들/applicationId `com.imian.crew.mobile` | CI 설정(공개 값이지만 직접 빌드가 겹치지 않게 저장소 기본값으로는 안 씀) |
| 우리 Android keystore와 암호 | GitHub Secrets |
| 우리 Expo 프로젝트 ID·Firebase 설정(`google-services.json`) | GitHub Secrets → CI 빌드 때만 파일로 |
| 개인의 팀 ID·번들 ID·APNs 키 | 각자 `ios.local.xcconfig`, 자기 Mac의 Crew 홈 |

## 6. 단계별 계획

| 단계 | 내용 | 대략 규모 | 대호님이 할 것 |
| --- | --- | --- | --- |
| 1 | 바탕: 루트 `package.json` workspaces, `apps/mobile` Expo 프로젝트, 로컬 설정 파일 구조, CI(`tsc`·테스트·`expo-doctor`) | 0.5~1일 | 없음 |
| 2 | 껍데기 MVP: 연결 화면(QR·주소+코드), WebView로 Mac UI, 끊김·Tailscale 안내, 평문 HTTP 예외(iOS·Android), safe area·키보드, 외부 링크. `docs/mobile-app.md` 설치 안내 | 3~4일 | 없음(직접 빌드 확인은 앱 확인 필요) |
| 3 | 다리: `packages/bridge`, 키보드·공유·Android 뒤로 가기·햅틱 | 1~2일 | 없음 |
| 4 | Android 서명 APK 자동화: Release에 APK 첨부 | 1일 | keystore 만들기(아래) |
| 5 | 푸시 공통: 데몬 `push_register`, `notify.rs`에서 같은 기준으로 고르기, 기기별 미리보기 설정 | 2일 | 없음 |
| 6 | 푸시 Android(우리 APK, Expo Push) | 2일 | Expo 계정·프로젝트, Firebase 프로젝트(아래) |
| 7 | 푸시 iOS(직접 빌드, APNs 직접) | 2~3일 | 없음(쓰는 사람이 자기 키) |
| 8 | 본문 암호화 | 2~3일 | 없음 |

1~3단계는 배포·푸시와 무관해서 결정 전에도 진행할 수 있어요.

### 대호님이 직접 할 것(해당 단계 전에)

비밀 값은 채팅에 붙이지 않아요. 파일이나 입력 프롬프트로 바로 GitHub Secrets에 넣어요.

- **Android 서명 키(4단계 전)**: `keytool -genkeypair -v -keystore crew-release.jks -alias crew -keyalg RSA -keysize 4096 -validity 36500` → `base64 -i crew-release.jks | gh secret set ANDROID_KEYSTORE --repo im-ian/crew`, `gh secret set ANDROID_KEYSTORE_PASSWORD --repo im-ian/crew`(프롬프트), `gh secret set ANDROID_KEY_PASSWORD …`. jks 파일은 안전한 곳에 백업.
- **Expo(6단계 전)**: expo.dev 계정, 프로젝트 하나(`crew-mobile`). 프로젝트 ID는 `gh secret set EXPO_PROJECT_ID`(공개 값이지만 직접 빌드 기본값과 섞지 않으려고). enhanced push security는 **끈 채로**.
- **Firebase(6단계 전)**: 프로젝트 하나, Android 앱(`com.imian.crew.mobile`) 등록 → `google-services.json`을 `gh secret set GOOGLE_SERVICES_JSON < google-services.json`. FCM v1 서비스 계정 키는 Expo 프로젝트에 올림(expo.dev 화면에서 파일 업로드 또는 `eas credentials`).

## 7. 위험

| 위험 | 영향 | 줄이는 법 |
| --- | --- | --- |
| 무료 Apple ID 7일 만료 | 일주일마다 다시 설치 | 문서에 명시. 유료 팀은 1년 |
| 평문 HTTP 예외 | (스토어에 안 내므로) 심사 문제 없음 | Tailscale이 암호화 |
| 우리 APK의 Expo Push(보안 끔) | 토큰을 훔친 사람이 알림을 보낼 수 있음, 남용 책임이 우리 Expo 계정 | 토큰은 폰·자기 Mac·Tailscale 안에만. 본문 암호화. 남용 시 UnifiedPush나 직접 빌드로 |
| 본문 미리보기가 외부 서버를 거침 | 메시지 앞부분 노출 | 기기별 끄기, 본문 암호화(8단계), 비밀 필드 제외 |
| Android keystore 분실 | 기존 사용자가 업데이트 못 함(삭제 후 재설치) | 백업 두 곳 |
| WebView 안 iOS 키보드 버릇 | 지금 웹과 같은 수준에서 출발 | 네이티브 설정으로 일부 개선 |
| Expo SDK 올리기 | 1년에 몇 번 업그레이드 | 껍데기가 얇아 영향 작음 |

## 8. 정한 것(2026-11-30)

| 항목 | 결정 |
| --- | --- |
| UI | (a) Expo 앱 + 웹 화면 그대로 |
| 플랫폼 | iOS + Android |
| iOS 설치 | 각자 Xcode로 빌드해 자기 폰에(무료 Apple ID 7일, 유료 1년). TestFlight·App Store 아님 |
| Android 배포 | 우리가 서명한 APK를 GitHub Release로 + 직접 빌드 안내 |
| 푸시 | 넣기, Expo Push 경유(우리 APK). 선택 기능 |
| 알림 내용 | 본문 미리보기까지 |
| OTA | 안 씀 |
| 모노레포 | `apps/mobile`만 더하기, npm workspaces |
| 연결 | http + 앱 예외 |
| 이름·ID | Crew, 우리 빌드는 `com.imian.crew.mobile` |
| 홈 화면 웹 | 계속 지원 |

## 9. 정할 것

1. **iOS 직접 빌드의 푸시 경로**: 데몬 → APNs 직접(추천, 단계 적고 Expo를 안 거침) / 각자 자기 Expo 프로젝트로 Expo Push(결정과 같은 경로, 대신 Expo 계정·APNs 키 업로드·토큰 관리가 각자 몫).
2. **우리 APK의 Expo Push를 enhanced security 끈 채로 쓰기**: 그대로 진행(추천, 비밀 없이 누구의 데몬이든 보냄) / 우리 APK는 푸시 없이 내고 직접 빌드만 푸시.
3. **본문 미리보기의 기본값**: 켬 + 암호화 단계(8단계)까지 진행(추천) / 켬, 암호화 없이 안내문만 / 기본 끔.
4. **Android 배포 범위**: GitHub Release APK만(추천) / Play 스토어도.
