#!/usr/bin/env bash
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

set -euo pipefail

export LC_ALL="${LC_ALL:-C.UTF-8}" 2>/dev/null || true

REPO_SLUG="SpectorDev-official/Telegram-Bot-Spector-Music"
REPO_URL="https://github.com/${REPO_SLUG}.git"
RELEASES_API_URL="https://api.github.com/repos/${REPO_SLUG}/releases/latest"
RELEASES_WEB_URL="https://github.com/${REPO_SLUG}/releases/latest"
RAW_INSTALL_URL="https://raw.githubusercontent.com/${REPO_SLUG}/main/install.sh"
ARCHIVE_MAIN_URL="https://github.com/${REPO_SLUG}/archive/refs/heads/main.tar.gz"
SERVICE_NAME="spector-musicbot"
SERVICE_FILE="/etc/systemd/system/${SERVICE_NAME}.service"
BOT_DIR=""
VENV_DIR=""
BIN_DIR=""
ENV_FILE=""
START_SCRIPT=""
LOG_FILE=""
MONGO_DIR=""
SESSIONS_DIR=""
ASSETS_DIR=""
DOWNLOADS_DIR=""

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
    C_GRAY=$'\033[38;5;244m'
else
    C_RESET="" C_BOLD="" C_DIM="" C_CYAN="" C_BLUE="" C_VIOLET="" C_GREEN="" C_YELLOW="" C_RED="" C_GRAY=""
fi

SUDO=""
if [ "$(id -u)" -ne 0 ]; then
    if command -v sudo >/dev/null 2>&1; then
        SUDO="sudo"
    fi
fi

TMP_FILES=()
cleanup() {
    for f in "${TMP_FILES[@]:-}"; do
        rm -rf "$f" >/dev/null 2>&1 || true
    done
}
trap cleanup EXIT

clear_screen() {
    if [ -t 1 ] && [ "${TERM:-dumb}" != "dumb" ]; then
        printf '\033[2J\033[H'
    fi
}

box_row() {
    local border_color="$1"
    local plain_text="$2"
    local styled_text="$3"
    local inner_w=64
    local len="${#plain_text}"
    local pad=$((inner_w - len))
    if [ "$pad" -lt 0 ]; then
        pad=0
    fi
    local spaces
    spaces="$(printf '%*s' "$pad" '')"
    printf '  %s│%s %s%s %s│%s\n' "$border_color" "$C_RESET" "$styled_text" "$spaces" "$border_color" "$C_RESET"
}

