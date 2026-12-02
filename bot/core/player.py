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
import re
import time
import os
import uuid
import pytz
import aiohttp
from datetime import datetime
from pyrogram import filters
from pyrogram.types import InlineKeyboardMarkup, InlineKeyboardButton, CallbackQuery, ChatAdministratorRights, LinkPreviewOptions
from pyrogram.enums import ChatMemberStatus, ChatMembersFilter
from pyrogram.errors import FloodWait, MessageNotModified, UserNotParticipant, RPCError, UserAlreadyParticipant
from pytgcalls import filters as ptg_filters, types

from bot.config import (
    SUPPORT_GROUP_URL, CHANNEL_URL, AUTHOR_URL,
    START_TEXT, MORE_INFO_TEXT, WHY_US_TEXT, HELP_TEXT, INSTALL_SUCCESS_TEXT,
    SUDO_ID, HELPER_USERNAME, LOG_GROUP_ID, LOG_TEXT, LEFT_LOG_TEXT, DOWNLOADS_DIR
)
from bot.handlers import controls, search, help, owner
from bot.shared import app, assistant, call_py, current_playing, replay_cache, setup_cache, groups_collection, settings_collection, kicked_collection, users_collection, chat_locks, resolve_helper_user, ensure_helper_ready, friendly_error, safe_edit_text, safe_edit_markup, safe_send_message, safe_reply_text, play_with_retry, send_player_panel, main_loop, _answered_cq_ids, logger

back_button = InlineKeyboardButton(" ↻ ", callback_data="back_to_start")
back_keyboard = InlineKeyboardMarkup([[back_button]])

async def check_join_status(client, message):
    if not message.from_user:
        return False
    user_id = message.from_user.id
    chat_id = message.chat.id

    if user_id == SUDO_ID:
        return True

    has_permission = False

    owners_data = settings_collection.find_one({"_id": "owners"})
    if owners_data and user_id in owners_data.get("owner_ids", []):
        has_permission = True

    if not has_permission:
        sudoers_data = settings_collection.find_one({"_id": "sudoers"})
        if sudoers_data and user_id in sudoers_data.get("sudo_ids", []):
            has_permission = True

    if not has_permission:
        group_info = groups_collection.find_one({"_id": chat_id})
        if group_info:
            if user_id in group_info.get("player_admins", []) or user_id in group_info.get("player_vices", []):
                has_permission = True
        
    if not has_permission:
        return False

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
                "◕  **مدیر گرامی، برای استفاده از ربات ابتدا باید در کانال‌های زیر عضو شوید:**",
                reply_markup=InlineKeyboardMarkup(buttons)
            )
        except:
            pass
        return False

    return True

def get_readable_file_size(size_in_bytes) -> str:
    if size_in_bytes is None:
        return "0B"
    units = ['B', 'KB', 'MB', 'GB', 'TB']
    power = 2**10
    n = 0
    while size_in_bytes > power:
        size_in_bytes /= power
        n += 1
    return f"{size_in_bytes:.2f} {units[n]}"

def get_readable_time(seconds: int) -> str:
    count = 0
    time_list = []
    while count < 4:
        count += 1
        remainder, result = divmod(seconds, 60) if count < 3 else divmod(seconds, 24)
        if seconds == 0 and remainder == 0:
            break
        time_list.append(int(result))
        seconds = int(remainder)

    for x in range(len(time_list)):
        time_list[x] = str(time_list[x])

    if len(time_list) == 4:
        time_list.pop()

    time_list.reverse()

    if len(time_list) == 0:
        return "00:00"
    elif len(time_list) == 1:
        return f"00:{time_list[0].zfill(2)}"
    elif len(time_list) == 2:
        return f"{time_list[0].zfill(2)}:{time_list[1].zfill(2)}"
    elif len(time_list) == 3:
        return f"{time_list[0].zfill(2)}:{time_list[1].zfill(2)}:{time_list[2].zfill(2)}"

    return ":".join(time_list)

def generate_timeline(current, total):
    if total == 0:
        return "━○━━━━━━"
    percentage = current / total
    percentage = max(0, min(percentage, 1))
    length = 8
    filled_length = int(percentage * length)
    bar = '━' * filled_length + '○' + '━' * (length - filled_length)
    return bar

def get_start_menu(bot_username):
    reply_markup = InlineKeyboardMarkup(
        [
            [InlineKeyboardButton("افزودن ربات به گروه", url=f"https://t.me/{bot_username}?startgroup=true")],
            [InlineKeyboardButton("اطلاعات تکمیلی", callback_data="more_info"), InlineKeyboardButton("راهنما", callback_data="help")],
            [InlineKeyboardButton("چرا رایگان از ربات ما؟؟", callback_data="why_us")],
            [InlineKeyboardButton("گپ پشتیبانی", url=SUPPORT_GROUP_URL), InlineKeyboardButton("کانال ما", url=CHANNEL_URL)],
            [InlineKeyboardButton("تیم اسپکتور", url=AUTHOR_URL)]
        ]
    )
    return reply_markup

@app.on_message(filters.command("start") & filters.private)
async def start_handler(client, message):
    if not message.from_user:
        return
    try:
        users_collection.update_one(
            {"_id": message.from_user.id},
            {"$set": {"first_name": message.from_user.first_name, "username": message.from_user.username}},
            upsert=True
        )
    except:
        pass

    bot_info = client.me or await client.get_me()
    user_mention = message.from_user.mention
    start_text = START_TEXT.format(user_mention)
    reply_markup = get_start_menu(bot_info.username)
    await message.reply_text(text=start_text, reply_markup=reply_markup)

@app.on_callback_query(filters.regex("^(more_info|why_us|help|back_to_start)$"))
async def pv_callback_query_handler(client, callback_query):
    data = callback_query.data
    if data == "more_info":
        await callback_query.edit_message_text(text=MORE_INFO_TEXT, reply_markup=back_keyboard)
    elif data == "why_us":
        await callback_query.edit_message_text(text=WHY_US_TEXT, reply_markup=back_keyboard)
    elif data == "help":
        await callback_query.edit_message_text(text=HELP_TEXT, reply_markup=back_keyboard)
    elif data == "back_to_start":
        bot_info = client.me or await client.get_me()
        user_mention = callback_query.from_user.mention
        start_text = START_TEXT.format(user_mention)
        reply_markup = get_start_menu(bot_info.username)
        await callback_query.edit_message_text(text=start_text, reply_markup=reply_markup)

@app.on_message(filters.regex(r"^[/]?(نصب|nasb)$") & filters.group)
async def install_command_handler(client, message):
    if not message.from_user:
        return
    chat = message.chat
    
    try:
        bot_member = await client.get_chat_member(chat.id, "me")
        
        error_text = (
            "◄ مدیران و مالکین محترم !\n"
            "من دسترسی کامل ندارم لطفا پس از فول ادمین کردن مجدد دستور ( نصب ) ارسال فرمایید."
        )

        if bot_member.status != ChatMemberStatus.ADMINISTRATOR:
            await message.reply_text(error_text)
            return

        perms = bot_member.privileges
        if not perms:
            await message.reply_text(error_text)
            return
            
        if not (perms.can_manage_chat and 
                perms.can_delete_messages and 
                perms.can_manage_video_chats and 
                perms.can_invite_users and 
                perms.can_promote_members):
            await message.reply_text(error_text)
            return

    except Exception as e:
        await message.reply_text(
            "◄ مدیران و مالکین محترم !\n"
            "من دسترسی کامل ندارم لطفا پس از فول ادمین کردن مجدد دستور ( نصب ) ارسال فرمایید."
        )
        return

    is_installed = groups_collection.find_one({"_id": chat.id})
    if is_installed:
        await safe_reply_text(message, "این ربات قبلا در گروه شما نصب شده است!")
        return

    settings = settings_collection.find_one({"_id": "install_settings"}) or {}
    if settings.get("limit_active", False):
        limit_count = settings.get("limit_count", 0)
        current_count = groups_collection.count_documents({})
        
        if current_count >= limit_count:
            await message.reply_text("◄ ربات به سقف مورد نظر رسیده است . امکان نصب وجود نداره لطفا از ربات های دیگر استفاده بکنیم")
            try:
                await client.leave_chat(chat.id)
            except:
                pass
            return

    mem_settings = settings_collection.find_one({"_id": "min_member_settings"}) or {}
    min_limit = mem_settings.get("limit", 0)
    if min_limit > 0:
        count = await client.get_chat_members_count(chat.id)
        if count < min_limit:
            await message.reply_text(f"◕ من خیلی متاسفم مالک محترم ... !\nمن زیر {min_limit} ممبر نصب نمیشم")
            try:
                await client.leave_chat(chat.id)
            except:
                pass
            return

    
    admin_ids = []
    owner = None
    async for m in client.get_chat_members(chat.id, filter=ChatMembersFilter.ADMINISTRATORS):
        if m.user and not m.user.is_bot and not m.user.is_deleted:
            if m.user.id not in admin_ids:
                admin_ids.append(m.user.id)
        if m.status == ChatMemberStatus.OWNER and m.user:
            owner = m.user
    
    if message.from_user.id not in admin_ids:
        admin_ids.append(message.from_user.id)

    owner_name = owner.mention if owner else "پیدا نشد"
    owner_id = owner.id if owner else "پیدا نشد"
    owner_username = f"@{owner.username}" if owner and owner.username else "ندارد"

    install_text = INSTALL_SUCCESS_TEXT.format(
        group_title=chat.title, group_id=chat.id,
        owner_name=owner_name, owner_id=owner_id, owner_username=owner_username
    )
    reply_markup = InlineKeyboardMarkup([[InlineKeyboardButton("پشتیبانی", url=SUPPORT_GROUP_URL)]])
    await safe_reply_text(message, install_text, reply_markup=reply_markup)
    
    groups_collection.insert_one({
        "_id": chat.id, 
        "title": chat.title,
        "queue_mode": False, 
        "queue": [],
        "player_admins": admin_ids,
        "player_vices": [],
        "voice_stats": {}
    })

    try:
        bot_info = client.me or await client.get_me()
        try:
            invite_link = await client.export_chat_invite_link(chat.id)
        except:
            invite_link = "لینک موجود نیست"
        
        tehran_tz = pytz.timezone('Asia/Tehran')
        now = datetime.now(tehran_tz).strftime("%Y-%m-%d | %H:%M:%S")
        
        log_message = LOG_TEXT.format(
            a=now,
            group_name=chat.title,
            group_id=chat.id,
            group_link=invite_link,
            user_name=message.from_user.first_name,
            user_username=f"@{message.from_user.username}" if message.from_user.username else "ندارد",
            user_id=message.from_user.id,
            bot_name=bot_info.first_name,
            bot_id=bot_info.id,
            bot_username=f"@{bot_info.username}"
        )
        await client.send_message(
            LOG_GROUP_ID, 
            log_message, 
            link_preview_options=LinkPreviewOptions(is_disabled=True)
        )
    except Exception:
        pass

