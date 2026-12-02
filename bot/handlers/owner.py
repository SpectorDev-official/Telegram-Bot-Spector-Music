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

import os
import asyncio
import uuid
from datetime import datetime
from pyrogram import filters
from pyrogram.types import InlineKeyboardMarkup, InlineKeyboardButton, CallbackQuery
from pyrogram.errors import RPCError, FloodWait
from bot.shared import app, groups_collection, kicked_collection, settings_collection, users_collection, friendly_error, safe_edit_text, safe_reply_text, safe_send_message, DOWNLOADS_DIR
from bot.config import SUDO_ID

from bot.texts.admin_help import SUDO_HELP, VICE_HELP, OWNER_HELP, GOD_HELP

limit_wait_state = {}
fsub_wait_state = {}
min_member_wait_state = {}
broadcast_state = {}
report_wait_state = {}
add_sudo_wait_state = {}
add_owner_wait_state = {}
add_vice_wait_state = {}

OWNER_PANEL_REGEX = (
    r"^(owner_.*|back_to_owner_panel|ask_limit_num|toggle_.*|"
    r"close_panel|add_fsub_channel|del_fsub_channel|view_fsub_.*|"
    r"remove_fsub_.*|edit_fsub_.*|get_active_list_file|get_kicked_list_file|"
    r"ask_min_member|toggle_mod_.*|broadcast_.*|cancel_input_.*|"
    r"add_sudo_btn|del_sudo_btn|remove_sudo_list_.*|view_sudo_.*|"
    r"sudo_panel_home|report_to_owner|"
    r"remove_owner_list_.*|add_owner_btn|del_owner_btn|promote_to_owner_.*|"
    r"owner_vicelist|owner_addvice|add_vice_btn|remove_vice_list_.*|promote_to_vice_.*)$"
)

def get_owners():
    data = settings_collection.find_one({"_id": "owners"})
    return data.get("owner_ids", []) if data else []

def get_vices():
    data = settings_collection.find_one({"_id": "vices"})
    return data.get("vice_ids", []) if data else []

def get_sudoers():
    data = settings_collection.find_one({"_id": "sudoers"})
    return data.get("sudo_ids", []) if data else []

def is_god(user_id):
    return user_id == SUDO_ID

def is_owner(user_id):
    if user_id == SUDO_ID:
        return True
    return user_id in get_owners()

def is_vice(user_id):
    if is_owner(user_id):
        return True
    return user_id in get_vices()

def is_sudo_system_active():
    data = settings_collection.find_one({"_id": "sudo_settings"})
    if not data:
        return True
    return data.get("active", True)

def is_sudo(user_id):
    if is_vice(user_id):
        return True
    
    if not is_sudo_system_active():
        return False
        
    return user_id in get_sudoers()

async def check_menu_access(client, callback_query):
    if callback_query.message and callback_query.message.reply_to_message:
        reply = callback_query.message.reply_to_message
        
        if reply.from_user and callback_query.from_user:
            if callback_query.from_user.id != reply.from_user.id:
                await callback_query.answer("• این پنل مخصوص درخواست کننده است!", show_alert=True)
                return False
    return True

@app.on_callback_query(filters.regex(OWNER_PANEL_REGEX))
async def panel_callback_router(client, callback_query: CallbackQuery):
    if not await check_menu_access(client, callback_query):
        return

    user_id = callback_query.from_user.id
    data = callback_query.data

    if is_vice(user_id):
        if not is_owner(user_id):
            forbidden_for_vice = [
                "owner_limit", "ask_limit_num", "toggle_limit", "toggle_auto_leave",
                "owner_fsub", "toggle_fsub", "add_fsub", "del_fsub",
                "owner_addvice", "owner_vicelist", "add_vice", "remove_vice",
                "owner_addowner", "owner_ownerlist",
            ]
            
            if any(x in data for x in forbidden_for_vice):
                await callback_query.answer("⛔️ شما به عنوان معاون به این بخش دسترسی ندارید!", show_alert=True)
                return

        if is_owner(user_id) and not is_god(user_id):
            god_only_actions = ["owner_addowner", "owner_ownerlist", "add_owner_btn", "del_owner_btn", "promote_to_owner_"]
            if any(act in data for act in god_only_actions) or data.startswith("remove_owner_list_"):
                await callback_query.answer("⛔️ این بخش فقط مخصوص مدیر اصلی است!", show_alert=True)
                return

        callback_query.continue_propagation()
        return

    if is_sudo(user_id):
        allow_list = [
            "owner_stats", "owner_broadcast", "owner_sudolist", 
            "get_active_list_file", "get_kicked_list_file", 
            "broadcast_msg_pv", "broadcast_msg_group",
            "broadcast_fwd_pv", "broadcast_fwd_group", "cancel_input_broadcast",
            "owner_help", "close_panel", "sudo_panel_home", "report_to_owner",
            "cancel_input_report"
        ]
        
        if data in ["owner_sudo", "add_sudo_btn", "del_sudo_btn", "toggle_sudo_system"]:
             await callback_query.answer("⛔️ عدم دسترسی به مدیریت سودو!", show_alert=True)
             return
             
        if data.startswith("view_sudo_"):
            callback_query.continue_propagation()
            return

        if data in allow_list:
            callback_query.continue_propagation()
            return

    await callback_query.answer("متاسفم! این پنل مخصوص مالک/معاون ربات است.", show_alert=True)

@app.on_callback_query(filters.regex("^owner_help$"))
async def show_help_callback(client, callback_query: CallbackQuery):
    user_id = callback_query.from_user.id
    
    if is_god(user_id):
        help_text = GOD_HELP
        back_data = "back_to_owner_panel"
    elif is_owner(user_id):
        help_text = OWNER_HELP
        back_data = "back_to_owner_panel"
    elif is_vice(user_id):
        help_text = VICE_HELP
        back_data = "back_to_owner_panel"
    elif is_sudo(user_id):
        help_text = SUDO_HELP
        back_data = "sudo_panel_home"
    else:
        await callback_query.answer("دسترسی ندارید", show_alert=True)
        return

    reply_markup = InlineKeyboardMarkup([
        [InlineKeyboardButton("• بازگشت", callback_data=back_data)]
    ])
    
    await callback_query.message.edit_text(text=help_text, reply_markup=reply_markup)

def get_limit_panel_data():
    settings = settings_collection.find_one({"_id": "install_settings"}) or {}
    limit_count = settings.get("limit_count", 0)
    is_active = settings.get("limit_active", False)
    auto_leave = settings.get("auto_leave", False)
    
    status_text = "فعال" if is_active else "غیرفعال"
    leave_text = "فعال" if auto_leave else "غیرفعال"
    
    current_installs = groups_collection.count_documents({})
    
    text = f"""• بخش مدیریت محدودیت تعداد نصب (تعداد گروه‌ها)
    
◄ محدودیت تعیین شده: {limit_count}
◄ تعداد نصب فعلی: {current_installs}

◄ وضعیت محدودیت: {status_text}
◄ وضعیت خروج خودکار: {leave_text}"""

    btn_limit_status = "✓ محدودیت نصب فعال" if is_active else "✘ محدودیت نصب غیرفعال"
    btn_leave_status = "✓ خروج خودکار فعال" if auto_leave else "✘ خروج خودکار غیرفعال"

    reply_markup = InlineKeyboardMarkup([
        [InlineKeyboardButton("• تعیین سقف نصب", callback_data="ask_limit_num")],
        [InlineKeyboardButton(btn_limit_status, callback_data="toggle_limit_active")],
        [InlineKeyboardButton(btn_leave_status, callback_data="toggle_auto_leave")],
        [InlineKeyboardButton("• بازگشت", callback_data="back_to_owner_panel")]
    ])
    return text, reply_markup

def get_fsub_panel_data():
    settings = settings_collection.find_one({"_id": "fsub_settings"}) or {}
    is_active = settings.get("is_active", False)
    channels = settings.get("channels", [])
    
    status_text = "فعال" if is_active else "غیرفعال"
    count = len(channels)
    
    channels_list_text = ""
    if count == 0:
        channels_list_text = "لیست خالی است"
    else:
        for idx, ch in enumerate(channels):
            title = ch.get('title', ch['id'])
            channels_list_text += f"{idx + 1}. {title}\n"

    text = f"""• بخش مدیریت جوین اجباری
    
◄ وضعیت جوین: {status_text}
◄ تعداد کانال‌ها: {count}

◄ لیست کانال‌ها:
{channels_list_text}"""

    btn_status = "✓ وضعیت جوین روشن" if is_active else "✘ وضعیت جوین خاموش"

    reply_markup = InlineKeyboardMarkup([
        [InlineKeyboardButton(btn_status, callback_data="toggle_fsub_active")],
        [InlineKeyboardButton("• افزودن جوین", callback_data="add_fsub_channel"), InlineKeyboardButton("• حذف و مدیریت جوین", callback_data="del_fsub_channel")],
        [InlineKeyboardButton("• بازگشت", callback_data="back_to_owner_panel")]
    ])
    return text, reply_markup

