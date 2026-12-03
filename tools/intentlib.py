"""Shared helpers for the intent-model data tools."""
import json, pathlib, re, subprocess
ROOT = pathlib.Path(__file__).resolve().parent.parent
STR = re.compile(r'"((?:[^"\\]|\\.)*)"')
NUM = re.compile(r'(?<![A-Za-z_])-?\d+(?:\.\d+)?(?![A-Za-z_])')

def route(lines):
    """Routes requests with `osbox --route-lines` (never runs anything)."""
    if not lines:
        return []
    out = subprocess.run([str(ROOT / "target/release/osbox"), "--route-lines"], input="\n".join(l.replace("\n", " ") for l in lines) + "\n", capture_output=True, text=True, env={**__import__("os").environ, "OSBOX_INTENT": "off"}).stdout.splitlines()
    assert len(out) == len(lines), "routing stopped early (crash?)"
    res = []
    for l in out:
        r = json.loads(l)["routed"] or {}
        res.append(r.get("act") or ("REPLY" if "reply" in r else None))
    return res

def shape(act):
    if act is None:
        return None
    # Apple's guide pages and OSBox's own how-to guides: all "how do I…" answers.
    if act.startswith(("Everyday(Apple(", "Everyday(AppleChoices(", "Everyday(Guide(")):
        return "GUIDE"
    return NUM.sub("<n>", STR.sub("<s>", act))

def family(act_or_shape):
    s = act_or_shape if "<" in (act_or_shape or "") or act_or_shape in ("GUIDE", "NONE", None) else shape(act_or_shape)
    if s in ("GUIDE", "NONE", None, "REPLY"):
        return s
    i = min([p for p in (s.find("<s>"), s.find("<n>")) if p >= 0], default=-1)
    if i < 0:
        return s
    # Constructor names on the way down to the first detail. A struct variant is
    # written "Call { who: … }": its name comes before a space, so it is kept.
    path, name, last = [], "", ""
    for ch in s[:i]:
        if ch.isalnum() or ch == "_":
            name += ch
        elif ch in "({":
            n = name or last
            if n:
                path.append(n)
            name = last = ""
        elif ch in ")}":
            if path:
                path.pop()
            name = last = ""
        elif ch == " ":
            if name:
                last = name
            name = ""
        else:
            name = last = ""
    return "(".join(path) + ")" * (len(path) - 1) if path else s
