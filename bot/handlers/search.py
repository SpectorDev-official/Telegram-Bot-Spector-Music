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
import glob
import io
import os
import re
import time
import uuid
import aiohttp
import yt_dlp
from pyrogram import filters
from pyrogram.enums import ChatMemberStatus
from pyrogram.types import InlineKeyboardMarkup, InlineKeyboardButton, InputMediaPhoto
from pytgcalls import types
from bot.shared import (
    app,
    call_py,
    current_playing,
    settings_collection,
    groups_collection,
    chat_locks,
    ensure_helper_ready,
    friendly_error,
    safe_edit_text,
    play_with_retry,
    send_player_panel,
    ASSETS_DIR,
    DOWNLOADS_DIR,
    logger,
)
from bot.config import SUDO_ID

yt_search_cache = {}
moozik_search_cache = {}
musicdel_search_cache = {}
selection_cache = {}

FALLBACK_THUMB = os.path.join(ASSETS_DIR, "cover_fallback.png")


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

    from pyrogram.errors import UserNotParticipant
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
        buttons = [[InlineKeyboardButton(f"عضویت در {ch.get('title', 'کانال')}", url=ch["link"])] for ch in not_joined_channels]
        try:
            await message.reply_text(
                "◕  **مدیر گرامی، برای استفاده از ربات ابتدا باید در کانال‌های زیر عضو شوید:**",
                reply_markup=InlineKeyboardMarkup(buttons),
            )
        except Exception:
            pass
        return False

    return True


async def get_media_duration(file_path):
    try:
        process = await asyncio.create_subprocess_exec(
            "ffprobe",
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=noprint_wrappers=1:nokey=1",
            str(file_path),
            stdout=asyncio.subprocess.PIPE,
            stderr=asyncio.subprocess.PIPE,
        )
        out, _ = await process.communicate()
        return float(out.decode().strip())
    except Exception:
        return 0


async def download_image(url):
    if not url or not str(url).startswith(("http://", "https://")):
        return None
    try:
        timeout = aiohttp.ClientTimeout(total=15)
        async with aiohttp.ClientSession(timeout=timeout) as session:
            async with session.get(url) as resp:
                if resp.status == 200:
                    data = await resp.read()
                    if data:
                        return io.BytesIO(data)
    except Exception:
        pass
    return None


def _ytdlp_search_sync(prefix_query):
    opts = {
        "quiet": True,
        "no_warnings": True,
        "extract_flat": "in_playlist",
        "socket_timeout": 10,
        "skip_download": True,
    }
    with yt_dlp.YoutubeDL(opts) as ydl:
        info = ydl.extract_info(prefix_query, download=False)
    entries = info.get("entries") or []
    results = []
    for entry in entries:
        if not entry:
            continue
        url = entry.get("url") or entry.get("webpage_url") or ""
        vid = entry.get("id") or ""
        if prefix_query.startswith("ytsearch"):
            if "/channel/" in url or "/@" in url or "/playlist" in url:
                continue
            if not url.startswith("http") and vid:
                url = f"https://www.youtube.com/watch?v={vid}"
            if "watch?v=" not in url and "youtu.be/" not in url:
                continue
        thumb = entry.get("thumbnail")
        if not thumb and entry.get("thumbnails"):
            thumb = entry["thumbnails"][-1].get("url")
        if not thumb and prefix_query.startswith("ytsearch") and vid:
            thumb = f"https://i.ytimg.com/vi/{vid}/hqdefault.jpg"
        results.append({
            "title": entry.get("title") or "بدون عنوان",
            "artist": entry.get("uploader") or entry.get("channel") or "نامشخص",
            "url": url,
            "image": thumb,
            "duration": int(entry.get("duration") or 0),
        })
    return results


def _ytdlp_download_sync(media_url, out_base, video_mode=False):
    if video_mode:
        fmt = (
            "bestvideo[height<=720][vcodec^=avc]+bestaudio[ext=m4a]/"
            "bestvideo[height<=720][ext=mp4]+bestaudio[ext=m4a]/"
            "bestvideo[height<=720]+bestaudio/"
            "best[height<=720]/"
            "bv*+ba/b"
        )
    else:
        fmt = "bestaudio/best"
    opts = {
        "quiet": True,
        "no_warnings": True,
        "format": fmt,
        "outtmpl": f"{out_base}.%(ext)s",
        "socket_timeout": 20,
        "noplaylist": True,
    }
    if video_mode:
        opts["merge_output_format"] = "mp4"
    with yt_dlp.YoutubeDL(opts) as ydl:
        info = ydl.extract_info(media_url, download=True)
        if "entries" in info and info["entries"]:
            info = info["entries"][0]
        req_dls = info.get("requested_downloads") or []
        fp = (req_dls[0].get("filepath") if req_dls else None) or ydl.prepare_filename(info)
        if not os.path.exists(fp):
            mp4_candidate = f"{out_base}.mp4"
            if os.path.exists(mp4_candidate):
                fp = mp4_candidate
            else:
                candidates = [c for c in glob.glob(f"{out_base}.*") if not c.endswith((".part", ".ytdl"))]
                if candidates:
                    fp = candidates[0]
        return fp, info