async def _extract_target_user(client, message, prefix_pattern):
    if message.reply_to_message and message.reply_to_message.from_user:
        return message.reply_to_message.from_user
    rest = re.sub(prefix_pattern, "", (message.text or "").strip(), count=1, flags=re.IGNORECASE).strip()
    if rest:
        user_input = rest.split()[0]
        try:
            return await client.get_users(int(user_input) if user_input.isdigit() else user_input)
        except Exception:
            return None
    return None


@app.on_message(filters.regex(r"^(پیکربندی|Config Player)$") & filters.group)
async def config_player_cmd(client, message):
    if not message.from_user: return
    chat_id = message.chat.id
    user_id = message.from_user.id
    
    owner_user = None
    
    if not owner.is_sudo(user_id):
        try:
            member = await client.get_chat_member(chat_id, user_id)
            if member.status != ChatMemberStatus.OWNER:
                 return 
            owner_user = member.user
        except:
            return 
    else:
        try:
            async for member in client.get_chat_members(chat_id, filter=ChatMembersFilter.ADMINISTRATORS):
                if member.status == ChatMemberStatus.OWNER:
                    owner_user = member.user
                    break
        except:
            pass
            
    if not owner_user:
        owner_user = message.from_user

    admin_ids = []
    admin_mentions = []
    
    async for m in client.get_chat_members(chat_id, filter=ChatMembersFilter.ADMINISTRATORS):
        if m.user and not m.user.is_bot and not m.user.is_deleted:
            if m.user.id not in admin_ids:
                admin_ids.append(m.user.id)
                if m.status != ChatMemberStatus.OWNER:
                    admin_mentions.append(m.user.mention)
    
    if owner_user.id not in admin_ids:
        admin_ids.append(owner_user.id)

    groups_collection.update_one(
        {"_id": chat_id},
        {"$set": {"player_admins": admin_ids, "title": message.chat.title}},
        upsert=True
    )

    owner_mention = owner_user.mention
    sender_mention = message.from_user.mention
    
    admins_list_text = "\n".join(admin_mentions) if admin_mentions else "لیست خالی"

    text = f"""• پیکربندی پلیر انجام شد !
┈┅━━⊷⊰✯⊱⊶━━┅┈
◄ مالک پلیر:
{owner_mention}

◄ ادمین‌ پلیر:
{admins_list_text}

┈┅━━⊷⊰✯⊱⊶━━┅┈
◄ توسط :
{sender_mention}"""
    
    await safe_reply_text(message, text)

@app.on_message(filters.regex(r"^(ارتقا معاون پلیر|SetDeputy Player)") & filters.group)
async def promote_vice_cmd(client, message):
    if not message.from_user: return
    chat_id = message.chat.id
    group_data = groups_collection.find_one({"_id": chat_id})
    if not group_data: return
    
    user_id = message.from_user.id
    
    if not owner.is_sudo(user_id):
        try:
            sender_member = await client.get_chat_member(chat_id, user_id)
            if sender_member.status != ChatMemberStatus.OWNER:
                return 
        except:
            return 

    target_user = await _extract_target_user(client, message, r"^(ارتقا معاون پلیر|SetDeputy Player)")
    
    if not target_user:
        return

    if target_user.is_self:
        return await message.reply_text("اسگل میخوا ی منو ارتقا بدی؟ من خودم تور ارتقا دادم!")
    
    try:
        tm = await client.get_chat_member(chat_id, target_user.id)
        if tm.status == ChatMemberStatus.OWNER:
             return await message.reply_text("◄ عجب خنگی هستی حاجی یارو مالک گروه میخوای چیکار کنی باهاش خدا میدونه!😆")
    except:
        pass

    current_vices = group_data.get("player_vices", [])
    if target_user.id not in current_vices:
        groups_collection.update_one(
            {"_id": chat_id},
            {
                "$push": {"player_vices": target_user.id},
                "$addToSet": {"player_admins": target_user.id}
            }
        )

    text = f"""• کاربر {target_user.mention} به لیست معاونین پلیر افزوده شد.
┈┅━━⊷⊰✯⊱⊶━━┅┈
◄ توسط : {message.from_user.mention}"""
    await safe_reply_text(message, text)

@app.on_message(filters.regex(r"^(عزل معاون پلیر|RemDeputy Player)") & filters.group)
async def demote_vice_cmd(client, message):
    if not message.from_user: return
    chat_id = message.chat.id
    group_data = groups_collection.find_one({"_id": chat_id})
    if not group_data: return

    user_id = message.from_user.id
    
    if not owner.is_sudo(user_id):
        try:
            sender_member = await client.get_chat_member(chat_id, user_id)
            if sender_member.status != ChatMemberStatus.OWNER:
                return 
        except:
            return 

    target_user = await _extract_target_user(client, message, r"^(عزل معاون پلیر|RemDeputy Player)")
    
    if not target_user:
        return

    if target_user.is_self:
        return await message.reply_text("اسگل میخوا ی منو ارتقا بدی؟ من خودم تور ارتقا دادم!")

    if owner.is_sudo(target_user.id):
        return await message.reply_text("این کاربر مقام دار ربات است شما نمیتوانید مقام دار ربات عزل کنید !")

    try:
        tm = await client.get_chat_member(chat_id, target_user.id)
        if tm.status == ChatMemberStatus.OWNER:
             return await message.reply_text("◄ عجب خنگی هستی حاجی یارو مالک گروه میخوای چیکار کنی باهاش خدا میدونه!😆")
    except:
        pass

    current_vices = group_data.get("player_vices", [])
    if target_user.id in current_vices:
        groups_collection.update_one(
            {"_id": chat_id},
            {
                "$pull": {"player_vices": target_user.id, "player_admins": target_user.id}
            }
        )
        text = f"""• کاربر {target_user.mention} دیگر معاون پلیر نیست.
┈┅━━⊷⊰✯⊱⊶━━┅┈
◄ توسط : {message.from_user.mention}"""
        await safe_reply_text(message, text)
    else:
        await message.reply_text("این کاربر معاون پلیر نیست.")

@app.on_message(filters.regex(r"^(لیست معاون پلیر|ListDeputy Player)$") & filters.group)
async def list_vice_cmd(client, message):
    if not message.from_user: return
    chat_id = message.chat.id
    group_data = groups_collection.find_one({"_id": chat_id})
    if not group_data: return

    user_id = message.from_user.id
    
    if not owner.is_sudo(user_id):
        try:
            sender_member = await client.get_chat_member(chat_id, user_id)
            if sender_member.status != ChatMemberStatus.OWNER:
                 return 
        except:
            return 

    vices = group_data.get("player_vices", [])
    if not vices:
        return await message.reply_text("• لیست معاونین پلیر خالی است.")

    list_text = ""
    count = 1
    for uid in vices:
        try:
            u = await client.get_users(uid)
            list_text += f"{count}. {u.mention}\n"
        except:
            list_text += f"{count}. کاربر ({uid})\n"
        count += 1
    
    text = f"""• لیست معاونین پلیر:
┈┅━━⊷⊰✯⊱⊶━━┅┈
{list_text}"""
    await safe_reply_text(message, text)