box_top() {
    local c="$1"
    local title="${2:-}"
    if [ -z "$title" ]; then
        printf '  %s╭──────────────────────────────────────────────────────────────────╮%s\n' "$c" "$C_RESET"
    else
        local t=" $title "
        local rem=$((65 - ${#t}))
        local dashes=""
        if [ "$rem" -gt 0 ]; then
            printf -v dashes '%*s' "$rem" ''
            dashes="${dashes// /─}"
        fi
        printf '  %s╭─%s%s╮%s\n' "$c" "$t" "$dashes" "$C_RESET"
    fi
}

box_bottom() {
    local c="$1"
    printf '  %s╰──────────────────────────────────────────────────────────────────╯%s\n' "$c" "$C_RESET"
}

print_banner() {
    clear_screen
    if has_rich_venv; then
        "$VENV_DIR/bin/python" - <<'PY'
from rich import box
from rich.console import Console
from rich.panel import Panel

Console().print(
    Panel(
        "[bold cyan]SpectorDev MusicPlayerBot[/]  [dim]|[/]  [bold white]Easy Server Installer[/]\n"
        "[dim]Prerequisites  •  Config Wizard  •  Helper Login  •  Launcher[/]",
        border_style="bright_magenta",
        box=box.ROUNDED,
        width=74,
        padding=(0, 2),
    )
)
PY
        return 0
    fi
    box_top "${C_VIOLET}${C_BOLD}"
    local line1="SpectorDev MusicPlayerBot  |  Easy Server Installer"
    local styled1="${C_CYAN}${C_BOLD}SpectorDev MusicPlayerBot${C_RESET}  ${C_GRAY}|${C_RESET}  ${C_BOLD}Easy Server Installer${C_RESET}"
    local line2="Prerequisites  •  Config Wizard  •  Helper Login  •  Launcher"
    local styled2="${C_DIM}${line2}${C_RESET}"
    box_row "${C_VIOLET}${C_BOLD}" "$line1" "$styled1"
    box_row "${C_VIOLET}${C_BOLD}" "$line2" "$styled2"
    box_bottom "${C_VIOLET}${C_BOLD}"
    printf '\n'
}

step_msg() {
    printf '  %s[•]%s %s\n' "${C_CYAN}${C_BOLD}" "${C_RESET}" "$1"
}

ok_msg() {
    printf '  %s[✓]%s %s\n' "${C_GREEN}${C_BOLD}" "${C_RESET}" "$1"
}

warn_msg() {
    printf '  %s[!]%s %s\n' "${C_YELLOW}${C_BOLD}" "${C_RESET}" "$1"
}

err_msg() {
    printf '  %s[✗]%s %s\n' "${C_RED}${C_BOLD}" "${C_RESET}" "$1"
}

find_best_python() {
    local py
    for py in python3.13 python3.12 python3.11 python3.10 python3; do
        if command -v "$py" >/dev/null 2>&1; then
            if "$py" -c "import sys; raise SystemExit(0 if sys.version_info >= (3, 10) else 1)" 2>/dev/null; then
                command -v "$py"
                return 0
            fi
        fi
    done
    return 1
}

check_js_runtime() {
    if command -v deno >/dev/null 2>&1; then
        local d_ver
        d_ver="$(deno --version 2>/dev/null | head -n1 | awk '{print $2}')"
        if [ -n "$d_ver" ] && python_ver_ge "$d_ver" "2.3.0"; then
            JS_RUNTIME_INFO="deno $d_ver"
            return 0
        fi
    fi
    if command -v node >/dev/null 2>&1; then
        local n_ver
        n_ver="$(node -v 2>/dev/null | sed 's/^v//')"
        if [ -n "$n_ver" ] && python_ver_ge "$n_ver" "22.0.0"; then
            JS_RUNTIME_INFO="node $n_ver"
            return 0
        fi
    fi
    JS_RUNTIME_INFO="missing"
    return 1
}

python_ver_ge() {
    local v1="$1"
    local v2="$2"
    [ "$(printf '%s\n%s\n' "$v2" "$v1" | sort -V | head -n1)" = "$v2" ]
}

detect_os() {
    OS_ID="unknown"
    OS_VERSION=""
    OS_PRETTY="$(uname -s)"
    if [ -f /etc/os-release ]; then
        . /etc/os-release
        OS_ID="${ID:-unknown}"
        OS_VERSION="${VERSION_ID:-}"
        OS_PRETTY="${PRETTY_NAME:-$OS_ID}"
    fi
    ARCH="$(uname -m)"
    AVX_OK=0
    if [ "$ARCH" = "x86_64" ] || [ "$ARCH" = "amd64" ]; then
        if grep -qw "avx" /proc/cpuinfo 2>/dev/null; then
            AVX_OK=1
        fi
    else
        AVX_OK=1
    fi
    PKG_MGR="none"
    if command -v apt-get >/dev/null 2>&1; then
        PKG_MGR="apt"
    elif command -v dnf >/dev/null 2>&1; then
        PKG_MGR="dnf"
    elif command -v yum >/dev/null 2>&1; then
        PKG_MGR="yum"
    elif command -v pacman >/dev/null 2>&1; then
        PKG_MGR="pacman"
    fi
}

has_rich_venv() {
    [ -x "$VENV_DIR/bin/python" ] && "$VENV_DIR/bin/python" -c "import rich" >/dev/null 2>&1
}

is_bot_running() {
    if pgrep -f "$BOT_DIR/main.py" >/dev/null 2>&1; then
        return 0
    fi
    if command -v systemctl >/dev/null 2>&1 && systemctl is-active --quiet "$SERVICE_NAME" 2>/dev/null; then
        return 0
    fi
    return 1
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
        local tag
        tag="$(git -C "$BOT_DIR" describe --tags --abbrev=0 2>/dev/null || true)"
        if [ -n "$tag" ]; then
            printf '%s' "$tag"
            return 0
        fi
        local sha
        sha="$(git -C "$BOT_DIR" rev-parse --short HEAD 2>/dev/null || true)"
        if [ -n "$sha" ]; then
            printf '%s' "$sha"
            return 0
        fi
    fi
    printf 'v1.0.0'
}

fetch_latest_release_json() {
    local timeout_sec="${1:-4}"
    local py_cmd=""
    if [ -x "$VENV_DIR/bin/python" ]; then
        py_cmd="$VENV_DIR/bin/python"
    else
        py_cmd="$(find_best_python || command -v python3 || true)"
    fi
    if [ -n "$py_cmd" ]; then
        "$py_cmd" - "$RELEASES_API_URL" "$RELEASES_WEB_URL" "$REPO_SLUG" "$timeout_sec" <<'PY' 2>/dev/null || true
import json, sys, urllib.request

api_url, web_url, slug, timeout_s = sys.argv[1], sys.argv[2], sys.argv[3], float(sys.argv[4])
out = {"tag": "", "name": "", "tarball_url": "", "html_url": "", "body": ""}
try:
    req = urllib.request.Request(api_url, headers={"Accept": "application/vnd.github+json", "User-Agent": "SpectorMusicBot-Updater"})
    with urllib.request.urlopen(req, timeout=timeout_s) as r:
        data = json.loads(r.read().decode("utf-8", errors="ignore"))
        tag = str(data.get("tag_name") or "").strip()
        if tag:
            out["tag"] = tag
            out["name"] = str(data.get("name") or tag).strip()
            out["tarball_url"] = f"https://github.com/{slug}/archive/refs/tags/{tag}.tar.gz"
            out["html_url"] = str(data.get("html_url") or f"https://github.com/{slug}/releases/tag/{tag}").strip()
            out["body"] = str(data.get("body") or "").strip()
except Exception:
    pass

if not out["tag"]:
    try:
        req = urllib.request.Request(web_url, headers={"User-Agent": "SpectorMusicBot-Updater"})
        with urllib.request.urlopen(req, timeout=timeout_s) as r:
            final_url = r.geturl()
            if "/releases/tag/" in final_url:
                tag = final_url.rsplit("/releases/tag/", 1)[-1].split("?", 1)[0].strip("/")
                if tag:
                    out["tag"] = tag
                    out["name"] = tag
                    out["tarball_url"] = f"https://github.com/{slug}/archive/refs/tags/{tag}.tar.gz"
                    out["html_url"] = final_url
    except Exception:
        pass

print(json.dumps(out, ensure_ascii=False))
PY
    fi
}

print_sys_info() {
    local local_ver
    local_ver="$(get_local_version)"
    if has_rich_venv; then
        "$VENV_DIR/bin/python" - "$BOT_DIR" "$SERVICE_NAME" "$local_ver" <<'PY'
import os, platform, shutil, subprocess, sys
from pathlib import Path
from rich import box
from rich.console import Console
from rich.panel import Panel
from rich.table import Table

bot_dir = Path(sys.argv[1])
service_name = sys.argv[2]
local_ver = sys.argv[3]
console = Console()

os_pretty = platform.system()
if Path("/etc/os-release").exists():
    for line in Path("/etc/os-release").read_text(errors="ignore").splitlines():
        if line.startswith("PRETTY_NAME="):
            os_pretty = line.split("=", 1)[1].strip().strip('"')
            break
arch = platform.machine()

py_ver = platform.python_version()

ff_ver = "[red]FFmpeg missing[/]"
if shutil.which("ffmpeg"):
    try:
        out = subprocess.check_output(["ffmpeg", "-version"], stderr=subprocess.STDOUT, text=True)
        raw_ff = out.splitlines()[0].split()[2].split("-")[0]
        ff_ver = f"[green]FFmpeg {raw_ff}[/]"
    except Exception:
        ff_ver = "[green]FFmpeg ok[/]"

js_rt = "[yellow]JS missing[/]"
if shutil.which("deno"):
    try:
        dv = subprocess.check_output(["deno", "--version"], text=True).splitlines()[0].split()[1]
        js_rt = f"[green]deno {dv}[/]"
    except Exception:
        js_rt = "[green]deno[/]"
elif shutil.which("node"):
    try:
        nv = subprocess.check_output(["node", "-v"], text=True).strip().lstrip("v")
        maj = int(nv.split(".")[0])
        js_rt = f"[green]node {nv}[/]" if maj >= 22 else f"[yellow]node {nv} (<22)[/]"
    except Exception:
        pass

mongo_uri_env = ""
if (bot_dir / ".env").exists():
    for ln in (bot_dir / ".env").read_text(errors="ignore").splitlines():
        if ln.startswith("MONGO_DB_URI="):
            mongo_uri_env = ln.split("=", 1)[1].strip().strip("'\"")
            break

mongo_state = "[yellow]not installed[/]"
if mongo_uri_env and "127.0.0.1" not in mongo_uri_env and "localhost" not in mongo_uri_env:
    mongo_state = "[green]remote URI (.env)[/]"
else:
    try:
        import pymongo
        pymongo.MongoClient("mongodb://127.0.0.1:27017", serverSelectionTimeoutMS=700).admin.command("ping")
        mongo_state = "[bold green]running (127.0.0.1:27017)[/]"
    except Exception:
        if (bot_dir / ".mongo/bin/mongod").exists() or shutil.which("mongod"):
            mongo_state = "[cyan]installed (stopped)[/]"

env_state = "[yellow]not configured[/]"
if (bot_dir / ".env").exists():
    env_state = "[green].env ready[/]"
elif (bot_dir / "start_bot.sh").exists():
    env_state = "[green]start_bot.sh ready[/]"

sess_state = "[yellow]no helper session[/]"
if (bot_dir / "sessions/HelperSession.session").exists():
    sess_state = "[green]HelperSession.session[/]"
elif (bot_dir / ".env").exists():
    env_txt = (bot_dir / ".env").read_text(errors="ignore")
    for ln in env_txt.splitlines():
        if ln.startswith("SESSION_STRING=") and ln.split("=", 1)[1].strip().strip("'\""):
            sess_state = "[green]SESSION_STRING (.env)[/]"
            break

svc_state = "[yellow]stopped[/]"
try:
    pids = subprocess.check_output(["pgrep", "-f", str(bot_dir / "main.py")], text=True).strip().splitlines()
    if pids:
        svc_state = f"[bold green]running (PID {', '.join(pids)})[/]"
except Exception:
    pass
if svc_state == "[yellow]stopped[/]" and shutil.which("systemctl"):
    rc = subprocess.call(["systemctl", "is-active", "--quiet", service_name], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    if rc == 0:
        svc_state = f"[bold green]active ({service_name})[/]"

tbl = Table(title="[bold blue]System Status[/]", box=box.ROUNDED, border_style="bright_blue", width=74, show_header=False, padding=(0, 1))
tbl.add_column("Field", style="bold cyan", width=15, no_wrap=True)
tbl.add_column("Details", no_wrap=False)
tbl.add_row("OS / Arch", f"{os_pretty} ({arch})")
tbl.add_row("Version", f"[bold white]{local_ver}[/]")
tbl.add_row("Toolchain", f"[green]Python {py_ver}[/]  •  {ff_ver}  •  {js_rt}")
tbl.add_row("Database", mongo_state)
tbl.add_row("Config", f"{env_state}  •  {sess_state}")
tbl.add_row("Bot Status", svc_state)
console.print(tbl)
console.print()
PY
        return 0
    fi

    detect_os
    local py_ver="missing"
    local ff_ver="missing"
    local js_ver="missing"
    local mongo_state="not installed"
    local env_state="not configured"
    local svc_state="stopped"
    local svc_color="${C_YELLOW}"

    local best_py
    if best_py="$(find_best_python)"; then
        py_ver="$("$best_py" -V 2>&1 | awk '{print $2}')"
    elif command -v python3 >/dev/null 2>&1; then
        py_ver="$(python3 -V 2>&1 | awk '{print $2}') (old)"
    fi
    if command -v ffmpeg >/dev/null 2>&1; then
        ff_ver="$(ffmpeg -version 2>/dev/null | head -n1 | awk '{print $3}')"
    fi
    if check_js_runtime; then
        js_ver="$JS_RUNTIME_INFO"
    fi
    if [ -x "$MONGO_DIR/bin/mongod" ] || command -v mongod >/dev/null 2>&1; then
        mongo_state="installed"
    fi
    if [ -f "$ENV_FILE" ] || [ -f "$START_SCRIPT" ]; then
        env_state="configured"
    fi
    if pgrep -f "$BOT_DIR/main.py" >/dev/null 2>&1; then
        svc_state="running"
        svc_color="${C_GREEN}"
    elif command -v systemctl >/dev/null 2>&1 && systemctl is-active --quiet "$SERVICE_NAME" 2>/dev/null; then
        svc_state="running (systemd)"
        svc_color="${C_GREEN}"
    fi

    local os_str="${OS_PRETTY:0:32} ($ARCH)"
    local r1="OS / Arch : $os_str"
    local r2="Version   : $local_ver"
    local r3="Python    : $(printf '%-17s' "$py_ver") FFmpeg  : $ff_ver"
    local r4="JS Runtime: $(printf '%-17s' "$js_ver") MongoDB : $mongo_state"
    local r5="Config    : $(printf '%-17s' "$env_state") Bot     : $svc_state"
    local s5="Config    : $(printf '%-17s' "$env_state") Bot     : ${svc_color}${svc_state}${C_RESET}"

    box_top "${C_BLUE}" "System Status"
    box_row "${C_BLUE}" "$r1" "$r1"
    box_row "${C_BLUE}" "$r2" "$r2"
    box_row "${C_BLUE}" "$r3" "$r3"
    box_row "${C_BLUE}" "$r4" "$r4"
    box_row "${C_BLUE}" "$r5" "$s5"
    box_bottom "${C_BLUE}"
    printf '\n'
}

run_pkg_install() {
    if [ "$(id -u)" -ne 0 ] && [ -z "$SUDO" ]; then
        err_msg "Root or sudo privileges are required to install system packages: $*"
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
            err_msg "Unsupported package manager. Please install manually: $*"
            return 1
            ;;
    esac
}

install_portable_deno() {
    local d_arch=""
    case "$ARCH" in
        x86_64|amd64) d_arch="x86_64-unknown-linux-gnu" ;;
        aarch64|arm64) d_arch="aarch64-unknown-linux-gnu" ;;
        *)
            warn_msg "No portable Deno release for '$ARCH'; skipping JS runtime download."
            return 1
            ;;
    esac

    local py_cmd="$1"
    local url="https://github.com/denoland/deno/releases/latest/download/deno-${d_arch}.zip"
    local tmp_dir
    tmp_dir="$(mktemp -d)"
    TMP_FILES+=("$tmp_dir")
    step_msg "Installing portable Deno JS runtime for yt-dlp ($d_arch)..."
    if ! curl -fL --progress-bar "$url" -o "$tmp_dir/deno.zip"; then
        warn_msg "Failed to download Deno from GitHub."
        return 1
    fi
    mkdir -p "$BIN_DIR"
    "$py_cmd" -m zipfile -e "$tmp_dir/deno.zip" "$BIN_DIR"
    chmod +x "$BIN_DIR/deno"
    if "$BIN_DIR/deno" --version >/dev/null 2>&1; then
        ok_msg "Portable Deno installed at $BIN_DIR/deno ($("$BIN_DIR/deno" --version | head -n1 | awk '{print $2}'))."
        return 0
    fi
    warn_msg "Downloaded Deno binary could not run on this CPU."
    rm -f "$BIN_DIR/deno"
    return 1
}

ensure_silence_asset() {
    mkdir -p "$DOWNLOADS_DIR" "$SESSIONS_DIR" "$ASSETS_DIR"
    if [ ! -f "$ASSETS_DIR/silence.mp3" ] && command -v ffmpeg >/dev/null 2>&1; then
        step_msg "Generating missing assets/silence.mp3..."
        ffmpeg -y -loglevel error -f lavfi -i anullsrc=r=48000:cl=stereo -t 1 -q:a 9 -acodec libmp3lame "$ASSETS_DIR/silence.mp3"
        ok_msg "Generated assets/silence.mp3."
    fi
}

install_system_prereqs() {
    detect_os
    printf '\n  %s[Step 1/4] Checking & Installing System Prerequisites%s\n' "${C_VIOLET}${C_BOLD}" "${C_RESET}"

    local py_bin=""
    py_bin="$(find_best_python || true)"

    local missing_cmds=()
    for cmd in ffmpeg ffprobe curl tar gzip xz gcc; do
        if ! command -v "$cmd" >/dev/null 2>&1; then
            missing_cmds+=("$cmd")
        fi
    done

    local need_py_pkgs=0
    if [ -z "$py_bin" ]; then
        need_py_pkgs=1
    else
        if ! "$py_bin" -m venv --help >/dev/null 2>&1 || ! "$py_bin" -c "import sysconfig, os; raise SystemExit(0 if os.path.isfile(os.path.join(sysconfig.get_path('include') or '', 'Python.h')) else 1)" 2>/dev/null; then
            need_py_pkgs=1
        fi
    fi

    if [ "${#missing_cmds[@]}" -gt 0 ] || [ "$need_py_pkgs" -eq 1 ]; then
        step_msg "Installing missing OS packages via $PKG_MGR..."
        case "$PKG_MGR" in
            apt)
                run_pkg_install python3 python3-venv python3-pip python3-dev build-essential ffmpeg curl tar gzip xz-utils ca-certificates
                ;;
            dnf|yum)
                $SUDO "$PKG_MGR" install -y -q epel-release || true
                if [ -z "$py_bin" ]; then
                    $SUDO "$PKG_MGR" install -y -q python3.11 python3.11-pip python3.11-devel || $SUDO "$PKG_MGR" install -y -q python3 python3-pip python3-devel
                else
                    $SUDO "$PKG_MGR" install -y -q python3 python3-pip python3-devel || true
                fi
                $SUDO "$PKG_MGR" install -y -q gcc make curl tar gzip xz ca-certificates
                if ! command -v ffmpeg >/dev/null 2>&1; then
                    $SUDO "$PKG_MGR" install -y -q ffmpeg || $SUDO "$PKG_MGR" install -y -q ffmpeg-free || true
                fi
                ;;
            pacman)
                run_pkg_install python python-pip base-devel ffmpeg curl tar gzip xz ca-certificates
                ;;
            *)
                err_msg "Unsupported package manager. Install python3 (>=3.10), python3-venv, python3-dev, gcc, ffmpeg, curl, tar, xz manually."
                exit 1
                ;;
        esac
    else
        ok_msg "Core OS packages (Python >= 3.10, venv, Python.h, gcc, FFmpeg, curl, tar) are ready."
    fi

    py_bin="$(find_best_python || true)"
    if [ -z "$py_bin" ]; then
        err_msg "Python >= 3.10 is required by kurigram and py-tgcalls, but no compatible python3 binary was found."
        exit 1
    fi
    PYTHON_BIN="$py_bin"

    for req in ffmpeg ffprobe curl tar; do
        if ! command -v "$req" >/dev/null 2>&1; then
            err_msg "Required command '$req' is missing after package installation."
            exit 1
        fi
    done

    if ! check_js_runtime; then
        install_portable_deno "$PYTHON_BIN" || warn_msg "JS runtime unavailable; some YouTube streams may fail."
    else
        ok_msg "yt-dlp JS runtime ready ($JS_RUNTIME_INFO)."
    fi

    ensure_silence_asset
}

