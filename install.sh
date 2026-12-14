#!/usr/bin/env bash
set -euo pipefail

# ==============================================================================
# SpectorDev MusicPlayerBot — Pure Rust Installer & Lifecycle Control Center
# Supports Ubuntu, Debian, Rocky/RHEL/Alma/Fedora & Arch (x86_64 & aarch64)
# Runtime: Rust (ferogram + tgcalls) + yt-dlp + Deno + FFmpeg + MongoDB
# ==============================================================================

REPO_SLUG="SpectorDev-official/Telegram-Bot-Spector-Music"
REPO_URL="https://github.com/${REPO_SLUG}.git"
RELEASES_API_URL="https://api.github.com/repos/${REPO_SLUG}/releases/latest"
RELEASES_WEB_URL="https://github.com/${REPO_SLUG}/releases/latest"
ARCHIVE_MAIN_URL="https://github.com/${REPO_SLUG}/archive/refs/heads/main.tar.gz"
SERVICE_NAME="spector-music-bot"
MIN_RUST_MAJOR=1
MIN_RUST_MINOR=97

SCRIPT_STDIN_PIPED=0
if [ -n "${BASH_SOURCE[0]:-}" ] && [ -f "${BASH_SOURCE[0]}" ]; then
    SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
else
    [ -z "${BASH_SOURCE[0]:-}" ] && SCRIPT_STDIN_PIPED=1
    SCRIPT_DIR="$(pwd)"
fi

if [ -d "$SCRIPT_DIR/rust/app" ] || [ -f "$SCRIPT_DIR/VERSION" ] || [ -f "$SCRIPT_DIR/main.py" ]; then
    BOT_DIR="$SCRIPT_DIR"
elif [ -d "$(pwd)/rust/app" ] || [ -f "$(pwd)/main.py" ]; then
    BOT_DIR="$(pwd)"
elif [ -d "$HOME/Telegram-Bot-Spector-Music/rust/app" ] || [ -f "$HOME/Telegram-Bot-Spector-Music/install.sh" ]; then
    BOT_DIR="$HOME/Telegram-Bot-Spector-Music"
elif [ -d "$HOME/MusicPlayerBot/rust/app" ] || [ -f "$HOME/MusicPlayerBot/install.sh" ]; then
    BOT_DIR="$HOME/MusicPlayerBot"
else
    BOT_DIR="$HOME/Telegram-Bot-Spector-Music"
fi

RUST_DIR="$BOT_DIR/rust"
RUST_APP_DIR="$RUST_DIR/app"
RUST_BIN_DIR="$RUST_DIR/bin"
RUST_BIN="$RUST_BIN_DIR/music-player-bot"
RUST_CARGO_OUT="$RUST_APP_DIR/target/release/music-player-bot"

BIN_DIR="$BOT_DIR/.bin"
MONGO_DIR="$BOT_DIR/.mongo"
DOWNLOADS_DIR="$BOT_DIR/downloads"
SESSIONS_DIR="$BOT_DIR/sessions"
ASSETS_DIR="$BOT_DIR/assets"
ENV_FILE="$BOT_DIR/.env"
START_RUST_SCRIPT="$BOT_DIR/start_bot_rust.sh"
START_COMPAT_SCRIPT="$BOT_DIR/start_bot.sh"
LOG_FILE="$BOT_DIR/rust_bot.log"
COMMIT_FILE="$BOT_DIR/.spector_commit"
SERVICE_FILE="/etc/systemd/system/${SERVICE_NAME}.service"

export PATH="$BIN_DIR:$HOME/.cargo/bin:/usr/local/bin:/usr/bin:/bin:${PATH:-}"

TMP_FILES=()
cleanup_tmp() {
    local f
    for f in "${TMP_FILES[@]:-}"; do
        [ -n "$f" ] && rm -rf "$f" 2>/dev/null || true
    done
}
trap cleanup_tmp EXIT

# ------------------------------------------------------------------------------
# Terminal Colors & Clean Box Helpers (Pure Bash — Zero Python Dependency)
# ------------------------------------------------------------------------------
if [ -t 1 ] && [ "${TERM:-dumb}" != "dumb" ]; then
    C_RESET=$'\033[0m'
    C_BOLD=$'\033[1m'
    C_DIM=$'\033[2m'
    C_CYAN=$'\033[38;5;51m'
    C_BLUE=$'\033[38;5;39m'
    C_VIOLET=$'\033[38;5;141m'
    C_GREEN=$'\033[38;5;82m'
    C_YELLOW=$'\033[38;5;220m'
    C_RED=$'\033[38;5;196m'
    C_WHITE=$'\033[38;5;255m'
else
    C_RESET='' C_BOLD='' C_DIM='' C_CYAN='' C_BLUE='' C_VIOLET=''
    C_GREEN='' C_YELLOW='' C_RED='' C_WHITE=''
fi

BOX_INNER=68
REPEAT_CHARS() {
    local ch="$1" n="$2" i
    for ((i = 0; i < n; i++)); do printf '%s' "$ch"; done
}

