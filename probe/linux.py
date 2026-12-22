# 试验（Linux）：经 WebKitWebDriver 启动 Captae、读页面，再用 xdotool 和屏幕截图试一次
import json, os, subprocess, time, urllib.request
os.makedirs("out", exist_ok=True)
env = dict(os.environ, CAPTAE_LOG="info", TAURI_WEBVIEW_AUTOMATION="true", TAURI_AUTOMATION="true")
subprocess.Popen(["openbox"], stderr=subprocess.DEVNULL); time.sleep(1)
drv = subprocess.Popen(["WebKitWebDriver", "--port=4444"], env=env, stdout=open("out/driver.log", "wb"), stderr=subprocess.STDOUT); time.sleep(1)
def wd(m, path, body=None):
    r = urllib.request.Request("http://127.0.0.1:4444" + path, method=m, data=None if body is None else json.dumps(body).encode(), headers={"Content-Type": "application/json"})
    try: return json.load(urllib.request.urlopen(r, timeout=60))["value"]
    except urllib.error.HTTPError as e: return {"错误": e.read().decode()[:600]}
s = wd("POST", "/session", {"capabilities": {"alwaysMatch": {"webkitgtk:browserOptions": {"binary": "/usr/bin/captae-desktop", "args": []}}}})
print("会话", json.dumps(s, ensure_ascii=False)[:500]); time.sleep(5)
subprocess.run(["scrot", "-o", "out/desktop.png"])
sid = s.get("sessionId")
if sid:
    ev = lambda js: wd("POST", f"/session/{sid}/execute/sync", {"script": "return " + js, "args": []})
    print("地址", ev("location.href"), "语言", ev("navigator.language"), "可见", ev("document.visibilityState + ' ' + document.hasFocus()"))
    print("页面文字", ev("document.body.innerText.slice(0,1500)"))
    ev("(window.__k=[], addEventListener('keydown',e=>__k.push(e.key+(e.isTrusted?'(真)':'(假)')),true), addEventListener('mousedown',e=>__k.push('点'+e.clientX+','+e.clientY),true), 1)")
    print("窗口", ev("JSON.stringify([screenX,screenY,innerWidth,innerHeight,devicePixelRatio])"))
    print(subprocess.run("xdotool search --name Captae | while read w; do xdotool getwindowname $w; xdotool getwindowgeometry $w; done; xdotool mousemove 720 450 click 1; sleep .5; xdotool key Tab; sleep .5", shell=True, capture_output=True, text=True).stdout)
    print("真的键盘鼠标收到", ev("JSON.stringify(__k)")); subprocess.run(["scrot", "-o", "out/after.png"])
else:
    p = subprocess.Popen(["captae-desktop"], env=env, stderr=open("out/desktop.log", "wb")); time.sleep(8); subprocess.run(["scrot", "-o", "out/plain.png"]); print("直接启动还在", p.poll() is None)
print(subprocess.run("ps aux | grep -i captae | grep -v grep | cut -c1-160", shell=True, capture_output=True, text=True).stdout)
