# 播放器：PV1 快捷键和拖进度、PV2 字幕和各种格式、PV3 音量和全屏；开头是 P4（装好以后第一次打开）
from lib import *
A = App(); LONG = T / "site" / "long.mp4"
VID = "(__pl()||{}).v"

def p4():
    A.start(); shot("P4-首次打开")
    A.click(".cp-side button", "^Settings$"); time.sleep(1); shot("P4-设置")
    groups = A.js("[...document.querySelectorAll('.cp-set-h')].map(e=>e.innerText)"); whole = A.text("dialog[open], [role=dialog]", 9000)
    ok("P4", "设置里没有「手机」这一组", bool(groups) and not any(re.search("phone", g, re.I) for g in groups), groups)
    A.rect(".cp-set-h", "^About Captae$"); time.sleep(.5); shot("P4-关于")
    ok("P4", "关于里写 1.0.0", "1.0.0" in whole, re.findall(r".*1\.0\.0.*", whole)[:2])
    key("esc"); time.sleep(.6)
    gone = A.quit(); ok("P4", "关窗口后程序退出", gone)
    A.start(); time.sleep(2)
    ok("P4", "日志写手机那部分上次就是关着的", "上次就是关着的" in kit("grep", "手机 App 还没发布", A.log), kit("grep", "手机 App 还没发布", A.log)[-300:])

def material():
    for u in ["long.mp4", "rabbit.html"]:
        r = A.get(SITE + u, 150); ok("P5", f"下载 {u}", r[0], r[1:])
    print(kit("lib", DATA))

def pv1():
    A.small("^long")
    a = A.pl(); move(*A.xy(A.rect(".pl-stage"))); time.sleep(.3)
    if a["paused"]: A.click(".pl-bar button", "^Play$")
    t0 = A.pl()["v"]["t"]; time.sleep(3); b = A.pl(); shot("PV1-小预览")
    ok("PV1", "右边的小预览能播", 1.5 < b["v"]["t"] - t0 < 4.5, [t0, b["v"]["t"], b["v"]["frames"]])
    s = second(A, LONG); ok("PV1", "小预览的画面跟着时间走", abs(s[0] - s[2]) < 1.6 and s[1] < 40, s)
    big = A.big("^long"); shot("PV1-放大")
    ok("PV1", "控制条上没有「截一帧」「音轨」", not [x for x in big["btn"] if re.search("Save this frame|Audio track", x)], big["btn"])
    p0 = A.pl()["v"]["paused"]; key("space", gap=.5); p1 = A.pl()["v"]["paused"]; key("space", gap=.5); p2 = A.pl()["v"]["paused"]
    ok("PV1", "空格暂停、播放", p0 != p1 and p1 != p2, [p0, p1, p2])
    if not A.pl()["v"]["paused"]: key("space", gap=.6)
    t = lambda: A.pl()["v"]["t"]
    a = t(); key("right", gap=1); b = t(); key("right", gap=1); c = t(); key("left", gap=1); d = t()
    ok("PV1", "← → 跳 5 秒", abs(b - a - 5) < .4 and abs(c - b - 5) < .4 and abs(c - d - 5) < .4, [a, b, c, d])
    a = t(); key(".", gap=.7); b = t(); key(".", gap=.7); c = t(); key(",", gap=.7); d = t()
    ok("PV1", ", . 逐帧（25 帧，一帧 0.04 秒）", .02 < b - a < .08 and .02 < c - b < .08 and .02 < c - d < .08, [a, b, c, d])
    sp = [A.pl()["speed"]]
    for k in ["]", "]", "[", "[", "[", "]"]: key(k, gap=.3); sp.append(A.pl()["speed"])
    ok("PV1", "[ ] 调速", len(set(sp)) >= 4 and sp[0] == sp[-1], sp)
    drag(.5); time.sleep(2); im = shot("PV1-拖到6分"); s = second(A, LONG, im)
    ok("PV1", "拖进度条到 6:00 附近，2 秒内有画面、数字对得上", abs(s[2] - 360) < 12 and abs(s[0] - s[2]) < 1.6 and s[1] < 40, {"画面上": s[0], "差": s[1], "播放器": s[2], "整块亮度和起伏": flat(picture(A, im))})
    r = A.rect(".pl-seek"); y = A.xy(r)[1]; X = lambda f: A.xy(r, .012 + .976 * f)[0]
    move(X(A.pl()["v"]["t"] / 720), y); down()
    for f in [.2, .8, .1, .9, .35, .7, .15, .62]: move(X(f), y, .15)
    up(); time.sleep(2); im = shot("PV1-来回拖"); s = second(A, LONG, im)
    ok("PV1", "按住来回快拖以后画面和时间对得上", abs(s[2] - 446) < 15 and abs(s[0] - s[2]) < 1.6 and s[1] < 40, s)
    for f in [.3, .7, .2, .55, .5]: drag(f)
    key("space", gap=2.5); s = second(A, LONG); ok("PV1", "连着拖 5 次再播，画面跟着走", abs(s[2] - 362) < 14 and abs(s[0] - s[2]) < 1.8 and s[1] < 40, s); key("space")
    A.click(".ws-top button", "^Keyboard shortcuts$"); time.sleep(.6); shot("PV1-小抄"); x = A.text(".ws-keys", 900)
    ok("PV1", "小抄里没有截一帧那一行", "Keyboard shortcuts" in x and "Save this frame" not in x, x)
    key("esc", gap=.7); a = [A.has(".ws-keys dl"), A.has(".ws-top")]; key("esc", gap=1); b = A.has(".ws-top")
    ok("PV1", "Esc 先收小抄，再回素材库", a == [0, 1] and b == 0, [a, b]); shot("PV1-回素材库")