@app.on_message(filters.regex(r"^(پاکسازی لیست معاون پلیر|ClearListDeputy Player)$") & filters.group)
async def clear_vice_cmd(client, message):
    if not message.from_user: return
    chat_id = message.chat.id
    group_data = groups_collection.find_one({"_id": chat_id})
    if not group_data: return

    user_id = message.from_user.id
    
    if not owner.is_sudo(user_id):
        try:
            sender_member = await client.get_chat_member(chat_id, user_id)
            if sender_member.status != ChatMemberStatus.OWNER:
                return 
        except:
            return 

    vices = group_data.get("player_vices", [])
    if not vices:
         return await message.reply_text("• لیست معاونین پلیر از قبل خالی می باشد !")
    
    groups_collection.update_one(
        {"_id": chat_id},
        {
            "$set": {"player_vices": []},
            "$pull": {"player_admins": {"$in": vices}}
        }
    )
    
    text = f"""• لیست معاونین پلیر پاکسازی شد.
┈┅━━⊷⊰✯⊱⊶━━┅┈
◄ توسط : {message.from_user.mention}"""
    await safe_reply_text(message, text)

@app.on_message(filters.regex(r"^(ارتقا مقام پلیر|Promote Player)") & filters.group)
async def promote_player_cmd(client, message):
    if not message.from_user: return
    chat_id = message.chat.id
    group_data = groups_collection.find_one({"_id": chat_id})
    if not group_data: return
    
    current_admins = group_data.get("player_admins", [])
    current_vices = group_data.get("player_vices", [])
    
    is_allowed = False
    user_id = message.from_user.id

    if owner.is_sudo(user_id):
        is_allowed = True
    elif user_id in current_vices:
        is_allowed = True
    else:
        try:
            m = await client.get_chat_member(chat_id, user_id)
            if m.status == ChatMemberStatus.OWNER:
                is_allowed = True
        except:
            pass
    
    if not is_allowed:
        return 

    target_user = await _extract_target_user(client, message, r"^(ارتقا مقام پلیر|Promote Player)")
    
    if not target_user:
        return

    if target_user.is_self:
        return await message.reply_text("اسگل میخوا ی منو ارتقا بدی؟ من خودم تور ارتقا دادم!")
    
    try:
        tm = await client.get_chat_member(chat_id, target_user.id)
        if tm.status == ChatMemberStatus.OWNER:
             return await message.reply_text("◄ عجب خنگی هستی حاجی یارو مالک گروه میخوای چیکار کنی باهاش خدا میدونه!😆")
    except:
        pass

    if target_user.id not in current_admins:
        groups_collection.update_one(
            {"_id": chat_id},
            {"$push": {"player_admins": target_user.id}}
        )

    text = f"""• کاربر  {target_user.mention} به لیست مدیران پلیر افزوده شد.
┈┅━━⊷⊰✯⊱⊶━━┅┈
◄ توسط : {message.from_user.mention}"""
    
    await safe_reply_text(message, text)

@app.on_message(filters.regex(r"^(عزل مقام پلیر|Demote Player)") & filters.group)
async def demote_player_cmd(client, message):
    if not message.from_user: return
    chat_id = message.chat.id
    group_data = groups_collection.find_one({"_id": chat_id})
    if not group_data: return
    
    current_admins = group_data.get("player_admins", [])
    current_vices = group_data.get("player_vices", [])
    
    is_sender_owner = False
    is_sender_vice = False
    is_bot_admin = False
    user_id = message.from_user.id

    if owner.is_sudo(user_id):
        is_bot_admin = True

    if user_id in current_vices:
        is_sender_vice = True
    
    try:
        m = await client.get_chat_member(chat_id, user_id)
        if m.status == ChatMemberStatus.OWNER:
            is_sender_owner = True
    except:
        pass
            
    if not (is_sender_owner or is_sender_vice or is_bot_admin):
        return 

    target_user = await _extract_target_user(client, message, r"^(عزل مقام پلیر|Demote Player)")

    if not target_user:
        return

    if target_user.is_self:
        return await message.reply_text("اسگل میخوا ی منو ارتقا بدی؟ من خودم تور ارتقا دادم!")

    if owner.is_sudo(target_user.id):
        return await message.reply_text("این کاربر مقام دار ربات است شما نمیتوانید مقام دار ربات عزل کنید !")

    try:
        target_member = await client.get_chat_member(chat_id, target_user.id)
        if target_member.status == ChatMemberStatus.OWNER:
            return await message.reply_text("◄ عجب خنگی هستی حاجی یارو مالک گروه میخوای چیکار کنی باهاش خدا میدونه!😆")
    except:
        pass
    
    if is_sender_vice and not is_sender_owner and not is_bot_admin:
        if target_user.id in current_vices:
            return await message.reply_text("❌ شما نمیتوانید یک معاون دیگر را عزل کنید.")

    if target_user.id in current_admins:
        groups_collection.update_one(
            {"_id": chat_id},
            {"$pull": {"player_admins": target_user.id}}
        )
        
        text = f"""• کاربر  {target_user.mention} دیگر مدیر پلیر نیست.
┈┅━━⊷⊰✯⊱⊶━━┅┈
◄ توسط : {message.from_user.mention}"""
        await safe_reply_text(message, text)
    else:
        await message.reply_text("این کاربر در لیست مدیران پلیر نیست.")

@app.on_message(filters.regex(r"^(لیست مدیران|ListAdmin Player)$") & filters.group)
async def list_player_admins_cmd(client, message):
    if not message.from_user: return
    chat_id = message.chat.id
    group_data = groups_collection.find_one({"_id": chat_id})
    if not group_data: return
    
    current_admins = group_data.get("player_admins", [])
    user_id = message.from_user.id

    has_access = False
    if owner.is_sudo(user_id):
        has_access = True
    elif user_id in current_admins:
        has_access = True
    else:
        try:
            m = await client.get_chat_member(chat_id, user_id)
            if m.status == ChatMemberStatus.OWNER:
                has_access = True
        except:
            pass
            
    if not has_access:
        return 
    
    current_vices = group_data.get("player_vices", [])
    
    owner_id = 0
    async for member in client.get_chat_members(chat_id, filter=ChatMembersFilter.ADMINISTRATORS):
        if member.status == ChatMemberStatus.OWNER:
            owner_id = member.user.id
            break

    real_admins_ids = [uid for uid in current_admins if uid not in current_vices and uid != owner_id]

    if not real_admins_ids:
        return await message.reply_text("• لیست مدیران پلیر خالی است.")

    admins_text = ""
    count = 1
    for uid in real_admins_ids:
        try:
            u = await client.get_users(uid)
            admins_text += f"{count}. {u.mention}\n"
        except:
            admins_text += f"{count}. کاربر ({uid})\n"
        count += 1
            
    text = f"""• لیست مدیران پلیر:
┈┅━━⊷⊰✯⊱⊶━━┅┈
{admins_text}"""
    
    await safe_reply_text(message, text)

@app.on_message(filters.regex(r"^(پاکسازی لیست مدیران|ClearListAdmin Player)$") & filters.group)
async def clear_player_admins_cmd(client, message):
    if not message.from_user: return
    chat_id = message.chat.id
    group_data = groups_collection.find_one({"_id": chat_id})
    if not group_data: return
    
    current_admins = group_data.get("player_admins", [])
    current_vices = group_data.get("player_vices", [])
    user_id = message.from_user.id

    is_owner = False
    
    if owner.is_sudo(user_id):
        is_owner = True
    else:
        try:
            m = await client.get_chat_member(chat_id, user_id)
            if m.status == ChatMemberStatus.OWNER:
                is_owner = True
        except:
            pass
    
    if not is_owner:
        return 
    
    owner_id = 0
    async for member in client.get_chat_members(chat_id, filter=ChatMembersFilter.ADMINISTRATORS):
        if member.status == ChatMemberStatus.OWNER:
            owner_id = member.user.id
            break
            
    to_keep = set(current_vices)
    if owner_id:
        to_keep.add(owner_id)
        
    real_admins_count = 0
    for uid in current_admins:
        if uid not in to_keep:
            real_admins_count += 1
            
    if real_admins_count == 0:
        await message.reply_text("• لیست مدیران پلیر از قبل خالی می باشد !")
        return

    groups_collection.update_one(
        {"_id": chat_id},
        {"$set": {"player_admins": list(to_keep)}}
    )
    
    text = f"""• لیست مدیران پلیر پاکسازی شد.
┈┅━━⊷⊰✯⊱⊶━━┅┈
◄ توسط : {message.from_user.mention}"""
    await safe_reply_text(message, text)