def get_settings_panel_data():
    mod_settings = settings_collection.find_one({"_id": "module_settings"}) or {}
    yt_status = mod_settings.get("yt", True)
    mz_status = mod_settings.get("mz", True)
    md_status = mod_settings.get("md", True)

    mem_settings = settings_collection.find_one({"_id": "min_member_settings"}) or {}
    min_limit = mem_settings.get("limit", 0)

    text = f"""• بخش تنظیمات اصلی و مدیریت پخش

◄ حداقل تعداد ممبر برای نصب: {min_limit} نفر
(اگر گروهی کمتر از این تعداد باشد، ربات نصب نمی‌شود)

◄ وضعیت ماژول‌ها:
• یوتیوب: {"فعال" if yt_status else "غیرفعال"}
• ملودی: {"فعال" if mz_status else "غیرفعال"}
• موزیکدل: {"فعال" if md_status else "غیرفعال"}
"""

    btn_yt = "✓ پخش یوتیوب فعال" if yt_status else "✘ پخش یوتیوب غیرفعال"
    btn_mz = "✓ پخش ملودی فعال" if mz_status else "✘ پخش ملودی غیرفعال"
    btn_md = "✓ پخش موزیکدل فعال" if md_status else "✘ پخش موزیکدل غیرفعال"

    reply_markup = InlineKeyboardMarkup([
        [InlineKeyboardButton("• محدودیت نصب ممبر", callback_data="ask_min_member")],
        [InlineKeyboardButton(btn_yt, callback_data="toggle_mod_yt")],
        [InlineKeyboardButton(btn_mz, callback_data="toggle_mod_mz")],
        [InlineKeyboardButton(btn_md, callback_data="toggle_mod_md")],
        [InlineKeyboardButton("• بازگشت", callback_data="back_to_owner_panel")]
    ])
    return text, reply_markup

def get_sudo_manage_data():
    sudoers = get_sudoers()
    count = len(sudoers)
    is_active = is_sudo_system_active()
    status_text = "فعال" if is_active else "غیرفعال"
    
    text = f"""• بخش مدیریت سودو ها
    
◄ وضعیت سودو: {status_text}
◄ تعداد سودو ها: {count} نفر
    """

    btn_status = "✓ سودو فعال" if is_active else "✘ سودو غیرفعال"

    reply_markup = InlineKeyboardMarkup([
        [InlineKeyboardButton("• افزودن سودو", callback_data="add_sudo_btn"), InlineKeyboardButton("• حذف سودو", callback_data="del_sudo_btn")],
        [InlineKeyboardButton(btn_status, callback_data="toggle_sudo_system")],
        [InlineKeyboardButton("• بازگشت", callback_data="back_to_owner_panel")]
    ])
    return text, reply_markup

@app.on_message(filters.regex("^(پنل مالک)$"))
async def owner_panel_handler(client, message):
    if not message.from_user: return
    user_id = message.from_user.id
    if not is_vice(user_id):
        return 
    
    if is_owner(user_id):
        text = "• به پنل مدیریت مالک خوش آمدید\n\n◄ جهت مدیریت از دکمه های زیر استفاده کنید"
    else:
        text = "• به پنل مدیریت معاون خوش آمدید\n\n◄ جهت مدیریت از دکمه های زیر استفاده کنید"
        
    reply_markup = get_owner_keyboard(user_id)
    await safe_reply_text(message, text, reply_markup=reply_markup)

@app.on_message(filters.regex("^(پنل سودو)$"))
async def sudo_panel_handler(client, message):
    if not message.from_user: return
    user_id = message.from_user.id
    if not is_sudo(user_id):
        return
    text = "• به پنل مدیریت سودو خوش آمدید\n\n◄ لطفا یک گزینه را انتخاب کنید:"
    reply_markup = get_sudo_keyboard()
    await safe_reply_text(message, text, reply_markup=reply_markup)

@app.on_callback_query(filters.regex("^back_to_owner_panel$"))
async def back_to_main_owner(client, callback_query: CallbackQuery):
    user_id = callback_query.from_user.id
    if not is_vice(user_id): return
    
    if is_owner(user_id):
        text = "• به پنل مدیریت مالک خوش آمدید\n\n◄ جهت مدیریت از دکمه های زیر استفاده کنید"
    else:
        text = "• به پنل مدیریت معاون خوش آمدید\n\n◄ جهت مدیریت از دکمه های زیر استفاده کنید"

    await safe_edit_text(callback_query.message, text, reply_markup=get_owner_keyboard(user_id))

@app.on_callback_query(filters.regex("^sudo_panel_home$"))
async def back_to_main_sudo(client, callback_query: CallbackQuery):
    if not is_sudo(callback_query.from_user.id): return
    text = "• به پنل مدیریت سودو خوش آمدید\n\n◄ لطفا یک گزینه را انتخاب کنید:"
    await safe_edit_text(callback_query.message, text, reply_markup=get_sudo_keyboard())

def get_owner_keyboard(user_id):
    buttons = []
    
    buttons.append([InlineKeyboardButton("• آمار", callback_data="owner_stats")])
    
    if is_owner(user_id):
        buttons.append([
            InlineKeyboardButton("• محدودیت نصب", callback_data="owner_limit"), 
            InlineKeyboardButton("• جوین اجباری", callback_data="owner_fsub")
        ])
    
    buttons.append([
        InlineKeyboardButton("• تنظیمات", callback_data="owner_settings"), 
        InlineKeyboardButton("• پیام همگانی", callback_data="owner_broadcast")
    ])
    
    buttons.append([
        InlineKeyboardButton("• مدیریت سودو", callback_data="owner_sudo"), 
        InlineKeyboardButton("• لیست سودو", callback_data="owner_sudolist")
    ])

    if is_god(user_id):
        buttons.append([
            InlineKeyboardButton("• لیست مالک", callback_data="owner_ownerlist"), 
            InlineKeyboardButton("• افزودن مالک", callback_data="owner_addowner")
        ])
    elif is_owner(user_id):
        buttons.append([
            InlineKeyboardButton("• لیست معاون", callback_data="owner_vicelist"), 
            InlineKeyboardButton("• افزودن معاون", callback_data="owner_addvice")
        ])

    buttons.append([InlineKeyboardButton("• راهنما", callback_data="owner_help")])
    buttons.append([InlineKeyboardButton("• بستن پنل", callback_data="close_panel")])
    
    return InlineKeyboardMarkup(buttons)

def get_sudo_keyboard():
    return InlineKeyboardMarkup([
        [InlineKeyboardButton("• آمار", callback_data="owner_stats")],
        [InlineKeyboardButton("• نصب های من", callback_data="get_active_list_file"), InlineKeyboardButton("• پیام همگانی", callback_data="owner_broadcast")],
        [InlineKeyboardButton("• لیست سودو ها", callback_data="owner_sudolist"), InlineKeyboardButton("• راهنما", callback_data="owner_help")],
        [InlineKeyboardButton("• گزارش به مالک مجموعه", callback_data="report_to_owner")],
        [InlineKeyboardButton("• بستن پنل", callback_data="close_panel")]
    ])

@app.on_message(filters.regex(r"^افزودن مالک(?:\s+(@\w+|\d+))?$") & filters.user(SUDO_ID))
async def add_owner_text_cmd(client, message):
    target_user = None
    if message.reply_to_message:
        target_user = message.reply_to_message.from_user
    elif message.matches[0].group(1):
        input_data = message.matches[0].group(1)
        try:
            if input_data.isdigit():
                target_user = await client.get_users(int(input_data))
            else:
                target_user = await client.get_users(input_data)
        except:
            pass
    
    if not target_user:
        return await message.reply_text("• کاربر یافت نشد.")
    
    settings_collection.update_one({"_id": "sudoers"}, {"$pull": {"sudo_ids": target_user.id}})
    settings_collection.update_one({"_id": "vices"}, {"$pull": {"vice_ids": target_user.id}})
    
    settings_collection.update_one(
        {"_id": "owners"},
        {"$addToSet": {"owner_ids": target_user.id}},
        upsert=True
    )
    await message.reply_text(f"◂  کاربر {target_user.mention} به لیست مالکین اضافه شد.")

@app.on_message(filters.regex(r"^(حذف مالک|عزل مالک)(?:\s+(@\w+|\d+))?$") & filters.user(SUDO_ID))
async def rem_owner_text_cmd(client, message):
    target_user = None
    if message.reply_to_message:
        target_user = message.reply_to_message.from_user
    elif message.matches[0].group(2):
        input_data = message.matches[0].group(2)
        try:
            if input_data.isdigit():
                target_user = await client.get_users(int(input_data))
            else:
                target_user = await client.get_users(input_data)
        except:
            pass
            
    if not target_user:
        return await message.reply_text("• کاربر یافت نشد.")
        
    if target_user.id == message.from_user.id:
        return await message.reply_text("• شما نمی توانید خودتان را عزل کنید!")

    settings_collection.update_one(
        {"_id": "owners"},
        {"$pull": {"owner_ids": target_user.id}}
    )
    await message.reply_text(f"◂  کاربر {target_user.mention} از مقام مالکیت عزل شد.")

@app.on_message(filters.regex("^(لیست مالک)$"))
async def list_owners_text_cmd(client, message):
    if not message.from_user or not is_vice(message.from_user.id): return

    owners = get_owners()
    if not owners:
        await message.reply_text("• لیست مالکین خالی است.")
        return
        
    text = "◄ لیست مالکین ربات:\n"
    for idx, uid in enumerate(owners):
        try:
            u = await client.get_users(uid)
            name = u.mention
        except:
            name = f"کاربر ({uid})"
        text += f"{idx+1}. {name}\n"
    
    await message.reply_text(text)

