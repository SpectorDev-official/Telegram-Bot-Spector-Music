use serde_json::{Map, Value, json};

use crate::config::Config;
use crate::emoji::{self, TgIcon};
use crate::format::{format_duration, format_hhmmss, generate_timeline};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Btn {
    Callback {
        text: String,
        data: String,
        icon: Option<TgIcon>,
    },
    Url {
        text: String,
        url: String,
        icon: Option<TgIcon>,
    },
    Disabled {
        text: String,
        icon: Option<TgIcon>,
    },
    CopyText {
        text: String,
        copy: String,
        icon: Option<TgIcon>,
    },
}

impl Btn {
    #[allow(dead_code)]
    pub fn cb(text: impl Into<String>, data: impl Into<String>) -> Self {
        Self::Callback {
            text: text.into(),
            data: data.into(),
            icon: None,
        }
    }

    pub fn cb_icon(icon: TgIcon, text: impl Into<String>, data: impl Into<String>) -> Self {
        Self::Callback {
            text: text.into(),
            data: data.into(),
            icon: Some(icon),
        }
    }

    #[allow(dead_code)]
    pub fn url(text: impl Into<String>, url: impl Into<String>) -> Self {
        Self::Url {
            text: text.into(),
            url: url.into(),
            icon: None,
        }
    }

    pub fn url_icon(icon: TgIcon, text: impl Into<String>, url: impl Into<String>) -> Self {
        Self::Url {
            text: text.into(),
            url: url.into(),
            icon: Some(icon),
        }
    }

    pub fn disabled(text: impl Into<String>) -> Self {
        Self::Disabled {
            text: text.into(),
            icon: None,
        }
    }