setup_python_venv() {
    printf '\n  %s[Step 2/4] Setting Up Python Virtual Environment & Libraries%s\n' "${C_VIOLET}${C_BOLD}" "${C_RESET}"
    local py_bin="${PYTHON_BIN:-}"
    if [ -z "$py_bin" ]; then
        py_bin="$(find_best_python || true)"
    fi
    if [ -z "$py_bin" ]; then
        err_msg "Python >= 3.10 not found."
        exit 1
    fi

    if [ -x "$VENV_DIR/bin/python" ]; then
        if ! "$VENV_DIR/bin/python" -c "import sys; raise SystemExit(0 if sys.version_info >= (3, 10) else 1)" 2>/dev/null || [ ! -x "$VENV_DIR/bin/pip" ]; then
            warn_msg "Recreating incomplete or outdated .venv..."
            rm -rf "$VENV_DIR"
        fi
    fi

    if [ ! -x "$VENV_DIR/bin/python" ]; then
        step_msg "Creating virtual environment in .venv ($($py_bin -V 2>&1))..."
        "$py_bin" -m venv "$VENV_DIR"
    else
        ok_msg "Existing .venv detected ($("$VENV_DIR/bin/python" -V 2>&1))."
    fi

    step_msg "Upgrading pip, setuptools & wheel..."
    "$VENV_DIR/bin/python" -m pip install -q --upgrade pip setuptools wheel

    if [ -f "$BOT_DIR/requirements.txt" ]; then
        step_msg "Installing bot dependencies from requirements.txt..."
        if ! "$VENV_DIR/bin/pip" install --disable-pip-version-check -r "$BOT_DIR/requirements.txt"; then
            err_msg "Failed to install requirements.txt dependencies."
            exit 1
        fi
    fi

    step_msg "Ensuring TUI library (rich) is installed..."
    "$VENV_DIR/bin/pip" install -q --disable-pip-version-check "rich>=13.7.0"

    "$VENV_DIR/bin/python" -c "import pyrogram, pytgcalls, pymongo, yt_dlp, aiohttp, pytz, rich"
    ok_msg "All Python libraries verified."
}

install_portable_mongodb() {
    detect_os
    if [ -x "$MONGO_DIR/bin/mongod" ] && "$MONGO_DIR/bin/mongod" --version >/dev/null 2>&1; then
        ok_msg "Portable MongoDB already installed in .mongo/bin/mongod."
        return 0
    fi

    local candidates=()
    local mongo_ver="8.0.4"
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
                debian)
                    candidates=("debian12" "ubuntu2404" "ubuntu2204")
                    ;;
                *)
                    candidates=("debian12" "ubuntu2404" "ubuntu2204")
                    ;;
            esac
        fi
    elif [ "$ARCH" = "aarch64" ] || [ "$ARCH" = "arm64" ]; then
        ARCH="aarch64"
        candidates=("ubuntu2404" "ubuntu2204")
    else
        err_msg "Unsupported CPU architecture '$ARCH' for portable MongoDB download."
        return 1
    fi

    local chosen_url=""
    for distro_tag in "${candidates[@]}"; do
        local url="https://fastdl.mongodb.org/linux/mongodb-linux-${ARCH}-${distro_tag}-${mongo_ver}.tgz"
        local code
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

    local tmp_dir
    tmp_dir="$(mktemp -d)"
    TMP_FILES+=("$tmp_dir")
    step_msg "Downloading portable MongoDB $mongo_ver ($ARCH)..."
    curl -fL --progress-bar "$chosen_url" -o "$tmp_dir/mongo.tgz"
    step_msg "Extracting MongoDB binaries..."
    tar -xzf "$tmp_dir/mongo.tgz" -C "$tmp_dir"
    local extracted_dir
    extracted_dir="$(find "$tmp_dir" -mindepth 1 -maxdepth 1 -type d -name 'mongodb-*' | head -n1)"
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
    if "$VENV_DIR/bin/python" -c "import pymongo; pymongo.MongoClient('mongodb://127.0.0.1:27017', serverSelectionTimeoutMS=1500).admin.command('ping')" >/dev/null 2>&1; then
        ok_msg "Local MongoDB is already responding on 127.0.0.1:27017."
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
    setsid "$mongod_bin" \
        --dbpath "$MONGO_DIR/data" \
        --bind_ip 127.0.0.1 \
        --port 27017 \
        --logpath "$MONGO_DIR/mongod.log" </dev/null >/dev/null 2>&1 &

    for _ in $(seq 1 30); do
        if "$VENV_DIR/bin/python" -c "import pymongo; pymongo.MongoClient('mongodb://127.0.0.1:27017', serverSelectionTimeoutMS=1000).admin.command('ping')" >/dev/null 2>&1; then
            ok_msg "Local MongoDB started and healthy."
            return 0
        fi
        sleep 0.5
    done
    err_msg "MongoDB failed to start on 127.0.0.1:27017. Recent log:"
    tail -n 20 "$MONGO_DIR/mongod.log" 2>/dev/null || true
    return 1
}

