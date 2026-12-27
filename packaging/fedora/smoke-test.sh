#!/bin/sh
# Starts the installed tapwm in a window of a desktop without a screen, and a terminal and
# the on-screen keyboard in it. For the workflow in .github/workflows/fedora.yml.
set -eu

tapwm --version
tap-settings --version
tap-lock --version
tap-progress --version
tap-profile --version
XDG_RUNTIME_DIR=$(mktemp -d)
export XDG_RUNTIME_DIR
cat >"$XDG_RUNTIME_DIR/sway" <<END
exec sh -c 'tapwm --backend winit -e "tapboard" -e "foot touch $XDG_RUNTIME_DIR/worked" 2>$XDG_RUNTIME_DIR/log'
END
export WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1
export LIBGL_ALWAYS_SOFTWARE=1
timeout 60 sway -c "$XDG_RUNTIME_DIR/sway" >"$XDG_RUNTIME_DIR/sway.log" 2>&1 &
trap "kill $! 2>/dev/null || true" EXIT

for _ in $(seq 40); do
    if [ -e "$XDG_RUNTIME_DIR/worked" ] && pgrep -x tapboard >/dev/null; then
        sleep 2
        pgrep -x tapwm >/dev/null && pgrep -x tapboard >/dev/null && echo "It works" && exit
    fi
    sleep 1
done
cat "$XDG_RUNTIME_DIR/sway.log" "$XDG_RUNTIME_DIR/log" || true
exit 1
