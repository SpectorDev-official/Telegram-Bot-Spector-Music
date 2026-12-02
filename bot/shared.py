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
import logging
import os
import time
from collections import defaultdict, deque
from pyrogram import Client, raw
from pyrogram.enums import ChatMemberStatus
from pyrogram.errors import (
    UserNotParticipant,
    UserAlreadyParticipant,
    FloodWait,
    MessageNotModified,
    MessageIdInvalid,
    InviteRequestSent,
    InviteHashExpired,
    InviteHashInvalid,
    ChannelsTooMuch,
    UserBannedInChannel,
    ChannelBanned,
    PeerFlood,
    UserRestricted,
    FrozenMethodInvalid,
    ChatAdminRequired,
    RightForbidden,
)
from pyrogram.types import ChatAdministratorRights, InlineKeyboardMarkup, InlineKeyboardButton, CallbackQuery
from pytgcalls import PyTgCalls
from pymongo import MongoClient
from bot.config import API_ID, API_HASH, BOT_TOKEN, SESSION_STRING, MONGO_DB_URI, HELPER_USERNAME, ROOT_DIR, SESSIONS_DIR, ASSETS_DIR, DOWNLOADS_DIR

try:
    main_loop = asyncio.get_event_loop()
except RuntimeError:
    main_loop = asyncio.new_event_loop()
    asyncio.set_event_loop(main_loop)

_answered_cq_ids = deque(maxlen=512)
_orig_cq_answer = CallbackQuery.answer


async def _tracked_cq_answer(self, *args, **kwargs):
    _answered_cq_ids.append(self.id)
    return await _orig_cq_answer(self, *args, **kwargs)


CallbackQuery.answer = _tracked_cq_answer

logging.basicConfig(
    level=logging.INFO,
    format="%(asctime)s [%(levelname)s] %(name)s: %(message)s",
)
logger = logging.getLogger("MusicBot")

BASE_DIR = ROOT_DIR
os.makedirs(SESSIONS_DIR, exist_ok=True)
os.makedirs(DOWNLOADS_DIR, exist_ok=True)

cluster = MongoClient(MONGO_DB_URI, serverSelectionTimeoutMS=5000)
db = cluster["MusicBotDB"]
groups_collection = db["groups"]
settings_collection = db["settings"]
users_collection = db["users"]
kicked_collection = db["kicked_groups"]

app = Client(
    "MusicBotSession",
    api_id=API_ID,
    api_hash=API_HASH,
    bot_token=BOT_TOKEN,
    workdir=SESSIONS_DIR,
)

_assistant_kwargs = {
    "api_id": API_ID,
    "api_hash": API_HASH,
    "workdir": SESSIONS_DIR,
}
if SESSION_STRING:
    _assistant_kwargs["session_string"] = SESSION_STRING

assistant = Client("HelperSession", **_assistant_kwargs)

call_py = PyTgCalls(assistant)

current_playing = {}
replay_cache = {}
setup_cache = {}
chat_locks = defaultdict(asyncio.Lock)


