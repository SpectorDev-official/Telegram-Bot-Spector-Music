use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Mutex;

use crate::bot_api::{
    self, ReplyTarget, RichMediaAttachment, edit_reply_markup_at, edit_rich_message_at,
    send_document_bytes_at, send_rich_message_at,
};
use crate::config::Config;
use crate::format::{escape_html, friendly_error, html_mention, mention_to_html};
use crate::markups::{Btn, player_rows, start_menu_rows};
use crate::texts;

#[derive(Debug, Clone)]
struct RecordedCall {
    method: String,
    is_multipart: bool,
    body_text: String,
    json_payload: Option<Value>,
}

type MockResponder = Arc<dyn Fn(&RecordedCall, usize) -> (u16, Value) + Send + Sync>;

async fn spawn_mock_bot_api(
    responder: MockResponder,
) -> (String, Arc<Mutex<Vec<RecordedCall>>>, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock bot api");
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let recorded_clone = recorded.clone();
    let counter = Arc::new(AtomicUsize::new(0));

    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let rec = recorded_clone.clone();
            let resp_fn = responder.clone();
            let seq = counter.clone();

            tokio::spawn(async move {
                let mut buf = Vec::with_capacity(8192);
                let mut tmp = [0u8; 4096];

                // Read until header end `\r\n\r\n`
                let header_end = loop {
                    match stream.read(&mut tmp).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => {
                            buf.extend_from_slice(&tmp[..n]);
                            if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
                                break pos;
                            }
                            if buf.len() > 1024 * 1024 {
                                return;
                            }
                        }
                    }
                };

                let header_bytes = &buf[..header_end];
                let header_str = String::from_utf8_lossy(header_bytes);
                let mut lines = header_str.lines();
                let req_line = lines.next().unwrap_or("");
                let path = req_line.split_whitespace().nth(1).unwrap_or("/");
                let method = path.rsplit('/').next().unwrap_or("").to_string();

                let mut content_length = 0usize;
                let mut is_chunked = false;
                let mut is_multipart = false;
                for line in lines {
                    let low = line.to_ascii_lowercase();
                    if let Some(val) = low.strip_prefix("content-length:") {
                        content_length = val.trim().parse().unwrap_or(0);
                    } else if low.starts_with("transfer-encoding:") && low.contains("chunked") {
                        is_chunked = true;
                    } else if low.starts_with("content-type:") && low.contains("multipart/form-data")
                    {
                        is_multipart = true;
                    }
                }

                let body_start = header_end + 4;
                if is_chunked {
                    // Read until terminal chunk `0\r\n\r\n`
                    while find_subslice(&buf[body_start..], b"\r\n0\r\n\r\n").is_none()
                        && !buf[body_start..].starts_with(b"0\r\n\r\n")
                    {
                        match stream.read(&mut tmp).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => buf.extend_from_slice(&tmp[..n]),
                        }
                    }
                } else {
                    while buf.len() < body_start + content_length {
                        match stream.read(&mut tmp).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => buf.extend_from_slice(&tmp[..n]),
                        }
                    }
                }

                let body_bytes = if is_chunked {
                    decode_chunked(&buf[body_start..])
                } else {
                    let end = (body_start + content_length).min(buf.len());
                    buf[body_start..end].to_vec()
                };
                let body_text = String::from_utf8_lossy(&body_bytes).to_string();
                let json_payload = if !is_multipart {
                    serde_json::from_str::<Value>(&body_text).ok()
                } else {
                    None
                };

                let call = RecordedCall {
                    method,
                    is_multipart,
                    body_text,
                    json_payload,
                };
                let idx = seq.fetch_add(1, Ordering::Relaxed);
                let (status_code, resp_json) = resp_fn(&call, idx);
                rec.lock().await.push(call);

                let resp_body = resp_json.to_string();
                let reason = match status_code {
                    200 => "OK",
                    429 => "Too Many Requests",
                    500 => "Internal Server Error",
                    _ => "Bad Request",
                };
                let http_resp = format!(
                    "HTTP/1.1 {status_code} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                    resp_body.len()
                );
                let _ = stream.write_all(http_resp.as_bytes()).await;
            });
        }
    });

    (base_url, recorded, handle)
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn decode_chunked(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < raw.len() {
        let Some(crlf_rel) = find_subslice(&raw[pos..], b"\r\n") else {
            break;
        };
        let size_line = String::from_utf8_lossy(&raw[pos..pos + crlf_rel]);
        let hex_part = size_line.split(';').next().unwrap_or("").trim();
        let Ok(chunk_len) = usize::from_str_radix(hex_part, 16) else {
            break;
        };
        pos += crlf_rel + 2;
        if chunk_len == 0 || pos + chunk_len > raw.len() {
            break;
        }
        out.extend_from_slice(&raw[pos..pos + chunk_len]);
        pos += chunk_len + 2;
    }
    out
}

fn assert_valid_inline_keyboard(markup: &Value) {
    let rows = markup["inline_keyboard"]
        .as_array()
        .expect("inline_keyboard array");
    let mut total = 0usize;
    for row in rows {
        let btns = row.as_array().expect("keyboard row array");
        assert!(!btns.is_empty(), "empty keyboard row");
        assert!(btns.len() <= 8, "too many buttons in row");
        for btn in btns {
            total += 1;
            let text = btn["text"].as_str().expect("button text string");
            assert!(!text.trim().is_empty(), "empty button text");
            assert!(
                btn.get("style").is_none(),
                "colored button style must not be emitted: {btn}"
            );
            if let Some(emoji_id) = btn.get("icon_custom_emoji_id").and_then(Value::as_str) {
                assert!(
                    !emoji_id.is_empty() && emoji_id.bytes().all(|b| b.is_ascii_digit()),
                    "invalid icon_custom_emoji_id: {emoji_id}"
                );
            }
            if let Some(cb) = btn.get("callback_data").and_then(Value::as_str) {
                assert!(cb.len() <= 64, "callback_data > 64 bytes: {cb}");
            }
            if let Some(ct) = btn.get("copy_text") {
                let ctxt = ct["text"].as_str().expect("copy_text.text");
                assert!(!ctxt.is_empty() && ctxt.chars().count() <= 256);
            }
        }
    }
    assert!(total <= 100, "too many total buttons: {total}");
}