run_tui_wizard() {
    printf '\n  %s[Step 3/4] Launching Interactive Configuration Wizard%s\n\n' "${C_VIOLET}${C_BOLD}" "${C_RESET}"
    local wizard_rc=0
    local action_file wizard_py
    action_file="$(mktemp)"
    wizard_py="$(mktemp --suffix=.py)"
    TMP_FILES+=("$action_file" "$wizard_py")

    cat > "$wizard_py" <<'PY'
import asyncio
import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import urllib.request
from pathlib import Path

from rich import box
from rich.console import Console
from rich.panel import Panel
from rich.prompt import Confirm, IntPrompt, Prompt
from rich.rule import Rule
from rich.table import Table

BOT_DIR = Path(sys.argv[1])
ACTION_FILE = Path(sys.argv[2])
SERVICE_NAME = sys.argv[3]
ENV_FILE = BOT_DIR / ".env"
SESSIONS_DIR = BOT_DIR / "sessions"
START_SCRIPT = BOT_DIR / "start_bot.sh"

console = Console()


def bot_is_running() -> bool:
    try:
        out = subprocess.check_output(["pgrep", "-f", str(BOT_DIR / "main.py")], text=True).strip()
        if out:
            return True
    except Exception:
        pass
    if shutil.which("systemctl"):
        rc = subprocess.call(["systemctl", "is-active", "--quiet", SERVICE_NAME], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        if rc == 0:
            return True
    return False


def stop_running_bot_from_wizard():
    import time
    if shutil.which("systemctl"):
        rc = subprocess.call(["systemctl", "is-active", "--quiet", SERVICE_NAME], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        if rc == 0:
            prefix = [] if os.geteuid() == 0 else (["sudo"] if shutil.which("sudo") else [])
            subprocess.call(prefix + ["systemctl", "stop", SERVICE_NAME], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    subprocess.call(["pkill", "-TERM", "-f", str(BOT_DIR / "main.py")], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    for _ in range(10):
        if not bot_is_running():
            return
        time.sleep(0.3)
    subprocess.call(["pkill", "-KILL", "-f", str(BOT_DIR / "main.py")], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def load_existing_env():
    data = {}
    if ENV_FILE.exists():
        for raw in ENV_FILE.read_text(encoding="utf-8", errors="ignore").splitlines():
            line = raw.strip()
            if not line or line.startswith("#") or "=" not in line:
                continue
            if line.startswith("export "):
                line = line[7:].strip()
            k, v = line.split("=", 1)
            k = k.strip()
            v = v.strip()
            try:
                parsed = shlex.split(v)
                if len(parsed) == 1 and "$(" not in v:
                    v = parsed[0]
                elif len(parsed) == 0:
                    v = ""
            except Exception:
                v = v.strip('"').strip("'")
            if "$(" not in v:
                data[k] = v
    if START_SCRIPT.exists() and not data:
        for raw in START_SCRIPT.read_text(encoding="utf-8", errors="ignore").splitlines():
            m = re.match(r'^export\s+([A-Z0-9_]+)=(.+)$', raw.strip())
            if m and "$(" not in m.group(2):
                try:
                    parts = shlex.split(m.group(2))
                    if parts:
                        data[m.group(1)] = parts[0]
                except Exception:
                    pass
    return data


def mask_secret(val: str, keep: int = 4) -> str:
    if not val:
        return "-"
    if len(val) <= keep * 2:
        return "*" * len(val)
    return f"{val[:keep]}...{val[-keep:]}"


def verify_bot_token(token: str):
    url = f"https://api.telegram.org/bot{token}/getMe"
    req = urllib.request.Request(url, method="GET")
    with urllib.request.urlopen(req, timeout=12) as resp:
        payload = json.loads(resp.read().decode("utf-8"))
    if not payload.get("ok"):
        raise ValueError("Bot API rejected token")
    return payload["result"]


def ping_mongo(uri: str) -> bool:
    import pymongo
    client = pymongo.MongoClient(uri, serverSelectionTimeoutMS=2500)
    client.admin.command("ping")
    return True


async def verify_existing_helper(api_id: int, api_hash: str, session_string: str = ""):
    from pyrogram import Client
    SESSIONS_DIR.mkdir(parents=True, exist_ok=True)
    if session_string:
        cli = Client("HelperCheck", api_id=api_id, api_hash=api_hash, session_string=session_string, in_memory=True)
        await cli.connect()
        try:
            return await cli.get_me()
        finally:
            await cli.disconnect()

    src = SESSIONS_DIR / "HelperSession.session"
    if not src.exists():
        raise FileNotFoundError("HelperSession.session not found")

    with tempfile.TemporaryDirectory() as tmp:
        shutil.copy2(src, Path(tmp) / "HelperSession.session")
        cli = Client("HelperSession", api_id=api_id, api_hash=api_hash, workdir=tmp)
        await cli.connect()
        try:
            return await cli.get_me()
        finally:
            await cli.disconnect()


async def interactive_helper_login(api_id: int, api_hash: str):
    from pyrogram import Client
    from pyrogram.errors import BadRequest, FloodWait, PhoneCodeExpired, PhoneCodeInvalid, SessionPasswordNeeded

    SESSIONS_DIR.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp_dir:
        tmp_path = Path(tmp_dir)
        cli = Client("HelperSession", api_id=api_id, api_hash=api_hash, workdir=str(tmp_path))
        await cli.connect()
        try:
            while True:
                phone = Prompt.ask("[bold cyan]Helper Phone Number[/] (e.g. +989123456789, or 'q' to cancel)").strip()
                if phone.lower() in {"q", "quit", "cancel", "skip"}:
                    return None, ""
                try:
                    with console.status("[cyan]Sending verification code to Telegram...[/]", spinner="dots"):
                        sent = await cli.send_code(phone)
                    break
                except FloodWait as fw:
                    console.print(f"[red]Telegram FloodWait: please wait {fw.value}s before retrying.[/]")
                except Exception as exc:
                    console.print(f"[red]Failed to send code:[/] {exc}")
                    if not Confirm.ask("Try another phone number?", default=True):
                        return None, ""

            while True:
                code = Prompt.ask("[bold cyan]Telegram 5-digit Login Code[/] ('r' resend, 'q' cancel)").strip().replace("-", "").replace(" ", "")
                if code.lower() in {"q", "quit", "cancel"}:
                    return None, ""
                if code.lower() in {"r", "resend"}:
                    try:
                        with console.status("[cyan]Resending code...[/]", spinner="dots"):
                            sent = await cli.send_code(phone)
                        console.print("[green]Code resent.[/]")
                    except Exception as exc:
                        console.print(f"[red]Resend failed:[/] {exc}")
                    continue
                try:
                    await cli.sign_in(phone, sent.phone_code_hash, code)
                    break
                except SessionPasswordNeeded:
                    while True:
                        pwd = Prompt.ask("[bold yellow]Telegram 2FA Password[/] ('q' cancel)", password=True)
                        if pwd.lower() in {"q", "quit", "cancel"}:
                            return None, ""
                        try:
                            await cli.check_password(pwd)
                            break
                        except BadRequest as pwd_err:
                            console.print(f"[red]Wrong 2FA password:[/] {pwd_err}")
                    break
                except (PhoneCodeInvalid, PhoneCodeExpired) as code_err:
                    console.print(f"[red]Code error:[/] {code_err}")
                    if Confirm.ask("Resend new code?", default=True):
                        try:
                            sent = await cli.send_code(phone)
                        except Exception as send_err:
                            console.print(f"[red]Resend failed:[/] {send_err}")
                except FloodWait as fw:
                    console.print(f"[red]Telegram FloodWait: wait {fw.value}s.[/]")
                    if not Confirm.ask("Retry?", default=False):
                        return None, ""
                except Exception as exc:
                    console.print(f"[red]Sign-in error:[/] {exc}")
                    if not Confirm.ask("Retry code entry?", default=True):
                        return None, ""

            me = await cli.get_me()
            exported = await cli.export_session_string()
        finally:
            await cli.disconnect()

        for old_name in ("HelperSession.session", "HelperSession.session-journal"):
            old_p = SESSIONS_DIR / old_name
            if old_p.exists():
                old_p.unlink()
        shutil.copy2(tmp_path / "HelperSession.session", SESSIONS_DIR / "HelperSession.session")
        return me, exported


def write_env_and_launcher(cfg: dict):
    lines = [
        f"API_ID={shlex.quote(str(cfg['API_ID']))}",
        f"API_HASH={shlex.quote(cfg['API_HASH'])}",
        f"BOT_TOKEN={shlex.quote(cfg['BOT_TOKEN'])}",
        f"SUDO_ID={shlex.quote(str(cfg['SUDO_ID']))}",
        f"LOG_GROUP_ID={shlex.quote(str(cfg['LOG_GROUP_ID']))}",
        f"MONGO_DB_URI={shlex.quote(cfg['MONGO_DB_URI'])}",
        f"HELPER_USERNAME={shlex.quote(cfg['HELPER_USERNAME'])}",
        f"SESSION_STRING={shlex.quote(cfg['SESSION_STRING'])}",
        f"SUPPORT_GROUP_URL={shlex.quote(cfg['SUPPORT_GROUP_URL'])}",
        f"CHANNEL_URL={shlex.quote(cfg['CHANNEL_URL'])}",
        f"AUTHOR_URL={shlex.quote(cfg['AUTHOR_URL'])}",
    ]
    ENV_FILE.write_text("\n".join(lines) + "\n", encoding="utf-8")
    os.chmod(ENV_FILE, 0o600)

    launcher = """#!/usr/bin/env bash
set -euo pipefail

BOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ENV_FILE="$BOT_DIR/.env"
export PATH="$BOT_DIR/.bin:$HOME/.deno/bin:$PATH"

if [ ! -f "$ENV_FILE" ]; then
    echo "Missing .env configuration file. Run ./install.sh first." >&2
    exit 1
fi

set -a
. "$ENV_FILE"
set +a

mkdir -p "$BOT_DIR/downloads" "$BOT_DIR/sessions"

if [[ "${MONGO_DB_URI:-mongodb://127.0.0.1:27017}" == mongodb://127.0.0.1* || "${MONGO_DB_URI:-}" == mongodb://localhost* ]]; then
    if ! "$BOT_DIR/.venv/bin/python" -c "import pymongo, os; pymongo.MongoClient(os.environ.get('MONGO_DB_URI', 'mongodb://127.0.0.1:27017'), serverSelectionTimeoutMS=1500).admin.command('ping')" >/dev/null 2>&1; then
        MONGOD_BIN=""
        if [ -x "$BOT_DIR/.mongo/bin/mongod" ]; then
            MONGOD_BIN="$BOT_DIR/.mongo/bin/mongod"
        elif command -v mongod >/dev/null 2>&1; then
            MONGOD_BIN="$(command -v mongod)"
        fi
        if [ -n "$MONGOD_BIN" ]; then
            mkdir -p "$BOT_DIR/.mongo/data"
            setsid "$MONGOD_BIN" \\
                --dbpath "$BOT_DIR/.mongo/data" \\
                --bind_ip 127.0.0.1 \\
                --port 27017 \\
                --logpath "$BOT_DIR/.mongo/mongod.log" </dev/null >/dev/null 2>&1 &
            for _ in $(seq 1 25); do
                if "$BOT_DIR/.venv/bin/python" -c "import pymongo; pymongo.MongoClient('mongodb://127.0.0.1:27017', serverSelectionTimeoutMS=1000).admin.command('ping')" >/dev/null 2>&1; then
                    break
                fi
                sleep 0.5
            done
        fi
    fi
fi

cd "$BOT_DIR"
exec "$BOT_DIR/.venv/bin/python" "$BOT_DIR/main.py"
"""
    START_SCRIPT.write_text(launcher, encoding="utf-8")
    os.chmod(START_SCRIPT, 0o700)


def main():
    existing = load_existing_env()

    console.print(
        Panel(
            "[bold cyan]SpectorDev MusicPlayerBot[/]  [white]•[/]  [bold white]Configuration Wizard[/]\n"
            "[dim]Follow the 5 steps below to configure credentials, database, and Helper session.\n"
            "Press Enter to accept shown defaults.[/]",
            border_style="bright_magenta",
            box=box.ROUNDED,
            padding=(1, 2),
        )
    )

    console.print(Rule("[bold cyan]1 / 5 • Telegram API & Bot Credentials[/]", style="cyan"))
    while True:
        default_api_id = existing.get("API_ID")
        if default_api_id and str(default_api_id).isdigit():
            api_id = IntPrompt.ask("[bold cyan]API_ID[/] (from my.telegram.org)", default=int(default_api_id))
        else:
            api_id = IntPrompt.ask("[bold cyan]API_ID[/] (from my.telegram.org)")
        if api_id > 0:
            break
        console.print("[red]API_ID must be a positive number.[/]")

    while True:
        default_hash = existing.get("API_HASH", "")
        if default_hash:
            use_prev = Confirm.ask(f"Keep existing [bold]API_HASH[/] ({mask_secret(default_hash)})?", default=True)
            api_hash = default_hash if use_prev else Prompt.ask("[bold cyan]API_HASH[/]", password=True).strip()
        else:
            api_hash = Prompt.ask("[bold cyan]API_HASH[/]", password=True).strip()
        api_hash = api_hash.strip().strip('"').strip("'")
        if len(api_hash) < 16:
            console.print("[red]API_HASH looks too short. Please enter a valid hash.[/]")
            continue
        if not re.fullmatch(r"[0-9a-fA-F]{32}", api_hash):
            console.print("[yellow]Warning: Telegram API_HASH is normally 32 hex characters.[/]")
            if not Confirm.ask("Use this API_HASH anyway?", default=True):
                continue
        break

    bot_username = ""
    while True:
        default_token = existing.get("BOT_TOKEN", "")
        if default_token:
            use_prev_tok = Confirm.ask(f"Keep existing [bold]BOT_TOKEN[/] ({mask_secret(default_token, 6)})?", default=True)
            bot_token = default_token if use_prev_tok else Prompt.ask("[bold cyan]BOT_TOKEN[/] (from @BotFather)", password=True).strip()
        else:
            bot_token = Prompt.ask("[bold cyan]BOT_TOKEN[/] (from @BotFather)", password=True).strip()
        bot_token = bot_token.strip().strip('"').strip("'")
        if ":" not in bot_token:
            console.print("[red]Invalid token format (expected digits:secret).[/]")
            continue
        try:
            with console.status("[cyan]Verifying BOT_TOKEN with Telegram...[/]", spinner="dots"):
                bot_info = verify_bot_token(bot_token)
            bot_username = bot_info.get("username", "")
            console.print(f"  [green]✓ Verified bot:[/] [bold]@{bot_username}[/] (ID: {bot_info.get('id')})")
            break
        except Exception as exc:
            console.print(f"[red]BOT_TOKEN verification failed:[/] {exc}")
            if Confirm.ask("Save this token anyway without online check?", default=False):
                break

    console.print()
    console.print(Rule("[bold cyan]2 / 5 • Owner & Log Destination[/]", style="cyan"))
    default_sudo = existing.get("SUDO_ID")
    if default_sudo and str(default_sudo).lstrip("-").isdigit():
        sudo_id = IntPrompt.ask("[bold cyan]SUDO_ID[/] (Owner numeric Telegram ID)", default=int(default_sudo))
    else:
        sudo_id = IntPrompt.ask("[bold cyan]SUDO_ID[/] (Owner numeric Telegram ID)")

    default_log = existing.get("LOG_GROUP_ID") or str(sudo_id)
    log_group_id = IntPrompt.ask("[bold cyan]LOG_GROUP_ID[/] (Log group/channel or owner ID)", default=int(default_log))

    console.print()
    console.print(Rule("[bold cyan]3 / 5 • MongoDB Database[/]", style="cyan"))
    console.print("  [cyan]1[/] • Local MongoDB (127.0.0.1:27017 - auto-installed if missing)")
    console.print("  [cyan]2[/] • Custom MongoDB URI (MongoDB Atlas / remote)")
    default_db_choice = "2" if existing.get("MONGO_DB_URI") and "127.0.0.1" not in existing.get("MONGO_DB_URI", "") and "localhost" not in existing.get("MONGO_DB_URI", "") else "1"
    db_choice = Prompt.ask("Select MongoDB mode", choices=["1", "2"], default=default_db_choice)

    need_local_mongo = "0"
    if db_choice == "1":
        mongo_uri = "mongodb://127.0.0.1:27017"
        need_local_mongo = "1"
        console.print("  [green]✓ Local MongoDB selected (will ensure mongod is installed & running).[/]")
    else:
        while True:
            mongo_uri = Prompt.ask("[bold cyan]MONGO_DB_URI[/]", default=existing.get("MONGO_DB_URI", "")).strip()
            if not mongo_uri.startswith("mongodb"):
                console.print("[red]URI must start with mongodb:// or mongodb+srv://[/]")
                continue
            try:
                with console.status("[cyan]Testing MongoDB connection...[/]", spinner="dots"):
                    ping_mongo(mongo_uri)
                console.print("  [green]✓ MongoDB connection succeeded![/]")
                break
            except Exception as exc:
                console.print(f"[red]MongoDB connection failed:[/] {exc}")
                if Confirm.ask("Save this URI anyway?", default=False):
                    break

    console.print()
    console.print(Rule("[bold cyan]4 / 5 • Helper (Assistant) Telegram Account[/]", style="cyan"))
    helper_session_file = SESSIONS_DIR / "HelperSession.session"
    has_existing_session = helper_session_file.exists() or bool(existing.get("SESSION_STRING"))
    helper_username = existing.get("HELPER_USERNAME", "")
    session_string = existing.get("SESSION_STRING", "")

    if has_existing_session:
        console.print("  [cyan]1[/] • Keep & verify existing Helper session")
        console.print("  [cyan]2[/] • Sign in to a new Helper account (Phone + OTP)")
        console.print("  [cyan]3[/] • Paste a Pyrogram/Kurigram SESSION_STRING")
        console.print("  [cyan]4[/] • Skip for now")
        h_choice = Prompt.ask("Choose Helper setup", choices=["1", "2", "3", "4"], default="1")
    else:
        console.print("  [cyan]1[/] • Sign in interactively with Phone + OTP (Recommended)")
        console.print("  [cyan]2[/] • Paste a Pyrogram/Kurigram SESSION_STRING")
        console.print("  [cyan]3[/] • Skip for now")
        raw_h = Prompt.ask("Choose Helper setup", choices=["1", "2", "3"], default="1")
        h_choice = {"1": "2", "2": "3", "3": "4"}[raw_h]

    if h_choice == "1":
        try:
            with console.status("[cyan]Verifying existing Helper session...[/]", spinner="dots"):
                me = asyncio.run(verify_existing_helper(api_id, api_hash, session_string))
            if me and me.username:
                helper_username = f"@{me.username}"
            console.print(f"  [green]✓ Helper verified:[/] {me.first_name} ({helper_username or me.id})")
        except Exception as exc:
            console.print(f"[yellow]Could not verify existing session automatically:[/] {exc}")
            helper_username = Prompt.ask("Helper @username (optional)", default=helper_username).strip()
    elif h_choice == "2":
        if bot_is_running():
            console.print("[yellow]Notice: The bot is currently running and using the active Helper session.[/]")
            if Confirm.ask("Stop the running bot safely before signing in to a new Helper account?", default=True):
                stop_running_bot_from_wizard()
        me, exported = asyncio.run(interactive_helper_login(api_id, api_hash))
        if me:
            if me.username:
                helper_username = f"@{me.username}"
            else:
                helper_username = Prompt.ask("Helper account has no @username; press Enter to leave blank or enter ID", default="").strip()
            if Confirm.ask("Also save SESSION_STRING in .env (portable across servers)?", default=True):
                session_string = exported
            else:
                session_string = ""
            console.print(f"  [green]✓ Helper logged in:[/] {me.first_name} ({helper_username or me.id})")
        else:
            console.print("[yellow]Helper sign-in cancelled; existing session untouched.[/]")
    elif h_choice == "3":
        pasted = Prompt.ask("[bold cyan]Paste SESSION_STRING[/]", password=True).strip()
        if pasted:
            session_string = pasted
        try:
            with console.status("[cyan]Verifying SESSION_STRING...[/]", spinner="dots"):
                me = asyncio.run(verify_existing_helper(api_id, api_hash, session_string))
            if me and me.username:
                helper_username = f"@{me.username}"
            console.print(f"  [green]✓ Helper verified:[/] {me.first_name} ({helper_username or me.id})")
        except Exception as exc:
            console.print(f"[yellow]Could not verify SESSION_STRING:[/] {exc}")
            helper_username = Prompt.ask("Helper @username (optional)", default=helper_username).strip()
    else:
        helper_username = Prompt.ask("Helper @username (optional)", default=helper_username).strip()

    console.print()
    console.print(Rule("[bold cyan]5 / 5 • SpectorDev Links & Review[/]", style="cyan"))
    support_url = existing.get("SUPPORT_GROUP_URL", "https://t.me/SpectorDevGp")
    channel_url = existing.get("CHANNEL_URL", "https://t.me/SpectorDev")
    author_url = existing.get("AUTHOR_URL", "https://t.me/SpectorDev")
    if Confirm.ask(f"Customize links? (Defaults: {support_url} | {channel_url})", default=False):
        support_url = Prompt.ask("Support Group URL", default=support_url).strip()
        channel_url = Prompt.ask("Channel URL", default=channel_url).strip()
        author_url = Prompt.ask("Team/Author Button URL", default=author_url).strip()

    cfg = {
        "API_ID": api_id,
        "API_HASH": api_hash,
        "BOT_TOKEN": bot_token,
        "SUDO_ID": sudo_id,
        "LOG_GROUP_ID": log_group_id,
        "MONGO_DB_URI": mongo_uri,
        "HELPER_USERNAME": helper_username,
        "SESSION_STRING": session_string,
        "SUPPORT_GROUP_URL": support_url,
        "CHANNEL_URL": channel_url,
        "AUTHOR_URL": author_url,
    }

    summary = Table(title="Configuration Summary", box=box.ROUNDED, border_style="cyan", show_header=True, header_style="bold magenta")
    summary.add_column("Setting", style="bold white")
    summary.add_column("Value", style="green")
    summary.add_row("API_ID", str(api_id))
    summary.add_row("API_HASH", mask_secret(api_hash))
    summary.add_row("BOT_TOKEN", mask_secret(bot_token, 6) + (f" (@{bot_username})" if bot_username else ""))
    summary.add_row("SUDO_ID / LOG_GROUP_ID", f"{sudo_id} / {log_group_id}")
    summary.add_row("MONGO_DB_URI", mask_secret(mongo_uri, 14) if "@" in mongo_uri else mongo_uri)
    summary.add_row("HELPER_USERNAME", helper_username or "(auto)")
    summary.add_row("HELPER_SESSION", "SESSION_STRING" if session_string else ("HelperSession.session" if helper_session_file.exists() else "Not set"))
    summary.add_row("SUPPORT / CHANNEL", f"{support_url} | {channel_url}")
    console.print()
    console.print(summary)

    if not Confirm.ask("\nSave configuration (.env & start_bot.sh)?", default=True):
        console.print("[yellow]Aborted without writing files.[/]")
        sys.exit(2)

    write_env_and_launcher(cfg)
    console.print("[bold green]✓ Saved .env (chmod 600) and start_bot.sh (chmod 700).[/]")

    has_systemd = shutil.which("systemctl") is not None and os.path.isdir("/run/systemd/system") and (os.geteuid() == 0 or shutil.which("sudo") is not None)
    console.print()
    console.print(Rule("[bold magenta]Launch Options[/]", style="magenta"))
    if has_systemd:
        console.print("  [cyan]1[/] • Install & start as systemd service (auto-start on reboot)")
        console.print("  [cyan]2[/] • Start in background (setsid nohup)")
        console.print("  [cyan]3[/] • Do not start now")
        launch_choice = Prompt.ask("Select launch mode", choices=["1", "2", "3"], default="1")
    else:
        console.print("  [cyan]1[/] • Start in background (setsid nohup)")
        console.print("  [cyan]2[/] • Do not start now")
        raw_l = Prompt.ask("Select launch mode", choices=["1", "2"], default="1")
        launch_choice = "2" if raw_l == "1" else "3"

    ACTION_FILE.write_text(f"NEED_LOCAL_MONGO={need_local_mongo}\nLAUNCH_MODE={launch_choice}\n", encoding="utf-8")


if __name__ == "__main__":
    try:
        main()
    except (KeyboardInterrupt, EOFError):
        console.print("\n[yellow]Wizard cancelled.[/]")
        sys.exit(2)
PY

    "$VENV_DIR/bin/python" "$wizard_py" "$BOT_DIR" "$action_file" "$SERVICE_NAME" || wizard_rc=$?

    if [ "$wizard_rc" -ne 0 ]; then
        if [ "$wizard_rc" -eq 2 ]; then
            warn_msg "Configuration cancelled by user."
            exit 0
        fi
        err_msg "Configuration wizard exited with error ($wizard_rc)."
        exit "$wizard_rc"
    fi

    source "$action_file"

    printf '\n  %s[Step 4/4] Finalizing Database & Launching Bot%s\n' "${C_VIOLET}${C_BOLD}" "${C_RESET}"
    if [ "${NEED_LOCAL_MONGO:-0}" = "1" ]; then
        ensure_local_mongo_running
    fi

    case "${LAUNCH_MODE:-3}" in
        1)
            install_and_start_systemd
            ;;
        2)
            start_background_bot
            ;;
        3)
            ok_msg "Setup complete! Start anytime with: $START_SCRIPT"
            ;;
    esac
}

stop_bot() {
    step_msg "Stopping any running bot instance..."
    if command -v systemctl >/dev/null 2>&1 && systemctl is-active --quiet "$SERVICE_NAME" 2>/dev/null; then
        $SUDO systemctl stop "$SERVICE_NAME" || true
    fi
    local pids
    pids="$(pgrep -f "$BOT_DIR/main.py" || true)"
    if [ -n "$pids" ]; then
        kill $pids >/dev/null 2>&1 || true
        sleep 2
        pids="$(pgrep -f "$BOT_DIR/main.py" || true)"
        if [ -n "$pids" ]; then
            kill -9 $pids >/dev/null 2>&1 || true
        fi
    fi
    ok_msg "Bot stopped."
}

verify_bot_startup() {
    step_msg "Waiting for bot, Helper, and PyTgCalls startup..."
    local ok=0
    local exited_early=0
    for i in $(seq 1 50); do
        if grep -q "PYTGCALLS_STARTED: OK" "$LOG_FILE" 2>/dev/null && is_bot_running; then
            ok=1
            break
        fi
        if [ "$i" -gt 4 ] && ! is_bot_running; then
            exited_early=1
            break
        fi
        sleep 0.5
    done
    if [ "$ok" -eq 1 ]; then
        local bot_line asst_line
        bot_line="$(grep -m1 "^BOT_STARTED:" "$LOG_FILE" 2>/dev/null || true)"
        asst_line="$(grep -m1 "^ASSISTANT_STARTED:" "$LOG_FILE" 2>/dev/null || true)"
        [ -n "$bot_line" ] && ok_msg "$bot_line"
        [ -n "$asst_line" ] && ok_msg "$asst_line"
        ok_msg "PyTgCalls voice engine started cleanly!"
    elif [ "$exited_early" -eq 1 ]; then
        err_msg "Bot process exited during startup! Last 25 lines of $LOG_FILE:"
        tail -n 25 "$LOG_FILE" 2>/dev/null || true
        return 1
    else
        warn_msg "Bot is still initializing or waiting on Telegram; recent lines from $LOG_FILE:"
        tail -n 20 "$LOG_FILE" 2>/dev/null || true
    fi
}

install_and_start_systemd() {
    if [ "$(id -u)" -ne 0 ] && [ -z "$SUDO" ]; then
        warn_msg "Root or sudo is unavailable; falling back to background launch."
        start_background_bot
        return 0
    fi
    stop_bot
    local run_user
    run_user="$(id -un)"
    local tmp_unit
    tmp_unit="$(mktemp)"
    TMP_FILES+=("$tmp_unit")
    cat > "$tmp_unit" <<EOF
[Unit]
Description=SpectorDev MusicPlayerBot
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=$run_user
WorkingDirectory=$BOT_DIR
ExecStart=$START_SCRIPT
Restart=always
RestartSec=5
KillMode=process
TimeoutStopSec=15
StandardOutput=append:$LOG_FILE
StandardError=append:$LOG_FILE

[Install]
WantedBy=multi-user.target
EOF
    : > "$LOG_FILE"
    $SUDO cp "$tmp_unit" "$SERVICE_FILE"
    $SUDO chmod 644 "$SERVICE_FILE"
    $SUDO systemctl daemon-reload
    $SUDO systemctl enable --now "$SERVICE_NAME"
    ok_msg "Systemd service '$SERVICE_NAME' enabled and started."
    verify_bot_startup
}

remove_systemd_service() {
    if [ -f "$SERVICE_FILE" ]; then
        $SUDO systemctl disable --now "$SERVICE_NAME" >/dev/null 2>&1 || true
        $SUDO rm -f "$SERVICE_FILE"
        $SUDO systemctl daemon-reload || true
        ok_msg "Systemd service '$SERVICE_NAME' removed."
    else
        warn_msg "Systemd service '$SERVICE_NAME' is not installed."
    fi
}

start_background_bot() {
    stop_bot
    if [ ! -x "$START_SCRIPT" ]; then
        err_msg "Launcher script $START_SCRIPT not found or not executable."
        exit 1
    fi
    : > "$LOG_FILE"
    setsid nohup "$START_SCRIPT" > "$LOG_FILE" 2>&1 < /dev/null &
    ok_msg "Bot launched in background (log: $LOG_FILE)."
    verify_bot_startup
}

restart_bot() {
    if command -v systemctl >/dev/null 2>&1 && [ -f "$SERVICE_FILE" ]; then
        step_msg "Restarting systemd service '$SERVICE_NAME'..."
        : > "$LOG_FILE"
        $SUDO systemctl restart "$SERVICE_NAME"
        verify_bot_startup
    else
        start_background_bot
    fi
}

show_logs() {
    if [ ! -f "$LOG_FILE" ]; then
        warn_msg "No log file found at $LOG_FILE."
        return 0
    fi
    if has_rich_venv; then
        "$VENV_DIR/bin/python" - "$LOG_FILE" <<'PY'
import sys
from pathlib import Path
from rich import box
from rich.console import Console
from rich.panel import Panel

log_path = Path(sys.argv[1])
lines = log_path.read_text(encoding="utf-8", errors="ignore").splitlines()[-60:]
console = Console()
console.print(Panel("\n".join(lines) if lines else "[dim](empty)[/]", title="bot.log (last 60 lines)", border_style="cyan", box=box.ROUNDED))
PY
    else
        tail -n 60 "$LOG_FILE"
    fi
}

print_completion_footer() {
    if has_rich_venv; then
        "$VENV_DIR/bin/python" - "$BOT_DIR" <<'PY'
import sys
from rich import box
from rich.console import Console
from rich.panel import Panel

bot_dir = sys.argv[1]
Console().print(
    Panel(
        f"[bold white]Folder:[/] [green]{bot_dir}[/]\n\n"
        "[bold cyan]./install.sh[/]             Open Control Center\n"
        "[bold cyan]./install.sh status[/]      System & Service Status\n"
        "[bold cyan]./install.sh logs[/]        Recent Bot Logs\n"
        "[bold cyan]./install.sh restart[/]     Restart Bot\n"
        "[bold cyan]./install.sh stop[/]        Stop Bot\n"
        "[bold cyan]./install.sh update[/]      Update Bot from GitHub\n"
        "[bold cyan]./install.sh reconfigure[/] Update .env / Helper Login",
        title="[bold green]SpectorDev MusicPlayerBot Management[/]",
        border_style="green",
        box=box.ROUNDED,
        width=74,
        padding=(0, 2),
    )
)
PY
        return 0
    fi
    printf '\n'
    box_top "${C_GREEN}" "Management Commands"
    box_row "${C_GREEN}" "Folder: $BOT_DIR" "Folder: $BOT_DIR"
    box_row "${C_GREEN}" "./install.sh status      | ./install.sh logs" "./install.sh status      | ./install.sh logs"
    box_row "${C_GREEN}" "./install.sh restart     | ./install.sh stop" "./install.sh restart     | ./install.sh stop"
    box_row "${C_GREEN}" "./install.sh update      | ./install.sh check-update" "./install.sh update      | ./install.sh check-update"
    box_row "${C_GREEN}" "./install.sh reconfigure | ./install.sh systemd" "./install.sh reconfigure | ./install.sh systemd"
    box_bottom "${C_GREEN}"
    printf '\n'
}

full_install() {
    print_banner
    print_sys_info
    install_system_prereqs
    setup_python_venv
    run_tui_wizard
    print_completion_footer
}

reconfigure_only() {
    print_banner
    print_sys_info
    if ! has_rich_venv; then
        setup_python_venv
    fi
    run_tui_wizard
    print_completion_footer
}

_post_update_cmd() {
    local was_running="${1:-0}"
    local py_cmd=""
    if [ -x "$VENV_DIR/bin/python" ]; then
        py_cmd="$VENV_DIR/bin/python"
    else
        setup_python_venv
        py_cmd="$VENV_DIR/bin/python"
    fi

    if [ -x "$VENV_DIR/bin/pip" ] && [ -f "$BOT_DIR/requirements.txt" ]; then
        step_msg "Syncing Python dependencies from requirements.txt..."
        if ! "$VENV_DIR/bin/pip" install -q --disable-pip-version-check -r "$BOT_DIR/requirements.txt"; then
            err_msg "Failed to install updated requirements.txt packages."
            exit 1
        fi
        "$VENV_DIR/bin/pip" install -q --disable-pip-version-check "rich>=13.7.0"
    fi

    ensure_silence_asset
    step_msg "Verifying Python syntax across updated files..."
    "$py_cmd" -m compileall -q "$BOT_DIR/main.py" "$BOT_DIR/bot"
    ok_msg "Updated successfully to $(get_local_version)."

    if [ "$was_running" = "1" ]; then
        step_msg "Restarting bot with updated version..."
        restart_bot
    else
        warn_msg "Bot was not running before update; start anytime with: ./install.sh start"
    fi
}

update_bot_cmd() {
    local check_only=0
    local assume_yes=0
    local force_update=0
    for arg in "$@"; do
        case "$arg" in
            --check|-c) check_only=1 ;;
            --yes|-y) assume_yes=1 ;;
            --force|-f) force_update=1 ;;
        esac
    done

    print_banner
    local local_ver rel_json latest_tag rel_name tarball_url html_url rel_body
    local_ver="$(get_local_version)"
    step_msg "Checking GitHub for updates (current: $local_ver)..."
    rel_json="$(fetch_latest_release_json 6)"

    local py_cmd=""
    if [ -x "$VENV_DIR/bin/python" ]; then
        py_cmd="$VENV_DIR/bin/python"
    else
        py_cmd="$(find_best_python || command -v python3 || true)"
    fi

    latest_tag=""
    rel_name=""
    tarball_url=""
    html_url=""
    rel_body=""
    if [ -n "$py_cmd" ] && [ -n "$rel_json" ]; then
        eval "$("$py_cmd" - "$rel_json" <<'PY'