def friendly_error(exc, context="عملیات"):
    logger.error("Error during %s: %r", context, exc, exc_info=exc if isinstance(exc, Exception) else None)
    err = str(exc or "")
    low = err.lower()

    if "noactivegroupcall" in low or "groupcall_invalid" in low or "creategroupcall" in low:
        return "📮 ویس‌چت گروه فعال نیست؛ لطفاً ابتدا تماس صوتی/تصویری گروه را باز کنید."
    if "channel_invalid" in low or "channel_private" in low or "peer_id_invalid" in low:
        return "🤖 ربات دستیار به این گروه دسترسی ندارد یا هنوز عضو گروه نشده است؛ دکمهٔ «افزودن هلپر» را بزنید (یا هلپر را دستی عضو و ادمین کنید)."
    if "chat_admin_required" in low or "right_forbidden" in low or "not enough rights" in low or "chat_write_forbidden" in low or "groupcall_forbidden" in low:
        return "🔐 ربات دسترسی ادمین کافی ندارد؛ لطفاً دسترسی‌های مدیریت ویس‌چت، دعوت کاربران و حذف پیام را به ربات بدهید."
    if "user_banned_in_channel" in low or "channel_banned" in low or "banned" in low:
        return "⛔ اکانت دستیار در این گروه محدود یا بن شده است؛ ابتدا از لیست بن خارج کنید و دوباره امتحان کنید."
    if "usernotparticipant" in low or "user_not_participant" in low:
        return "👤 ربات دستیار در این گروه عضو نیست؛ لطفاً ابتدا دکمهٔ «افزودن هلپر» را بزنید."
    if "notincallerror" in low or "connectionnotfound" in low or "not in call" in low:
        return "⌖ ربات در حال حاضر داخل ویس‌چت نیست."
    if "no audio source found" in low or "no video source found" in low or "ffmpegerror" in low:
        return "🎵 فایل صوتی/تصویری سالم نیست یا منبع صوتی قابل‌پخش ندارد."
    if "invite_hash_expired" in low or "invite_hash_invalid" in low:
        return "🔗 لینک دعوت گروه منقضی یا نامعتبر است؛ دسترسی ساخت لینک دعوت ربات را بررسی کنید."
    if "invite_request_sent" in low:
        return "⏳ درخواست عضویت ربات دستیار ارسال شد؛ لطفاً ادمین گروه عضویت او را تایید کند."
    if "frozen" in low or "user_restricted" in low:
        return "⚠️ اکانت دستیار از سمت تلگرام محدود شده است؛ لطفاً دستیار را دستی به گروه اضافه کنید یا از نشست دیگری استفاده کنید."
    if "flood" in low:
        return "⏳ محدودیت موقت سرعت تلگرام فعال شده است؛ چند ثانیه صبر کرده و دوباره تلاش کنید."
    if "requested format" in low or "format is not available" in low:
        return "🎬 فرمت قابل‌پخش برای این ویدیو/رسانه یافت نشد."
    if "video unavailable" in low or "private video" in low or "this video has been removed" in low:
        return "🎬 این ویدیو در دسترس نیست یا خصوصی/حذف شده است."
    if "sign in to confirm" in low or "age-restricted" in low or "members-only" in low:
        return "🔒 این ویدیو دارای محدودیت سنی یا نیازمند ورود به حساب در منبع است."
    if "unsupported url" in low:
        return "🔗 این لینک پشتیبانی نمی‌شود یا معتبر نیست."
    if "timeout" in low or "clienterror" in low or "connection" in low or "name or service not known" in low:
        return "🌐 خطا در ارتباط با سرور رسانه یا شبکه؛ لطفاً کمی بعد دوباره تلاش کنید."
    if "username_not_occupied" in low or "username_invalid" in low or "no user has" in low:
        return "👤 نام کاربری یا شناسهٔ واردشده در تلگرام یافت نشد."
    return f"❌ در انجام {context} خطای موقت رخ داد؛ لطفاً وضعیت ادمین بودن ربات، فعال بودن ویس‌چت و عضویت هلپر را بررسی کنید."


async def resolve_helper_user(client):
    if HELPER_USERNAME:
        try:
            return await client.get_users(HELPER_USERNAME)
        except Exception:
            pass
    me = assistant.me or await assistant.get_me()
    if me.username:
        try:
            return await client.get_users(me.username)
        except Exception:
            pass
    return me


async def _ensure_assistant_peer(chat_id):
    try:
        await assistant.resolve_peer(chat_id)
        return True
    except Exception:
        pass
    try:
        await assistant.get_chat(chat_id)
        await assistant.resolve_peer(chat_id)
        return True
    except Exception:
        pass
    try:
        async for _ in assistant.get_dialogs(limit=60):
            pass
        await assistant.resolve_peer(chat_id)
        return True
    except Exception as exc:
        logger.warning("Could not resolve peer %s on assistant: %s", chat_id, exc)
        return False


def _format_helper_ref(helper_user):
    uname = getattr(helper_user, "username", None) or HELPER_USERNAME
    if uname:
        uname = uname if str(uname).startswith("@") else f"@{uname}"
        return uname
    return str(getattr(helper_user, "id", "هلپر"))


async def unban_helper_if_banned(client, chat_id, helper_user_id):
    try:
        await client.unban_chat_member(chat_id, helper_user_id)
        await asyncio.sleep(1)
        return True, None
    except (ChatAdminRequired, RightForbidden) as exc:
        logger.warning("unban_chat_member forbidden in %s for %s: %r", chat_id, helper_user_id, exc)
        return False, "🔐 اکانت دستیار در این گروه بن شده و ربات دسترسی آن‌بن (محدودکردن اعضا) ندارد؛ لطفاً دستی از بن خارج کنید."
    except Exception as exc:
        logger.warning("unban_chat_member failed in %s for %s: %r", chat_id, helper_user_id, exc)
        return False, "⛔ اکانت دستیار توسط مدیر دیگری در این گروه بن شده است و امکان آن‌بن آن وجود ندارد."