async def _prepare_search_photo(image_url):
    photo = await download_image(image_url)
    if photo:
        return photo
    if os.path.exists(FALLBACK_THUMB):
        return FALLBACK_THUMB
    return image_url


@app.on_message(filters.regex(r"^(?:پخش|play)\s+(.+)$", flags=re.IGNORECASE) & filters.group)
async def unified_play_handler(client, message):
    if not message.from_user:
        return
    if not await check_join_status(client, message):
        return

    chat_id = message.chat.id
    group_data = groups_collection.find_one({"_id": chat_id})
    if not group_data:
        return

    ok, err_text, show_btn = await ensure_helper_ready(client, chat_id, auto_join=True)
    if not ok:
        markup = InlineKeyboardMarkup([[InlineKeyboardButton("افزودن هلپر", callback_data="add_helper")]]) if show_btn else None
        return await message.reply_text(err_text, reply_markup=markup)

    query_text = (message.matches[0].group(1) or "").strip()
    if not query_text:
        return await message.reply_text("❌ لطفاً نام آهنگ یا لینک معتبر وارد کنید.")

    req_id = str(uuid.uuid4())[:8]
    selection_cache[req_id] = {
        "query": query_text,
        "user_id": message.from_user.id,
        "created_at": time.time(),
    }
    cutoff = time.time() - 1800
    for store in (selection_cache, yt_search_cache, moozik_search_cache, musicdel_search_cache):
        for k in [key for key, v in list(store.items()) if v.get("created_at", time.time()) < cutoff]:
            store.pop(k, None)

    if re.match(r"^https?://", query_text, re.IGNORECASE):
        buttons = InlineKeyboardMarkup([
            [
                InlineKeyboardButton("• پخش موزیک از لینک", callback_data=f"direct_play|audio|{req_id}"),
                InlineKeyboardButton("• پخش ویدیو از لینک", callback_data=f"direct_play|video|{req_id}"),
            ],
            [InlineKeyboardButton("• بستن", callback_data=f"dis_selection|{req_id}")],
        ])
        return await message.reply_text(
            text="🔗 لینک ارسال شد.\n👇 فرمت پخش را انتخاب کنید:",
            reply_markup=buttons,
        )

    await message.reply_text(
        text=f"🔎 جستجو برای: **{query_text}**\n👇 از کدام پلتفرم سرچ کنم؟",
        reply_markup=InlineKeyboardMarkup([
            [
                InlineKeyboardButton("• یوتیوب", callback_data=f"select_source|yt|{req_id}"),
                InlineKeyboardButton("• ملودی (ساندکلود)", callback_data=f"select_source|mz|{req_id}"),
            ],
            [
                InlineKeyboardButton("• جستجوی سریع موزیک", callback_data=f"select_source|md|{req_id}"),
            ],
            [InlineKeyboardButton("• بستن", callback_data=f"dis_selection|{req_id}")],
        ]),
    )


@app.on_callback_query(filters.regex(r"^dis_selection\|(.*)"))
async def dis_selection_callback(client, callback_query):
    req_id = callback_query.data.split("|")[1]
    if req_id in selection_cache:
        if callback_query.from_user.id != selection_cache[req_id]["user_id"]:
            return await callback_query.answer("شما دسترسی ندارید", show_alert=True)
        del selection_cache[req_id]
    try:
        await callback_query.message.edit_text(f"منو توسط {callback_query.from_user.mention} بسته شد.")
        await callback_query.answer()
    except Exception:
        pass


