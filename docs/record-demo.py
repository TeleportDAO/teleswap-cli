#!/usr/bin/env python3
"""Record the README demo as an asciinema v2 cast — no fakery.

Spawns a real bash in a PTY, types the demo script with human-ish timing
(install → `teleswap tui` browsing → `teleswap interactive` live quote),
and captures every output byte with timestamps into docs/demo.cast.

Render the GIF with agg afterwards (see docs/README-demo.md):

    python3 docs/record-demo.py
    agg --font-dir ~/.local/share/fonts/jbmono --font-family "JetBrains Mono" \
        --font-size 15 --fps-cap 24 --last-frame-duration 3 \
        --theme 0a0a0a,e5e5e5,0a0a0a,ef4444,22c55e,f7931a,60a5fa,c084fc,22d3ee,e5e5e5 \
        docs/demo.cast docs/demo.gif

Requires: the repo built (target/release), network access to the live
TeleSwap API, and `teleswap`-compatible terminal size 120x36.
"""

import json
import os
import pty
import select
import sys
import termios
import struct
import fcntl
import time

COLS, ROWS = 120, 36
TYPE_DELAY = 0.045  # seconds per character — looks like typing

ESC = "\x1b"
ENTER = "\r"

# The demo script: (action, payload) tuples.
# "type" = per-character with echo, "key" = single burst, "wait" = seconds.
SCRIPT = [
    ("type", "# install the TeleSwap CLI\r"),
    ("wait", 0.9),
    ("type", "cargo install --path . --target-dir target\r"),
    ("wait", 5.5),
    ("type", "clear\r"),
    ("wait", 0.4),
    ("type", "teleswap\r"),
    ("wait", 4.0),          # the branded welcome splash
    ("type", "# browse the live dashboard\r"),
    ("wait", 0.9),
    ("type", "teleswap tui\r"),
    ("wait", 5.0),          # overview: live BTC price, networks, lockers, fees
    ("key", "2"),            # tokens tab
    ("wait", 2.5),
    ("key", "j"),
    ("wait", 0.4),
    ("key", "j"),
    ("wait", 0.4),
    ("key", "j"),
    ("wait", 0.4),
    ("key", "j"),
    ("wait", 1.0),
    ("key", "n"),            # cycle the network filter
    ("wait", 1.6),
    ("key", "n"),
    ("wait", 2.0),
    ("key", "q"),            # exit the TUI
    ("wait", 1.5),
    ("type", "# live quotes in the interactive shell\r"),
    ("wait", 0.9),
    ("type", "teleswap interactive\r"),
    ("wait", 2.0),
    ("type", "quote wrap --amount 0.002 --to ethereum --token USDC\r"),
    ("wait", 7.5),           # live cross-chain quote via the Across bridge
    ("type", "exit\r"),
    ("wait", 1.5),
    ("type", "exit\r"),      # leave bash -> EOF
]

# TeleSwap-green bash prompt (readline-safe escapes).
PROMPT = "\\[\\x1b[1;38;2;34;197;94m\\]❯\\[\\x1b[0m\\] "


def main() -> int:
    out_path = os.path.join(os.path.dirname(__file__), "demo.cast")
    pid, master = pty.fork()
    if pid == 0:  # child: a clean interactive bash in the repo root
        env = dict(os.environ)
        env.update(
            TERM="xterm-256color",
            COLORTERM="truecolor",
            PS1=PROMPT.replace("\\x1b", "\x1b"),
            PROMPT_COMMAND="",
        )
        env.pop("NO_COLOR", None)
        os.execvpe("bash", ["bash", "--noprofile", "--norc"], env)

    fcntl.ioctl(master, termios.TIOCSWINSZ, struct.pack("HHHH", ROWS, COLS, 0, 0))

    events: list[tuple[float, str]] = []
    start = time.monotonic()

    def drain(until: float) -> None:
        """Capture output until the deadline (relative seconds)."""
        while True:
            remaining = until - (time.monotonic() - start)
            if remaining <= 0:
                return
            ready, _, _ = select.select([master], [], [], min(remaining, 0.05))
            if master in ready:
                try:
                    chunk = os.read(master, 65536)
                except OSError:
                    return
                if not chunk:
                    return
                events.append(
                    (time.monotonic() - start, chunk.decode("utf-8", "replace"))
                )

    drain((time.monotonic() - start) + 0.8)  # banner/prompt
    for action, payload in SCRIPT:
        if action == "wait":
            drain((time.monotonic() - start) + float(payload))
        elif action == "type":
            for ch in str(payload):
                os.write(master, ch.encode())
                drain((time.monotonic() - start) + TYPE_DELAY)
        elif action == "key":
            os.write(master, str(payload).encode())
            drain((time.monotonic() - start) + 0.05)
    drain((time.monotonic() - start) + 1.0)  # trailing output
    os.close(master)
    os.waitpid(pid, 0)

    header = {
        "version": 2,
        "width": COLS,
        "height": ROWS,
        "timestamp": int(time.time()),
        "title": "teleswap-cli demo — install, TUI, interactive quote",
        "env": {"TERM": "xterm-256color", "SHELL": "bash"},
    }
    with open(out_path, "w", encoding="utf-8") as f:
        f.write(json.dumps(header) + "\n")
        for ts, data in events:
            f.write(json.dumps([round(ts, 4), "o", data]) + "\n")
    print(f"wrote {out_path} ({len(events)} events, {events[-1][0]:.1f}s)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