#[tokio::test]
async fn stress_test_250_concurrent_rich_replies_and_edits() {
    let msg_seq = Arc::new(AtomicUsize::new(1000));
    let msg_seq_clone = msg_seq.clone();

    let responder: MockResponder = Arc::new(move |call, idx| {
        // Inject real Bot API stress faults: periodic 429 & 500
        if idx % 23 == 5 {
            return (
                429,
                json!({
                    "ok": false,
                    "error_code": 429,
                    "description": "Too Many Requests: retry after 1",
                    "parameters": { "retry_after": 1 }
                }),
            );
        }
        if idx % 29 == 7 {
            return (
                500,
                json!({
                    "ok": false,
                    "error_code": 500,
                    "description": "Internal Server Error: transient"
                }),
            );
        }

        if let Some(ref payload) = call.json_payload {
            if let Some(rm) = payload.get("reply_markup") {
                assert_valid_inline_keyboard(rm);
            }
            if call.method == "sendRichMessage" {
                let rm = &payload["rich_message"];
                assert_eq!(rm["is_rtl"], json!(true));
                let html = rm["html"].as_str().expect("rich_message.html");
                assert!(!html.is_empty() && html.chars().count() <= 32768);
                let rp = &payload["reply_parameters"];
                assert!(rp["message_id"].as_i64().unwrap_or(0) > 0);
                assert_eq!(rp["allow_sending_without_reply"], json!(true));
            }
        }

        if call.method == "sendDocument" {
            assert!(call.is_multipart);
            assert!(call.body_text.contains("name=\"doc\""));
            assert!(call.body_text.contains("attach://doc"));
            assert!(call.body_text.contains("reply_parameters"));
        }

        let mid = msg_seq_clone.fetch_add(1, Ordering::Relaxed) as i64;
        (
            200,
            json!({
                "ok": true,
                "result": { "message_id": mid }
            }),
        )
    });

    let (base_url, recorded, server) = spawn_mock_bot_api(responder).await;
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();

    let started = Instant::now();
    let mut set = tokio::task::JoinSet::new();
    let cfg = Config {
        root_dir: std::env::temp_dir(),
        assets_dir: std::env::temp_dir(),
        downloads_dir: std::env::temp_dir(),
        sessions_dir: std::env::temp_dir(),
        api_id: 1,
        api_hash: String::from("h"),
        bot_token: String::from("123:TEST"),
        sudo_id: 1,
        mongo_db_uri: String::new(),
        log_group_id: 1,
        helper_username: String::new(),
        session_string: String::new(),
        support_group_url: String::from("https://t.me/SpectorDevGp"),
        channel_url: String::from("https://t.me/SpectorDev"),
        author_url: String::from("https://t.me/SpectorDev"),
        cinema_relay_url: String::from("https://api.movra.my.id/MovraCinemaRelay/v1"),
        movra_api_url: String::new(),
        movra_license_key: String::new(),
        vc_video_max_width: 854,
        vc_video_max_height: 480,
        vc_video_fps: 24,
        max_concurrent_video_vc: 3,
        max_concurrent_audio_vc: 200,
        max_concurrent_media_jobs: 4,
        cinema_cache_chat_id: 0,
    };

    for i in 0..250usize {
        let http_c = http.clone();
        let base_c = base_url.clone();
        let cfg_c = cfg.clone();
        set.spawn(async move {
            let chat_id = -1001000000000 - (i as i64 % 10);
            let reply = ReplyTarget::on((i + 1) as i32);
            match i % 4 {
                0 => {
                    let rows = start_menu_rows("SpectorMusicBot", &cfg_c);
                    let html = texts::format_start_text("<a href=\"tg://user?id=5\">کاربر</a>");
                    let mid = send_rich_message_at(
                        &http_c,
                        &base_c,
                        "123:TEST",
                        chat_id,
                        reply,
                        &html,
                        &[],
                        Some(&rows),
                        false,
                    )
                    .await;
                    assert!(mid.is_some(), "send_rich_message failed at i={i}");
                }
                1 => {
                    let rows = player_rows(chat_id, 240, (i % 200) as i64, false, 100, false, false, 1, true);
                    let html = texts::player_card_html(
                        "در حال پخش",
                        &format!("آهنگ شماره {i}"),
                        "پلتفرم",
                        "YouTube",
                        "<a href=\"tg://user?id=5\">کاربر</a>",
                        Some("<figure><img src=\"tg://photo?id=cover\"/></figure>"),
                    );
                    let media = [RichMediaAttachment::photo_bytes("cover", "cover.jpg", vec![0xFF, 0xD8, 0xFF, 0xD9])];
                    let mid = send_rich_message_at(
                        &http_c,
                        &base_c,
                        "123:TEST",
                        chat_id,
                        reply,
                        &html,
                        &media,
                        Some(&rows),
                        false,
                    )
                    .await;
                    assert!(mid.is_some(), "send_rich_message with media failed at i={i}");
                }
                2 => {
                    let rows = player_rows(chat_id, 240, (i % 200) as i64, i % 2 == 0, 120, false, false, 0, false);
                    edit_reply_markup_at(&http_c, &base_c, "123:TEST", chat_id, 500 + i as i32, &rows, true)
                        .await
                        .expect("edit_reply_markup should recover from faults");
                }
                _ => {
                    if i % 8 == 3 {
                        let res = send_document_bytes_at(
                            &http_c,
                            &base_c,
                            "123:TEST",
                            chat_id,
                            reply,
                            "groups.txt",
                            format!("group list {i}").into_bytes(),
                            Some("📁 <b>لیست گروه ها</b>"),
                            true,
                        )
                        .await;
                        assert!(res.is_ok(), "send_document_bytes failed at i={i}: {res:?}");
                    } else {
                        let html = texts::owner_stats_html(12, 3, 55, 100, 50, 2, 4);
                        let res = edit_rich_message_at(
                            &http_c,
                            &base_c,
                            "123:TEST",
                            chat_id,
                            700 + i as i32,
                            &html,
                            &[],
                            None,
                            true,
                        )
                        .await;
                        assert!(res.is_some(), "edit_rich_message failed at i={i}");
                    }
                }
            }
        });
    }

    while let Some(res) = set.join_next().await {
        res.expect("worker task must not panic");
    }

    let elapsed = started.elapsed();
    let total_calls = recorded.lock().await.len();
    assert!(
        total_calls >= 250,
        "expected >= 250 recorded calls (with retries), got {total_calls}"
    );
    assert!(elapsed < Duration::from_secs(20), "took too long: {elapsed:?}");
    server.abort();
}

