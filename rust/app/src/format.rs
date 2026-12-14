use chrono::Utc;
use chrono_tz::Asia::Tehran;
use ferogram::tl;

use crate::emoji::{self, tag};

fn push_two_digits(out: &mut String, val: i64) {
    let tens = u8::try_from(val / 10).unwrap_or(0);
    let ones = u8::try_from(val % 10).unwrap_or(0);
    out.push(char::from(b'0' + tens));
    out.push(char::from(b'0' + ones));
}

pub fn format_duration(seconds: i64) -> String {
    let mut rem = seconds;
    let mut parts = [0_i64; 4];
    let mut len = 0_usize;
    for count in 1..=4 {
        let divisor = if count < 3 { 60 } else { 24 };
        let next = rem.div_euclid(divisor);
        let part = rem.rem_euclid(divisor);
        if rem == 0 && next == 0 {
            break;
        }
        parts[len] = part;
        len += 1;
        rem = next;
    }
    if len == 4 {
        len = 3;
    }
    let mut out = String::with_capacity(8);
    match len {
        0 => out.push_str("00:00"),
        1 => {
            out.push_str("00:");
            push_two_digits(&mut out, parts[0]);
        }
        2 => {
            push_two_digits(&mut out, parts[1]);
            out.push(':');
            push_two_digits(&mut out, parts[0]);
        }
        _ => {
            push_two_digits(&mut out, parts[2]);
            out.push(':');
            push_two_digits(&mut out, parts[1]);
            out.push(':');
            push_two_digits(&mut out, parts[0]);
        }
    }
    out
}

pub fn format_bytes_compact(bytes: i64) -> String {
    if bytes <= 0 {
        return String::from("0 MB");
    }
    let b = bytes as f64;
    if b >= 1024.0 * 1024.0 * 1024.0 {
        format!("{:.2} GB", b / (1024.0 * 1024.0 * 1024.0))
    } else if b >= 1024.0 * 1024.0 {
        format!("{:.1} MB", b / (1024.0 * 1024.0))
    } else {
        format!("{:.0} KB", (b / 1024.0).max(1.0))
    }
}

pub fn format_hhmmss(seconds: i64) -> String {
    let total_mins = seconds.div_euclid(60);
    let secs = seconds.rem_euclid(60);
    let hours = total_mins.div_euclid(60);
    let mins = total_mins.rem_euclid(60);
    format!("{hours:02}:{mins:02}:{secs:02}")
}

pub fn generate_timeline(current: f64, total: f64) -> String {
    if total == 0.0 {
        return String::from("━○━━━━━━");
    }
    let ratio = current / total;
    let clamped = if ratio.is_nan() || ratio < 0.0 {
        0.0
    } else if ratio > 1.0 {
        1.0
    } else {
        ratio
    };
    let filled = (clamped * 8.0) as usize;
    let mut bar = String::with_capacity(27);
    for _ in 0..filled {
        bar.push('━');
    }
    bar.push('○');
    for _ in filled..8 {
        bar.push('━');
    }
    bar
}

pub fn get_readable_file_size(size_in_bytes: Option<u64>) -> String {
    let Some(raw) = size_in_bytes else {
        return String::from("0B");
    };
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    const POWER: f64 = 1024.0;
    let mut size = raw as f64;
    let mut n = 0usize;
    while size > POWER && n < UNITS.len() - 1 {
        size /= POWER;
        n += 1;
    }
    format!("{size:.2} {}", UNITS[n])
}

pub fn tehran_now() -> String {
    Utc::now()
        .with_timezone(&Tehran)
        .format("%Y/%m/%d - %H:%M:%S")
        .to_string()
}

pub fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

pub fn html_mention(user_id: i64, name: &str) -> String {
    let clean = escape_markdown_label(name);
    let label = if clean.trim().is_empty() {
        user_id.to_string()
    } else {
        clean
    };
    format!(
        "<a href=\"tg://user?id={user_id}\">{}</a>",
        escape_html(&label)
    )
}

/// Converts legacy Markdown `[label](tg://user?id=123)` or pre-built HTML mentions
/// into safe Rich HTML `<a>` mentions without double-escaping.
pub fn mention_to_html(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with("<a href=\"tg://user?id=") && trimmed.ends_with("</a>") {
        return trimmed.to_string();
    }
    if let Some(rest) = trimmed.strip_prefix('[')
        && let Some((label, url_part)) = rest.split_once("](tg://user?id=")
        && let Some(uid_str) = url_part.strip_suffix(')')
        && let Ok(uid) = uid_str.trim().parse::<i64>()
    {
        return html_mention(uid, label);
    }
    escape_html(raw)
}

