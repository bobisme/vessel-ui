#!/usr/bin/env python3
"""Print one demo agent screen for scripts/screenshots.sh.

The demo agents print fixed transcripts so the README screenshots look the
same on every machine and show nothing private.

Usage: demo_screens.py NAME   (security-review, flaky-fix, notes)
"""

import sys

RESET = "\033[0m"
BOLD = "\033[1m"
DIM = "\033[2m"
ITALIC = "\033[3m"


# The 16 basic colors, so the viewer's theme decides how they look.
RED, GREEN, YELLOW, BLUE, MAGENTA, CYAN = (f"\033[3{n}m" for n in range(1, 7))
GRAY = "\033[90m"


def security_review() -> str:
    return f"""\
{BOLD}›{RESET} Review teapot's auth changes in bn-1n7m for security issues.

{GREEN}•{RESET} {BOLD}Explored{RESET}
  {GRAY}└{RESET} Read src/auth/session.rs, src/auth/token.rs
    Search {CYAN}unsafe|unwrap\\(\\){RESET} in src/auth

{GREEN}•{RESET} {BOLD}Ran{RESET} cargo audit
  {GRAY}└{RESET} Crate:    time 0.1.45
    Warning:  {YELLOW}RUSTSEC-2020-0071{RESET} potential segfault in time

{GREEN}•{RESET} {BOLD}Findings so far{RESET}
  1. {RED}{BOLD}high{RESET}  src/auth/token.rs:88
     Tokens are compared with ==, which leaks timing.
     Use constant_time_eq.
  2. {YELLOW}{BOLD}med{RESET}   src/auth/session.rs:142
     The session id is logged at debug level.
  3. {BLUE}{BOLD}low{RESET}   Cargo.lock pins time 0.1.45.

{GREEN}•{RESET} {BOLD}Running{RESET} cargo test -p teapot-auth
  {GRAY}└{RESET} test token::tests::rejects_expired ... {GREEN}ok{RESET}
    test token::tests::rejects_tampered ... {GREEN}ok{RESET}
    test session::tests::rotates_on_login ... {GREEN}ok{RESET}

{CYAN}◦{RESET} Working {GRAY}(4m 12s • esc to interrupt){RESET}
"""


def flaky_fix() -> str:
    width = 70
    border = YELLOW

    def row(text: str = "", plain: str | None = None) -> str:
        shown = text if plain is None else plain
        return f"{border}│{RESET} {text}{' ' * (width - 4 - len(shown))} {border}│{RESET}"

    cmd = "for i in $(seq 50); do cargo test scan_timing || break; done"
    lines = [
        f"{BOLD}●{RESET} scan_timing fails about one run in twenty on CI. I'll run it",
        "  in a loop to reproduce the failure before changing anything.",
        "",
        f"{BOLD}●{RESET} {BOLD}Read{RESET}(src/scan/timing.rs)",
        f"  {GRAY}⎿  Read 212 lines{RESET}",
        "",
        f"{border}╭{'─' * (width - 2)}╮{RESET}",
        row(f"{BOLD}Bash command{RESET}", "Bash command"),
        row(),
        row(f"  {cmd}", f"  {cmd}"),
        row(f"  {GRAY}Run scan_timing 50 times to reproduce the flake{RESET}",
            "  Run scan_timing 50 times to reproduce the flake"),
        row(),
        row("Do you want to proceed?"),
        row(f"{border}❯{RESET} {border}1. Yes{RESET}", "❯ 1. Yes"),
        row("  2. Yes, and don't ask again for cargo test"),
        row("  3. No, and tell me what to do differently"),
        f"{border}╰{'─' * (width - 2)}╯{RESET}",
    ]
    return "\n".join(lines) + "\n"


def notes() -> str:
    return f"""\
{MAGENTA}{BOLD}# Kettle handoff{RESET}

{BOLD}Done{RESET}
- {GREEN}✓{RESET} Boil detection reads the new sensor
- {GREEN}✓{RESET} Keep-warm mode times out after 30 min
- {GREEN}✓{RESET} Release notes drafted in docs/0.4.md

{BOLD}Open{RESET}
- {YELLOW}○{RESET} Firmware upload over BLE drops at 60%
  {GRAY}(see bn-3k9a; needs a hardware unit){RESET}
- {YELLOW}○{RESET} Translate the setup guide

{ITALIC}{GRAY}Waiting for the next task.{RESET}
"""


SCREENS = {
    "security-review": security_review,
    "flaky-fix": flaky_fix,
    "notes": notes,
}

if __name__ == "__main__":
    # Start from a blank screen (hides the shell's startup output).
    sys.stdout.write("\033[H\033[2J" + SCREENS[sys.argv[1]]())
    sys.stdout.flush()