box_top() {
    local color="$1" title="$2"
    local tlen=${#title}
    local pad=$((BOX_INNER - tlen - 3))
    [ "$pad" -lt 1 ] && pad=1
    printf '  %s┌─ %s%s %s┐%s\n' "$color" "${C_BOLD}${title}${C_RESET}$color" "" "$(REPEAT_CHARS '─' "$pad")" "$C_RESET"
}

box_row() {
    local color="$1" plain="$2" colored="${3:-$2}"
    local plen=${#plain}
    local pad=$((BOX_INNER - plen - 2))
    [ "$pad" -lt 0 ] && pad=0
    printf '  %s│%s %s%*s %s│%s\n' "$color" "$C_RESET" "$colored" "$pad" "" "$color" "$C_RESET"
}

box_sep() {
    local color="$1"
    printf '  %s├%s┤%s\n' "$color" "$(REPEAT_CHARS '─' "$BOX_INNER")" "$C_RESET"
}

box_bottom() {
    local color="$1"
    printf '  %s└%s┘%s\n' "$color" "$(REPEAT_CHARS '─' "$BOX_INNER")" "$C_RESET"
}

step_msg() { printf '  %s▸%s %s\n' "$C_CYAN" "$C_RESET" "$*"; }
ok_msg()   { printf '  %s✔%s %s\n' "$C_GREEN" "$C_RESET" "$*"; }
warn_msg() { printf '  %s⚠%s %s\n' "$C_YELLOW" "$C_RESET" "$*"; }
err_msg()  { printf '  %s✖%s %s\n' "$C_RED" "$C_RESET" "$*" >&2; }

has_tty() {
    [ -t 0 ] && return 0
    { exec 9</dev/tty; } 2>/dev/null || return 1
    exec 9<&-
    return 0
}

use_dev_tty_input() {
    [ "$SCRIPT_STDIN_PIPED" -eq 1 ] && [ ! -t 0 ] && has_tty
}

prompt_input() {
    local label="$1" default_val="${2:-}" out_var="$3" secret="${4:-0}" raw=""
    if [ -n "$default_val" ]; then
        if [ "$secret" = "1" ]; then
            printf '  %s▸ %s [saved]: %s' "$C_VIOLET" "$label" "$C_RESET"
        else
            printf '  %s▸ %s [%s]: %s' "$C_VIOLET" "$label" "$default_val" "$C_RESET"
        fi
    else
        printf '  %s▸ %s: %s' "$C_VIOLET" "$label" "$C_RESET"
    fi
    local read_rc=0
    if use_dev_tty_input; then
        if [ "$secret" = "1" ]; then
            IFS= read -rs raw </dev/tty || read_rc=$?
            printf '\n'
        else
            IFS= read -r raw </dev/tty || read_rc=$?
        fi
    else
        if [ "$secret" = "1" ]; then
            IFS= read -rs raw || read_rc=$?
            printf '\n'
        else
            IFS= read -r raw || read_rc=$?
        fi
    fi
    raw="${raw#"${raw%%[![:space:]]*}"}"
    raw="${raw%"${raw##*[![:space:]]}"}"
    if [ -z "$raw" ] && [ -n "$default_val" ]; then
        raw="$default_val"
    fi
    printf -v "$out_var" '%s' "$raw"
    [ "$read_rc" -eq 0 ] || [ -n "$raw" ]
}

prompt_confirm() {
    local question="$1" default_ans="${2:-Y}" ans=""
    if [[ "$default_ans" =~ ^[Yy]$ ]]; then
        printf '  %s▸ %s [Y/n]: %s' "$C_VIOLET" "$question" "$C_RESET"
    else
        printf '  %s▸ %s [y/N]: %s' "$C_VIOLET" "$question" "$C_RESET"
    fi
    if use_dev_tty_input; then
        if ! IFS= read -r ans </dev/tty; then
            ans="$default_ans"
            printf '%s\n' "$ans"
        fi
    else
        if ! IFS= read -r ans; then
            ans="$default_ans"
            printf '%s\n' "$ans"
        fi
    fi
    ans="${ans#"${ans%%[![:space:]]*}"}"
    ans="${ans%"${ans##*[![:space:]]}"}"
    ans="${ans:-$default_ans}"
    [[ "$ans" =~ ^[Yy]$ ]]
}

if [ "$(id -u)" -eq 0 ]; then
    SUDO=""
elif command -v sudo >/dev/null 2>&1; then
    SUDO="sudo"
else
    SUDO=""
fi

print_banner() {
    clear 2>/dev/null || true
    printf '\n'
    box_top "$C_CYAN" "SpectorDev MusicPlayerBot - Pure Rust"
    local l1="High-Speed Native Rust Voice & Video Player"
    local l2="ferogram MTProto  |  tgcalls WebRTC  |  Multi-Helper Panel"
    box_row "$C_CYAN" "$l1" "${C_WHITE}${C_BOLD}${l1}${C_RESET}"
    box_row "$C_CYAN" "$l2" "${C_DIM}${l2}${C_RESET}"
    box_bottom "$C_CYAN"
    printf '\n'
}

# ------------------------------------------------------------------------------
# OS, Arch, CPU AVX, Toolchain & Process Detection
# ------------------------------------------------------------------------------
OS_ID="linux"
OS_PRETTY="Linux"
OS_VERSION=""
PKG_MGR=""
ARCH="$(uname -m)"
AVX_OK=1
JS_RUNTIME_INFO=""

detect_os() {
    if [ -f /etc/os-release ]; then
        # shellcheck disable=SC1091
        . /etc/os-release
        OS_ID="${ID:-linux}"
        OS_PRETTY="${PRETTY_NAME:-$OS_ID}"
        OS_VERSION="${VERSION_ID:-}"
    fi
    ARCH="$(uname -m)"

    if command -v apt-get >/dev/null 2>&1; then
        PKG_MGR="apt"
    elif command -v dnf >/dev/null 2>&1; then
        PKG_MGR="dnf"
    elif command -v yum >/dev/null 2>&1; then
        PKG_MGR="yum"
    elif command -v pacman >/dev/null 2>&1; then
        PKG_MGR="pacman"
    else
        PKG_MGR="unknown"
    fi

    AVX_OK=1
    if [ "$ARCH" = "x86_64" ] || [ "$ARCH" = "amd64" ]; then
        if ! grep -qw 'avx' /proc/cpuinfo 2>/dev/null; then
            AVX_OK=0
        fi
    fi
}

has_vault_launcher() {
    [ -f "$START_RUST_SCRIPT" ] && grep -q "agent-api-keys" "$START_RUST_SCRIPT" 2>/dev/null
}

read_env_var() {
    local key="$1" line="" val=""
    [ -f "$ENV_FILE" ] || return 0
    line="$(grep -E "^(export[[:space:]]+)?${key}=" "$ENV_FILE" | tail -n 1 || true)"
    [ -n "$line" ] || return 0
    val="${line#*=}"
    val="${val%$'\r'}"
    val="${val#"${val%%[![:space:]]*}"}"
    val="${val%"${val##*[![:space:]]}"}"
    if [[ "$val" =~ ^\"(.*)\"$ ]]; then
        val="${BASH_REMATCH[1]}"
    elif [[ "$val" =~ ^\'(.*)\'$ ]]; then
        val="${BASH_REMATCH[1]}"
    fi
    printf '%s' "$val"
}

load_runtime_env() {
    if [ -f "$ENV_FILE" ]; then
        set -a
        # shellcheck disable=SC1090
        source "$ENV_FILE" || true
        set +a
    fi
}

get_bot_pids() {
    local bin_real=""
    bin_real="$(readlink -f "$RUST_BIN" 2>/dev/null || printf '%s' "$RUST_BIN")"
    {
        pgrep -f "$RUST_BIN" 2>/dev/null || true
        [ "$bin_real" != "$RUST_BIN" ] && pgrep -f "$bin_real" 2>/dev/null || true
    } | awk -v self="$$" -v bpid="${BASHPID:-$$}" '$1 != self && $1 != bpid && !seen[$1]++' \
      | tr '\n' ' ' | sed 's/[[:space:]]*$//' || true
}

list_pids_under_dir() {
    local target_dir="$1"
    local real_dir=""
    real_dir="$(readlink -f "$target_dir" 2>/dev/null || printf '%s' "$target_dir")"
    if command -v python3 >/dev/null 2>&1; then
        python3 - "$target_dir" "$real_dir" "$$" "${BASHPID:-$$}" <<'PY' 2>/dev/null || true
import os, sys

targets = [t.rstrip("/") for t in sys.argv[1:3] if t]
exclude = {os.getpid()}
for pid_str in sys.argv[3:]:
    try:
        p = int(pid_str)
    except ValueError:
        continue
    while p > 1 and p not in exclude:
        exclude.add(p)
        try:
            with open(f"/proc/{p}/stat", "r", encoding="utf-8", errors="ignore") as f:
                s = f.read()
            rparen = s.rfind(")")
            p = int(s[rparen + 2:].split()[1])
        except Exception:
            break

def matches(path_str):
    if not path_str:
        return False
    for t in targets:
        if path_str == t or path_str.startswith(t + "/"):
            return True
    return False

found = []
for entry in os.listdir("/proc"):
    if not entry.isdigit():
        continue
    pid = int(entry)
    if pid in exclude:
        continue
    matched = False
    try:
        with open(f"/proc/{pid}/cmdline", "rb") as f:
            cmd = f.read().replace(b"\x00", b" ").decode("utf-8", "ignore")
        if any(t in cmd for t in targets):
            matched = True
    except Exception:
        pass
    if not matched:
        for link in ("exe", "cwd"):
            try:
                if matches(os.readlink(f"/proc/{pid}/{link}")):
                    matched = True
                    break
            except Exception:
                pass
    if not matched:
        try:
            fd_dir = f"/proc/{pid}/fd"
            for fd in os.listdir(fd_dir):
                try:
                    if matches(os.readlink(f"{fd_dir}/{fd}")):
                        matched = True
                        break
                except Exception:
                    pass
        except Exception:
            pass
    if matched:
        found.append(str(pid))
print(" ".join(found))
PY
        return 0
    fi

    {
        pgrep -f "$target_dir" 2>/dev/null || true
        [ "$real_dir" != "$target_dir" ] && pgrep -f "$real_dir" 2>/dev/null || true
        pgrep -f "$MONGO_DIR/data" 2>/dev/null || true
    } | awk -v self="$$" -v bpid="${BASHPID:-$$}" -v pp="$PPID" '$1 != self && $1 != bpid && $1 != pp && !seen[$1]++' \
      | tr '\n' ' ' | sed 's/[[:space:]]*$//' || true
}

stop_local_mongo() {
    local mongod_bin=""
    if [ -x "$MONGO_DIR/bin/mongod" ]; then
        mongod_bin="$MONGO_DIR/bin/mongod"
    elif command -v mongod >/dev/null 2>&1; then
        mongod_bin="$(command -v mongod)"
    fi
    if [ -n "$mongod_bin" ] && [ -d "$MONGO_DIR/data" ] && [ -n "$(list_pids_under_dir "$MONGO_DIR")" ]; then
        local t_cmd=""
        command -v timeout >/dev/null 2>&1 && t_cmd="timeout 5"
        $t_cmd "$mongod_bin" --dbpath "$MONGO_DIR/data" --shutdown >/dev/null 2>&1 || {
            [ -n "$SUDO" ] && $t_cmd $SUDO "$mongod_bin" --dbpath "$MONGO_DIR/data" --shutdown >/dev/null 2>&1 || true
        }
    fi
}

kill_processes_under_dir() {
    local target_dir="$1"
    [ -n "$target_dir" ] || return 0
    stop_local_mongo || true

    local pids="" pid i
    pids="$(list_pids_under_dir "$target_dir")"
    if [ -n "$pids" ]; then
        for pid in $pids; do
            kill -TERM "$pid" 2>/dev/null || {
                [ -n "$SUDO" ] && $SUDO kill -TERM "$pid" 2>/dev/null || true
            }
        done
        for i in $(seq 1 16); do
            sleep 0.25
            pids="$(list_pids_under_dir "$target_dir")"
            [ -z "$pids" ] && break
        done
    fi

    pids="$(list_pids_under_dir "$target_dir")"
    if [ -n "$pids" ]; then
        for pid in $pids; do
            kill -KILL "$pid" 2>/dev/null || {
                [ -n "$SUDO" ] && $SUDO kill -KILL "$pid" 2>/dev/null || true
            }
        done
        for i in $(seq 1 12); do
            sleep 0.25
            pids="$(list_pids_under_dir "$target_dir")"
            [ -z "$pids" ] && break
        done
    fi
}

is_bot_running() {
    [ -n "$(get_bot_pids)" ] && return 0
    if command -v systemctl >/dev/null 2>&1 && systemctl is-active --quiet "$SERVICE_NAME" 2>/dev/null; then
        return 0
    fi
    return 1
}

is_local_mongo_uri() {
    local uri="${1:-}"
    [ -z "$uri" ] && return 0
    [[ "$uri" == *"127.0.0.1"* || "$uri" == *"localhost"* ]]
}

check_local_mongo_tcp() {
    local timeout_cmd=""
    if command -v timeout >/dev/null 2>&1; then
        timeout_cmd="timeout 1"
    fi
    $timeout_cmd bash -c 'exec 3<>/dev/tcp/127.0.0.1/27017' >/dev/null 2>&1
}

check_js_runtime() {
    JS_RUNTIME_INFO=""
    if command -v deno >/dev/null 2>&1; then
        local dv
        dv="$(deno --version 2>/dev/null | awk 'NR==1{print $2}')"
        JS_RUNTIME_INFO="deno ${dv:-ok}"
        return 0
    fi
    if command -v node >/dev/null 2>&1; then
        local nv maj
        nv="$(node -v 2>/dev/null | sed 's/^v//')"
        maj="${nv%%.*}"
        if [[ "$maj" =~ ^[0-9]+$ ]] && [ "$maj" -ge 22 ]; then
            JS_RUNTIME_INFO="node ${nv}"
            return 0
        fi
        JS_RUNTIME_INFO="node ${nv} (<22)"
        return 1
    fi
    JS_RUNTIME_INFO="missing"
    return 1
}

rust_version_ok() {
    command -v rustc >/dev/null 2>&1 && command -v cargo >/dev/null 2>&1 || return 1
    local raw ver major minor
    raw="$(rustc --version 2>/dev/null | awk '{print $2}')"
    ver="${raw%%-*}"
    major="${ver%%.*}"
    minor="${ver#*.}"; minor="${minor%%.*}"
    [[ "$major" =~ ^[0-9]+$ && "$minor" =~ ^[0-9]+$ ]] || return 1
    if [ "$major" -gt "$MIN_RUST_MAJOR" ]; then
        return 0
    fi
    [ "$major" -eq "$MIN_RUST_MAJOR" ] && [ "$minor" -ge "$MIN_RUST_MINOR" ]
}

get_local_version() {
    if [ -f "$BOT_DIR/VERSION" ]; then
        local v
        v="$(tr -d ' \t\r\n' < "$BOT_DIR/VERSION" 2>/dev/null || true)"
        if [ -n "$v" ]; then
            printf '%s' "$v"
            return 0
        fi
    fi
    if [ -d "$BOT_DIR/.git" ] && command -v git >/dev/null 2>&1; then
        local tag sha
        tag="$(git -C "$BOT_DIR" describe --tags --abbrev=0 2>/dev/null || true)"
        [ -n "$tag" ] && { printf '%s' "$tag"; return 0; }
        sha="$(git -C "$BOT_DIR" rev-parse --short HEAD 2>/dev/null || true)"
        [ -n "$sha" ] && { printf '%s' "$sha"; return 0; }
    fi
    printf 'v2.0.0-rust'
}

json_extract_field() {
    local json_str="$1" field="$2"
    if command -v jq >/dev/null 2>&1; then
        printf '%s' "$json_str" | jq -r ".${field} // empty" 2>/dev/null || true
    elif command -v python3 >/dev/null 2>&1; then
        python3 -c 'import json,sys; d=json.load(sys.stdin); print(d.get(sys.argv[1],""))' "$field" <<<"$json_str" 2>/dev/null || true
    else
        printf '%s' "$json_str" | sed -n "s/.*\"${field}\"[[:space:]]*:[[:space:]]*\"\([^\"]*\)\".*/\1/p" | head -n 1
    fi
}

print_sys_info() {
    detect_os
    local local_ver rust_ver="missing" ff_ver="missing" ytdlp_ver="missing"
    local js_ver="missing" mongo_state="not installed" cfg_state="unconfigured"
    local bin_state="missing" svc_state="stopped"

    local_ver="$(get_local_version)"
    if command -v rustc >/dev/null 2>&1; then
        rust_ver="rustc $(rustc --version 2>/dev/null | awk '{print $2}')"
    elif [ -x "$RUST_BIN" ]; then
        rust_ver="prebuilt-bin"
    fi
    if command -v ffmpeg >/dev/null 2>&1; then
        ff_ver="$(ffmpeg -version 2>/dev/null | awk 'NR==1{print $3}' | cut -d'-' -f1)"
    fi
    if command -v yt-dlp >/dev/null 2>&1; then
        ytdlp_ver="$(yt-dlp --version 2>/dev/null | head -n 1)"
    fi
    if check_js_runtime; then
        js_ver="$JS_RUNTIME_INFO"
    fi

    local mongo_uri_env
    mongo_uri_env="$(read_env_var "MONGO_DB_URI")"
    if [ -n "$mongo_uri_env" ] && ! is_local_mongo_uri "$mongo_uri_env"; then
        mongo_state="remote URI (.env)"
    elif check_local_mongo_tcp; then
        mongo_state="running (127.0.0.1:27017)"
    elif [ -x "$MONGO_DIR/bin/mongod" ] || command -v mongod >/dev/null 2>&1; then
        mongo_state="installed (stopped)"
    fi

    if has_vault_launcher; then
        cfg_state="OpenBot Vault"
    elif [ -f "$ENV_FILE" ]; then
        cfg_state=".env ready"
    fi
    if [ -f "$SESSIONS_DIR/HelperSession.ferogram.session" ] || [ -f "$SESSIONS_DIR/HelperSession.session" ]; then
        cfg_state="${cfg_state} + session"
    fi

    if [ -x "$RUST_BIN" ]; then
        bin_state="ready ($(du -h "$RUST_BIN" 2>/dev/null | awk '{print $1}'))"
    fi

    local pids
    pids="$(get_bot_pids)"
    local bot_color="$C_YELLOW"
    if [ -n "$pids" ]; then
        svc_state="running (PID $pids)"
        bot_color="$C_GREEN"
    elif command -v systemctl >/dev/null 2>&1 && systemctl is-active --quiet "$SERVICE_NAME" 2>/dev/null; then
        svc_state="active (systemd)"
        bot_color="$C_GREEN"
    fi

    local os_short="${OS_PRETTY:0:42}"
    local r1="OS / Arch : ${os_short} (${ARCH})"
    local r2="Version   : $(printf '%-16s' "$local_ver") Rust Bin : $bin_state"
    local r3="Toolchain : $(printf '%-16s' "$rust_ver") FFmpeg   : $ff_ver"
    local r4="yt-dlp    : $(printf '%-16s' "$ytdlp_ver") JS       : $js_ver"
    local r5="MongoDB   : ${mongo_state:0:53}"
    local r6="Config    : ${cfg_state:0:53}"
    local svc_short="${svc_state:0:53}"
    local r7="Bot       : $svc_short"
    local c7="Bot       : ${bot_color}${svc_short}${C_RESET}"

    box_top "$C_BLUE" "System & Rust Runtime Status"
    box_row "$C_BLUE" "$r1" "$r1"
    box_row "$C_BLUE" "$r2" "$r2"
    box_row "$C_BLUE" "$r3" "$r3"
    box_row "$C_BLUE" "$r4" "$r4"
    box_row "$C_BLUE" "$r5" "$r5"
    box_row "$C_BLUE" "$r6" "$r6"
    box_row "$C_BLUE" "$r7" "$c7"
    box_bottom "$C_BLUE"
    printf '\n'
}

# ------------------------------------------------------------------------------
# System Packages, Rust Toolchain, Standalone yt-dlp, Deno & FFmpeg Assets
# ------------------------------------------------------------------------------
run_pkg_install() {
    if [ "$(id -u)" -ne 0 ] && [ -z "$SUDO" ]; then
        err_msg "Root or sudo privileges are required to install OS packages: $*"
        return 1
    fi
    case "$PKG_MGR" in
        apt)
            DEBIAN_FRONTEND=noninteractive $SUDO apt-get update -qq
            DEBIAN_FRONTEND=noninteractive $SUDO apt-get install -y -qq "$@"
            ;;
        dnf)
            $SUDO dnf install -y -q "$@"
            ;;
        yum)
            $SUDO yum install -y -q "$@"
            ;;
        pacman)
            $SUDO pacman -Sy --noconfirm --needed "$@"
            ;;
        *)
            err_msg "Unsupported package manager. Install manually: $*"
            return 1
            ;;
    esac
}

install_system_prereqs() {
    detect_os
    printf '\n  %s[Step 1/5] Installing Runtime Media & Networking Tools%s\n' "${C_VIOLET}${C_BOLD}" "${C_RESET}"

    local need_install=0
    local cmd
    for cmd in ffmpeg ffprobe curl tar gzip unzip xz git; do
        if ! command -v "$cmd" >/dev/null 2>&1; then
            need_install=1
            break
        fi
    done

    if [ "$need_install" -eq 1 ]; then
        step_msg "Installing lightweight runtime packages via $PKG_MGR..."
        case "$PKG_MGR" in
            apt)
                run_pkg_install ffmpeg curl tar gzip xz-utils unzip git ca-certificates
                ;;
            dnf|yum)
                $SUDO "$PKG_MGR" install -y -q epel-release || true
                $SUDO "$PKG_MGR" install -y -q curl tar gzip xz unzip git ca-certificates
                if ! command -v ffmpeg >/dev/null 2>&1; then
                    $SUDO "$PKG_MGR" install -y -q ffmpeg || $SUDO "$PKG_MGR" install -y -q ffmpeg-free || true
                fi
                ;;
            pacman)
                run_pkg_install ffmpeg curl tar gzip xz unzip git ca-certificates
                ;;
            *)
                err_msg "Unsupported package manager. Install ffmpeg, curl, tar, unzip, xz, git manually."
                exit 1
                ;;
        esac
    else
        ok_msg "Runtime media & archive tools (FFmpeg, curl, tar, unzip, git) are ready."
    fi

    local req
    for req in ffmpeg ffprobe curl tar; do
        if ! command -v "$req" >/dev/null 2>&1; then
            err_msg "Required tool '$req' is still missing after OS package installation."
            exit 1
        fi
    done

    install_standalone_ytdlp
    if ! check_js_runtime; then
        install_portable_deno || warn_msg "Deno JS runtime unavailable; some YouTube streams may fail."
    else
        ok_msg "JS runtime ready ($JS_RUNTIME_INFO)."
    fi
    ensure_silence_asset
}