@app.on_message(filters.regex(r"^تنظیم$") & filters.user(SUDO_ID) & filters.reply)
async def setup_cover_handler(client, message):
    replied = message.reply_to_message
    if not (replied.photo or replied.animation):
        return await message.reply_text("× لطفاً روی یک عکس یا گیف ریپلی کنید.")

    file_size = replied.photo.file_size if replied.photo else replied.animation.file_size
    if file_size > 8 * 1024 * 1024:
        return await message.reply_text("ویدیو و عکس کمتر از 8 مگ باشد!")

    file_id = replied.photo.file_id if replied.photo else replied.animation.file_id
    media_type = "photo" if replied.photo else "animation"

    existing = settings_collection.find_one({"_id": "global_cover"})

    cache_id = str(uuid.uuid4())[:8]
    setup_cache[cache_id] = {"type": media_type, "file_id": file_id}

    if existing:
        buttons = InlineKeyboardMarkup([
            [
                InlineKeyboardButton("بله", callback_data=f"cnf_set_{cache_id}"),
                InlineKeyboardButton("نه", callback_data="cancel_set")
            ]
        ])
        await message.reply_text(
            "شما قبلاً یک رسانه برای کاور تنظیم کرده‌اید.\nآیا می‌خواهید آن را تغییر دهید؟",
            reply_markup=buttons
        )
    else:
        settings_collection.update_one(
            {"_id": "global_cover"},
            {"$set": {"file_id": file_id, "type": media_type}},
            upsert=True
        )
        await message.reply_text("رسانه با موفقیت تنظیم شد.")
        if cache_id in setup_cache:
            del setup_cache[cache_id]

@app.on_callback_query(filters.regex(r"^(cnf_set_|cancel_set)"))
async def setup_callback(client, query: CallbackQuery):
    if not query.from_user or query.from_user.id != SUDO_ID:
        return await query.answer("⛔ شما دسترسی ندارید.", show_alert=True)
    data = query.data
    if data == "cancel_set":
        await query.message.edit_text("عملیات لغو شد.")
    elif data.startswith("cnf_set_"):
        try:
            cache_id = data.replace("cnf_set_", "")
            media_info = setup_cache.get(cache_id)
            
            if not media_info:
                await query.answer("❌ زمان اعتبار این دکمه تمام شده است. لطفا دوباره تلاش کنید.", show_alert=True)
                await query.message.delete()
                return

            settings_collection.update_one(
                {"_id": "global_cover"},
                {"$set": {"file_id": media_info["file_id"], "type": media_info["type"]}},
                upsert=True
            )
            await query.message.edit_text("رسانه جدید با موفقیت جایگزین شد.")
            
            if cache_id in setup_cache:
                del setup_cache[cache_id]
                
        except Exception as e:
            await query.message.edit_text(friendly_error(e, "ذخیره کاور"))

def get_custom_player_markup(chat_id, duration_sec, current_sec=0, is_muted=False, volume=100, speed=1.0, is_paused=False, is_looping=False):
    duration_sec = int(duration_sec or 0)
    current_sec = int(current_sec or 0)
    remaining = duration_sec - current_sec
    if remaining < 0: remaining = 0

    end_time_str = f"-{get_readable_time(int(remaining))}"
    curr_time_str = get_readable_time(int(current_sec))

    timeline_bar = generate_timeline(current_sec, duration_sec)
    timeline_text = f"{curr_time_str} | {timeline_bar} | {end_time_str}"

    mute_text = "🔊 باصدا" if is_muted else "🔇 بیصدا"
    mute_callback = f"unmute_{chat_id}" if is_muted else f"mute_{chat_id}"

    vol_text = f"{volume}%"

    play_pause_button = InlineKeyboardButton("▷ ادامه", callback_data=f"resume_{chat_id}") if is_paused else InlineKeyboardButton("II مکث", callback_data=f"pause_{chat_id}")

    group_info = groups_collection.find_one({"_id": chat_id})
    queue_list = group_info.get("queue", []) if group_info else []

    if len(queue_list) > 0:
        middle_button = InlineKeyboardButton("≪ رسانه بعدی", callback_data=f"skip_{chat_id}")
    else:
        if is_looping:
            loop_text = "⟲ تکرار فعال"
        else:
            loop_text = "⟲ تکرار"
        middle_button = InlineKeyboardButton(loop_text, callback_data=f"looptoggle_{chat_id}")

    buttons = [
        [InlineKeyboardButton(timeline_text, callback_data="none")],
        [
            InlineKeyboardButton("▢ توقف", callback_data=f"stop_{chat_id}"),
            play_pause_button
        ],
        [middle_button],
        [
            InlineKeyboardButton("🔈", callback_data=f"vdown_{chat_id}"),
            InlineKeyboardButton(vol_text, callback_data="none"),
            InlineKeyboardButton("🔊", callback_data=f"vup_{chat_id}")
        ],
        [InlineKeyboardButton(mute_text, callback_data=mute_callback)],
        [
            InlineKeyboardButton("-10", callback_data=f"rw10_{chat_id}"),
            InlineKeyboardButton("+10", callback_data=f"fw10_{chat_id}")
        ],
        [
            InlineKeyboardButton("-30", callback_data=f"rw30_{chat_id}"),
            InlineKeyboardButton("+30", callback_data=f"fw30_{chat_id}")
        ],
        [InlineKeyboardButton("• بستن •", callback_data=f"close_{chat_id}")]
    ]
    return InlineKeyboardMarkup(buttons)

async def _advance_or_finish_track(chat_id, expected_run_id=None):
    async with chat_locks[chat_id]:
        if chat_id not in current_playing:
            return False
        data = current_playing[chat_id]
        if expected_run_id is not None and data.get("run_id") != expected_run_id:
            return False

        group_info = groups_collection.find_one({"_id": chat_id})
        queue_list = group_info.get("queue", []) if group_info else []
        is_looping = data.get("is_looping", False)

        if is_looping and len(queue_list) == 0:
            path = data["path"]
            has_video = data.get("has_video", False)
            stream = types.MediaStream(
                media_path=path,
                audio_parameters=types.AudioQuality.MEDIUM,
                video_parameters=types.VideoQuality.SD_480p,
                audio_flags=types.MediaStream.Flags.REQUIRED,
                video_flags=types.MediaStream.Flags.AUTO_DETECT if has_video else types.MediaStream.Flags.IGNORE,
            )
            data["suppress_end_until"] = time.time() + 2.0
            await call_py.play(chat_id, stream)
            data["start_time"] = time.time()
            data["offset"] = 0
            data["is_paused"] = False
            return False

        msg_id = data.get("panel_msg_id")
        if msg_id:
            try:
                await app.delete_messages(chat_id, msg_id)
            except Exception:
                pass

        if len(queue_list) > 0:
            next_track = queue_list.pop(0)
            stream = types.MediaStream(
                media_path=next_track["path"],
                audio_parameters=types.AudioQuality.MEDIUM,
                video_parameters=types.VideoQuality.SD_480p,
                audio_flags=types.MediaStream.Flags.REQUIRED,
                video_flags=types.MediaStream.Flags.AUTO_DETECT if next_track["has_video"] else types.MediaStream.Flags.IGNORE,
            )
            data["suppress_end_until"] = time.time() + 2.0
            await play_with_retry(chat_id, stream)
            groups_collection.update_one({"_id": chat_id}, {"$set": {"queue": queue_list}})

            old_path = data["path"]
            if old_path and os.path.exists(old_path) and old_path != next_track["path"]:
                try:
                    os.remove(old_path)
                except Exception:
                    pass

            new_run_id = time.time()
            current_playing[chat_id] = {
                "path": next_track["path"],
                "title": next_track["title"],
                "duration": next_track["duration"],
                "size_str": next_track.get("size_str", "Queue"),
                "start_time": time.time(),
                "offset": 0,
                "panel_msg_id": None,
                "is_muted": False,
                "is_paused": False,
                "volume": 100,
                "speed": 1.0,
                "is_looping": False,
                "requester_id": next_track.get("requester_id"),
                "run_id": new_run_id,
                "has_video": next_track["has_video"],
                "download_url": next_track.get("download_url"),
                "file_id": next_track.get("file_id"),
                "suppress_end_until": time.time() + 2.0,
            }

            cover_data = settings_collection.find_one({"_id": "global_cover"})
            requester_mention = next_track.get("requester_name", "کاربر")
            caption = f"""
【🎵】 **موزیک در حال پخش میباشد (از صف)** 【🎵】
【①】 **عنوان:** {next_track['title']}
【②】 **پلتفرم:** {next_track['type']}
【③】 **درخواست:** {requester_mention}
"""
            markup = get_custom_player_markup(chat_id, next_track["duration"], 0, False, 100, 1.0, False, False)
            panel_msg = await send_player_panel(app, chat_id, caption, markup, cover_data)

            if panel_msg and chat_id in current_playing and current_playing[chat_id].get("run_id") == new_run_id:
                current_playing[chat_id]["panel_msg_id"] = panel_msg.id
            asyncio.create_task(update_panel_progress(chat_id, new_run_id))
            return True

        try:
            await call_py.leave_call(chat_id)
        except Exception:
            pass

        file_size_str = data.get("size_str", "نامشخص")
        title = data.get("title", "فایل مدیا")
        duration_str = get_readable_time(int(data.get("duration") or 0))
        finish_text = f"""
✅ این رسانه به اتمام رسید

📂 نام فایل: {title}
💾 حجم فایل: {file_size_str}
⏱ مدت زمان: {duration_str}
"""
        replay_cache[chat_id] = dict(data)
        if data.get("path") and os.path.exists(data["path"]):
            try:
                os.remove(data["path"])
            except Exception:
                pass
        current_playing.pop(chat_id, None)

        replay_markup = InlineKeyboardMarkup([
            [InlineKeyboardButton("↻ پخش مجدد", callback_data=f"replay_{chat_id}")]
        ])
        await safe_send_message(app, chat_id, finish_text, reply_markup=replay_markup)
        return True


