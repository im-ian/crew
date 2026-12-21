//! Web Push for a paired phone's home-screen Crew (docs/design/web-push.md).
//!
//! Each Mac makes its own VAPID key the first time it is needed and keeps it
//! in the Crew home, readable by this user only: nothing secret lives in the
//! repository. A notification is encrypted for the one browser that
//! subscribed (RFC 8291, aes128gcm), so the push service carrying it (Apple,
//! Google, Mozilla) cannot read it, and is signed with this Mac's key
//! (RFC 8292) so the service knows which server sends it.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes128Gcm, Nonce};
use anyhow::{anyhow, bail, Context};
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use base64::Engine;
use hkdf::Hkdf;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use p256::elliptic_curve::sec1::ToEncodedPoint;
use p256::{PublicKey, SecretKey};
use serde::{Deserialize, Serialize};
use sha2::Sha256;

/// The record size written in the header. One record holds the whole
/// message: a push service takes at most 4 KB.
const RECORD_SIZE: u32 = 4096;
/// Most plaintext one notification carries, leaving room for the header and
/// the tag under the 4 KB a push service accepts.
pub const MAX_PLAINTEXT: usize = 3000;
/// How long a push service keeps a notification for a phone that is off.
const TTL_SECS: u64 = 24 * 60 * 60;
/// Who sends, for the push service's records. Not a secret.
const SUBJECT: &str = "https://github.com/im-ian/crew";

/// One browser's subscription: where to send, and its keys.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Subscription {
    pub endpoint: String,
    /// The browser's P-256 public key, base64url (uncompressed point).
    pub p256dh: String,
    /// The browser's 16-byte auth secret, base64url.
    pub auth: String,
}

/// The push services of Safari, Chrome and Edge's FCM, Firefox, and
/// Windows, and the hosts under them.
const PUSH_SERVICES: &[&str] = &[
    "push.apple.com",
    "fcm.googleapis.com",
    "android.googleapis.com",
    "push.services.mozilla.com",
    "notify.windows.com",
];

/// `https://host/…` → `host`, lower case. A user, a port, or an IP is
/// refused, so the VAPID audience stays `https://host`.
fn push_host(endpoint: &str) -> Option<String> {
    if endpoint.len() > 2048 {
        return None;
    }
    let rest = endpoint.strip_prefix("https://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains('@') || authority.contains(':') {
        return None;
    }
    if authority.parse::<std::net::IpAddr>().is_ok() {
        return None;
    }
    let host = authority.trim_end_matches('.').to_ascii_lowercase();
    (!host.is_empty()).then_some(host)
}

impl Subscription {
    /// A subscription whose keys and address can be used. Only the browsers'
    /// own push services, over https, with no user, port, or IP: the daemon
    /// posts to this address, and a connected device must not point it
    /// anywhere else.
    pub fn check(&self) -> anyhow::Result<()> {
        let Some(host) = push_host(&self.endpoint) else {
            bail!("a push endpoint is an https address of a known push service");
        };
        if !PUSH_SERVICES.iter().any(|s| host == *s || host.ends_with(&format!(".{s}"))) {
            bail!("{host} is not a browser's push service");
        }
        let key = B64.decode(self.p256dh.trim_end_matches('=')).context("p256dh")?;
        PublicKey::from_sec1_bytes(&key).map_err(|_| anyhow!("p256dh is not a P-256 key"))?;
        let auth = B64.decode(self.auth.trim_end_matches('=')).context("auth")?;
        if auth.len() != 16 {
            bail!("auth is 16 bytes");
        }
        Ok(())
    }
}

/// This Mac's VAPID key pair, stored as base64url.
#[derive(Serialize, Deserialize)]
struct StoredKey {
    private: String,
    public: String,
}

static KEY: Mutex<Option<SecretKey>> = Mutex::new(None);

fn key_path() -> PathBuf {
    crate::paths::home_dir().join("webpush-vapid.json")
}

fn public_bytes(key: &SecretKey) -> Vec<u8> {
    key.public_key().to_encoded_point(false).as_bytes().to_vec()
}