install_standalone_ytdlp() {
    mkdir -p "$BIN_DIR"
    if [ -x "$BIN_DIR/yt-dlp" ] && "$BIN_DIR/yt-dlp" --version >/dev/null 2>&1; then
        ok_msg "Standalone yt-dlp ready at $BIN_DIR/yt-dlp ($("$BIN_DIR/yt-dlp" --version | head -n 1))."
        return 0
    fi
    if command -v yt-dlp >/dev/null 2>&1 && yt-dlp --version >/dev/null 2>&1; then
        ok_msg "System yt-dlp ready ($(command -v yt-dlp) $(yt-dlp --version | head -n 1))."
        return 0
    fi

    local asset_name=""
    case "$ARCH" in
        x86_64|amd64) asset_name="yt-dlp_linux" ;;
        aarch64|arm64) asset_name="yt-dlp_linux_aarch64" ;;
        *) asset_name="yt-dlp" ;;
    esac

    local url="https://github.com/yt-dlp/yt-dlp/releases/latest/download/${asset_name}"
    step_msg "Downloading standalone $asset_name to $BIN_DIR/yt-dlp..."
    if curl -fL --progress-bar "$url" -o "$BIN_DIR/yt-dlp.tmp"; then
        mv -f "$BIN_DIR/yt-dlp.tmp" "$BIN_DIR/yt-dlp"
        chmod +x "$BIN_DIR/yt-dlp"
        if "$BIN_DIR/yt-dlp" --version >/dev/null 2>&1; then
            ok_msg "Standalone yt-dlp installed ($("$BIN_DIR/yt-dlp" --version | head -n 1))."
            return 0
        fi
    fi
    rm -f "$BIN_DIR/yt-dlp.tmp" "$BIN_DIR/yt-dlp"
    warn_msg "Failed to install standalone yt-dlp; YouTube/SoundCloud downloads may fail."
    return 1
}

install_portable_deno() {
    local d_arch=""
    case "$ARCH" in
        x86_64|amd64) d_arch="x86_64-unknown-linux-gnu" ;;
        aarch64|arm64) d_arch="aarch64-unknown-linux-gnu" ;;
        *)
            warn_msg "No portable Deno archive for '$ARCH'; skipping."
            return 1
            ;;
    esac

    local url="https://github.com/denoland/deno/releases/latest/download/deno-${d_arch}.zip"
    local tmp_dir
    tmp_dir="$(mktemp -d)"
    TMP_FILES+=("$tmp_dir")
    step_msg "Installing portable Deno JS runtime for yt-dlp ($d_arch)..."
    if ! curl -fL --progress-bar "$url" -o "$tmp_dir/deno.zip"; then
        warn_msg "Failed to download Deno."
        return 1
    fi
    mkdir -p "$BIN_DIR"
    if command -v unzip >/dev/null 2>&1; then
        unzip -oq "$tmp_dir/deno.zip" -d "$BIN_DIR"
    elif command -v python3 >/dev/null 2>&1; then
        python3 -m zipfile -e "$tmp_dir/deno.zip" "$BIN_DIR"
    else
        warn_msg "Neither unzip nor python3 available to extract deno.zip."
        return 1
    fi
    chmod +x "$BIN_DIR/deno"
    if "$BIN_DIR/deno" --version >/dev/null 2>&1; then
        ok_msg "Portable Deno installed at $BIN_DIR/deno ($("$BIN_DIR/deno" --version | awk 'NR==1{print $2}'))."
        return 0
    fi
    rm -f "$BIN_DIR/deno"
    warn_msg "Downloaded Deno binary could not run on this CPU."
    return 1
}

ensure_silence_asset() {
    mkdir -p "$DOWNLOADS_DIR" "$SESSIONS_DIR" "$ASSETS_DIR" "$ASSETS_DIR/fonts" "$RUST_BIN_DIR" "$BIN_DIR"
    chmod 700 "$SESSIONS_DIR" 2>/dev/null || true
    if [ ! -f "$ASSETS_DIR/silence.mp3" ] && command -v ffmpeg >/dev/null 2>&1; then
        step_msg "Generating assets/silence.mp3..."
        ffmpeg -y -loglevel error -f lavfi -i anullsrc=r=48000:cl=stereo -t 1 -q:a 9 -acodec libmp3lame "$ASSETS_DIR/silence.mp3"
        ok_msg "Generated assets/silence.mp3."
    fi

    local font_target="$ASSETS_DIR/fonts/Vazirmatn-Bold.ttf"
    if [ ! -f "$font_target" ]; then
        local cand=""
        for cand in \
            "/usr/share/fonts/truetype/vazirmatn/Vazirmatn-Bold.ttf" \
            "/usr/share/fonts/vazirmatn/Vazirmatn-Bold.ttf"; do
            if [ -f "$cand" ]; then
                cp -f "$cand" "$font_target"
                ok_msg "Copied subtitle font asset ($font_target)."
                break
            fi
        done
    fi
    if [ ! -f "$font_target" ] && [ "${PKG_MGR:-}" = "apt" ]; then
        run_pkg_install fonts-vazirmatn >/dev/null 2>&1 || true
        if [ -f "/usr/share/fonts/truetype/vazirmatn/Vazirmatn-Bold.ttf" ]; then
            cp -f "/usr/share/fonts/truetype/vazirmatn/Vazirmatn-Bold.ttf" "$font_target"
            ok_msg "Installed Vazirmatn-Bold subtitle font ($font_target)."
        fi
    fi
    if [ ! -f "$font_target" ] && [ ! -f "/usr/share/fonts/truetype/vazirmatn/Vazirmatn-Bold.ttf" ]; then
        warn_msg "Vazirmatn-Bold.ttf not found in assets/fonts or system fonts; live Persian subtitles may fall back."
    fi
}

install_or_update_rust() {
    printf '\n  %s[Step 2/5] Checking Rust Toolchain & Building Native Binary%s\n' "${C_VIOLET}${C_BOLD}" "${C_RESET}"

    if [ -f "$HOME/.cargo/env" ]; then
        # shellcheck disable=SC1091
        source "$HOME/.cargo/env" || true
    fi

    if ! rust_version_ok; then
        if command -v rustup >/dev/null 2>&1; then
            step_msg "Updating Rust toolchain to stable (>= ${MIN_RUST_MAJOR}.${MIN_RUST_MINOR})..."
            rustup toolchain install stable --profile minimal
            rustup default stable
        else
            step_msg "Installing Rust toolchain via rustup..."
            curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain stable --profile minimal
            # shellcheck disable=SC1091
            [ -f "$HOME/.cargo/env" ] && source "$HOME/.cargo/env" || true
        fi
    fi

    if ! rust_version_ok; then
        err_msg "Rust >= ${MIN_RUST_MAJOR}.${MIN_RUST_MINOR} (edition 2024) is required. Found: $(rustc --version 2>/dev/null || echo 'none')."
        exit 1
    fi
    ok_msg "Rust toolchain ready ($(rustc --version | awk '{print $2}'))."
}

install_native_build_deps() {
    detect_os
    local need_build_pkgs=0
    local cmd
    for cmd in cc cmake pkg-config perl; do
        if ! command -v "$cmd" >/dev/null 2>&1; then
            need_build_pkgs=1
            break
        fi
    done
    if [ "$PKG_MGR" = "apt" ] && command -v dpkg >/dev/null 2>&1; then
        local pkg
        for pkg in build-essential libssl-dev libopus-dev zlib1g-dev clang; do
            if ! dpkg -s "$pkg" >/dev/null 2>&1; then
                need_build_pkgs=1
                break
            fi
        done
    fi
    [ "$need_build_pkgs" -eq 0 ] && return 0

    step_msg "Installing native Rust/C build dependencies via $PKG_MGR..."
    case "$PKG_MGR" in
        apt)
            run_pkg_install build-essential pkg-config cmake clang perl git \
                libssl-dev libopus-dev zlib1g-dev ca-certificates
            ;;
        dnf|yum)
            $SUDO "$PKG_MGR" install -y -q gcc gcc-c++ make pkgconfig cmake clang perl git \
                openssl-devel opus-devel zlib-devel ca-certificates
            ;;
        pacman)
            run_pkg_install base-devel pkgconf cmake clang perl git openssl opus zlib ca-certificates
            ;;
        *)
            err_msg "Unsupported package manager for build dependencies. Install cc, cmake, pkg-config, clang, libssl-dev, libopus-dev manually."
            return 1
            ;;
    esac
}

