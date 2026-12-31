# 릴리스와 macOS 서명

`vX.Y.Z` 태그를 올리면 Release 워크플로(`.github/workflows/release.yml`)가 Apple Silicon·Intel DMG, 업데이터 아카이브와 서명, `latest.json`을 GitHub Release에 올려요. 버전 맞추기와 업데이터 서명 키(`TAURI_SIGNING_PRIVATE_KEY`)는 [개발](development.md#패키징과-릴리스)에 있어요.

## Developer ID 서명과 공증

environment `release`에 아래 여섯 개가 **모두** 있어야 태그 릴리스가 Apple Developer ID로 서명하고 Apple 공증을 받아요. **하나도 없거나 일부만** 있으면 그 릴리스는 멈춰요. 일부만 있으면 빠진 이름을 알려 줘요. 서명 없는 앱은 태그로 나가지 않아요. 개발 중인 맥에서 `scripts/build-macos.sh`는 이 Secrets 없이 ad-hoc으로 빌드해요.

| Secret | 값 |
| --- | --- |
| `APPLE_CERTIFICATE` | Developer ID Application 인증서 `.p12`를 base64로 |
| `APPLE_CERTIFICATE_PASSWORD` | `.p12`를 내보낼 때 정한 암호 |
| `APPLE_SIGNING_IDENTITY` | `Developer ID Application: 이름 (3Q67WDU8Z3)` |
| `APPLE_API_ISSUER` | App Store Connect API의 Issuer ID |
| `APPLE_API_KEY` | App Store Connect API 키의 Key ID |
| `APPLE_API_KEY_P8` | 그 키의 `AuthKey_<Key ID>.p8` 파일 내용 |

서명할 때 워크플로는 이렇게 해요.

1. 인증서를 이 작업만의 임시 키체인에 넣어요. 작업이 끝나면(실패해도) 지워요.
2. Tauri가 앱을 hardened runtime으로 서명하고, 공증을 받아 staple한 뒤, 그 앱으로 DMG와 업데이터 아카이브를 만들어요. 앱 안의 Mach-O는 `Contents/MacOS/crew` 하나예요. 데몬도 같은 바이너리(`crew daemon`)라 같이 서명돼요. entitlements는 쓰지 않아요.
3. DMG를 서명하고 공증·staple해요(`scripts/notarize-dmg.sh`). 공증이 `Accepted`인데 staple이 티켓을 아직 못 찾으면(Error 65) staple만 여섯 번까지, 모두 7분 30초를 기다리며 다시 해요.
4. 앱, DMG, 업데이터 아카이브 속 앱을 다시 확인해요. Developer ID 서명, hardened runtime, 번들 안 모든 Mach-O의 서명, staple, Gatekeeper(`spctl`)를 봐요. 하나라도 틀리면 Release에 올리지 않아요.
5. Release 안내에서 "서명 안 됨, `xattr`" 문구를 빼요. 업데이터 서명과 `latest.json` 확인은 서명 여부와 상관없이 그대로 해요.

### 키 만들기

**Developer ID Application 인증서 (.p12)**

1. Mac의 키체인 접근 › 인증서 지원 › 인증 기관에서 인증서 요청을 골라, 이메일을 넣고 "디스크에 저장됨"으로 `.certSigningRequest`를 만들어요.
2. [developer.apple.com › Certificates](https://developer.apple.com/account/resources/certificates/list)에서 **+** › **Developer ID Application**을 고르고, 위 요청 파일을 올려 `.cer`를 받아요. 받은 파일을 열면 키체인에 들어가요.
3. 키체인 접근 › 로그인 › 내 인증서에서 `Developer ID Application: 이름 (3Q67WDU8Z3)`을 펼쳐 개인 키와 함께 선택하고, **내보내기**로 `.p12`를 만들어요. 이때 정한 암호가 `APPLE_CERTIFICATE_PASSWORD`예요.
4. 서명 이름을 확인해요. 출력의 따옴표 안이 `APPLE_SIGNING_IDENTITY`예요.

   ```sh
   security find-identity -v -p codesigning | grep "Developer ID Application"
   ```

**App Store Connect API 키 (.p8)**

1. [App Store Connect › 사용자 및 액세스 › 통합 › App Store Connect API](https://appstoreconnect.apple.com/access/integrations/api)에서 팀 키를 만들어요. 역할은 **Developer**면 공증에 충분해요.
2. `AuthKey_<Key ID>.p8`을 받아요. 한 번만 받을 수 있어요.
3. 같은 화면의 **Issuer ID**와 키의 **Key ID**를 적어 둬요.

### Secrets 넣기

값은 파일이나 입력 프롬프트에서 읽게 해요. 채팅이나 셸 기록에 붙이지 않아요. `gh secret set 이름`을 값 없이 실행하면 화면에 보이지 않는 입력을 받아요.

```sh
repo=im-ian/crew
env=release
base64 -i DeveloperID.p12 | gh secret set APPLE_CERTIFICATE --env "$env" --repo "$repo"
gh secret set APPLE_CERTIFICATE_PASSWORD --env "$env" --repo "$repo"   # 프롬프트에 암호
gh secret set APPLE_SIGNING_IDENTITY --env "$env" --repo "$repo"       # 프롬프트에 Developer ID Application: 이름 (3Q67WDU8Z3)
gh secret set APPLE_API_ISSUER --env "$env" --repo "$repo"             # 프롬프트에 Issuer ID
gh secret set APPLE_API_KEY --env "$env" --repo "$repo"                # 프롬프트에 Key ID
gh secret set APPLE_API_KEY_P8 --env "$env" --repo "$repo" < AuthKey_XXXXXXXXXX.p8
gh secret list --env "$env" --repo "$repo"                             # 여섯 개 이름이 보이는지
```

넣은 뒤에는 `.p12`와 `.p8`을 안전한 곳에 두거나 지워요. `.p8`은 다시 받을 수 없으니 잃어버리면 키를 새로 만들어 `APPLE_API_KEY`·`APPLE_API_KEY_P8`을 바꿔요.

### 보호된 environment와 키 교체

시크릿을 읽는 작업은 `build`뿐이고, 이 작업만 environment `release`에서 돌아요. 태그를 올리면 `frontend`는 시크릿 없이 바로 돌고, `build`의 두 작업(Apple Silicon·Intel)은 GitHub Actions에서 im-ian이 **승인 버튼**을 누를 때까지 함께 기다려요. 승인은 한 번이에요. 릴리스를 올리는 작업(`release`)은 `GITHUB_TOKEN`만 쓰므로 이 environment에 넣지 않아요.

시크릿은 이 environment에 둬요. 저장소 시크릿으로 남아 있으면, 이 environment를 쓰지 않는 다른 워크플로가 그 값을 읽을 수 있어요. 위 여섯 개와 업데이터 키 `TAURI_SIGNING_PRIVATE_KEY`, `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`, 이렇게 여덟 개를 environment로 복사한 뒤 저장소 사본을 지워요. 복사하기 전에는 승인 뒤에 저장소 시크릿으로 넘어가므로, 승인만으로는 그 틈이 닫히지 않아요. 값은 API로 다시 읽을 수 없으니, 가진 사람만 복사할 수 있어요.

키를 바꿀 때도 environment의 그 이름만 다시 넣고, 저장소에 같은 이름이 남아 있으면 지워요.

- Apple 인증서나 `.p8`은 위의 "키 만들기"로 새로 만들어요. `.p8`은 다시 받을 수 없어요.
- 업데이터 키는 `TAURI_SIGNING_PRIVATE_KEY`와 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`를 바꾸고, 그 공개 키를 `crates/crew/tauri.conf.json`의 `plugins.updater.pubkey`에 같은 버전으로 넣어요. 이미 설치된 앱은 빌드에 들어 있던 공개 키로 업데이트를 확인하므로, 새 키로 서명한 업데이트는 그 공개 키가 들어 있는 버전부터 받아요.

### 확인

- 다음 릴리스 로그의 "Check macOS signing secrets" 단계에 `macOS signing: signed`가 나와요. `unsigned`이거나 일부만 있으면 그 단계가 릴리스를 멈춰요. 일부만 있으면 빠진 이름을 대요.
- 공증은 키를 넣은 뒤 첫 릴리스에서 처음 실제로 돌아요. 그 실행에서 "Notarize disk image + verify signatures" 단계가 통과하는지 봐요.
- 받은 DMG에서 확인하려면 `spctl -a -vv -t open --context context:primary-signature Crew_*.dmg`와 `spctl -a -vv /Applications/Crew.app`이 `accepted`, `source=Notarized Developer ID`를 보여요.

### 앱 번들 ID

앱 번들 ID(`tauri.conf.json`의 `identifier`)는 `com.imian.crew`예요. 0.15.1까지는 `dev.jthefloor.crew`였어요. macOS는 권한(TCC)·알림 설정을 번들 ID와 팀(3Q67WDU8Z3)으로 묶어서, 이 값은 사용자가 적은 지금 한 번 바꾸고 다시 바꾸지 않아요. 문자열로 쓰이는 곳은 `tauri.conf.json`과 `scripts/install-macos.sh`(`expected_bundle_id`와 옛 ID를 받아 주는 `legacy_bundle_id`)뿐이고, 알림은 `osascript`로 보내서 Crew의 번들 ID와 무관해요.

- **0.15.1 → 다음 버전으로 업데이트할 때** macOS가 새 앱으로 보고 알림 허용·파일 접근 같은 권한을 한 번 다시 물을 수 있어요. 앞의 허용은 옛 ID에 남아 있어서 옮겨지지 않아요(시스템 설정 › 알림·개인정보 보호 및 보안에 옛 항목이 남을 수 있고, 지워도 돼요).
- **화면 설정은 옮겨요.** 테마·글꼴·마지막 대화 같은 창 설정(`localStorage`)은 WebKit이 번들 ID별 폴더(`~/Library/WebKit/<ID>/WebsiteData/…`)에 두어서, 새 ID로 처음 뜰 때 창이 만들어지기 전에 옛 폴더를 새 폴더로 **복사**해요(`webview_data.rs`). 옮기지 않고 복사하니 옛 폴더는 그대로 남고, 새 폴더가 비어 있을 때만, 한 번만(`~/Library/Application Support/crew/webkit-carried-dev.jthefloor.crew`) 해요. 실패해도 앱은 떠요(다음 실행에 다시 해 봐요). macOS 27에서 이 경로(`WebsiteData/Default/<해시>/<해시>/LocalStorage/localstorage.sqlite3`)를 직접 확인했고, 옛 macOS의 `WebsiteData/LocalStorage/…`도 폴더째 복사해서 같이 따라와요.
- **그대로인 것**: 봇·대화·루틴·메모리는 `~/Library/Application Support/crew`에 있어서 번들 ID와 무관해요.
- **옮겨지지 않는 것**: macOS 권한·알림 허용(위), `~/Library/Preferences/<옛 ID>.plist`(창 위치 같은 네이티브 상태), 캐시, 옛 앱을 로그인 항목에 넣어 두었다면 그 항목.
- 앱 안 업데이터는 같은 경로의 `Crew.app`을 바꾸는 방식이고 번들 ID를 확인하지 않아서, 0.15.1(옛 ID)에서 새 ID 앱으로도 그대로 넘어가요. `install-macos.sh`는 옛 ID와 새 ID 둘 다 받고, 옛 ID 앱을 덮어쓰면 권한을 다시 물을 수 있다고 알려 줘요.

### 서명으로 바뀐 뒤

- macOS는 서명이 바뀐 앱을 다른 앱처럼 볼 수 있어요. 서명된 첫 버전으로 업데이트하면 알림 같은 권한을 한 번 다시 물을 수 있어요.
- 앱 안 업데이터는 Tauri 업데이터 서명으로 확인해서, ad-hoc 버전에서 서명된 버전으로도 그대로 업데이트돼요.
- 0.15.1부터 서명·공증된 릴리스가 나가서 README 설치 절의 `xattr` 안내와 `scripts/install-macos.sh`의 quarantine 제거는 정리했어요. README는 0.15.0 이하를 직접 받는 경우에만 `xattr`을 한 줄로 남겨요. 설치 스크립트는 `releases/latest`만 받으니 지금은 늘 서명본이고, 받은 앱이 Gatekeeper(`spctl --assess --type execute`)에서 `source=Notarized Developer ID`로 통과하는지 기존 앱을 바꾸기 전과 설치한 뒤에 확인해요. 통과하지 못하면(서명 없이 나간 릴리스가 `latest`가 된 경우) 이유를 말하고 멈춰요.
- environment `release`의 서명 시크릿(저장소에 남은 사본이 있으면 그 사본까지)을 지우면 다음 태그 릴리스는 서명 없이 나가지 않고 멈춰요. 로컬 `scripts/build-macos.sh`만 ad-hoc으로 빌드해요.