async def _replace_panel_msg(client, callback_query: CallbackQuery, text, reply_markup=None):
    chat_id = callback_query.message.chat.id
    req_msg_id = callback_query.message.reply_to_message.id if callback_query.message.reply_to_message else None
    try:
        await callback_query.message.delete()
    except Exception:
        pass
    kwargs = {"reply_markup": reply_markup}
    if req_msg_id:
        kwargs["reply_to_message_id"] = req_msg_id
    sent = await safe_send_message(client, chat_id, text, **kwargs)
    if not sent and req_msg_id:
        sent = await safe_send_message(client, chat_id, text, reply_markup=reply_markup)
    return sent


@app.on_callback_query(filters.regex("^owner_addowner$") & filters.user(SUDO_ID))
async def add_owner_btn_cb(client, callback_query: CallbackQuery):
    add_owner_wait_state[callback_query.from_user.id] = True
    back_btn = InlineKeyboardMarkup([[InlineKeyboardButton("• انصراف و بازگشت", callback_data="cancel_input_owner")]])
    await _replace_panel_msg(client, callback_query, "◄ لطفا آیدی عددی یا یوزرنیم کاربر را برای افزودن به مالکین ارسال کنید:", reply_markup=back_btn)

@app.on_callback_query(filters.regex("^cancel_input_owner$") & filters.user(SUDO_ID))
async def cancel_owner_input(client, callback_query: CallbackQuery):
    user_id = callback_query.from_user.id
    if user_id in add_owner_wait_state:
        del add_owner_wait_state[user_id]
    
    text = "• به پنل مدیریت مالک خوش آمدید\n\n◄ جهت مدیریت از دکمه های زیر استفاده کنید"
    await _replace_panel_msg(client, callback_query, text, reply_markup=get_owner_keyboard(user_id))

@app.on_callback_query(filters.regex("^owner_ownerlist$") & filters.user(SUDO_ID))
async def owner_list_cb(client, callback_query: CallbackQuery):
    owners = get_owners()
    back_data = "back_to_owner_panel"
    
    if not owners:
        text = "• لیست مالکین خالی است!"
        empty_markup = InlineKeyboardMarkup([[InlineKeyboardButton("• بازگشت", callback_data=back_data)]])
        await callback_query.message.edit_text(text, reply_markup=empty_markup)
        return

    buttons = []
    for uid in owners:
        try:
            user = await client.get_users(uid)
            name = user.first_name
        except:
            name = f"User ({uid})"
        
        buttons.append([
            InlineKeyboardButton(f"🗑 {name}", callback_data=f"remove_owner_list_{uid}")
        ])
    
    buttons.append([InlineKeyboardButton("• بازگشت", callback_data=back_data)])
    text = "◄ لیست مالکین ربات (جهت حذف روی نام کلیک کنید):"
    await callback_query.message.edit_text(text, reply_markup=InlineKeyboardMarkup(buttons))

@app.on_callback_query(filters.regex(r"^remove_owner_list_(\d+)$") & filters.user(SUDO_ID))
async def remove_owner_list_cb(client, callback_query: CallbackQuery):
    target_id = int(callback_query.matches[0].group(1))
    
    if target_id == callback_query.from_user.id:
        await callback_query.answer("• شما نمی توانید خودتان را عزل کنید!", show_alert=True)
        return

    settings_collection.update_one(
        {"_id": "owners"},
        {"$pull": {"owner_ids": target_id}}
    )
    await callback_query.answer("مالک با موفقیت حذف شد", show_alert=True)
    await owner_list_cb(client, callback_query)

@app.on_message(filters.regex(r"^افزودن معاون(?:\s+(@\w+|\d+))?$"))
async def add_vice_text_cmd(client, message):
    if not message.from_user or not is_owner(message.from_user.id): return

    target_user = None
    if message.reply_to_message:
        target_user = message.reply_to_message.from_user
    elif message.matches[0].group(1):
        input_data = message.matches[0].group(1)
        try:
            if input_data.isdigit():
                target_user = await client.get_users(int(input_data))
            else:
                target_user = await client.get_users(input_data)
        except:
            pass
    
    if not target_user:
        return await message.reply_text("• کاربر یافت نشد.")
    
    settings_collection.update_one({"_id": "sudoers"}, {"$pull": {"sudo_ids": target_user.id}})
    settings_collection.update_one({"_id": "owners"}, {"$pull": {"owner_ids": target_user.id}})
    
    settings_collection.update_one(
        {"_id": "vices"},
        {"$addToSet": {"vice_ids": target_user.id}},
        upsert=True
    )
    await message.reply_text(f"◂  کاربر {target_user.mention} به لیست معاونین اضافه شد.")

@app.on_message(filters.regex(r"^(حذف معاون|عزل معاون)(?:\s+(@\w+|\d+))?$"))
async def rem_vice_text_cmd(client, message):
    if not message.from_user or not is_owner(message.from_user.id): return

    target_user = None
    if message.reply_to_message:
        target_user = message.reply_to_message.from_user
    elif message.matches[0].group(2):
        input_data = message.matches[0].group(2)
        try:
            if input_data.isdigit():
                target_user = await client.get_users(int(input_data))
            else:
                target_user = await client.get_users(input_data)
        except:
            pass
            
    if not target_user:
        return await message.reply_text("• کاربر یافت نشد.")

    settings_collection.update_one(
        {"_id": "vices"},
        {"$pull": {"vice_ids": target_user.id}}
    )
    await message.reply_text(f"◂  کاربر {target_user.mention} از مقام معاونت عزل شد.")

@app.on_message(filters.regex("^(لیست معاون)$"))
async def list_vice_text_cmd(client, message):
    if not message.from_user or not is_owner(message.from_user.id): return
    
    vices = get_vices()
    if not vices:
        await message.reply_text("• لیست معاونین خالی است.")
        return
        
    text = "◄ لیست معاونین ربات:\n"
    for idx, uid in enumerate(vices):
        try:
            u = await client.get_users(uid)
            name = u.mention
        except:
            name = f"کاربر ({uid})"
        text += f"{idx+1}. {name}\n"
    await message.reply_text(text)

@app.on_callback_query(filters.regex("^owner_addvice$"))
async def add_vice_btn_cb(client, callback_query: CallbackQuery):
    if not is_owner(callback_query.from_user.id): return
    
    add_vice_wait_state[callback_query.from_user.id] = True
    back_btn = InlineKeyboardMarkup([[InlineKeyboardButton("• انصراف و بازگشت", callback_data="cancel_input_vice")]])
    await _replace_panel_msg(client, callback_query, "◄ لطفا آیدی عددی یا یوزرنیم کاربر را برای افزودن به معاونین ارسال کنید:", reply_markup=back_btn)

@app.on_callback_query(filters.regex("^cancel_input_vice$"))
async def cancel_vice_input(client, callback_query: CallbackQuery):
    user_id = callback_query.from_user.id
    if user_id in add_vice_wait_state:
        del add_vice_wait_state[user_id]
    
    if is_owner(user_id):
        text = "• به پنل مدیریت مالک خوش آمدید\n\n◄ جهت مدیریت از دکمه های زیر استفاده کنید"
    else:
        text = "• به پنل مدیریت معاون خوش آمدید\n\n◄ جهت مدیریت از دکمه های زیر استفاده کنید"

    await _replace_panel_msg(client, callback_query, text, reply_markup=get_owner_keyboard(user_id))

@app.on_callback_query(filters.regex("^owner_vicelist$"))
async def vice_list_cb(client, callback_query: CallbackQuery):
    if not is_owner(callback_query.from_user.id): return
    
    vices = get_vices()
    back_data = "back_to_owner_panel"
    
    if not vices:
        text = "• لیست معاونین خالی است!"
        empty_markup = InlineKeyboardMarkup([[InlineKeyboardButton("• بازگشت", callback_data=back_data)]])
        await callback_query.message.edit_text(text, reply_markup=empty_markup)
        return

    buttons = []
    for uid in vices:
        try:
            user = await client.get_users(uid)
            name = user.first_name
        except:
            name = f"User ({uid})"
        
        buttons.append([
            InlineKeyboardButton(f"🗑 {name}", callback_data=f"remove_vice_list_{uid}")
        ])
    
    buttons.append([InlineKeyboardButton("• بازگشت", callback_data=back_data)])
    text = "◄ لیست معاونین ربات (جهت حذف روی نام کلیک کنید):"
    await callback_query.message.edit_text(text, reply_markup=InlineKeyboardMarkup(buttons))

@app.on_callback_query(filters.regex(r"^remove_vice_list_(\d+)$"))
async def remove_vice_list_cb(client, callback_query: CallbackQuery):
    if not is_owner(callback_query.from_user.id): return
    
    target_id = int(callback_query.matches[0].group(1))
    settings_collection.update_one(
        {"_id": "vices"},
        {"$pull": {"vice_ids": target_id}}
    )
    await callback_query.answer("معاون با موفقیت حذف شد", show_alert=True)
    await vice_list_cb(client, callback_query)

