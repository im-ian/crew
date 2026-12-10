# 휴대폰 웹 알림(Web Push) 설계

> 상태: 결정됨(2026-11-30), 구현 중. React Native 앱 안([#414](https://github.com/im-ian/crew/pull/414)의 `mobile-rn.md`)은 취소했어요. 홈 화면 웹을 그대로 쓰면서, 닫혀 있을 때 알림만 Web Push로 더해요.

## 목표

- 휴대폰(홈 화면에 추가한 Crew 웹)이 닫혀 있어도 봇이 끝내거나 막히면 알림이 와요. 누르면 그 대화가 열려요.
- 오픈 소스 그대로: 저장소에 비밀 값이 없고, 계정·인증서를 우리가 나눠 줄 필요가 없어요.
- 알림 내용(본문 미리보기)은 푸시 서버(Apple·Google·Mozilla)가 읽을 수 없어요.
- 연결 방식(Tailscale, `tailscale whois`, 기기 토큰)은 그대로예요.

## 정한 것

| 항목 | 결정 |
| --- | --- |
| https | Web Push는 보안 컨텍스트(https)에서만 돼요. http 47823은 그대로 두고, Tailscale 이름 주소(`<Mac>.<tailnet>.ts.net`)에 **https를 47824로 더해요**. 설정 › 모바일의 **https(웹 알림용) 켜기**로 골라요 |
| 인증서 | `tailscale cert`로 받는 Let's Encrypt 인증서(90일). tailnet 관리 콘솔에서 **HTTPS Certificates**를 켜야 해요(켜졌는지는 `tailscale status --json`의 `CertDomains`). 인증서에는 Mac·tailnet 이름이 실려 공개 인증서 투명성 로그에 남아요 |
| VAPID 키 | 각 Mac의 데몬이 처음 쓸 때 P-256 키를 만들어 Crew 홈 `webpush-vapid.json`에 0600으로 둬요. 저장소·채팅에 비밀 없음 |
| 구독 | 기기마다 하나. `mobile-devices.json`의 그 기기 항목에 붙어요(기기 토큰으로 인증된 요청만). 연결 해제하면 같이 지워요 |
| 보내는 것 | `notify.rs`의 지금 판단(알림 켜기·대표 알림만·`finish_quiet`)을 거친 사건만: 봇이 끝냄·막힘, 루틴 실패 |
| 노트북을 보고 있을 때 | 데스크톱 창이 앞에 있고 활성이면 휴대폰 알림을 건너뛰어요(중복 방지) |
| 본문 미리보기 | 기본 켬, 기기별로 끌 수 있음. 봇의 마지막 말 앞부분(최대 200자). 질문 카드의 입력값·비밀 필드는 넣지 않아요. 페이로드는 RFC 8291(aes128gcm)로 그 기기의 키에 맞춰 암호화돼서 푸시 서버는 내용을 못 봐요 |
| 서비스 워커 | 푸시 전용 `/push-sw.js`: `push`와 `notificationclick`만. `fetch` 처리기·캐시가 없어 요청을 가로채지 않아요(아래) |

## 걸림돌

- **iOS**: 16.4 이상, **홈 화면에 추가한 웹 앱에서만** 돼요(Safari 탭은 안 됨). 권한 요청은 사용자가 누른 순간에만 할 수 있어요.
- **주소가 바뀌어요**: https 주소는 다른 출처라 iOS 홈 화면 앱은 저장소가 따로예요. 알림을 받을 휴대폰은 https 주소로 홈 화면에 **다시 추가**하고 연결 코드로 한 번 더 연결해요. http 주소의 기존 아이콘은 그대로 써도 돼요(알림만 없음).
- **IP 주소에는 인증서가 없어요**: https는 이름 주소에서만이에요. `100.x` 주소는 http 그대로예요.
- **데스크톱 창(Tauri WKWebView)에는 Push API가 없어요**: 창은 지금처럼 macOS 알림을 써요. 웹 알림은 휴대폰과 다른 컴퓨터의 브라우저용이에요. 이 Mac의 브라우저는 `http://127.0.0.1:47823`이 보안 컨텍스트라 https 없이도 돼요.

## 구조

```
봇 사건 → notify.rs 판단(알림 켜기·대표 알림만·finish_quiet)
        → 데스크톱 창이 활성이면 휴대폰은 건너뜀
        → 구독한 기기마다: 내용(제목·미리보기·대화 id) → aes128gcm 암호화(그 기기의 p256dh·auth)
        → VAPID(ES256 JWT, Mac의 키)로 서명 → 기기의 푸시 서비스 endpoint로 POST(https)
        → 휴대폰의 /push-sw.js가 알림 표시 → 누르면 /?chat=<봇 id>
```

### 데몬

- `webpush.rs`: VAPID 키 만들기·읽기, RFC 8291 암호화(ECDH P-256 → HKDF → AES-128-GCM, 레코드 하나), RFC 8292 VAPID 헤더, 보내기(시스템 `curl`로 POST, 404·410이면 그 구독을 지움). endpoint는 https이고 사용자·포트·IP가 없으며, 호스트가 Apple(`web.push.apple.com`)·FCM(`fcm.googleapis.com`)·Mozilla(`updates.push.services.mozilla.com`)·Windows(`notify.windows.com`과 그 하위)일 때만 보낸다.
- 명령(웹·창 공통, `web_dispatch`):
  - `web_push_key`: 공개 키(구독할 때 `applicationServerKey`).
  - `web_push_subscribe(subscription, preview)` / `web_push_unsubscribe`: 부른 기기(쿠키의 기기 토큰) 항목에 저장·삭제. 창(이 Mac)에서는 기기가 없으니 거절.
  - `web_push_test`: 부른 기기에 시험 알림.
  - `mobile_device_push(id, on)`: 데스크톱 기기 목록에서 기기별 알림 끄기·켜기(구독은 남기고 보내지 않음).
- https 47824: 설정이 켜져 있고 `CertDomains`에 이 Mac 이름이 있으면 `tailscale cert`로 Crew 홈에 인증서·키(0600)를 받고 그 이름 주소에 rustls 0.23으로 들어요. 시작할 때와 하루 한 번 다시 받아 바뀌면 바꿔 끼워요. 실패하면 https만 끄고 로그와 설정에 이유를 보여요. http 47823은 늘 그대로예요.

### 웹 UI

- 설정(휴대폰·브라우저): **이 기기 웹 알림** 켜기/끄기, 상태(켜짐·권한 거부·https 필요·이 브라우저는 지원 안 함·iOS는 홈 화면에 추가 필요), **미리보기 보이기**, **시험 알림 보내기**. 데몬의 알림 켜기·대표 알림만이 꺼져 있으면 그 아래라는 것을 적어요.
- 설정(데스크톱 창) › 모바일: **https(웹 알림용) 켜기**, 인증서 상태(콘솔에서 HTTPS Certificates가 꺼져 있으면 안내), https 주소. 연결된 기기마다 알림 켜짐/꺼짐 스위치.
- `/push-sw.js`: `push`(복호화된 JSON으로 알림), `notificationclick`(열린 창이 있으면 그 창으로, 없으면 `/?chat=<id>` 열기). `fetch`·`install` 캐시 없음, `Cache-Control: no-cache`로 내려보내요. 알림을 끄면 구독을 지우고 워커 등록도 해제해요.

### 서비스 워커를 다시 쓰는 이유

`mobile.md`가 서비스 워커를 고르지 않은 이유는 **옛 캐시로 옛 UI가 뜨는 위험**이었어요. 그 위험은 `fetch`를 가로채 캐시에서 답할 때만 생겨요. 이 워커는 `fetch` 처리기가 없고 캐시를 쓰지 않아서, 페이지와 API 요청은 지금처럼 그대로 네트워크로 가요. 테스트가 워커 코드에 `fetch` 처리기와 Cache API가 없음을 확인해요.

## 휴대폰에서 켜는 순서

1. (대호님, 한 번) Tailscale 관리 콘솔 › DNS › **HTTPS Certificates** 켜기.
2. Mac의 Crew 설정 › 모바일 › **https(웹 알림용) 켜기** → https 주소가 보여요.
3. 휴대폰 Safari로 https 주소를 열고 **공유 › 홈 화면에 추가**.
4. 홈 화면의 새 Crew를 열고 연결 코드로 연결.
5. 설정 › **이 기기 웹 알림** 켜기 → 권한 허용 → **시험 알림 보내기**.

## 테스트

- 암호화: RFC 8291 부록 A의 테스트 벡터로 같은 암호문이 나오는지.
- 발송 판단: 알림 꺼짐·대표 알림만·`finish_quiet`·데스크톱 창 활성·기기별 끔에서 보내지 않음.
- 구독 저장·삭제: 기기 항목에 붙고, 연결 해제·404/410에 지워짐.
- 워커: `fetch` 처리기·Cache API가 없음.
- 실제 휴대폰 수신은 앱 확인 필요.
