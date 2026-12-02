# Spector Music Player Bot

ربات پخش موزیک و ویدیو در ویس‌چت گروه‌های تلگرام با مدیریت کامل پنل مالک، سودو، صف پخش، کنترل خطی و جستجوی چندمنبعه؛ توسعه‌یافته برای تیم **SpectorDev**.

- **نویسنده:** [@SeniorAlfred](https://t.me/SeniorAlfred) | گیت‌هاب: [SeniorAlfred](https://github.com/SeniorAlfred)
- **دیباگ و مشارکت:** [@devhajmeti](https://t.me/devhajmeti) | گیت‌هاب: [MetixPro](https://github.com/MetixPro)
- **کانال تیم اسپکتور:** [https://t.me/SpectorDev](https://t.me/SpectorDev)
- **گروه پشتیبانی:** [https://t.me/SpectorDevGp](https://t.me/SpectorDevGp)

---

## امکانات اصلی

- **پخش صوت و ویدیو در ویس‌چت:** پشتیبانی از یوتیوب، لینک مستقیم، فایل/پست تلگرام، ملودی (`MZ`) و موزیکدل (`MD`)
- **پنل کنترل شیشه‌ای کامل:** توقف، ادامه، بی‌صدا/باصدا، تنظیم ولوم، جلو/عقب بردن پخش، تکرار خودکار (`Loop`)، صف انتظار (`Queue`) و رد کردن (`Skip`)
- **مدیریت خودکار دستیار (Helper):** افزودن، ارتقا به ادمین ویس‌چت، شروع و بستن کامل ویس‌چت در تلگرام
- **پنل مدیریت مالک و سودو:** آمار دقیق گروه‌ها و کاربران، همگانی ارسال/فروارد (گروه و پی‌وی)، جوین اجباری، محدودیت اعضای نصب، تنظیم کاور پیش‌فرض و مدیریت دسترسی‌ها
- **نصب آسان سرور (`install.sh`):** رابط متنی `TUI` برای نصب تمام پیش‌نیازها (پایتون، `FFmpeg`، `Deno`، `MongoDB`)، ویزارد تنظیمات `.env`، ورود تعاملی اکانت هلپر و راه‌اندازی سرویس `systemd`

---

## ساختار پروژه

```text
├── main.py                  # نقطهٔ ورود اجرای ربات
├── install.sh               # اسکریپت نصب و مدیریت TUI روی سرور
├── requirements.txt         # وابستگی‌های پایتون
├── assets/                  # فایل‌های جانبی (تولید خودکار silence.mp3)
└── bot/
    ├── config.py            # تنظیمات و خواندن متغیرهای محیطی (.env)
    ├── shared.py            # کلاینت‌ها، دیتابیس MongoDB و توابع کمکی
    ├── core/
    │   ├── app.py           # راه‌اندازی اصلی ربات، هلپر و PyTgCalls
    │   └── player.py        # موتور پخش، صف انتظار و پنل شیشه‌ای
    ├── handlers/
    │   ├── controls.py      # دستورات ویس‌چت، کنترل صدا و پنل پخش
    │   ├── search.py        # جستجو، دانلود و پخش یوتیوب/ملودی/موزیکدل
    │   ├── owner.py         # پنل مالک/سودو، جوین اجباری و همگانی
    │   └── help.py          # منوهای راهنما
    └── texts/
        └── admin_help.py    # متن‌های راهنمای مدیریتی
```

---

## نصب سریع روی سرور (لینوکس)

```bash
bash <(curl -fsSL https://raw.githubusercontent.com/SpectorDev-official/Telegram-Bot-Spector-Music/main/install.sh)
```

این دستور به‌صورت خودکار مخزن را دریافت کرده و تمام مراحل نصب و تنظیمات زیر را انجام می‌دهد:
1. نصب پیش‌نیازهای سیستم (`Python >= 3.10`، `FFmpeg`، `FFprobe`، `gcc`، `Deno` و ابزارهای ساخت)
2. ساخت محیط مجازی `.venv` و نصب کتابخانه‌های [requirements.txt](requirements.txt)
3. اجرای ویزارد تعاملی برای دریافت و اعتبارسنجی `API_ID`، `API_HASH`، `BOT_TOKEN`، `SUDO_ID`، `LOG_GROUP_ID`، تنظیم `MongoDB` (محلی یا ریموت) و ورود اکانت هلپر (`Phone + OTP + 2FA` یا `SESSION_STRING`)
4. تولید فایل‌های `.env` و `start_bot.sh` و راه‌اندازی ربات به‌صورت سرویس `systemd` یا در پس‌زمینه

### دستورات مدیریت پس از نصب

در مسیر پوشهٔ پروژه (`Telegram-Bot-Spector-Music`) می‌توانید از دستورات زیر استفاده کنید:

```bash
cd Telegram-Bot-Spector-Music
./install.sh            # باز کردن کنترل سنتر TUI
./install.sh status      # نمایش وضعیت سیستم و ربات
./install.sh logs        # مشاهدهٔ آخرین لاگ‌های ربات
./install.sh restart     # راه‌اندازی مجدد ربات
./install.sh stop        # توقف ربات
./install.sh update      # بررسی و نصب نسخهٔ جدید از گیت‌هاب
./install.sh reconfigure # ویرایش تنظیمات .env یا تغییر اکانت هلپر
```

---

## بروزرسانی به نسخهٔ جدید (Update)

هر زمان نسخهٔ جدیدی در گیت‌هاب منتشر شود، بدون از دست رفتن تنظیمات (`.env` / `start_bot.sh`)، نشست‌های تلگرام (`sessions/`)، دیتابیس (`.mongo/`) و محیط مجازی (`.venv`) می‌توانید ربات را به‌سادگی بروزرسانی کنید:

- **از داخل پوشهٔ ربات:**
  ```bash
  ./install.sh update --check   # بررسی وجود نسخهٔ جدید بدون تغییر فایل‌ها
  ./install.sh update           # دریافت آخرین نسخه از گیت‌هاب، آپدیت وابستگی‌ها و ری‌استارت خودکار
  ```
- **از طریق منوی `TUI`:** دستور `./install.sh` را اجرا کرده و گزینهٔ **`7) Update Bot from GitHub`** را انتخاب کنید.
- **بروزرسانی تک‌خطی مستقیم از گیت‌هاب (مناسب حتی برای نسخه‌های قدیمی‌تر مثل `v1.0.0`):**
  ```bash
  bash <(curl -fsSL https://raw.githubusercontent.com/SpectorDev-official/Telegram-Bot-Spector-Music/main/install.sh) update
  ```

---

## مجوز

این پروژه تحت مجوز [MIT](LICENSE) منتشر شده است؛ کپی‌رایت و حقوق معنوی متعلق به تیم **SpectorDev** می‌باشد.