try_install_prebuilt_release() {
    detect_os
    if [ "$ARCH" != "x86_64" ] && [ "$ARCH" != "amd64" ]; then
        return 1
    fi
    if [ "$AVX_OK" -eq 0 ]; then
        warn_msg "CPU lacks AVX; skipping prebuilt x86_64 archive and compiling natively."
        return 1
    fi

    local asset_url="https://github.com/${REPO_SLUG}/releases/latest/download/music-player-bot-linux-x86_64.tar.gz"
    local sums_url="https://github.com/${REPO_SLUG}/releases/latest/download/SHA256SUMS.txt"
    local tmp_dir
    tmp_dir="$(mktemp -d)"
    TMP_FILES+=("$tmp_dir")

    printf '\n  %s[Step 2/5] Installing Native Rust Binary%s\n' "${C_VIOLET}${C_BOLD}" "${C_RESET}"
    step_msg "Downloading prebuilt Rust release binary (music-player-bot-linux-x86_64.tar.gz)..."
    if ! curl -fL --progress-bar "$asset_url" -o "$tmp_dir/bot.tar.gz"; then
        warn_msg "Could not download prebuilt binary; falling back to source build."
        return 1
    fi

    if curl -fsSL "$sums_url" -o "$tmp_dir/SHA256SUMS.txt" 2>/dev/null && command -v sha256sum >/dev/null 2>&1; then
        local expected actual
        expected="$(awk '/music-player-bot-linux-x86_64\.tar\.gz/{print $1; exit}' "$tmp_dir/SHA256SUMS.txt")"
        actual="$(sha256sum "$tmp_dir/bot.tar.gz" | awk '{print $1}')"
        if [ -n "$expected" ] && [ "$expected" != "$actual" ]; then
            warn_msg "Release checksum mismatch; falling back to source build."
            return 1
        fi
    fi

    if ! tar -xzf "$tmp_dir/bot.tar.gz" -C "$tmp_dir" || [ ! -f "$tmp_dir/music-player-bot" ]; then
        warn_msg "Prebuilt archive extraction failed; falling back to source build."
        return 1
    fi

    mkdir -p "$RUST_BIN_DIR"
    chmod 755 "$tmp_dir/music-player-bot"
    if ! "$tmp_dir/music-player-bot" --version >/dev/null 2>&1; then
        warn_msg "Prebuilt binary could not execute on this host (glibc/CPU mismatch); falling back to source build."
        return 1
    fi

    mv -f "$tmp_dir/music-player-bot" "${RUST_BIN}.tmp"
    chmod 755 "${RUST_BIN}.tmp"
    mv -f "${RUST_BIN}.tmp" "$RUST_BIN"
    ok_msg "Installed verified prebuilt Rust binary ($("$RUST_BIN" --version 2>/dev/null || echo 'ready'))."
    return 0
}

obtain_rust_binary() {
    local prefer_prebuilt="${1:-1}"
    if [ "$prefer_prebuilt" -eq 1 ] && [ "${FORCE_SOURCE_BUILD:-0}" != "1" ]; then
        if try_install_prebuilt_release; then
            return 0
        fi
    fi
    install_native_build_deps
    build_rust_binary 0
}

fetch_main_commit_sha() {
    local json="" sha=""
    json="$(curl -fsSL --max-time 6 -H "Accept: application/vnd.github+json" -H "User-Agent: SpectorMusicBot-RustUpdater" \
        "https://api.github.com/repos/${REPO_SLUG}/commits/main" 2>/dev/null || true)"
    if [ -n "$json" ]; then
        sha="$(json_extract_field "$json" "sha")"
        [ -n "$sha" ] && printf '%s' "${sha:0:7}"
    fi
}

rust_tree_hash() {
    if ! command -v sha256sum >/dev/null 2>&1 || [ ! -d "$RUST_APP_DIR/src" ]; then
        printf 'missing'
        return 0
    fi
    {
        [ -f "$RUST_APP_DIR/Cargo.toml" ] && sha256sum "$RUST_APP_DIR/Cargo.toml"
        [ -f "$RUST_APP_DIR/Cargo.lock" ] && sha256sum "$RUST_APP_DIR/Cargo.lock"
        [ -f "$RUST_DIR/tgcalls/Cargo.toml" ] && sha256sum "$RUST_DIR/tgcalls/Cargo.toml"
        [ -f "$RUST_DIR/tgcalls/Cargo.lock" ] && sha256sum "$RUST_DIR/tgcalls/Cargo.lock"
        find "$RUST_APP_DIR/src" "$RUST_DIR/tgcalls/src" -type f 2>/dev/null | LC_ALL=C sort | xargs -r sha256sum
        [ -f "$RUST_DIR/tgcalls/getifaddrs_shim.c" ] && sha256sum "$RUST_DIR/tgcalls/getifaddrs_shim.c"
    } 2>/dev/null | sha256sum | awk '{print $1}'
}

sync_repo_tree_preserve_data() {
    local target="$1"
    detect_os
    if ! command -v curl >/dev/null 2>&1 && ! command -v git >/dev/null 2>&1; then
        run_pkg_install curl git tar ca-certificates
    fi

    if [ -d "$target/.git" ] && command -v git >/dev/null 2>&1; then
        step_msg "Syncing existing repository in $target with origin/main..."
        local dirty=""
        dirty="$(git -C "$target" -c core.fileMode=false status --porcelain --untracked-files=no 2>/dev/null || true)"
        if [ -n "$dirty" ]; then
            git -C "$target" -c core.fileMode=false stash push -m "spector-auto-upgrade-$(date +%Y%m%d-%H%M%S)" >/dev/null 2>&1 || true
        fi
        if git -C "$target" fetch "$REPO_URL" main --tags --force </dev/null >/dev/null 2>&1; then
            if git -C "$target" -c core.fileMode=false checkout -B main FETCH_HEAD </dev/null >/dev/null 2>&1; then
                chmod +x "$target/install.sh"
                git -C "$target" rev-parse --short HEAD > "$target/.spector_commit" 2>/dev/null || true
                return 0
            fi
        fi
    fi

    if ! command -v curl >/dev/null 2>&1; then
        run_pkg_install curl tar ca-certificates
    fi
    local tmp_dir extracted_dir
    tmp_dir="$(mktemp -d)"
    TMP_FILES+=("$tmp_dir")
    step_msg "Downloading latest repository files into $target (keeping .env, sessions, .mongo)..."
    curl -fsSL "$ARCHIVE_MAIN_URL" -o "$tmp_dir/repo.tar.gz"
    tar -xzf "$tmp_dir/repo.tar.gz" -C "$tmp_dir"
    extracted_dir="$(find "$tmp_dir" -mindepth 1 -maxdepth 1 -type d -print -quit)"
    if [ -z "$extracted_dir" ] || [ ! -f "$extracted_dir/install.sh" ]; then
        err_msg "Failed to download repository archive from $ARCHIVE_MAIN_URL."
        return 1
    fi

    mkdir -p "$target"
    local f
    for f in install.sh README.md LICENSE VERSION .gitignore; do
        [ -f "$extracted_dir/$f" ] && cp -f "$extracted_dir/$f" "$target/$f"
    done
    if [ -d "$extracted_dir/assets" ]; then
        mkdir -p "$target/assets"
        cp -rf "$extracted_dir/assets/." "$target/assets/"
    fi
    if [ -d "$extracted_dir/rust" ]; then
        mkdir -p "$target/rust"
        for f in app tgcalls; do
            if [ -d "$extracted_dir/rust/$f" ]; then
                if [ "$f" = "app" ] && [ -d "$target/rust/app" ]; then
                    rm -rf "$target/rust/app/src"
                    cp -rf "$extracted_dir/rust/app/src" "$target/rust/app/src"
                    cp -f "$extracted_dir/rust/app/Cargo.toml" "$target/rust/app/Cargo.toml"
                    [ -f "$extracted_dir/rust/app/Cargo.lock" ] && cp -f "$extracted_dir/rust/app/Cargo.lock" "$target/rust/app/Cargo.lock"
                else
                    rm -rf "$target/rust/$f.old"
                    [ -d "$target/rust/$f" ] && mv "$target/rust/$f" "$target/rust/$f.old"
                    cp -rf "$extracted_dir/rust/$f" "$target/rust/$f"
                    rm -rf "$target/rust/$f.old"
                fi
            fi
        done
    fi
    local remote_sha=""
    remote_sha="$(fetch_main_commit_sha || true)"
    [ -n "$remote_sha" ] && printf '%s\n' "$remote_sha" > "$target/.spector_commit"
    chmod +x "$target/install.sh"
    return 0
}

build_rust_binary() {
    local skip_if_present="${1:-0}"
    if [ "$skip_if_present" -eq 1 ] && [ -x "$RUST_BIN" ]; then
        ok_msg "Using existing Rust binary at $RUST_BIN."
        return 0
    fi
    if [ ! -f "$RUST_APP_DIR/Cargo.toml" ]; then
        step_msg "Rust source not present locally; fetching latest source from GitHub..."
        if ! sync_repo_tree_preserve_data "$BOT_DIR" || [ ! -f "$RUST_APP_DIR/Cargo.toml" ]; then
            err_msg "Rust source not found at $RUST_APP_DIR/Cargo.toml."
            return 1
        fi
    fi

    install_native_build_deps
    install_or_update_rust
    mkdir -p "$RUST_BIN_DIR"
    step_msg "Compiling Rust release binary (first build takes several minutes)..."
    local cargo_args=(build --release)
    if [ -f "$RUST_APP_DIR/Cargo.lock" ]; then
        cargo_args=(build --release --locked)
    fi

    if ! (cd "$RUST_APP_DIR" && cargo "${cargo_args[@]}"); then
        if [ -f "$RUST_APP_DIR/Cargo.lock" ]; then
            warn_msg "--locked build failed; retrying unlocked release build..."
            (cd "$RUST_APP_DIR" && cargo build --release)
        else
            err_msg "Cargo release build failed."
            exit 1
        fi
    fi

    if [ ! -x "$RUST_CARGO_OUT" ]; then
        err_msg "Expected release binary missing at $RUST_CARGO_OUT."
        exit 1
    fi
    cp -f "$RUST_CARGO_OUT" "${RUST_BIN}.tmp"
    chmod 755 "${RUST_BIN}.tmp"
    mv -f "${RUST_BIN}.tmp" "$RUST_BIN"
    ok_msg "Compiled & installed binary: $RUST_BIN ($(du -h "$RUST_BIN" | awk '{print $1}'))"
}

# ------------------------------------------------------------------------------
# Portable MongoDB Setup (AVX & non-AVX)
# ------------------------------------------------------------------------------
install_portable_mongodb() {
    detect_os
    if [ -x "$MONGO_DIR/bin/mongod" ] && "$MONGO_DIR/bin/mongod" --version >/dev/null 2>&1; then
        ok_msg "Portable MongoDB already installed in .mongo/bin/mongod."
        return 0
    fi

    local candidates=() mongo_ver="8.0.4"
    if [ "$ARCH" = "x86_64" ] || [ "$ARCH" = "amd64" ]; then
        ARCH="x86_64"
        if [ "$AVX_OK" -eq 0 ]; then
            warn_msg "CPU lacks AVX; selecting MongoDB 4.4.29 (compatible without AVX)."
            mongo_ver="4.4.29"
            candidates=("ubuntu2004" "debian10")
        else
            case "$OS_ID" in
                ubuntu)
                    if [[ "$OS_VERSION" == 24.* ]]; then
                        candidates=("ubuntu2404" "ubuntu2204" "debian12")
                    elif [[ "$OS_VERSION" == 22.* ]]; then
                        candidates=("ubuntu2204" "ubuntu2404" "debian12")
                    else
                        candidates=("ubuntu2204" "ubuntu2004" "debian12")
                    fi
                    ;;
                debian) candidates=("debian12" "ubuntu2404" "ubuntu2204") ;;
                *)      candidates=("debian12" "ubuntu2404" "ubuntu2204") ;;
            esac
        fi
    elif [ "$ARCH" = "aarch64" ] || [ "$ARCH" = "arm64" ]; then
        ARCH="aarch64"
        candidates=("ubuntu2404" "ubuntu2204")
    else
        err_msg "Unsupported CPU architecture '$ARCH' for portable MongoDB download."
        return 1
    fi

    local chosen_url="" distro_tag url code
    for distro_tag in "${candidates[@]}"; do
        url="https://fastdl.mongodb.org/linux/mongodb-linux-${ARCH}-${distro_tag}-${mongo_ver}.tgz"
        code="$(curl -sIo /dev/null -w "%{http_code}" "$url" || true)"
        if [ "$code" = "200" ]; then
            chosen_url="$url"
            break
        fi
    done

    if [ -z "$chosen_url" ]; then
        err_msg "Could not find a matching MongoDB $mongo_ver archive for $ARCH."
        return 1
    fi

    local tmp_dir extracted_dir
    tmp_dir="$(mktemp -d)"
    TMP_FILES+=("$tmp_dir")
    step_msg "Downloading portable MongoDB $mongo_ver ($ARCH)..."
    curl -fL --progress-bar "$chosen_url" -o "$tmp_dir/mongo.tgz"
    step_msg "Extracting MongoDB binaries..."
    tar -xzf "$tmp_dir/mongo.tgz" -C "$tmp_dir"
    extracted_dir="$(find "$tmp_dir" -mindepth 1 -maxdepth 1 -type d -name 'mongodb-*' -print -quit)"
    if [ -z "$extracted_dir" ] || [ ! -x "$extracted_dir/bin/mongod" ]; then
        err_msg "MongoDB extraction failed."
        return 1
    fi

    mkdir -p "$MONGO_DIR/data"
    rm -rf "$MONGO_DIR/bin"
    cp -r "$extracted_dir/bin" "$MONGO_DIR/bin"
    cp -f "$extracted_dir/LICENSE-Community.txt" "$extracted_dir/MPL-2" "$extracted_dir/README" "$extracted_dir/THIRD-PARTY-NOTICES" "$MONGO_DIR/" 2>/dev/null || true
    chmod +x "$MONGO_DIR/bin/"*
    "$MONGO_DIR/bin/mongod" --version >/dev/null 2>&1
    ok_msg "Portable MongoDB $mongo_ver installed at $MONGO_DIR/bin/mongod."
}