@app.on_message(filters.regex(r"^افزودن سودو(?:\s+(@\w+|\d+))?$"))
async def add_sudo_text_cmd(client, message):
    if not message.from_user or not is_vice(message.from_user.id): return 

    target_user = None
    if message.reply_to_message:
        target_user = message.reply_to_message.from_user
    elif message.matches[0].group(1):
        input_data = message.matches[0].group(1)
        try:
            if input_data.isdigit():
                target_user = await client.get_users(int(input_data))
            else:
                target_user = await client.get_users(input_data)
        except:
            pass
    
    if not target_user:
        return await message.reply_text("• کاربر یافت نشد.")
    
    if is_owner(target_user.id):
        return await message.reply_text("• این شخص مالک ربات است نمیتونید این این دستور اجرا کنید!")
    if is_vice(target_user.id) and not is_owner(message.from_user.id):
        return await message.reply_text("• شما نمیتوانید یک معاون دیگر را به سودو تنزل دهید!")

    settings_collection.update_one({"_id": "owners"}, {"$pull": {"owner_ids": target_user.id}})
    settings_collection.update_one({"_id": "vices"}, {"$pull": {"vice_ids": target_user.id}})
    
    settings_collection.update_one(
        {"_id": "sudoers"},
        {"$addToSet": {"sudo_ids": target_user.id}},
        upsert=True
    )
    await message.reply_text(f"◂  کاربر {target_user.mention} به لیست سودو اضافه شد.")

@app.on_message(filters.regex(r"^حذف سودو(?:\s+(@\w+|\d+))?$"))
async def rem_sudo_text_cmd(client, message):
    if not message.from_user or not is_vice(message.from_user.id): return

    target_id = None
    if message.reply_to_message and message.reply_to_message.from_user:
        target_id = message.reply_to_message.from_user.id
    elif message.matches[0].group(1):
        input_data = message.matches[0].group(1)
        try:
            if input_data.isdigit():
                target_id = int(input_data)
            else:
                u = await client.get_users(input_data)
                target_id = u.id
        except:
            pass
            
    if not target_id:
        return await message.reply_text("• کاربر یافت نشد.")

    settings_collection.update_one(
        {"_id": "sudoers"},
        {"$pull": {"sudo_ids": target_id}}
    )
    await message.reply_text(f"◂  کاربر {target_id} از لیست سودو حذف شد.")

@app.on_message(filters.regex(r"^عزل سودو(?:\s+(@\w+|\d+))?$"))
async def azl_sudo_text_cmd(client, message):
    if not message.from_user or not is_vice(message.from_user.id): return

    target_user = None
    if message.reply_to_message:
        target_user = message.reply_to_message.from_user
    elif message.matches[0].group(1):
        input_data = message.matches[0].group(1)
        try:
            if input_data.isdigit():
                target_user = await client.get_users(int(input_data))
            else:
                target_user = await client.get_users(input_data)
        except:
            pass
            
    if not target_user:
        return await message.reply_text("• کاربر یافت نشد.")

    if is_owner(target_user.id):
        return await message.reply_text("• این شخص مالک ربات است نمیتونید این این دستور اجرا کنید!")
    if is_vice(target_user.id) and not is_owner(message.from_user.id):
        return await message.reply_text("• شما نمیتوانید یک معاون دیگر را به سودو تنزل دهید!")

    settings_collection.update_one(
        {"_id": "sudoers"},
        {"$pull": {"sudo_ids": target_user.id}}
    )
    await message.reply_text(f"◂  کاربر {target_user.mention} با موفقیت عزل شد.")

@app.on_message(filters.regex("^(لیست سودو)$"))
async def list_sudo_text_cmd(client, message):
    if not message.from_user or not is_sudo(message.from_user.id): return

    sudoers = get_sudoers()
    if not sudoers:
        await message.reply_text("• لیست سودو خالی است.")
        return
        
    text = "◄ لیست سودو های ربات:\n"
    for idx, uid in enumerate(sudoers):
        try:
            u = await client.get_users(uid)
            name = u.mention
        except:
            name = f"کاربر ({uid})"
        text += f"{idx+1}. {name}\n"
    
    await message.reply_text(text)

async def send_sudo_list_msg(client, message_obj, is_callback=False):
    sudoers = get_sudoers()
    sender_id = message_obj.from_user.id
    
    if is_vice(sender_id):
        back_data = "back_to_owner_panel"
    else:
        back_data = "sudo_panel_home"
    
    if not sudoers:
        text = "• لیست سودو خالی است!"
        empty_markup = InlineKeyboardMarkup([[InlineKeyboardButton("• بازگشت", callback_data=back_data)]])
        if is_callback:
            await message_obj.message.edit_text(text, reply_markup=empty_markup)
        else:
            await message_obj.reply_text(text, reply_markup=empty_markup)
        return

    buttons = []
    for uid in sudoers:
        try:
            user = await client.get_users(uid)
            name = user.first_name
        except:
            name = f"User ({uid})"
        
        buttons.append([InlineKeyboardButton(f"👤 {name}", callback_data=f"view_sudo_{uid}")])
    
    buttons.append([InlineKeyboardButton("• بازگشت", callback_data=back_data)])
    
    text = "◄ لیست سودو های ربات:"
    if is_callback:
        await message_obj.message.edit_text(text, reply_markup=InlineKeyboardMarkup(buttons))
    else:
        await message_obj.reply_text(text, reply_markup=InlineKeyboardMarkup(buttons))

@app.on_callback_query(filters.regex("^owner_sudolist$"))
async def owner_sudolist_cb(client, callback_query: CallbackQuery):
    if not is_sudo(callback_query.from_user.id): return
    await send_sudo_list_msg(client, callback_query, is_callback=True)

@app.on_callback_query(filters.regex(r"^view_sudo_(\d+)$"))
async def view_sudo_cb(client, callback_query: CallbackQuery):
    if not is_sudo(callback_query.from_user.id): return
    
    target_id = int(callback_query.matches[0].group(1))
    viewer_id = callback_query.from_user.id
    
    try:
        user = await client.get_users(target_id)
        info = f"""• اطلاعات سودو:

◄ نام: {user.first_name}
◄ یوزرنیم: @{user.username if user.username else 'ندارد'}
◄ آیدی عددی: {user.id}
"""
    except:
        info = f"""• اطلاعات سودو:

◄ کاربر یافت نشد
◄ آیدی عددی: {target_id}
"""

    buttons = []
    
    if is_vice(viewer_id):
        buttons.append([InlineKeyboardButton("🗑 حذف سودو", callback_data=f"remove_sudo_list_{target_id}")])
        
        if is_owner(viewer_id):
             buttons.append([InlineKeyboardButton("⬆️ ارتقا به معاون", callback_data=f"promote_to_vice_{target_id}")])

        if is_god(viewer_id):
            buttons.append([InlineKeyboardButton("⬆️ ارتقا به مالک", callback_data=f"promote_to_owner_{target_id}")])
    
    buttons.append([InlineKeyboardButton("• بازگشت", callback_data="owner_sudolist")])
    
    await callback_query.message.edit_text(info, reply_markup=InlineKeyboardMarkup(buttons))

@app.on_callback_query(filters.regex(r"^promote_to_owner_(\d+)$") & filters.user(SUDO_ID))
async def promote_sudo_to_owner_cb(client, callback_query: CallbackQuery):
    target_id = int(callback_query.matches[0].group(1))
    
    settings_collection.update_one({"_id": "sudoers"}, {"$pull": {"sudo_ids": target_id}})
    settings_collection.update_one({"_id": "vices"}, {"$pull": {"vice_ids": target_id}})
    settings_collection.update_one({"_id": "owners"}, {"$addToSet": {"owner_ids": target_id}}, upsert=True)
    
    await callback_query.answer("کاربر با موفقیت به مقام مالک ارتقا یافت ✅", show_alert=True)
    await owner_sudolist_cb(client, callback_query)

@app.on_callback_query(filters.regex(r"^promote_to_vice_(\d+)$"))
async def promote_sudo_to_vice_cb(client, callback_query: CallbackQuery):
    if not is_owner(callback_query.from_user.id): return
    
    target_id = int(callback_query.matches[0].group(1))
    
    settings_collection.update_one({"_id": "sudoers"}, {"$pull": {"sudo_ids": target_id}})
    settings_collection.update_one({"_id": "owners"}, {"$pull": {"owner_ids": target_id}})
    settings_collection.update_one({"_id": "vices"}, {"$addToSet": {"vice_ids": target_id}}, upsert=True)
    
    await callback_query.answer("کاربر با موفقیت به مقام معاون ارتقا یافت ✅", show_alert=True)
    await owner_sudolist_cb(client, callback_query)

@app.on_callback_query(filters.regex(r"^remove_sudo_list_(\d+)$"))
async def remove_sudo_list_cb(client, callback_query: CallbackQuery):
    if not is_vice(callback_query.from_user.id): return 

    target_id = int(callback_query.matches[0].group(1))
    settings_collection.update_one(
        {"_id": "sudoers"},
        {"$pull": {"sudo_ids": target_id}}
    )
    await callback_query.answer("سودو با موفقیت حذف شد", show_alert=True)
    await owner_sudolist_cb(client, callback_query)