def drag(f):
    """按住进度条的把手拖到 f（0–1）"""
    p = A.pl()["v"]; r = A.rect(".pl-seek"); y = A.xy(r)[1]; X = lambda q: A.xy(r, .012 + .976 * q)[0]
    a = p["t"] / p["dur"]; move(X(a), y); down()
    for i in range(1, 7): move(X(a + (f - a) * i / 6), y, .05)
    up(); time.sleep(.25)

def pv2_sub():
    A.open("^Rabbit test"); A.click(".lib-tools button", "^Subtitles$"); time.sleep(1.5)
    A.click(".lib-tool button", "^Site subtitles"); time.sleep(.5)
    cur = A.js("(__q('[role=combobox]',null,'.lib-tool')[0]||{}).innerText")
    if not re.search("English", cur or ""): A.click(".lib-tool [role=combobox]"); A.click("[role=option]", "English"); time.sleep(.4)
    shot("PV2-字幕面板"); A.click(".lib-run button", "^Download subtitles$")
    A.wait("__q('.lib-srt').length", 60, "字幕的前几句"); A.rect(".lib-srt"); shot("PV2-字幕下好"); print(A.text(".lib-srt"))
    A.big("^Rabbit test"); 
    if A.pl()["v"]["paused"]: key("space")
    key("left", 3); cap = A.wait("(__pl()||{}).cap", 14, "画面下方的字幕", .1); shot("PV2-放大有字幕")
    ok("PV2", "网站字幕下好后播放时显示", "The big rabbit wakes up under the tree." in cap, cap)
    move(*A.xy(A.rect(".pl-stage"))); A.click(".pl-bar button", "^Subtitles$"); time.sleep(.4); shot("PV2-字幕菜单"); print("字幕菜单", A.text("[role=menu]", 300))
    A.click("[role=menuitemradio]", "^Off"); time.sleep(.3); key("left", 3); seen = []
    for _ in range(12): seen.append(A.pl().get("cap")); time.sleep(.3)
    ok("PV2", "字幕按钮能关掉字幕", not any(seen), seen); key("esc", 2, .7)

