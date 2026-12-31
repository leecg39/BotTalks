# 이 컴퓨터의 Claude 세션 목록(이름·상태만, 열쇠 파일은 읽지 않는다). SSH로 다른 컴퓨터에서도 그대로 돌린다.
# 떠 있는 세션(~/.claude/sessions)에 더해, 데스크톱 앱이 기억하는 쉬는 세션(보관하지 않은 것)도 넣는다. 쉬는 세션은 앱 메시지로 깨워 부른다.
# --remote 로 실행하면 원격 서버의 OpenBot 에이전트(Local scripts)와 헤드리스 CLI(claude/codex/gemini)도 함께 찾는다.
import json, glob, os, subprocess, sys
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
    def find_avatar_sig(auto_dir, aid):
        try:
            import re as _re, stat as _stat
            if not isinstance(aid, str) or not _re.match(r'^[A-Za-z0-9][A-Za-z0-9_.-]{0,79}$', aid) or ".." in aid:
                return None
            av_root = os.path.realpath(os.path.join(os.path.dirname(auto_dir), "avatars", "agents"))
            av_dir = os.path.join(av_root, aid)
            if os.path.islink(av_dir) or not os.path.isdir(av_dir):
                return None
            real_ad = os.path.realpath(av_dir)
            if os.path.commonpath([av_root, real_ad]) != av_root or real_ad == av_root:
                return None
            best = None
            for fn in os.listdir(real_ad):
                low = fn.lower()
                if not (low.endswith(".png") or low.endswith(".jpg") or low.endswith(".jpeg") or low.endswith(".webp")):
                    continue
                fp = os.path.join(real_ad, fn)
                st = os.lstat(fp)
                if not _stat.S_ISREG(st.st_mode) or st.st_size <= 0 or st.st_size > 1500000:
                    continue
                cand = (st.st_mtime, fn, st.st_size)
                if best is None or cand[0] > best[0]:
                    best = cand
            if best:
                return f"{best[1]}:{best[2]}:{int(best[0])}"
        except Exception:
            pass
        return None

    class _NoRedirect(urllib.request.HTTPRedirectHandler):
        def redirect_request(self, req, fp, code, msg, headers, newurl):
            return None

    def _safe_loopback_url(raw_url):
        import urllib.parse as _up
        try:
            p = _up.urlsplit(raw_url)
            if p.scheme != "http" or p.username is not None or p.password is not None:
                return None
            host = (p.hostname or "").lower()
            if host not in ("127.0.0.1", "localhost", "::1"):
                return None
            port = p.port or 80
            if not (1 <= port <= 65535):
                return None
            return f"http://{p.netloc}{p.path.rstrip('/')}"
        except Exception:
            return None

    def fetch_ob_agents(auto_dir):
        url_p, tok_p = os.path.join(auto_dir, "url"), os.path.join(auto_dir, "token")
        if not (os.path.isfile(url_p) and os.path.isfile(tok_p)):
            return None
        with open(url_p, "r", encoding="utf-8") as uf:
            ob_url = uf.read().strip()
        with open(tok_p, "r", encoding="utf-8") as tf:
            ob_tok = tf.read().strip()
        clean_url = _safe_loopback_url(ob_url)
        if not clean_url or not ob_tok:
            return None
        req = urllib.request.Request(
            clean_url + "/v1/agents",
            headers={"Authorization": "Bearer " + ob_tok},
            method="GET",
        )
        opener = urllib.request.build_opener(_NoRedirect())
        with opener.open(req, timeout=4) as resp:
            agents = json.loads(resp.read().decode("utf-8"))
        found = []
        if isinstance(agents, list):
            for a in agents:
                if not isinstance(a, dict):
                    continue
                aid = str(a.get("id") or "").strip()
                if not aid:
                    continue
                name = " ".join(str(a.get("name") or aid).split()).strip()[:60] or aid
                status = "running" if a.get("status") == "running" else "idle"
                item = {"kind": "openbot", "agentId": aid, "name": name, "status": status}
                sig = find_avatar_sig(auto_dir, aid)
                if sig:
                    item["avatarSig"] = sig
                found.append(item)
        return found

    ob_found = False
    for d in ob_dirs:
        try:
            res = fetch_ob_agents(d)
            if res is None:
                continue
            out.extend(res)
            ob_found = True
            break
        except Exception:
            continue

    svc_root = os.environ.get("OPENBOT_SERVICE_ROOT") or "/var/lib/openbot"
    if not ob_found and os.name == "posix" and hasattr(os, "geteuid") and os.geteuid() != 0 and os.environ.get("OPENBOT_NO_SUDO") != "1" and os.path.exists(svc_root):
        try:
            svc_auto = os.path.join(svc_root, ".config", "OpenBot", "automation")
            helper = (
                "import json,os,re,stat,sys,urllib.parse,urllib.request\n"
                "class NR(urllib.request.HTTPRedirectHandler):\n"
                " def redirect_request(self,req,fp,code,msg,headers,newurl): return None\n"
                "d=sys.argv[1]\n"
                "u=open(os.path.join(d,'url'),encoding='utf-8').read().strip()\n"
                "t=open(os.path.join(d,'token'),encoding='utf-8').read().strip()\n"
                "p=urllib.parse.urlsplit(u)\n"
                "if p.scheme!='http' or p.username is not None or p.password is not None or (p.hostname or '').lower() not in ('127.0.0.1','localhost','::1') or not (1<=(p.port or 80)<=65535): sys.exit(1)\n"
                "cu=f'http://{p.netloc}{p.path.rstrip(\"/\")}'\n"
                "req=urllib.request.Request(cu+'/v1/agents',headers={'Authorization':'Bearer '+t},method='GET')\n"
                "agents=json.loads(urllib.request.build_opener(NR()).open(req,timeout=4).read().decode('utf-8'))\n"
                "av_root=os.path.realpath(os.path.join(os.path.dirname(d),'avatars','agents'))\n"
                "safe_re=re.compile(r'^[A-Za-z0-9][A-Za-z0-9_.-]{0,79}$')\n"
                "def av_sig(aid):\n"
                " if not isinstance(aid,str) or not safe_re.match(aid) or '..' in aid: return None\n"
                " ad=os.path.join(av_root,aid)\n"
                " if os.path.islink(ad) or not os.path.isdir(ad): return None\n"
                " rad=os.path.realpath(ad)\n"
                " if os.path.commonpath([av_root,rad])!=av_root or rad==av_root: return None\n"
                " best=None\n"
                " for fn in os.listdir(rad):\n"
                "  lo=fn.lower()\n"
                "  if not (lo.endswith('.png') or lo.endswith('.jpg') or lo.endswith('.jpeg') or lo.endswith('.webp')): continue\n"
                "  fp=os.path.join(rad,fn)\n"
                "  try:\n"
                "   st=os.lstat(fp)\n"
                "   if stat.S_ISREG(st.st_mode) and 0<st.st_size<=1500000 and (best is None or st.st_mtime>best[0]): best=(st.st_mtime,fn,st.st_size)\n"
                "  except Exception: pass\n"
                " return f'{best[1]}:{best[2]}:{int(best[0])}' if best else None\n"
                "out=[]\n"
                "for a in (agents if isinstance(agents,list) else []):\n"
                " if not isinstance(a,dict): continue\n"
                " aid=str(a.get('id') or '').strip()\n"
                " if not aid: continue\n"
                " name=' '.join(str(a.get('name') or aid).split()).strip()[:60] or aid\n"
                " it={'kind':'openbot','agentId':aid,'name':name,'status':'running' if a.get('status')=='running' else 'idle'}\n"
                " sig=av_sig(aid)\n"
                " if sig: it['avatarSig']=sig\n"
                " out.append(it)\n"
                "print(json.dumps(out,ensure_ascii=False))\n"
            )
            r = subprocess.run(
                ["sudo", "-n", "-u", "openbot", sys.executable, "-c", helper, svc_auto],
                stdin=subprocess.DEVNULL,
                capture_output=True,
                text=True,
                timeout=8,
            )
            if r.returncode == 0 and r.stdout.strip():
                items = json.loads(r.stdout.strip())
                if isinstance(items, list):
                    out.extend(items)
        except Exception:
            pass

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