@call_py.on_update(ptg_filters.stream_end())
async def on_stream_end_handler(_, update):
    chat_id = update.chat_id
    d = current_playing.get(chat_id)
    if not d or time.time() < d.get("suppress_end_until", 0):
        return
    try:
        await _advance_or_finish_track(chat_id, expected_run_id=d.get("run_id"))
    except Exception as exc:
        logger.error("Error advancing track on StreamEnded in %s: %r", chat_id, exc, exc_info=True)


@call_py.on_update(ptg_filters.chat_update(types.ChatUpdate.Status.LEFT_CALL))
async def on_left_call_handler(_, update):
    chat_id = update.chat_id
    async with chat_locks[chat_id]:
        d = current_playing.pop(chat_id, None)
        if not d:
            return
        if d.get("panel_msg_id"):
            try:
                await app.delete_messages(chat_id, d["panel_msg_id"])
            except Exception:
                pass
        if d.get("path") and os.path.exists(d["path"]):
            try:
                os.remove(d["path"])
            except Exception:
                pass
        groups_collection.update_one({"_id": chat_id}, {"$set": {"queue": []}})


async def update_panel_progress(chat_id, run_id):
    while chat_id in current_playing:
        await asyncio.sleep(10)

        if chat_id not in current_playing:
            break
        if current_playing[chat_id].get("run_id") != run_id:
            break

        try:
            data = current_playing[chat_id]
            start_time = data["start_time"]
            duration = data["duration"]
            msg_id = data.get("panel_msg_id")
            is_muted = data.get("is_muted", False)
            volume = data.get("volume", 100)
            speed = 1.0
            offset = data.get("offset", 0)
            is_paused = data.get("is_paused", False)
            is_looping = data.get("is_looping", False)

            if is_paused:
                elapsed = offset
            else:
                elapsed = (time.time() - start_time) * speed + offset

            if duration and duration > 0 and elapsed >= duration + 2 and not is_paused:
                finished = await _advance_or_finish_track(chat_id, expected_run_id=run_id)
                if finished:
                    break
                continue

            if not msg_id:
                continue
            now = time.time()
            if now < data.get("edit_cooldown_until", 0) or (now - data.get("last_markup_edit", 0)) < 4.0:
                continue

            if elapsed < 0:
                elapsed = 0

            new_markup = get_custom_player_markup(chat_id, duration, elapsed, is_muted, volume, speed, is_paused, is_looping)
            data["last_markup_edit"] = now
            try:
                await app.edit_message_reply_markup(chat_id, msg_id, reply_markup=new_markup)
            except FloodWait as e:
                data["edit_cooldown_until"] = time.time() + min(e.value + 1, 60)
            except MessageNotModified:
                pass
            except Exception:
                pass
        except Exception:
            continue

@app.on_message(filters.regex(r"^(پخش|play)$", flags=re.IGNORECASE) & filters.group & filters.reply)
async def play_media_handler(client, message):
    if not message.from_user:
        return
    is_installed = groups_collection.find_one({"_id": message.chat.id})
    if not is_installed:
        await message.reply_text("❌ ربات در این گروه نصب نشده است!\nلطفا مالک گروه دستور «نصب» را ارسال کند.")
        return

    if not await check_join_status(client, message):
        return

    chat_id = message.chat.id
    ok, err_text, show_btn = await ensure_helper_ready(client, chat_id, auto_join=True)
    if not ok:
        markup = InlineKeyboardMarkup([[InlineKeyboardButton("افزودن هلپر", callback_data="add_helper")]]) if show_btn else None
        return await message.reply_text(err_text, reply_markup=markup)

    cover_data = settings_collection.find_one({"_id": "global_cover"})

    replied = message.reply_to_message
    if not (replied.audio or replied.video or replied.document):
        return await message.reply_text("لطفاً جهت اجرا بر روی فایل صوتی یا تصویری ریپلی کنید.")

    chat_id = message.chat.id
    if chat_id in current_playing:
        group_data = groups_collection.find_one({"_id": chat_id})
        if not (group_data and group_data.get("queue_mode", False)):
            return await message.reply_text("رسانه ی دیگری درحال پخش میباشد .")

    media_obj = replied.audio or replied.video or replied.document
    replied_file_id = media_obj.file_id if media_obj else None

    status_msg = await message.reply_text("« 1/3 » بررسی و تایید فایل ...")
    
    file_path = None
    try:
        await asyncio.sleep(1)
        await safe_edit_text(status_msg, "« 2/3 » دریافت محتوا از سرور ...")
        
        os.makedirs(DOWNLOADS_DIR, exist_ok=True)
        file_path = await replied.download(file_name=os.path.join(DOWNLOADS_DIR, ""))
        file_size = os.path.getsize(file_path)
        file_size_str = get_readable_file_size(file_size)

        await safe_edit_text(status_msg, "« 3/3 » آماده‌سازی جهت پخش ...")
        
        has_video = False
        if replied.video or (replied.document and replied.document.mime_type and replied.document.mime_type.startswith("video")):
            has_video = True

        title = (
            (replied.audio.title if replied.audio else None)
            or (replied.audio.file_name if replied.audio else None)
            or (replied.document.file_name if replied.document else None)
            or (replied.video.file_name if replied.video else None)
            or "فایل مدیا"
        )
        duration = (replied.audio.duration if replied.audio else 0) or 0
        if duration == 0 and replied.video:
            duration = replied.video.duration or 0
        if duration == 0:
            duration = int(await search.get_media_duration(file_path))

        async with chat_locks[chat_id]:
            if chat_id in current_playing:
                group_data = groups_collection.find_one({"_id": chat_id})
                queue_mode = group_data.get("queue_mode", False) if group_data else False
                
                if not queue_mode:
                    if file_path and os.path.exists(file_path):
                        try: os.remove(file_path)
                        except: pass
                    await safe_edit_text(status_msg, "رسانه ی دیگری درحال پخش میباشد .")
                    return 

                queue_item = {
                    "path": file_path,
                    "title": title,
                    "duration": duration,
                    "size_str": file_size_str,
                    "requester_id": message.from_user.id,
                    "requester_name": message.from_user.mention,
                    "has_video": has_video,
                    "type": "File",
                    "file_id": replied_file_id
                }

                groups_collection.update_one(
                    {"_id": chat_id},
                    {"$push": {"queue": queue_item}},
                    upsert=True
                )
                
                updated_group = groups_collection.find_one({"_id": chat_id})
                current_queue = updated_group.get("queue", []) if updated_group else []
                queue_names = [str(q.get('title') or "فایل مدیا") for q in current_queue]
                queue_text = " , ".join(queue_names)

                queued_text = (
                    f"◕ فعلا ربات درحال پخش می باشد !\n\n"
                    f"◄ درخواست پخش شما در لیست انتظار ثبت شد و بعد از به اتمام رسیدن پخش فعلی پخش میشود !\n\n"
                    f"صف {{ {queue_text} }}"
                )
                if not await safe_edit_text(status_msg, queued_text):
                    try: await message.reply_text(queued_text)
                    except: pass
                await controls.update_interface(chat_id, force=True)
                return
                
            stream = types.MediaStream(
                media_path=file_path,
                audio_parameters=types.AudioQuality.MEDIUM,
                video_parameters=types.VideoQuality.SD_480p,
                audio_flags=types.MediaStream.Flags.REQUIRED,
                video_flags=types.MediaStream.Flags.AUTO_DETECT if has_video else types.MediaStream.Flags.IGNORE,
            )

            try:
                await play_with_retry(message.chat.id, stream)
            except Exception as e:
                if file_path and os.path.exists(file_path):
                    try: os.remove(file_path)
                    except: pass
                err_str = str(e)
                if "No audio source found" in err_str:
                    return await safe_edit_text(status_msg, "◄ متاسفانه این فایل خراب است یا منبع صوتی ندارد!")
                if "NoActiveGroupCall" in err_str or "GROUPCALL_INVALID" in err_str:
                    return await safe_edit_text(status_msg, "📮 ویس‌چت در گروه شما فعال نمی‌باشد! لطفاً ابتدا تماس گروه را باز کنید.")
                msg_text = friendly_error(e, "پخش رسانه")
                if any(k in err_str.lower() for k in ("channel_invalid", "channel_private", "chat_admin_required", "banned", "usernotparticipant")):
                    try: await status_msg.delete()
                    except: pass
                    return await client.send_message(
                        chat_id,
                        msg_text,
                        reply_markup=InlineKeyboardMarkup([[InlineKeyboardButton("افزودن هلپر", callback_data="add_helper")]])
                    )
                if not await safe_edit_text(status_msg, msg_text):
                    try: await message.reply_text(msg_text)
                    except: pass
                return
            
            try:
                await status_msg.delete()
            except Exception:
                pass

            run_id = time.time()
            current_playing[message.chat.id] = {
                "path": file_path,
                "title": title,
                "duration": duration,
                "size_str": file_size_str,
                "start_time": time.time(),
                "offset": 0,
                "panel_msg_id": None,
                "is_muted": False,
                "is_paused": False,
                "volume": 100,
                "speed": 1.0,
                "is_looping": False,
                "requester": message.from_user.mention,
                "requester_id": message.from_user.id,
                "run_id": run_id,
                "has_video": has_video,
                "file_id": replied_file_id,
                "suppress_end_until": time.time() + 2.0,
            }

            caption = f"""
【🎵】 موزیک در حال پخش میباشد 【🎵】
【①】 نوع پخش : از طریق تلگرام
【②】 محل پخش : گروه
【③】 درخواست کننده : {message.from_user.mention}
"""
            markup = get_custom_player_markup(message.chat.id, duration, 0, False, 100, 1.0, False, False)
            panel_msg = await send_player_panel(client, message.chat.id, caption, markup, cover_data)
            
            if panel_msg and message.chat.id in current_playing and current_playing[message.chat.id].get("run_id") == run_id:
                current_playing[message.chat.id]["panel_msg_id"] = panel_msg.id

            asyncio.create_task(update_panel_progress(message.chat.id, run_id))

    except Exception as e:
        if file_path and os.path.exists(file_path):
            try: os.remove(file_path)
            except: pass
        err_out = friendly_error(e, "آماده‌سازی پخش")
        if not await safe_edit_text(status_msg, err_out):
            try: await message.reply_text(err_out)
            except: pass

