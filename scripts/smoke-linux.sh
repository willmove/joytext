#!/usr/bin/env bash
set -euo pipefail

backend=${1:?Pass a backend: x11 or wayland}
app=$(realpath -- "${2:?Pass the executable or AppImage}")
scratch=$(mktemp -d)
cleanup() {
    local result=$?
    if (( result != 0 )); then
        cat "$scratch"/*.log >&2 || true
    fi
    if [[ -n ${app_pid:-} ]]; then
        kill "$app_pid" 2>/dev/null || true
        wait "$app_pid" 2>/dev/null || true
    fi
    if [[ -n ${weston_pid:-} ]]; then
        kill "$weston_pid" 2>/dev/null || true
        wait "$weston_pid" 2>/dev/null || true
    fi
    rm -r -- "$scratch"
}
trap cleanup EXIT

cd "$scratch"
mkdir -m 700 runtime config
export XDG_RUNTIME_DIR="$scratch/runtime"
export JOYTEXT_CONFIG_DIR="$scratch/config"
export APPIMAGE_EXTRACT_AND_RUN=1
unset WAYLAND_DISPLAY WAYLAND_SOCKET
printf '%s\n' '{"language":"fr"}' > config/settings.json
printf '%s\n' 'package main' 'func main() {}' > 'joytext smoke.go'

case "$backend" in
    wayland)
        unset DISPLAY
        weston --backend=headless-backend.so --use-pixman --socket=joytext-wayland --idle-time=0 \
            > weston.log 2>&1 &
        weston_pid=$!
        for ((attempt = 0; attempt < 100; attempt++)); do
            [[ -S runtime/joytext-wayland ]] && break
            kill -0 "$weston_pid"
            sleep 0.1
        done
        [[ -S runtime/joytext-wayland ]]
        export WAYLAND_DISPLAY=joytext-wayland WAYLAND_DEBUG=client
        ;;
    x11)
        : "${DISPLAY:?Run the X11 smoke test under xvfb-run or a desktop session}"
        ;;
    *)
        echo "Unknown desktop backend: $backend" >&2
        exit 1
        ;;
esac

# Run from a separate directory and pass a relative filename with spaces through AppRun.
"$app" 'joytext smoke.go' > joytext.log 2>&1 &
app_pid=$!
for ((attempt = 0; attempt < 150; attempt++)); do
    kill -0 "$app_pid"
    if [[ "$backend" == wayland ]]; then
        if grep -Eq 'xdg_toplevel.*set_title\("joytext smoke\.go' joytext.log \
            && grep -Eq 'wl_surface.*attach\(' joytext.log; then
            echo 'JoyText opened the sample and drew a Wayland window.'
            exit 0
        fi
    elif xdotool search --onlyvisible --name '^joytext smoke\.go.*JoyText$' > /dev/null; then
        echo 'JoyText opened the sample in an X11 window.'
        exit 0
    fi
    sleep 0.1
done
echo 'Timed out waiting for the JoyText window.' >&2
exit 1