#[tokio::test]
async fn stress_test_fallback_ladder_thread_reply_media_and_plain() {
    let responder: MockResponder = Arc::new(|call, _| match call.method.as_str() {
        "sendRichMessage" => {
            // Case A: forum thread invalid -> reply invalid -> succeed without reply/thread
            if call.body_text.contains("thread-case") {
                if call.body_text.contains("message_thread_id") {
                    return (
                        400,
                        json!({"ok": false, "error_code": 400, "description": "Bad Request: message thread not found"}),
                    );
                }
                if call.body_text.contains("reply_parameters") {
                    return (
                        400,
                        json!({"ok": false, "error_code": 400, "description": "Bad Request: message to be replied not found"}),
                    );
                }
                return (200, json!({"ok": true, "result": {"message_id": 777}}));
            }
            // Case B: force sendRichMessage failure when photo attached -> fall back to sendPhoto
            if call.is_multipart && call.body_text.contains("media-photo-case") {
                return (
                    400,
                    json!({"ok": false, "error_code": 400, "description": "Bad Request: rich media rejected"}),
                );
            }
            // Case C: reject all sendRichMessage for plain-fallback-case
            if call.body_text.contains("plain-fallback-case") {
                return (
                    400,
                    json!({"ok": false, "error_code": 400, "description": "Bad Request: rich syntax unavailable"}),
                );
            }
            (200, json!({"ok": true, "result": {"message_id": 888}}))
        }
        "sendPhoto" => {
            if call.body_text.contains("photo-also-fails") {
                return (
                    400,
                    json!({"ok": false, "error_code": 400, "description": "Bad Request: photo upload error"}),
                );
            }
            (200, json!({"ok": true, "result": {"message_id": 778}}))
        }
        "sendMessage" => {
            let p = call.json_payload.as_ref().unwrap();
            assert!(!p["text"].as_str().unwrap_or("").is_empty());
            assert_eq!(p["reply_parameters"]["message_id"], json!(99));
            (200, json!({"ok": true, "result": {"message_id": 779}}))
        }
        "editMessageText" => {
            if call.body_text.contains("not-modified-case") {
                return (
                    400,
                    json!({"ok": false, "error_code": 400, "description": "Bad Request: message is not modified"}),
                );
            }
            if call.body_text.contains("caption-fallback-case") {
                return (
                    400,
                    json!({"ok": false, "error_code": 400, "description": "Bad Request: there is no text in the message to edit"}),
                );
            }
            (200, json!({"ok": true, "result": true}))
        }
        "editMessageCaption" => {
            let p = call.json_payload.as_ref().unwrap();
            assert!(p["caption"].as_str().unwrap().contains("عنوان جدید"));
            (200, json!({"ok": true, "result": true}))
        }
        _ => (200, json!({"ok": true, "result": true})),
    });

    let (base_url, recorded, server) = spawn_mock_bot_api(responder).await;
    let http = reqwest::Client::new();

    // 1. Thread + missing reply recovery
    let thread_reply = ReplyTarget {
        message_id: Some(55),
        thread_id: Some(900),
    };
    let id1 = send_rich_message_at(
        &http,
        &base_url,
        "123:TEST",
        -1001,
        thread_reply,
        "<p>thread-case سلام</p>",
        &[],
        None,
        false,
    )
    .await;
    assert_eq!(id1, Some(777));

    // 2. Broken rich media falls back to native sendPhoto
    let media = [RichMediaAttachment::photo_bytes("cover", "c.jpg", vec![1, 2, 3])];
    let id2 = send_rich_message_at(
        &http,
        &base_url,
        "123:TEST",
        -1001,
        ReplyTarget::on(88),
        "<figure><img src=\"tg://photo?id=cover\"/></figure><p>media-photo-case</p>",
        &media,
        None,
        false,
    )
    .await;
    assert_eq!(id2, Some(778));

    // 3. When rich media AND sendPhoto fail, strips media and succeeds via sendRichMessage
    let id3 = send_rich_message_at(
        &http,
        &base_url,
        "123:TEST",
        -1001,
        ReplyTarget::on(89),
        "<figure><img src=\"tg://photo?id=cover\"/></figure><p>media-photo-case photo-also-fails</p>",
        &media,
        None,
        false,
    )
    .await;
    assert_eq!(id3, Some(888));

    // 4. Plain sendMessage fallback preserves reply_parameters
    let id4 = send_rich_message_at(
        &http,
        &base_url,
        "123:TEST",
        -1001,
        ReplyTarget::on(99),
        "<h4>plain-fallback-case</h4><p>متن فارسی تست</p>",
        &[],
        None,
        false,
    )
    .await;
    assert_eq!(id4, Some(779));

    // 5. MESSAGE_NOT_MODIFIED returns Some(()) immediately
    let ed1 = edit_rich_message_at(
        &http,
        &base_url,
        "123:TEST",
        -1001,
        10,
        "<p>not-modified-case</p>",
        &[],
        None,
        false,
    )
    .await;
    assert_eq!(ed1, Some(()));

    // 6. editMessageText -> editMessageCaption fallback
    let ed2 = edit_rich_message_at(
        &http,
        &base_url,
        "123:TEST",
        -1001,
        11,
        "<p>caption-fallback-case عنوان جدید</p>",
        &[],
        None,
        false,
    )
    .await;
    assert_eq!(ed2, Some(()));

    let calls = recorded.lock().await;
    assert!(calls.iter().any(|c| c.method == "sendPhoto"));
    assert!(calls.iter().any(|c| c.method == "sendMessage"));
    assert!(calls.iter().any(|c| c.method == "editMessageCaption"));
    server.abort();
}