@app.on_callback_query(filters.regex(r"^(add_helper)$"))
async def add_helper_callback(client, query: CallbackQuery):
    chat = query.message.chat
    uid = query.from_user.id if query.from_user else 0
    group_data = groups_collection.find_one({"_id": chat.id})
    allowed = owner.is_sudo(uid)
    if not allowed and group_data:
        allowed = uid in group_data.get("player_admins", []) or uid in group_data.get("player_vices", [])
    if not allowed:
        try:
            m = await client.get_chat_member(chat.id, uid)
            allowed = m.status in [ChatMemberStatus.OWNER, ChatMemberStatus.ADMINISTRATOR]
        except Exception:
            pass
    if not allowed:
        await query.answer("شما دسترسی ندارید", show_alert=True)
        return
    
    async def request_permissions(is_error=False):
        owner = None
        async for member in client.get_chat_members(chat.id, filter=ChatMembersFilter.ADMINISTRATORS):
            if member.status == ChatMemberStatus.OWNER:
                owner = member.user
                break
        
        owner_mention = owner.mention if owner else "مالک محترم"
        
        final_text = (
            f"مالک محترم {owner_mention}\n"
            "لطفا ربات را فول ادمین کنید تا بتوانم ربات هلپر را به گروه اضافه کنم!\n\n"
            "باتشکر"
        )

        try:
            await query.message.edit_text(
                final_text,
                reply_markup=InlineKeyboardMarkup([[InlineKeyboardButton("افزودن هلپر", callback_data="add_helper")]])
            )
        except MessageNotModified:
            if is_error:
                await query.answer("❌ هنوز ربات فول ادمین نشده است.", show_alert=True)
            else:
                pass

    try:
        me = await client.get_chat_member(chat.id, "me")
        
        can_promote_check = (me.status == ChatMemberStatus.ADMINISTRATOR and me.privileges and me.privileges.can_promote_members and me.privileges.can_invite_users)
        
        if not can_promote_check:
            await request_permissions(is_error=True)
            return

        helper_user = await resolve_helper_user(client)
        
        try:
            helper_status = await client.get_chat_member(chat.id, helper_user.id)
            if helper_status.status == ChatMemberStatus.BANNED:
                try:
                    await client.unban_chat_member(chat.id, helper_user.id)
                    await asyncio.sleep(1)
                except Exception:
                    await query.answer("ربات توسط مدیر دیگری بن شده است !", show_alert=True)
                    return
        except UserNotParticipant:
            pass
        except Exception:
            pass

        invite_link = None
        try:
            invite_link = await client.export_chat_invite_link(chat.id)
            await assistant.join_chat(invite_link)
            await asyncio.sleep(2)
        except UserAlreadyParticipant:
            pass
        except Exception:
            try:
                await client.unban_chat_member(chat.id, helper_user.id)
                await asyncio.sleep(1)
                if not invite_link:
                    invite_link = await client.export_chat_invite_link(chat.id)
                await assistant.join_chat(invite_link)
            except:
                await query.answer("ربات توسط مدیر دیگری بن شده است !", show_alert=True)
                return

        try:
            await client.promote_chat_member(
                chat.id,
                helper_user.id,
                ChatAdministratorRights(
                    can_manage_chat=True,
                    can_delete_messages=True,
                    can_manage_video_chats=True,
                    can_restrict_members=True,
                    can_promote_members=True,
                    can_invite_users=True,
                    can_pin_messages=True
                )
            )
            await query.answer("هلپر با موفقیت اضافه و ادمین شد.", show_alert=True)
            await query.message.delete()

        except RPCError as rpc_err:
            if "RIGHT_FORBIDDEN" in str(rpc_err) or "not enough rights" in str(rpc_err):
                await request_permissions(is_error=True)
            else:
                await query.answer(friendly_error(rpc_err, "ارتقای هلپر")[:180], show_alert=True)

    except Exception as e:
        await query.answer(friendly_error(e, "افزودن هلپر")[:180], show_alert=True)