@app.on_callback_query(filters.regex(r"^direct_play\|(audio|video)\|(.*)"))
async def direct_link_play_callback(client, callback_query):
    mode, req_id = callback_query.data.split("|")[1], callback_query.data.split("|")[2]
    if req_id not in selection_cache:
        return await callback_query.answer("❌ درخواست منقضی شده است.", show_alert=True)
    req_data = selection_cache[req_id]
    if callback_query.from_user.id != req_data["user_id"]:
        return await callback_query.answer("⛔ شما دسترسی ندارید!", show_alert=True)
    selection_cache.pop(req_id, None)
    await _execute_external_play(
        client,
        callback_query,
        media_url=req_data["query"],
        title="رسانه لینک مستقیم",
        file_base=os.path.join(DOWNLOADS_DIR, f"direct_{req_id}"),
        has_video=(mode == "video"),
        source_tag="DirectLink",
        meta_label="منبع",
        meta_value="لینک مستقیم",
        downloading_text="📥 **در حال دریافت رسانه از لینک ...**",
    )


@app.on_callback_query(filters.regex(r"^select_source\|(yt|mz|md)\|(.*)"))
async def source_selection_callback(client, callback_query):
    source, req_id = callback_query.data.split("|")[1], callback_query.data.split("|")[2]
    if req_id not in selection_cache:
        return await callback_query.answer("❌ درخواست منقضی شده است.", show_alert=True)

    req_data = selection_cache[req_id]
    if callback_query.from_user.id != req_data["user_id"]:
        return await callback_query.answer("شما دسترسی ندارید", show_alert=True)

    settings = settings_collection.find_one({"_id": "module_settings"}) or {}
    if not settings.get(source, True):
        return await callback_query.answer("• متاسفانه این بخش توسط مالک ربات موقت غیرفعال شده است!", show_alert=True)

    query_text = req_data["query"]
    del selection_cache[req_id]

    platform_map = {"yt": "یوتیوب", "mz": "ساندکلود (ملودی)", "md": "جستجوی سریع موزیک"}
    try:
        await callback_query.answer()
    except Exception:
        pass
    await safe_edit_text(callback_query.message, f"🔍 در حال جستجو در {platform_map[source]} ...")

    search_id = str(uuid.uuid4())[:8]
    try:
        if source == "yt":
            results = await asyncio.to_thread(_ytdlp_search_sync, f"ytsearch8:{query_text}")
            store, prefix, caption_tpl = yt_search_cache, "yt", "🔎 **نتیجه جستجو (یوتیوب):**\n\n🏷 {title}"
        elif source == "mz":
            results = await asyncio.to_thread(_ytdlp_search_sync, f"scsearch8:{query_text}")
            store, prefix, caption_tpl = moozik_search_cache, "mz", "🔎 **نتیجه جستجو (ملودی):**\n\n🏷 **عنوان:** {title}\n🎤 **آپلودکننده:** {artist}"
        else:
            results = await asyncio.to_thread(_ytdlp_search_sync, f"scsearch8:{query_text} audio")
            if not results:
                results = await asyncio.to_thread(_ytdlp_search_sync, f"ytsearch8:{query_text} official audio")
            store, prefix, caption_tpl = musicdel_search_cache, "md", "🔎 **نتیجه جستجو (موزیک):**\n\n🏷 **عنوان:** {title}\n🎤 **خواننده/کانال:** {artist}"

        if not results:
            return await callback_query.message.edit_text("❌ نتیجه‌ای برای این جستجو یافت نشد.")

        store[search_id] = {
            "results": results,
            "index": 0,
            "requester": callback_query.from_user.id,
            "created_at": time.time(),
        }
        first = results[0]
        caption = caption_tpl.format(title=first["title"], artist=first["artist"])
        buttons = _build_search_buttons(prefix, search_id)
        photo = await _prepare_search_photo(first.get("image"))

        await callback_query.message.delete()
        if photo:
            try:
                await client.send_photo(chat_id=callback_query.message.chat.id, photo=photo, caption=caption, reply_markup=buttons)
                return
            except Exception:
                pass
        await client.send_message(chat_id=callback_query.message.chat.id, text=caption, reply_markup=buttons)
    except Exception as e:
        logger.error("Search failed (%s): %r", source, e, exc_info=True)
        try:
            await callback_query.message.edit_text(friendly_error(e, "جستجو"))
        except Exception:
            pass