ensure_local_mongo_running() {
    if check_local_mongo_tcp; then
        ok_msg "Local MongoDB is responding on 127.0.0.1:27017."
        return 0
    fi

    local mongod_bin=""
    if [ -x "$MONGO_DIR/bin/mongod" ]; then
        mongod_bin="$MONGO_DIR/bin/mongod"
    elif command -v mongod >/dev/null 2>&1; then
        mongod_bin="$(command -v mongod)"
    else
        install_portable_mongodb
        mongod_bin="$MONGO_DIR/bin/mongod"
    fi

    mkdir -p "$MONGO_DIR/data"
    step_msg "Starting local MongoDB daemon..."
    setsid -f "$mongod_bin" \
        --dbpath "$MONGO_DIR/data" \
        --bind_ip 127.0.0.1 \
        --port 27017 \
        --logpath "$MONGO_DIR/mongod.log" </dev/null >/dev/null 2>&1

    local i
    for i in $(seq 1 30); do
        if check_local_mongo_tcp; then
            ok_msg "Local MongoDB started and listening on 127.0.0.1:27017."
            return 0
        fi
        sleep 0.5
    done

    err_msg "MongoDB failed to start on 127.0.0.1:27017. Recent log:"
    tail -n 20 "$MONGO_DIR/mongod.log" 2>/dev/null || true
    return 1
}

# ------------------------------------------------------------------------------
# Launcher & Configuration Writer (.env + start_bot_rust.sh + start_bot.sh)
# ------------------------------------------------------------------------------
write_env_file() {
    local api_id="$1" api_hash="$2" bot_token="$3" sudo_id="$4"
    local mongo_uri="$5" helper_username="$6" log_group_id="$7"
    local default_cover_url="$8" session_string="$9"
    local cinema_cache_chat_id="${10:-}"
    local cinema_relay_url="${11:-}"
    local movra_api_url="${12:-}"
    local movra_license_key="${13:-}"
    local max_concurrent_video_vc="${14:-}"

    local tmp_env
    tmp_env="$(mktemp)"
    cat > "$tmp_env" <<EOF
# SpectorDev MusicPlayerBot (Rust) Environment Configuration
API_ID="$(printf '%s' "$api_id" | sed 's/"/\\"/g')"
API_HASH="$(printf '%s' "$api_hash" | sed 's/"/\\"/g')"
BOT_TOKEN="$(printf '%s' "$bot_token" | sed 's/"/\\"/g')"
SUDO_ID="$(printf '%s' "$sudo_id" | sed 's/"/\\"/g')"
MONGO_DB_URI="$(printf '%s' "$mongo_uri" | sed 's/"/\\"/g')"
HELPER_USERNAME="$(printf '%s' "$helper_username" | sed 's/"/\\"/g')"
LOG_GROUP_ID="$(printf '%s' "$log_group_id" | sed 's/"/\\"/g')"
DEFAULT_COVER_URL="$(printf '%s' "$default_cover_url" | sed 's/"/\\"/g')"
SESSION_STRING="$(printf '%s' "$session_string" | sed 's/"/\\"/g')"
CINEMA_CACHE_CHAT_ID="$(printf '%s' "$cinema_cache_chat_id" | sed 's/"/\\"/g')"
EOF
    [ -n "$cinema_relay_url" ] && printf 'CINEMA_RELAY_URL="%s"\n' "$(printf '%s' "$cinema_relay_url" | sed 's/"/\\"/g')" >> "$tmp_env"
    [ -n "$movra_api_url" ] && printf 'MOVRA_API_URL="%s"\n' "$(printf '%s' "$movra_api_url" | sed 's/"/\\"/g')" >> "$tmp_env"
    [ -n "$movra_license_key" ] && printf 'MOVRA_LICENSE_KEY="%s"\n' "$(printf '%s' "$movra_license_key" | sed 's/"/\\"/g')" >> "$tmp_env"
    [ -n "$max_concurrent_video_vc" ] && printf 'MAX_CONCURRENT_VIDEO_VC="%s"\n' "$(printf '%s' "$max_concurrent_video_vc" | sed 's/"/\\"/g')" >> "$tmp_env"
    chmod 600 "$tmp_env"
    mv -f "$tmp_env" "$ENV_FILE"
    ok_msg "Saved encrypted-permission config at $ENV_FILE (0600)."
}

write_launchers() {
    local force_overwrite="${1:-0}"

    if [ "$force_overwrite" -eq 0 ] && has_vault_launcher; then
        ok_msg "Preserving existing OpenBot Vault launcher at $START_RUST_SCRIPT."
        return 0
    fi

    cat > "$START_RUST_SCRIPT" <<'SH'
#!/usr/bin/env bash
set -euo pipefail

BOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
export PATH="$BOT_DIR/.bin:$HOME/.cargo/bin:/usr/local/bin:/usr/bin:/bin:${PATH:-}"
cd "$BOT_DIR"

if [ -f "$BOT_DIR/.env" ]; then
    set -a
    # shellcheck disable=SC1091
    source "$BOT_DIR/.env"
    set +a
fi

RUST_BIN="$BOT_DIR/rust/bin/music-player-bot"
if [ ! -x "$RUST_BIN" ]; then
    echo "Rust binary not found at $RUST_BIN. Run ./install.sh build first." >&2
    exit 1
fi

if [ "${1:-}" = "--check" ]; then
    exec "$RUST_BIN" --check
fi

MONGO_URI="${MONGO_DB_URI:-mongodb://127.0.0.1:27017}"
if [[ "$MONGO_URI" == *"127.0.0.1"* || "$MONGO_URI" == *"localhost"* ]]; then
    if ! timeout 1 bash -c 'exec 3<>/dev/tcp/127.0.0.1/27017' >/dev/null 2>&1; then
        MONGOD_BIN=""
        if [ -x "$BOT_DIR/.mongo/bin/mongod" ]; then
            MONGOD_BIN="$BOT_DIR/.mongo/bin/mongod"
        elif command -v mongod >/dev/null 2>&1; then
            MONGOD_BIN="$(command -v mongod)"
        fi
        if [ -n "$MONGOD_BIN" ]; then
            mkdir -p "$BOT_DIR/.mongo/data"
            setsid -f "$MONGOD_BIN" \
                --dbpath "$BOT_DIR/.mongo/data" \
                --bind_ip 127.0.0.1 \
                --port 27017 \
                --logpath "$BOT_DIR/.mongo/mongod.log" </dev/null >/dev/null 2>&1
            sleep 1
        fi
    fi
fi

exec "$RUST_BIN" "$@"
SH
    chmod 700 "$START_RUST_SCRIPT"

    cat > "$START_COMPAT_SCRIPT" <<'SH'
#!/usr/bin/env bash
BOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
exec "$BOT_DIR/start_bot_rust.sh" "$@"
SH
    chmod 700 "$START_COMPAT_SCRIPT"
    ok_msg "Generated Rust launcher scripts ($START_RUST_SCRIPT & $START_COMPAT_SCRIPT)."
}

verify_bot_token_live() {
    local token="$1" resp ok uname=""
    resp="$(curl -fsS --max-time 8 "https://api.telegram.org/bot${token}/getMe" 2>/dev/null || true)"
    ok="$(printf '%s' "$resp" | grep -o '"ok":true' || true)"
    if [ -z "$ok" ]; then
        return 1
    fi
    uname="$(json_extract_field "$resp" "username")"
    [ -n "$uname" ] && printf '@%s' "$uname"
    return 0
}

run_interactive_config_wizard() {
    printf '\n  %s[Step 3/5] Bot Credentials & Database Configuration%s\n\n' "${C_VIOLET}${C_BOLD}" "${C_RESET}"

    local ex_api_id ex_api_hash ex_bot_token ex_sudo_id ex_mongo ex_helper ex_log ex_cover ex_ss
    local ex_cache_chat ex_relay ex_movra_url ex_movra_key ex_max_vvc
    ex_api_id="$(read_env_var "API_ID")"
    ex_api_hash="$(read_env_var "API_HASH")"
    ex_bot_token="$(read_env_var "BOT_TOKEN")"
    ex_sudo_id="$(read_env_var "SUDO_ID")"
    ex_mongo="$(read_env_var "MONGO_DB_URI")"
    [ -n "$ex_mongo" ] || ex_mongo="mongodb://127.0.0.1:27017"
    ex_helper="$(read_env_var "HELPER_USERNAME")"
    ex_log="$(read_env_var "LOG_GROUP_ID")"
    ex_cover="$(read_env_var "DEFAULT_COVER_URL")"
    ex_ss="$(read_env_var "SESSION_STRING")"
    ex_cache_chat="$(read_env_var "CINEMA_CACHE_CHAT_ID")"
    ex_relay="$(read_env_var "CINEMA_RELAY_URL")"
    ex_movra_url="$(read_env_var "MOVRA_API_URL")"
    ex_movra_key="$(read_env_var "MOVRA_LICENSE_KEY")"
    ex_max_vvc="$(read_env_var "MAX_CONCURRENT_VIDEO_VC")"

    local api_id api_hash bot_token sudo_id mongo_uri helper_username log_group_id default_cover_url session_string cinema_cache_chat_id

    while :; do
        if ! prompt_input "Telegram API_ID (from my.telegram.org)" "$ex_api_id" api_id; then
            err_msg "No interactive input available for API_ID."
            return 1
        fi
        if [[ "$api_id" =~ ^[0-9]+$ ]] && [ "$api_id" -gt 0 ]; then
            break
        fi
        err_msg "API_ID must be a positive integer."
    done

    while :; do
        if ! prompt_input "Telegram API_HASH" "$ex_api_hash" api_hash 1; then
            err_msg "No interactive input available for API_HASH."
            return 1
        fi
        if [ "${#api_hash}" -ge 16 ]; then
            break
        fi
        err_msg "API_HASH looks too short."
    done

    while :; do
        if ! prompt_input "Bot Token (from @BotFather)" "$ex_bot_token" bot_token 1; then
            err_msg "No interactive input available for BOT_TOKEN."
            return 1
        fi
        if [[ "$bot_token" == *:* ]]; then
            step_msg "Verifying Bot Token with Telegram..."
            local bot_at=""
            if bot_at="$(verify_bot_token_live "$bot_token")"; then
                ok_msg "Bot Token valid (${bot_at:-verified})."
                break
            else
                warn_msg "Could not verify Bot Token online (network or wrong token)."
                if prompt_confirm "Keep this token anyway?" "N"; then
                    break
                fi
            fi
        else
            err_msg "Invalid Bot Token format (must contain ':')."
        fi
    done

    while :; do
        if ! prompt_input "Owner / God Numeric Telegram User ID (SUDO_ID)" "$ex_sudo_id" sudo_id; then
            err_msg "No interactive input available for SUDO_ID."
            return 1
        fi
        if [[ "$sudo_id" =~ ^-?[0-9]+$ ]] && [ "$sudo_id" != "0" ]; then
            break
        fi
        err_msg "SUDO_ID must be a valid numeric Telegram ID."
    done

    printf '\n'
    if prompt_confirm "Use built-in portable Local MongoDB (127.0.0.1:27017)?" "Y"; then
        mongo_uri="mongodb://127.0.0.1:27017"
        ensure_local_mongo_running
    else
        while :; do
            prompt_input "MongoDB Connection URI (mongodb://... or mongodb+srv://...)" "$ex_mongo" mongo_uri
            if [[ "$mongo_uri" == mongodb://* || "$mongo_uri" == mongodb+srv://* ]]; then
                break
            fi
            err_msg "URI must start with mongodb:// or mongodb+srv://"
        done
    fi

    printf '\n'
    prompt_input "Default Helper @username (optional, auto-detected on login)" "$ex_helper" helper_username
    prompt_input "Log Group ID (e.g. -100... or blank)" "$ex_log" log_group_id
    prompt_input "Default Player Cover Image/GIF URL (optional HTTPS URL)" "$ex_cover" default_cover_url
    prompt_input "Media Cache Archive Channel ID (optional -100..., also editable live via 'پنل کش')" "$ex_cache_chat" cinema_cache_chat_id
    session_string="$ex_ss"

    write_env_file "$api_id" "$api_hash" "$bot_token" "$sudo_id" "$mongo_uri" \
        "$helper_username" "$log_group_id" "$default_cover_url" "$session_string" \
        "$cinema_cache_chat_id" "$ex_relay" "$ex_movra_url" "$ex_movra_key" "$ex_max_vvc"
    write_launchers 0
}

run_helper_login_wizard() {
    printf '\n  %s[Step 4/5] Helper Assistant Account Login (MTProto)%s\n\n' "${C_VIOLET}${C_BOLD}" "${C_RESET}"
    load_runtime_env

    if [ ! -x "$RUST_BIN" ]; then
        err_msg "Rust binary is missing at $RUST_BIN."
        return 1
    fi

    step_msg "Note: You can also log in & manage multiple helpers live inside Telegram"
    step_msg "      under Owner Panel -> Helper Management after bot startup!"
    printf '\n'

    local existing_ok=0
    if [ -f "$SESSIONS_DIR/HelperSession.ferogram.session" ] || [ -f "$SESSIONS_DIR/HelperSession.session" ] || [ -n "${SESSION_STRING:-}" ]; then
        step_msg "Checking existing helper session..."
        if "$START_RUST_SCRIPT" --verify-helper 2>/dev/null || "$RUST_BIN" --verify-helper 2>/dev/null; then
            existing_ok=1
            ok_msg "Existing helper session verified and active!"
            if ! prompt_confirm "Re-login or replace the primary helper session?" "N"; then
                return 0
            fi
        else
            warn_msg "Existing helper session failed verification or expired."
        fi
    fi

    printf '    %s1.%s Interactive Telegram Phone + OTP + 2FA Login (recommended)\n' "${C_CYAN}${C_BOLD}" "$C_RESET"
    printf '    %s2.%s Import Session String (ferogram / Pyrogram v1/v2 / Telethon)\n' "${C_CYAN}${C_BOLD}" "$C_RESET"
    printf '    %s3.%s Skip for now (add helpers later inside Telegram Owner Panel)\n\n' "${C_CYAN}${C_BOLD}" "$C_RESET"

    local choice=""
    prompt_input "Select option [1/2/3]" "1" choice
    case "$choice" in
        1)
            local login_out rc=0
            load_runtime_env
            if has_vault_launcher; then
                "$START_RUST_SCRIPT" --login-helper || rc=$?
            else
                "$RUST_BIN" --login-helper || rc=$?
            fi
            if [ "$rc" -eq 0 ]; then
                ok_msg "Helper account logged in and saved to sessions/HelperSession.ferogram.session."
                local verify_line=""
                if has_vault_launcher; then
                    verify_line="$("$START_RUST_SCRIPT" --verify-helper 2>/dev/null | grep 'HELPER_VERIFY_OK' | head -n 1 || true)"
                else
                    verify_line="$("$RUST_BIN" --verify-helper 2>/dev/null | grep 'HELPER_VERIFY_OK' | head -n 1 || true)"
                fi
                if [ -n "$verify_line" ]; then
                    local detected_uname
                    detected_uname="$(printf '%s' "$verify_line" | sed -n 's/.*username=\([^ ]*\).*/\1/p')"
                    if [ -n "$detected_uname" ] && [ -f "$ENV_FILE" ]; then
                        local cur_u
                        cur_u="$(read_env_var "HELPER_USERNAME")"
                        if [ -z "$cur_u" ]; then
                            update_env_key "HELPER_USERNAME" "$detected_uname"
                            ok_msg "Updated HELPER_USERNAME=$detected_uname in .env."
                        fi
                    fi
                fi
            else
                warn_msg "Helper terminal login did not complete. You can retry './install.sh session' or add inside Telegram."
            fi
            ;;
        2)
            local ss=""
            prompt_input "Paste Session String" "" ss 1
            if [ -n "$ss" ] && [ -f "$ENV_FILE" ]; then
                update_env_key "SESSION_STRING" "$ss"
                load_runtime_env
                if "$RUST_BIN" --verify-helper; then
                    ok_msg "Session String verified and converted cleanly!"
                else
                    warn_msg "Session String verification failed; check string or retry."
                fi
            fi
            ;;
        3|*)
            ok_msg "Skipped terminal helper login. Add helpers anytime via Owner Panel in Telegram."
            ;;
    esac
    return 0
}