def pv2_fmt():
    for f in ["src.mov", "hevc.mp4", "h264.mkv", "ep1.mp3"]:
        r = A.get(SITE + f, 90)
        if not r[0]: ok("PV2", f"{f} 下载", False, r[1]); continue
        A.open("^" + f.split(".")[0]); shows = []; t0 = time.time(); played = False; A.has(".pl") or A.click(".lib-preview .lib-play:not(.lib-bigbtn)")
        while time.time() - t0 < 12:
            p = A.pl()
            if p.get("status") == "ready" and p["paused"] and not played: move(*A.xy(A.rect(".pl-stage"))); A.click(".pl-bar button", "^Play$"); played = True
            v = p.get("v") or {}; shows.append([round(time.time() - t0, 1), p.get("status"), round(v.get("t") or 0, 2), v.get("w"), v.get("frames")])
            if p.get("status") == "cant": break
            time.sleep(.5)
            if f == "src.mov" and v.get("t", 0) >= 2.9: break
        im = shot(f"PV2-{f}"); p = A.pl(); v = p.get("v") or {}; took = round(time.time() - t0, 1)
        if p["status"] == "cant":
            limit = 10 if f == "src.mov" else 8
            ok("PV2", f"{f}：写明放不了", took <= limit and "Can't play here" in (p["cant"] or "") and "Open with default app" in p["cant"], {"秒": took, "写的": p["cant"], "过程": shows[-3:]})
        elif f == "ep1.mp3": ok("PV2", "ep1.mp3：波形加控制条，时间往前走", p["kind"] == "audio" and A.has(".pl-wave") and v["t"] > 3, [v["t"], p["kind"]])
        else:
            pic = flat(picture(A, im)); ok("PV2", f"{f}：放得了，有画面", v["w"] > 0 and v["t"] > 1.5 and pic[1] > 15, {"时间": v["t"], "帧": v["frames"], "亮度和起伏": pic, "过程": shows[-3:]})

def pv3():
    A.big("^long"); move(*A.xy(A.rect(".pl-stage")))
    r = A.rect(".pl-volbar"); y = A.xy(r)[1]; a = A.pl()["vol"]; move(A.xy(r, .5 if a < 90 else .97)[0], y); down(); move(A.xy(r, .4)[0], y); up(); time.sleep(.4); b = A.pl()
    ok("PV3", "拖音量滑块", 25 <= b["vol"] <= 55 and abs(b["v"]["vol"] * 100 - b["vol"]) < 30, [a, b["vol"], b["v"]["vol"]])
    A.click(".pl-bar button", "^Mute$"); m = A.pl()["v"]["muted"]; A.click(".pl-bar button", "^Unmute$"); m2 = A.pl()["v"]["muted"]; ok("PV3", "点静音按钮", m and not m2, [m, m2])
    o = []
    for k in ["up", "up", "down", "m", "m"]: key(k, gap=.25); o.append((A.pl()["osd"] or "").strip()); 
    shot("PV3-音量提示"); ok("PV3", "↑ ↓ M：画面上方闪一下音量", bool(re.match(r"Volume \d+%", o[0])) and "Muted" in o[3] and re.match(r"Volume \d+%", o[4]) is not None, o)
    vol = A.pl()["vol"]; time.sleep(.6); A.quit(); A.start(); A.big("^long"); v2 = A.pl(); ok("PV3", "重新打开后音量还是刚才的", v2["vol"] == vol, [vol, v2["vol"]])
    full(); 

def isfull(p=None): p = p or A.pl(); w = p["win"]; return bool(p["full"]) and w[0] >= w[4] - 2 and w[1] >= w[5] - 2