def _build_search_buttons(prefix, search_id):
    if prefix == "yt":
        play_row = [
            InlineKeyboardButton("• پخش موزیک", callback_data=f"yt_play|audio|{search_id}"),
            InlineKeyboardButton("• پخش ویدیو", callback_data=f"yt_play|video|{search_id}"),
        ]
    else:
        play_row = [InlineKeyboardButton("• 🎵 پخش موزیک", callback_data=f"{prefix}_play|{search_id}")]
    return InlineKeyboardMarkup([
        play_row,
        [
            InlineKeyboardButton("◁", callback_data=f"{prefix}_nav|prev|{search_id}"),
            InlineKeyboardButton("• بستن", callback_data=f"{prefix}_close|{search_id}"),
            InlineKeyboardButton("▷", callback_data=f"{prefix}_nav|next|{search_id}"),
        ],
    ])


async def _handle_nav(callback_query, store, prefix, caption_tpl):
    try:
        _, action, search_id = callback_query.data.split("|", 2)
        if search_id not in store:
            return await callback_query.answer("❌ زمان جستجو تمام شده است.", show_alert=True)
        cache = store[search_id]
        if callback_query.from_user.id != cache["requester"]:
            return await callback_query.answer("شما دسترسی به پنل ندارید", show_alert=True)
        results = cache["results"]
        idx = cache["index"]
        new_idx = (idx + 1) % len(results) if action == "next" else (idx - 1) % len(results)
        cache["index"] = new_idx
        item = results[new_idx]
        caption = caption_tpl.format(title=item["title"], artist=item["artist"])
        buttons = _build_search_buttons(prefix, search_id)
        photo = await _prepare_search_photo(item.get("image"))
        if callback_query.message.photo and photo:
            try:
                await callback_query.message.edit_media(media=InputMediaPhoto(media=photo, caption=caption), reply_markup=buttons)
                await callback_query.answer()
                return
            except Exception:
                pass
        await callback_query.message.edit_caption(caption=caption, reply_markup=buttons) if callback_query.message.photo else await callback_query.message.edit_text(text=caption, reply_markup=buttons)
        await callback_query.answer()
    except Exception:
        try:
            await callback_query.answer()
        except Exception:
            pass


async def _handle_close(client, callback_query, store):
    search_id = callback_query.data.split("|")[1]
    if search_id in store:
        if callback_query.from_user.id != store[search_id]["requester"]:
            return await callback_query.answer("شما دسترسی به پنل ندارید", show_alert=True)
        del store[search_id]
    chat_id = callback_query.message.chat.id
    try:
        await callback_query.message.delete()
    except Exception:
        pass
    await client.send_message(chat_id, f"منو توسط {callback_query.from_user.mention} بسته شد.")


@app.on_callback_query(filters.regex(r"^yt_nav\|(next|prev)\|(.*)"))
async def youtube_nav_callback(client, callback_query):
    await _handle_nav(callback_query, yt_search_cache, "yt", "🔎 **نتیجه جستجو (یوتیوب):**\n\n🏷 {title}")


@app.on_callback_query(filters.regex(r"^mz_nav\|(next|prev)\|(.*)"))
async def moozik_nav_callback(client, callback_query):
    await _handle_nav(callback_query, moozik_search_cache, "mz", "🔎 **نتیجه جستجو (ملودی):**\n\n🏷 **عنوان:** {title}\n🎤 **آپلودکننده:** {artist}")


@app.on_callback_query(filters.regex(r"^md_nav\|(next|prev)\|(.*)"))
async def musicdel_nav_callback(client, callback_query):
    await _handle_nav(callback_query, musicdel_search_cache, "md", "🔎 **نتیجه جستجو (موزیک):**\n\n🏷 **عنوان:** {title}\n🎤 **خواننده/کانال:** {artist}")


@app.on_callback_query(filters.regex(r"^yt_close\|(.*)"))
async def yt_close_callback(client, callback_query):
    await _handle_close(client, callback_query, yt_search_cache)


@app.on_callback_query(filters.regex(r"^mz_close\|(.*)"))
async def moozik_close_callback(client, callback_query):
    await _handle_close(client, callback_query, moozik_search_cache)


@app.on_callback_query(filters.regex(r"^md_close\|(.*)"))
async def musicdel_close_callback(client, callback_query):
    await _handle_close(client, callback_query, musicdel_search_cache)