/// This Mac's VAPID key, made and saved (0600) the first time.
fn vapid_key() -> anyhow::Result<SecretKey> {
    let mut held = KEY.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(key) = held.as_ref() {
        return Ok(key.clone());
    }
    let path = key_path();
    let key = match std::fs::read(&path) {
        Ok(raw) => {
            let stored: StoredKey = serde_json::from_slice(&raw).context("read the web push key")?;
            SecretKey::from_slice(&B64.decode(stored.private)?).map_err(|_| anyhow!("bad web push key"))?
        }
        Err(_) => {
            let key = loop {
                // A random scalar outside the curve's order is refused; try again.
                if let Ok(k) = SecretKey::from_slice(&crate::web::random_bytes(32)?) {
                    break k;
                }
            };
            let stored = StoredKey {
                private: B64.encode(key.to_bytes()),
                public: B64.encode(public_bytes(&key)),
            };
            crate::paths::ensure_home()?;
            write_private(&path, &serde_json::to_vec_pretty(&stored)?)?;
            key
        }
    };
    *held = Some(key.clone());
    Ok(key)
}

/// Write a file only this user can read. The temp name is not followed.
pub(crate) fn write_private(path: &std::path::Path, bytes: &[u8]) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    crate::paths::write_atomic(path, bytes)?;
    Ok(())
}

/// The public key a browser subscribes with (`applicationServerKey`).
pub fn public_key() -> anyhow::Result<String> {
    Ok(B64.encode(public_bytes(&vapid_key()?)))
}

/// RFC 8291: `plain` encrypted for the browser with public key `ua_public`
/// and auth secret `auth`, from the one-off key `local` and `salt`, as the
/// aes128gcm body (RFC 8188) with a single record.
pub fn encrypt(
    plain: &[u8],
    ua_public: &[u8],
    auth: &[u8],
    local: &SecretKey,
    salt: &[u8; 16],
) -> anyhow::Result<Vec<u8>> {
    let ua = PublicKey::from_sec1_bytes(ua_public).map_err(|_| anyhow!("bad browser key"))?;
    let as_public = public_bytes(local);
    let shared = p256::ecdh::diffie_hellman(local.to_nonzero_scalar(), ua.as_affine());

    // IKM = HKDF(auth, ecdh, "WebPush: info" 0 ua_public as_public, 32)
    let mut info = Vec::with_capacity(14 + 65 + 65);
    info.extend_from_slice(b"WebPush: info\0");
    info.extend_from_slice(ua_public);
    info.extend_from_slice(&as_public);
    let mut ikm = [0u8; 32];
    Hkdf::<Sha256>::new(Some(auth), shared.raw_secret_bytes().as_slice())
        .expand(&info, &mut ikm)
        .map_err(|_| anyhow!("hkdf"))?;

    let prk = Hkdf::<Sha256>::new(Some(salt), &ikm);
    let mut cek = [0u8; 16];
    let mut nonce = [0u8; 12];
    prk.expand(b"Content-Encoding: aes128gcm\0", &mut cek).map_err(|_| anyhow!("hkdf"))?;
    prk.expand(b"Content-Encoding: nonce\0", &mut nonce).map_err(|_| anyhow!("hkdf"))?;

    // One record, the last: the content and then the 0x02 delimiter.
    let mut record = Vec::with_capacity(plain.len() + 1);
    record.extend_from_slice(plain);
    record.push(2);
    let sealed = Aes128Gcm::new_from_slice(&cek)
        .map_err(|_| anyhow!("aes"))?
        .encrypt(Nonce::from_slice(&nonce), record.as_slice())
        .map_err(|_| anyhow!("aes-gcm"))?;

    let mut body = Vec::with_capacity(16 + 4 + 1 + 65 + sealed.len());
    body.extend_from_slice(salt);
    body.extend_from_slice(&RECORD_SIZE.to_be_bytes());
    body.push(as_public.len() as u8);
    body.extend_from_slice(&as_public);
    body.extend_from_slice(&sealed);
    Ok(body)
}