async def promote_helper_member(client, chat_id, helper_user_id, full=True):
    rights = ChatAdministratorRights(
        can_manage_chat=True,
        can_delete_messages=True,
        can_manage_video_chats=True,
        can_restrict_members=full,
        can_promote_members=full,
        can_invite_users=True,
        can_pin_messages=True,
    )
    await client.promote_chat_member(chat_id, helper_user_id, rights)


async def join_assistant_to_chat(client, chat_id, helper_user, max_flood_sleep=12):
    helper_ref = _format_helper_ref(helper_user)
    chat_obj = None
    try:
        chat_obj = await client.get_chat(chat_id)
    except Exception:
        chat_obj = None

    public_username = getattr(chat_obj, "username", None)
    cached_link = getattr(chat_obj, "invite_link", None)
    invite_link = None
    used_cached_link = False

    async def _try_join_once(force_new_link=False):
        nonlocal invite_link, used_cached_link
        if public_username and not force_new_link:
            target = public_username
        else:
            if not force_new_link and cached_link and not invite_link:
                invite_link = cached_link
                used_cached_link = True
            else:
                invite_link = await client.export_chat_invite_link(chat_id)
                used_cached_link = False
            target = invite_link
        res = await assistant.join_chat(target)
        if type(res).__name__ == "ChatJoinResultRequestSent":
            await client.approve_chat_join_request(chat_id, helper_user.id)
        await asyncio.sleep(1.5)

    for attempt in range(2):
        try:
            await _try_join_once(force_new_link=attempt > 0 and used_cached_link)
            return True, None
        except UserAlreadyParticipant:
            return True, None
        except InviteRequestSent:
            try:
                await client.approve_chat_join_request(chat_id, helper_user.id)
                await asyncio.sleep(1)
                return True, None
            except Exception as exc:
                logger.error("approve_chat_join_request failed in %s: %r", chat_id, exc, exc_info=exc)
                return False, friendly_error(exc, "تایید عضویت هلپر")
        except (InviteHashExpired, InviteHashInvalid) as exc:
            if used_cached_link and attempt == 0:
                continue
            logger.error("join_assistant_to_chat invite error in %s: %r", chat_id, exc, exc_info=exc)
            return False, "🔗 لینک دعوت گروه نامعتبر یا منقضی است؛ دسترسی دعوت ربات را بررسی کنید."
        except FloodWait as fw:
            wait_sec = int(getattr(fw, "value", 0) or 0)
            logger.warning("join_assistant_to_chat FloodWait=%ss in %s (attempt=%s)", wait_sec, chat_id, attempt + 1)
            if attempt == 0 and 0 < wait_sec <= max_flood_sleep:
                await asyncio.sleep(wait_sec + 1)
                continue
            return False, f"⏳ تلگرام موقتاً عضویت خودکار دستیار را محدود کرده است؛ لطفاً {wait_sec} ثانیه دیگر دوباره تلاش کنید یا اکانت دستیار ({helper_ref}) را دستی به گروه اضافه کنید."
        except (UserBannedInChannel, ChannelBanned) as exc:
            logger.warning("join_assistant_to_chat banned error in %s: %r", chat_id, exc)
            if attempt == 0:
                unbanned, unban_err = await unban_helper_if_banned(client, chat_id, helper_user.id)
                if not unbanned:
                    return False, unban_err
                continue
            return False, "⛔ اکانت دستیار توسط مدیر دیگری در این گروه بن شده است!"
        except (FrozenMethodInvalid, UserRestricted, PeerFlood) as exc:
            logger.error("join_assistant_to_chat account restriction in %s: %r", chat_id, exc, exc_info=exc)
            return False, f"⚠️ اکانت دستیار ({helper_ref}) فعلاً محدودیت عضویت از سمت تلگرام دارد؛ لطفاً دستی آن را به گروه اضافه کنید."
        except ChannelsTooMuch as exc:
            logger.error("join_assistant_to_chat ChannelsTooMuch in %s: %r", chat_id, exc)
            return False, "⚠️ تعداد گروه‌ها و کانال‌های اکانت دستیار به سقف مجاز تلگرام رسیده است."
        except Exception as exc:
            logger.error("join_assistant_to_chat failed in %s: %r", chat_id, exc, exc_info=exc)
            return False, friendly_error(exc, "عضویت هلپر در گروه")

    return False, "❌ افزودن هلپر به گروه انجام نشد؛ لطفاً دوباره تلاش کنید."


