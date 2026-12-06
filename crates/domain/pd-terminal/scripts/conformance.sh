#!/usr/bin/env bash
# Differential test against tmux: runs real programs in a tmux pane, records
# everything they write (pipe-pane), then replays the recording through
# pd-terminal and compares the final screen text and cursor with tmux's.
#
# Usage: crates/domain/pd-terminal/scripts/conformance.sh   (needs tmux, vim, less, top)
set -euo pipefail
cd "$(dirname "$0")/../../../.."
cargo build -q -p pd-terminal --example replay
REPLAY=target/debug/examples/replay
WORK="$(mktemp -d)"
trap 'tmux -L pdconf kill-server 2>/dev/null || true; rm -rf "$WORK"' EXIT
COLS=80 LINES=24
seq 1 200 | sed 's/^/line /' > "$WORK/numbers.txt"
printf 'int main(void) {\n\treturn 0; /* 漢字 wide */\n}\n' > "$WORK/main.c"
pass=0 fail=0

# case NAME KEYS COMMAND: KEYS are tmux send-keys arguments, "-" for none.
case_() {
  local name="$1" keys="$2" cmd="$3" raw="$WORK/$1.raw"
  : > "$raw"
  tmux -L pdconf -f /dev/null new-session -d -s "$name" -x $COLS -y $LINES \
    "export LANG=C.UTF-8 LC_ALL=C.UTF-8; stty -echoctl; sleep 0.3; $cmd; sleep 30"
  tmux -L pdconf set -g default-terminal xterm-256color > /dev/null
  tmux -L pdconf pipe-pane -o -t "$name" "cat >> '$raw'"
  sleep 1.2
  if [ "$keys" != "-" ]; then
    # shellcheck disable=SC2086
    tmux -L pdconf send-keys -t "$name" $keys
    sleep 1
  fi
  tmux -L pdconf capture-pane -p -t "$name" | sed 's/[[:space:]]*$//' > "$WORK/$name.want"
  local want_cursor
  want_cursor="$(tmux -L pdconf display -p -t "$name" '#{cursor_y},#{cursor_x}')"
  # tmux reports a pending wrap as column COLS; pd-terminal keeps the cursor
  # on the last column with a pending-wrap flag (xterm's model). Same state.
  [ "${want_cursor#*,}" = "$COLS" ] && want_cursor="${want_cursor%,*},$((COLS - 1))"
  tmux -L pdconf kill-session -t "$name"
  "$REPLAY" "$raw" $COLS $LINES 2> "$WORK/$name.cursor" | sed 's/[[:space:]]*$//' > "$WORK/$name.got"
  local got_cursor
  got_cursor="$(sed 's/cursor //' "$WORK/$name.cursor")"
  if diff -u "$WORK/$name.want" "$WORK/$name.got" > "$WORK/$name.diff" && [ "$want_cursor" = "$got_cursor" ]; then
    echo "PASS $name ($(wc -c < "$raw") bytes)"
    pass=$((pass + 1))
  else
    echo "FAIL $name: cursor want $want_cursor got $got_cursor"
    head -n 40 "$WORK/$name.diff"
    fail=$((fail + 1))
  fi
}

case_ ls-color - "ls --color=always -la /usr/bin | head -40"
case_ printf-sgr - "printf '\\e[1;31mred\\e[0m \\e[38;5;46mgreen\\e[0m\\n\\ttab\\e[5Gx\\e[2K\\rcleared\\n漢字 wide\\n'"
case_ less - "less -S '$WORK/numbers.txt'"
case_ less-scrolled "Space Space j j" "less '$WORK/numbers.txt'"
case_ vim - "vim -u NONE -N '$WORK/main.c'"
case_ vim-edit "o hello Space world Escape gg" "vim -u NONE -N '$WORK/main.c'"
case_ vim-split ":split Enter :set Space number Enter" "vim -u NONE -N '$WORK/main.c'"
case_ vim-quit ":q! Enter" "vim -u NONE -N '$WORK/main.c'"
case_ top - "top -d 30"
case_ top-quit "q" "top -d 30"
case_ scroll-region - "printf '\\e[2;10r\\e[10;1H'; seq 1 30; printf '\\e[r\\e[24;1Hdone'"

echo "conformance: $pass passed, $fail failed"
[ "$fail" = 0 ]
