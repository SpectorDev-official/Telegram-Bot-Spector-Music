<div align="center">

<a href="https://github.com/SpectorDev-official/Telegram-Bot-Spector-Music">
  <img src="assets/hero-banner.svg" alt="Spector Music Bot - Pure Rust Engine" width="100%" />
</a>

<br/><br/>

[![Language: Rust](https://img.shields.io/badge/Rust-1.97%2B%20(Edition%202024)-f97316?style=for-the-badge&logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![MTProto: ferogram](https://img.shields.io/badge/MTProto-ferogram%200.6.8-22d3ee?style=for-the-badge&logo=telegram&logoColor=white)](https://crates.io/crates/ferogram)
[![WebRTC: tgcalls](https://img.shields.io/badge/Voice%20%26%20Video-tgcalls%20WebRTC-8b5cf6?style=for-the-badge)](rust/tgcalls)
[![Database: MongoDB](https://img.shields.io/badge/Database-MongoDB-10b981?style=for-the-badge&logo=mongodb&logoColor=white)](https://www.mongodb.com/)
[![Version](https://img.shields.io/badge/Release-v2.1.0--rust-0ea5e9?style=for-the-badge)](VERSION)
[![License: MIT](https://img.shields.io/badge/License-MIT-334155?style=for-the-badge)](LICENSE)

<h3>
  نسل جدید ربات پخش موزیک و ویدیو در ویس‌چت تلگرام — بازنویسی‌شده به‌صورت کامل با زبان <b>Rust</b>
</h3>

<p>
  <b>معمار و توسعه‌دهنده نسخه Rust:</b>
  <a href="https://github.com/Metixpro"><b>MetixPro</b></a>
  (<a href="https://t.me/devhajmeti">@devhajmeti</a>)
  &nbsp;•&nbsp;
  <b>کانال رسمی:</b> <a href="https://t.me/SpectorDev">@SpectorDev</a>
  &nbsp;•&nbsp;
  <b>پشتیبانی:</b> <a href="https://t.me/SpectorDevGp">@SpectorDevGp</a>
</p>

</div>

---

## معرفی نسخه Pure Rust (`v2.1.0-rust`)

در نسخه دوم، تمام هسته ربات از پایتون (`Kurigram` و `PyTgCalls`) به **Rust خالص** روی پشته بومی **`ferogram` + `tgcalls` + `Tokio`** مهاجرت کرده است تا بدون وابستگی به مفسر پایتون و محدودیت `GIL`، بیشترین سرعت، کمترین مصرف حافظه و بالاترین پایداری را در گروه‌های شلوغ ارائه دهد.

- **استریم مستقیم صوت و ویدیو:** پخش از یوتیوب، ملودی (SoundCloud)، لینک مستقیم و فایل/پست تلگرام با `yt-dlp`، `Deno` و `FFmpeg`
- **بخش یکپارچه سینما (فیلم و سریال موورا):** جستجو با `فیلم <نام>` / `سریال <نام>`، کاروسل کاور و مشخصات کامل (`IMDb`، خلاصه داستان، بازیگران، تیزر)، انتخاب کیفیت (`720p`/`1080p`/دوبله)، فصل و قسمت، ادامه تماشا (`Bookmark`) و پخش خودکار قسمت بعدی با سطوح دسترسی چندلایه و احراز هویت خودکار رله
- **دانلودر همه‌کاره لینک (`دانلود <لینک>`):** گوگل‌درایو (با عبور از هشدار فایل حجیم)، گوگل داکس/شیتس/اسلایدز، دراپ‌باکس، مدیافایر، گیت‌هاب، وان‌درایو، یوتیوب، اینستاگرام، تیک‌تاک، ایکس، ساندکلود، آپارات، بیش از ۱۰۰۰ سایت و هر فایل مستقیم تا سقف `1950 MB` با پشتیبانی از ریپلای روی لینک و محافظت `SSRF`
- **چسباندن زنده زیرنویس فارسی و پراکسی استریم:** رندر لحظه‌ای زیرنویس فارسی با فونت `Vazirmatn-Bold` روی تماس تصویری و حفظ زیرنویس در آپلود MP4
- **کانال کش سراسری (`CINEMA_CACHE_CHAT_ID`) و تحویل مستقیم فایل در تلگرام:** پنل مدیریت کانال کش برای مالک/سودو و ارسال فوری (<۱ ثانیه) از آرشیو برای سینما، یوتیوب، ملودی و دانلودر همه‌کاره
- **سامانه پیشرفته چند هلپره (`Multi-Helper`):** مدیریت چندین اکانت دستیار هم‌زمان داخل پنل مالک، ورود زنده با **کیبورد شیشه‌ای کد تایید (`OTP`) و رمز دو مرحله‌ای (`2FA`)**، واردسازی `Session String` (`ferogram` / `Pyrogram` / `Telethon`) و **Failover خودکار** به هلپر پشتیبان
- **سطوح دسترسی سخت‌گیرانه (`Deny-by-Default RBAC`):** جداسازی دقیق نقش‌های ربات (`نویسنده > مالک > معاون > سودو فعال`) و گروه (`مالک گروه > معاون پلیر > ادمین پلیر > درخواست‌کننده`)
- **پنل‌های تعاملی جمع‌شونده:** بستن پنل موزیک یا پنل مدیریت، پیام را پاک نمی‌کند؛ همان کارت با نام بسته‌کننده و دکمه **باز کردن پنل** ویرایش می‌شود تا با یک کلیک وضعیت زنده برگردد
- **پاسخ‌گویی دقیق با ریپلای مستقیم:** ریپلای خودکار روی تمام دستورات کاربر با بازیابی چندمرحله‌ای خطای تاپیک یا پیام حذف‌شده

---

## مقایسه سرعت، حافظه و هندلینگ (Rust در برابر Python)

<div align="center">
  <img src="assets/rust-vs-python-bench.svg" alt="Rust vs Python Animated Benchmark" width="100%" />
</div>

<br/>

| شاخص اندازه‌گیری‌شده (سخت‌افزار واحد `Linux x86_64`) | نسخه قدیمی (`Python`) | نسخه جدید (`Pure Rust`) | برتری نسخه Rust |
| :--- | :--- | :--- | :--- |
| **زمان استارتاپ سرد (`Cold Boot`)** | `1,017.5 ms` | **`4.53 ms`** | **۲۲۴× سریع‌تر** |
| **مصرف رم زنده (`RSS`)** | `100.4 MiB` *(فقط ایمپورت قبل از اتصال)* | **`27.7 MiB`** *(با ۲ کلاینت متصل + WebRTC + Mongo)* | **۳.۶× سبک‌تر** |
| **۱۰۰ هزار عملیات کارت UI و تایم‌لاین** | `180.28 ms` | **`13.57 ms`** *(کامپایل `-O3` و بدون GIL)* | **۱۳.۳× سریع‌تر** |
| **حجم استقرار روی سرور** | `223.5 MiB` *(فقط `.venv` بدون OS Python)* | **`78.2 MiB`** *(تک‌باینری مستقل بدون `.venv`)* | **۲.۸۶× کم‌حجم‌تر** |
| **تست فشار هم‌زمان (`Stress Test`)** | تک‌ریسمانی تحت قفل `GIL` | **`250` درخواست Flood `429/500` + `500` قفل در `3.27s`** | **۰ خطا / ۲۹ از ۲۹ تست موفق** |

<details>
<summary><b>مشاهده نسخه تصویر گرافیکی مقایسه کامل (PNG باکیفیت)</b></summary>
<br/>
<div align="center">
  <img src="assets/benchmark-comparison.png" alt="Rust vs Python Benchmark High-DPI Card" width="96%" />
</div>
</details>

---

## معماری پردازش و سامانه چند هلپره

<div align="center">
  <img src="assets/architecture-flow.svg" alt="Spector Rust Architecture Pipeline" width="100%" />
</div>

---

## ساختار مخزن

```text
├── install.sh                       # اسکریپت نصب، کامپایل Rust و کنترل سنتر سرور لینوکس
├── VERSION                          # شناسه نسخه فعلی (v2.1.0-rust)
├── LICENSE                          # مجوز انتشار MIT
├── assets/
│   ├── fonts/Vazirmatn-Bold.ttf     # فونت فارسی رندر زنده زیرنویس
│   ├── hero-banner.svg              # بنر متحرک صفحه معرفی
│   ├── rust-vs-python-bench.svg     # نمودار متحرک بنچمارک Rust vs Python
│   ├── architecture-flow.svg        # دیاگرام متحرک معماری و Multi-Helper
│   ├── benchmark-comparison.png     # کارت گرافیکی بنچمارک
│   └── silence.mp3                  # فایل سکوت جهت باز نگه داشتن ویس‌چت
└── rust/
    ├── tgcalls/                     # هسته تماس صوتی و تصویری WebRTC بومی
    └── app/
        ├── Cargo.toml               # وابستگی‌های خالص Rust (بدون Python / PyO3)
        ├── Cargo.lock               # نسخه قفل‌شده وابستگی‌ها
        └── src/
            ├── main.rs              # نقطه ورود، اتصال هم‌زمان ربات و هلپرها، آرگومان‌های CLI
            ├── config.rs            # بارگذاری امن .env و تنظیمات مسیرها
            ├── db.rs                # مدل‌ها و عملیات MongoDB (گروه‌ها، کاربران، چند هلپره)
            ├── state.rs             # وضعیت زنده پخش، قفل‌های چت و کش هلپرها
            ├── helpers.rs           # پنل مدیریت هلپرها، ورود OTP/2FA، سشن و Failover
            ├── bot_api.rs           # کلاینت Bot API با پشتیبانی Rich HTML، ریپلای و بازیابی خطا
            ├── session_migrate.rs   # تبدیل خودکار سشن‌های Pyrogram/Telethon به ferogram
            ├── media.rs             # موتور جستجو و دانلود غیرمسدودکننده (yt-dlp + ffprobe)
            ├── media_delivery.rs    # تحویل مستقیم فایل در تلگرام و یکپارچه‌سازی کانال کش
            ├── universal_dl.rs      # دانلودر همه‌کاره لینک (درایو، شبکه‌های اجتماعی، لینک مستقیم)
            ├── stream_proxy.rs      # پراکسی استریم رنج‌دار و کش حافظه/دیسک
            ├── sub_pipe.rs          # پایپ رندر زنده زیرنویس فارسی روی جریان ویدیو
            ├── cinema.rs            # کلاینت رله سینما موورا، ثبت‌نام خودکار ربات و رتبه‌بندی کیفیت
            ├── telegram_helpers.rs  # هماهنگ‌کننده پخش، مانیتور ویس‌چت و مجوزهای گروه
            ├── format.rs / texts.rs / markups.rs / emoji.rs
            ├── stress_tests.rs      # مجموعه تست فشار هم‌زمان و تزریق خطای Flood
            └── handlers/
                ├── player.rs        # نصب گروه، تنظیمات، پخش فایل و کنترل پنل شیشه‌ای
                ├── controls.rs      # مکث، ادامه، صدا، جابه‌جایی، پینگ، آیدی و بستن/بازگشایی پنل
                ├── search.rs        # جستجوی یوتیوب، ملودی، موزیکدل و دانلودر همه‌کاره لینک
                ├── cinema.rs        # دستور فیلم/سریال، کاروسل کاور، دسترسی گروهی و پخش خودکار قسمت بعدی
                ├── owner.rs         # پنل مالک/معاون/سودو، پنل کش، جوین اجباری و ارسال همگانی
                └── help.rs          # پنل راهنمای دسته‌بندی‌شده
```

---

## نصب سریع روی سرور لینوکس

روی توزیع‌های **Ubuntu / Debian / RHEL / Fedora / Arch** (معماری `x86_64` و `aarch64`):

```bash
# نصب سریع و اجرای کنترل سنتر:
bash <(curl -fsSL https://raw.githubusercontent.com/SpectorDev-official/Telegram-Bot-Spector-Music/main/install.sh)

# اجرای مستقیم دستورات از راه دور با -- :
bash <(curl -fsSL https://raw.githubusercontent.com/SpectorDev-official/Telegram-Bot-Spector-Music/main/install.sh) -- --update
bash <(curl -fsSL https://raw.githubusercontent.com/SpectorDev-official/Telegram-Bot-Spector-Music/main/install.sh) -- --uninstall --purge
```

مراحل خودکار اسکریپت `install.sh`:
1. **پیش‌نیازهای بومی و رسانه:** نصب ابزارهای پایه، `FFmpeg`/`FFprobe`، باینری مستقل `yt-dlp` و `Deno` در مسیر `.bin/`
2. **باینری آماده یا کامپایل بومی Rust:** دریافت باینری بهینه `x86_64` از Release (یا کامپایل خودکار `cargo build --release --locked` با `Rust >= 1.97` در `rust/bin/music-player-bot`)
3. **پیکربندی تعاملی و دیتابیس:** راه‌اندازی **MongoDB** پورتابل (با تشخیص خودکار `AVX` / بدون نیاز به `AVX` در سرورهای اقتصادی)، ساخت امن `.env` با اعتبارسنجی آنلاین توکن ربات
4. **اتصال هلپر و سرویس پایدار:** ورود تعاملی اکانت دستیار از ترمینال (`--login-helper`) یا افزودن مستقیم از پنل مالک تلگرام، به همراه نصب سرویس `systemd` (`spector-music-bot`)

<details open>
<summary><b>دستورات مدیریت پس از نصب (<code>install.sh</code> با پرچم‌های <code>--</code>)</b></summary>

```bash
cd Telegram-Bot-Spector-Music
./install.sh                      # باز کردن کنترل سنتر تعاملی
./install.sh --status             # نمایش وضعیت سیستم، Rust، MongoDB و PID زنده
./install.sh --build              # کامپایل مجدد نسخه بهینه Rust
./install.sh --check              # تست کامل ابزارها، سشن‌ها و دیتابیس
./install.sh --session            # ورود یا جایگزینی سشن اکانت هلپر
./install.sh --logs               # مشاهده زنده لاگ‌ها
./install.sh --restart            # راه‌اندازی مجدد سرویس
./install.sh --update             # دریافت آخرین آپدیت از GitHub (بدون کامپایل اضافی در تغییرات اسکریپت)
./install.sh --uninstall          # حذف نرم سرویس و باینری (حفظ .env، سشن‌ها و دیتابیس)
./install.sh --uninstall --purge  # پاک‌سازی کامل پروژه، سشن‌ها، دیتابیس و سرویس systemd
```

*(برای سازگاری با نسخه‌های قبلی، اجرای دستورات بدون `--` مانند `./install.sh --status` و `./install.sh status` هر دو پشتیبانی می‌شوند.)*

</details>

<details>
<summary><b>راهنمای سریع دستورات ربات در گروه و پی‌وی</b></summary>

| دستور (فارسی / انگلیسی) | کاربرد |
| :--- | :--- |
| `نصب` / `حذف نصب` | فعال‌سازی یا حذف ربات در گروه (نیازمند ادمین کامل) |
| `پخش <نام یا لینک>` / `play` | جستجوی چندمنبعه (یوتیوب، ملودی، جستجوی سریع) یا پخش روی ریپلای فایل |
| `دانلود <لینک یا نام>` / `dl` / `download` | دانلود از گوگل‌درایو، شبکه‌های اجتماعی و لینک مستقیم (پشتیبانی از `صوت`/`ویدیو`/`فایل` و ریپلای روی لینک) |
| `فیلم <نام>` / `سریال <نام>` | جستجو، پیش‌نمایش کاور و مشخصات، انتخاب کیفیت و استریم زنده فیلم/سریال موورا |
| `ادامه تماشا` / `تنظیمات سینما` | مشاهده بوکمارک‌های ذخیره شده و مدیریت دسترسی اعضا، لینک دانلود و پخش خودکار |
| `شروع کال` / `بستن کال` | ورود به ویس‌چت یا خروج کامل هلپر |
| `مکث` / `ادامه` / `توقف` | توقف موقت، ادامه یا توقف کامل و پاک‌سازی صف |
| `صدا <0..200>` / `میوت` / `باصدا` | تنظیم بلندی صدا و قطع/وصل صدای ربات |
| `جلو <ثانیه>` / `عقب <ثانیه>` | جابه‌جایی زمان پخش فعلی |
| `صف` / `بعدی` / `تکرار روشن` | مشاهده صف، رفتن به ترک بعد و تکرار خودکار |
| `پینگ` / `آیدی` / `تنظیمات` | بررسی تاخیر لحظه‌ای، کارت مشخصات با دکمه کپی آیدی و پنل گروه |
| `پنل` / `مدیریت` / `پنل مالک` | باز کردن پنل مدیریت، هلپرها، جوین اجباری و ارسال همگانی |

</details>

---

## سازندگان و لایسنس

- **بازنویسی کامل به Rust، معماری جدید و بهینه‌سازی:** [**Mahdi Toossi (`MetixPro`)**](https://github.com/Metixpro) • تلگرام: [@devhajmeti](https://t.me/devhajmeti)
- **تیم و کانال رسمی اسپکتور:** [SpectorDev](https://t.me/SpectorDev) • گروه پشتیبانی: [SpectorDevGp](https://t.me/SpectorDevGp)
- **پیشینه پروژه:** نسخه اولیه پایتون پیش‌تر توسط [SeniorAlfred](https://github.com/SeniorAlfred) منتشر شده بود و در نسخه `v2.0.0-rust` به‌طور کامل بازطراحی و به Rust منتقل شد.

این پروژه تحت مجوز **[MIT](LICENSE)** منتشر شده است.
