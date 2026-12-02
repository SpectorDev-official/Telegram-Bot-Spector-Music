## ================================================================== ##
##                                                                    ##
##                             به نام خدا                             ##
##                                                                    ##
##                 MUSIC PLAYER SOURCE  -  Version 1                  ##
##                         ( First Edition )                          ##
##                                                                    ##
##             نویسنده        : @SeniorAlfred                         ##
##             دیباگ و مشارکت : @devhajmeti                           ##
##             تیم اسپکتور    : https://t.me/SpectorDev               ##
##                                                                    ##
## ------------------------------------------------------------------ ##
##                                                                    ##
##   این سورس متعلق به تیم اسپکتور و @SeniorAlfred می‌باشد.           ##
##   فروش، کپی و انتشار بدون اجازه ممنوع است.                         ##
##                                                                    ##
## ================================================================== ##

import asyncio
from pyrogram import filters
from pyrogram.types import InlineKeyboardMarkup, InlineKeyboardButton, CallbackQuery
from pyrogram.enums import ChatMemberStatus
from pyrogram.errors import UserNotParticipant
from bot.shared import app, groups_collection, settings_collection, safe_edit_text, safe_reply_text
from bot.config import SUDO_ID

async def check_join_status(client, message):
    if not message.from_user:
        return False
    user_id = message.from_user.id

    if user_id == SUDO_ID:
        return True

    owners_data = settings_collection.find_one({"_id": "owners"})
    if owners_data and user_id in owners_data.get("owner_ids", []):
        return True

    sudoers_data = settings_collection.find_one({"_id": "sudoers"})
    if sudoers_data and user_id in sudoers_data.get("sudo_ids", []):
        return True

    settings = settings_collection.find_one({"_id": "fsub_settings"}) or {}
    if not settings.get("is_active", False):
        return True

    channels = settings.get("channels", [])
    if not channels:
        return True

    not_joined_channels = []

    for ch in channels:
        try:
            member = await client.get_chat_member(ch["chat_id"], user_id)
            if member.status in [ChatMemberStatus.LEFT, ChatMemberStatus.BANNED]:
                not_joined_channels.append(ch)
        except UserNotParticipant:
            not_joined_channels.append(ch)
        except Exception:
            not_joined_channels.append(ch)

    if not_joined_channels:
        buttons = []
        for ch in not_joined_channels:
            channel_name = ch.get('title', 'کانال')
            buttons.append([InlineKeyboardButton(f"عضویت در {channel_name}", url=ch["link"])])
        
        try:
            await message.reply_text(
                "◕  **کاربر گرامی، برای استفاده از ربات ابتدا باید در کانال‌های زیر عضو شوید:**",
                reply_markup=InlineKeyboardMarkup(buttons)
            )
        except:
            pass
        return False

    return True


TEXT_TELEGRAM = """
بخش پخش فایل تلگرام 

⊹ برای پخش موزیک یا ویدیو از داخل تلگرام:
1. ابتدا فایل مورد نظر را در گروه ارسال کنید.
2. روی فایل ارسال شده ریپلای (پاسخ) کنید.
3. دستور زیر را ارسال نمایید.

📌 به فارسی :
✧ `پخش`

📌 To English :
✧ `play`
"""

TEXT_MELODY = """
بخش پخش ملودی (جستجو)

⊹ برای پخش موزیک از طریق جستجوی نام :
دستور زیر را به همراه نام آهنگ آن ارسال کنید.

📌 به فارسی :
✧ `پخش [نام آهنگ]`

📌 To English :
✧ `play [Query or Link]`
"""

TEXT_YOUTUBE = """
بخش پخش یوتیوب

⊹ برای پخش ویدیو یا آهنگ از یوتیوب:
دستور زیر را به همراه لینک یوتیوب یا نام ویدیو ارسال کنید.

📌 به فارسی :
✧ `پخش [لینک یوتیوب]`

📌 To English :
✧ `play [YouTube Link]`
"""