update_env_key() {
    local key="$1" val="$2"
    [ -f "$ENV_FILE" ] || return 0
    local tmp_f escaped
    tmp_f="$(mktemp)"
    escaped="$(printf '%s' "$val" | sed 's/\\/\\\\/g; s/"/\\"/g')"
    if grep -qE "^(export[[:space:]]+)?${key}=" "$ENV_FILE"; then
        awk -v k="$key" -v v="\"$escaped\"" '
            $0 ~ "^(export[[:space:]]+)?" k "=" { print k "=" v; next }
            { print }
        ' "$ENV_FILE" > "$tmp_f"
    else
        cp "$ENV_FILE" "$tmp_f"
        printf '%s="%s"\n' "$key" "$escaped" >> "$tmp_f"
    fi
    chmod 600 "$tmp_f"
    mv -f "$tmp_f" "$ENV_FILE"
}

run_preflight_check() {
    printf '\n  %s[Step 5/5] Verifying Binary, Database, Sessions & Media Stack%s\n' "${C_VIOLET}${C_BOLD}" "${C_RESET}"
    load_runtime_env
    ensure_silence_asset
    local mongo_uri="${MONGO_DB_URI:-}"
    if is_local_mongo_uri "$mongo_uri"; then
        ensure_local_mongo_running || true
    fi
    if [ -f "$ASSETS_DIR/fonts/Vazirmatn-Bold.ttf" ] || [ -f "/usr/share/fonts/truetype/vazirmatn/Vazirmatn-Bold.ttf" ]; then
        ok_msg "Subtitle font ready (Vazirmatn-Bold)."
    else
        warn_msg "Subtitle font missing; run update or place Vazirmatn-Bold.ttf in assets/fonts/."
    fi
    if [ -x "$START_RUST_SCRIPT" ]; then
        if "$START_RUST_SCRIPT" --check; then
            ok_msg "Pre-flight check passed!"
            return 0
        fi
    elif [ -x "$RUST_BIN" ]; then
        if "$RUST_BIN" --check; then
            ok_msg "Pre-flight check passed!"
            return 0
        fi
    fi
    warn_msg "Pre-flight check reported issues; review messages above."
    return 1
}

# ------------------------------------------------------------------------------
# Bot Lifecycle Management & systemd Service
# ------------------------------------------------------------------------------
start_bot() {
    if is_bot_running; then
        ok_msg "Bot is already running (PID: $(get_bot_pids))."
        return 0
    fi
    if [ ! -x "$RUST_BIN" ]; then
        err_msg "Rust binary missing at $RUST_BIN. Run './install.sh build' first."
        return 1
    fi
    if [ ! -x "$START_RUST_SCRIPT" ]; then
        err_msg "Launcher missing at $START_RUST_SCRIPT. Run './install.sh setup' first."
        return 1
    fi

    if command -v systemctl >/dev/null 2>&1 && [ -f "$SERVICE_FILE" ]; then
        step_msg "Starting systemd service $SERVICE_NAME..."
        $SUDO systemctl start "$SERVICE_NAME"
        sleep 2
        if systemctl is-active --quiet "$SERVICE_NAME"; then
            ok_msg "Service $SERVICE_NAME started successfully."
            return 0
        fi
        err_msg "Service failed to stay active. Check: journalctl -u $SERVICE_NAME -n 40"
        return 1
    fi

    load_runtime_env
    if is_local_mongo_uri "${MONGO_DB_URI:-}"; then
        ensure_local_mongo_running
    fi

    step_msg "Starting Rust bot in background..."
    setsid -f "$START_RUST_SCRIPT" > "$LOG_FILE" 2>&1 < /dev/null
    sleep 2
    local pids
    pids="$(get_bot_pids)"
    if [ -n "$pids" ]; then
        ok_msg "Rust bot started cleanly (PID $pids). Log: $LOG_FILE"
        return 0
    fi
    err_msg "Bot exited unexpectedly right after startup. Last log lines:"
    tail -n 25 "$LOG_FILE" 2>/dev/null || true
    return 1
}

stop_bot() {
    local stopped=0
    if command -v systemctl >/dev/null 2>&1 && { [ -f "$SERVICE_FILE" ] || systemctl is-active --quiet "$SERVICE_NAME" 2>/dev/null; }; then
        step_msg "Stopping systemd service $SERVICE_NAME..."
        $SUDO systemctl stop "$SERVICE_NAME" 2>/dev/null || true
        $SUDO systemctl kill --kill-who=all "$SERVICE_NAME" 2>/dev/null || true
        stopped=1
    fi

    local pids
    pids="$(get_bot_pids)"
    if [ -n "$pids" ]; then
        step_msg "Stopping Rust bot process ($pids)..."
        local pid
        for pid in $pids; do
            kill -TERM "$pid" 2>/dev/null || {
                [ -n "$SUDO" ] && $SUDO kill -TERM "$pid" 2>/dev/null || true
            }
        done
        local i
        for i in $(seq 1 15); do
            sleep 0.5
            [ -z "$(get_bot_pids)" ] && break
        done
        pids="$(get_bot_pids)"
        if [ -n "$pids" ]; then
            for pid in $pids; do
                kill -KILL "$pid" 2>/dev/null || {
                    [ -n "$SUDO" ] && $SUDO kill -KILL "$pid" 2>/dev/null || true
                }
            done
            sleep 0.5
        fi
        stopped=1
    fi

    if [ "$stopped" -eq 1 ]; then
        ok_msg "Rust bot stopped cleanly."
    else
        ok_msg "Bot is already stopped."
    fi
}

restart_bot() {
    stop_bot
    start_bot
}

show_logs() {
    if command -v systemctl >/dev/null 2>&1 && systemctl is-active --quiet "$SERVICE_NAME" 2>/dev/null; then
        step_msg "Showing systemd journal for $SERVICE_NAME (Ctrl+C to stop viewing logs)..."
        ( trap 'exit 0' INT; $SUDO journalctl -u "$SERVICE_NAME" -n 60 -f ) || true
    elif [ -f "$LOG_FILE" ]; then
        step_msg "Tailing $LOG_FILE (Ctrl+C to stop viewing logs)..."
        ( trap 'exit 0' INT; tail -n 60 -f "$LOG_FILE" ) || true
    else
        warn_msg "No log file found at $LOG_FILE."
    fi
}

install_systemd_service() {
    if ! command -v systemctl >/dev/null 2>&1 || [ ! -d /run/systemd/system ]; then
        warn_msg "systemd is not active on this host; skipping service installation."
        return 0
    fi
    if [ "$(id -u)" -ne 0 ] && [ -z "$SUDO" ]; then
        err_msg "Root or sudo privileges are required to install systemd unit."
        return 1
    fi

    local run_user run_group tmp_unit
    run_user="${SUDO_USER:-$(id -un)}"
    run_group="$(id -gn "$run_user" 2>/dev/null || id -gn)"
    tmp_unit="$(mktemp)"
    TMP_FILES+=("$tmp_unit")

    cat > "$tmp_unit" <<EOF
[Unit]
Description=SpectorDev MusicPlayerBot (Rust)
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=$run_user
Group=$run_group
WorkingDirectory=$BOT_DIR
Environment="PATH=$BIN_DIR:/home/$run_user/.cargo/bin:/root/.cargo/bin:/usr/local/bin:/usr/bin:/bin"
ExecStart=/bin/bash "$START_RUST_SCRIPT"
Restart=always
RestartSec=5
KillSignal=SIGINT
TimeoutStopSec=20

[Install]
WantedBy=multi-user.target
EOF

    $SUDO mv -f "$tmp_unit" "$SERVICE_FILE"
    $SUDO chmod 644 "$SERVICE_FILE"
    $SUDO systemctl daemon-reload
    $SUDO systemctl enable "$SERVICE_NAME"
    ok_msg "Installed and enabled systemd service ($SERVICE_NAME)."
}

remove_systemd_service() {
    if [ -f "$SERVICE_FILE" ]; then
        $SUDO systemctl stop "$SERVICE_NAME" 2>/dev/null || true
        $SUDO systemctl disable "$SERVICE_NAME" 2>/dev/null || true
        $SUDO systemctl kill --kill-who=all "$SERVICE_NAME" 2>/dev/null || true
        $SUDO rm -f "$SERVICE_FILE"
        $SUDO systemctl daemon-reload 2>/dev/null || true
        $SUDO systemctl reset-failed "$SERVICE_NAME" 2>/dev/null || true
        ok_msg "Removed systemd service $SERVICE_NAME."
    else
        warn_msg "Systemd service $SERVICE_NAME is not installed."
    fi
}