#[tokio::test]
async fn stress_test_500_concurrent_locks_caches_and_block_limits() {
    let locks: Arc<Mutex<HashMap<i64, Arc<tokio::sync::Mutex<()>>>>> =
        Arc::new(Mutex::new(HashMap::new()));
    let counters: Arc<Mutex<HashMap<i64, usize>>> = Arc::new(Mutex::new(HashMap::new()));

    let mut set = tokio::task::JoinSet::new();
    for worker in 0..500usize {
        let locks_c = locks.clone();
        let counters_c = counters.clone();
        set.spawn(async move {
            let chat_id = -1002000000000 - (worker as i64 % 20);
            let chat_lock = {
                let mut map = locks_c.lock().await;
                map.entry(chat_id)
                    .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
                    .clone()
            };
            let _guard = chat_lock.lock().await;
            let mut cnt = counters_c.lock().await;
            *cnt.entry(chat_id).or_insert(0) += 1;
        });
    }
    while let Some(res) = set.join_next().await {
        res.unwrap();
    }

    let final_sum: usize = counters.lock().await.values().sum();
    assert_eq!(final_sum, 500);

    // Block limit checks against RichMessage limits (max 500 blocks, 32768 chars)
    let huge_queue: Vec<String> = (1..=600)
        .map(|i| format!("Track <{i}> & فارسی"))
        .collect();
    let q_html = texts::queue_list_html(&huge_queue);
    assert!(q_html.matches("<li>").count() <= 40);
    assert!(q_html.contains("600"));
    assert!(q_html.chars().count() < 32768);

    let huge_admins: Vec<String> = (1..=200)
        .map(|i| html_mention(i, &format!("Admin <{i}>")))
        .collect();
    let cfg_html = texts::config_player_html("<a href=\"tg://user?id=1\">Owner</a>", &huge_admins, "<a href=\"tg://user?id=1\">Owner</a>");
    assert!(cfg_html.matches("<li>").count() <= 80);
    assert!(cfg_html.chars().count() < 32768);

    // Timeline button boundary stress
    for (dur, cur) in [(0, 0), (-10, -5), (120, 999), (864000, 432000), (i64::MAX / 2, 100)] {
        let rows = player_rows(-1001, dur, cur, false, 100, false, false, 0, true);
        let serialized = crate::markups::to_bot_api_reply_markup_json(&rows);
        assert_valid_inline_keyboard(&serialized);
    }
}

