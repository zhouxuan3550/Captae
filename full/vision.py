# Windows：缺 VC++ 运行库时的搜画面（V1、V2），最后用仓库里的脚本查安装目录（K2）
from lib import *
A = App(); SYS = Path(os.environ["SystemRoot"]) / "System32"; DLLS = ["vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll"]
clean = dict(os.environ, PATH=";".join([str(SYS), os.environ["SystemRoot"], str(SYS / "Wbem"), str(SYS / "WindowsPowerShell" / "v1.0")]))
def panel():
    A.click(".cp-side button", "^Settings$"); A.rect("label, .ui-sw__row, b", "^Visual search$"); time.sleep(.8)
def row(): return A.js("(()=>{const h=[...document.querySelectorAll('.cp-set-h')].find(e=>e.innerText==='Search');return h?h.nextElementSibling.innerText:null})()")
def hide():
    print(kit("vcrt"))
    for d in DLLS:
        f = SYS / d
        if f.exists(): print(sh(f'takeown /f "{f}" /a & icacls "{f}" /grant *S-1-5-32-544:F & move /y "{f}" "{f}.off"')[1][-200:])
    x = kit("vcrt"); print(x); ok("V0", "这台机器上三个运行库 DLL 都拿掉了（临时机器，模拟没装）", not any((SYS / d).exists() for d in DLLS), x[:400])
def v1():
    A.start(clean); A.get(SITE + "rabbit.html"); panel(); shot("V1-下载前"); print(row())
    A.click(".cp-set-row button", "^Download$"); t = time.time(); r = row()
    while time.time() - t < 900:
        r = row()
        if r is None or not re.search(r"Downloading|Not downloaded", r): break
        if int(time.time() - t) % 60 < 2: print(int(time.time() - t), r.replace("\n", " / ")[-160:])
        time.sleep(2)
    time.sleep(3); r = row(); A.rect(".cp-set-row b", "^Model$"); shot("V1-下完以后"); 
    ok("V1", "下完模型，「搜索」这一组还在，写明缺微软的运行库和地址", bool(r) and "can't be used on this computer" in r and "missing Microsoft's Visual C++ runtime" in r and "http" in r, {"秒": round(time.time() - t), "写的": r}); key("esc", gap=.8)
    A.nav("Library"); A.click(".lib-search input, input.lib-search, [aria-label='Search Library']"); typ("a dragon"); time.sleep(3); x = A.text("main", 900); shot("V1-素材库搜"); ok("V1", "素材库里搜也说明原因", "Visual C++" in x or "can't be used" in x, x)
    ok("V1", "Captae 没崩", A.alive(), kit("grep", "onnxruntime|ONNX|搜画面|自检", A.log)[-900:]); A.quit()
def v2():
    url = re.search(r"https?://\S+?\.exe", json.dumps(RES, ensure_ascii=False)); url = url.group(0) if url else "https://aka.ms/vs/17/release/vc_redist.x64.exe"; print("提示里的地址", url)
    print(sh(["curl.exe", "-sSL", "-o", "vc.exe", url], 200)[1]); sig = sh(["powershell", "-NoProfile", "-Command", "(Get-AuthenticodeSignature vc.exe).SignerCertificate.Subject"])[1]
    if "Microsoft" not in sig: return ok("V2", "提示里的地址是微软签名的安装包", False, sig)
    c = sh(["vc.exe", "/repair", "/quiet", "/norestart"], 400)[0]
    if not all((SYS / d).exists() for d in DLLS): c = (c, sh(["vc.exe", "/install", "/quiet", "/norestart"], 400)[0])
    print(c, kit("vcrt")); back = all((SYS / d).exists() for d in DLLS)
    if not back: [os.rename(f"{SYS / d}.off", SYS / d) for d in DLLS if not (SYS / d).exists()]
    ok("V2", "微软的安装包把 DLL 装回来了", back or None, [c, sig]); A.start(clean); panel(); t = time.time(); r = row()
    while time.time() - t < 60 and "can't be used" in (r or ""): time.sleep(1); r = row()
    A.rect(".cp-set-row b", "^Model$"); shot("V2-装上以后"); ok("V2", "重新打开后变成模型名字和大小，不用重新下", bool(r) and "can't be used" not in r and "on disk" in r, r)
    t = time.time()
    while time.time() - t < 90 and "looked at ·" not in (r or ""): time.sleep(3); r = row()
    shot("V2-看完素材"); print(r); print(kit("vision", DATA)); key("esc", gap=.8)
    A.nav("Library"); A.click(".lib-search input, input.lib-search, [aria-label='Search Library']"); typ("colorful test pattern"); time.sleep(5); shot("V2-搜画面"); print(A.text("main", 900))
def k2():
    A.quit(); c, o = sh(["powershell", "-ExecutionPolicy", "Bypass", "-File", str(ROOT / "src/scripts/check-bundle-windows.ps1"), "-InstallDir", str(APP)], 300); (OUT / "K2.txt").write_text(o, encoding="utf-8"); ok("K2", "安装目录检查脚本退出码 0", c == 0, [c, o[-700:]])
serve(); step("V0", hide); step("V1", v1); step("V2", v2); step("K2", k2); finish()
