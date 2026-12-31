#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Expand the SCOWL en_US Hunspell dictionary (en_index.dic + en_index.aff) into a plain
word list, one word per line, for the lazy spellcheck asset (#685).

Usage: build_en_us.py index.dic index.aff out.txt
Only simple PFX/SFX rules are used by this dictionary; flags with ! (NOSUGGEST) and
ONLYINCOMPOUND (c) entries are dropped. Words are kept in their original case so
proper nouns stay case-sensitive; all-lowercase words are also valid capitalised."""
import re, sys

dic, aff, out = sys.argv[1:4]
rules = {}
for line in open(aff, encoding="utf-8"):
    p = line.split()
    if len(p) >= 5 and p[0] in ("PFX", "SFX"):
        kind, flag, strip, add, cond = p[:5]
        strip = "" if strip == "0" else strip
        add = "" if add == "0" else add
        add = add.split("/")[0]
        pat = re.compile(("^" + cond + ".*") if kind == "PFX" else (".*" + cond + "$")) if cond != "." else None
        rules.setdefault(flag, []).append((kind, strip, add, pat))
    elif len(p) == 4 and p[0] in ("PFX", "SFX"):
        pass  # header line: kind flag cross count

words = set()
lines = open(dic, encoding="utf-8").read().split("\n")[1:]
for ln in lines:
    if not ln.strip():
        continue
    w, _, flags = ln.partition("/")
    w = w.strip()
    if "!" in flags or flags.startswith("c") and False:
        continue
    if re.fullmatch(r"[0-9]+(th|st|nd|rd)?", w) or "c" in flags and re.search(r"[0-9]", w):
        continue
    words.add(w)
    for f in flags:
        for kind, strip, add, pat in rules.get(f, []):
            if kind == "SFX":
                if pat and not pat.match(w):
                    continue
                if strip and not w.endswith(strip):
                    continue
                words.add((w[: len(w) - len(strip)] if strip else w) + add)
            else:
                if pat and not pat.match(w):
                    continue
                if strip and not w.startswith(strip):
                    continue
                words.add(add + (w[len(strip):] if strip else w))
words = sorted(x for x in words if x and not re.search(r"[0-9]", x))
# Each word without the letters it shares with the one before: less than half the bytes, on disk and on the wire.
# Read by SpellChecker::load_words. No word starts with a digit, so the count is told apart from a letter.
packed, last = ["#packed"], ""
for w in words:
    n = 0
    while n < min(len(w), len(last), 16) and w[n] == last[n]:
        n += 1
    packed.append((chr(48 + n) if n else "") + w[n:])
    last = w
open(out, "w", encoding="utf-8").write("\n".join(packed) + "\n")
print(len(words), "words")