@app.on_callback_query(filters.regex("^owner_sudo$"))
async def owner_sudo_manage_cb(client, callback_query: CallbackQuery):
    if not is_vice(callback_query.from_user.id): return
    
    text, reply_markup = get_sudo_manage_data()
    await callback_query.message.edit_text(text=text, reply_markup=reply_markup)

@app.on_callback_query(filters.regex("^toggle_sudo_system$"))
async def toggle_sudo_system_cb(client, callback_query: CallbackQuery):
    if not is_vice(callback_query.from_user.id): return
    
    current = is_sudo_system_active()
    new_status = not current
    settings_collection.update_one(
        {"_id": "sudo_settings"},
        {"$set": {"active": new_status}},
        upsert=True
    )
    text, reply_markup = get_sudo_manage_data()
    await callback_query.message.edit_text(text=text, reply_markup=reply_markup)

@app.on_callback_query(filters.regex("^add_sudo_btn$"))
async def add_sudo_btn_cb(client, callback_query: CallbackQuery):
    if not is_vice(callback_query.from_user.id): return
    
    add_sudo_wait_state[callback_query.from_user.id] = True
    back_btn = InlineKeyboardMarkup([[InlineKeyboardButton("• انصراف و بازگشت", callback_data="cancel_input_sudo")]])
    await _replace_panel_msg(client, callback_query, "◄ لطفا آیدی عددی یا یوزرنیم کاربر را برای افزودن به سودو ارسال کنید:", reply_markup=back_btn)

@app.on_callback_query(filters.regex("^del_sudo_btn$"))
async def del_sudo_btn_cb(client, callback_query: CallbackQuery):
    if not is_vice(callback_query.from_user.id): return
    await send_sudo_list_msg(client, callback_query, is_callback=True)

@app.on_callback_query(filters.regex("^cancel_input_sudo$"))
async def cancel_sudo_input(client, callback_query: CallbackQuery):
    if not is_vice(callback_query.from_user.id): return
    
    user_id = callback_query.from_user.id
    if user_id in add_sudo_wait_state:
        del add_sudo_wait_state[user_id]
    
    text, reply_markup = get_sudo_manage_data()
    await _replace_panel_msg(client, callback_query, text, reply_markup=reply_markup)

@app.on_callback_query(filters.regex("^report_to_owner$"))
async def report_to_owner_cb(client, callback_query: CallbackQuery):
    report_wait_state[callback_query.from_user.id] = True
    back_btn = InlineKeyboardMarkup([[InlineKeyboardButton("• انصراف و بازگشت", callback_data="cancel_input_report")]])
    await _replace_panel_msg(client, callback_query, "◄ لطفا متن گزارش یا پیام خود را برای مالک ارسال کنید:", reply_markup=back_btn)

@app.on_callback_query(filters.regex("^cancel_input_report$"))
async def cancel_report_cb(client, callback_query: CallbackQuery):
    user_id = callback_query.from_user.id
    if user_id in report_wait_state:
        del report_wait_state[user_id]
    await back_to_main_sudo(client, callback_query)

@app.on_callback_query(filters.regex("^owner_broadcast$"))
async def owner_broadcast_cb(client, callback_query: CallbackQuery):
    if not is_sudo(callback_query.from_user.id): return
    
    text = "• به بخش پیام همگانی خوش آمدید\n\n◄ لطفا نوع ارسال را انتخاب کنید:"
    
    sender_id = callback_query.from_user.id
    back_data = "back_to_owner_panel" if is_vice(sender_id) else "sudo_panel_home"
    
    buttons = [
        [InlineKeyboardButton("• پیام پیوی", callback_data="broadcast_msg_pv"), InlineKeyboardButton("• پیام گروه", callback_data="broadcast_msg_group")],
        [InlineKeyboardButton("• فروارد پیوی", callback_data="broadcast_fwd_pv"), InlineKeyboardButton("• فروارد گروه", callback_data="broadcast_fwd_group")],
        [InlineKeyboardButton("• بازگشت", callback_data=back_data)]
    ]
    await callback_query.message.edit_text(text, reply_markup=InlineKeyboardMarkup(buttons))

@app.on_callback_query(filters.regex("^broadcast_(msg_pv|msg_group|fwd_pv|fwd_group)$"))
async def broadcast_type_selection(client, callback_query: CallbackQuery):
    if not is_sudo(callback_query.from_user.id): return
    
    action = callback_query.matches[0].group(1)
    broadcast_state[callback_query.from_user.id] = action
    
    action_text = ""
    if action == "msg_pv": action_text = "ارسال پیام به پیوی کاربران"
    elif action == "msg_group": action_text = "ارسال پیام به گروه ها"
    elif action == "fwd_pv": action_text = "فروارد پیام به پیوی کاربران"
    elif action == "fwd_group": action_text = "فروارد پیام به گروه ها"
    
    back_btn = InlineKeyboardMarkup([[InlineKeyboardButton("• انصراف و بازگشت", callback_data="cancel_input_broadcast")]])
    
    await _replace_panel_msg(client, callback_query, f"◄ حالت انتخاب شده: {action_text}\n\n• لطفا پیام یا پست مورد نظر خود را ارسال یا فروارد کنید:", reply_markup=back_btn)

@app.on_callback_query(filters.regex("^cancel_input_broadcast$"))
async def cancel_broadcast_input(client, callback_query: CallbackQuery):
    user_id = callback_query.from_user.id
    if user_id in broadcast_state:
        del broadcast_state[user_id]
    await owner_broadcast_cb(client, callback_query)

@app.on_callback_query(filters.regex("^owner_settings$"))
async def owner_settings_callback(client, callback_query: CallbackQuery):
    if not is_vice(callback_query.from_user.id): return
    text, reply_markup = get_settings_panel_data()
    await callback_query.message.edit_text(text=text, reply_markup=reply_markup)

@app.on_callback_query(filters.regex("^ask_min_member$"))
async def ask_min_member_cb(client, callback_query: CallbackQuery):
    if not is_vice(callback_query.from_user.id): return
    min_member_wait_state[callback_query.from_user.id] = True
    back_btn = InlineKeyboardMarkup([[InlineKeyboardButton("• انصراف و بازگشت", callback_data="cancel_input_min_mem")]])
    await _replace_panel_msg(client, callback_query, "◄ لطفا حداقل تعداد ممبر برای نصب ربات را به عدد ارسال کنید:\n(عدد 0 به معنای بدون محدودیت است)", reply_markup=back_btn)

@app.on_callback_query(filters.regex("^cancel_input_min_mem$"))
async def cancel_min_mem_input(client, callback_query: CallbackQuery):
    if not is_vice(callback_query.from_user.id): return
    user_id = callback_query.from_user.id
    if user_id in min_member_wait_state:
        del min_member_wait_state[user_id]
    
    text, reply_markup = get_settings_panel_data()
    await _replace_panel_msg(client, callback_query, text, reply_markup=reply_markup)

@app.on_callback_query(filters.regex("^toggle_mod_(yt|mz|md)$"))
async def toggle_modules_cb(client, callback_query: CallbackQuery):
    if not is_vice(callback_query.from_user.id): return
    mod = callback_query.matches[0].group(1)
    settings = settings_collection.find_one({"_id": "module_settings"}) or {}
    
    current = settings.get(mod, True)
    new_status = not current
    
    settings_collection.update_one(
        {"_id": "module_settings"}, 
        {"$set": {mod: new_status}}, 
        upsert=True
    )
    
    text, reply_markup = get_settings_panel_data()
    await callback_query.message.edit_text(text=text, reply_markup=reply_markup)

@app.on_callback_query(filters.regex("^owner_fsub$"))
async def owner_fsub_callback(client, callback_query: CallbackQuery):
    if not is_owner(callback_query.from_user.id): 
        await callback_query.answer("⛔️ دسترسی محدود!", show_alert=True)
        return
    text, reply_markup = get_fsub_panel_data()
    await callback_query.message.edit_text(text=text, reply_markup=reply_markup)

@app.on_callback_query(filters.regex("^toggle_fsub_active$"))
async def toggle_fsub_cb(client, callback_query: CallbackQuery):
    if not is_owner(callback_query.from_user.id): return
    settings = settings_collection.find_one({"_id": "fsub_settings"}) or {}
    new_status = not settings.get("is_active", False)
    settings_collection.update_one({"_id": "fsub_settings"}, {"$set": {"is_active": new_status}}, upsert=True)
    
    text, reply_markup = get_fsub_panel_data()
    await callback_query.message.edit_text(text=text, reply_markup=reply_markup)

@app.on_callback_query(filters.regex("^add_fsub_channel$"))
async def add_fsub_cb(client, callback_query: CallbackQuery):
    if not is_owner(callback_query.from_user.id): return
    fsub_wait_state[callback_query.from_user.id] = {"action": "add"}
    back_btn = InlineKeyboardMarkup([[InlineKeyboardButton("• انصراف و بازگشت", callback_data="cancel_input_fsub")]])
    await _replace_panel_msg(client, callback_query, "◄ لطفا آیدی عددی یا یوزرنیم کانال را ارسال کنید:\nمثال: @ChannelName یا -100123456789", reply_markup=back_btn)