async def _execute_external_play(
    client,
    callback_query,
    *,
    media_url,
    title,
    file_base,
    has_video,
    source_tag,
    meta_label,
    meta_value,
    downloading_text,
):
    from bot.core.player import get_custom_player_markup, update_panel_progress
    from bot.handlers import controls as extras

    chat_id = callback_query.message.chat.id
    ok, err_text, show_btn = await ensure_helper_ready(client, chat_id, auto_join=True)
    if not ok:
        try:
            await callback_query.answer()
        except Exception:
            pass
        try:
            await callback_query.message.delete()
        except Exception:
            pass
        markup = InlineKeyboardMarkup([[InlineKeyboardButton("افزودن هلپر", callback_data="add_helper")]]) if show_btn else None
        return await client.send_message(chat_id, err_text, reply_markup=markup)

    file_path = None
    async with chat_locks[chat_id]:
        if chat_id in current_playing:
            group_data = groups_collection.find_one({"_id": chat_id})
            queue_mode = group_data.get("queue_mode", False) if group_data else False
            if not queue_mode:
                return await callback_query.answer("رسانه ی دیگری درحال پخش میباشد .", show_alert=True)

        try:
            await callback_query.answer()
        except Exception:
            pass
        try:
            await callback_query.message.delete()
        except Exception:
            pass
        msg = await client.send_message(chat_id, downloading_text)

        os.makedirs(DOWNLOADS_DIR, exist_ok=True)
        try:
            file_path, info = await asyncio.to_thread(_ytdlp_download_sync, media_url, file_base, has_video)
            if not file_path or not os.path.exists(file_path):
                return await msg.edit_text("❌ دریافت فایل از سرور ناموفق بود.")

            if title == "رسانه لینک مستقیم" and info.get("title"):
                title = info["title"]
            duration = float(info.get("duration") or 0)
            if duration <= 0:
                duration = await get_media_duration(file_path)

            if chat_id in current_playing:
                group_data = groups_collection.find_one({"_id": chat_id})
                queue_mode = group_data.get("queue_mode", False) if group_data else False
                if not queue_mode:
                    if os.path.exists(file_path):
                        try: os.remove(file_path)
                        except Exception: pass
                    return await msg.edit_text("رسانه ی دیگری درحال پخش میباشد .")

                queue_item = {
                    "path": file_path,
                    "title": title,
                    "duration": duration,
                    "size_str": source_tag,
                    "requester_id": callback_query.from_user.id,
                    "requester_name": callback_query.from_user.mention,
                    "has_video": has_video,
                    "type": source_tag,
                    "download_url": media_url,
                }
                groups_collection.update_one(
                    {"_id": chat_id},
                    {"$push": {"queue": queue_item}},
                    upsert=True,
                )
                updated_group = groups_collection.find_one({"_id": chat_id})
                current_queue = updated_group.get("queue", []) if updated_group else []
                queue_text = " , ".join(str(q.get("title") or "فایل مدیا") for q in current_queue)
                await msg.edit_text(
                    f"◕ فعلا ربات درحال پخش می باشد !\n\n"
                    f"◄ درخواست پخش شما در لیست انتظار ثبت شد و بعد از به اتمام رسیدن پخش فعلی پخش میشود !\n\n"
                    f"صف {{ {queue_text} }}"
                )
                await extras.update_interface(chat_id, force=True)
                return

            await safe_edit_text(msg, "🔄 **آماده‌سازی پخش ...**")
            stream = types.MediaStream(
                media_path=file_path,
                audio_parameters=types.AudioQuality.MEDIUM,
                video_parameters=types.VideoQuality.SD_480p,
                audio_flags=types.MediaStream.Flags.REQUIRED,
                video_flags=types.MediaStream.Flags.AUTO_DETECT if has_video else types.MediaStream.Flags.IGNORE,
            )

            try:
                await play_with_retry(chat_id, stream)
            except Exception as e:
                if file_path and os.path.exists(file_path):
                    try: os.remove(file_path)
                    except Exception: pass
                user_msg = friendly_error(e, "پخش رسانه")
                if any(k in str(e).lower() for k in ("channel_invalid", "channel_private", "chat_admin_required", "banned", "usernotparticipant")):
                    try: await msg.delete()
                    except Exception: pass
                    return await client.send_message(
                        chat_id,
                        user_msg,
                        reply_markup=InlineKeyboardMarkup([[InlineKeyboardButton("افزودن هلپر", callback_data="add_helper")]]),
                    )
                if not await safe_edit_text(msg, user_msg):
                    try: await client.send_message(chat_id, user_msg)
                    except Exception: pass
                return

            run_id = time.time()
            current_playing[chat_id] = {
                "path": file_path,
                "title": title,
                "duration": duration,
                "size_str": source_tag,
                "start_time": time.time(),
                "offset": 0,
                "panel_msg_id": None,
                "is_muted": False,
                "is_paused": False,
                "volume": 100,
                "speed": 1.0,
                "is_looping": False,
                "requester_id": callback_query.from_user.id,
                "run_id": run_id,
                "has_video": has_video,
                "download_url": media_url,
                "suppress_end_until": time.time() + 2.0,
            }

            cover_data = settings_collection.find_one({"_id": "global_cover"})
            caption = f"""
【🎵】 **موزیک در حال پخش میباشد** 【🎵】
【①】 **عنوان:** {title}
【②】 **{meta_label}:** {meta_value}
【③】 **درخواست:** {callback_query.from_user.mention}
"""
            markup = get_custom_player_markup(chat_id, duration, 0, False, 100, 1.0, False, False)
            panel_msg = await send_player_panel(client, chat_id, caption, markup, cover_data)

            if panel_msg and chat_id in current_playing and current_playing[chat_id].get("run_id") == run_id:
                current_playing[chat_id]["panel_msg_id"] = panel_msg.id

            try:
                await msg.delete()
            except Exception:
                pass

            asyncio.create_task(update_panel_progress(chat_id, run_id))
        except Exception as e:
            if file_path and os.path.exists(file_path):
                try: os.remove(file_path)
                except Exception: pass
            try:
                await msg.edit_text(friendly_error(e, "دریافت و پخش"))
            except Exception:
                pass