#[test]
fn stress_test_adversarial_html_injection_and_utf8_boundaries() {
    let nasty = "<script>alert(1)</script> & \"quotes\" 'single' 🎵🔥🦀 سلام دنیا\nخط جدید".repeat(600);
    let escaped = escape_html(&nasty);
    assert!(!escaped.contains("<script>"));
    assert!(!escaped.contains("alert(1)</script>"));
    assert!(escaped.contains("&lt;script&gt;"));

    let m = mention_to_html("[Bad <User> & \"X\"](tg://user?id=42)");
    assert_eq!(
        m,
        "<a href=\"tg://user?id=42\">Bad &lt;User&gt; &amp; &quot;X&quot;</a>"
    );

    // UTF-8 char boundary truncation stress on Persian + 4-byte emojis
    let emoji_persian = "🎵سلام🔥تست🦀فشار".repeat(300);
    for limit in [0, 1, 2, 3, 15, 195, 1000, 4000] {
        let sliced = bot_api::truncate_chars(&emoji_persian, limit);
        assert!(sliced.chars().count() <= limit);
        assert!(std::str::from_utf8(sliced.as_bytes()).is_ok());
    }

    // All friendly errors escape context and produce valid non-empty HTML
    for err in [
        "NoActiveGroupCall",
        "CHANNEL_PRIVATE",
        "CHAT_ADMIN_REQUIRED",
        "USER_BANNED_IN_CHANNEL",
        "NotInCallError",
        "FFMPEGERROR",
        "FLOOD_WAIT_30",
        "ConnectionError: Connection cannot be initialized more than once.",
        "yt-dlp timeout",
        "unknown <raw> & error",
    ] {
        let out = friendly_error(err, "تست <فشار> & \"امنیت\"");
        assert!(!out.is_empty());
        assert!(!out.contains("<raw>"));
        assert!(!out.contains("<فشار>"));
    }

    // CopyText button clamps >256 char strings cleanly without panicking on Persian UTF-8
    let long_copy = "سلام_".repeat(120);
    let btn = Btn::copy_text("", long_copy);
    let j = btn.to_bot_api_json();
    assert_eq!(j["text"], json!("•"));
    assert_eq!(j["copy_text"]["text"].as_str().unwrap().chars().count(), 256);

    // Every menu/template output must avoid ZWNJ, Bot API 10.5 wording, and Rich UI promo labels
    let samples = [
        texts::format_start_text("<a href=\"tg://user?id=1\">تست</a>"),
        texts::more_info_html(),
        texts::why_us_html(),
        texts::help_text_html(),
        texts::owner_welcome_html(true),
        texts::owner_welcome_html(false),
        texts::sudo_welcome_html(),
        texts::sudo_help_html(),
        texts::vice_help_html(),
        texts::owner_help_html(),
        texts::god_help_html(),
        texts::config_player_html(
            "<a href=\"tg://user?id=1\">مالک</a>",
            &[String::from("<a href=\"tg://user?id=2\">مدیر</a>")],
            "<a href=\"tg://user?id=1\">تست</a>",
        ),
        texts::owner_stats_html(1, 2, 3, 4, 5, 6, 7),
    ];
    for s in &samples {
        assert!(!s.contains('\u{200c}'), "ZWNJ found in text template: {s}");
        assert!(!s.contains("10.5"), "Bot API version leak in text: {s}");
        assert!(!s.contains("Rich UI"), "Rich UI promo text found: {s}");
        assert!(!s.contains("رنگی"), "colored button text found: {s}");
    }
    assert!(samples[0].contains("【 Licenced By SpectorDev 】"));
    assert!(samples[1].contains("【 Licenced By SpectorDev 】"));
    assert!(samples[4].contains("【 Licenced By SpectorDev 】"));
    assert!(samples[5].contains("【 Licenced By SpectorDev 】"));
    assert!(samples[6].contains("【 Licenced By SpectorDev 】"));

    let rows = player_rows(-1001, 180, 20, false, 100, false, false, 1, false);
    let rm_prem = crate::markups::to_bot_api_reply_markup_json_with(&rows, true);
    assert_valid_inline_keyboard(&rm_prem);
    assert!(rm_prem["inline_keyboard"][1][0]["icon_custom_emoji_id"].is_string());
    let rm_fb = crate::markups::to_bot_api_reply_markup_json_with(&rows, false);
    assert_valid_inline_keyboard(&rm_fb);
    assert!(rm_fb["inline_keyboard"][1][0].get("icon_custom_emoji_id").is_none());
}

#[tokio::test]
async fn stress_test_custom_emoji_rejected_by_bot_api_falls_back_cleanly() {
    let prev_prem = crate::emoji::premium_emojis_enabled();
    crate::emoji::set_premium_emojis_enabled(true);

    let responder: MockResponder = Arc::new(|call, _idx| {
        if let Some(ref payload) = call.json_payload {
            let s = payload.to_string();
            if s.contains("tg-emoji") || s.contains("icon_custom_emoji_id") {
                return (
                    400,
                    json!({
                        "ok": false,
                        "error_code": 400,
                        "description": "Bad Request: CUSTOM_EMOJI_INVALID"
                    }),
                );
            }
        }
        (200, json!({"ok": true, "result": {"message_id": 777}}))
    });

    let (base_url, recorded, server) = spawn_mock_bot_api(responder).await;
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();

    let rows = vec![vec![Btn::cb_icon(crate::emoji::CHECK, "تایید", "ok_cb")]];
    let html = format!(
        "<h4>{} تست</h4><p>متن آزمایشی</p>",
        crate::emoji::render_icon(crate::emoji::MUSIC, true)
    );
    let mid = send_rich_message_at(
        &http,
        &base_url,
        "123:TEST",
        -1001,
        ReplyTarget::on(5),
        &html,
        &[],
        Some(&rows),
        false,
    )
    .await;
    assert_eq!(mid, Some(777));
    assert!(!crate::emoji::premium_emojis_enabled());

    let calls = recorded.lock().await;
    assert!(calls.len() >= 2);
    let last_payload = calls.last().unwrap().json_payload.as_ref().unwrap().to_string();
    assert!(!last_payload.contains("tg-emoji"));
    assert!(!last_payload.contains("icon_custom_emoji_id"));
    assert!(last_payload.contains("🎶"));
    assert!(last_payload.contains("✅ تایید"));

    server.abort();
    crate::emoji::set_premium_emojis_enabled(prev_prem);
}

