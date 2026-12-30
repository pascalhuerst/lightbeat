#!/usr/bin/env bash
# Build LightBeat here and install it on another Linux computer over ssh:
# the program, its icon and a menu entry, all in the user's home (no sudo).
#
#   contrib/install_on_lightdesk.sh [options] [user@host]
#
#   user@host    where to install; default da@lightdesk.local
#   --no-build   install target/release/lightbeat as it is
#   --udev       also install the udev rule for the Traktor Kontrol X1
#                (asks for the sudo password of the other computer)
#   --run        start LightBeat there afterwards (needs a desktop session)
#
# A build made this way carries no release stamp, so it never looks for
# updates and is not replaced behind your back.
set -euo pipefail

target="da@lightdesk.local"
build=1
udev=0
run=0
for arg in "$@"; do
    case "$arg" in
        --no-build) build=0 ;;
        --udev) udev=1 ;;
        --run) run=1 ;;
        -h|--help) sed -n '2,14p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        -*) echo "unknown option: $arg" >&2; exit 2 ;;
        *) target=$arg ;;
    esac
done

root=$(cd "$(dirname "$0")/.." && pwd)
binary="$root/target/release/lightbeat"

if [[ $build == 1 ]]; then
    # libusb is linked in, so the other computer does not need it installed.
    (cd "$root" && cargo build --release --locked --features vendored-usb)
fi
[[ -x $binary ]] || { echo "no build at $binary (run without --no-build)" >&2; exit 1; }

# One connection for all the steps, so a password is asked for once.
socket=$(mktemp -u "${TMPDIR:-/tmp}/lightbeat-install-XXXXXX")
ssh_opts=(-o ControlMaster=auto -o "ControlPath=$socket" -o ControlPersist=60)
trap 'ssh "${ssh_opts[@]}" -O exit "$target" 2>/dev/null || true' EXIT

remote() { ssh "${ssh_opts[@]}" "$target" "$@"; }

here=$(uname -m)
there=$(remote uname -m)
if [[ $here != "$there" ]]; then
    echo "this computer is $here, $target is $there: the build will not run there" >&2
    exit 1
fi

remote 'mkdir -p ~/.local/bin ~/.local/share/applications ~/.local/share/lightbeat \
    ~/.local/share/icons/hicolor/{48x48,64x64,128x128,256x256,512x512}/apps'

echo "copying to $target ..."
# Under another name first: a running program cannot be written over, but it
# can be replaced, and it then keeps running until it is restarted.
scp "${ssh_opts[@]}" -q "$binary" "$target:.local/bin/lightbeat.new"
for size in 48 64 128 256 512; do
    scp "${ssh_opts[@]}" -q "$root/assets/icon-$size.png" \
        "$target:.local/share/icons/hicolor/${size}x${size}/apps/lightbeat.png"
done
scp "${ssh_opts[@]}" -q "$root/contrib/70-lightbeat-x1.rules" "$target:.local/share/lightbeat/"

# The menu entry is named after the window's application id ("LightBeat"),
# which is how a desktop finds the icon for a running window.
remote 'bash -s' <<'REMOTE'
set -euo pipefail
chmod 755 ~/.local/bin/lightbeat.new
mv -f ~/.local/bin/lightbeat.new ~/.local/bin/lightbeat
cat > ~/.local/share/applications/LightBeat.desktop <<ENTRY
[Desktop Entry]
Type=Application
Name=LightBeat
Comment=Beat-synchronized lighting control
Exec=$HOME/.local/bin/lightbeat
Icon=lightbeat
Terminal=false
Categories=AudioVideo;Audio;
StartupWMClass=LightBeat
ENTRY
# Menus pick the entry and icons up sooner with these; neither is needed.
command -v update-desktop-database >/dev/null && update-desktop-database ~/.local/share/applications 2>/dev/null || true
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q -t ~/.local/share/icons/hicolor 2>/dev/null || true
REMOTE

if [[ $udev == 1 ]]; then
    echo "installing the X1 udev rule (sudo on $target) ..."
    ssh "${ssh_opts[@]}" -t "$target" \
        'sudo install -m 644 ~/.local/share/lightbeat/70-lightbeat-x1.rules /etc/udev/rules.d/ \
         && sudo udevadm control --reload && sudo udevadm trigger'
fi

if remote 'pgrep -x lightbeat >/dev/null'; then
    echo "LightBeat is running on $target: quit and start it again to use the new build."
elif [[ $run == 1 ]]; then
    # Started from the desktop session's own service manager, so it gets the
    # session's display and keeps running when this connection closes.
    remote 'systemd-run --user --quiet --collect ~/.local/bin/lightbeat' \
        || echo "could not start it: is somebody logged in at $target?" >&2
fi

echo "installed: $target:~/.local/bin/lightbeat ($(cd "$root" && git rev-parse --short HEAD 2>/dev/null || echo unknown))"