manage_systemd_menu() {
    if ! command -v systemctl >/dev/null 2>&1 || [ ! -d /run/systemd/system ]; then
        warn_msg "systemd is not active on this host."
        return 0
    fi
    if [ -f "$SERVICE_FILE" ]; then
        if prompt_confirm "Service '$SERVICE_NAME' exists. Remove it?" "N"; then
            remove_systemd_service
        fi
    else
        install_systemd_service
        if prompt_confirm "Start service '$SERVICE_NAME' now?" "Y"; then
            start_bot
        fi
    fi
}

# ------------------------------------------------------------------------------
# Self-Updater (Git & GitHub Tarball Archive + Rust Rebuild)
# ------------------------------------------------------------------------------
fetch_latest_release_info() {
    local json=""
    json="$(curl -fsSL --max-time 6 -H "Accept: application/vnd.github+json" -H "User-Agent: SpectorMusicBot-RustUpdater" "$RELEASES_API_URL" 2>/dev/null || true)"
    local tag="" name="" tarball=""
    if [ -n "$json" ]; then
        tag="$(json_extract_field "$json" "tag_name")"
        name="$(json_extract_field "$json" "name")"
        tarball="https://github.com/${REPO_SLUG}/archive/refs/tags/${tag}.tar.gz"
    fi
    printf '%s|%s|%s' "$tag" "$name" "$tarball"
}

post_update_cmd() {
    local was_running="${1:-0}"
    local rust_changed="${2:-1}"
    printf '\n'
    step_msg "Running post-update dependency & binary refresh..."
    install_system_prereqs

    if [ "$rust_changed" -eq 1 ] || [ ! -x "$RUST_BIN" ]; then
        local local_ver info latest_tag
        local_ver="$(get_local_version)"
        info="$(fetch_latest_release_info)"
        IFS='|' read -r latest_tag _ _ <<<"$info"
        if [ -n "$latest_tag" ] && [ "$local_ver" = "$latest_tag" ]; then
            obtain_rust_binary 1
        else
            build_rust_binary 0
        fi
    else
        ok_msg "Rust source unchanged; keeping verified binary at $RUST_BIN."
    fi

    ensure_silence_asset
    write_launchers 0
    run_preflight_check || true

    if command -v systemctl >/dev/null 2>&1 && [ -f "$SERVICE_FILE" ]; then
        install_systemd_service
    fi
    if [ "$was_running" -eq 1 ]; then
        start_bot || true
    fi
    ok_msg "Update finished cleanly (version: $(get_local_version))."
}

update_bot_cmd() {
    local assume_yes=0 check_only=0 force_update=0
    local arg
    for arg in "$@"; do
        case "$arg" in
            -y|--yes) assume_yes=1 ;;
            --check)  check_only=1 ;;
            --force)  force_update=1 ;;
        esac
    done

    print_banner
    local local_ver info latest_tag rel_name tarball_url
    local_ver="$(get_local_version)"
    step_msg "Current version: $local_ver"
    step_msg "Checking GitHub for updates ($REPO_SLUG)..."
    info="$(fetch_latest_release_info)"
    IFS='|' read -r latest_tag rel_name tarball_url <<<"$info"

    local has_git=0 local_sha="" remote_sha="" has_update=0
    if [ -d "$BOT_DIR/.git" ] && command -v git >/dev/null 2>&1; then
        has_git=1
        local_sha="$(git -C "$BOT_DIR" rev-parse --short HEAD 2>/dev/null || true)"
        if git -C "$BOT_DIR" fetch "$REPO_URL" main --tags --force </dev/null >/dev/null 2>&1; then
            remote_sha="$(git -C "$BOT_DIR" rev-parse --short FETCH_HEAD 2>/dev/null || true)"
            if [ -n "$local_sha" ] && [ -n "$remote_sha" ] && [ "$local_sha" != "$remote_sha" ]; then
                if ! git -C "$BOT_DIR" merge-base --is-ancestor FETCH_HEAD HEAD >/dev/null 2>&1; then
                    has_update=1
                fi
            fi
        else
            warn_msg "Could not fetch git remote; falling back to main archive."
        fi
    else
        [ -f "$COMMIT_FILE" ] && local_sha="$(tr -d ' \t\r\n' < "$COMMIT_FILE" 2>/dev/null || true)"
        remote_sha="$(fetch_main_commit_sha || true)"
        if [ -n "$remote_sha" ] && [ "$local_sha" != "$remote_sha" ]; then
            has_update=1
        fi
    fi

    if [ -n "$latest_tag" ] && [ "$latest_tag" != "$local_ver" ]; then
        has_update=1
    elif [ -z "$latest_tag" ] && [ -z "$remote_sha" ] && [ "$has_git" -eq 0 ]; then
        has_update=1
    fi

    [ -n "$latest_tag" ] && ok_msg "Latest GitHub tag: $latest_tag ${rel_name:+($rel_name)}"
    [ -n "$local_sha$remote_sha" ] && step_msg "Local commit: ${local_sha:-?} | Remote main: ${remote_sha:-?}"

    if [ "$has_update" -eq 0 ] && [ "$force_update" -eq 0 ]; then
        ok_msg "Already up to date ($local_ver${local_sha:+, $local_sha})."
        return 0
    fi
    if [ "$check_only" -eq 1 ]; then
        warn_msg "Update available! Run './install.sh --update' to pull & update."
        return 0
    fi
    if [ "$assume_yes" -eq 0 ] && has_tty; then
        if ! prompt_confirm "Apply update now? (keeps .env, sessions, Vault launcher & .mongo DB)" "Y"; then
            warn_msg "Update cancelled."
            return 0
        fi
    fi

    local pre_rust_hash post_rust_hash rust_changed=0
    pre_rust_hash="$(rust_tree_hash)"

    local was_running=0
    if is_bot_running; then
        was_running=1
        stop_bot
    fi

    if [ "$has_git" -eq 1 ] && [ -n "$remote_sha" ]; then
        local dirty
        dirty="$(git -C "$BOT_DIR" -c core.fileMode=false status --porcelain --untracked-files=no 2>/dev/null || true)"
        if [ -n "$dirty" ]; then
            local stash_label="spector-pre-update-$(date +%Y%m%d-%H%M%S)"
            warn_msg "Local modifications detected; stashing as $stash_label..."
            git -C "$BOT_DIR" -c core.fileMode=false stash push -m "$stash_label" >/dev/null 2>&1 || true
        fi
        step_msg "Updating source from origin/main..."
        if ! git -C "$BOT_DIR" -c core.fileMode=false checkout -B main FETCH_HEAD </dev/null >/dev/null 2>&1; then
            git -C "$BOT_DIR" -c core.fileMode=false merge --ff-only FETCH_HEAD </dev/null
        fi
        git -C "$BOT_DIR" rev-parse --short HEAD > "$COMMIT_FILE" 2>/dev/null || true
    else
        local dl_url="$ARCHIVE_MAIN_URL" tmp_dir extracted_dir
        tmp_dir="$(mktemp -d)"
        TMP_FILES+=("$tmp_dir")
        step_msg "Downloading latest main archive from GitHub..."
        if ! curl -fsSL "$dl_url" -o "$tmp_dir/update.tar.gz"; then
            if [ -n "$tarball_url" ] && curl -fsSL "$tarball_url" -o "$tmp_dir/update.tar.gz"; then
                :
            else
                err_msg "Failed to download archive from GitHub."
                [ "$was_running" -eq 1 ] && start_bot || true
                return 1
            fi
        fi
        tar -xzf "$tmp_dir/update.tar.gz" -C "$tmp_dir"
        extracted_dir="$(find "$tmp_dir" -mindepth 1 -maxdepth 1 -type d -print -quit)"
        if [ -z "$extracted_dir" ] || [ ! -d "$extracted_dir/rust/app" ]; then
            err_msg "Downloaded archive does not contain rust/app source."
            [ "$was_running" -eq 1 ] && start_bot || true
            return 1
        fi

        step_msg "Syncing updated Rust source (keeping target/, sessions/, .env, .mongo/, .bin/)..."
        local f
        for f in install.sh README.md LICENSE VERSION .gitignore; do
            [ -f "$extracted_dir/$f" ] && cp -f "$extracted_dir/$f" "$BOT_DIR/$f"
        done
        if [ -d "$extracted_dir/assets" ]; then
            mkdir -p "$BOT_DIR/assets"
            cp -rf "$extracted_dir/assets/." "$BOT_DIR/assets/"
        fi
        mkdir -p "$RUST_DIR"
        for f in app tgcalls; do
            if [ -d "$extracted_dir/rust/$f" ]; then
                mkdir -p "$RUST_DIR/$f"
                if [ "$f" = "app" ]; then
                    rm -rf "$RUST_APP_DIR/src"
                    cp -rf "$extracted_dir/rust/app/src" "$RUST_APP_DIR/src"
                    cp -f "$extracted_dir/rust/app/Cargo.toml" "$RUST_APP_DIR/Cargo.toml"
                    [ -f "$extracted_dir/rust/app/Cargo.lock" ] && cp -f "$extracted_dir/rust/app/Cargo.lock" "$RUST_APP_DIR/Cargo.lock"
                else
                    rm -rf "$RUST_DIR/$f.old"
                    [ -d "$RUST_DIR/$f" ] && mv "$RUST_DIR/$f" "$RUST_DIR/$f.old"
                    cp -rf "$extracted_dir/rust/$f" "$RUST_DIR/$f"
                    rm -rf "$RUST_DIR/$f.old"
                fi
            fi
        done
        [ -n "$remote_sha" ] && printf '%s\n' "$remote_sha" > "$COMMIT_FILE"
    fi

    post_rust_hash="$(rust_tree_hash)"
    if [ "$force_update" -eq 1 ] || [ "$pre_rust_hash" != "$post_rust_hash" ] || [ ! -x "$RUST_BIN" ]; then
        rust_changed=1
    fi

    chmod +x "$BOT_DIR/install.sh"
    exec "$BOT_DIR/install.sh" _post_update "$was_running" "$rust_changed"
}

# ------------------------------------------------------------------------------
# Full Installation, Uninstall & Interactive Control Center
# ------------------------------------------------------------------------------
full_install_flow() {
    print_banner
    print_sys_info

    local was_running=0
    if is_bot_running; then
        if prompt_confirm "Bot is currently running. Stop it before upgrading?" "Y"; then
            was_running=1
            stop_bot
        fi
    fi

    install_system_prereqs
    obtain_rust_binary 1

    if has_vault_launcher; then
        ok_msg "Vault launcher already configured; skipping plain .env wizard."
    elif [ ! -f "$ENV_FILE" ] || prompt_confirm "Configure .env bot tokens & database now?" "Y"; then
        run_interactive_config_wizard
    else
        load_runtime_env
        if is_local_mongo_uri "${MONGO_DB_URI:-}"; then
            ensure_local_mongo_running
        fi
        write_launchers 0
    fi

    run_helper_login_wizard
    run_preflight_check || true

    if command -v systemctl >/dev/null 2>&1 && [ -d /run/systemd/system ]; then
        printf '\n'
        if prompt_confirm "Install & enable systemd service ($SERVICE_NAME) for 24/7 uptime?" "Y"; then
            install_systemd_service
        fi
    fi

    printf '\n'
    if [ "$was_running" -eq 1 ] || prompt_confirm "Start the Pure Rust MusicPlayerBot now?" "Y"; then
        start_bot
    fi
}