@app.on_callback_query(filters.regex("^del_fsub_channel$"))
async def del_fsub_cb(client, callback_query: CallbackQuery):
    if not is_owner(callback_query.from_user.id): return
    settings = settings_collection.find_one({"_id": "fsub_settings"}) or {}
    channels = settings.get("channels", [])
    
    if not channels:
        await callback_query.answer("لیست کانال ها خالی است", show_alert=True)
        return

    buttons = []
    for idx, ch in enumerate(channels):
        title = ch.get("title", ch["id"])
        buttons.append([InlineKeyboardButton(f"{title}", callback_data=f"view_fsub_{idx}")])
    
    buttons.append([InlineKeyboardButton("• بازگشت", callback_data="owner_fsub")])
    
    await callback_query.message.edit_text("◄ جهت مشاهده جزئیات یا حذف، روی نام کانال مورد نظر کلیک کنید:", reply_markup=InlineKeyboardMarkup(buttons))

@app.on_callback_query(filters.regex(r"^view_fsub_(\d+)$"))
async def view_fsub_channel(client, callback_query: CallbackQuery):
    if not is_owner(callback_query.from_user.id): return
    try:
        idx = int(callback_query.matches[0].group(1))
        settings = settings_collection.find_one({"_id": "fsub_settings"}) or {}
        channels = settings.get("channels", [])
        
        if idx >= len(channels):
            await callback_query.answer("کانال یافت نشد", show_alert=True)
            await del_fsub_cb(client, callback_query)
            return

        ch = channels[idx]
        text = f"""• مشخصات کانال جوین اجباری:

◄ نام: {ch.get('title', 'ناشناس')}
◄ آیدی: {ch.get('id')}
◄ آیدی عددی: {ch.get('chat_id')}
◄ لینک: {ch.get('link')}
"""
        buttons = [
            [
                InlineKeyboardButton("🗑", callback_data=f"remove_fsub_{idx}"),
                InlineKeyboardButton("✏️", callback_data=f"edit_fsub_{idx}")
            ],
            [InlineKeyboardButton("• بازگشت", callback_data="del_fsub_channel")]
        ]
        await callback_query.message.edit_text(text, reply_markup=InlineKeyboardMarkup(buttons))
        
    except Exception as e:
        await callback_query.answer(friendly_error(e, "نمایش کانال"), show_alert=True)

@app.on_callback_query(filters.regex(r"^remove_fsub_(\d+)$"))
async def remove_fsub_cb(client, callback_query: CallbackQuery):
    if not is_owner(callback_query.from_user.id): return
    idx = int(callback_query.matches[0].group(1))
    settings = settings_collection.find_one({"_id": "fsub_settings"}) or {}
    channels = settings.get("channels", [])
    
    if idx < len(channels):
        deleted_ch = channels.pop(idx)
        settings_collection.update_one({"_id": "fsub_settings"}, {"$set": {"channels": channels}})
        await callback_query.answer(f"کانال {deleted_ch.get('title')} حذف شد", show_alert=True)

    if not channels:
        await owner_fsub_callback(client, callback_query)
        return
    await del_fsub_cb(client, callback_query)

@app.on_callback_query(filters.regex(r"^edit_fsub_(\d+)$"))
async def edit_fsub_cb(client, callback_query: CallbackQuery):
    if not is_owner(callback_query.from_user.id): return
    idx = int(callback_query.matches[0].group(1))
    fsub_wait_state[callback_query.from_user.id] = {"action": "edit", "index": idx}
    back_btn = InlineKeyboardMarkup([[InlineKeyboardButton("• انصراف و بازگشت", callback_data="cancel_input_fsub")]])
    await _replace_panel_msg(client, callback_query, "◄ لطفا آیدی عددی یا یوزرنیم **جدید** را برای جایگزینی ارسال کنید:", reply_markup=back_btn)

@app.on_callback_query(filters.regex("^cancel_input_fsub$"))
async def cancel_fsub_input(client, callback_query: CallbackQuery):
    if not is_owner(callback_query.from_user.id): return
    user_id = callback_query.from_user.id
    if user_id in fsub_wait_state:
        del fsub_wait_state[user_id]
    
    text, reply_markup = get_fsub_panel_data()
    await _replace_panel_msg(client, callback_query, text, reply_markup=reply_markup)

