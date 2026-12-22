# 下载：DL1–DL6（安全修复动过的地方）、抖音 DY1；Linux 上接着做 T1–T2（移到回收站）和 A1–A3（AppImage）
from lib import *
A = App()
def latest(n=1): return kit("latest", FP, V, n)
def files(): return sorted((p.name, p.stat().st_size) for p in V.iterdir()) if V.exists() else []

def dl1():
    V.mkdir(parents=True, exist_ok=True); mine = V / "Duo test (1).mp4"; mine.write_text("这是用户自己的文件\n", encoding="utf-8")
    r = A.get(SITE + "duo.html"); shot("DL1"); names = [n for n, s in files()]
    same = mine.read_text(encoding="utf-8") == "这是用户自己的文件\n"; new = [n for n in names if n.startswith("Duo test") and n != mine.name and n.endswith(".mp4")]
    ok("DL1", "用户自己的同名文件没被动，新下的是另一个名字", r[0] and same and len(new) == 1, {"原文件没变": same, "新文件": new, "目录": names, "最新": latest(1)})

def fmt(label, more=False):
    A.nav("Downloads"); A.click(".cp-composer .end button", "Best quality|Audio only|1080p|720p"); time.sleep(.5)
    if more: A.click("[role=menu] [role^=menuitem]", "^Other formats$"); time.sleep(.6); 
    shot("DL2-保存成菜单" + ("-其他格式" if more else "")); A.click("[role=menu] [role^=menuitem]", "^" + label, i=-1); time.sleep(.5)

def dl2():
    fmt("Audio only · AAC", True); a = A.get(SITE + "rabbit.html"); fmt("Audio only · MP3"); b = A.get(SITE + "rabbit.html"); fmt("MP4 · Best quality"); shot("DL2")
    f = [n for n, s in files() if n.startswith("Rabbit test")]; ok("DL2", "先后下 AAC、MP3，两个文件都在", a[0] and b[0] and any(n.endswith(".m4a") for n in f) and any(n.endswith(".mp3") for n in f), {"文件": f, "最新": latest(2)})

def playable(title, no, name):
    A.open(title); A.wait("['ready','cant'].includes((__pl()||{}).status)", 14, "预览"); p = A.pl()
    if p["status"] == "ready" and p["paused"]: move(*A.xy(A.rect(".pl-stage"))); A.click(".pl-bar button", "^Play$")
    time.sleep(3); im = shot(no + "-播放"); p = A.pl(); v = p.get("v") or {}; pic = flat(picture(A, im)) if v.get("w") else None
    ok(no, name, p["status"] == "ready" and v["t"] > 1 and pic and pic[1] > 10, {"状态": p["status"], "时间": v.get("t"), "帧": v.get("frames"), "亮度和起伏": pic, "写的": p.get("cant")})

def dl3():
    r = A.get(SITE + "enc.m3u8", 150); x = latest(1); shot("DL3"); ok("DL3", "加密的 M3U8 下得完", r[0] and "1280x720" in x and "aac" in x.lower(), [r[1:], x])
    if r[0]: playable("^enc", "DL3", "加密的 M3U8 能放，画面正常")

def dl4():
    old = {n for n, s in files()}; r = A.get(SITE + "long-title.html"); shot("DL4"); new = [n for n, s in files() if n not in old]; p = max((str(V / n) for n, s in files()), key=len)
    ok("DL4", "特别长的标题：下得完，文件名截短了", r[0] and bool(new) and len(new[0].encode()) <= 255, {"新文件": new, "字节": [len(n.encode()) for n in new], "整条路径多长": len(p), "任务": r[1:]})
    if r[0]: playable(re.escape(new[0][:12]), "DL4", "长标题的素材能放")

def dl5():
    x = kit("leftovers", DATA, V); w = DATA / "work"; rest = [str(p.relative_to(w)) for p in w.rglob("*") if p.is_file()] if w.exists() else []
    ok("DL5", "下完没有留下临时文件", "一共 0 个" in x and not rest, [x, rest[:20]])

def dl6():
    r = A.get("https://www.bilibili.com/video/av89614130", 240); shot("DL6-B站")
    if r[0]: ok("DL6", "B 站视频下得完", True, [r[1:], latest(1)])
    else:
        ok("DL6", "B 站视频（这台机器的网络）", None, r[1]); r = A.get("https://archive.org/details/ElephantsDream", 420); shot("DL6-archive"); ok("DL6", "archive.org 的视频下得完", r[0], [r[1:], latest(1)])
    if r[0]: A.click(f'.cp-job[data-id="{A.last}"]', fx=.3, fy=.2); time.sleep(1); shot("DL6-详情"); title = A.js(f"document.querySelector('.cp-job[data-id=\"{A.last}\"] .cp-job-title').innerText"); playable("^" + re.escape(title[:20]), "DL6", "公开网站的视频能放、有画面")