TEXT_DEPUTY = """
⊹ با این دستورات میتوانید کاربر موردنظر خود را به لیست معاونان ربات اضافه یا از لیست حذف نمایید.
❪ ریپلای ، یوزرنیم ، آیدی عددی و سلف مانند❫

📌 به فارسی :
✧ `ارتقا معاون پلیر`
✧ `عزل معاون پلیر`

📌 To English :
✧ `SetDeputy Player`
✧ `RemDeputy Player`
┈┅━─━─•◈•─━─━┅┈
با این دستورات میتوانید لیست معاونان ربات را مشاهده یا پاکسازی کنید.

📌 به فارسی :
✧ `لیست معاون پلیر`
✧ `پاکسازی لیست معاون پلیر`

📌 To English :
✧ `ListDeputy Player`
✧ `ClearListDeputy Player`
"""

TEXT_USER_ADMIN = """
بخش مدیران 
⊹ با این دستورات میتوانید کاربر موردنظر خود را به لیست مدیران ربات اضافه یا از لیست حذف نمایید.
❪ ریپلای ، یوزرنیم ، آیدی عددی و سلف مانند❫

📌 به فارسی :
✧ `ارتقا مقام پلیر`
✧ `عزل مقام پلیر`

📌 To English :
✧ `Promote Player`
✧ `Demote Player`
┈┅━─━─•◈•─━─━┅┈
با این دستورات میتوانید لیست مدیران ربات را مشاهده یا پاکسازی کنید.

📌 به فارسی :
✧ `لیست مدیران`
✧ `پاکسازی لیست مدیران`

📌 To English :
✧ `ListAdmin Player`
✧ `ClearListAdmin Player`
"""

TEXT_CONFIG = """
بخش پیکربندی 
با این دستور میتوانید تمامی مدیران گروه را مدیر ربات و سازنده گپ را مالک ربات نمایید.
و مدیران جدید توی دیتابیس بروزرسانی کنید .

📌 به فارسی :
✧ `پیکربندی`

📌 To English :
✧ `Config Player`
"""

TEXT_CONTROL = """
⊹ با این دستورات میتوانید موزیک یا ویدیو را پخش یا به کلی متوقف کنید.

📌 به فارسی :
✧ `پخش`
✧ `توقف`
✧ `اتمام`

📌 To English :
✧ `play`
✧ `Stop`
✧ `End`
"""

TEXT_PAUSE_RESUME = """
⊹ با این دستورات میتوانید پخش جاری را موقتاً متوقف (مکث) یا دوباره ادامه دهید.

📌 به فارسی :
✧ `مکث`
✧ `ادامه`

📌 To English :
✧ `Pause`
✧ `Resume`
"""

TEXT_NEXT = """
⊹ با این دستور میتوانید موزیک فعلی را رد کنید و به موزیک بعدی در صف بروید.

📌 به فارسی :
✧ `بعدی`

📌 To English :
✧ `Skip`
✧ `Next`
"""

TEXT_MUTE = """
⊹ با این دستورات میتوانید صدای ربات را در کال قطع یا وصل کنید و یا میزان صدا را تغییر دهید.

📌 به فارسی :
✧ `بیصدا`
✧ `باصدا`
✧ `صدا [عدد 1 تا 200]`

📌 To English :
✧ `Mute`
✧ `Unmute`
✧ `Volume [Number]`
"""

TEXT_USER_STATS = """
⊹ با این دستورات میتوانید ببینید که کاربران چند درصد و چند ساعت و چند دقیقه توی ویس کال بودن زمانی که ربات داشت آهنگ پلی می‌کرد و مشخصات کاربر کاملا قابل نمایش است .

📌 به فارسی :
✧ `آیدی`
✧ `ایدی`

📌 To English :
✧ `id`
"""

TEXT_CALL = """
⊹ با این دستورات میتوانید ربات را به صورت دستی به کال دعوت کنید یا از کال اخراج کنید.

📌 به فارسی :
✧ `شروع کال`
✧ `بستن کال`

📌 To English :
✧ `Start Call`
✧ `Close Call`
"""

TEXT_PING = """
⊹ با این دستورات میتوانید ببینید آیا ربات آنلاین هست؟ سرعتش چطوره؟ آیا ربات اسپکتور پلیر سرعتش بیشتره یا ربات پولی؟

📌 به فارسی :
✧ `پینگ`
✧ `آنلاینی`

📌 To English :
✧ `ping`
✧ `Online`
"""

TEXT_SEEK = """
⊹ با این دستورات میتوانید موزیک را به ثانیه مورد نظر جلو یا عقب ببرید.

📌 به فارسی :
✧ `جلو [ثانیه]`
✧ `عقب [ثانیه]`

📌 To English :
✧ `Seek [Seconds]`
"""

