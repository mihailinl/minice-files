#!/usr/bin/env python3
"""Summarise folded stacks (src/profile.rs): the share of samples per function, inclusive and self.
   tools/fold-top.py FILE [N] [--thread NAME] [--under FUNC]"""
import collections, re, sys

def short(name):
    name = re.sub(r"::h[0-9a-f]{16}$", "", name)
    name = re.sub(r"<[^<>]*>", "", re.sub(r"<[^<>]*>", "", re.sub(r"<[^<>]*>", "", name)))
    return name[-110:]

args = sys.argv[1:]
thread = under = None
if "--thread" in args:
    i = args.index("--thread"); thread = args[i + 1]; del args[i:i + 2]
if "--under" in args:
    i = args.index("--under"); under = args[i + 1]; del args[i:i + 2]
path = args[0]; n = int(args[1]) if len(args) > 1 else 30
incl, selfc, threads = collections.Counter(), collections.Counter(), collections.Counter()
total = 0
for line in open(path):
    stack, _, c = line.rstrip().rpartition(" ")
    c = int(c); frames = stack.split(";")
    threads[frames[0]] += c
    if thread and frames[0] != thread:
        continue
    fr = [short(f) for f in frames[1:]]
    if under:
        k = next((i for i, f in enumerate(fr) if under in f), None)
        if k is None:
            continue
        fr = fr[k:]
    total += c
    for f in set(fr):
        incl[f] += c
    if fr:
        selfc[fr[-1]] += c
print("threads:", ", ".join(f"{t} {c}" for t, c in threads.most_common(6)))
print(f"samples: {total}")
print("-- inclusive")
for f, c in incl.most_common(n):
    print(f"{100 * c / total:5.1f}%  {f}")
print("-- self")
for f, c in selfc.most_common(n):
    print(f"{100 * c / total:5.1f}%  {f}")