import json, shlex, sys
d = json.loads(sys.argv[1])
print(f"latest_tag={shlex.quote(d.get('tag', ''))}")
print(f"rel_name={shlex.quote(d.get('name', ''))}")
print(f"tarball_url={shlex.quote(d.get('tarball_url', ''))}")
print(f"html_url={shlex.quote(d.get('html_url', ''))}")
print(f"rel_body={shlex.quote(d.get('body', ''))}")
PY
)"
    fi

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
            warn_msg "Could not fetch git history from $REPO_URL; using GitHub release check."
        fi
    fi

    if [ -n "$latest_tag" ] && [ -n "$py_cmd" ]; then
        local tag_is_newer="0"
        tag_is_newer="$("$py_cmd" - "$local_ver" "$latest_tag" <<'PY' 2>/dev/null || echo 0
import re, sys
def parse(v):
    nums = [int(x) for x in re.findall(r'\d+', v)]
    return tuple(nums) if nums else (0,)
lv, rv = parse(sys.argv[1]), parse(sys.argv[2])
print("1" if rv > lv else "0")
PY
)"
        if [ "$tag_is_newer" = "1" ]; then
            has_update=1
        fi
    elif [ -n "$latest_tag" ] && [ "$latest_tag" != "$local_ver" ]; then
        has_update=1
    elif [ -z "$latest_tag" ] && [ "$has_git" -eq 0 ]; then
        has_update=1
    fi

    if [ -n "$latest_tag" ]; then
        ok_msg "Latest GitHub release: $latest_tag${rel_name:+ ($rel_name)}"
    else
        warn_msg "No published GitHub release tag detected; comparing with main branch."
    fi
    if [ -n "$local_sha" ] && [ -n "$remote_sha" ]; then
        step_msg "Local commit: $local_sha  |  Remote main: $remote_sha"
    fi

    if [ "$has_update" -eq 0 ] && [ "$force_update" -eq 0 ]; then
        ok_msg "Already up to date ($local_ver)."
        return 0
    fi

    if [ -n "$rel_body" ]; then
        printf '\n  %sRelease Notes:%s\n' "${C_CYAN}${C_BOLD}" "${C_RESET}"
        printf '%s\n' "$rel_body" | head -n 14 | sed 's/^/    /'
        printf '\n'
    fi

    if [ "$check_only" -eq 1 ]; then
        if [ "$has_update" -eq 1 ]; then
            warn_msg "Update available! Run './install.sh update' to install it."
        fi
        return 0
    fi

    if [ "$assume_yes" -eq 0 ] && [ -t 0 ]; then
        local ans=""
        read -r -p "  ${C_VIOLET}▸ Apply update now? (preserves config, sessions & DB) [Y/n]: ${C_RESET}" ans
        if [[ "${ans:-Y}" =~ ^[Nn]$ ]]; then
            warn_msg "Update cancelled."
            return 0
        fi
    fi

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
            warn_msg "Local modifications detected; saving backup in git stash ($stash_label)..."
            git -C "$BOT_DIR" -c core.fileMode=false stash push -m "$stash_label" >/dev/null 2>&1 || true
        fi
        step_msg "Applying git update from main..."
        if ! git -C "$BOT_DIR" -c core.fileMode=false checkout -B main FETCH_HEAD </dev/null >/dev/null 2>&1; then
            if ! git -C "$BOT_DIR" -c core.fileMode=false merge --ff-only FETCH_HEAD </dev/null; then
                err_msg "Git update failed. Check repository status in $BOT_DIR."
                if [ "$was_running" -eq 1 ]; then
                    restart_bot || true
                fi
                return 1
            fi
        fi
    else
        local dl_url="${tarball_url:-$ARCHIVE_MAIN_URL}"
        local tmp_dir extracted_dir
        tmp_dir="$(mktemp -d)"
        TMP_FILES+=("$tmp_dir")
        step_msg "Downloading update archive from GitHub..."
        if ! curl -fsSL "$dl_url" -o "$tmp_dir/update.tar.gz"; then
            if [ "$dl_url" != "$ARCHIVE_MAIN_URL" ] && curl -fsSL "$ARCHIVE_MAIN_URL" -o "$tmp_dir/update.tar.gz"; then
                :
            else
                err_msg "Failed to download update archive from GitHub."
                if [ "$was_running" -eq 1 ]; then
                    restart_bot || true
                fi
                return 1
            fi
        fi
        tar -xzf "$tmp_dir/update.tar.gz" -C "$tmp_dir"
        extracted_dir="$(find "$tmp_dir" -mindepth 1 -maxdepth 1 -type d | head -n1)"
        if [ -z "$extracted_dir" ] || [ ! -f "$extracted_dir/main.py" ] || [ ! -d "$extracted_dir/bot" ]; then
            err_msg "Downloaded archive does not look like a valid bot release."
            if [ "$was_running" -eq 1 ]; then
                restart_bot || true
            fi
            return 1
        fi

        step_msg "Updating bot files (keeping .env, start_bot.sh, sessions, .mongo, .venv)..."
        for f in main.py install.sh requirements.txt README.md LICENSE VERSION .gitignore; do
            if [ -f "$extracted_dir/$f" ]; then
                cp -f "$extracted_dir/$f" "$BOT_DIR/$f"
            fi
        done
        if [ -d "$extracted_dir/assets" ]; then
            mkdir -p "$BOT_DIR/assets"
            cp -rf "$extracted_dir/assets/." "$BOT_DIR/assets/"
        fi
        rm -rf "$BOT_DIR/bot.new" "$BOT_DIR/bot.old"
        cp -rf "$extracted_dir/bot" "$BOT_DIR/bot.new"
        if [ -d "$BOT_DIR/bot" ]; then
            mv "$BOT_DIR/bot" "$BOT_DIR/bot.old"
        fi
        mv "$BOT_DIR/bot.new" "$BOT_DIR/bot"
        rm -rf "$BOT_DIR/bot.old"
    fi

    chmod +x "$BOT_DIR/install.sh"
    exec "$BOT_DIR/install.sh" _post_update "$was_running"
}