/// The origin a push endpoint belongs to: VAPID's `aud`.
fn audience(endpoint: &str) -> anyhow::Result<String> {
    let rest = endpoint.strip_prefix("https://").ok_or_else(|| anyhow!("not https"))?;
    let host = rest.split('/').next().unwrap_or_default();
    if host.is_empty() {
        bail!("no host in the push endpoint");
    }
    Ok(format!("https://{host}"))
}

/// RFC 8292: the `Authorization` header for `endpoint`, valid for 12 hours.
pub fn vapid_header(endpoint: &str, key: &SecretKey, now: u64) -> anyhow::Result<String> {
    let header = B64.encode(br#"{"typ":"JWT","alg":"ES256"}"#);
    let claims = serde_json::json!({
        "aud": audience(endpoint)?,
        "exp": now + 12 * 60 * 60,
        "sub": SUBJECT,
    });
    let claims = B64.encode(serde_json::to_vec(&claims)?);
    let signing = format!("{header}.{claims}");
    let signature: Signature = SigningKey::from(key.clone()).sign(signing.as_bytes());
    let jwt = format!("{signing}.{}", B64.encode(signature.to_bytes()));
    Ok(format!("vapid t={jwt}, k={}", B64.encode(public_bytes(key))))
}

/// What a push service said about one notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sent {
    Delivered,
    /// The subscription is gone (404/410): forget it.
    Gone,
    Failed,
}

pub fn sent_from_status(code: u16) -> Sent {
    match code {
        200..=299 => Sent::Delivered,
        404 | 410 => Sent::Gone,
        _ => Sent::Failed,
    }
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// What is encrypted for a device. A live secret's value is masked first.
pub fn plaintext(payload: &serde_json::Value) -> anyhow::Result<Vec<u8>> {
    let mut payload = payload.clone();
    crate::secrets::redact_json(&mut payload);
    Ok(serde_json::to_vec(&payload)?)
}

/// Encrypt `payload` for `sub` and post it to its push service.
pub fn send(sub: &Subscription, payload: &serde_json::Value) -> anyhow::Result<Sent> {
    sub.check()?;
    let mut plain = plaintext(payload)?;
    if plain.len() > MAX_PLAINTEXT {
        bail!("notification too long ({} bytes)", plain.len());
    }
    let ua_public = B64.decode(sub.p256dh.trim_end_matches('='))?;
    let auth = B64.decode(sub.auth.trim_end_matches('='))?;
    let local = loop {
        if let Ok(k) = SecretKey::from_slice(&crate::web::random_bytes(32)?) {
            break k;
        }
    };
    let mut salt = [0u8; 16];
    salt.copy_from_slice(&crate::web::random_bytes(16)?);
    let body = encrypt(&plain, &ua_public, &auth, &local, &salt)?;
    plain.fill(0);
    let authorization = vapid_header(&sub.endpoint, &vapid_key()?, now_secs())?;

    // The system curl posts it: no HTTP client in the daemon for one request.
    let mut child = Command::new("/usr/bin/curl")
        .args(["-sS", "-o", "/dev/null", "-w", "%{http_code}", "--max-time", "20", "-X", "POST"])
        .args(["-H", &format!("Authorization: {authorization}")])
        .args(["-H", "Content-Encoding: aes128gcm"])
        .args(["-H", "Content-Type: application/octet-stream"])
        .args(["-H", &format!("TTL: {TTL_SECS}")])
        .args(["-H", "Urgency: high"])
        .args(["--data-binary", "@-", &sub.endpoint])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("run curl")?;
    child.stdin.take().context("curl stdin")?.write_all(&body)?;
    // curl's own --max-time bounds the wait.
    let out = child.wait_with_output()?;
    let code: u16 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap_or(0);
    if code == 0 {
        bail!("push service did not answer: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(sent_from_status(code))
}

/// A notification a bot's change raised, before it is fitted to a device.
#[derive(Debug, Clone)]
pub struct Notice {
    /// The chat the notification opens.
    pub agent: String,
    /// The bot's name.
    pub title: String,
    /// The same sentence the Mac's notification says.
    pub status: String,
    /// The start of the bot's last message, for devices that show it.
    pub preview: Option<String>,
    pub event: &'static str,
}

/// Longest preview, in characters.
pub const PREVIEW_CHARS: usize = 200;

/// What one device gets: the preview only where it asked for it.
pub fn payload(n: &Notice, preview: bool) -> serde_json::Value {
    let body = match (preview, n.preview.as_deref()) {
        (true, Some(p)) if !p.trim().is_empty() => p.to_string(),
        _ => n.status.clone(),
    };
    serde_json::json!({
        "title": n.title,
        "body": body,
        "chat": n.agent,
        "event": n.event,
        // One notification per chat on the phone: a newer one replaces it.
        "tag": format!("crew:{}", n.agent),
    })
}

/// Whether a notice goes to phones at all: the Mac's switch is on, and the
/// Mac's window is not the one in front (the user is looking at it).
pub fn push_due(notifications_on: bool, window_active: bool, skip_watching: bool) -> bool {
    notifications_on && !(window_active && skip_watching)
}

/// `text` cut to `PREVIEW_CHARS` characters on one line, code blocks dropped.
pub fn preview_text(text: &str) -> Option<String> {
    // Masked whole, before lines are joined and cut: a value cut in two or
    // a key over several lines would not be found in the preview.
    let text = crate::secrets::redact(text);
    let mut out = String::new();
    let mut in_fence = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with("```") || t.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || t.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(t);
        if out.chars().count() > PREVIEW_CHARS {
            break;
        }
    }
    if out.is_empty() {
        return None;
    }
    if out.chars().count() > PREVIEW_CHARS {
        out = out.chars().take(PREVIEW_CHARS - 1).collect::<String>() + "…";
    }
    Some(out)
}

/// Send `notice` to every device that takes web notifications, unless the
/// Mac's switch is off or its window is in front. In the background: a
/// push service that is slow must not hold up the bot that raised it.
pub fn fan_out(notice: Notice) {
    if !push_due(
        crate::paths::notifications_enabled(),
        crate::paths::window_active(),
        crate::paths::push_skip_watching(),
    ) {
        return;
    }
    let targets = crate::web::push_targets();
    if targets.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        for (id, push) in targets {
            deliver(&id, &push.sub, &payload(&notice, push.preview));
        }
    });
}

