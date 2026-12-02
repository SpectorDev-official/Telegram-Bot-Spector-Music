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
from pyrogram import idle
from bot.shared import app, assistant, call_py, groups_collection, ensure_helper_ready, main_loop
from bot.handlers import controls, search, help, owner
from bot.core import player


async def _sync_installed_groups_helpers():
    try:
        async for _ in assistant.get_dialogs(limit=80):
            pass
    except Exception:
        pass
    for grp in list(groups_collection.find({}, {"_id": 1})):
        cid = grp["_id"]
        try:
            ok, err, _ = await ensure_helper_ready(app, cid, auto_join=True)
            print(f"STARTUP_HELPER_SYNC chat={cid}: ok={ok} err={err}", flush=True)
        except Exception as exc:
            print(f"STARTUP_HELPER_SYNC chat={cid}: exc={exc}", flush=True)


async def main():
    await app.start()
    bot_me = await app.get_me()
    print(f"BOT_STARTED: @{bot_me.username} ({bot_me.id})", flush=True)
    await assistant.start()
    asst_me = await assistant.get_me()
    print(f"ASSISTANT_STARTED: @{asst_me.username} ({asst_me.id})", flush=True)
    await call_py.start()
    print("PYTGCALLS_STARTED: OK", flush=True)
    await _sync_installed_groups_helpers()
    voice_task = asyncio.create_task(player.monitor_voice_activity())
    try:
        await idle()
    finally:
        voice_task.cancel()
        try:
            await app.stop()
        except Exception:
            pass
        try:
            await assistant.stop()
        except Exception:
            pass


def run():
    main_loop.run_until_complete(main())