manage_systemd_menu() {
    if ! command -v systemctl >/dev/null 2>&1 || [ ! -d /run/systemd/system ]; then
        warn_msg "systemd is not active on this host."
        return 0
    fi
    if [ -f "$SERVICE_FILE" ]; then
        read -r -p "  Service '$SERVICE_NAME' exists. Remove it? [y/N]: " ans
        if [[ "${ans:-}" =~ ^[Yy]$ ]]; then
            remove_systemd_service
        fi
    else
        install_and_start_systemd
    fi
}

interactive_menu() {
    while true; do
        clear_screen
        local choice=""
        if has_rich_venv; then
            local menu_file menu_py
            menu_file="$(mktemp)"
            menu_py="$(mktemp --suffix=.py)"
            TMP_FILES+=("$menu_file" "$menu_py")
            "$VENV_DIR/bin/python" - "$BOT_DIR" "$SERVICE_NAME" "$menu_file" <<'PY'
import sys
from pathlib import Path
from rich import box
from rich.console import Console
from rich.panel import Panel

console = Console()
console.print(
    Panel(
        "[bold cyan]SpectorDev MusicPlayerBot[/]  [dim]|[/]  [bold white]TUI Control Center[/]\n"
        "[dim]Automated Prerequisites  •  Config Wizard  •  Service Manager[/]",
        border_style="bright_magenta",
        box=box.ROUNDED,
        width=74,
        padding=(0, 2),
    )
)
PY
            print_sys_info
            cat > "$menu_py" <<'PY'
import sys
from pathlib import Path
from rich import box
from rich.console import Console
from rich.prompt import Prompt
from rich.table import Table

svc_exists = Path(sys.argv[1]).exists()
menu_file = Path(sys.argv[2])
console = Console()

menu = Table(title="[bold cyan]Control Center Actions[/]", box=box.ROUNDED, border_style="bright_cyan", width=74, show_header=False, padding=(0, 2))
menu.add_column("Key", style="bold cyan", width=4)
menu.add_column("Action", style="white")
menu.add_row("1", "Full Install / Repair Prerequisites & Configure")
menu.add_row("2", "Configuration Wizard (.env, MongoDB & Helper Login)")
menu.add_row("3", "Start / Restart Bot")
menu.add_row("4", "Stop Bot")
menu.add_row("5", "View Recent Logs")
menu.add_row("6", "Remove Systemd Service" if svc_exists else "Install & Enable Systemd Service")
menu.add_row("7", "Update Bot from GitHub")
menu.add_row("0", "Exit")
console.print(menu)
console.print()
try:
    ans = Prompt.ask("[bold magenta]Select an option[/]", choices=["1", "2", "3", "4", "5", "6", "7", "0"], default="0")
except (KeyboardInterrupt, EOFError):
    ans = "0"
menu_file.write_text(ans, encoding="utf-8")
PY
            "$VENV_DIR/bin/python" "$menu_py" "$SERVICE_FILE" "$menu_file" || exit 0
            choice="$(cat "$menu_file" 2>/dev/null || echo 0)"
        else
            print_banner
            print_sys_info
            printf '  %sSelect an option:%s\n\n' "${C_BOLD}" "${C_RESET}"
            printf '    %s1)%s Full Install / Repair Prerequisites & Configure\n' "${C_CYAN}${C_BOLD}" "${C_RESET}"
            printf '    %s2)%s Configuration Wizard (.env & Helper Account)\n' "${C_CYAN}${C_BOLD}" "${C_RESET}"
            printf '    %s3)%s Start / Restart Bot\n' "${C_CYAN}${C_BOLD}" "${C_RESET}"
            printf '    %s4)%s Stop Bot\n' "${C_CYAN}${C_BOLD}" "${C_RESET}"
            printf '    %s5)%s View Recent Logs\n' "${C_CYAN}${C_BOLD}" "${C_RESET}"
            printf '    %s6)%s Manage Systemd Service\n' "${C_CYAN}${C_BOLD}" "${C_RESET}"
            printf '    %s7)%s Update Bot from GitHub\n' "${C_CYAN}${C_BOLD}" "${C_RESET}"
            printf '    %s0)%s Exit\n\n' "${C_GRAY}${C_BOLD}" "${C_RESET}"
            read -r -p "  ${C_VIOLET}▸ Choice [1-7, 0]: ${C_RESET}" choice
        fi

        case "${choice:-}" in
            1) full_install; break ;;
            2) reconfigure_only; break ;;
            3) restart_bot; read -r -p "  ${C_DIM}Press Enter to return to Control Center...${C_RESET}" _ ;;
            4) stop_bot; read -r -p "  ${C_DIM}Press Enter to return to Control Center...${C_RESET}" _ ;;
            5) printf '\n'; show_logs; printf '\n'; read -r -p "  ${C_DIM}Press Enter to return to Control Center...${C_RESET}" _ ;;
            6) manage_systemd_menu; read -r -p "  ${C_DIM}Press Enter to return to Control Center...${C_RESET}" _ ;;
            7) update_bot_cmd; read -r -p "  ${C_DIM}Press Enter to return to Control Center...${C_RESET}" _ ;;
            0) exit 0 ;;
            *) warn_msg "Invalid choice."; sleep 1 ;;
        esac
    done
}