#[tokio::test]
async fn stress_test_video_vc_admission_500_herd_and_raii_release() {
    use tokio::sync::Semaphore;

    let max_video_slots = 3usize;
    let video_sem = Arc::new(Semaphore::new(max_video_slots));
    let active_video = Arc::new(AtomicUsize::new(0));
    let max_observed = Arc::new(AtomicUsize::new(0));
    let video_granted = Arc::new(AtomicUsize::new(0));
    let audio_fallbacks = Arc::new(AtomicUsize::new(0));

    let mut set = tokio::task::JoinSet::new();
    for worker in 0..500usize {
        let sem = video_sem.clone();
        let active = active_video.clone();
        let peak = max_observed.clone();
        let granted = video_granted.clone();
        let fallback = audio_fallbacks.clone();
        set.spawn(async move {
            let slot_opt = sem
                .try_acquire_owned()
                .ok()
                .map(crate::state::VideoPermitSlot::new);
            if let Some(slot) = slot_opt {
                let pb = crate::state::PlaybackState {
                    path: String::from("http://127.0.0.1/film.mp4"),
                    title: format!("Film {worker}"),
                    duration: 3600,
                    size_str: String::from("480p"),
                    started_at: Instant::now(),
                    start_unix: 100.0,
                    offset: 0,
                    panel_msg_id: None,
                    panel_collapsed: false,
                    panel_heading: String::new(),
                    panel_source_label: String::new(),
                    panel_source_value: String::new(),
                    panel_requester_html: String::new(),
                    helper_id: 1,
                    is_muted: false,
                    is_paused: false,
                    volume: 100,
                    speed: 1.0,
                    is_looping: false,
                    requester_id: Some(worker as i64),
                    run_id: worker as u64,
                    has_video: true,
                    download_url: None,
                    telegram_source: None,
                    legacy_file_id: None,
                    platform_label: String::new(),
                    suppress_end_until: 0.0,
                    cinema_meta: None,
                    video_permit: Some(slot),
                };
                // Cloning for replay MUST strip the permit so replay cache can never pin slots.
                let replay_copy = pb.clone_for_replay();
                assert!(replay_copy.video_permit.is_none());

                let cur = active.fetch_add(1, Ordering::SeqCst) + 1;
                peak.fetch_max(cur, Ordering::SeqCst);
                granted.fetch_add(1, Ordering::Relaxed);
                tokio::time::sleep(Duration::from_millis(2 + (worker as u64 % 4))).await;
                active.fetch_sub(1, Ordering::SeqCst);
                pb.release_video_permit();
            } else {
                fallback.fetch_add(1, Ordering::Relaxed);
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        });
    }
    while let Some(res) = set.join_next().await {
        res.unwrap();
    }

    assert!(max_observed.load(Ordering::SeqCst) <= max_video_slots);
    assert!(video_granted.load(Ordering::Relaxed) >= max_video_slots);
    assert_eq!(
        video_granted.load(Ordering::Relaxed) + audio_fallbacks.load(Ordering::Relaxed),
        500
    );
    assert_eq!(video_sem.available_permits(), max_video_slots);
}

#[tokio::test]
async fn stress_test_1500_chat_lock_stop_pause_seek_state_races() {
    use tokio::sync::{RwLock, Semaphore};

    let chat_locks: Arc<Mutex<HashMap<i64, Arc<Mutex<()>>>>> = Arc::new(Mutex::new(HashMap::new()));
    let playing: Arc<RwLock<HashMap<i64, crate::state::PlaybackState>>> =
        Arc::new(RwLock::new(HashMap::new()));
    let replay: Arc<RwLock<HashMap<i64, crate::state::PlaybackState>>> =
        Arc::new(RwLock::new(HashMap::new()));
    let video_sem = Arc::new(Semaphore::new(4));

    let mut set = tokio::task::JoinSet::new();
    for i in 0..1500usize {
        let chat_id = -1005000000000 - (i as i64 % 30);
        let locks_c = chat_locks.clone();
        let playing_c = playing.clone();
        let replay_c = replay.clone();
        let sem_c = video_sem.clone();

        set.spawn(async move {
            let lock = {
                let mut m = locks_c.lock().await;
                m.entry(chat_id)
                    .or_insert_with(|| Arc::new(Mutex::new(())))
                    .clone()
            };
            let _guard = tokio::time::timeout(Duration::from_secs(5), lock.lock())
                .await
                .expect("chat_lock must never deadlock");

            match i % 4 {
                0 => {
                    let permit = sem_c
                        .try_acquire_owned()
                        .ok()
                        .map(crate::state::VideoPermitSlot::new);
                    let has_vid = permit.is_some();
                    let pb = crate::state::PlaybackState {
                        path: format!("/tmp/test_{i}.mp4"),
                        title: format!("Track {i}"),
                        duration: 300,
                        size_str: String::from("480p"),
                        started_at: Instant::now(),
                        start_unix: 1.0,
                        offset: 0,
                        panel_msg_id: Some(i as i32),
                        panel_collapsed: false,
                        panel_heading: String::new(),
                        panel_source_label: String::new(),
                        panel_source_value: String::new(),
                        panel_requester_html: String::new(),
                        helper_id: 1,
                        is_muted: false,
                        is_paused: false,
                        volume: 100,
                        speed: 1.0,
                        is_looping: false,
                        requester_id: Some(1),
                        run_id: i as u64,
                        has_video: has_vid,
                        download_url: None,
                        telegram_source: None,
                        legacy_file_id: None,
                        platform_label: String::new(),
                        suppress_end_until: 0.0,
                        cinema_meta: None,
                        video_permit: permit,
                    };
                    if let Some(prev) = playing_c.write().await.insert(chat_id, pb) {
                        prev.release_video_permit();
                    }
                }
                1 => {
                    let snap = { playing_c.read().await.get(&chat_id).cloned() };
                    if let Some(s) = snap {
                        tokio::task::yield_now().await;
                        let mut w = playing_c.write().await;
                        if let Some(cur) = w.get_mut(&chat_id)
                            && cur.run_id == s.run_id
                        {
                            cur.is_paused = !cur.is_paused;
                        }
                    }
                }
                2 => {
                    let snap = { playing_c.read().await.get(&chat_id).cloned() };
                    if let Some(s) = snap {
                        tokio::task::yield_now().await;
                        let mut w = playing_c.write().await;
                        if let Some(cur) = w.get_mut(&chat_id)
                            && cur.run_id == s.run_id
                        {
                            cur.offset += 15;
                        }
                    }
                }
                _ => {
                    let removed = { playing_c.write().await.remove(&chat_id) };
                    if let Some(rm) = removed {
                        rm.release_video_permit();
                        replay_c.write().await.insert(chat_id, rm.clone_for_replay());
                    }
                }
            }
        });
    }
    while let Some(res) = set.join_next().await {
        res.unwrap();
    }

    // Drain any remaining playing entries cleanly as on shutdown/stop.
    let drained: Vec<_> = { playing.write().await.drain().collect() };
    for (_, pb) in drained {
        pb.release_video_permit();
    }
    assert_eq!(video_sem.available_permits(), 4);
    for rp in replay.read().await.values() {
        assert!(rp.video_permit.is_none());
    }
}

#[tokio::test]
async fn stress_test_singleflight_coalescing_150_waiters_and_abort_recovery() {
    use crate::db::CinemaCacheEntry;
    use crate::state::SingleflightCache;

    let sf: Arc<SingleflightCache<CinemaCacheEntry>> = Arc::new(SingleflightCache::new());
    let executions = Arc::new(AtomicUsize::new(0));

    let mut set = tokio::task::JoinSet::new();
    for _ in 0..150usize {
        let sf_c = sf.clone();
        let ex_c = executions.clone();
        set.spawn(async move {
            sf_c.run("m:900:0:0:720:s", || async move {
                ex_c.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(30)).await;
                Ok(CinemaCacheEntry {
                    key: String::from("m:900:0:0:720:s"),
                    item_id: 900,
                    source_chat_id: -100999,
                    source_msg_id: 42,
                    ..Default::default()
                })
            })
            .await
        });
    }
    while let Some(res) = set.join_next().await {
        let entry = res.unwrap().expect("singleflight should succeed for all 150 waiters");
        assert_eq!(entry.source_msg_id, 42);
    }
    assert_eq!(executions.load(Ordering::SeqCst), 1);
    assert_eq!(sf.active_count().await, 0);

    // Abort recovery test: cancel the leader task mid-flight and confirm waiters unblock cleanly
    let started = Arc::new(tokio::sync::Notify::new());
    let started_tx = started.clone();
    let sf_leader = sf.clone();
    let leader_handle = tokio::spawn(async move {
        sf_leader
            .run("m:abort:0:0:480:s", || async move {
                started_tx.notify_one();
                tokio::time::sleep(Duration::from_secs(30)).await;
                Ok(CinemaCacheEntry::default())
            })
            .await
    });
    started.notified().await;

    let sf_waiter = sf.clone();
    let waiter_handle = tokio::spawn(async move {
        sf_waiter
            .run("m:abort:0:0:480:s", || async move {
                panic!("waiter must coalesce onto running leader rather than executing")
            })
            .await
    });
    tokio::time::sleep(Duration::from_millis(10)).await;
    leader_handle.abort();
    let _ = leader_handle.await;

    let waiter_res = tokio::time::timeout(Duration::from_secs(2), waiter_handle)
        .await
        .expect("follower must wake when leader aborts")
        .unwrap();
    assert!(waiter_res.is_err());
    assert_eq!(sf.active_count().await, 0);

    // Next caller on the same key must execute fresh and succeed.
    let recovered = sf
        .run("m:abort:0:0:480:s", || async move {
            Ok(CinemaCacheEntry {
                key: String::from("m:abort:0:0:480:s"),
                source_chat_id: -1001,
                source_msg_id: 77,
                ..Default::default()
            })
        })
        .await
        .expect("fresh execution after abort must succeed");
    assert_eq!(recovered.source_msg_id, 77);
}