TEXT_QUEUE_MODE = """
⊹ با این دستورات میتوانید حالت صف (لیست انتظار) را فعال یا غیرفعال کنید تا کاربران بتوانند درخواست دهند.

📌 به فارسی :
✧ `لیست انتظار فعال`
✧ `لیست انتظار غیرفعال`
✧ `صف`

📌 To English :
✧ `Queue On`
✧ `Queue Off`
✧ `Queue List`
"""

TEXT_PLAY_MODE = """
⊹ با این دستور میتوانید حالت تکرار موزیک جاری را فعال یا غیرفعال کنید.

📌 به فارسی :
✧ `تکرار`

📌 To English :
✧ `Loop`
"""


@app.on_message(filters.regex(r"^(راهنما|help)$") & filters.group)
async def help_command(client, message):
    is_installed = groups_collection.find_one({"_id": message.chat.id})
    if not is_installed:
        await message.reply_text("❌ ربات در این گروه نصب نشده است!\nلطفا مالک گروه دستور «نصب» را ارسال کند.")
        return

    if not await check_join_status(client, message):
        return
    
    user_id = message.from_user.id
    text = "◄ بر روی دکمه انتخابی کلیک کنید :"

    buttons = [
        [InlineKeyboardButton("• پخش رسانه و حالت آن", callback_data=f"help_menu_media|{user_id}")],
        [InlineKeyboardButton("• مدیریتی", callback_data=f"help_menu_admin|{user_id}"), InlineKeyboardButton("• کاربری", callback_data=f"help_menu_user|{user_id}")],
        [InlineKeyboardButton("• پرش به جلو و پرش به عقب", callback_data=f"help_menu_seek|{user_id}")],
        [InlineKeyboardButton("• بستن منو •", callback_data=f"help_close_panel|{user_id}")]
    ]

    await safe_reply_text(message, text, reply_markup=InlineKeyboardMarkup(buttons))

@app.on_callback_query(filters.regex(r"^help_menu_(.*)\|(.*)"))
async def help_menu_handler(client, callback_query: CallbackQuery):
    data = callback_query.matches[0].group(1)
    requester_id = int(callback_query.matches[0].group(2))
    
    if callback_query.from_user.id != requester_id:
        return await callback_query.answer("شما دسترسی به این منو را ندارید.", show_alert=True)

    text = "◄ بر روی دکمه انتخابی کلیک کنید :"
    buttons = []

    if data == "main":
        buttons = [
            [InlineKeyboardButton("• پخش رسانه و حالت آن", callback_data=f"help_menu_media|{requester_id}")],
            [InlineKeyboardButton("• مدیریتی", callback_data=f"help_menu_admin|{requester_id}"), InlineKeyboardButton("• کاربری", callback_data=f"help_menu_user|{requester_id}")],
            [InlineKeyboardButton("• پرش به جلو و پرش به عقب", callback_data=f"help_menu_seek|{requester_id}")],
            [InlineKeyboardButton("• بستن منو •", callback_data=f"help_close_panel|{requester_id}")]
        ]

    elif data == "media":
        buttons = [
            [InlineKeyboardButton("• فایل تلگرام", callback_data=f"help_text_telegram|{requester_id}"), InlineKeyboardButton("• ملودی", callback_data=f"help_text_link|{requester_id}")],
            [InlineKeyboardButton("• یوتوب", callback_data=f"help_text_youtube|{requester_id}")],
            [InlineKeyboardButton("• حالت پخش (تکرار)", callback_data=f"help_text_playmode|{requester_id}")],
            [InlineKeyboardButton("• افزودن به لیست انتظار", callback_data=f"help_text_queueadd|{requester_id}")],
            [InlineKeyboardButton("🔙 بازگشت", callback_data=f"help_menu_main|{requester_id}")]
        ]

    elif data == "user":
        buttons = [
            [InlineKeyboardButton("• پیکربندی", callback_data=f"help_text_config|{requester_id}")],
            [InlineKeyboardButton("• معاون", callback_data=f"help_text_owner|{requester_id}"), InlineKeyboardButton("• ادمین", callback_data=f"help_text_admin|{requester_id}")],
            [InlineKeyboardButton("🔙 بازگشت", callback_data=f"help_menu_main|{requester_id}")]
        ]

    elif data == "admin":
        buttons = [
            [InlineKeyboardButton("• پخش و توقف", callback_data=f"help_text_control|{requester_id}")],
            [InlineKeyboardButton("• مکث و ادامه", callback_data=f"help_text_pauseresume|{requester_id}")],
            [InlineKeyboardButton("• بعدی", callback_data=f"help_text_nextprev|{requester_id}")],
            [InlineKeyboardButton("• صدا و بیصدا", callback_data=f"help_text_mute|{requester_id}")],
            [InlineKeyboardButton("• آیدی کاربر", callback_data=f"help_text_userstats|{requester_id}")],
            [InlineKeyboardButton("• مدیریت کال", callback_data=f"help_text_call|{requester_id}"), InlineKeyboardButton("• آنلاینی", callback_data=f"help_text_ping|{requester_id}")],
            [InlineKeyboardButton("🔙 بازگشت", callback_data=f"help_menu_main|{requester_id}")]
        ]

    elif data == "seek":
        buttons = [
            [InlineKeyboardButton("• جابجایی", callback_data=f"help_text_seekfw|{requester_id}")],
            [InlineKeyboardButton("🔙 بازگشت", callback_data=f"help_menu_main|{requester_id}")]
        ]

    try:
        await callback_query.answer()
    except Exception:
        pass
    await safe_edit_text(callback_query.message, text, reply_markup=InlineKeyboardMarkup(buttons))