def full():
    if A.pl()["v"]["paused"]: key("space", gap=.5)
    w0 = A.pl()["win"]; key("f", gap=1.5); p = A.pl(); move(p["win"][4] / 2, p["win"][5] * .4); time.sleep(.2); im = shot("PV3-全屏"); W = im.size
    corners = [im.getpixel(c) for c in [(3, 3), (W[0] - 4, 3), (3, W[1] - 4), (W[0] - 4, W[1] - 4)]]
    ok("PV3", "F 全屏：铺满整个屏幕，标题栏不在", isfull(p) and not A.has(".cp-titlebar"), [w0, p["win"], corners, "标题栏", A.has(".cp-titlebar")])
    time.sleep(3.4); p = A.pl(); shot("PV3-全屏不动"); cur = A.js("getComputedStyle(document.querySelector('.pl-stage')).cursor"); move(W[0] / 2 + 30, W[1] * .4); time.sleep(.4); q = A.pl()
    ok("PV3", "播放中不动 2.5 秒控制条和指针都藏，动一下回来", p["idle"] and p["bar"] == 0 and cur == "none" and not q["idle"] and q["bar"] == 1, [p["idle"], p["bar"], cur, q["idle"], q["bar"]])
    key("esc", gap=1.3); p = A.pl(); a = [bool(p.get("full")), A.has(".ws-top")]; key("esc", gap=1); b = A.has(".ws-top"); ok("PV3", "Esc 先退全屏、再回素材库", a == [False, 1] and b == 0 and p["win"][:2] == w0[:2], [a, b, p["win"], w0])
    A.big("^long"); c = []
    for i in range(2): A.click(".pl-stage", n=2, fy=.4); time.sleep(1.5); c.append(isfull())
    ok("PV3", "双击画面进、出全屏", c == [True, False], c)
    move(*A.xy(A.rect(".pl-stage"))); A.click(".pl-bar button", "^Full Screen$"); time.sleep(1.4); a = isfull(); move(W[0] / 2, W[1] * .5); A.click(".pl-bar button", "^Exit Full Screen$"); time.sleep(1.4); ok("PV3", "全屏按钮进、出", a and not isfull(), [a, isfull()])
    # ① 点过控制条上的按钮再停住
    got = []
    for i in range(3):
        key("f", gap=1.4); move(W[0] / 2, W[1] * .5); A.click(".pl-bar button", "^Mute$|^Unmute$"); move(W[0] / 2 + i * 9, W[1] * .4); 
        if A.pl()["v"]["paused"]: key("space")
        time.sleep(3.3); p = A.pl(); got.append([p["idle"], p["bar"]])
        if i == 0: shot("PV3-点过按钮再不动")
        key("esc", gap=1.3)
    ok("PV3", "全屏时点过按钮，停 2.5 秒也藏（三次）", all(x == [True, 0] for x in got), got)
    if A.pl()["v"]["muted"]: key("m")
    # ② 提示开着时按一下 Esc
    got = []
    for i in range(3):
        key("f", gap=1.4); move(W[0] / 2, W[1] * .5); A.hover(".pl-bar button", "^Exit Full Screen$"); time.sleep(1.2); p = A.pl(); tip = p["tip"]
        if i == 0: shot("PV3-提示开着")
        key("esc", gap=1.3); q = A.pl(); got.append([tip, isfull(p), isfull(q), A.has(".ws-top")])
    ok("PV3", "提示开着时一下 Esc 就退全屏（三次）", all(x == [True, True, False, 1] for x in got), got)
    move(*A.xy(A.rect(".pl-stage"))); A.hover(".pl-bar button", "^Full Screen$"); time.sleep(1.2); tip = A.pl()["tip"]; key("esc", gap=1); ok("PV3", "放大页里提示开着，一下 Esc 回素材库", tip and not A.has(".ws-top"), [tip, A.has(".ws-top")])
    # 最大化以后
    A.big("^long"); A.click(".cp-wc button", "^Maximize$"); time.sleep(1.2); w1 = A.pl()["win"]; key("f", gap=1.5); f = isfull(); shot("PV3-最大化后全屏"); key("esc", gap=1.5); w2 = A.pl()["win"]
    ok("PV3", "窗口最大化后按 F、Esc，回到最大化", f and w1[:2] == w2[:2], [w1, f, w2])

serve(); step("P4", p4); step("P5", material); step("PV1", pv1); step("PV2", pv2_sub); step("PV2", pv2_fmt); step("PV3", pv3)
step("收尾", A.quit); finish()