#[tokio::test]
async fn stress_test_stream_proxy_120_concurrent_ranges_and_bounded_download() {
    let total_size = 1_572_864usize; // 1.5 MiB deterministic payload
    let payload: Arc<Vec<u8>> = Arc::new((0..total_size).map(|i| ((i * 31 + 7) % 251) as u8).collect());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let data_srv = payload.clone();

    let server_handle = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let data = data_srv.clone();
            tokio::spawn(async move {
                let mut req_buf = [0u8; 4096];
                let n = sock.read(&mut req_buf).await.unwrap_or(0);
                if n == 0 {
                    return;
                }
                let req = String::from_utf8_lossy(&req_buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                let is_head = first_line.starts_with("HEAD ");
                let mut range_hdr: Option<(usize, usize)> = None;
                for line in req.lines() {
                    let low = line.to_ascii_lowercase();
                    if let Some(val) = low.strip_prefix("range: bytes=")
                        && let Some((a, b)) = val.trim().split_once('-')
                    {
                        let s: usize = a.parse().unwrap_or(0);
                        let e: usize = b
                            .parse::<usize>()
                            .unwrap_or(data.len().saturating_sub(1))
                            .min(data.len().saturating_sub(1));
                        if s <= e && e < data.len() {
                            range_hdr = Some((s, e));
                        }
                    }
                }
                if let Some((s, e)) = range_hdr {
                    let slice = &data[s..=e];
                    let hdr = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Type: video/mp4\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {s}-{e}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        data.len(),
                        slice.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    if !is_head {
                        let _ = sock.write_all(slice).await;
                    }
                } else {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        data.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    if !is_head {
                        let _ = sock.write_all(&data).await;
                    }
                }
                let _ = sock.shutdown().await;
            });
        }
    });

    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let media_url = format!("http://{addr}/movie.mp4");

    let probed_len = crate::cinema::probe_remote_content_length(&http, &media_url).await;
    assert_eq!(probed_len, Some(total_size as u64));

    // Over-cap abort must reject & leave zero partial files on disk
    let over_path = std::env::temp_dir().join(format!("cin_over_{}.mp4", std::process::id()));
    let over_res = crate::cinema::download_url_to_file_bounded(&http, &media_url, &over_path, 250_000).await;
    assert!(over_res.is_err());
    assert!(!over_path.exists());

    // Valid bounded download writes exact payload
    let ok_path = std::env::temp_dir().join(format!("cin_ok_{}.mp4", std::process::id()));
    let written = crate::cinema::download_url_to_file_bounded(&http, &media_url, &ok_path, 5_000_000)
        .await
        .expect("bounded download should succeed");
    assert_eq!(written, total_size as u64);
    let saved = tokio::fs::read(&ok_path).await.unwrap();
    assert_eq!(&saved[..], &payload[..]);
    let _ = tokio::fs::remove_file(&ok_path).await;

    // 120 concurrent HTTP range pulls through StreamProxy
    let proxy = crate::stream_proxy::StreamProxy::start(http.clone())
        .await
        .expect("start StreamProxy");
    let local_url = proxy
        .register_target(
            media_url.clone(),
            false,
            &media_url,
            || Box::pin(async { None }),
            || Box::pin(async { None }),
        )
        .await;

    let mut set = tokio::task::JoinSet::new();
    for i in 0..120usize {
        let client = http.clone();
        let u = local_url.clone();
        let expected = payload.clone();
        set.spawn(async move {
            let start = match i % 3 {
                0 => 0usize,
                1 => 524_288usize,
                _ => 1_048_576usize,
            };
            let end = (start + 32_767).min(expected.len() - 1);
            let resp = client
                .get(&u)
                .header("Range", format!("bytes={start}-{end}"))
                .send()
                .await
                .expect("proxy request");
            assert!(resp.status().as_u16() == 206 || resp.status().as_u16() == 200);
            let bytes = resp.bytes().await.expect("proxy bytes");
            assert_eq!(bytes.len(), end - start + 1);
            assert_eq!(&bytes[..], &expected[start..=end]);
        });
    }
    while let Some(res) = set.join_next().await {
        res.unwrap();
    }
    server_handle.abort();
}

