#!/usr/bin/env python3
import sys, pathlib

def comments(src):
    i, n, line = 0, len(src), 1
    out = []
    while i < n:
        c = src[i]
        if c == "\n":
            line += 1; i += 1; continue
        if src.startswith("//", i):
            j = src.find("\n", i)
            j = n if j < 0 else j
            out.append((line, src[i:j])); i = j; continue
        if src.startswith("/*", i):
            depth, j, start = 1, i + 2, line
            while j < n and depth:
                if src.startswith("/*", j): depth += 1; j += 2
                elif src.startswith("*/", j): depth -= 1; j += 2
                else:
                    if src[j] == "\n": line += 1
                    j += 1
            out.append((start, src[i:j])); i = j; continue
        if c == "r" and (src.startswith('r"', i) or src.startswith("r#", i)):
            j = i + 1; h = 0
            while j < n and src[j] == "#": h += 1; j += 1
            if j < n and src[j] == '"':
                end = src.find('"' + "#" * h, j + 1)
                end = n if end < 0 else end + 1 + h
                line += src.count("\n", i, end); i = end; continue
        if c == '"':
            j = i + 1
            while j < n and src[j] != '"':
                if src[j] == "\\": j += 1
                j += 1
            line += src.count("\n", i, j); i = j + 1; continue
        if c == "'":
            if i + 2 < n and src[i + 1] == "\\":
                j = src.find("'", i + 2); i = j + 1; continue
            if i + 2 < n and src[i + 2] == "'":
                i += 3; continue
        i += 1
    return out

def main(roots):
    total = 0
    for root in roots:
        for p in sorted(pathlib.Path(root).rglob("*.rs")):
            for ln, text in comments(p.read_text()):
                total += 1
                print(f"{p}:{ln}:{text}")
    print(f"TOTAL {total}", file=sys.stderr)

if __name__ == "__main__":
    main(sys.argv[1:])