pub fn friendly_error(err: &str, context: &str) -> String {
    tracing::error!(context, error = err, "Returning friendly_error");
    let low = err.to_lowercase();
    let ctx = escape_html(context);

    let (icon, title, body, tip) = if low.contains("noactivegroupcall")
        || low.contains("groupcall_invalid")
        || low.contains("creategroupcall")
    {
        (
            emoji::CALL,
            "ویس چت گروه فعال نیست",
            "در حال حاضر تماس صوتی یا تصویری فعالی در گروه باز نیست.",
            Some("ابتدا از بالای گروه یک ویس چت باز کنید یا دستور <code>شروع کال</code> را ارسال کنید."),
        )
    } else if low.contains("channel_invalid")
        || low.contains("channel_private")
        || low.contains("peer_id_invalid")
    {
        (
            emoji::BOT,
            "دستیار به گروه دسترسی ندارد",
            "ربات دستیار هنوز عضو گروه نشده یا دسترسی کامل به چت ندارد.",
            Some("دکمه «افزودن هلپر» را بزنید یا دستیار را دستی عضو و ادمین کنید."),
        )
    } else if low.contains("chat_admin_required")
        || low.contains("right_forbidden")
        || low.contains("not enough rights")
        || low.contains("chat_write_forbidden")
        || low.contains("groupcall_forbidden")
    {
        (
            emoji::LOCK,
            "دسترسی ادمین کافی نیست",
            "ربات یا دستیار مجوز لازم برای مدیریت ویس چت یا چت را ندارد.",
            Some("دسترسی های مدیریت ویس چت، دعوت کاربران و حذف پیام را فعال کنید."),
        )
    } else if low.contains("user_banned_in_channel")
        || low.contains("channel_banned")
        || low.contains("banned")
    {
        (
            emoji::BAN,
            "دستیار در گروه بن شده است",
            "اکانت دستیار در این گروه محدود یا از لیست اعضا مسدود شده است.",
            Some("ابتدا دستیار را از لیست بن گروه خارج کرده و دوباره تلاش کنید."),
        )
    } else if low.contains("usernotparticipant") || low.contains("user_not_participant") {
        (
            emoji::USER,
            "دستیار عضو گروه نیست",
            "برای پخش در ویس چت، حضور اکانت دستیار در گروه ضروری است.",
            Some("از دکمه «افزودن هلپر» یا دستور <code>افزودن هلپر</code> استفاده کنید."),
        )
    } else if low.contains("notincallerror")
        || low.contains("connectionnotfound")
        || low.contains("not in call")
    {
        (
            emoji::MIC,
            "ربات داخل ویس چت نیست",
            "در این لحظه نشست صوتی فعالی در ویس چت برقرار نیست.",
            None,
        )
    } else if low.contains("no audio source found")
        || low.contains("no video source found")
        || low.contains("unplayable media source")
        || low.contains("no playable audio")
        || low.contains("ffmpegerror")
    {
        (
            emoji::MUSIC,
            "فایل قابل پخش نیست",
            "فایل انتخاب شده در دسترس نیست یا جریان صوتی/تصویری سالم ندارد.",
            None,
        )
    } else if low.contains("invite_hash_expired") || low.contains("invite_hash_invalid") {
        (
            emoji::LINK,
            "لینک دعوت نامعتبر است",
            "لینک دعوت گروه منقضی شده یا ربات اجازه ساخت لینک دعوت ندارد.",
            Some("دسترسی دعوت کاربران از طریق لینک را برای ربات بررسی کنید."),
        )
    } else if low.contains("invite_request_sent") {
        (
            emoji::TIMER,
            "در انتظار تایید عضویت",
            "درخواست عضویت ربات دستیار به گروه ارسال شد.",
            Some("پس از تایید درخواست توسط ادمین گروه، دستور پخش را دوباره بزنید."),
        )
    } else if low.contains("frozen") || low.contains("user_restricted") {
        (
            emoji::WARN,
            "محدودیت اکانت دستیار",
            "اکانت دستیار موقتا از سمت تلگرام محدود شده است.",
            Some("دستیار را به صورت دستی به گروه اضافه کنید یا از نشست دیگری استفاده نمایید."),
        )
    } else if low.contains("flood") {
        (
            emoji::TIMER,
            "محدودیت موقت سرعت تلگرام",
            "درخواست های پیاپی با محدودیت نرخ تلگرام مواجه شد.",
            Some("چند ثانیه صبر کرده و دوباره تلاش کنید."),
        )
    } else if low.contains("requested format") || low.contains("format is not available") {
        (
            emoji::VIDEO,
            "فرمت قابل پخش یافت نشد",
            "کیفیت یا فرمت مناسب برای پخش این رسانه در دسترس نبود.",
            None,
        )
    } else if low.contains("video unavailable")
        || low.contains("private video")
        || low.contains("this video has been removed")
    {
        (
            emoji::VIDEO,
            "رسانه در دسترس نیست",
            "این ویدیو یا ترک خصوصی شده، حذف گردیده یا در دسترس نیست.",
            None,
        )
    } else if low.contains("sign in to confirm")
        || low.contains("age-restricted")
        || low.contains("members-only")
    {
        (
            emoji::LOCK,
            "رسانه دارای محدودیت منبع",
            "محتوای انتخاب شده محدودیت سنی یا نیاز به ورود حساب در منبع دارد.",
            None,
        )
    } else if low.contains("unsupported url") {
        (
            emoji::LINK,
            "لینک پشتیبانی نمی شود",
            "فرمت لینک واردشده معتبر یا قابل استخراج نیست.",
            None,
        )
    } else if low.contains("interdc_") || low.contains("rpc 500") || low.contains("rpc_call_fail") {
        (
            emoji::GLOBE,
            "اختلال موقت ارتباط دیتاسنتر تلگرام",
            "سرور تلگرام هنگام اتصال اکانت هلپر به سرور ویس‌چت گروه خطای داخلی (RPC 500 / INTERDC) برگرداند.",
            Some("چند ثانیه بعد دوباره تلاش کنید؛ در صورت تکرار زیاد از پنل مالک یک هلپر هم‌دیتاسنتر (مثل DC4) اضافه کنید."),
        )
    } else if low.contains("shellerror") || low.contains("default_launcher") {
        (
            emoji::GEAR,
            "خطا در راه‌اندازی موتور پخش",
            "اجرای فرآیند پردازش رسانه روی سرور با خطا روبرو شد.",
            Some("مجدد تلاش کنید یا در صورت تکرار وضعیت باینری و <code>ffmpeg</code> سرور را بررسی نمایید."),
        )
    } else if low.contains("connection ended: timeout")
        || low.contains("connection handshake timed out")
    {
        (
            emoji::TIMER,
            "اتصال به سرور ویس چت زمان‌بر شد",
            "برقراری ارتباط صوتی/تصویری با ویس چت در مهلت مجاز کامل نشد (اختلال موقت شبکه یا تلگرام).",
            Some("دوباره تلاش کنید یا اگر چند بار تکرار شد یک بار دستور <code>بستن کال</code> را بفرستید."),
        )
    } else if low.contains("cannot be initialized more than once")
        || low.contains("worker thread is gone")
        || low.contains("connection ended:")
        || low.contains("play_with_retry exhausted")
    {
        (
            emoji::WARN,
            "نشست ویس چت ریست شد",
            "ارتباط قبلی ویس چت بسته شده بود و نشست با موفقیت پاک‌سازی شد.",
            Some("دوباره تلاش کنید یا یک بار دستور <code>بستن کال</code> را بفرستید."),
        )
    } else if low.contains("timeout")
        || low.contains("clienterror")
        || low.contains("connection")
        || low.contains("name or service not known")
    {
        (
            emoji::GLOBE,
            "خطای ارتباط با سرور رسانه یا شبکه",
            "دریافت اطلاعات یا برقراری ارتباط موقت با مشکل روبرو شد.",
            Some("چند لحظه بعد دوباره امتحان کنید."),
        )
    } else if low.contains("username_not_occupied")
        || low.contains("username_invalid")
        || low.contains("no user has")
    {
        (
            emoji::USER,
            "کاربر یافت نشد",
            "نام کاربری یا شناسه واردشده در تلگرام پیدا نشد.",
            None,
        )
    } else {
        let close = tag(emoji::CLOSE);
        return format!(
            "<h4>{close} خطای موقت در {ctx}</h4><p>لطفا وضعیت ادمین بودن ربات، فعال بودن ویس چت و عضویت هلپر را بررسی کنید.</p>"
        );
    };

    let head_icon = tag(icon);
    let bulb = tag(emoji::BULB);
    match tip {
        Some(t) => format!(
            "<h4>{head_icon} {title}</h4><p>{body}</p><blockquote expandable>{bulb} {t}</blockquote><footer>بخش: {ctx}</footer>"
        ),
        None => format!("<h4>{head_icon} {title}</h4><p>{body}</p><footer>بخش: {ctx}</footer>"),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BotChatIdKind {
    User(i64),
    Chat(i64),
    Channel(i64),
}

pub fn peer_to_bot_id(peer: &tl::enums::Peer) -> i64 {
    match peer {
        tl::enums::Peer::User(u) => u.user_id,
        tl::enums::Peer::Chat(c) => -c.chat_id,
        tl::enums::Peer::Channel(c) => -(1_000_000_000_000 + c.channel_id),
    }
}

pub fn classify_bot_chat_id(chat_id: i64) -> BotChatIdKind {
    if chat_id <= -1_000_000_000_000 {
        BotChatIdKind::Channel((-chat_id) - 1_000_000_000_000)
    } else if chat_id < 0 {
        BotChatIdKind::Chat(-chat_id)
    } else {
        BotChatIdKind::User(chat_id)
    }
}

pub fn escape_markdown_label(s: &str) -> String {
    s.replace('[', "(").replace(']', ")").replace('\n', " ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_readable_file_size() {
        assert_eq!(get_readable_file_size(None), "0B");
        assert_eq!(get_readable_file_size(Some(512)), "512.00 B");
        assert_eq!(get_readable_file_size(Some(2048)), "2.00 KB");
        assert_eq!(get_readable_file_size(Some(1024 * 1024 * 5)), "5.00 MB");
    }

    #[test]
    fn test_peer_id_roundtrip() {
        let u = tl::enums::Peer::User(tl::types::PeerUser { user_id: 12345 });
        let g = tl::enums::Peer::Chat(tl::types::PeerChat { chat_id: 98765 });
        let c = tl::enums::Peer::Channel(tl::types::PeerChannel {
            channel_id: 2111222333,
        });
        assert_eq!(peer_to_bot_id(&u), 12345);
        assert_eq!(peer_to_bot_id(&g), -98765);
        assert_eq!(peer_to_bot_id(&c), -1002111222333);

        assert_eq!(classify_bot_chat_id(12345), BotChatIdKind::User(12345));
        assert_eq!(classify_bot_chat_id(-98765), BotChatIdKind::Chat(98765));
        assert_eq!(
            classify_bot_chat_id(-1002111222333),
            BotChatIdKind::Channel(2111222333)
        );
    }

    #[test]
    fn test_friendly_errors_and_html_mentions() {
        assert!(friendly_error("NoActiveGroupCall", "پخش").contains("ویس چت"));
        assert!(friendly_error("CHANNEL_PRIVATE", "پخش").contains("دستیار"));
        assert!(friendly_error("FLOOD_WAIT_30", "پخش").contains("سرعت"));
        assert!(
            friendly_error(
                "ntgcalls error: ConnectionError: Connection cannot be initialized more than once.",
                "پخش رسانه"
            )
            .contains("ارتباط قبلی ویس چت بسته شده بود")
        );
        assert!(
            friendly_error(
                "ntgcalls error: Connection: connection ended: Timeout",
                "استریم سینما"
            )
            .contains("زمان‌بر شد")
        );
        assert!(
            friendly_error(
                "ntgcalls error: ShellError: default_launcher: No such file or directory",
                "استریم سینما"
            )
            .contains("موتور پخش")
        );
        assert!(
            friendly_error("ferogram error: RPC 500: INTERDC_4_CALL_ERROR", "ورود به ویس چت")
                .contains("INTERDC")
        );
        assert!(
            friendly_error("yt-dlp search failed: Connection reset", "جستجو")
                .contains("سرور رسانه یا شبکه")
        );
        assert!(!friendly_error("NoActiveGroupCall", "پخش").contains('\u{200c}'));

        assert_eq!(
            mention_to_html("[علی <تست>](tg://user?id=55)"),
            "<a href=\"tg://user?id=55\">علی &lt;تست&gt;</a>"
        );
        assert_eq!(
            html_mention(7, "A&B"),
            "<a href=\"tg://user?id=7\">A&amp;B</a>"
        );
    }

    #[test]
    fn test_duration_and_timeline_formatting() {
        assert_eq!(format_duration(0), "00:00");
        assert_eq!(format_duration(65), "01:05");
        assert_eq!(format_duration(3661), "01:01:01");
        assert_eq!(format_hhmmss(3661), "01:01:01");
        assert_eq!(generate_timeline(10.0, 0.0), "━○━━━━━━");
        assert_eq!(generate_timeline(f64::NAN, 10.0), "○━━━━━━━━");
        assert_eq!(generate_timeline(5.0, 10.0), "━━━━○━━━━");
    }
}