def dy1():
    for u in ["https://www.douyin.com/video/7693510493986868901", "https://www.douyin.com/video/7704278089505695333", "https://www.douyin.com/note/7657170973843024753"]:
        r = A.get(u, 180); n = u.rsplit("/", 1)[1]; shot(f"DY1-{n}"); err = ""
        if not r[0] and A.has(".cp-job-actions button", None, f'.cp-job[data-id="{A.last}"]'):
            A.click(".cp-job-actions button", "^More$", f'.cp-job[data-id="{A.last}"]'); time.sleep(.4)
            if A.has("[role^=menuitem]", "^Copy error details$"): A.click("[role^=menuitem]", "^Copy error details$"); time.sleep(.5); err = sh(["powershell", "-NoProfile", "-Command", "[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-Clipboard -Raw"])[1] if WIN else sh("xclip -o -selection clipboard", 5)[1]
            else: key("esc")
        ok("DY1", f"抖音 {n}", r[0], {"任务": r[1], "秒": r[2], "错误": err[:1500], "文件": latest(3) if r[0] else ""})

# ---------------- Linux：回收站 ----------------
def pick(*names):
    for n in names: A.click(".lib-tile", n); time.sleep(.2)
def titles(): return A.js("[...document.querySelectorAll('.lib-tile[data-id] .cp-tile-title')].map(e=>e.innerText)")
def t1():
    for f in "abcd": print(A.get(SITE + f + ".mp4", 60))
    A.nav("Library"); n0 = titles(); A.click("button.lib-multi"); pick("^a$", "^b$", "^c$"); time.sleep(.4); im = shot("T1-工具条")
    bar = A.js("(()=>{const b=document.querySelector('.lib-batch'),r=b.getBoundingClientRect();return {h:r.height,w:r.width,over:[...b.querySelectorAll('button')].filter(e=>e.scrollWidth>e.clientWidth+1).map(e=>e.innerText),tops:[...new Set([...b.querySelectorAll('button')].map(e=>Math.round(e.getBoundingClientRect().top+e.offsetHeight/2)))]}})()")
    ok("T1", "工具条没有截断、没挤成两行", not bar["over"] and len(bar["tops"]) == 1, bar)
    A.click(".lib-batch button", "^Move to Trash$"); d = A.wait("(__q('[role=alertdialog],dialog[open]')[0]||{}).innerText", 5); shot("T1-确认框")
    ok("T1", "确认框写 3 项", "3 selected items" in d, d); A.click("[role=alertdialog] button, dialog[open] button", "Move to Trash|^Move", i=-1); time.sleep(1.2); a = titles(); toast = A.text(".cp-toast-layer", 300); shot("T1-提示条")
    A.click(".cp-toast-action", "^Undo$"); time.sleep(1); b = titles(); picked = A.has(".lib-tile[data-picked]"); shot("T1-撤销后"); time.sleep(10); c = titles()
    ok("T1", "移走后三条不见，撤销后都回来、还选着，10 秒后还在", len(a) == len(n0) - 3 and "3 items" in toast and sorted(b) == sorted(n0) and picked == 3 and sorted(c) == sorted(n0), {"提示": toast, "选着": picked, "条数": [len(n0), len(a), len(b), len(c)]}); print(kit("lib", DATA, 8))
def t2():
    A.js("(document.querySelector('.lib-tile[data-picked]').focus(),1)"); key("delete"); d = A.wait("(__q('[role=alertdialog],dialog[open]')[0]||{}).innerText", 5); shot("T2-Delete键")
    A.click("[role=alertdialog] button, dialog[open] button", "Move to Trash|^Move", i=-1); time.sleep(10); x, y = kit("lib", DATA, 8), kit("trash-list")
    ok("T2", "Delete 键：同一个确认框，确认后真的进回收站", "3 selected items" in d and not re.search(r"  [abc]  \|", x) and all(f"{n}.mp4" in y for n in "abc"), [d, x, y])
    (V / "d.mp4").unlink(); A.nav("Library"); A.js("(dispatchEvent(new Event('focus')),1)"); time.sleep(1)
    if not A.has(".lib-batch"): A.click("button.lib-multi")
    pick("^d$", "^Rabbit test"); A.click(".lib-batch button", "^Move to Trash$"); time.sleep(.8); d = A.text("[role=alertdialog],dialog[open]", 600); shot("T2-文件不在"); n = len(titles())
    A.click("[role=alertdialog] button, dialog[open] button", "Move to Trash|^Move", i=-1); time.sleep(9); m = len(titles()); toast = A.text(".cp-toast-layer", 300); shot("T2-之后")
    ok("T2", "文件已经不在的：确认框多一句，删完没报错", "The file for 1 of them is already gone" in d and m == n - 2, [d, toast, n, m])

serve(); A.start()
for no, f in [("DL1", dl1), ("DL2", dl2), ("DL3", dl3), ("DL4", dl4), ("DL5", dl5), ("DL6", dl6)] + ([] if WIN else [("T1", t1), ("T2", t2)]) + [("DY1", dy1), ("DL5b", dl5)]: step(no, f)
print("\n".join(f"{s:>12}  {n}" for n, s in files())); step("收尾", lambda: ok("收尾", "关窗口后程序退出、没有残留进程", A.quit() and "captae-desktop" not in kit("procs"), kit("procs"))); finish()