fn deliver(id: &str, sub: &Subscription, payload: &serde_json::Value) {
    match send(sub, payload) {
        Ok(Sent::Delivered) => {}
        Ok(Sent::Gone) => {
            crate::log::append(&format!("web push: device {id}'s subscription is gone; forgot it"));
            crate::web::push_gone(id, &sub.endpoint);
        }
        Ok(Sent::Failed) => crate::log::append(&format!("web push: the push service refused a notification for device {id}")),
        Err(err) => crate::log::append(&format!("web push: device {id}: {err:#}")),
    }
}

/// A test notification to the device that asked, whatever the switches say.
pub fn send_test(id: &str) -> anyhow::Result<()> {
    let push = crate::web::push_targets_all()
        .into_iter()
        .find(|(d, _)| d == id)
        .map(|(_, p)| p)
        .ok_or_else(|| anyhow!("this device has not turned on web notifications"))?;
    let ko = crate::paths::locale() != "en";
    let notice = Notice {
        agent: String::new(),
        title: "Crew".into(),
        status: if ko { "시험 알림이에요. 잘 오네요!".into() } else { "A test notification. It works!".into() },
        preview: None,
        event: "test",
    };
    match send(&push.sub, &payload(&notice, false))? {
        Sent::Delivered => Ok(()),
        Sent::Gone => {
            crate::web::push_gone(id, &push.sub.endpoint);
            bail!("the push service says this subscription is gone; turn web notifications on again")
        }
        Sent::Failed => bail!("the push service refused the notification"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b64(s: &str) -> Vec<u8> {
        B64.decode(s).unwrap()
    }

    /// RFC 8291, Appendix A: the same keys, salt and message give the same
    /// body, byte for byte.
    #[test]
    fn encryption_matches_the_rfc_8291_example() {
        let plain = b"When I grow up, I want to be a watermelon";
        let as_private = SecretKey::from_slice(&b64("yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw")).unwrap();
        assert_eq!(
            B64.encode(public_bytes(&as_private)),
            "BP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8"
        );
        let ua_public = b64("BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4");
        let auth = b64("BTBZMqHH6r4Tts7J_aSIgg");
        let mut salt = [0u8; 16];
        salt.copy_from_slice(&b64("DGv6ra1nlYgDCS1FRnbzlw"));
        let body = encrypt(plain, &ua_public, &auth, &as_private, &salt).unwrap();
        assert_eq!(
            B64.encode(body),
            "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN"
        );
    }

    #[test]
    fn a_vapid_header_signs_for_the_push_service_origin() {
        let key = SecretKey::from_slice(&b64("yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw")).unwrap();
        let h = vapid_header("https://web.push.apple.com/QGuQ-abc", &key, 1_000).unwrap();
        let (t, k) = h.strip_prefix("vapid t=").unwrap().split_once(", k=").unwrap();
        assert_eq!(k, B64.encode(public_bytes(&key)));
        let parts: Vec<&str> = t.split('.').collect();
        assert_eq!(parts.len(), 3);
        let claims: serde_json::Value = serde_json::from_slice(&b64(parts[1])).unwrap();
        assert_eq!(claims["aud"], "https://web.push.apple.com");
        assert_eq!(claims["exp"], 1_000 + 12 * 60 * 60);
        // The signature verifies with the public key.
        use p256::ecdsa::signature::Verifier;
        use p256::ecdsa::VerifyingKey;
        let sig = Signature::from_slice(&b64(parts[2])).unwrap();
        VerifyingKey::from(key.public_key())
            .verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &sig)
            .unwrap();
        assert!(vapid_header("http://insecure.example/x", &key, 0).is_err());
    }

    #[test]
    fn a_subscription_needs_https_and_real_keys() {
        let good = Subscription {
            endpoint: "https://fcm.googleapis.com/fcm/send/abc".into(),
            p256dh: "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4".into(),
            auth: "BTBZMqHH6r4Tts7J_aSIgg".into(),
        };
        assert!(good.check().is_ok());
        assert!(Subscription { endpoint: "http://x/y".into(), ..good.clone() }.check().is_err());
        for other in [
            "https://web.push.apple.com/QG-a",
            "https://updates.push.services.mozilla.com/wpush/v2/x",
            "https://wns2-par02p.notify.windows.com/w/?token=x",
        ] {
            assert!(Subscription { endpoint: other.into(), ..good.clone() }.check().is_ok(), "{other}");
        }
        for bad in [
            "https://192.168.0.1/push",
            "https://intranet.local/x",
            "https://fcm.googleapis.com.evil.io/x",
            "https://user@fcm.googleapis.com/x",
            "https://evilpush.apple.com.example/x",
        ] {
            assert!(Subscription { endpoint: bad.into(), ..good.clone() }.check().is_err(), "{bad}");
        }
        assert!(Subscription { auth: "AAAA".into(), ..good.clone() }.check().is_err());
        assert!(Subscription { p256dh: "AAAA".into(), ..good.clone() }.check().is_err());
        for endpoint in [
            "https://evil.example/push",
            "https://web.push.apple.com.evil.com/x",
            "https://user@web.push.apple.com/x",
            "https://web.push.apple.com:8443/x",
            "https://127.0.0.1/x",
            "https://localhost/x",
            "https://[::1]/x",
        ] {
            assert!(
                Subscription { endpoint: endpoint.into(), ..good.clone() }.check().is_err(),
                "{endpoint}"
            );
        }
        assert!(Subscription {
            endpoint: "https://updates.push.services.mozilla.com/wpush/abc".into(),
            ..good.clone()
        }
        .check()
        .is_ok());
        assert!(Subscription {
            endpoint: "https://wns2-pn1p.notify.windows.com/w/?token=1".into(),
            ..good
        }
        .check()
        .is_ok());
    }

    fn notice() -> Notice {
        Notice {
            agent: "bot-1".into(),
            title: "리뷰어".into(),
            status: "리뷰어 님이 작업을 마쳤어요".into(),
            preview: Some("PR 올렸어요".into()),
            event: "done",
        }
    }

    #[test]
    fn a_device_without_preview_gets_the_status_sentence() {
        let with = payload(&notice(), true);
        assert_eq!(with["body"], "PR 올렸어요");
        assert_eq!(with["chat"], "bot-1");
        assert_eq!(with["tag"], "crew:bot-1");
        assert_eq!(payload(&notice(), false)["body"], "리뷰어 님이 작업을 마쳤어요");
        let empty = Notice { preview: Some("  ".into()), ..notice() };
        assert_eq!(payload(&empty, true)["body"], "리뷰어 님이 작업을 마쳤어요");
    }

    #[test]
    fn phones_hear_nothing_when_notifications_are_off_or_the_mac_window_is_in_front() {
        assert!(push_due(true, false, true));
        assert!(!push_due(false, false, true));
        assert!(!push_due(true, true, true));
    }

    #[test]
    fn phones_hear_it_with_the_window_in_front_once_the_skip_is_off() {
        assert!(push_due(true, true, false));
        assert!(push_due(true, false, false));
        // The Mac's own switch still decides first.
        assert!(!push_due(false, true, false));
    }

    #[test]
    fn a_preview_is_one_short_line_without_code() {
        assert_eq!(preview_text("PR 올렸어요.\n\n```sh\nrm -rf /\n```\n끝").as_deref(), Some("PR 올렸어요. 끝"));
        let long = "가".repeat(500);
        let p = preview_text(&long).unwrap();
        assert_eq!(p.chars().count(), PREVIEW_CHARS);
        assert!(p.ends_with('…'));
        assert_eq!(preview_text("```\nonly code\n```"), None);
    }

    /// A secret is masked before the preview is cut: half of it at the cut
    /// would no longer be found.
    #[test]
    fn a_preview_masks_a_secret_before_it_is_cut() {
        crate::paths::testing::with_home("push-preview-secret", || {
            let value = "preview-secret-value-0123456789";
            crate::secrets::with_store(|s, v| {
                s.put(
                    crate::secrets::NewSecret {
                        name: "PREVIEW_KEY".into(),
                        about: None,
                        scope: crate::secrets::Scope::All,
                        storage: crate::secrets::Storage::Memory,
                        keychain: false,
                        domains: vec!["example.com".into()],
                        value: zeroize::Zeroizing::new(value.into()),
                        shown: false,
                        account: None,
                        agent: None,
                    },
                    0,
                    v,
                )
            })
            .unwrap();
            let text = format!("{}{value}", "가".repeat(PREVIEW_CHARS - 10));
            let p = preview_text(&text).unwrap();
            assert!(!p.contains("preview-s"), "{p}");
        });
    }

    #[test]
    fn a_gone_subscription_is_told_apart() {
        assert_eq!(sent_from_status(201), Sent::Delivered);
        assert_eq!(sent_from_status(410), Sent::Gone);
        assert_eq!(sent_from_status(404), Sent::Gone);
        assert_eq!(sent_from_status(429), Sent::Failed);
    }

    #[cfg(unix)]
    #[test]
    fn the_key_is_made_once_and_kept_private() {
        crate::paths::testing::with_home("vapid", || {
            *KEY.lock().unwrap() = None;
            let first = public_key().unwrap();
            *KEY.lock().unwrap() = None;
            assert_eq!(public_key().unwrap(), first, "read back, not made again");
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(key_path()).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
            *KEY.lock().unwrap() = None;
        });
    }
}