    pub fn disabled_icon(icon: TgIcon, text: impl Into<String>) -> Self {
        Self::Disabled {
            text: text.into(),
            icon: Some(icon),
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn copy_text(text: impl Into<String>, copy: impl Into<String>) -> Self {
        Self::CopyText {
            text: text.into(),
            copy: copy.into(),
            icon: None,
        }
    }

    pub fn copy_icon(icon: TgIcon, text: impl Into<String>, copy: impl Into<String>) -> Self {
        Self::CopyText {
            text: text.into(),
            copy: copy.into(),
            icon: Some(icon),
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn to_bot_api_json(&self) -> Value {
        self.to_bot_api_json_with(emoji::premium_emojis_enabled())
    }

    pub fn to_bot_api_json_with(&self, use_premium_emojis: bool) -> Value {
        let mut obj = Map::new();
        let format_label = |raw: &str, icon: Option<TgIcon>| -> String {
            let trimmed = raw.trim();
            let base = if trimmed.is_empty() { "•" } else { raw };
            match icon {
                Some(ic) if !use_premium_emojis => {
                    if base.trim_start().starts_with(ic.fallback) {
                        base.to_string()
                    } else if trimmed.is_empty() {
                        ic.fallback.to_string()
                    } else {
                        format!("{} {base}", ic.fallback)
                    }
                }
                _ => base.to_string(),
            }
        };

        let insert_icon = |map: &mut Map<String, Value>, icon: Option<TgIcon>| {
            if use_premium_emojis && let Some(ic) = icon {
                map.insert(String::from("icon_custom_emoji_id"), json!(ic.id));
            }
        };

        match self {
            Self::Callback { text, data, icon } => {
                obj.insert(String::from("text"), json!(format_label(text, *icon)));
                obj.insert(
                    String::from("callback_data"),
                    json!(clamp_utf8_bytes(data, 64)),
                );
                insert_icon(&mut obj, *icon);
            }
            Self::Url { text, url, icon } => {
                obj.insert(String::from("text"), json!(format_label(text, *icon)));
                obj.insert(String::from("url"), json!(url));
                insert_icon(&mut obj, *icon);
            }
            Self::Disabled { text, icon } => {
                obj.insert(String::from("text"), json!(format_label(text, *icon)));
                obj.insert(String::from("disabled"), json!({}));
                insert_icon(&mut obj, *icon);
            }
            Self::CopyText { text, copy, icon } => {
                obj.insert(String::from("text"), json!(format_label(text, *icon)));
                let safe_copy = if copy.is_empty() {
                    "-"
                } else {
                    clamp_chars(copy, 256)
                };
                obj.insert(String::from("copy_text"), json!({ "text": safe_copy }));
                insert_icon(&mut obj, *icon);
            }
        }
        Value::Object(obj)
    }
}

fn clamp_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn clamp_chars(s: &str, max_chars: usize) -> &str {
    match s.char_indices().nth(max_chars) {
        Some((idx, _)) => &s[..idx],
        None => s,
    }
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn to_bot_api_reply_markup_json(rows: &[Vec<Btn>]) -> Value {
    to_bot_api_reply_markup_json_with(rows, emoji::premium_emojis_enabled())
}

pub fn to_bot_api_reply_markup_json_with(rows: &[Vec<Btn>], use_premium_emojis: bool) -> Value {
    let kb_rows: Vec<Vec<Value>> = rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|b| b.to_bot_api_json_with(use_premium_emojis))
                .collect()
        })
        .collect();
    json!({ "inline_keyboard": kb_rows })
}

pub fn start_menu_rows(bot_username: &str, cfg: &Config) -> Vec<Vec<Btn>> {
    vec![
        vec![Btn::url_icon(
            emoji::ADD,
            "افزودن ربات به گروه",
            format!("https://t.me/{bot_username}?startgroup=true"),
        )],
        vec![
            Btn::cb_icon(emoji::INFO, "اطلاعات تکمیلی", "more_info"),
            Btn::cb_icon(emoji::BOOK, "راهنما", "help"),
        ],
        vec![Btn::cb_icon(emoji::DIAMOND, "چرا ربات ما؟", "why_us")],
        vec![
            Btn::url_icon(emoji::CHAT, "گپ پشتیبانی", cfg.support_group_url.clone()),
            Btn::url_icon(emoji::CHANNEL, "کانال ما", cfg.channel_url.clone()),
        ],
        vec![Btn::url_icon(
            emoji::DESKTOP,
            "تیم اسپکتور",
            cfg.author_url.clone(),
        )],
    ]
}

pub fn pv_back_rows() -> Vec<Vec<Btn>> {
    vec![vec![Btn::cb_icon(
        emoji::BACK,
        "بازگشت به منوی اصلی",
        "back_to_start",
    )]]
}

#[allow(clippy::too_many_arguments)]
pub fn player_rows(
    chat_id: i64,
    duration_sec: i64,
    current_sec: i64,
    is_muted: bool,
    volume: i32,
    is_paused: bool,
    is_looping: bool,
    queue_len: usize,
    use_hhmmss: bool,
) -> Vec<Vec<Btn>> {
    let duration = duration_sec.max(0);
    let current = current_sec.max(0);
    let remaining = (duration - current).max(0);

    let (curr_time_str, rem_time_str) = if use_hhmmss {
        (format_hhmmss(current), format_hhmmss(remaining))
    } else {
        (format_duration(current), format_duration(remaining))
    };
    let end_time_str = format!("-{rem_time_str}");
    let timeline_bar = generate_timeline(current as f64, duration as f64);
    let timeline_text = format!("{curr_time_str} | {timeline_bar} | {end_time_str}");

    let mute_btn = if is_muted {
        Btn::cb_icon(emoji::VOL_UP, "باصدا", format!("unmute_{chat_id}"))
    } else {
        Btn::cb_icon(emoji::MUTE, "بیصدا", format!("mute_{chat_id}"))
    };

    let play_pause_btn = if is_paused {
        Btn::cb_icon(emoji::PLAY, "ادامه", format!("resume_{chat_id}"))
    } else {
        Btn::cb_icon(emoji::PAUSE, "مکث", format!("pause_{chat_id}"))
    };

    let middle_btn = if queue_len > 0 {
        Btn::cb_icon(
            emoji::FAST_FORWARD,
            "رسانه بعدی",
            format!("skip_{chat_id}"),
        )
    } else if is_looping {
        Btn::cb_icon(emoji::REPEAT, "تکرار فعال", format!("looptoggle_{chat_id}"))
    } else {
        Btn::cb_icon(emoji::REPEAT, "تکرار", format!("looptoggle_{chat_id}"))
    };

    let (seek_row_a, seek_row_b) = if duration >= 1800 {
        (
            vec![
                Btn::cb_icon(emoji::LEFT, "-30s", format!("rw30_{chat_id}")),
                Btn::cb_icon(emoji::RIGHT, "+30s", format!("fw30_{chat_id}")),
            ],
            vec![
                Btn::cb_icon(emoji::LEFT, "-5m", format!("rw300_{chat_id}")),
                Btn::cb_icon(emoji::RIGHT, "+5m", format!("fw300_{chat_id}")),
            ],
        )
    } else {
        (
            vec![
                Btn::cb_icon(emoji::LEFT, "-10s", format!("rw10_{chat_id}")),
                Btn::cb_icon(emoji::RIGHT, "+10s", format!("fw10_{chat_id}")),
            ],
            vec![
                Btn::cb_icon(emoji::LEFT, "-30s", format!("rw30_{chat_id}")),
                Btn::cb_icon(emoji::RIGHT, "+30s", format!("fw30_{chat_id}")),
            ],
        )
    };

    vec![
        vec![Btn::disabled(timeline_text)],
        vec![
            Btn::cb_icon(emoji::STOP, "توقف", format!("stop_{chat_id}")),
            play_pause_btn,
        ],
        vec![middle_btn],
        vec![
            Btn::cb_icon(emoji::VOL_DOWN, "-10%", format!("vdown_{chat_id}")),
            Btn::disabled_icon(emoji::VOL_UP, format!("{volume}%")),
            Btn::cb_icon(emoji::VOL_UP, "+10%", format!("vup_{chat_id}")),
        ],
        vec![mute_btn],
        seek_row_a,
        seek_row_b,
        vec![Btn::cb_icon(
            emoji::CLOSE,
            "بستن پنل",
            format!("close_{chat_id}"),
        )],
    ]
}

pub fn replay_rows(chat_id: i64) -> Vec<Vec<Btn>> {
    vec![vec![Btn::cb_icon(
        emoji::REPLAY,
        "پخش مجدد",
        format!("replay_{chat_id}"),
    )]]
}

pub fn add_helper_rows() -> Vec<Vec<Btn>> {
    vec![vec![Btn::cb_icon(
        emoji::ADD,
        "افزودن هلپر",
        "add_helper",
    )]]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_player_markup_with_custom_emoji_and_no_color_styles() {
        let rows = player_rows(-100123456, 120, 30, false, 100, false, false, 0, false);
        assert_eq!(rows.len(), 8);
        assert_eq!(
            rows[1][0],
            Btn::cb_icon(emoji::STOP, "توقف", "stop_-100123456")
        );
        assert_eq!(
            rows[2][0],
            Btn::cb_icon(emoji::REPEAT, "تکرار", "looptoggle_-100123456")
        );

        let timeline_json = rows[0][0].to_bot_api_json_with(true);
        assert!(timeline_json.get("disabled").is_some());
        assert!(timeline_json.get("callback_data").is_none());
        assert!(timeline_json.get("style").is_none());

        let stop_json = rows[1][0].to_bot_api_json_with(true);
        assert!(stop_json.get("style").is_none());
        assert_eq!(
            stop_json["icon_custom_emoji_id"],
            json!(emoji::STOP.id)
        );
        assert_eq!(stop_json["text"], json!("توقف"));

        let stop_fallback = rows[1][0].to_bot_api_json_with(false);
        assert!(stop_fallback.get("icon_custom_emoji_id").is_none());
        assert_eq!(stop_fallback["text"], json!("⏹ توقف"));

        let pause_json = rows[1][1].to_bot_api_json_with(true);
        assert!(pause_json.get("style").is_none());
        assert_eq!(
            pause_json["icon_custom_emoji_id"],
            json!(emoji::PAUSE.id)
        );

        let queued = player_rows(-100123456, 120, 30, true, 120, true, true, 2, true);
        assert_eq!(
            queued[2][0],
            Btn::cb_icon(emoji::FAST_FORWARD, "رسانه بعدی", "skip_-100123456")
        );
        assert_eq!(
            queued[4][0],
            Btn::cb_icon(emoji::VOL_UP, "باصدا", "unmute_-100123456")
        );
        assert_eq!(
            queued[1][1],
            Btn::cb_icon(emoji::PLAY, "ادامه", "resume_-100123456")
        );

        let copy_btn = Btn::copy_icon(emoji::CLIP, "کپی", "123456");
        let copy_json = copy_btn.to_bot_api_json_with(true);
        assert_eq!(copy_json["copy_text"]["text"], json!("123456"));
        assert!(copy_json.get("style").is_none());
        assert_eq!(copy_json["icon_custom_emoji_id"], json!(emoji::CLIP.id));

        let long_movie = player_rows(-100123456, 7200, 3661, false, 100, false, false, 0, true);
        assert_eq!(long_movie.len(), 8);
        assert!(
            long_movie[0][0]
                .to_bot_api_json_with(false)["text"]
                .as_str()
                .unwrap()
                .contains("01:01:01")
        );
        assert_eq!(
            long_movie[6][1],
            Btn::cb_icon(emoji::RIGHT, "+5m", "fw300_-100123456")
        );
    }
}