async def ensure_helper_ready(client, chat_id, auto_join=True):
    try:
        helper_user = await resolve_helper_user(client)
    except Exception as exc:
        return False, friendly_error(exc, "شناسایی هلپر"), True

    in_chat = False
    is_banned = False
    need_promote = False
    try:
        mem = await client.get_chat_member(chat_id, helper_user.id)
        if mem.status == ChatMemberStatus.BANNED:
            is_banned = True
        elif mem.status != ChatMemberStatus.LEFT:
            in_chat = True
            if mem.status != ChatMemberStatus.ADMINISTRATOR or not (mem.privileges and mem.privileges.can_manage_video_chats):
                need_promote = True
    except UserNotParticipant:
        in_chat = False
    except Exception as exc:
        logger.warning("get_chat_member for helper in %s raised: %s", chat_id, exc)

    if is_banned and auto_join:
        unbanned, unban_err = await unban_helper_if_banned(client, chat_id, helper_user.id)
        if not unbanned:
            return False, unban_err, True
        is_banned = False
    elif is_banned:
        return False, "⛔ ربات دستیار در این گروه بن شده است!", True

    if not in_chat:
        if not auto_join:
            return False, "🤖 ربات هلپر در گروه عضو نیست؛ ابتدا دکمهٔ «افزودن هلپر» را بزنید.", True
        try:
            me = await client.get_chat_member(chat_id, "me")
            if not (me.status == ChatMemberStatus.ADMINISTRATOR and me.privileges and me.privileges.can_invite_users):
                return False, "🤖 ربات هلپر در گروه عضو نیست و ربات اصلی هم دسترسی دعوت ندارد؛ دکمهٔ زیر را بزنید یا دسترسی ادمین بدهید.", True

            joined, join_err = await join_assistant_to_chat(client, chat_id, helper_user, max_flood_sleep=10)
            if not joined:
                return False, join_err, True

            if me.privileges.can_promote_members:
                try:
                    await promote_helper_member(client, chat_id, helper_user.id, full=False)
                except Exception:
                    pass
        except Exception as exc:
            return False, friendly_error(exc, "افزودن خودکار هلپر"), True
    elif need_promote and auto_join:
        try:
            me = await client.get_chat_member(chat_id, "me")
            if me.status == ChatMemberStatus.ADMINISTRATOR and me.privileges and me.privileges.can_promote_members:
                await promote_helper_member(client, chat_id, helper_user.id, full=False)
        except Exception:
            pass

    peer_ok = await _ensure_assistant_peer(chat_id)
    if not peer_ok:
        return False, "🤖 ربات دستیار هنوز به چت گروه دسترسی کامل ندارد (مطمئن شوید دستیار در گروه عضو و پیام ارسال برایش باز است).", True

    return True, None, False


async def close_telegram_group_call(chat_id):
    peer = await assistant.resolve_peer(chat_id)
    if isinstance(peer, raw.types.InputPeerChannel):
        full = await assistant.invoke(
            raw.functions.channels.GetFullChannel(
                channel=raw.types.InputChannel(
                    channel_id=peer.channel_id,
                    access_hash=peer.access_hash,
                )
            )
        )
        input_call = getattr(full.full_chat, "call", None)
    elif isinstance(peer, raw.types.InputPeerChat):
        full = await assistant.invoke(
            raw.functions.messages.GetFullChat(chat_id=peer.chat_id)
        )
        input_call = getattr(full.full_chat, "call", None)
    else:
        return False, "❌ بستن ویس‌چت فقط در گروه‌ها پشتیبانی می‌شود."

    if input_call is None:
        return False, None

    try:
        await assistant.invoke(raw.functions.phone.DiscardGroupCall(call=input_call))
    except Exception as exc:
        low = str(exc).lower()
        if "groupcall_already_discarded" in low or "groupcall_invalid" in low:
            return False, None
        raise

    try:
        call_py._app._cache.drop_cache(chat_id)
    except Exception:
        pass
    return True, None


async def safe_send_message(client, chat_id, text, **kwargs):
    try:
        return await client.send_message(chat_id, text, **kwargs)
    except FloodWait as e:
        wait_s = int(getattr(e, "value", 5) or 5)
        if wait_s <= 25:
            logger.warning("Waiting %ss for FloodWait before sending message in %s", wait_s, chat_id)
            await asyncio.sleep(wait_s + 0.5)
            try:
                return await client.send_message(chat_id, text, **kwargs)
            except Exception as exc:
                logger.warning("safe_send_message retry failed in %s: %r", chat_id, exc)
                return None
        logger.warning("Skipping message send due to long FloodWait(%ss) in %s", wait_s, chat_id)
        return None
    except Exception as exc:
        logger.warning("safe_send_message failed in %s: %r", chat_id, exc)
        return None


