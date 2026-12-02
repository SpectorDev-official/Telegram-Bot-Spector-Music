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
import time
import os
from pyrogram import filters
from pyrogram.types import InlineKeyboardMarkup, InlineKeyboardButton, ChatAdministratorRights, CallbackQuery
from pyrogram.enums import ChatMemberStatus
from pyrogram.errors import UserAlreadyParticipant, RPCError, UserNotParticipant, FloodWait
from pytgcalls import types
from bot.config import HELPER_USERNAME, SUDO_ID
from bot.shared import app, assistant, call_py, current_playing, chat_locks, groups_collection, settings_collection, resolve_helper_user, ensure_helper_ready, close_telegram_group_call, friendly_error, safe_edit_markup, safe_edit_text, safe_reply_text, play_with_retry, send_player_panel, BASE_DIR, ASSETS_DIR

_call_tokens = {}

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

def get_readable_time(seconds: int) -> str:
    m, s = divmod(seconds, 60)
    h, m = divmod(m, 60)
    return f"{h:02}:{m:02}:{s:02}"

def generate_timeline(current, total):
    if total == 0:
        return "━○━━━━━━"
    percentage = current / total
    percentage = max(0, min(percentage, 1))
    length = 8
    filled_length = int(percentage * length)
    bar = '━' * filled_length + '○' + '━' * (length - filled_length)
    return bar

def get_custom_player_markup(chat_id, duration_sec, current_sec=0, is_muted=False, volume=100, speed=1.0, is_paused=False, is_looping=False):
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
        [InlineKeyboardButton("▢ توقف", callback_data=f"stop_{chat_id}"), play_pause_button],
        [middle_button],
        [InlineKeyboardButton("🔈", callback_data=f"vdown_{chat_id}"), InlineKeyboardButton(vol_text, callback_data="none"), InlineKeyboardButton("🔊", callback_data=f"vup_{chat_id}")],
        [InlineKeyboardButton(mute_text, callback_data=mute_callback)],
        [InlineKeyboardButton("-10", callback_data=f"rw10_{chat_id}"), InlineKeyboardButton("+10", callback_data=f"fw10_{chat_id}")],
        [InlineKeyboardButton("-30", callback_data=f"rw30_{chat_id}"), InlineKeyboardButton("+30", callback_data=f"fw30_{chat_id}")],
        [InlineKeyboardButton("• بستن •", callback_data=f"close_{chat_id}")]
    ]
    return InlineKeyboardMarkup(buttons)

async def update_interface(chat_id, force=False):
    if chat_id not in current_playing:
        return
    d = current_playing[chat_id]
    msg_id = d.get('panel_msg_id')
    if not msg_id:
        return
    now = time.time()
    if now < d.get('edit_cooldown_until', 0):
        return
    if not force and (now - d.get('last_markup_edit', 0)) < 4.0:
        return
    if d.get('is_paused', False):
        elapsed = d.get('offset', 0)
    else:
        elapsed = (now - d['start_time']) * d.get('speed', 1.0) + d.get('offset', 0)
    
    markup = get_custom_player_markup(
        chat_id, d['duration'], elapsed, 
        d.get('is_muted', False), d.get('volume', 100), 
        d.get('speed', 1.0), d.get('is_paused', False), 
        d.get('is_looping', False)
    )
    await safe_edit_markup(app, reply_markup=markup, chat_id=chat_id, msg_id=msg_id, data_dict=d, wait_on_small=force)


@app.on_message(filters.regex(r"(?i)^(لیست انتظار فعال|Queue On)$") & filters.group)
async def queue_on_cmd(client, message):
    if not await check_join_status(client, message): return
    chat_id = message.chat.id
    groups_collection.update_one(
        {"_id": chat_id},
        {"$set": {"queue_mode": True}},
        upsert=True
    )
    await message.reply_text(" لیست انتظار برای این گروه **فعال** شد.")

@app.on_message(filters.regex(r"(?i)^(لیست انتظار غیرفعال|Queue Off)$") & filters.group)
async def queue_off_cmd(client, message):
    if not await check_join_status(client, message): return
    chat_id = message.chat.id
    groups_collection.update_one(
        {"_id": chat_id},
        {"$set": {"queue_mode": False}},
        upsert=True
    )
    await message.reply_text(" لیست انتظار برای این گروه **غیرفعال** شد.")

