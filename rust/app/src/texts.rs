use crate::emoji::{self, tag};
use crate::format::{escape_html, mention_to_html};

pub fn format_start_text(mention_html: &str) -> String {
    let sparkles = tag(emoji::SPARKLES);
    let music = tag(emoji::MUSIC);
    let star_glow = tag(emoji::STAR_GLOW);
    let diamond = tag(emoji::DIAMOND);
    let bolt = tag(emoji::BOLT);
    format!(
        r#"<h3>{sparkles} سلام {mention_html}</h3>
<p>من یک ربات موزیک پلیر پرقدرت و سریع با هسته <b>Rust</b> هستم که موزیک و ویدیو را با کیفیت بالا در ویس چت گروه پخش می کنم {music}</p>
<hr/>
<h4>{star_glow} برتری های هسته</h4>
<ul>
<li><b>مدیریت هوشمند ویس چت (MMV)</b> و کنترل کامل پخش</li>
<li><b>جستجوی یکپارچه</b> در یوتیوب، ساندکلود و لینک مستقیم</li>
<li><b>پنل زنده</b> با تایم لاین تعاملی و دکمه های کنترلی</li>
<li><b>پردازش موازی (MPD)</b> با تاخیر ناچیز {bolt}</li>
</ul>
<blockquote expandable><b>{diamond} امکانات تکمیلی:</b><br/>
• لیست انتظار گروهی و پخش خودکار صف<br/>
• جابجایی دقیق زمان (Seek)، تغییر ولوم و تکرار<br/>
• آمار دقیق حضور کاربران در ویس کال<br/>
• دستورات کامل فارسی و انگلیسی</blockquote>
<footer>【 Licenced By SpectorDev 】</footer>"#
    )
}

pub fn more_info_html() -> String {
    let desktop = tag(emoji::DESKTOP);
    format!(
        r#"<h3>{desktop} کارنامه تیم برنامه نویسی اسپکتور</h3>
<p>تیم اسپکتور از سال ۲۰۲۰ با تمرکز بر کیفیت، امنیت و تجربه کاربری حرفه ای در توسعه ربات های تلگرامی، وب اپلیکیشن و زیرساخت سرور فعالیت دارد.</p>
<hr/>
<table bordered striped compact>
<tr><th>شاخص</th><th>دستاورد</th></tr>
<tr><td><b>معماری</b></td><td>هسته بومی Rust با پایداری بالا</td></tr>
<tr><td><b>پشتیبانی</b></td><td>آپدیت منظم و پاسخگویی سریع</td></tr>
<tr><td><b>عملکرد</b></td><td>طراحی شده برای گروه های شلوغ و بدون قطعی</td></tr>
</table>
<footer>【 Licenced By SpectorDev 】</footer>"#
    )
}

pub fn why_us_html() -> String {
    let diamond = tag(emoji::DIAMOND);
    format!(
        r#"<h3>{diamond} چرا اسپکتور موزیک؟</h3>
<p>تمامی قابلیت ها به صورت مداوم به روزرسانی می شوند تا بهترین کیفیت صدا و تصویر را بدون نیاز به تنظیمات پیچیده تجربه کنید.</p>
<hr/>
<table bordered striped compact>
<tr><th>قابلیت</th><th>شرح کوتاه</th></tr>
<tr><td><b>پخش چندپلتفرمه</b></td><td>یوتیوب، ساندکلود، فایل تلگرام، سینما و لینک مستقیم</td></tr>
<tr><td><b>ارسال فایل تلگرام</b></td><td>دانلود فوری فایل صوتی/ویدیویی با کاور در گروه و پیوی</td></tr>
<tr><td><b>پنل کنترل هوشمند</b></td><td>دکمه های کنترلی، نوار پیشرفت زنده و ویرایش فوری</td></tr>
<tr><td><b>صف پخش گروهی</b></td><td>ثبت درخواست های متعدد و پخش نوبتی بدون وقفه</td></tr>
<tr><td><b>آمار ویس کال</b></td><td>ثبت دقیق مدت، درصد و رتبه حضور اعضا در تماس</td></tr>
</table>
<footer>کیفیت استریم اختصاصی و کاملا رایگان</footer>"#
    )
}

pub fn help_text_html() -> String {
    let book = tag(emoji::BOOK);
    let pin = tag(emoji::PIN);
    let gear = tag(emoji::GEAR);
    format!(
        r#"<h3>{book} راهنمای نصب سریع در گروه</h3>
<p>ربات شامل یک اکانت دستیار (Helper) است که برای پخش صدا در ویس چت باید در گروه حضور داشته باشد.</p>
<hr/>
<h4>{pin} پیش نیازها</h4>
<ul>
<li>حداقل اعضای گروه: <code>50</code> نفر (بر اساس تنظیمات مالک)</li>
<li>دسترسی ادمین کامل برای ربات اصلی</li>
</ul>
<h4>{gear} مراحل راه اندازی</h4>
<ol>
<li>ربات را به گروه اضافه و فول ادمین کنید.</li>
<li>دستور <code>نصب</code> را در گروه ارسال کنید.</li>
<li>اکانت کمکی به صورت خودکار (یا با دکمه افزودن هلپر) وارد گروه می شود.</li>
<li>با <code>پخش نام آهنگ</code>، <code>فیلم نام فیلم</code>، <code>دانلود لینک</code> یا <code>راهنما</code> شروع کنید و با دکمه های زنده <b>پنل پلیر</b> (تنظیم رسانه) پخش را مدیریت نمایید.</li>
</ol>
<footer>در صورت نیاز از دکمه گپ پشتیبانی استفاده کنید</footer>"#
    )
}