@app.on_callback_query(filters.regex(r"^(pause|resume|stop|close|vup|vdown|mute|unmute|rw10|fw10|rw30|fw30|replay|looptoggle|skip)_(-?\d+)$"))
async def player_callback(client, query: CallbackQuery):
    if not query.from_user:
        return
    data = query.data
    action, chat_id_str = data.rsplit("_", 1)
    chat_id = int(chat_id_str)
    uid = query.from_user.id

    allowed = owner.is_sudo(uid)
    if not allowed and chat_id in current_playing:
        if current_playing[chat_id].get("requester_id") == uid:
            allowed = True
    if not allowed:
        group_info = groups_collection.find_one({"_id": chat_id})
        if group_info and (uid in group_info.get("player_admins", []) or uid in group_info.get("player_vices", [])):
            allowed = True
    if not allowed:
        await query.answer("⛔ شما دسترسی ندارید! فقط درخواست کننده یا مدیران مجاز هستند.", show_alert=True)
        return

    try:
        if action == "replay":
            if chat_id in current_playing:
                return await query.answer("رسانه ی دیگری درحال پخش میباشد .", show_alert=True)
            if chat_id in replay_cache:
                old_data = replay_cache[chat_id]
                file_path = old_data['path']
                
                if not file_path or not os.path.exists(file_path):
                    d_url = old_data.get('download_url')
                    f_id = old_data.get('file_id')
                    if d_url:
                        try: await query.answer()
                        except Exception: pass
                        dl_msg = await client.send_message(chat_id, "⏳ فایل حذف شده است، در حال دانلود مجدد ...")
                        try:
                            os.makedirs(DOWNLOADS_DIR, exist_ok=True)
                            base_dl = os.path.join(DOWNLOADS_DIR, f"replay_{chat_id}_{int(time.time())}")
                            file_path, _ = await asyncio.to_thread(
                                search._ytdlp_download_sync,
                                d_url,
                                base_dl,
                                old_data.get("has_video", False),
                            )
                            if not file_path or not os.path.exists(file_path):
                                await dl_msg.edit_text("❌ خطا در دانلود مجدد.")
                                return
                            await dl_msg.delete()
                        except Exception as e:
                            await dl_msg.edit_text(friendly_error(e, "دانلود مجدد"))
                            return
                    elif f_id:
                        try: await query.answer()
                        except Exception: pass
                        dl_msg = await client.send_message(chat_id, "⏳ در حال دریافت مجدد فایل از تلگرام ...")
                        try:
                            os.makedirs(DOWNLOADS_DIR, exist_ok=True)
                            file_path = await client.download_media(f_id, file_name=os.path.join(DOWNLOADS_DIR, ""))
                            await dl_msg.delete()
                        except Exception as e:
                            await dl_msg.edit_text(friendly_error(e, "دریافت مجدد فایل"))
                            return
                    else:
                        await query.answer("❌ فایل منقضی شده و لینک دانلود موجود نیست.", show_alert=True)
                        return
                else:
                    try: await query.answer()
                    except Exception: pass

                ok, err_text, show_btn = await ensure_helper_ready(client, chat_id, auto_join=True)
                if not ok:
                    markup = InlineKeyboardMarkup([[InlineKeyboardButton("افزودن هلپر", callback_data="add_helper")]]) if show_btn else None
                    await client.send_message(chat_id, err_text, reply_markup=markup)
                    return

                await query.message.delete()
                status_msg = await client.send_message(chat_id, "✦ راه اندازی مجدد پخش ...")
                
                has_video = old_data.get('has_video', False)

                stream = types.MediaStream(
                    media_path=file_path,
                    audio_parameters=types.AudioQuality.MEDIUM,
                    video_parameters=types.VideoQuality.SD_480p,
                    audio_flags=types.MediaStream.Flags.REQUIRED,
                    video_flags=types.MediaStream.Flags.AUTO_DETECT if has_video else types.MediaStream.Flags.IGNORE,
                )

                try:
                    await play_with_retry(chat_id, stream)
                except Exception as play_exc:
                    try:
                        await status_msg.delete()
                    except Exception:
                        pass
                    await safe_send_message(client, chat_id, friendly_error(play_exc, "پخش مجدد"))
                    return
                try:
                    await status_msg.delete()
                except Exception:
                    pass
                
                run_id = time.time()
                current_playing[chat_id] = {
                    "path": file_path,
                    "title": old_data['title'],
                    "duration": old_data['duration'],
                    "size_str": old_data['size_str'],
                    "start_time": time.time(),
                    "offset": 0,
                    "panel_msg_id": None,
                    "is_muted": False,
                    "is_paused": False,
                    "volume": 100,
                    "speed": 1.0,
                    "is_looping": False,
                    "requester_id": query.from_user.id,
                    "run_id": run_id,
                    "has_video": has_video,
                    "download_url": old_data.get('download_url'),
                    "file_id": old_data.get('file_id'),
                    "suppress_end_until": time.time() + 2.0,
                }

                cover_data = settings_collection.find_one({"_id": "global_cover"})
                
                caption = f"""
【🎵】 موزیک در حال پخش میباشد 【🎵】
【①】 نوع پخش : پخش مجدد ↻
【②】 محل پخش : گروه
【③】 درخواست کننده : {query.from_user.mention}
"""
                markup = get_custom_player_markup(chat_id, old_data['duration'], 0, False, 100, 1.0, False, False)
                panel_msg = await send_player_panel(client, chat_id, caption, markup, cover_data)

                if panel_msg and chat_id in current_playing and current_playing[chat_id].get("run_id") == run_id:
                    current_playing[chat_id]["panel_msg_id"] = panel_msg.id
                asyncio.create_task(update_panel_progress(chat_id, run_id))
            else:
                await query.answer("❌ اطلاعاتی یافت نشد.", show_alert=True)

        elif action == "stop":
            try:
                await call_py.leave_call(chat_id)
            except Exception:
                pass
            try:
                await query.message.delete()
            except Exception:
                pass
            stopper_mention = query.from_user.mention
            await safe_send_message(client, chat_id, f"⛔ پخش توسط {stopper_mention} متوقف شد.")
            
            groups_collection.update_one({"_id": chat_id}, {"$set": {"queue": []}})

            if chat_id in current_playing:
                try:
                    os.remove(current_playing[chat_id]['path'])
                except:
                    pass
                del current_playing[chat_id]
            return

        elif action == "skip":
            async with chat_locks[chat_id]:
                group_info = groups_collection.find_one({"_id": chat_id})
                queue_list = group_info.get("queue", []) if group_info else []

                if not queue_list:
                    await query.answer("⚠️ صف خالی است.", show_alert=True)
                    return
                
                next_track = queue_list.pop(0)
                stream = types.MediaStream(
                    media_path=next_track['path'],
                    audio_parameters=types.AudioQuality.MEDIUM,
                    video_parameters=types.VideoQuality.SD_480p,
                    audio_flags=types.MediaStream.Flags.REQUIRED,
                    video_flags=types.MediaStream.Flags.AUTO_DETECT if next_track['has_video'] else types.MediaStream.Flags.IGNORE,
                )
                if chat_id in current_playing:
                    current_playing[chat_id]['suppress_end_until'] = time.time() + 2.0
                await play_with_retry(chat_id, stream)
                groups_collection.update_one({"_id": chat_id}, {"$set": {"queue": queue_list}})
                await query.answer("✅")
                
                if chat_id in current_playing:
                    old_path = current_playing[chat_id]['path']
                    try:
                        if os.path.exists(old_path) and old_path != next_track['path']:
                            os.remove(old_path)
                    except:
                        pass
                
                try:
                    await query.message.delete()
                except Exception:
                    pass

                new_run_id = time.time()
                current_playing[chat_id] = {
                    "path": next_track['path'],
                    "title": next_track['title'],
                    "duration": next_track['duration'],
                    "size_str": next_track.get('size_str', 'Queue'),
                    "start_time": time.time(),
                    "offset": 0,
                    "panel_msg_id": None,
                    "is_muted": False,
                    "is_paused": False,
                    "volume": 100,
                    "speed": 1.0,
                    "is_looping": False,
                    "requester_id": next_track.get('requester_id'),
                    "run_id": new_run_id,
                    "has_video": next_track['has_video'],
                    "download_url": next_track.get('download_url'),
                    "file_id": next_track.get('file_id'),
                    "suppress_end_until": time.time() + 2.0,
                }

                cover_data = settings_collection.find_one({"_id": "global_cover"})
                requester_mention = next_track.get('requester_name', 'کاربر')
                caption = f"""
【🎵】 **موزیک در حال پخش میباشد (از صف)** 【🎵】
【①】 **عنوان:** {next_track['title']}
【②】 **پلتفرم:** {next_track['type']}
【③】 **درخواست:** {requester_mention}
"""
                markup = get_custom_player_markup(chat_id, next_track['duration'], 0, False, 100, 1.0, False, False)
                panel_msg = await send_player_panel(client, chat_id, caption, markup, cover_data)

                if panel_msg and chat_id in current_playing and current_playing[chat_id].get("run_id") == new_run_id:
                    current_playing[chat_id]["panel_msg_id"] = panel_msg.id
                asyncio.create_task(update_panel_progress(chat_id, new_run_id))

        elif action in ["vup", "vdown"]:
            if chat_id in current_playing:
                if current_playing[chat_id].get('is_muted', False):
                    await call_py.unmute(chat_id)
                    current_playing[chat_id]['is_muted'] = False

                current_vol = current_playing[chat_id].get('volume', 100)
                
                if action == "vup":
                    new_vol = min(current_vol + 10, 200)
                else:
                    if current_vol - 10 < 10:
                        await query.answer("❌ کمتر از 10 مجاز نیست!", show_alert=True)
                        return
                    new_vol = max(current_vol - 10, 0)
                
                await call_py.change_volume_call(chat_id, new_vol)
                current_playing[chat_id]['volume'] = new_vol
                await query.answer(f"🔊 ولوم: {new_vol}%")
                
                d = current_playing[chat_id]
                is_paused = d.get('is_paused', False)
                if is_paused:
                    elapsed = d.get('offset', 0)
                else:
                    elapsed = (time.time() - d['start_time']) * d.get('speed', 1.0) + d.get('offset', 0)

                new_markup = get_custom_player_markup(chat_id, d['duration'], elapsed, False, new_vol, d.get('speed', 1.0), is_paused, d.get('is_looping', False))
                await safe_edit_markup(query, new_markup, data_dict=d, wait_on_small=True)
            else:
                await query.answer("پخش فعالی یافت نشد", show_alert=True)

        elif action == "mute":
            if chat_id not in current_playing:
                return await query.answer("پخش فعالی یافت نشد", show_alert=True)
            await call_py.mute(chat_id)
            current_playing[chat_id]['is_muted'] = True
            await query.answer("🔇 بیصدا شد")
            d = current_playing[chat_id]
            is_paused = d.get('is_paused', False)
            if is_paused:
                elapsed = d.get('offset', 0)
            else:
                elapsed = (time.time() - d['start_time']) * d.get('speed', 1.0) + d.get('offset', 0)
            new_markup = get_custom_player_markup(chat_id, d['duration'], elapsed, True, d['volume'], d['speed'], is_paused, d.get('is_looping', False))
            await safe_edit_markup(query, new_markup, data_dict=d, wait_on_small=True)
        
        elif action == "unmute":
            if chat_id not in current_playing:
                return await query.answer("پخش فعالی یافت نشد", show_alert=True)
            await call_py.unmute(chat_id)
            current_playing[chat_id]['is_muted'] = False
            await query.answer("🔊 باصدا شد")
            d = current_playing[chat_id]
            is_paused = d.get('is_paused', False)
            if is_paused:
                elapsed = d.get('offset', 0)
            else:
                elapsed = (time.time() - d['start_time']) * d.get('speed', 1.0) + d.get('offset', 0)
            new_markup = get_custom_player_markup(chat_id, d['duration'], elapsed, False, d['volume'], d['speed'], is_paused, d.get('is_looping', False))
            await safe_edit_markup(query, new_markup, data_dict=d, wait_on_small=True)

        elif action == "pause":
            if chat_id in current_playing:
                d = current_playing[chat_id]
                if d.get('is_paused', False):
                    await query.answer("⏸ پخش از قبل متوقف است.")
                    return
                elapsed_before_pause = (time.time() - d['start_time']) * d.get('speed', 1.0) + d.get('offset', 0)
                d['offset'] = elapsed_before_pause
                d['is_paused'] = True

                try:
                    await call_py.pause(chat_id)
                except Exception:
                    pass
                await query.answer("⏸ مکث")
                new_markup = get_custom_player_markup(chat_id, d['duration'], elapsed_before_pause, d['is_muted'], d['volume'], d['speed'], True, d.get('is_looping', False))
                await safe_edit_markup(query, new_markup, data_dict=d, wait_on_small=True)
            else:
                await query.answer("پخش فعالی یافت نشد", show_alert=True)
        
        elif action == "resume":
            if chat_id in current_playing:
                d = current_playing[chat_id]
                if not d.get('is_paused', False):
                    await query.answer("▶️ پخش در حال اجراست.")
                    return
                d['is_paused'] = False
                d['start_time'] = time.time()
                
                try:
                    await call_py.resume(chat_id)
                except Exception:
                    pass
                await query.answer("▶️ ادامه")
                new_markup = get_custom_player_markup(chat_id, d['duration'], d.get('offset', 0), d['is_muted'], d['volume'], d['speed'], False, d.get('is_looping', False))
                await safe_edit_markup(query, new_markup, data_dict=d, wait_on_small=True)
            else:
                await query.answer("پخش فعالی یافت نشد", show_alert=True)

        elif action == "looptoggle":
            if chat_id in current_playing:
                group_info = groups_collection.find_one({"_id": chat_id})
                queue_list = group_info.get("queue", []) if group_info else []
                
                if len(queue_list) > 0:
                    await query.answer("⚠️ به دلیل وجود رسانه در صف، تکرار غیرفعال است.", show_alert=True)
                    return

                is_looping = not current_playing[chat_id]['is_looping']
                current_playing[chat_id]['is_looping'] = is_looping
                
                text_alert = "🔄 تکرار فعال شد" if is_looping else "❌ تکرار غیرفعال شد"
                await query.answer(text_alert)
                
                d = current_playing[chat_id]
                is_paused = d.get('is_paused', False)
                if is_paused:
                    elapsed = d.get('offset', 0)
                else:
                    elapsed = (time.time() - d['start_time']) * d.get('speed', 1.0) + d.get('offset', 0)
                
                new_markup = get_custom_player_markup(chat_id, d['duration'], elapsed, d['is_muted'], d['volume'], d['speed'], is_paused, is_looping)
                await safe_edit_markup(query, new_markup, data_dict=d, wait_on_small=True)
                
        elif action == "close":
            await query.message.delete()
            
        elif action in ["rw10", "fw10", "rw30", "fw30"]:
            if chat_id in current_playing:
                d = current_playing[chat_id]
                
                if d.get('is_paused', False):
                    current_offset = d.get('offset', 0)
                else:
                    elapsed = (time.time() - d['start_time']) * d.get('speed', 1.0)
                    current_offset = d.get('offset', 0) + elapsed

                new_offset = current_offset
                new_speed = 1.0 

                seconds = int(action[2:])
                is_forward = action.startswith("fw")
                if is_forward:
                    new_offset += seconds
                    await query.answer(f"⏩ {seconds} ثانیه جلو")
                else:
                    new_offset -= seconds
                    await query.answer(f"⏪ {seconds} ثانیه عقب")
                
                if new_offset < 0: new_offset = 0
                if d['duration'] > 0 and new_offset > d['duration']:
                    new_offset = max(0, d['duration'] - 1)

                path = d['path']
                has_video = d.get('has_video', False)
                
                ffmpeg_params = f"-ss {new_offset}"

                stream = types.MediaStream(
                    media_path=path,
                    audio_parameters=types.AudioQuality.MEDIUM,
                    video_parameters=types.VideoQuality.SD_480p,
                    audio_flags=types.MediaStream.Flags.REQUIRED,
                    video_flags=types.MediaStream.Flags.AUTO_DETECT if has_video else types.MediaStream.Flags.IGNORE,
                    ffmpeg_parameters=ffmpeg_params
                )

                d['suppress_end_until'] = time.time() + 2.0
                await play_with_retry(chat_id, stream)
                if d.get('is_muted'):
                    try: await call_py.mute(chat_id)
                    except Exception: pass
                elif d.get('volume', 100) != 100:
                    try: await call_py.change_volume_call(chat_id, d['volume'])
                    except Exception: pass

                current_playing[chat_id]['start_time'] = time.time()
                current_playing[chat_id]['offset'] = new_offset
                current_playing[chat_id]['speed'] = new_speed
                current_playing[chat_id]['is_paused'] = False
                
                new_markup = get_custom_player_markup(chat_id, d['duration'], new_offset, d['is_muted'], d['volume'], new_speed, False, d.get('is_looping', False))
                await safe_edit_markup(query, new_markup, data_dict=d, wait_on_small=True)

    except Exception as e:
        err_txt = friendly_error(e, "کنترل پلیر")
        if query.id not in _answered_cq_ids:
            try:
                await query.answer(err_txt[:180], show_alert=True)
                return
            except Exception:
                pass
        await safe_send_message(client, chat_id, err_txt)