@app.on_message(filters.regex(r"(?i)^(صف|Queue|QueueList)$") & filters.group)
async def queue_list_cmd(client, message):
    if not await check_join_status(client, message): return

    chat_id = message.chat.id
    group_info = groups_collection.find_one({"_id": chat_id})
    queue_list = group_info.get("queue", []) if group_info else []
    
    if not queue_list:
        return await message.reply_text("صف خالی است.")
    
    queue_names = [str(q.get('title') or "فایل مدیا") for q in queue_list]
    queue_text = " , ".join(queue_names)
    await message.reply_text(f"صف {{ {queue_text} }}")

@app.on_message(filters.regex(r"(?i)^(بعدی|next|skip)$") & filters.group)
async def skip_cmd(client, message):
    if not await check_join_status(client, message): return

    from bot.core.player import update_panel_progress
    from bot.shared import chat_locks
    chat_id = message.chat.id
    if chat_id not in current_playing:
        return await message.reply_text("⌖ در حال حاضر پخشی وجود ندارد !")
    
    async with chat_locks[chat_id]:
        if chat_id not in current_playing:
            return await message.reply_text("⌖ در حال حاضر پخشی وجود ندارد !")
        group_info = groups_collection.find_one({"_id": chat_id})
        queue_list = group_info.get("queue", []) if group_info else []

        if not queue_list:
            return await message.reply_text(" صف خالی است، رسانه بعدی وجود ندارد.")

        next_track = queue_list.pop(0)
        stream = types.MediaStream(
            media_path=next_track['path'],
            audio_parameters=types.AudioQuality.MEDIUM,
            video_parameters=types.VideoQuality.SD_480p,
            audio_flags=types.MediaStream.Flags.REQUIRED,
            video_flags=types.MediaStream.Flags.AUTO_DETECT if next_track['has_video'] else types.MediaStream.Flags.IGNORE,
        )
        
        current_playing[chat_id]['suppress_end_until'] = time.time() + 2.0
        try:
            await play_with_retry(chat_id, stream)
        except Exception as e:
            await message.reply_text(friendly_error(e, "پخش رسانه بعدی"))
            return

        groups_collection.update_one({"_id": chat_id}, {"$set": {"queue": queue_list}})
        old_path = current_playing[chat_id]['path']
        if old_path and os.path.exists(old_path) and old_path != next_track['path']:
            try:
                os.remove(old_path)
            except:
                pass

        msg_id = current_playing[chat_id].get('panel_msg_id')
        try:
            await app.delete_messages(chat_id, msg_id)
        except:
            pass

        new_run_id = time.time()
        track_title = str(next_track.get('title') or "فایل مدیا")
        current_playing[chat_id] = {
            "path": next_track['path'],
            "title": track_title,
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
【①】 **عنوان:** {track_title}
【②】 **پلتفرم:** {next_track['type']}
【③】 **درخواست:** {requester_mention}
"""
        markup = get_custom_player_markup(chat_id, next_track['duration'], 0, False, 100, 1.0, False, False)
        panel_msg = await send_player_panel(app, chat_id, caption, markup, cover_data)

        if panel_msg and chat_id in current_playing and current_playing[chat_id].get("run_id") == new_run_id:
            current_playing[chat_id]["panel_msg_id"] = panel_msg.id
        asyncio.create_task(update_panel_progress(chat_id, new_run_id))

@app.on_message(filters.regex(r"(?i)^(تکرار|loop)(?:\s+(.+))?$") & filters.group)
async def loop_toggle_cmd(client, message):
    if not await check_join_status(client, message): return

    chat_id = message.chat.id
    if chat_id in current_playing:
        group_info = groups_collection.find_one({"_id": chat_id})
        queue_list = group_info.get("queue", []) if group_info else []
        
        if len(queue_list) > 0:
             return await message.reply_text(" به دلیل وجود رسانه در صف، تکرار غیرفعال است.")

        text_parts = message.text.split()
        if len(text_parts) > 1:
            state = text_parts[1].lower()
            if state in ["on", "روشن", "فعال"]:
                current_playing[chat_id]['is_looping'] = True
                await message.reply_text("⌖ تکرار روشن شد !")
            elif state in ["off", "خاموش", "غیرفعال"]:
                current_playing[chat_id]['is_looping'] = False
                await message.reply_text("⌖ تکرار خاموش شد !")
            else:
                is_loop = not current_playing[chat_id].get('is_looping', False)
                current_playing[chat_id]['is_looping'] = is_loop
                msg = "⌖ تکرار روشن شد !" if is_loop else "⌖ تکرار خاموش شد !"
                await message.reply_text(msg)
        else:
            is_loop = not current_playing[chat_id].get('is_looping', False)
            current_playing[chat_id]['is_looping'] = is_loop
            msg = "⌖ تکرار روشن شد !" if is_loop else "⌖ تکرار خاموش شد !"
            await message.reply_text(msg)
        await update_interface(chat_id)
    else:
        await message.reply_text("⌖ در حال حاضر پخشی وجود ندارد !")

@app.on_message(filters.regex(r"(?i)^(pause|مکث)$") & filters.group)
async def pause_cmd(client, message):
    if not await check_join_status(client, message): return

    chat_id = message.chat.id
    if chat_id in current_playing:
        if current_playing[chat_id]['is_paused']:
            return await safe_reply_text(message, "⏸ پخش از قبل متوقف است!")
        try:
            await call_py.pause(chat_id)
            current_playing[chat_id]['is_paused'] = True
            d = current_playing[chat_id]
            elapsed = (time.time() - d['start_time']) * d.get('speed', 1.0) + d.get('offset', 0)
            d['offset'] = elapsed
            await safe_reply_text(message, "⌖ پخش متوقف شد !")
            await update_interface(chat_id)
        except Exception as e:
            await safe_reply_text(message, friendly_error(e, "مکث پخش"))
    else:
        await safe_reply_text(message, "⌖ در حال حاضر پخشی وجود ندارد !")

@app.on_message(filters.regex(r"(?i)^(resume|ادامه)$") & filters.group)
async def resume_cmd(client, message):
    if not await check_join_status(client, message): return

    chat_id = message.chat.id
    if chat_id in current_playing:
        if not current_playing[chat_id]['is_paused']:
            return await safe_reply_text(message, "▶️ پخش از قبل در حال اجراست!")
        try:
            await call_py.resume(chat_id)
            current_playing[chat_id]['is_paused'] = False
            current_playing[chat_id]['start_time'] = time.time()
            await safe_reply_text(message, "⌖ پخش ادامه یافت !")
            await update_interface(chat_id)
        except Exception as e:
            await safe_reply_text(message, friendly_error(e, "ادامه پخش"))
    else:
        await safe_reply_text(message, "⌖ در حال حاضر پخشی وجود ندارد !")

@app.on_message(filters.regex(r"(?i)^(stop|end|اتمام|توقف)$") & filters.group)
async def stop_cmd(client, message):
    if not await check_join_status(client, message): return

    chat_id = message.chat.id
    if chat_id in current_playing:
        try:
            await call_py.leave_call(chat_id)
        except Exception:
            pass
        
        msg_id = current_playing[chat_id].get('panel_msg_id')
        if msg_id:
            try:
                await app.delete_messages(chat_id, msg_id)
            except:
                pass

        path = current_playing[chat_id]['path']
        if os.path.exists(path):
            try:
                os.remove(path)
            except:
                pass
        
        groups_collection.update_one({"_id": chat_id}, {"$set": {"queue": []}})

        del current_playing[chat_id]
        await message.reply_text("⌖ پخش کلا متوقف شد و صف پاکسازی گردید !")
    else:
        await message.reply_text("⌖ در حال حاضر پخشی وجود ندارد !")

@app.on_message(filters.regex(r"(?i)^(mute|بیصدا|میوت)$") & filters.group)
async def mute_cmd(client, message):
    if not await check_join_status(client, message): return

    chat_id = message.chat.id
    if chat_id in current_playing:
        try:
            await call_py.mute(chat_id)
        except Exception as e:
            return await message.reply_text(friendly_error(e, "بیصدا کردن"))
        current_playing[chat_id]['is_muted'] = True
        await message.reply_text("⌖ ربات بیصدا شد !")
        await update_interface(chat_id)
    else:
        await message.reply_text("⌖ در حال حاضر پخشی وجود ندارد !")

@app.on_message(filters.regex(r"(?i)^(unmute|صدا|باصدا)$") & filters.group)
async def unmute_cmd(client, message):
    if not await check_join_status(client, message): return

    chat_id = message.chat.id
    if chat_id in current_playing:
        try:
            await call_py.unmute(chat_id)
        except Exception as e:
            return await message.reply_text(friendly_error(e, "باصدا کردن"))
        current_playing[chat_id]['is_muted'] = False
        await message.reply_text("⌖ ربات باصدا شد !")
        await update_interface(chat_id)
    else:
        await message.reply_text("⌖ در حال حاضر پخشی وجود ندارد !")

@app.on_message(filters.regex(r"(?i)^(افزایش صدا|کاهش صدا|vol|volume|صدا)\s+(\d+)$") & filters.group)
async def volume_cmd(client, message):
    if not await check_join_status(client, message): return

    chat_id = message.chat.id
    if chat_id in current_playing:
        try:
            vol = int(message.matches[0].group(2))
            if vol < 0: vol = 0
            if vol > 200: vol = 200
            await call_py.change_volume_call(chat_id, vol)
            current_playing[chat_id]['volume'] = vol
            await safe_reply_text(message, f"⌖ حجم صدا به {vol} تغییر یافت !")
            await update_interface(chat_id)
        except Exception as e:
            await safe_reply_text(message, friendly_error(e, "تغییر صدا"))
    else:
        await safe_reply_text(message, "⌖ در حال حاضر پخشی وجود ندارد !")

@app.on_message(filters.regex(r"(?i)^(شروع کال|start call)$") & filters.group)
async def start_call_cmd(client, message):
    if not await check_join_status(client, message): return

    chat_id = message.chat.id
    ok, err_text, show_btn = await ensure_helper_ready(client, chat_id, auto_join=True)
    if not ok:
        markup = InlineKeyboardMarkup([[InlineKeyboardButton("افزودن هلپر", callback_data="add_helper")]]) if show_btn else None
        return await safe_reply_text(message, err_text, reply_markup=markup)

    silence_path = os.path.join(ASSETS_DIR, "silence.mp3")
    if not os.path.exists(silence_path):
        os.makedirs(ASSETS_DIR, exist_ok=True)
        proc = await asyncio.create_subprocess_exec(
            "ffmpeg", "-y", "-loglevel", "error", "-f", "lavfi",
            "-i", "anullsrc=r=48000:cl=stereo", "-t", "1", "-q:a", "9",
            "-acodec", "libmp3lame", silence_path,
        )
        await proc.wait()
    token = time.time()
    _call_tokens[chat_id] = token
    try:
        stream = types.MediaStream(
            media_path=silence_path,
            audio_parameters=types.AudioQuality.LOW
        )
        await play_with_retry(chat_id, stream)
        await safe_reply_text(message, "⌖ ربات به کال پیوست ! (انتظار ۱ دقیقه)")
        await asyncio.sleep(60)
        
        if _call_tokens.get(chat_id) == token and chat_id not in current_playing:
            try:
                await call_py.leave_call(chat_id)
                await safe_reply_text(message, "⌖ به دلیل عدم پخش رسانه، از کال خارج شدم.")
            except Exception:
                pass
    except Exception as e:
        await safe_reply_text(message, friendly_error(e, "ورود به ویس‌چت"))

@app.on_message(filters.regex(r"(?i)^(بستن کال|close call)$") & filters.group)
async def close_call_cmd(client, message):
    if not await check_join_status(client, message): return

    chat_id = message.chat.id
    _call_tokens.pop(chat_id, None)
    had_playback = False
    left_ok = False
    async with chat_locks[chat_id]:
        had_playback = chat_id in current_playing
        try:
            await call_py.leave_call(chat_id)
            left_ok = True
        except Exception:
            pass
        if chat_id in current_playing:
            path = current_playing[chat_id].get("path")
            if path and os.path.exists(path):
                try: os.remove(path)
                except Exception: pass

            msg_id = current_playing[chat_id].get("panel_msg_id")
            if msg_id:
                try: await app.delete_messages(chat_id, msg_id)
                except Exception: pass

            del current_playing[chat_id]

        groups_collection.update_one({"_id": chat_id}, {"$set": {"queue": []}})

    ok, err_text, show_btn = await ensure_helper_ready(client, chat_id, auto_join=True)
    if not ok:
        markup = InlineKeyboardMarkup([[InlineKeyboardButton("افزودن هلپر", callback_data="add_helper")]]) if show_btn else None
        return await safe_reply_text(message, err_text, reply_markup=markup)

    try:
        closed, info_msg = await close_telegram_group_call(chat_id)
        if closed:
            await safe_reply_text(message, "⌖ ویس‌چت گروه بسته شد و صف پاکسازی گردید !")
        elif info_msg:
            await safe_reply_text(message, info_msg)
        elif had_playback or left_ok:
            await safe_reply_text(message, "⌖ تماس بسته شد و صف پاکسازی گردید !")
        else:
            await safe_reply_text(message, "📮 ویس‌چت فعالی در گروه باز نیست؛ صف پاکسازی شد.")
    except Exception as e:
        err_str = str(e).lower()
        if "groupcall_forbidden" in err_str or "chat_admin_required" in err_str or "right_forbidden" in err_str:
            await safe_reply_text(
                message,
                "🔐 ربات از پخش خارج شد ولی هلپر دسترسی مدیریت ویس‌چت برای بستن کال در گروه را ندارد؛ لطفاً ربات را فول‌ادمین کرده یا دسترسی «مدیریت ویس‌چت» را به هلپر بدهید.",
            )
        else:
            await safe_reply_text(message, friendly_error(e, "بستن ویس‌چت"))

@app.on_callback_query(filters.regex(r"^close_(-?\d+)$"))
async def close_callback(client, callback_query: CallbackQuery):
    try:
        from bot.handlers import owner as Owner
        chat_id = int(callback_query.matches[0].group(1))
        uid = callback_query.from_user.id if callback_query.from_user else 0
        allowed = Owner.is_sudo(uid)
        if not allowed and chat_id in current_playing and current_playing[chat_id].get("requester_id") == uid:
            allowed = True
        if not allowed:
            group_info = groups_collection.find_one({"_id": chat_id})
            if group_info and (uid in group_info.get("player_admins", []) or uid in group_info.get("player_vices", [])):
                allowed = True
        if not allowed:
            return await callback_query.answer("⛔ شما دسترسی ندارید.", show_alert=True)
        try:
            await callback_query.message.delete()
        except Exception:
            pass
    except Exception:
        pass

@app.on_message(filters.regex(r"(?i)^(ping|پینگ|آنلاینی|spector|Online)$") & filters.group)
async def ping_cmd(client, message):
    if not await check_join_status(client, message): return

    start_t = time.time()
    msg = await message.reply_text("◂ پلیر هم اکنون آنلاین میباشد!")
    end_t = time.time()
    
    await asyncio.sleep(3)
    
    me = client.me or await client.get_me()
    
    resp_ms = (end_t - start_t) * 1000
    
    msg_date = message.date.timestamp()
    recv_ms = (start_t - msg_date) * 1000
    if recv_ms < 0: recv_ms = 0
    
    proc_ms = resp_ms / 3.5 
    
    result_text = f"""
◻️ {me.mention("پلیر هم اکنون آنلاین می باشد .")}  
    ━ ━・┅┅── ؛ ──┅┅・━  ━
  💭 پردازش : {proc_ms:.2f} ms
    💭 ارسال : {resp_ms:.2f} ms
      💭 دریافت : {recv_ms:.2f} ms
"""
    await safe_edit_text(msg, result_text)

@app.on_message(filters.regex(r"(?i)^(id|آیدی|ایدی)$") & filters.group)
async def id_cmd(client, message):
    if not await check_join_status(client, message): return
    chat_id = message.chat.id
    group_data = groups_collection.find_one({"_id": chat_id})
    if not group_data: return

    target = message.from_user
    if message.reply_to_message:
        target = message.reply_to_message.from_user
    if not target:
        return await message.reply_text("❌ مشخصات کاربر قابل دریافت نیست.")

    rank = "کاربر عادی"
    
    if target.id == SUDO_ID:
        rank = "نویسنده ربات"
    else:
        owners_data = settings_collection.find_one({"_id": "owners"})
        if owners_data and target.id in owners_data.get("owner_ids", []):
            rank = "مالک ربات"
        else:
            sudoers_data = settings_collection.find_one({"_id": "sudoers"})
            if sudoers_data and target.id in sudoers_data.get("sudo_ids", []):
                rank = "سودو"
            else:
                vices_data = settings_collection.find_one({"_id": "vices"})
                if vices_data and target.id in vices_data.get("vice_ids", []):
                    rank = "معاون ربات"
                else:
                    try:
                        member = await client.get_chat_member(chat_id, target.id)
                        if member.status == ChatMemberStatus.OWNER:
                            rank = "مالک گروه"
                        elif member.status == ChatMemberStatus.ADMINISTRATOR:
                            rank = "مدیر"
                    except:
                        pass
    
    name = target.first_name
    username = f"@{target.username}" if target.username else "ندارد"
    dc_id = target.dc_id if target.dc_id else "نامشخص"
    user_id = target.id
    
    voice_stats = group_data.get("voice_stats", {})
    user_voice_stats = {k: v for k, v in voice_stats.items() if k != "global_total" and isinstance(v, (int, float))}
    user_seconds = user_voice_stats.get(str(user_id), 0)
    
    if target.username and HELPER_USERNAME and target.username.lower().replace("@", "") == HELPER_USERNAME.lower().replace("@", ""):
        user_seconds = 0

    readable_voice_time = get_readable_time(user_seconds)
    
    total_seconds = sum(user_voice_stats.values())
    percentage = 0
    if total_seconds > 0:
        percentage = (user_seconds / total_seconds) * 100
        
    sorted_users = sorted(user_voice_stats.items(), key=lambda item: item[1], reverse=True)
    user_rank = "-"
    
    if not (target.username and HELPER_USERNAME and target.username.lower().replace("@", "") == HELPER_USERNAME.lower().replace("@", "")):
        for idx, (uid, _) in enumerate(sorted_users):
            if str(uid) == str(user_id):
                user_rank = str(idx + 1)
                break

    caption = f"""
• نام : {target.mention(name)}
• یوزرنیم : {username}
• کد دیتاسنتر : {dc_id}
• آیدی عددی : `{user_id}`
• مقام کاربر : {rank}
─┅━✦━┅─
◂ زمان حضور در ویسکال : {readable_voice_time}
◂ درصد حضور در ویسکال : {percentage:.1f} %
◂ رتبه حضور در ویسکال : {user_rank}
"""
    photos = []
    try:
        async for p in client.get_chat_photos(target.id, limit=1):
            photos.append(p)
    except Exception:
        pass

    photo_id = None
    if photos:
        photo_id = (
            getattr(photos[0], "big_file_id", None)
            or getattr(photos[0], "small_file_id", None)
            or getattr(photos[0], "file_id", None)
        )

    if photo_id:
        try:
            await message.reply_photo(photo_id, caption=caption)
        except Exception:
            await message.reply_text(caption)
    else:
        await message.reply_text(caption)

@app.on_message(filters.regex(r"(?i)^(جلو|عقب|seek)\s+(\d+)$") & filters.group)
async def seek_cmd(client, message):
    if not await check_join_status(client, message): return

    chat_id = message.chat.id
    if chat_id in current_playing:
        try:
            seconds = int(message.matches[0].group(2))
            direction = message.matches[0].group(1).lower()
            d = current_playing[chat_id]
            if d.get('is_paused', False):
                current_pos = d.get('offset', 0)
            else:
                current_pos = (time.time() - d['start_time']) * d.get('speed', 1.0) + d.get('offset', 0)
            if direction in ["جلو"]:
                new_pos = current_pos + seconds
            elif direction in ["عقب"]:
                new_pos = current_pos - seconds
            else:
                new_pos = seconds 
            if new_pos < 0: new_pos = 0
            if d['duration'] > 0 and new_pos > d['duration']:
                new_pos = max(0, d['duration'] - 1)
            path = d['path']
            has_video = d.get('has_video', False)
            ffmpeg_params = f"-ss {new_pos}"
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
            current_playing[chat_id]['offset'] = new_pos
            current_playing[chat_id]['is_paused'] = False
            await safe_reply_text(message, f"⌖ رسانه به زمان {int(new_pos)} منتقل شد !")
            await update_interface(chat_id)
        except Exception as e:
            await safe_reply_text(message, friendly_error(e, "جابه‌جایی زمان"))
    else:
        await safe_reply_text(message, "⌖ در حال حاضر پخشی وجود ندارد !")

@app.on_message(filters.regex(r"(?i)^(افزودن هلپر|add helper)$") & filters.group)
async def add_helper_cmd_text(client, message):
    if not await check_join_status(client, message): return

    chat_id = message.chat.id
    
    try:
        member = await client.get_chat_member(chat_id, message.from_user.id)
        if member.status not in [ChatMemberStatus.OWNER, ChatMemberStatus.ADMINISTRATOR]:
            await message.reply_text(" شما دسترسی ادمین ندارید.")
            return
    except:
        return

    try:
        helper_user = await resolve_helper_user(client)
    except Exception:
        await message.reply_text(" اکانت هلپر یافت نشد.")
        return

    try:
        helper_member = await client.get_chat_member(chat_id, helper_user.id)
        
        if helper_member.status == ChatMemberStatus.BANNED:
            try:
                await client.unban_chat_member(chat_id, helper_user.id)
                await asyncio.sleep(1)
            except Exception:
                await message.reply_text("ربات توسط مدیر دیگری بن شده است !")
                return

        elif helper_member.status not in [ChatMemberStatus.LEFT, ChatMemberStatus.BANNED]:
            await message.reply_text(" **ربات هلپر در گروه موجود است!**")
            if helper_member.status != ChatMemberStatus.ADMINISTRATOR:
                try:
                    await client.promote_chat_member(
                        chat_id,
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
                except:
                    pass
            return
    except UserNotParticipant:
        pass
    except Exception as e:
        await message.reply_text(friendly_error(e, "بررسی وضعیت هلپر"))
        return

    status_msg = await message.reply_text(" در حال بررسی و افزودن هلپر ...")

    try:
        me = await client.get_chat_member(chat_id, "me")
        if not (me.status == ChatMemberStatus.ADMINISTRATOR and me.privileges and me.privileges.can_promote_members and me.privileges.can_invite_users):
            await status_msg.edit_text("❌ ربات برای انجام این کار باید **فول ادمین** باشد (دسترسی افزودن و ارتقای اعضا).")
            return
        
        invite_link = None
        try:
            invite_link = await client.export_chat_invite_link(chat_id)
            await assistant.join_chat(invite_link)
            await asyncio.sleep(1)
        except UserAlreadyParticipant:
            pass
        except Exception:
            try:
                await client.unban_chat_member(chat_id, helper_user.id)
                await asyncio.sleep(1)
                if not invite_link:
                    invite_link = await client.export_chat_invite_link(chat_id)
                await assistant.join_chat(invite_link)
            except:
                await status_msg.edit_text("ربات توسط مدیر دیگری بن شده است !")
                return

        await client.promote_chat_member(
            chat_id,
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
        await status_msg.edit_text(" **هلپر با موفقیت وارد شد و ادمین گردید.**")

    except RPCError as rpc_err:
        if "RIGHT_FORBIDDEN" in str(rpc_err) or "not enough rights" in str(rpc_err):
            await status_msg.edit_text("🔐 ربات دسترسی کافی ندارد؛ لطفاً ربات را فول‌ادمین کنید.")
        else:
            await status_msg.edit_text(friendly_error(rpc_err, "ارتقای هلپر"))
    except Exception as e:
        await status_msg.edit_text(friendly_error(e, "افزودن هلپر"))