@app.on_callback_query(filters.regex(r"^help_text_(.*)\|(.*)"))
async def help_text_handler(client, callback_query: CallbackQuery):
    data = callback_query.matches[0].group(1)
    requester_id = int(callback_query.matches[0].group(2))

    if callback_query.from_user.id != requester_id:
        return await callback_query.answer("شما دسترسی به این منو را ندارید.", show_alert=True)
    
    display_text = "متن این بخش هنوز تنظیم نشده است."
    
    back_target = "main"

    if data == "telegram":
        display_text = TEXT_TELEGRAM
        back_target = "media"
    elif data == "link":
        display_text = TEXT_MELODY
        back_target = "media"
    elif data == "youtube":
        display_text = TEXT_YOUTUBE
        back_target = "media"

    elif data == "owner":
        display_text = TEXT_DEPUTY
        back_target = "user"
    elif data == "admin": 
        display_text = TEXT_USER_ADMIN
        back_target = "user"
    elif data == "config":
        display_text = TEXT_CONFIG
        back_target = "user"

    elif data == "control":
        display_text = TEXT_CONTROL
        back_target = "admin"
    elif data == "pauseresume":
        display_text = TEXT_PAUSE_RESUME
        back_target = "admin"
    elif data == "nextprev":
        display_text = TEXT_NEXT
        back_target = "admin"
    elif data == "mute":
        display_text = TEXT_MUTE
        back_target = "admin"
    elif data == "userstats":
        display_text = TEXT_USER_STATS
        back_target = "admin"
    elif data == "call":
        display_text = TEXT_CALL
        back_target = "admin"
    elif data == "ping":
        display_text = TEXT_PING
        back_target = "admin"

    elif data == "playmode":
        display_text = TEXT_PLAY_MODE
        back_target = "media"
    elif data == "queueadd":
        display_text = TEXT_QUEUE_MODE
        back_target = "media"
    elif data in ["seekfw", "seekrw"]:
        display_text = TEXT_SEEK
        back_target = "seek"
    
    buttons = [
        [InlineKeyboardButton("🔙 بازگشت", callback_data=f"help_menu_{back_target}|{requester_id}")]
    ]
    
    try:
        await callback_query.answer()
    except Exception:
        pass
    await safe_edit_text(callback_query.message, display_text, reply_markup=InlineKeyboardMarkup(buttons))

@app.on_callback_query(filters.regex(r"^help_close_panel\|(.*)"))
async def close_help_panel_cmd(client, callback_query: CallbackQuery):
    requester_id = int(callback_query.matches[0].group(1))
    
    if callback_query.from_user.id != requester_id:
        return await callback_query.answer("شما دسترسی ندارید", show_alert=True)
        
    chat_id = callback_query.message.chat.id
    try:
        await callback_query.message.delete()
        await client.send_message(chat_id, f" منو توسط {callback_query.from_user.mention} بسته شد.")
    except:
        pass