@app.on_message(~filters.service)
async def capture_owner_inputs(client, message):
    if not message.from_user:
        message.continue_propagation()
    user_id = message.from_user.id
    if not (
        user_id in report_wait_state
        or user_id in add_owner_wait_state
        or user_id in add_vice_wait_state
        or user_id in add_sudo_wait_state
        or user_id in min_member_wait_state
        or user_id in limit_wait_state
        or user_id in fsub_wait_state
        or user_id in broadcast_state
    ):
        message.continue_propagation()
    
    if report_wait_state.get(user_id):
        if not message.text:
            message.continue_propagation()
        del report_wait_state[user_id]
        report_text = message.text
        sender = message.from_user
        
        report_msg = f"""📩 **گزارش جدید از سودو**
        
👤 فرستنده: {sender.mention}
🆔 آیدی: {sender.id}

📝 متن:
{report_text}"""
        
        try:
            await client.send_message(SUDO_ID, report_msg)
            success = await message.reply_text("◂  گزارش شما برای مالک ارسال شد.")
            await asyncio.sleep(3)
            try: await success.delete()
            except: pass
        except:
            await message.reply_text("• خطا در ارسال گزارش.")
            
        text = "• به پنل مدیریت سودو خوش آمدید\n\n◄ لطفا یک گزینه را انتخاب کنید:"
        await message.reply_text(text, reply_markup=get_sudo_keyboard())
        return

    if not is_sudo(user_id):
        message.continue_propagation()
        return

    if add_owner_wait_state.get(user_id) and is_god(user_id):
        if not message.text: message.continue_propagation()
        target_user = None
        input_data = message.text.strip()
        try:
            if input_data.isdigit():
                target_user = await client.get_users(int(input_data))
            else:
                target_user = await client.get_users(input_data)
        except:
            pass
        
        if not target_user:
            await message.reply_text("❌ کاربری یافت نشد. لطفا آیدی عددی یا یوزرنیم صحیح ارسال کنید.")
            return

        settings_collection.update_one({"_id": "sudoers"}, {"$pull": {"sudo_ids": target_user.id}})
        settings_collection.update_one({"_id": "vices"}, {"$pull": {"vice_ids": target_user.id}})
        settings_collection.update_one({"_id": "owners"}, {"$addToSet": {"owner_ids": target_user.id}}, upsert=True)
        del add_owner_wait_state[user_id]
        await message.reply_text(f"◂  کاربر {target_user.mention} ({target_user.id}) به لیست مالکین اضافه شد.")
        
        text = "• به پنل مدیریت مالک خوش آمدید\n\n◄ جهت مدیریت از دکمه های زیر استفاده کنید"
        await message.reply_text(text, reply_markup=get_owner_keyboard(user_id))
        return

    if add_vice_wait_state.get(user_id) and is_owner(user_id):
        if not message.text: message.continue_propagation()
        target_user = None
        input_data = message.text.strip()
        try:
            if input_data.isdigit():
                target_user = await client.get_users(int(input_data))
            else:
                target_user = await client.get_users(input_data)
        except:
            pass
        
        if not target_user:
            await message.reply_text("❌ کاربری یافت نشد. لطفا آیدی عددی یا یوزرنیم صحیح ارسال کنید.")
            return

        settings_collection.update_one({"_id": "sudoers"}, {"$pull": {"sudo_ids": target_user.id}})
        settings_collection.update_one({"_id": "owners"}, {"$pull": {"owner_ids": target_user.id}})
        settings_collection.update_one({"_id": "vices"}, {"$addToSet": {"vice_ids": target_user.id}}, upsert=True)
        del add_vice_wait_state[user_id]
        await message.reply_text(f"◂  کاربر {target_user.mention} ({target_user.id}) به لیست معاونین اضافه شد.")
        
        if is_owner(user_id):
            text = "• به پنل مدیریت مالک خوش آمدید\n\n◄ جهت مدیریت از دکمه های زیر استفاده کنید"
        else:
            text = "• به پنل مدیریت معاون خوش آمدید\n\n◄ جهت مدیریت از دکمه های زیر استفاده کنید"

        await message.reply_text(text, reply_markup=get_owner_keyboard(user_id))
        return

    if add_sudo_wait_state.get(user_id) and is_vice(user_id):
        if not message.text: message.continue_propagation()
        target_user = None
        input_data = message.text.strip()
        try:
            if input_data.isdigit():
                target_user = await client.get_users(int(input_data))
            else:
                target_user = await client.get_users(input_data)
        except:
            pass
        
        if not target_user:
            await message.reply_text("❌ کاربری یافت نشد. لطفا آیدی عددی یا یوزرنیم صحیح ارسال کنید.")
            return

        if is_owner(target_user.id):
             await message.reply_text("• این شخص مالک ربات است نمیتونید این این دستور اجرا کنید!")
             return
        if is_vice(target_user.id) and not is_owner(user_id):
             await message.reply_text("• شما نمیتوانید یک معاون دیگر را به سودو تنزل دهید!")
             return

        settings_collection.update_one({"_id": "owners"}, {"$pull": {"owner_ids": target_user.id}})
        settings_collection.update_one({"_id": "vices"}, {"$pull": {"vice_ids": target_user.id}})
        settings_collection.update_one(
            {"_id": "sudoers"},
            {"$addToSet": {"sudo_ids": target_user.id}},
            upsert=True
        )
        del add_sudo_wait_state[user_id]
        await message.reply_text(f"◂  کاربر {target_user.mention} ({target_user.id}) به لیست سودو اضافه شد.")
        text, reply_markup = get_sudo_manage_data()
        await message.reply_text(text, reply_markup=reply_markup)
        return

    if min_member_wait_state.get(user_id) and is_vice(user_id):
        if message.text and message.text.isdigit():
            num = int(message.text)
            settings_collection.update_one({"_id": "min_member_settings"}, {"$set": {"limit": num}}, upsert=True)
            del min_member_wait_state[user_id]
            msg = await message.reply_text(f"حداقل تعداد ممبر برای نصب روی {num} نفر تنظیم شد ✓")
            await asyncio.sleep(1.5)
            text, markup = get_settings_panel_data()
            await msg.edit_text(text=text, reply_markup=markup)
        else:
            message.continue_propagation()
        return

    if limit_wait_state.get(user_id) and is_owner(user_id): 
        if message.text and message.text.isdigit():
            num = int(message.text)
            settings_collection.update_one({"_id": "install_settings"}, {"$set": {"limit_count": num}}, upsert=True)
            del limit_wait_state[user_id]
            msg = await message.reply_text(f"محدودیت تعداد نصب روی {num} گروه تنظیم شد ✓")
            await asyncio.sleep(1.5)
            text, markup = get_limit_panel_data()
            await msg.edit_text(text=text, reply_markup=markup)
        else:
            message.continue_propagation()
        return

    if fsub_wait_state.get(user_id) and is_owner(user_id): 
        if not message.text: message.continue_propagation() 
        state_data = fsub_wait_state[user_id]
        action = state_data["action"]
        input_data = message.text.strip()
        target_chat = int(input_data) if (input_data.isdigit() or (input_data.startswith("-") and input_data[1:].isdigit())) else input_data
        
        try:
            chat = await client.get_chat(target_chat)
            invite_link = chat.invite_link
            if not invite_link:
                try:
                    invite_link = await client.export_chat_invite_link(chat.id)
                except:
                    invite_link = f"https://t.me/{chat.username}" if chat.username else None
            
            if not invite_link:
                await message.reply_text("❌ نتوانستم لینک دعوت را بگیرم. مطمئن شوید ربات در کانال ادمین است.")
                del fsub_wait_state[user_id]
                text, markup = get_fsub_panel_data()
                await message.reply_text(text=text, reply_markup=markup)
                return

            new_channel = {
                "id": input_data, 
                "chat_id": chat.id, 
                "link": invite_link,
                "title": chat.title
            }
            
            success_msg = None
            if action == "add":
                settings_collection.update_one(
                    {"_id": "fsub_settings"}, 
                    {"$push": {"channels": new_channel}, "$set": {"is_active": True}}, 
                    upsert=True
                )
                success_msg = await message.reply_text(f"◂  کانال {chat.title} به لیست اضافه شد.")
            
            elif action == "edit":
                idx = state_data["index"]
                settings = settings_collection.find_one({"_id": "fsub_settings"})
                channels = settings.get("channels", [])
                if idx < len(channels):
                    channels[idx] = new_channel
                    settings_collection.update_one({"_id": "fsub_settings"}, {"$set": {"channels": channels}})
                    success_msg = await message.reply_text(f"◂  کانال با موفقیت ویرایش شد و {chat.title} جایگزین شد.")
                else:
                    success_msg = await message.reply_text("• خطا در ویرایش: ایندکس نامعتبر.")

            del fsub_wait_state[user_id]
            
            await asyncio.sleep(3)
            try: await success_msg.delete()
            except: pass
            try: await message.delete()
            except: pass
            
            text, markup = get_fsub_panel_data()
            await message.reply_text(text=text, reply_markup=markup)
            
        except Exception as e:
            await message.reply_text(friendly_error(e, "یافتن کانال"))
            del fsub_wait_state[user_id]
            text, markup = get_fsub_panel_data()
            await message.reply_text(text=text, reply_markup=markup)
        
        return

    if broadcast_state.get(user_id):
        action = broadcast_state[user_id]
        del broadcast_state[user_id]
        
        status_msg = await message.reply_text("• در حال پردازش و شروع عملیات همگانی ...\nلطفا شکیبا باشید.")
        
        success_count = 0
        error_count = 0
        
        targets = []
        if "group" in action:
            targets = groups_collection.find({})
        else:
            targets = users_collection.find({})
            
        for target in targets:
            chat_id = target["_id"]
            try:
                if "fwd" in action:
                    await message.forward(chat_id)
                else:
                    await message.copy(chat_id)
                success_count += 1
            except FloodWait as e:
                await asyncio.sleep(e.value)
                try:
                    if "fwd" in action:
                        await message.forward(chat_id)
                    else:
                        await message.copy(chat_id)
                    success_count += 1
                except:
                    error_count += 1
            except Exception:
                error_count += 1
                
            await asyncio.sleep(0.1) 
            
        text_result = f""" عملیات همگانی به پایان رسید.
        
 آمار کلی:
• موفق: {success_count}
• ناموفق: {error_count}"""
        
        await status_msg.edit_text(text_result)
        
        if is_vice(user_id):
            if is_owner(user_id):
                text = "• به پنل مدیریت مالک خوش آمدید\n\n◄ جهت مدیریت از دکمه های زیر استفاده کنید"
            else:
                text = "• به پنل مدیریت معاون خوش آمدید\n\n◄ جهت مدیریت از دکمه های زیر استفاده کنید"
            await message.reply_text(text, reply_markup=get_owner_keyboard(user_id))
        else:
             await message.reply_text("• به پنل مدیریت سودو خوش آمدید", reply_markup=get_sudo_keyboard())
        return

    message.continue_propagation()

@app.on_message(filters.regex(r"^(یوتیوب|ملودی|موزیکدل) (روشن|خاموش)$"))
async def toggle_modules_text_cmd(client, message):
    if not message.from_user or not is_vice(message.from_user.id): return

    module_map = {"یوتیوب": "yt", "ملودی": "mz", "موزیکدل": "md"}
    name = message.matches[0].group(1)
    state = message.matches[0].group(2)
    key = module_map[name]
    is_active = True if state == "روشن" else False

    settings_collection.update_one(
        {"_id": "module_settings"}, 
        {"$set": {key: is_active}}, 
        upsert=True
    )
    symbol = "✓" if is_active else "✘"
    await message.reply_text(f"وضعیت {name} {state} شد {symbol}")

@app.on_message(filters.regex(r"^وضعیت جوین (روشن|خاموش)$"))
async def toggle_fsub_text_cmd(client, message):
    if not message.from_user or not is_owner(message.from_user.id): return
    
    state = message.matches[0].group(1)
    is_active = True if state == "روشن" else False
    settings_collection.update_one({"_id": "fsub_settings"}, {"$set": {"is_active": is_active}}, upsert=True)
    symbol = "✓" if is_active else "✘"
    await message.reply_text(f"وضعیت جوین اجباری {state} شد {symbol}")

@app.on_callback_query(filters.regex("^owner_stats$"))
async def owner_stats_callback(client, callback_query: CallbackQuery):
    if not is_sudo(callback_query.from_user.id): return
    
    active_groups_count = groups_collection.count_documents({})
    kicked_groups_count = kicked_collection.count_documents({})
    
    settings = settings_collection.find_one({"_id": "install_settings"}) or {}
    limit_count = settings.get("limit_count", 0)

    fsub_data = settings_collection.find_one({"_id": "fsub_settings"}) or {}
    fsub_count = len(fsub_data.get("channels", []))

    mem_settings = settings_collection.find_one({"_id": "min_member_settings"}) or {}
    min_limit = mem_settings.get("limit", 0)
    
    sudoers = get_sudoers()
    sudo_count = len(sudoers)

    text = f"""• آمار وضعیت ربات
    
◄ تعداد گروه های فعال : {active_groups_count}
◄ تعداد گروه های اخراج شده : {kicked_groups_count}
◄ محدودیت نصب تعیین شده (سقف) : {limit_count}
◄ حداقل ممبر برای نصب : {min_limit}
◄ تعداد کانال های جوین : {fsub_count}

◄ تعداد سودو های ربات : {sudo_count}"""
    
    sender_id = callback_query.from_user.id
    back_data = "back_to_owner_panel" if is_vice(sender_id) else "sudo_panel_home"

    reply_markup = InlineKeyboardMarkup([
        [InlineKeyboardButton("• لیست گروه ها", callback_data="get_active_list_file"), InlineKeyboardButton("• لیست اخراجی ها", callback_data="get_kicked_list_file")],
        [InlineKeyboardButton("• بازگشت", callback_data=back_data)]
    ])
    await callback_query.message.edit_text(text=text, reply_markup=reply_markup)

@app.on_message(filters.regex("^(لیست گروه ها)$"))
async def get_active_file_text_cmd(client, message):
    if not message.from_user or not is_sudo(message.from_user.id): return
    await send_active_groups_file(client, message.chat.id, message)