#[test]
fn stress_test_ephemeral_cache_bounding_at_scale() {
    let mut map: HashMap<String, f64> = HashMap::with_capacity(6000);
    for i in 0..6000usize {
        map.insert(format!("k{i}"), i as f64);
    }
    crate::state::prune_by_timestamp(&mut map, 2048, |ts| *ts);
    assert_eq!(map.len(), 1536);
    assert!(map.contains_key("k5999"));
    assert!(!map.contains_key("k0"));
}

#[tokio::test]
async fn stress_test_media_cache_singleflight_and_archive_resolution() {
    use crate::db::MediaCacheEntry;
    use crate::state::SingleflightCache;

    // 1. Archive channel precedence: explicit DB 0 disables .env, None uses .env, negative overrides .env.
    assert_eq!(crate::state::resolve_archive_chat_id(None, -1001112223334), -1001112223334);
    assert_eq!(crate::state::resolve_archive_chat_id(Some(0), -1001112223334), 0);
    assert_eq!(
        crate::state::resolve_archive_chat_id(Some(-1009998887776), -1001112223334),
        -1009998887776
    );

    // 2. Concurrent media delivery stampede across YT audio, YT video, SoundCloud & Direct keys.
    let sf: Arc<SingleflightCache<MediaCacheEntry>> = Arc::new(SingleflightCache::new());
    let executions = Arc::new(AtomicUsize::new(0));
    let keys = [
        crate::media_delivery::normalize_media_cache_key("yt", "https://youtu.be/dQw4w9WgXcQ", false),
        crate::media_delivery::normalize_media_cache_key("yt", "https://www.youtube.com/watch?v=dQw4w9WgXcQ", true),
        crate::media_delivery::normalize_media_cache_key("sc", "https://soundcloud.com/artist/track", false),
        crate::media_delivery::normalize_media_cache_key("direct", "https://cdn.example.com/movie.mp4", true),
    ];

    let mut set = tokio::task::JoinSet::new();
    for i in 0..160usize {
        let sf_c = sf.clone();
        let exec_c = executions.clone();
        let k = keys[i % keys.len()].clone();
        let k2 = k.clone();
        set.spawn(async move {
            let res = sf_c
                .run(&k, || async move {
                    exec_c.fetch_add(1, Ordering::Relaxed);
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    Ok(MediaCacheEntry {
                        key: k2,
                        source_chat_id: -1001234567890,
                        source_msg_id: 42,
                        file_size: 1_048_576,
                        ..Default::default()
                    })
                })
                .await
                .expect("singleflight media delivery");
            assert_eq!(res.source_msg_id, 42);
        });
    }
    while let Some(r) = set.join_next().await {
        r.unwrap();
    }
    assert_eq!(executions.load(Ordering::Relaxed), 4);
}

#[tokio::test]
async fn stress_test_sub_pipe_srt_parsing_and_cleaning_under_load() {
    let mut set = tokio::task::JoinSet::new();
    for worker in 0..8usize {
        set.spawn_blocking(move || {
            for i in 0..400usize {
                let block = format!(
                    "{}\r\n00:01:{:02},{:03} --> 00:01:{:02},950\r\n<font face=\"Vazirmatn\" size=\"28\">{{\\an8}}سلام آزمایش زیرنویس فارسی {}</font>\r\nخط دوم «تست»",
                    i + 1,
                    i % 50,
                    (worker * 37 + i) % 900,
                    (i % 50) + 1,
                    i
                );
                let cue = crate::sub_pipe::parse_srt_block(&block).expect("valid persian srt");
                assert!(cue.end_ms > cue.start_ms);
                assert!(cue.text.contains("سلام آزمایش زیرنویس فارسی"));
                assert!(!cue.text.contains("{\\an8}"));
                let cleaned = crate::sub_pipe::clean_subtitle_text("<b>{\\b1}تست کوتاه</b>");
                assert_eq!(cleaned, "تست کوتاه");
            }
        });
    }
    while let Some(r) = set.join_next().await {
        r.unwrap();
    }
}