@app.on_callback_query(filters.regex(r"^yt_play\|(audio|video)\|(.*)"))
async def youtube_play_callback(client, callback_query):
    mode, search_id = callback_query.data.split("|")[1], callback_query.data.split("|")[2]
    if search_id not in yt_search_cache:
        return await callback_query.answer("❌ منقضی شده.", show_alert=True)
    cache = yt_search_cache[search_id]
    if callback_query.from_user.id != cache["requester"]:
        return await callback_query.answer("⛔ شما دسترسی ندارید! فقط درخواست کننده میتواند انتخاب کند.", show_alert=True)
    yt_search_cache.pop(search_id, None)
    item = cache["results"][cache["index"]]
    await _execute_external_play(
        client,
        callback_query,
        media_url=item["url"],
        title=item["title"],
        file_base=os.path.join(DOWNLOADS_DIR, f"yt_{search_id}_{cache['index']}"),
        has_video=(mode == "video"),
        source_tag="YouTube",
        meta_label="پلتفرم",
        meta_value="یوتیوب",
        downloading_text="📥 **در حال دریافت فایل از یوتیوب ...**",
    )


@app.on_callback_query(filters.regex(r"^mz_play\|(.*)"))
async def moozik_play_callback(client, callback_query):
    search_id = callback_query.data.split("|")[1]
    if search_id not in moozik_search_cache:
        return await callback_query.answer("❌ منقضی شده.", show_alert=True)
    cache = moozik_search_cache[search_id]
    if callback_query.from_user.id != cache["requester"]:
        return await callback_query.answer("⛔ شما دسترسی ندارید! فقط درخواست کننده میتواند انتخاب کند.", show_alert=True)
    moozik_search_cache.pop(search_id, None)
    item = cache["results"][cache["index"]]
    await _execute_external_play(
        client,
        callback_query,
        media_url=item["url"],
        title=item["title"],
        file_base=os.path.join(DOWNLOADS_DIR, f"mz_{search_id}_{cache['index']}"),
        has_video=False,
        source_tag="Melody",
        meta_label="خواننده/آپلودکننده",
        meta_value=item["artist"],
        downloading_text="📥 **در حال دریافت موزیک از ملودی ...**",
    )


@app.on_callback_query(filters.regex(r"^md_play\|(.*)"))
async def musicdel_play_callback(client, callback_query):
    search_id = callback_query.data.split("|")[1]
    if search_id not in musicdel_search_cache:
        return await callback_query.answer("❌ منقضی شده.", show_alert=True)
    cache = musicdel_search_cache[search_id]
    if callback_query.from_user.id != cache["requester"]:
        return await callback_query.answer("⛔ شما دسترسی ندارید! فقط درخواست کننده میتواند انتخاب کند.", show_alert=True)
    musicdel_search_cache.pop(search_id, None)
    item = cache["results"][cache["index"]]
    await _execute_external_play(
        client,
        callback_query,
        media_url=item["url"],
        title=item["title"],
        file_base=os.path.join(DOWNLOADS_DIR, f"md_{search_id}_{cache['index']}"),
        has_video=False,
        source_tag="Music",
        meta_label="خواننده/کانال",
        meta_value=item["artist"],
        downloading_text="📥 **در حال دریافت موزیک ...**",
    )