@app.on_callback_query(filters.regex("^get_active_list_file$"))
async def get_active_file_cb(client, callback_query: CallbackQuery):
    if not is_sudo(callback_query.from_user.id): return
    await send_active_groups_file(client, callback_query.message.chat.id, callback_query.message)
    await callback_query.answer("لیست گروه ها ارسال شد ✓", show_alert=False)

async def send_active_groups_file(client, chat_id, message_obj):
    msg = await safe_reply_text(message_obj, "• در حال دریافت لیست کامل ...")
    all_groups = list(groups_collection.find({}))
    count = 0
    file_path = os.path.join(DOWNLOADS_DIR, f"active_groups_{uuid.uuid4().hex[:8]}.txt")
    try:
        with open(file_path, "w", encoding="utf-8") as f:
            f.write("========== LIST OF ACTIVE GROUPS ==========\n\n")
            for group in all_groups:
                count += 1
                chat_id_g = group.get("_id")
                title = group.get("title", "بدون نام")
                if title == "بدون نام":
                    try:
                        chat_obj = await client.get_chat(chat_id_g)
                        title = chat_obj.title
                    except Exception:
                        pass
                vices = group.get("player_vices", [])
                admins = group.get("player_admins", [])
                f.write(f"• نام گروه : {title}\n• آیدی گروه : {chat_id_g}\n")
                f.write("◄ لیست معاونین پلیر :\n" + ("\n".join([f" - {v}" for v in vices]) if vices else " - [خالی]") + "\n")
                f.write("◄ لیست مدیران پلیر :\n" + ("\n".join([f" - {a}" for a in admins]) if admins else " - [خالی]") + "\n")
                f.write("\n" + "-"*40 + "\n\n")
        if count == 0:
            if msg:
                await safe_edit_text(msg, "• هیچ گروه فعالی یافت نشد")
            else:
                await safe_send_message(client, chat_id, "• هیچ گروه فعالی یافت نشد")
        else:
            caption = f"• لیست گروه های فعال به همراه مدیران\n◄ تعداد : {count}"
            try:
                await client.send_document(chat_id, document=file_path, caption=caption)
            except FloodWait as fw:
                if fw.value <= 25:
                    await asyncio.sleep(fw.value + 0.5)
                    await client.send_document(chat_id, document=file_path, caption=caption)
                else:
                    raise
            if msg:
                try:
                    await msg.delete()
                except Exception:
                    pass
    except Exception as e:
        if msg:
            await safe_edit_text(msg, friendly_error(e, "ارسال لیست گروه‌ها"))
        else:
            await safe_send_message(client, chat_id, friendly_error(e, "ارسال لیست گروه‌ها"))
    finally:
        if os.path.exists(file_path):
            os.remove(file_path)

@app.on_message(filters.regex("^(لیست گروه اخراجی)$"))
async def get_kicked_file_text_cmd(client, message):
    if not message.from_user or not is_sudo(message.from_user.id): return
    await send_kicked_groups_file(client, message.chat.id, message)

@app.on_callback_query(filters.regex("^get_kicked_list_file$"))
async def get_kicked_file_cb(client, callback_query: CallbackQuery):
    if not is_sudo(callback_query.from_user.id): return
    await send_kicked_groups_file(client, callback_query.message.chat.id, callback_query.message)
    await callback_query.answer("لیست اخراجی ها ارسال شد ✓", show_alert=False)

async def send_kicked_groups_file(client, chat_id, message_obj):
    msg = await safe_reply_text(message_obj, "• در حال دریافت لیست ...")
    all_kicked = list(kicked_collection.find({}))
    count = 0
    file_path = os.path.join(DOWNLOADS_DIR, f"kicked_groups_{uuid.uuid4().hex[:8]}.txt")
    try:
        with open(file_path, "w", encoding="utf-8") as f:
            f.write("========== LIST OF KICKED GROUPS ==========\n\n")
            for group in all_kicked:
                count += 1
                f.write(f"• نام گروه : {group.get('title', 'بدون نام')}\n• آیدی گروه : {group.get('_id')}\n• تاریخ اخراج : {group.get('left_date', 'نامشخص')}\n")
                f.write("\n" + "-"*40 + "\n\n")
        if count == 0:
            if msg:
                await safe_edit_text(msg, "• هیچ گروه اخراج شده ای یافت نشد")
            else:
                await safe_send_message(client, chat_id, "• هیچ گروه اخراج شده ای یافت نشد")
        else:
            caption = f"• لیست گروه های اخراج شده\n◄ تعداد : {count}"
            try:
                await client.send_document(chat_id, document=file_path, caption=caption)
            except FloodWait as fw:
                if fw.value <= 25:
                    await asyncio.sleep(fw.value + 0.5)
                    await client.send_document(chat_id, document=file_path, caption=caption)
                else:
                    raise
            if msg:
                try:
                    await msg.delete()
                except Exception:
                    pass
    except Exception as e:
        if msg:
            await safe_edit_text(msg, friendly_error(e, "ارسال لیست اخراجی‌ها"))
        else:
            await safe_send_message(client, chat_id, friendly_error(e, "ارسال لیست اخراجی‌ها"))
    finally:
        if os.path.exists(file_path):
            os.remove(file_path)

@app.on_callback_query(filters.regex("^owner_limit$"))
async def owner_limit_callback(client, callback_query: CallbackQuery):
    if not is_owner(callback_query.from_user.id): return
    text, reply_markup = get_limit_panel_data()
    await callback_query.message.edit_text(text=text, reply_markup=reply_markup)

@app.on_callback_query(filters.regex("^ask_limit_num$"))
async def ask_limit_num_cb(client, callback_query: CallbackQuery):
    if not is_owner(callback_query.from_user.id): return
    limit_wait_state[callback_query.from_user.id] = True
    back_btn = InlineKeyboardMarkup([[InlineKeyboardButton("• انصراف و بازگشت", callback_data="cancel_input_limit")]])
    await _replace_panel_msg(client, callback_query, "◄ لطفا عدد محدودیت مورد نظر را ارسال کنید (فقط عدد):", reply_markup=back_btn)

@app.on_callback_query(filters.regex("^cancel_input_limit$"))
async def cancel_limit_input(client, callback_query: CallbackQuery):
    if not is_owner(callback_query.from_user.id): return
    user_id = callback_query.from_user.id
    if user_id in limit_wait_state:
        del limit_wait_state[user_id]
    
    text, reply_markup = get_limit_panel_data()
    await _replace_panel_msg(client, callback_query, text, reply_markup=reply_markup)

@app.on_callback_query(filters.regex("^toggle_limit_active$"))
async def toggle_limit_cb(client, callback_query: CallbackQuery):
    if not is_owner(callback_query.from_user.id): return
    settings = settings_collection.find_one({"_id": "install_settings"}) or {}
    new_status = not settings.get("limit_active", False)
    settings_collection.update_one({"_id": "install_settings"}, {"$set": {"limit_active": new_status}}, upsert=True)
    
    text, reply_markup = get_limit_panel_data()
    await callback_query.message.edit_text(text=text, reply_markup=reply_markup)

@app.on_callback_query(filters.regex("^toggle_auto_leave$"))
async def toggle_leave_cb(client, callback_query: CallbackQuery):
    if not is_owner(callback_query.from_user.id): return
    settings = settings_collection.find_one({"_id": "install_settings"}) or {}
    new_status = not settings.get("auto_leave", False)
    settings_collection.update_one({"_id": "install_settings"}, {"$set": {"auto_leave": new_status}}, upsert=True)
    
    text, reply_markup = get_limit_panel_data()
    await callback_query.message.edit_text(text=text, reply_markup=reply_markup)

@app.on_message(filters.regex(r"^محدودیت (\d+)$"))
async def set_limit_text_cmd(client, message):
    if not message.from_user or not is_owner(message.from_user.id): return
    try:
        num = int(message.matches[0].group(1))
        settings_collection.update_one({"_id": "install_settings"}, {"$set": {"limit_count": num}}, upsert=True)
        await message.reply_text(f"محدودیت نصب روی {num} تنظیم شد ✓")
    except:
        await message.reply_text("خطا در تنظیم عدد.")

@app.on_message(filters.regex(r"^محدودیت نصب (روشن|خاموش)$"))
async def toggle_limit_text_cmd(client, message):
    if not message.from_user or not is_owner(message.from_user.id): return
    state = message.matches[0].group(1)
    is_active = True if state == "روشن" else False
    settings_collection.update_one({"_id": "install_settings"}, {"$set": {"limit_active": is_active}}, upsert=True)
    symbol = "✓" if is_active else "✘"
    await message.reply_text(f"محدودیت نصب {state} شد {symbol}")

@app.on_message(filters.regex(r"^خروج خودکار (روشن|خاموش)$"))
async def toggle_leave_text_cmd(client, message):
    if not message.from_user or not is_owner(message.from_user.id): return
    state = message.matches[0].group(1)
    is_active = True if state == "روشن" else False
    settings_collection.update_one({"_id": "install_settings"}, {"$set": {"auto_leave": is_active}}, upsert=True)
    symbol = "✓" if is_active else "✘"
    await message.reply_text(f"خروج خودکار {state} شد {symbol}")

@app.on_callback_query(filters.regex("^close_panel$"))
async def close_panel_cb(client, callback_query: CallbackQuery):
    if not is_sudo(callback_query.from_user.id): return
    await callback_query.message.delete()
