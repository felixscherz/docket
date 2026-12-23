#!/bin/sh
# Try the spike by hand, with a docket of its own (never the real one):
#   try.sh        installs ~/Applications/docket-spike.app, starts it and sends a notification to click
#   try.sh stop   ends it and removes the app and its files
# Needs `cargo build --workspace` first.
set -e
cd "$(dirname "$0")"
R=$(cd ../.. && pwd); S=${TMPDIR:-/tmp}/docket-app-try; APP=$HOME/Applications/docket-spike.app; ID=dev.docket.spike2; export ID
export DOCKET_CONFIG_DIR=$S/config DOCKET_STATE_DIR=$S/state
unset DOCKET_SESSION DOCKET_STARTED_BY
if [ "$1" = stop ]; then
  osascript -e "quit app id \"$ID\"" || true
  "$S/bin/dk" serve stop || true
  rm -rf "$APP" "$S"; exit
fi
[ -e "$S" ] && { echo "already set up; run try.sh stop first"; exit 1; }
mkdir -p "$S/config" "$S/state" "$S/bin" "$S/proj" "$HOME/Applications"
cp "$R/target/debug/dk" "$R/target/debug/dk-web" "$S/bin/"
printf '#!/bin/sh\nexec "%s/bin/dk" __fake-agent\n' "$S" > "$S/bin/fake"; chmod +x "$S/bin/fake"
cat > "$S/config/config.toml" <<C
bots = []
projects = []
harness = "fake"
[launchers]
fake = { acp = ["$S/bin/fake"] }
[[on]]
event = "session.waiting"
run = "nc -U -w1 '$S/state/app.sock'"
C
./bundle.sh "$HOME/Applications"
/usr/bin/open -n "$APP" --env DOCKET_CONFIG_DIR="$DOCKET_CONFIG_DIR" --env DOCKET_STATE_DIR="$DOCKET_STATE_DIR" --env DK="$S/bin/dk" --env DK_WEB="$S/bin/dk-web"
echo "Allow notifications for docket-spike (the prompt is at the top right)…"
i=0; until grep -q 'UN permission' "$S/state/app-spike.log" 2>/dev/null; do i=$((i+1)); [ $i -gt 120 ] && { echo "no answer to the prompt"; exit 1; }; sleep 1; done
grep 'UN permission' "$S/state/app-spike.log"
cd "$S/proj"; git init -q -b main .; git -c user.name=t -c user.email=t@example.com commit -q --allow-empty -m init
"$S/bin/dk" init >/dev/null
"$S/bin/dk" session new project:proj --prompt permission
echo "Close the window, then click the notification: it should open the chat that waits. Then try ⌘1, ⌘2 and ⌘W."
echo "Log: $S/state/app-spike.log. When done: $0 stop"