async def safe_reply_text(message, text, **kwargs):
    try:
        return await message.reply_text(text, **kwargs)
    except FloodWait as e:
        wait_s = int(getattr(e, "value", 5) or 5)
        if wait_s <= 25:
            logger.warning("Waiting %ss for FloodWait before replying in %s", wait_s, getattr(message.chat, "id", "?"))
            await asyncio.sleep(wait_s + 0.5)
            try:
                return await message.reply_text(text, **kwargs)
            except Exception as exc:
                logger.warning("safe_reply_text retry failed: %r", exc)
                return None
        logger.warning("Skipping reply due to long FloodWait(%ss)", wait_s)
        return None
    except Exception as exc:
        logger.warning("safe_reply_text failed: %r", exc)
        return None


async def safe_edit_text(msg, text, wait_on_small=True, **kwargs):
    try:
        return await msg.edit_text(text, **kwargs)
    except FloodWait as e:
        wait_s = int(getattr(e, "value", 5) or 5)
        if wait_on_small and wait_s <= 25:
            logger.warning("Waiting %ss for FloodWait before editing message", wait_s)
            await asyncio.sleep(wait_s + 0.5)
            try:
                return await msg.edit_text(text, **kwargs)
            except Exception:
                return None
        logger.warning("Skipping non-critical edit due to FloodWait(%ss)", wait_s)
        return None
    except (MessageNotModified, MessageIdInvalid):
        return None
    except Exception:
        return None


async def safe_edit_markup(target, reply_markup=None, chat_id=None, msg_id=None, data_dict=None, wait_on_small=False):
    now = time.time()
    if data_dict is not None:
        data_dict["last_markup_edit"] = now

    async def _apply_edit():
        if chat_id is not None and msg_id is not None:
            return await target.edit_message_reply_markup(chat_id, msg_id, reply_markup=reply_markup)
        if hasattr(target, "edit_message_reply_markup"):
            return await target.edit_message_reply_markup(reply_markup)
        return await target.edit_reply_markup(reply_markup)

    try:
        return await _apply_edit()
    except FloodWait as e:
        wait_s = int(getattr(e, "value", 3) or 3)
        if data_dict is not None:
            data_dict["edit_cooldown_until"] = time.time() + min(wait_s + 1, 60)
        if wait_on_small and wait_s <= 6:
            await asyncio.sleep(wait_s + 0.2)
            try:
                return await _apply_edit()
            except Exception:
                return None
        return None
    except (MessageNotModified, MessageIdInvalid):
        return None
    except Exception:
        return None


async def play_with_retry(chat_id, stream):
    transient = (
        "groupcall_add_participants_failed",
        "telegramservererror",
        "connectionerror",
        "timed out",
        "timeout",
        "-503",
    )
    for attempt in range(3):
        try:
            return await call_py.play(chat_id, stream)
        except Exception as exc:
            low = f"{type(exc).__name__} {exc}".lower()
            if attempt < 2 and any(k in low for k in transient):
                logger.warning("Retrying call_py.play for chat %s (attempt %d/3) after transient error: %r", chat_id, attempt + 1, exc)
                await asyncio.sleep(2.0)
                continue
            raise


async def send_player_panel(client, chat_id, caption, markup, cover_data=None):
    async def _send_once():
        if cover_data and cover_data.get("type") == "photo":
            try:
                return await client.send_photo(chat_id, photo=cover_data["file_id"], caption=caption, reply_markup=markup)
            except FloodWait:
                raise
            except Exception as media_exc:
                logger.warning("Cover photo send failed in %s (%r), falling back to text", chat_id, media_exc)
        if cover_data and cover_data.get("type") == "animation":
            try:
                return await client.send_animation(chat_id, animation=cover_data["file_id"], caption=caption, reply_markup=markup)
            except FloodWait:
                raise
            except Exception as media_exc:
                logger.warning("Cover animation send failed in %s (%r), falling back to text", chat_id, media_exc)
        return await client.send_message(chat_id, caption, reply_markup=markup)

    try:
        return await _send_once()
    except FloodWait as e:
        wait_s = int(getattr(e, "value", 5) or 5)
        if wait_s <= 30:
            logger.warning("Waiting %ss for FloodWait before sending player panel in chat %s", wait_s, chat_id)
            await asyncio.sleep(wait_s + 0.5)
            try:
                return await _send_once()
            except Exception as retry_exc:
                logger.error("Player panel retry failed in chat %s: %r", chat_id, retry_exc)
                return None
        logger.error("Skipping player panel in chat %s due to long FloodWait(%ss)", chat_id, wait_s)
        return None
    except Exception as exc:
        logger.error("Player panel send failed in chat %s: %r", chat_id, exc)
        return None
