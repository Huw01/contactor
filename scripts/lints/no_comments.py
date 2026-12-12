import ast, io, os, re, subprocess, sys, tokenize

REPO = os.environ["REPO"]
scope = re.compile(os.environ.get("NC_SCOPE", "."))
files = [f for f in subprocess.check_output(["git", "ls-files", "*.py", "*.sh"], cwd=REPO, text=True).split() if scope.search(f)]
found = []
for f in files:
    src = open(os.path.join(REPO, f)).read()
    if f.endswith(".py"):
        for t in tokenize.generate_tokens(io.StringIO(src).readline):
            if t.type == tokenize.COMMENT and not (t.start[0] == 1 and t.string.startswith("#!")):
                found.append("%s:%d: %s" % (f, t.start[0], t.string[:70]))
        for n in ast.walk(ast.parse(src)):
            if isinstance(n, (ast.Module, ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)) and ast.get_docstring(n, clean=False) is not None:
                found.append("%s:%d: docstring" % (f, n.body[0].lineno))
    else:
        in_heredoc = None
        for i, l in enumerate(src.split("\n"), 1):
            if in_heredoc:
                if l.strip() == in_heredoc:
                    in_heredoc = None
                continue
            m = re.search(r"<<-?\s*['\"]?(\w+)['\"]?", l)
            if m:
                in_heredoc = m.group(1)
            if re.match(r"\s*#", l) and not (i == 1 and l.startswith("#!")):
                found.append("%s:%d: %s" % (f, i, l.strip()[:70]))
            elif re.search(r"\s#\s", l) and not re.search(r"['\"].*#.*['\"]", l):
                found.append("%s:%d: %s" % (f, i, l.strip()[:70]))
for x in found:
    print(x)
print(("PASS  " if not found else "FAIL  ") + "no comments or docstrings in tracked .py/.sh (%d violations, %d files)" % (len(found), len(files)))
sys.exit(1 if found else 0)