@app.on_chat_member_updated(filters.group)
async def kick_handler(client, message):
    old = message.old_chat_member
    new = message.new_chat_member
    user = new.user if new else (old.user if old else None)
    if not user or not user.is_self:
        message.continue_propagation()

    is_left = False
    if new and new.status in [ChatMemberStatus.LEFT, ChatMemberStatus.BANNED]:
        is_left = True
    
    if is_left:
        chat_id = message.chat.id
        chat_title = message.chat.title
        try:
            groups_collection.delete_one({"_id": chat_id})
            kicked_collection.update_one({"_id": chat_id}, {"$set": {"title": chat_title, "left_date": datetime.now()}}, upsert=True)
        except:
            pass
        
        if chat_id in current_playing:
            try:
                await call_py.leave_call(chat_id)
            except:
                pass
            del current_playing[chat_id]

        try:
            bot_info = client.me or await client.get_me()
            tehran_tz = pytz.timezone('Asia/Tehran')
            now = datetime.now(tehran_tz).strftime("%Y-%m-%d | %H:%M:%S")
            
            log_message = LEFT_LOG_TEXT.format(
                a=now,
                group_name=chat_title,
                group_id=chat_id,
                bot_name=bot_info.first_name,
                bot_id=bot_info.id,
                bot_username=f"@{bot_info.username}"
            )
            await client.send_message(
                LOG_GROUP_ID, 
                log_message, 
                link_preview_options=LinkPreviewOptions(is_disabled=True)
            )
        except Exception:
            pass
    else:
        message.continue_propagation()

@app.on_chat_member_updated(filters.group)
async def auto_leave_on_join_handler(client, message):
    if not message.new_chat_member or not message.new_chat_member.user: return
    if not message.new_chat_member.user.is_self: return

    if groups_collection.find_one({"_id": message.chat.id}):
        return

    settings = settings_collection.find_one({"_id": "install_settings"}) or {}
    if settings.get("auto_leave", False) and settings.get("limit_active", False):
        limit_count = settings.get("limit_count", 0)
        current_count = groups_collection.count_documents({})
        
        if current_count >= limit_count:
            text = f"◄ ربات به سقف نصب ({limit_count} گروه) رسیده است و امکان فعالیت در گروه جدید وجود ندارد."
            try:
                await client.send_message(message.chat.id, text)
                await client.leave_chat(message.chat.id)
            except:
                pass

async def monitor_voice_activity():
    assistant_id = None
    try:
        assistant_id = (assistant.me or await assistant.get_me()).id
    except Exception:
        pass
    while True:
        await asyncio.sleep(5)
        try:
            active_chats = list(current_playing.keys())
            for chat_id in active_chats:
                try:
                    participants = await call_py.get_participants(chat_id)
                    inc_doc = {"voice_stats.global_total": 5}
                    for participant in participants:
                        uid = participant.user_id
                        if assistant_id and uid == assistant_id:
                            continue
                        inc_doc[f"voice_stats.{uid}"] = 5
                    groups_collection.update_one({"_id": chat_id}, {"$inc": inc_doc})
                except Exception: pass
        except: pass

@app.on_callback_query(group=99)
async def _auto_answer_unanswered_callbacks(client, callback_query: CallbackQuery):
    if callback_query.id not in _answered_cq_ids:
        try:
            await callback_query.answer()
        except Exception:
            pass