#[allow(clippy::too_many_arguments)]
pub fn format_install_success_text(
    group_title: &str,
    group_id: i64,
    owner_name_html: &str,
    owner_id: i64,
    owner_username: &str,
) -> String {
    let check = tag(emoji::CHECK);
    let users = tag(emoji::USERS);
    let vol = tag(emoji::VOL_UP);
    let g_title = escape_html(group_title);
    let o_user = escape_html(owner_username);
    format!(
        r#"<h3>{check} موزیک پلیر با موفقیت در گروه نصب شد</h3>
<table bordered striped compact>
<tr><th>بخش</th><th>مقدار</th></tr>
<tr><td><b>نام گروه</b></td><td>{g_title}</td></tr>
<tr><td><b>شناسه گروه</b></td><td><code>{group_id}</code></td></tr>
<tr><td><b>مالک گروه</b></td><td>{owner_name_html}</td></tr>
<tr><td><b>آیدی مالک</b></td><td><code>{owner_id}</code></td></tr>
<tr><td><b>یوزرنیم مالک</b></td><td>{o_user}</td></tr>
</table>
<blockquote>{users} تمامی مدیران گروه به صورت خودکار در پنل موزیک پلیر ارتقاء یافتند.<br/>{vol} با ارسال <code>پخش نام آهنگ</code> ربات هلپر را نیز آماده کنید.</blockquote>
<footer>تیم پشتیبانی اسپکتور</footer>"#
    )
}