uninstall_bot() {
    local purge_mode=0 assume_yes=0
    local arg
    for arg in "$@"; do
        case "$arg" in
            --purge|--full|--all) purge_mode=1 ;;
            -y|--yes) assume_yes=1 ;;
        esac
    done

    print_banner
    warn_msg "Target installation: $BOT_DIR"
    warn_msg "This stops bot/MongoDB processes and removes systemd unit '$SERVICE_NAME'."

    if [ "$purge_mode" -eq 0 ] && [ "$assume_yes" -eq 0 ]; then
        printf '\n'
        printf '    %s1.%s Soft Uninstall  - Stop bot & remove systemd, binary, runtime cache (.bin, target)\n' "${C_CYAN}${C_BOLD}" "$C_RESET"
        printf '                          (keeps .env, sessions/ & .mongo/ database for later reuse)\n'
        printf '    %s2.%s Full Purge      - Delete EVERYTHING including .env, sessions, .mongo DB & %s\n' "${C_RED}${C_BOLD}" "$C_RESET" "$BOT_DIR"
        printf '    %s0.%s Cancel\n\n' "${C_DIM}" "$C_RESET"

        local uchoice=""
        prompt_input "Select uninstall mode [1/2/0]" "0" uchoice
        case "$uchoice" in
            1) purge_mode=0 ;;
            2) purge_mode=1 ;;
            0|q|Q|cancel|"")
                ok_msg "Uninstall cancelled."
                return 0
                ;;
            *)
                warn_msg "Invalid choice: $uchoice. Uninstall cancelled."
                return 0
                ;;
        esac
    fi

    if [ "$assume_yes" -eq 0 ]; then
        if [ "$purge_mode" -eq 1 ]; then
            if ! prompt_confirm "PERMANENTLY DELETE $BOT_DIR (config, sessions, MongoDB data & binaries)?" "N"; then
                ok_msg "Uninstall cancelled."
                return 0
            fi
        else
            if ! prompt_confirm "Proceed with stopping service and removing runtime/binary files?" "N"; then
                ok_msg "Uninstall cancelled."
                return 0
            fi
        fi
    fi

    if [ "$purge_mode" -eq 1 ] && has_vault_launcher && [ "$assume_yes" -eq 0 ]; then
        warn_msg "OpenBot Vault launcher detected in $BOT_DIR."
        if ! prompt_confirm "Are you sure you want to delete this directory too?" "N"; then
            ok_msg "Uninstall cancelled."
            return 0
        fi
    fi

    remove_systemd_service || true

    step_msg "Stopping bot, helper and local MongoDB processes under $BOT_DIR..."
    stop_bot || true
    kill_processes_under_dir "$BOT_DIR"

    if [ "$purge_mode" -eq 1 ]; then
        step_msg "Removing entire installation directory $BOT_DIR..."
        local target_dir="$BOT_DIR"
        cd "${HOME:-/tmp}" 2>/dev/null || cd /tmp
        # Replace the running install.sh process so its open script FD is closed before rm -rf
        exec /usr/bin/env bash -c '
            set -u
            target="$1"
            sudo_cmd="$2"
            c_green="$3"
            c_cyan="$4"
            c_red="$5"
            c_bold="$6"
            c_reset="$7"

            if [ -e "$target" ]; then
                chmod -R u+rwx "$target" 2>/dev/null || true
                rm -rf "$target" 2>/dev/null || true
                if [ -e "$target" ]; then
                    sleep 0.6
                    rm -rf "$target" 2>/dev/null || true
                fi
                if [ -e "$target" ] && [ -n "$sudo_cmd" ]; then
                    $sudo_cmd chmod -R u+rwx "$target" 2>/dev/null || true
                    $sudo_cmd rm -rf "$target" 2>/dev/null || true
                fi
            fi

            if [ -e "$target" ]; then
                printf "  %s✖%s Could not completely remove %s\n" "$c_red" "$c_reset" "$target" >&2
                ls -la "$target" 2>/dev/null || true
                exit 1
            fi
            printf "  %s✔%s Complete uninstall finished. Removed %s and systemd service.\n" "$c_green" "$c_reset" "$target"
            printf "  %sℹ%s If your terminal was inside that folder, run: %scd ~%s\n" "$c_cyan" "$c_reset" "$c_bold" "$c_reset"
            exit 0
        ' _ "$target_dir" "${SUDO:-}" "$C_GREEN" "$C_CYAN" "$C_RED" "$C_BOLD" "$C_RESET"
    fi

    step_msg "Removing binary, runtime tools (.bin), downloads, build cache & launchers..."
    rm -f "$RUST_BIN" "$LOG_FILE" "${LOG_FILE}.prev" "$START_RUST_SCRIPT" "$START_COMPAT_SCRIPT" \
          "$BOT_DIR/bot.log" "$BOT_DIR/bot.log.prev" "$COMMIT_FILE"
    rm -rf "$BIN_DIR" "$DOWNLOADS_DIR" "$RUST_APP_DIR/target" "$RUST_DIR/tgcalls/target" "$BOT_DIR/.venv" "$BOT_DIR/__pycache__"

    if [ "$assume_yes" -eq 0 ] && prompt_confirm "Also delete .env, helper sessions/ and local .mongo/ database?" "N"; then
        rm -f "$ENV_FILE"
        rm -rf "$SESSIONS_DIR" "$MONGO_DIR"
        ok_msg "Removed .env, sessions/ and .mongo/."
    else
        ok_msg "Preserved .env, sessions/ and .mongo/."
    fi
    ok_msg "Soft uninstall completed cleanly."
}

interactive_menu() {
    while :; do
        print_banner
        print_sys_info

        box_top "$C_VIOLET" "Control Center (Pure Rust)"
        local m1=" 1. Full Install / Reinstall Bot + Configure All"
        local m2=" 2. Build / Rebuild Release Binary (cargo build --release)"
        local m3=" 3. Reconfigure Credentials & Database (.env)"
        local m4=" 4. Helper Account Login / Session Setup (--login-helper)"
        local m5=" 5. Start Bot       6. Stop Bot       7. Restart Bot"
        local m6=" 8. Live Logs       9. Pre-flight Check (--check)"
        local m7="10. Update Source  11. Systemd Service 12. Uninstall  0. Exit"
        box_row "$C_VIOLET" "$m1" " ${C_CYAN}${C_BOLD}1.${C_RESET} Full Install / Reinstall Bot + Configure All"
        box_row "$C_VIOLET" "$m2" " ${C_CYAN}${C_BOLD}2.${C_RESET} Build / Rebuild Release Binary (cargo build --release)"
        box_row "$C_VIOLET" "$m3" " ${C_CYAN}${C_BOLD}3.${C_RESET} Reconfigure Credentials & Database (.env)"
        box_row "$C_VIOLET" "$m4" " ${C_CYAN}${C_BOLD}4.${C_RESET} Helper Account Login / Session Setup (--login-helper)"
        box_sep "$C_VIOLET"
        box_row "$C_VIOLET" "$m5" " ${C_GREEN}${C_BOLD}5.${C_RESET} Start Bot       ${C_YELLOW}${C_BOLD}6.${C_RESET} Stop Bot       ${C_BLUE}${C_BOLD}7.${C_RESET} Restart Bot"
        box_row "$C_VIOLET" "$m6" " ${C_CYAN}${C_BOLD}8.${C_RESET} Live Logs       ${C_CYAN}${C_BOLD}9.${C_RESET} Pre-flight Check (--check)"
        box_row "$C_VIOLET" "$m7" "${C_CYAN}${C_BOLD}10.${C_RESET} Update Source  ${C_CYAN}${C_BOLD}11.${C_RESET} Systemd Service ${C_RED}${C_BOLD}12.${C_RESET} Uninstall  ${C_DIM}0. Exit${C_RESET}"
        box_bottom "$C_VIOLET"
        printf '\n'

        local opt=""
        if ! prompt_input "Select action [0-12]" "0" opt; then
            break
        fi
        case "$opt" in
            1)  full_install_flow ;;
            2)  install_system_prereqs; build_rust_binary 0 ;;
            3)  run_interactive_config_wizard ;;
            4)  run_helper_login_wizard ;;
            5)  start_bot ;;
            6)  stop_bot ;;
            7)  restart_bot ;;
            8)  show_logs ;;
            9)  run_preflight_check ;;
            10) update_bot_cmd ;;
            11) manage_systemd_menu ;;
            12) uninstall_bot ;;
            0|13|q|Q|exit|quit)
                ok_msg "Returned to shell. Manage anytime with: $BOT_DIR/install.sh"
                exit 0
                ;;
            *)  warn_msg "Invalid choice: $opt" ;;
        esac

        printf '\n'
        local next_step=""
        if use_dev_tty_input; then
            read -r -p "  Press [Enter] for menu or type 'q' to exit to shell: " next_step </dev/tty 2>/dev/null || break
        else
            read -r -p "  Press [Enter] for menu or type 'q' to exit to shell: " next_step 2>/dev/null || break
        fi
        if [[ "${next_step:-}" =~ ^[Qq]$ ]]; then
            exit 0
        fi
    done
}

usage() {
    cat <<EOF
SpectorDev MusicPlayerBot (Pure Rust) - Installer & Control Script

Usage: ./install.sh [--command | command] [options]

Commands (work both with and without --):
  (no args)              Launch interactive Control Center (or full setup on fresh host)
  --setup | --install    Install deps, setup Rust binary, configure .env, login helper
  --build                Install build deps & compile rust/bin/music-player-bot (--release)
  --reconfig             Re-run interactive .env & database wizard
  --session              Interactive terminal helper login (--login-helper / Session String)
  --check | --verify     Run pre-flight checks (--check) & verify helper session
  --status               Show system, Rust toolchain, MongoDB & bot runtime status
  --start                Start Rust bot in background (or via systemd)
  --stop                 Stop running Rust bot / systemd service
  --restart              Restart Rust bot
  --logs                 Follow live bot logs
  --service              Install or remove systemd unit ($SERVICE_NAME)
  --update               Pull updates from GitHub & refresh binary [--check] [-y] [--force]
  --uninstall            Stop bot, remove service & clean files [--purge] [-y]
  --version              Print installed bot & Rust compiler version
  -h | --help            Show this help
EOF
}

bootstrap_repo_if_needed() {
    local target="$BOT_DIR"
    if [ -f "$target/install.sh" ] && [ -f "$target/rust/app/Cargo.toml" ] && [ -f "$target/VERSION" ]; then
        return 0
    fi

    # Existing legacy installation or fresh host: upgrade/clone cleanly preserving .env, sessions & .mongo
    if [ -d "$target" ] && { [ -f "$target/main.py" ] || [ -f "$target/.env" ]; }; then
        if sync_repo_tree_preserve_data "$target"; then
            cd "$target"
            exec "$target/install.sh" "$@"
        fi
        return 0
    fi

    if sync_repo_tree_preserve_data "$target"; then
        cd "$target"
        exec "$target/install.sh" "$@"
    fi
    exit 1
}

main() {
    if [ "${1:-}" = "--" ]; then
        shift || true
    fi

    local raw_cmd="${1:-}"
    local cmd="$raw_cmd"
    local extra_args=()
    case "$raw_cmd" in
        --purge|--full|--all)
            cmd="uninstall"
            extra_args=("$raw_cmd")
            ;;
        --*)
            cmd="${raw_cmd#--}"
            ;;
    esac

    case "$cmd" in
        -h|help|version|uninstall|stop|status|logs) ;;
        *) bootstrap_repo_if_needed "$@" ;;
    esac

    shift || true
    if [ "${#extra_args[@]}" -gt 0 ]; then
        set -- "${extra_args[@]}" "$@"
    fi

    case "$cmd" in
        _post_update) post_update_cmd "${1:-0}" "${2:-1}" ;;
        setup|install) full_install_flow ;;
        build)
            print_banner
            install_system_prereqs
            build_rust_binary 0
            ;;
        reconfig|config)
            print_banner
            run_interactive_config_wizard
            ;;
        session|login-helper)
            print_banner
            run_helper_login_wizard
            ;;
        check|verify)
            print_banner
            run_preflight_check
            load_runtime_env
            [ -x "$RUST_BIN" ] && "$RUST_BIN" --verify-helper || true
            ;;
        status)
            print_banner
            print_sys_info
            ;;
        start)   start_bot ;;
        stop)    stop_bot ;;
        restart) restart_bot ;;
        logs)    show_logs ;;
        service) manage_systemd_menu ;;
        update)  update_bot_cmd "$@" ;;
        uninstall) uninstall_bot "$@" ;;
        version)
            printf 'MusicPlayerBot %s (Rust)\n' "$(get_local_version)"
            command -v rustc >/dev/null 2>&1 && rustc --version || true
            ;;
        -h|help) usage ;;
        "")
            if [ "$SCRIPT_STDIN_PIPED" -eq 1 ] && ! has_tty; then
                print_sys_info
                usage
                return 0
            fi
            if [ "$SCRIPT_STDIN_PIPED" -eq 0 ] && [ ! -t 0 ] && [ -e /dev/stdin ] && [ ! -p /dev/stdin ] && [ ! -s /dev/stdin ]; then
                print_sys_info
                usage
                return 0
            fi
            if [ ! -x "$RUST_BIN" ] || { [ ! -f "$ENV_FILE" ] && ! has_vault_launcher; }; then
                full_install_flow
                printf '\n'
                ok_msg "Setup complete! Open control center anytime: $BOT_DIR/install.sh"
                ok_msg "Useful commands: ./install.sh --status | ./install.sh --logs | ./install.sh --restart"
                return 0
            fi
            interactive_menu
            ;;
        *)
            err_msg "Unknown command: $raw_cmd"
            usage
            exit 1
            ;;
    esac
}

main "$@"
