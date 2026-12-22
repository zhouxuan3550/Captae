# 试验（Windows）：静默安装，带调试端口启动，经 CDP 读页面，再用真的键盘鼠标和屏幕截图试一次
import glob, json, os, subprocess, time, urllib.request
import pyautogui, websocket
from PIL import ImageGrab
os.makedirs("out", exist_ok=True)
exe = glob.glob("pkg/*.exe")[0]
print("安装", subprocess.run([exe, "/S"], timeout=300).returncode)
app = os.path.expandvars(r"%LOCALAPPDATA%\Captae")
print(sorted(os.listdir(app))[:40])
env = dict(os.environ, CAPTAE_LOG="info", WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS="--remote-debugging-port=9222 --remote-allow-origins=*")
p = subprocess.Popen([app + r"\captae-desktop.exe"], env=env, stderr=open("out/desktop.log", "wb"))
pages = None
for i in range(40):
    time.sleep(1)
    try:
        pages = json.load(urllib.request.urlopen("http://127.0.0.1:9222/json", timeout=2)); 
        if pages: print("调试端口", i + 1, "秒"); break
    except Exception as e: err = e
print("程序还在", p.poll() is None, "页面", [(x["type"], x["url"], x["title"]) for x in pages or []] or err)
time.sleep(4)
print("屏幕", pyautogui.size()); ImageGrab.grab().save("out/desktop.png")
if pages:
    ws = websocket.create_connection([x for x in pages if x["type"] == "page"][0]["webSocketDebuggerUrl"], timeout=20)
    def ev(js):
        ws.send(json.dumps({"id": 1, "method": "Runtime.evaluate", "params": {"expression": js, "returnByValue": True, "awaitPromise": True}}))
        while True:
            m = json.loads(ws.recv())
            if m.get("id") == 1: return m.get("result", {}).get("result", {}).get("value", m)
    print("地址", ev("location.href"), "语言", ev("navigator.language"), "可见", ev("document.visibilityState + ' ' + document.hasFocus()"))
    print("页面文字", ev("document.body.innerText.slice(0,1500)"))
    ev("window.__k=[]; addEventListener('keydown',e=>__k.push(e.key+(e.isTrusted?'(真)':'(假)')),true); addEventListener('mousedown',e=>__k.push('点'+e.clientX+','+e.clientY),true)")
    r = ev("JSON.stringify([screenX,screenY,innerWidth,innerHeight,devicePixelRatio])"); print("窗口", r)
    x, y, w, h, d = json.loads(r); pyautogui.click(int(x + w / 2), int(y + h / 2)); time.sleep(.5); pyautogui.press("tab"); time.sleep(.5)
    print("真的键盘鼠标收到", ev("JSON.stringify(__k)")); ImageGrab.grab().save("out/after.png")
print(subprocess.run(["tasklist", "/fi", "imagename eq captae-desktop.exe"], capture_output=True, text=True).stdout)
p.terminate()