#[allow(clippy::too_many_arguments)]
pub fn format_log_text(
    date: &str,
    group_name: &str,
    group_id: i64,
    group_link: &str,
    user_name: &str,
    user_username: &str,
    user_id: i64,
    bot_name: &str,
    bot_id: i64,
    bot_username: &str,
) -> String {
    let plane = tag(emoji::PLANE);
    format!(
        r#"<h3>{plane} نصب جدید در یک گروه</h3>
<p>تاریخ: <code>{}</code></p>
<table bordered striped compact>
<tr><th>عنوان</th><th>جزئیات</th></tr>
<tr><td><b>نام گروه</b></td><td>{}</td></tr>
<tr><td><b>شناسه گروه</b></td><td><code>{group_id}</code></td></tr>
<tr><td><b>لینک گروه</b></td><td><a href="{}">ورود به گروه</a></td></tr>
<tr><td><b>نصب کننده</b></td><td>{} ({}) [<code>{user_id}</code>]</td></tr>
<tr><td><b>ربات</b></td><td>{} ({}) [<code>{bot_id}</code>]</td></tr>
</table>"#,
        escape_html(date),
        escape_html(group_name),
        escape_html(group_link),
        escape_html(user_name),
        escape_html(user_username),
        escape_html(bot_name),
        escape_html(bot_username),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn format_left_log_text(
    date: &str,
    group_name: &str,
    group_id: i64,
    bot_name: &str,
    bot_id: i64,
    bot_username: &str,
) -> String {
    let warn = tag(emoji::WARN);
    format!(
        r#"<h3>{warn} ربات از یک گروه خارج شد</h3>
<p>تاریخ: <code>{}</code></p>
<table bordered striped compact>
<tr><th>عنوان</th><th>جزئیات</th></tr>
<tr><td><b>نام گروه</b></td><td>{}</td></tr>
<tr><td><b>شناسه گروه</b></td><td><code>{group_id}</code></td></tr>
<tr><td><b>ربات</b></td><td>{} ({}) [<code>{bot_id}</code>]</td></tr>
</table>"#,
        escape_html(date),
        escape_html(group_name),
        escape_html(bot_name),
        escape_html(bot_username),
    )
}

pub fn player_card_html(
    heading: &str,
    title: &str,
    source_label: &str,
    source_value: &str,
    requester_raw: &str,
    embed_cover_tag: Option<&str>,
) -> String {
    let music = tag(emoji::MUSIC);
    let cover_block = embed_cover_tag.unwrap_or("");
    let req_html = mention_to_html(requester_raw);
    format!(
        r#"{cover_block}<h4>{music} {}</h4>
<table bordered compact>
<tr><th>عنوان</th><td><b>{}</b></td></tr>
<tr><th>{}</th><td>{}</td></tr>
<tr><th>درخواست</th><td>{req_html}</td></tr>
</table>
<footer>کنترل پخش زنده از طریق دکمه های زیر</footer>"#,
        escape_html(heading),
        escape_html(title),
        escape_html(source_label),
        escape_html(source_value),
    )
}

pub fn player_panel_closed_html(title: &str, closer_html: &str) -> String {
    let lock = tag(emoji::LOCK);
    let music = tag(emoji::MUSIC);
    format!(
        r#"<h4>{lock} پنل کنترل پخش بسته شد</h4>
<table bordered compact>
<tr><th>{music} در حال پخش</th><td><b>{}</b></td></tr>
<tr><th>بسته شده توسط</th><td>{closer_html}</td></tr>
</table>
<footer>پخش در ویس چت همچنان فعال است؛ برای بازگردانی پنل دکمه زیر را بزنید</footer>"#,
        escape_html(title)
    )
}

pub fn owner_panel_closed_html(closer_html: &str) -> String {
    let lock = tag(emoji::LOCK);
    format!(
        r#"<h4>{lock} پنل مدیریت بسته شد</h4>
<p>این منو توسط {closer_html} بسته شد؛ برای باز کردن مجدد از دکمه زیر استفاده کنید.</p>"#
    )
}

#[allow(clippy::too_many_arguments)]
pub fn search_card_html(
    source_label: &str,
    title: &str,
    artist_label: Option<&str>,
    artist: &str,
    duration_str: Option<&str>,
    index_one_based: usize,
    total: usize,
    with_thumb: bool,
) -> String {
    let search = tag(emoji::SEARCH);
    let media_block = if with_thumb {
        "<figure><img src=\"tg://photo?id=thumb\"/></figure>"
    } else {
        ""
    };
    let mut rows_html = format!(
        "<tr><th>عنوان</th><td><b>{}</b></td></tr>",
        escape_html(title)
    );
    if let Some(lbl) = artist_label {
        rows_html.push_str(&format!(
            "<tr><th>{}</th><td>{}</td></tr>",
            escape_html(lbl),
            escape_html(artist)
        ));
    }
    if let Some(dur) = duration_str {
        rows_html.push_str(&format!(
            "<tr><th>مدت</th><td><code>{}</code></td></tr>",
            escape_html(dur)
        ));
    }
    format!(
        r#"{media_block}<h4>{search} نتیجه جستجو ({index_one_based} از {total})</h4>
<table bordered compact>{rows_html}</table>
<footer>منبع: {} • از دکمه های زیر برای انتخاب یا جابجایی استفاده کنید</footer>"#,
        escape_html(source_label)
    )
}

pub fn queue_list_html(titles: &[String]) -> String {
    const MAX_DISPLAY: usize = 40;
    let note = tag(emoji::NOTE);
    let mut items = String::new();
    for t in titles.iter().take(MAX_DISPLAY) {
        items.push_str(&format!("<li>{}</li>", escape_html(t)));
    }
    let extra = if titles.len() > MAX_DISPLAY {
        format!(
            "<p><i>… و {} مورد دیگر در انتهای صف</i></p>",
            titles.len() - MAX_DISPLAY
        )
    } else {
        String::new()
    };
    format!(
        "<h4>{note} صف پخش فعلی</h4><ol>{items}</ol>{extra}<footer>تعداد کل در انتظار: {}</footer>",
        titles.len()
    )
}

pub fn ping_card_html(me_html: &str, proc_ms: f64, resp_ms: f64, recv_ms: f64) -> String {
    let bolt = tag(emoji::BOLT);
    format!(
        r#"<h4>{bolt} {me_html}</h4>
<table bordered striped compact>
<tr><th>مرحله</th><th>تاخیر</th></tr>
<tr><td><b>پردازش داخلی</b></td><td><code>{proc_ms:.2} ms</code></td></tr>
<tr><td><b>ارسال پاسخ</b></td><td><code>{resp_ms:.2} ms</code></td></tr>
<tr><td><b>دریافت از سرور</b></td><td><code>{recv_ms:.2} ms</code></td></tr>
</table>
<footer>وضعیت ربات: آنلاین و پایدار</footer>"#
    )
}

#[allow(clippy::too_many_arguments)]
pub fn id_card_html(
    mention_html: &str,
    username: &str,
    dc_id: &str,
    user_id: i64,
    rank: &str,
    voice_time: &str,
    voice_pct: f64,
    voice_rank: &str,
    has_avatar: bool,
) -> String {
    let user_icon = tag(emoji::USER);
    let mic = tag(emoji::MIC);
    let avatar_block = if has_avatar {
        "<figure><img src=\"tg://photo?id=avatar\"/></figure>"
    } else {
        ""
    };
    format!(
        r#"{avatar_block}<h4>{user_icon} مشخصات کاربر</h4>
<table bordered striped compact>
<tr><th>فیلد</th><th>مقدار</th></tr>
<tr><td><b>نام</b></td><td>{mention_html}</td></tr>
<tr><td><b>یوزرنیم</b></td><td>{}</td></tr>
<tr><td><b>دیتاسنتر</b></td><td><code>{}</code></td></tr>
<tr><td><b>آیدی عددی</b></td><td><code>{user_id}</code></td></tr>
<tr><td><b>مقام</b></td><td>{}</td></tr>
</table>
<hr/>
<h4>{mic} آمار حضور در ویس کال</h4>
<table bordered compact>
<tr><th>مدت حضور</th><td><code>{}</code></td></tr>
<tr><td><b>درصد مشارکت</b></td><td><code>{voice_pct:.1}%</code></td></tr>
<tr><td><b>رتبه در گروه</b></td><td><b>{}</b></td></tr>
</table>"#,
        escape_html(username),
        escape_html(dc_id),
        escape_html(rank),
        escape_html(voice_time),
        escape_html(voice_rank),
    )
}

pub fn track_finished_html(title: &str, size_str: &str, duration_str: &str) -> String {
    let check = tag(emoji::CHECK);
    format!(
        r#"<h4>{check} پخش این رسانه به پایان رسید</h4>
<table bordered compact>
<tr><th>فایل</th><td><b>{}</b></td></tr>
<tr><th>منبع / حجم</th><td>{}</td></tr>
<tr><th>مدت زمان</th><td><code>{}</code></td></tr>
</table>
<footer>برای پخش دوباره از دکمه زیر استفاده کنید</footer>"#,
        escape_html(title),
        escape_html(size_str),
        escape_html(duration_str),
    )
}

pub fn text_telegram_html() -> String {
    let folder = tag(emoji::FOLDER);
    format!(
        r#"<h3>{folder} پخش فایل از تلگرام</h3>
<p>برای پخش فایل صوتی یا ویدیویی که در گروه ارسال شده است:</p>
<ol>
<li>فایل مورد نظر را در گروه ارسال کنید.</li>
<li>روی آن فایل <b>ریپلای</b> بزنید.</li>
<li>یکی از دستورات زیر را ارسال کنید:</li>
</ol>
<table bordered compact>
<tr><th>فارسی</th><th>English</th></tr>
<tr><td><code>پخش</code></td><td><code>play</code></td></tr>
</table>"#
    )
}

pub fn text_melody_html() -> String {
    let music = tag(emoji::MUSIC);
    format!(
        r#"<h3>{music} جستجو، پخش و دانلود موزیک</h3>
<p>نام آهنگ، خواننده یا لینک مستقیم را جلوی دستور بفرستید تا در ویس چت پخش شود یا فایل کامل با کاور در تلگرام ارسال گردد (در گروه و پیوی):</p>
<table bordered compact>
<tr><th>فارسی</th><th>English</th></tr>
<tr><td><code>پخش نام آهنگ</code></td><td><code>play song name</code></td></tr>
<tr><td><code>دانلود نام آهنگ</code></td><td><code>dl song name</code></td></tr>
<tr><td><code>پخش لینک مستقیم</code></td><td><code>play url</code></td></tr>
</table>"#
    )
}

pub fn text_youtube_html() -> String {
    let tv = tag(emoji::TV);
    format!(
        r#"<h3>{tv} جستجو، پخش و دانلود از یوتیوب</h3>
<p>نام ویدیو یا لینک یوتیوب را همراه دستور بفرستید تا در ویس چت پخش کنید یا صوت/ویدیوی آن را مستقیماً داخل تلگرام بگیرید (در گروه و پیوی):</p>
<table bordered compact>
<tr><th>فارسی</th><th>English</th></tr>
<tr><td><code>پخش لینک یوتیوب</code></td><td><code>play YouTube Link</code></td></tr>
<tr><td><code>دانلود لینک یوتیوب</code></td><td><code>dl YouTube Link</code></td></tr>
</table>"#
    )
}

pub fn text_downloader_html() -> String {
    let inbox = tag(emoji::INBOX);
    let globe = tag(emoji::GLOBE);
    let pin = tag(emoji::PIN);
    format!(
        r#"<h3>{inbox} دانلودر همه‌کاره لینک</h3>
<p>هر لینکی را جلوی دستور <code>دانلود</code> بفرستید (یا روی پیام حاوی لینک <b>ریپلای</b> بزنید) تا ربات آن را دریافت و با بهترین فرمت (ویدیو، صوت، تصویر یا سند) در تلگرام ارسال کند (در گروه و پیوی):</p>
<table bordered striped compact>
<tr><th>دستور فارسی</th><th>English</th><th>عملکرد</th></tr>
<tr><td><code>دانلود لینک</code></td><td><code>dl url</code> / <code>download url</code></td><td>تشخیص خودکار فایل، ویدیو یا صوت</td></tr>
<tr><td><code>دانلود ویدیو لینک</code></td><td><code>dl video url</code></td><td>دریافت ویدیو MP4 همراه کاور</td></tr>
<tr><td><code>دانلود صوت لینک</code></td><td><code>dl audio url</code></td><td>استخراج و ارسال فایل صوتی MP3</td></tr>
<tr><td><code>دانلود فایل لینک</code></td><td><code>dl file url</code></td><td>ارسال فایل اصلی بدون تغییر فرمت</td></tr>
</table>
<hr/>
<h4>{globe} منابع پشتیبانی‌شده</h4>
<ul>
<li><b>فضای ابری:</b> گوگل‌درایو (حتی فایل‌های حجیم)، گوگل داکس/شیتس/اسلایدز، دراپ‌باکس، مدیافایر، گیت‌هاب و وان‌درایو</li>
<li><b>شبکه‌های اجتماعی و رسانه:</b> یوتیوب، اینستاگرام، تیک‌تاک، ایکس (توییتر)، ساندکلود، آپارات، ردیت، توییچ، فیسبوک، ویمئو و بیش از ۱۰۰۰ سایت دیگر</li>
<li><b>فایل‌های مستقیم:</b> PDF، ZIP، RAR، APK، تصویر، صوت، ویدیو و هر فایل عمومی تا سقف <code>1950 MB</code></li>
</ul>
<footer>{pin} فایل‌های دانلودشده در کانال کش آرشیو می‌شوند تا درخواست‌های تکراری زیر ۱ ثانیه ارسال شوند</footer>"#
    )
}

pub fn text_deputy_html() -> String {
    let star = tag(emoji::STAR);
    format!(
        r#"<h3>{star} مدیریت معاونین پلیر</h3>
<p>با ریپلای، یوزرنیم یا آیدی عددی کاربر مورد نظر، معاونین گروه را مدیریت کنید:</p>
<table bordered striped compact>
<tr><th>فارسی</th><th>English</th></tr>
<tr><td><code>ارتقا معاون پلیر</code></td><td><code>SetDeputy Player</code></td></tr>
<tr><td><code>عزل معاون پلیر</code></td><td><code>RemDeputy Player</code></td></tr>
<tr><td><code>لیست معاون پلیر</code></td><td><code>ListDeputy Player</code></td></tr>
<tr><td><code>پاکسازی لیست معاون پلیر</code></td><td><code>ClearListDeputy Player</code></td></tr>
</table>"#
    )
}

pub fn text_user_admin_html() -> String {
    let shield = tag(emoji::SHIELD);
    format!(
        r#"<h3>{shield} مدیریت مدیران پلیر</h3>
<p>دسترسی کنترل پلیر را به مدیران گروه بدهید یا لغو کنید (با ریپلای، یوزرنیم یا آیدی):</p>
<table bordered striped compact>
<tr><th>فارسی</th><th>English</th></tr>
<tr><td><code>ارتقا مقام پلیر</code></td><td><code>Promote Player</code></td></tr>
<tr><td><code>عزل مقام پلیر</code></td><td><code>Demote Player</code></td></tr>
<tr><td><code>لیست مدیران</code></td><td><code>ListAdmin Player</code></td></tr>
<tr><td><code>پاکسازی لیست مدیران</code></td><td><code>ClearListAdmin Player</code></td></tr>
</table>"#
    )
}

pub fn text_config_html() -> String {
    let gear = tag(emoji::GEAR);
    format!(
        r#"<h3>{gear} پیکربندی خودکار گروه</h3>
<p>تمامی ادمین های فعلی گروه را در دیتابیس پلیر همگام سازی و سازنده گروه را ثبت می کند:</p>
<table bordered compact>
<tr><th>فارسی</th><th>English</th></tr>
<tr><td><code>پیکربندی</code></td><td><code>Config Player</code></td></tr>
</table>"#
    )
}

pub fn text_control_html() -> String {
    let mixer = tag(emoji::MIXER);
    format!(
        r#"<h3>{mixer} کنترل پخش و توقف</h3>
<table bordered striped compact>
<tr><th>فارسی</th><th>English</th></tr>
<tr><td><code>پخش</code></td><td><code>play</code></td></tr>
<tr><td><code>مکث</code> / <code>ادامه</code></td><td><code>Pause</code> / <code>Resume</code></td></tr>
<tr><td><code>بعدی</code></td><td><code>Skip</code> / <code>Next</code></td></tr>
<tr><td><code>توقف</code> / <code>اتمام</code></td><td><code>Stop</code> / <code>End</code></td></tr>
</table>
<footer>در حین پخش، همه این دکمه ها به همراه تنظیم صدا و زمان روی <b>پنل پلیر</b> نیز فعال هستند</footer>"#
    )
}

pub fn text_pause_resume_html() -> String {
    let play = tag(emoji::PLAY);
    format!(
        r#"<h3>{play} مکث و ادامه پخش</h3>
<table bordered compact>
<tr><th>فارسی</th><th>English</th></tr>
<tr><td><code>مکث</code></td><td><code>Pause</code></td></tr>
<tr><td><code>ادامه</code></td><td><code>Resume</code></td></tr>
</table>"#
    )
}

pub fn text_next_html() -> String {
    let ff = tag(emoji::FAST_FORWARD);
    format!(
        r#"<h3>{ff} رفتن به رسانه بعدی</h3>
<p>رسانه فعلی را رد کرده و مورد بعدی موجود در صف را پخش می کند:</p>
<table bordered compact>
<tr><th>فارسی</th><th>English</th></tr>
<tr><td><code>بعدی</code></td><td><code>Skip</code> / <code>Next</code></td></tr>
</table>"#
    )
}

pub fn text_mute_html() -> String {
    let vol = tag(emoji::VOL_UP);
    format!(
        r#"<h3>{vol} کنترل صدا و سکوت</h3>
<table bordered striped compact>
<tr><th>فارسی</th><th>English</th></tr>
<tr><td><code>بیصدا</code> / <code>میوت</code></td><td><code>Mute</code></td></tr>
<tr><td><code>باصدا</code></td><td><code>Unmute</code></td></tr>
<tr><td><code>صدا 150</code> (۱ تا ۲۰۰)</td><td><code>Volume 150</code></td></tr>
</table>"#
    )
}

pub fn text_user_stats_html() -> String {
    let user = tag(emoji::USER);
    format!(
        r#"<h3>{user} مشخصات و آمار ویس کال</h3>
<p>نمایش مشخصات کامل کاربر به همراه مدت، درصد و رتبه حضور در ویس چت:</p>
<table bordered compact>
<tr><th>فارسی</th><th>English</th></tr>
<tr><td><code>آیدی</code> / <code>ایدی</code></td><td><code>id</code></td></tr>
</table>"#
    )
}

pub fn text_call_html() -> String {
    let call = tag(emoji::CALL);
    format!(
        r#"<h3>{call} مدیریت مستقیم ویس چت</h3>
<table bordered compact>
<tr><th>فارسی</th><th>English</th></tr>
<tr><td><code>شروع کال</code></td><td><code>Start Call</code></td></tr>
<tr><td><code>بستن کال</code></td><td><code>Close Call</code></td></tr>
</table>"#
    )
}

pub fn text_ping_html() -> String {
    let bolt = tag(emoji::BOLT);
    format!(
        r#"<h3>{bolt} بررسی وضعیت و سرعت ربات</h3>
<table bordered compact>
<tr><th>فارسی</th><th>English</th></tr>
<tr><td><code>پینگ</code> / <code>آنلاینی</code></td><td><code>ping</code> / <code>Online</code></td></tr>
</table>"#
    )
}

pub fn text_seek_html() -> String {
    let right = tag(emoji::RIGHT);
    format!(
        r#"<h3>{right} جابه جایی زمان پخش</h3>
<p>عدد جلوی دستور بر حسب <b>ثانیه</b> است؛ همچنین در <b>پنل پلیر</b> دکمه های فوری <code>-10s</code>، <code>+10s</code>، <code>-30s</code>، <code>+30s</code> و برای فیلم ها <code>-5m</code> / <code>+5m</code> قرار دارند:</p>
<table bordered compact>
<tr><th>فارسی</th><th>English</th></tr>
<tr><td><code>جلو 15</code></td><td><code>Seek 15</code></td></tr>
<tr><td><code>عقب 15</code></td><td><code>Seek back</code> (دکمه پنل)</td></tr>
</table>"#
    )
}

pub fn text_queue_mode_html() -> String {
    let note = tag(emoji::NOTE);
    format!(
        r#"<h3>{note} مدیریت لیست انتظار (صف)</h3>
<table bordered striped compact>
<tr><th>فارسی</th><th>English</th></tr>
<tr><td><code>لیست انتظار فعال</code></td><td><code>Queue On</code></td></tr>
<tr><td><code>لیست انتظار غیرفعال</code></td><td><code>Queue Off</code></td></tr>
<tr><td><code>صف</code></td><td><code>Queue</code> / <code>QueueList</code></td></tr>
</table>"#
    )
}

pub fn text_play_mode_html() -> String {
    let repeat = tag(emoji::REPEAT);
    format!(
        r#"<h3>{repeat} حالت تکرار ترک جاری</h3>
<table bordered compact>
<tr><th>فارسی</th><th>English</th></tr>
<tr><td><code>تکرار</code> / <code>تکرار روشن</code> / <code>تکرار خاموش</code></td><td><code>Loop</code> / <code>Loop on</code> / <code>Loop off</code></td></tr>
</table>"#
    )
}

pub fn config_player_html(
    owner_mention: &str,
    admin_mentions: &[String],
    sender_mention: &str,
) -> String {
    let gear = tag(emoji::GEAR);
    let shield = tag(emoji::SHIELD);
    const MAX_ADMINS: usize = 80;
    let admins_block = if admin_mentions.is_empty() {
        String::from("<p><b>ادمین های پلیر:</b> <i>لیست خالی</i></p>")
    } else {
        let items: String = admin_mentions
            .iter()
            .take(MAX_ADMINS)
            .map(|m| format!("<li>{m}</li>"))
            .collect();
        let extra = if admin_mentions.len() > MAX_ADMINS {
            format!(
                "<p><i>… و {} ادمین دیگر</i></p>",
                admin_mentions.len() - MAX_ADMINS
            )
        } else {
            String::new()
        };
        format!("<h4>{shield} ادمین های پلیر</h4><ol>{items}</ol>{extra}")
    };
    format!(
        r#"<h3>{gear} پیکربندی پلیر انجام شد</h3>
<table bordered striped compact>
<tr><th>نقش</th><th>کاربر</th></tr>
<tr><td><b>مالک پلیر</b></td><td>{owner_mention}</td></tr>
<tr><td><b>تنظیم کننده</b></td><td>{sender_mention}</td></tr>
</table>
{admins_block}
<footer>تنظیمات دسترسی گروه همگام سازی شد</footer>"#
    )
}

pub fn owner_welcome_html(is_owner_role: bool) -> String {
    if is_owner_role {
        let crown = tag(emoji::CROWN);
        format!(
            r#"<h3>{crown} پنل مدیریت مالک</h3>
<p>تمامی بخش های کنترلی، محدودیت نصب، جوین اجباری، مدیریت سودوها و پیام همگانی در اختیار شماست.</p>
<footer>【 Licenced By SpectorDev 】</footer>"#
        )
    } else {
        let star = tag(emoji::STAR);
        format!(
            r#"<h3>{star} پنل مدیریت معاون</h3>
<p>بخش های آمار، تنظیمات ماژول ها، مدیریت سودوها و ارسال همگانی در دسترس شماست.</p>
<footer>【 Licenced By SpectorDev 】</footer>"#
        )
    }
}

pub fn sudo_welcome_html() -> String {
    let wrench = tag(emoji::WRENCH);
    format!(
        r#"<h3>{wrench} پنل مدیریت سودو</h3>
<p>به پنل مدیریت سودو خوش آمدید؛ گزینه مورد نظر خود را انتخاب کنید:</p>
<footer>【 Licenced By SpectorDev 】</footer>"#
    )
}

#[allow(clippy::too_many_arguments)]
pub fn owner_stats_html(
    active_groups: u64,
    kicked_groups: u64,
    users_count: u64,
    limit_count: i64,
    min_limit: i64,
    fsub_count: usize,
    sudo_count: usize,
) -> String {
    let chart = tag(emoji::CHART);
    format!(
        r#"<h3>{chart} آمار جامع وضعیت ربات</h3>
<table bordered striped compact>
<tr><th>شاخص</th><th>مقدار</th></tr>
<tr><td><b>گروه های فعال</b></td><td><code>{active_groups}</code></td></tr>
<tr><td><b>گروه های اخراج شده</b></td><td><code>{kicked_groups}</code></td></tr>
<tr><td><b>کاربران پیوی</b></td><td><code>{users_count}</code></td></tr>
<tr><td><b>سقف محدودیت نصب</b></td><td><code>{limit_count}</code></td></tr>
<tr><td><b>حداقل ممبر نصب</b></td><td><code>{min_limit}</code></td></tr>
<tr><td><b>کانال های جوین اجباری</b></td><td><code>{fsub_count}</code></td></tr>
<tr><td><b>تعداد سودوهای ربات</b></td><td><code>{sudo_count}</code></td></tr>
</table>
<footer>به روزرسانی لحظه ای از دیتابیس MongoDB</footer>"#
    )
}

pub fn report_to_owner_html(mention_html: &str, user_id: i64, report_text: &str) -> String {
    let inbox = tag(emoji::INBOX);
    format!(
        r#"<h3>{inbox} گزارش جدید از سودو</h3>
<table bordered compact>
<tr><th>فرستنده</th><td>{mention_html}</td></tr>
<tr><th>آیدی عددی</th><td><code>{user_id}</code></td></tr>
</table>
<blockquote>{}</blockquote>
<footer>ارسال شده از پنل سودو</footer>"#,
        escape_html(report_text)
    )
}

pub fn sudo_help_html() -> String {
    let wrench = tag(emoji::WRENCH);
    format!(
        r#"<h3>{wrench} راهنمای پنل سودو</h3>
<p>برای کپی هر دستور کافی است روی آن ضربه بزنید.</p>
<table bordered striped compact>
<tr><th>دستور</th><th>کاربرد</th></tr>
<tr><td><code>پنل سودو</code></td><td>باز کردن منوی مدیریت سودو</td></tr>
<tr><td><code>پنل کش</code></td><td>مدیریت و تنظیم کانال کش مدیا</td></tr>
<tr><td><code>تنظیم کانال کش</code></td><td>ست کردن کانال با آیدی، یوزرنیم یا فروارد</td></tr>
<tr><td><code>لیست گروه ها</code></td><td>دریافت فایل گروه های فعال</td></tr>
<tr><td><code>لیست گروه اخراجی</code></td><td>دریافت فایل گروه های خارج شده</td></tr>
<tr><td><code>لیست سودو</code></td><td>مشاهده فهرست سودوها</td></tr>
</table>"#
    )
}

pub fn vice_help_html() -> String {
    let star = tag(emoji::STAR);
    format!(
        r#"<h3>{star} راهنمای پنل معاون</h3>
<p>مدیریت سودوها، کانال کش و ماژول های پخش ربات در اختیار شماست.</p>
<table bordered striped compact>
<tr><th>بخش</th><th>دستورات</th></tr>
<tr><td><b>پنل</b></td><td><code>پنل مالک</code></td></tr>
<tr><td><b>کانال کش</b></td><td><code>پنل کش</code> • <code>تنظیم کانال کش @channel</code></td></tr>
<tr><td><b>سودو</b></td><td><code>افزودن سودو</code> • <code>حذف سودو</code> • <code>لیست سودو</code></td></tr>
<tr><td><b>ماژول ها</b></td><td><code>یوتیوب روشن</code>/<code>خاموش</code> • <code>ملودی روشن</code>/<code>خاموش</code> • <code>موزیکدل روشن</code>/<code>خاموش</code></td></tr>
</table>"#
    )
}

pub fn owner_help_html() -> String {
    let crown = tag(emoji::CROWN);
    format!(
        r#"<h3>{crown} راهنمای جامع پنل مالک</h3>
<table bordered striped compact>
<tr><th>بخش</th><th>دستورات</th></tr>
<tr><td><b>پنل اصلی</b></td><td><code>پنل مالک</code></td></tr>
<tr><td><b>کانال کش مدیا</b></td><td><code>پنل کش</code> • <code>تنظیم کانال کش -100...</code> (پشتیبانی از فروارد)</td></tr>
<tr><td><b>مدیریت هلپر</b></td><td><code>پنل مالک</code> بخش <b>مدیریت هلپرها</b> (ورود زنده با شماره یا سشن، تعویض هلپر، توزیع خودکار)</td></tr>
<tr><td><b>معاونین</b></td><td><code>افزودن معاون</code> • <code>حذف معاون</code> • <code>لیست معاون</code></td></tr>
<tr><td><b>محدودیت نصب</b></td><td><code>محدودیت 100</code> • <code>محدودیت نصب روشن</code>/<code>خاموش</code> • <code>خروج خودکار روشن</code>/<code>خاموش</code></td></tr>
<tr><td><b>جوین اجباری</b></td><td><code>وضعیت جوین روشن</code>/<code>خاموش</code></td></tr>
<tr><td><b>ماژول ها</b></td><td><code>یوتیوب روشن</code>/<code>خاموش</code> • <code>ملودی روشن</code>/<code>خاموش</code> • <code>موزیکدل روشن</code>/<code>خاموش</code></td></tr>
</table>"#
    )
}

pub fn god_help_html() -> String {
    let bolt = tag(emoji::BOLT);
    format!(
        r#"<h3>{bolt} راهنمای مالک اصلی (GOD)</h3>
<p>دسترسی کامل به هسته ربات، مالکین، معاونین و تمام تنظیمات سیستم.</p>
<table bordered striped compact>
<tr><th>دستور</th><th>شرح</th></tr>
<tr><td><code>افزودن مالک</code></td><td>با ریپلای، یوزرنیم یا آیدی عددی</td></tr>
<tr><td><code>حذف مالک</code> / <code>عزل مالک</code></td><td>لغو دسترسی مالک</td></tr>
<tr><td><code>لیست مالک</code></td><td>مشاهده فهرست مالکین ربات</td></tr>
</table>
<footer>تمامی دستورات راهنمای مالک و معاون نیز برای شما فعال است</footer>"#
    )
}

pub fn text_cinema_html() -> String {
    let video = tag(emoji::VIDEO);
    let tv = tag(emoji::TV);
    format!(
        r#"<h3>{video} بخش سینما (فیلم و سریال موورا)</h3>
<p>با جستجوی نام فیلم یا سریال، پوستر، امتیاز IMDb، خلاصه داستان، تیزر و انتخاب کیفیت را مشاهده و مستقیم در ویس چت پخش کنید یا فایل آن را داخل تلگرام بگیرید:</p>
<table bordered striped compact>
<tr><th>دستور / دکمه</th><th>کاربرد</th></tr>
<tr><td><code>فیلم</code></td><td>باز کردن مرکز سینما (برترین ها، تازه ها و ژانرها)</td></tr>
<tr><td><code>فیلم نام فیلم</code></td><td>جستجوی فیلم و سریال با پیش نمایش کامل</td></tr>
<tr><td><code>سریال نام سریال</code></td><td>جستجوی اختصاصی سریال همراه انتخاب فصل و قسمت</td></tr>
<tr><td><code>ادامه تماشا</code></td><td>مشاهده و ادامه فیلم ها از آخرین دقیقه ذخیره شده</td></tr>
<tr><td><code>تنظیمات سینما</code></td><td>مدیریت دسترسی اعضا، کیفیت پیش فرض (Eco 360p یا متعادل 480p)، حالت صوتی و پخش خودکار {tv}</td></tr>
<tr><td><code>ارسال ویدیو داخل تلگرام</code></td><td>دریافت کش شده و مستقیم فایل ویدیو داخل ربات بدون خروج از تلگرام</td></tr>
<tr><td><code>پخش صوتی فیلم (کم مصرف)</code></td><td>پخش صدای فیلم در ویس چت با کمترین فشار روی سرور هنگام شلوغی</td></tr>
</table>
<footer>در صورت نیاز، بخش سینما و سطوح دسترسی برای هر گروه جداگانه قابل تنظیم است</footer>"#
    )
}

pub fn text_player_panel_html() -> String {
    let mixer = tag(emoji::MIXER);
    let play = tag(emoji::PLAY);
    let vol = tag(emoji::VOL_UP);
    let right = tag(emoji::RIGHT);
    let tv = tag(emoji::TV);
    format!(
        r#"<h3>{mixer} راهنمای پنل پلیر و تنظیم رسانه</h3>
<p>پس از شروع هر آهنگ، کلیپ، فیلم یا سریال، یک کارت کنترلی (<b>پنل پلیر</b>) همراه خط زمان زنده زیر پیام باز می شود تا بدون نیاز به تایپ دستور، رسانه را تنظیم کنید:</p>
<table bordered striped compact>
<tr><th>دکمه روی پنل</th><th>کارکرد واقعی</th></tr>
<tr><td><b>نوار زمان</b> (<code>00:00 | ...</code>)</td><td>نمایش لحظه ای زمان سپری شده و باقیمانده رسانه</td></tr>
<tr><td><code>توقف</code> • <code>مکث</code> / <code>ادامه</code> {play}</td><td>قطع کامل پخش یا مکث و ادامه فوری (با ذخیره خودکار دقیقه فیلم)</td></tr>
<tr><td><code>تکرار</code> / <code>رسانه بعدی</code></td><td>تکرار مداوم رسانه فعلی یا پرش به مورد بعدی در زمان فعال بودن صف</td></tr>
<tr><td><code>-10%</code> • <code>100%</code> • <code>+10%</code> • <code>بیصدا</code> / <code>باصدا</code> {vol}</td><td>تنظیم سطح صدای پخش از <code>1%</code> تا <code>200%</code> و قطع یا وصل صدا</td></tr>
<tr><td><code>-10s</code> / <code>+10s</code> • <code>-30s</code> / <code>+30s</code> • <code>-5m</code> / <code>+5m</code> {right}</td><td>عقب و جلو بردن دقیق زمان (برای فیلم ها پرش <code>30</code> ثانیه و <code>5</code> دقیقه نمایش داده می شود)</td></tr>
<tr><td><code>بستن پنل</code> • <code>باز کردن پنل</code></td><td>بستن موقت ظاهر پنل برای خلوت ماندن گروه بدون قطع شدن پخش و بازگردانی دوباره با یک کلیک</td></tr>
</table>
<p>{tv} <b>نکته تنظیمات رسانه:</b> در کنار دکمه های پنل پلیر، با دستور <code>تنظیمات سینما</code> می توانید کیفیت پیش فرض گروه (متعادل 480p، کم مصرف Eco 360p یا صوتی تنها) و پخش خودکار قسمت بعد را تغییر دهید.</p>
<footer>تنها درخواست کننده رسانه، مدیران پلیر، معاونین و مالک ربات مجاز به تغییر تنظیمات پنل هستند</footer>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_untrusted_inputs_and_formats_license_without_zwnj() {
        let p = player_card_html(
            "در حال پخش",
            "Track <script>&\"test\"'",
            "پلتفرم",
            "YouTube & Co",
            "[User <1>](tg://user?id=99)",
            None,
        );
        assert!(p.contains("Track &lt;script&gt;&amp;&quot;test&quot;&apos;"));
        assert!(p.contains("<a href=\"tg://user?id=99\">User &lt;1&gt;</a>"));
        assert!(!p.contains("<script>"));
        assert!(!p.contains('\u{200c}'));

        let start = format_start_text("<a href=\"tg://user?id=1\">Ali</a>");
        assert!(start.contains("【 Licenced By SpectorDev 】"));
        assert!(!start.contains("10.5"));
        assert!(!start.contains("Rich UI"));
        assert!(!start.contains('\u{200c}'));

        let rep = report_to_owner_html("<a href=\"tg://user?id=1\">Ali</a>", 1, "<bad & tag>");
        assert!(rep.contains("&lt;bad &amp; tag&gt;"));

        let cfg = config_player_html(
            "<a href=\"tg://user?id=1\">Owner</a>",
            &[String::from("<a href=\"tg://user?id=2\">Admin</a>")],
            "<a href=\"tg://user?id=1\">Owner</a>",
        );
        assert!(cfg.contains("<ol><li><a href=\"tg://user?id=2\">Admin</a></li></ol>"));
        assert!(!cfg.contains("<br/></td>"));
        assert!(!cfg.contains('\u{200c}'));

        let panel = text_player_panel_html();
        assert!(panel.contains("پنل پلیر و تنظیم رسانه"));
        assert!(panel.contains("توقف"));
        assert!(panel.contains("بستن پنل"));
        assert!(panel.contains("-30s"));
        assert!(panel.contains("-5m"));
        assert!(panel.contains("تنظیمات سینما"));
        assert!(!panel.contains('\u{200c}'));

        let cin = text_cinema_html();
        assert!(!cin.contains("لینک دانلود"));
        assert!(cin.contains("ارسال ویدیو داخل تلگرام"));
        assert!(cin.contains("Eco 360p"));
        assert!(!cin.contains('\u{200c}'));

        let seek = text_seek_html();
        assert!(seek.contains("+30s"));
        assert!(seek.contains("+5m"));
        assert!(!seek.contains('\u{200c}'));
    }
}
