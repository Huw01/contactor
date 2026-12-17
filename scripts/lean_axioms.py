import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
LEAN = ROOT / "formal" / "physics" / "ContactorPhysics.lean"
README = ROOT / "formal" / "physics" / "README.md"
ALLOWED = {"propext", "Classical.choice", "Quot.sound"}


def theorems(text):
    stack = []
    names = []
    for line in text.splitlines():
        s = line.strip()
        if s.startswith("namespace "):
            stack.append(s.split()[1])
        elif s.startswith("end ") and len(s.split()) == 2:
            name = s.split()[1]
            if stack and stack[-1] == name:
                stack.pop()
        elif s.startswith("theorem "):
            names.append(".".join(stack + [s.split()[1]]))
    return names


def code_without_comments(text):
    out = []
    i = 0
    while i < len(text):
        if text.startswith("/-", i):
            j = text.find("-/", i + 2)
            i = len(text) if j < 0 else j + 2
            continue
        if text.startswith("--", i):
            j = text.find("\n", i)
            i = len(text) if j < 0 else j
            continue
        out.append(text[i])
        i += 1
    return "".join(out)


def claimed():
    m = re.search(r"(\d+) theorems", README.read_text())
    if not m:
        raise SystemExit("verify-lean: README does not claim a theorem count")
    return int(m.group(1))


def main():
    mode = sys.argv[1]
    if mode == "check":
        text = LEAN.read_text()
        names = theorems(text)
        n = claimed()
        if len(names) != n:
            raise SystemExit("verify-lean: %d theorems, README claims %d" % (len(names), n))
        if re.search(r"\bsorry\b", code_without_comments(text)):
            raise SystemExit("verify-lean: sorry in ContactorPhysics.lean")
        print("theorems %d" % len(names))
        return
    text = LEAN.read_text()
    names = theorems(text)
    if mode == "names":
        sys.stdout.write("\n".join(names) + "\n")
        n = claimed()
        if len(names) != n:
            raise SystemExit("verify-lean: %d theorems, README claims %d" % (len(names), n))
        if re.search(r"\bsorry\b", code_without_comments(text)):
            raise SystemExit("verify-lean: sorry in ContactorPhysics.lean")
        return
    if mode == "axioms":
        raw = sys.stdin.read()
        found = {}
        for line in raw.splitlines():
            m = re.search(r"'([^']+)' depends on axioms: \[([^\]]*)\]", line)
            if m:
                axioms = [a.strip() for a in m.group(2).split(",") if a.strip()]
                found[m.group(1)] = axioms
                continue
            m = re.search(r"'([^']+)' does not depend on any axioms", line)
            if m:
                found[m.group(1)] = []
        missing = [name for name in names if name not in found]
        if missing:
            raise SystemExit("verify-lean: no axiom report for %s" % ", ".join(missing))
        bad = []
        empty = []
        standard = []
        for name in names:
            axioms = found[name]
            extra = [a for a in axioms if a not in ALLOWED]
            if extra:
                bad.append("%s: %s" % (name, ", ".join(axioms)))
            elif not axioms:
                empty.append(name)
            elif set(axioms) == ALLOWED and len(axioms) == len(ALLOWED):
                standard.append(name)
            else:
                bad.append("%s: %s" % (name, ", ".join(axioms)))
        print("theorems %d" % len(names))
        print("axioms standard %d" % len(standard))
        print("axioms none %d" % len(empty))
        for name in empty:
            print("  none %s" % name)
        if bad:
            print("axiom failures:")
            for line in bad:
                print("  " + line)
            raise SystemExit(1)
        return
    raise SystemExit("verify-lean: unknown mode")


if __name__ == "__main__":
    main()
