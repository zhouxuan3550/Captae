# Windows：浏览器插件（EX1 B 站、EX2 X 图片帖、EX5 内网地址）。装着的 Captae 开着，Chrome 用 puppeteer 装上安装目录里的插件
from lib import *
A = App(); CH = r"C:\Program Files\Google\Chrome\Application\chrome.exe"
def chrome_once():
    p = subprocess.Popen([CH, "--no-first-run", "--no-default-browser-check", "about:blank"]); time.sleep(6); sh("taskkill /f /im chrome.exe")
def host():
    A.start(); time.sleep(4); c, o = sh(r'reg query "HKCU\Software\Google\Chrome\NativeMessagingHosts\app.captae.bridge" /ve'); ok("EX0", "Captae 在 Chrome 里登记了插件宿主", c == 0, o)
def run():
    r = subprocess.run(["node", str(ROOT / "full/ext.mjs"), str(APP / "extension"), CH, str(OUT)], capture_output=True, timeout=600); print((r.stdout + r.stderr).decode("utf-8", "replace"))
    for x in json.loads((OUT / "ext.json").read_text(encoding="utf-8")): ok(x["no"], x["name"], x["ok"], x["info"])
def btn():
    r = A.get(SITE + "btn.mp4"); shot("EX5-自己粘"); ok("EX5", "同一条地址自己粘进下载页能下", r[0], r[1:])
serve(); step("EX", chrome_once); step("EX0", host); step("EX", run); step("EX5", btn); step("收尾", A.quit); finish()