init_bot_paths() {
    local script_src="${BASH_SOURCE[0]:-}"
    local script_dir=""
    if [ -n "$script_src" ] && [ -f "$script_src" ]; then
        case "$script_src" in
            /dev/fd/*|/proc/self/fd/*) script_dir="" ;;
            *) script_dir="$(cd "$(dirname "$script_src")" && pwd)" ;;
        esac
    fi

    if [ -n "$script_dir" ] && [ -f "$script_dir/main.py" ] && [ -f "$script_dir/requirements.txt" ] && [ -d "$script_dir/bot" ]; then
        BOT_DIR="$script_dir"
    else
        local target_dir="${SPECTOR_INSTALL_DIR:-}"
        if [ -z "$target_dir" ]; then
            if [ -f "$PWD/main.py" ] && [ -f "$PWD/requirements.txt" ] && [ -d "$PWD/bot" ]; then
                target_dir="$PWD"
            elif [ -f "$PWD/Telegram-Bot-Spector-Music/main.py" ] && [ -d "$PWD/Telegram-Bot-Spector-Music/bot" ]; then
                target_dir="$PWD/Telegram-Bot-Spector-Music"
            elif [ -f "$HOME/Telegram-Bot-Spector-Music/main.py" ] && [ -d "$HOME/Telegram-Bot-Spector-Music/bot" ]; then
                target_dir="$HOME/Telegram-Bot-Spector-Music"
            elif [ -w "$PWD" ] && [ "$PWD" != "/" ] && [ "$PWD" != "/tmp" ]; then
                target_dir="$PWD/Telegram-Bot-Spector-Music"
            else
                target_dir="$HOME/Telegram-Bot-Spector-Music"
            fi
        fi

        local is_update_cmd=0
        case "${1:-}" in
            update|upgrade|check-update|--update) is_update_cmd=1 ;;
        esac

        if [ "$is_update_cmd" -eq 1 ] && [ -f "$target_dir/main.py" ] && [ -d "$target_dir/bot" ]; then
            BOT_DIR="$target_dir"
            VENV_DIR="$BOT_DIR/.venv"
            BIN_DIR="$BOT_DIR/.bin"
            ENV_FILE="$BOT_DIR/.env"
            START_SCRIPT="$BOT_DIR/start_bot.sh"
            LOG_FILE="$BOT_DIR/bot.log"
            MONGO_DIR="$BOT_DIR/.mongo"
            SESSIONS_DIR="$BOT_DIR/sessions"
            ASSETS_DIR="$BOT_DIR/assets"
            DOWNLOADS_DIR="$BOT_DIR/downloads"
            export PATH="$BIN_DIR:$HOME/.deno/bin:$PATH"
            cd "$BOT_DIR"
            if [ ! -t 0 ] && { exec </dev/tty; } 2>/dev/null; then
                :
            fi
            return 0
        fi

        if ! command -v git >/dev/null 2>&1; then
            detect_os
            step_msg "Installing git to download repository..."
            run_pkg_install git ca-certificates </dev/null
        fi

        if [ -d "$target_dir/.git" ] && [ -f "$target_dir/main.py" ] && [ -d "$target_dir/bot" ]; then
            step_msg "Existing repository found in $target_dir; checking updates..."
            git -C "$target_dir" -c core.fileMode=false pull --ff-only </dev/null >/dev/null 2>&1 || true
        elif [ -f "$target_dir/main.py" ] && [ -f "$target_dir/requirements.txt" ] && [ -d "$target_dir/bot" ]; then
            ok_msg "Existing project directory found in $target_dir."
        elif [ -e "$target_dir" ] && [ -n "$(ls -A "$target_dir" 2>/dev/null)" ]; then
            err_msg "Directory '$target_dir' exists and is not a MusicPlayerBot checkout. Set SPECTOR_INSTALL_DIR or remove it."
            exit 1
        else
            step_msg "Downloading Telegram-Bot-Spector-Music into $target_dir..."
            git clone "$REPO_URL" "$target_dir" </dev/null
        fi

        if [ ! -f "$target_dir/install.sh" ]; then
            err_msg "install.sh was not found in '$target_dir'."
            exit 1
        fi
        chmod +x "$target_dir/install.sh"
        cd "$target_dir"
        if [ ! -t 0 ] && { exec 3</dev/tty; } 2>/dev/null; then
            exec 3<&-
            exec "$target_dir/install.sh" "$@" </dev/tty
        fi
        exec "$target_dir/install.sh" "$@"
    fi

    VENV_DIR="$BOT_DIR/.venv"
    BIN_DIR="$BOT_DIR/.bin"
    ENV_FILE="$BOT_DIR/.env"
    START_SCRIPT="$BOT_DIR/start_bot.sh"
    LOG_FILE="$BOT_DIR/bot.log"
    MONGO_DIR="$BOT_DIR/.mongo"
    SESSIONS_DIR="$BOT_DIR/sessions"
    ASSETS_DIR="$BOT_DIR/assets"
    DOWNLOADS_DIR="$BOT_DIR/downloads"
    export PATH="$BIN_DIR:$HOME/.deno/bin:$PATH"
}

main_entry() {
    init_bot_paths "$@"

    case "${1:-}" in
        "")
            if [ -x "$VENV_DIR/bin/python" ] && { [ -f "$ENV_FILE" ] || [ -f "$START_SCRIPT" ]; }; then
                interactive_menu
            else
                full_install
            fi
            ;;
        install)
            full_install
            ;;
        reconfigure|config)
            reconfigure_only
            ;;
        start|restart)
            restart_bot
            ;;
        stop)
            stop_bot
            ;;
        systemd)
            manage_systemd_menu
            ;;
        status)
            print_banner
            print_sys_info
            ;;
        logs)
            show_logs
            ;;
        update|upgrade|--update)
            shift || true
            update_bot_cmd "$@"
            ;;
        check-update)
            shift || true
            update_bot_cmd --check "$@"
            ;;
        _post_update)
            shift || true
            _post_update_cmd "${1:-0}"
            ;;
        version|--version|-v)
            printf '%s\n' "$(get_local_version)"
            ;;
        --help|-h|help)
            printf 'Usage: %s [install|reconfigure|start|restart|stop|systemd|status|logs|update|check-update|version]\n' "$0"
            ;;
        *)
            err_msg "Unknown option: $1"
            printf 'Usage: %s [install|reconfigure|start|restart|stop|systemd|status|logs|update|check-update|version]\n' "$0"
            exit 1
            ;;
    esac
}

main_entry "$@"
