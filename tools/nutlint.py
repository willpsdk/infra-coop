"""Cheap sanity check for VScript (.nut) files before handing them to the game.

    python tools/nutlint.py scripts/mp_coop.nut

There is no Squirrel compiler here, so this only catches the things that have
actually bitten us: unbalanced brackets, and constructs the Squirrel 2 VM in
the Portal 2 engine branch does not have.  A clean run means "worth trying",
not "correct" -- the real verdict is in console.log, where a failure reads

    mp_coop.nut line = (57) column = (57) : error expression expected
    FAILED to compile and execute script file named scripts/vscripts/mp_coop.nut
"""

import io
import re
import sys

# Squirrel 2, as embedded in vscript.dll on this branch.
FORBIDDEN = [
    ("<=>", "three-way compare: Squirrel 3 only"),
    ("=>", "lambda arrow: not Squirrel"),
    ("@(", "lambda shorthand: Squirrel 3 only"),
    ("let ", "not Squirrel, use local"),
    ("var ", "not Squirrel, use local"),
    ("null ??", "null-coalescing: not Squirrel"),
    ("...", "varargs syntax differs; use vargv"),
]

# Things that exist but have burned us, so flag them for a second look.
SUSPECT = [
    (r"\bconst\s+\w+\s*=\s*[-\d.]+\s*[eE.]", "float const -- prefer a root slot with <-"),
    (r"\.sort\s*\(", "array.sort with a comparator; verify it returns an int"),
    (r"Vector\s*\([^)]*\)\s*\*", "Vector * scalar: operator support is unreliable"),
    (r"\*\s*Vector\s*\(", "scalar * Vector: operator support is unreliable"),
    (r"\bprint\b(?!l)", "print without newline; printl is usually meant"),
]


def strip(src):
    """Blank out comments and string bodies so scanning does not trip on them."""
    out = []
    i, n = 0, len(src)
    while i < n:
        c = src[i]
        if c == "/" and i + 1 < n and src[i + 1] == "/":
            while i < n and src[i] != "\n":
                out.append(" ")
                i += 1
        elif c == "/" and i + 1 < n and src[i + 1] == "*":
            while i < n and not (src[i] == "*" and i + 1 < n and src[i + 1] == "/"):
                out.append("\n" if src[i] == "\n" else " ")
                i += 1
            out.append("  ")
            i += 2
        elif c == '"':
            out.append('"')
            i += 1
            while i < n and src[i] != '"':
                if src[i] == "\\":
                    out.append(" ")
                    i += 1
                if i < n:
                    out.append("\n" if src[i] == "\n" else " ")
                    i += 1
            out.append('"')
            i += 1
        else:
            out.append(c)
            i += 1
    return "".join(out)


def check(path):
    src = io.open(path, encoding="utf-8").read()
    code = strip(src)
    lines = code.split("\n")
    raw = src.split("\n")
    problems = 0

    for n, line in enumerate(lines, 1):
        for tok, why in FORBIDDEN:
            if tok in line:
                print("  ERROR  %s:%d  %r -- %s" % (path, n, tok, why))
                print("         %s" % raw[n - 1].strip())
                problems += 1
        for pat, why in SUSPECT:
            if re.search(pat, line):
                print("  warn   %s:%d  %s" % (path, n, why))
                print("         %s" % raw[n - 1].strip())

    pairs = {"(": ")", "{": "}", "[": "]"}
    closers = {v: k for k, v in pairs.items()}
    stack = []
    line_no = 1
    for ch in code:
        if ch == "\n":
            line_no += 1
        elif ch in pairs:
            stack.append((ch, line_no))
        elif ch in closers:
            if not stack:
                print("  ERROR  %s:%d  stray %r" % (path, line_no, ch))
                problems += 1
            elif pairs[stack[-1][0]] != ch:
                op, ol = stack.pop()
                print("  ERROR  %s:%d  %r opened at line %d closed by %r"
                      % (path, line_no, op, ol, ch))
                problems += 1
            else:
                stack.pop()
    for op, ol in stack:
        print("  ERROR  %s:%d  %r never closed" % (path, ol, op))
        problems += 1

    print("  %s: %d line(s), %s"
          % (path, len(raw), "%d problem(s)" % problems if problems else "clean"))
    return problems


if __name__ == "__main__":
    targets = sys.argv[1:] or ["scripts/mp_coop.nut"]
    sys.exit(1 if sum(check(t) for t in targets) else 0)
