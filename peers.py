# 이 컴퓨터의 Claude 세션 목록(이름·상태만, 열쇠 파일은 읽지 않는다). SSH로 다른 컴퓨터에서도 그대로 돌린다.
# 떠 있는 세션(~/.claude/sessions)에 더해, 데스크톱 앱이 기억하는 쉬는 세션(보관하지 않은 것)도 넣는다. 쉬는 세션은 앱 메시지로 깨워 부른다.
# --remote 로 실행하면 원격 서버의 OpenBot 에이전트(Local scripts)와 헤드리스 CLI(claude/codex/gemini)도 함께 찾는다.
import json, glob, os, sys
import urllib.request

live, out = {}, []
for f in glob.glob(os.path.expanduser("~/.claude/sessions/*.json")):
    try:
        d = json.load(open(f)); os.kill(int(d["pid"]), 0)
        if d.get("name") and d.get("messagingSocketPath"):
            live[d["sessionId"]] = d
    except Exception:
        pass
seen, byid = set(), {}
desktop_dirs = [
    os.path.expanduser("~/Library/Application Support/Claude"),
    os.path.expanduser("~/.config/Claude"),
]
xdg = os.environ.get("XDG_CONFIG_HOME")
if xdg:
    xdg_claude = os.path.join(xdg, "Claude")
    if xdg_claude not in desktop_dirs:
        desktop_dirs.append(xdg_claude)
for base in desktop_dirs:
    for f in glob.glob(os.path.join(base, "claude-code-sessions/*/*/local_*.json")):
        try:
            d = json.load(open(f))
            if not d.get("sessionId", "").startswith("local_"): continue
            if d["sessionId"] in byid and (byid[d["sessionId"]].get("lastActivityAt") or 0) >= (d.get("lastActivityAt") or 0): continue  # 계정 폴더마다 같은 세션 파일이 있을 수 있다
            byid[d["sessionId"]] = d
        except Exception:
            pass
for d in byid.values():
    try:
        if d.get("isArchived"): continue
        l = live.get(d.get("cliSessionId")) or next((x for x in live.values() if x.get("hostSessionId") == d["sessionId"]), None)
        if l: seen.add(l["sessionId"])
        out.append({"sessionId": l["sessionId"] if l else None, "appId": d["sessionId"], "name": (d.get("title") or (l or {}).get("name") or "").strip() or "이름 없는 세션",
                    "status": l.get("status") if l else "resting", "bridgeSessionId": (l or {}).get("bridgeSessionId"), "last": d.get("lastActivityAt") or 0})
    except Exception:
        pass
gone = {i for i, d in byid.items() if d.get("isArchived")}
for k, d in live.items():  # 앱 밖(터미널)에서 띄운 세션. 보관한 세션은 떠 있어도 넣지 않는다
    if k not in seen and d.get("hostSessionId") not in gone and not any(x.get("cliSessionId") == k for i, x in byid.items() if i in gone):
        out.append({"sessionId": k, "appId": d.get("hostSessionId"), "name": d["name"], "status": d.get("status"), "bridgeSessionId": d.get("bridgeSessionId"), "last": d.get("updatedAt") or 0})
out.sort(key=lambda x: (x["status"] == "resting", -(x["last"] or 0)))

if "--remote" in sys.argv[1:]:
    # 1) OpenBot 에이전트(Local scripts). 토큰은 메모리에만 두고 절대 출력하지 않는다.
    ob_dirs = []
    if os.environ.get("OPENBOT_AUTOMATION_DIR"):
        ob_dirs.append(os.environ["OPENBOT_AUTOMATION_DIR"])
    ob_dirs.append(os.path.join(os.environ.get("XDG_CONFIG_HOME") or os.path.expanduser("~/.config"), "OpenBot", "automation"))
    ob_dirs.append(os.path.expanduser("~/Library/Application Support/OpenBot/automation"))
    ob_dirs.append("/var/lib/openbot/.config/OpenBot/automation")
    if os.environ.get("APPDATA"):
        ob_dirs.append(os.path.join(os.environ["APPDATA"], "OpenBot", "automation"))
    for d in ob_dirs:
        try:
            url_p, tok_p = os.path.join(d, "url"), os.path.join(d, "token")
            if not (os.path.isfile(url_p) and os.path.isfile(tok_p)):
                continue
            with open(url_p, "r", encoding="utf-8") as uf:
                ob_url = uf.read().strip()
            with open(tok_p, "r", encoding="utf-8") as tf:
                ob_tok = tf.read().strip()
            if not ob_url or not ob_tok:
                continue
            try:
                req = urllib.request.Request(
                    ob_url.rstrip("/") + "/v1/agents",
                    headers={"Authorization": "Bearer " + ob_tok},
                    method="GET",
                )
                with urllib.request.urlopen(req, timeout=4) as resp:
                    agents = json.loads(resp.read().decode("utf-8"))
                if isinstance(agents, list):
                    for a in agents:
                        if not isinstance(a, dict):
                            continue
                        aid = str(a.get("id") or "").strip()
                        if not aid:
                            continue
                        name = " ".join(str(a.get("name") or aid).split()).strip()[:60] or aid
                        status = "running" if a.get("status") == "running" else "idle"
                        out.append({"kind": "openbot", "agentId": aid, "name": name, "status": status})
            except Exception:
                pass
            break
        except Exception:
            continue

    # 2) 헤드리스 CLI 도구(claude, codex, gemini)
    search_dirs = [p for p in os.environ.get("PATH", "").split(os.pathsep) if p]
    nvm_dirs = sorted(glob.glob(os.path.expanduser("~/.nvm/versions/node/*/bin")), reverse=True)
    for extra in [
        os.path.expanduser("~/.local/bin"),
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/usr/bin",
        os.path.expanduser("~/.npm-global/bin"),
        *nvm_dirs,
    ]:
        if extra and extra not in search_dirs:
            search_dirs.append(extra)
    exts = (".exe", ".cmd", ".bat") if os.name == "nt" else ("",)
    for tool_id, label in (("claude", "Claude Code"), ("codex", "Codex"), ("gemini", "Gemini CLI")):
        found = False
        for d in search_dirs:
            for ext in exts:
                p = os.path.join(d, tool_id + ext)
                try:
                    if os.path.isfile(p) and os.access(p, os.X_OK):
                        found = True
                        break
                except Exception:
                    pass
            if found:
                break
        if found:
            out.append({"kind": "tool", "tool": tool_id, "name": label, "harness": tool_id, "status": "idle"})

print(json.dumps(out, ensure_ascii=False))
