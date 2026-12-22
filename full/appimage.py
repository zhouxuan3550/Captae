# AppImage：先装过 deb 再卸掉（连同 gstreamer1.0-plugins-bad），看 AppImage 自己带的够不够
from lib import *
A = App(); LONG = T / "site" / "long.mp4"; IMG = glob.glob(str(ROOT / "pkg/appimage/*.AppImage"))[0]
def a1():
    global FF
    shutil.copytree(APP, ROOT / "tools", dirs_exist_ok=True)
    c, o = sh("sudo apt-get remove -y captae gstreamer1.0-plugins-bad 2>&1 | tail -15; dpkg -l | grep -E '^ii +(captae|gstreamer1.0-plugins-bad)'; ls /usr/lib/Captae 2>&1", 200); print(o)
    ok("A1", "deb 和 plugins-bad 都卸掉了", not re.search(r"^ii ", o, re.M) and not APP.exists(), o[-400:])
def a2():
    os.chmod(IMG, 0o755); A.exe = IMG; A.start(tag="appimage"); shot("A2-打开"); print(sh("ls -d /tmp/.mount_*; find /tmp/.mount_*/ -name '*videoparsers*'")[1])
    for u in ["long.mp4", "enc.m3u8"]: r = A.get(SITE + u, 150); ok("A3" if "enc" in u else "A2", f"AppImage 里下载 {u}", r[0], r[1:])
    A.big("^long"); 
    if A.pl()["v"]["paused"]: key("space")
    time.sleep(2.5); s = second(A, LONG); shot("A2-播放"); ok("A2", "AppImage 里能放 H.264", s[2] > 1 and abs(s[0] - s[2]) < 1.6 and s[1] < 40, s)
    key("space"); p = A.pl()["v"]; r = A.rect(".pl-seek"); y = A.xy(r)[1]; X = lambda q: A.xy(r, .012 + .976 * q)[0]; move(X(p["t"] / p["dur"]), y); down()
    for f in (.1, .2, .3, .4, .5): move(X(f), y, .05)
    up(); time.sleep(2); im = shot("A2-拖到6分"); s = second(A, LONG, im); ok("A2", "拖到 6:00 有画面、数字对得上", abs(s[2] - 360) < 12 and abs(s[0] - s[2]) < 1.6 and s[1] < 40, s)
    x = sh("find /tmp/.mount_*/ -name 'libgstvideoparsersbad.so'")[1]; ok("A2", "包里带着 videoparsersbad", "libgstvideoparsersbad.so" in x, x); key("esc", gap=1)
    A.open("^enc"); A.wait("(__pl()||{}).status==='ready'", 12); move(*A.xy(A.rect(".pl-stage"))); A.click(".pl-bar button", "^Play$") if A.pl()["paused"] else None; time.sleep(3); im = shot("A3-加密M3U8"); v = A.pl()["v"]; pic = flat(picture(A, im)); ok("A3", "加密的 M3U8 能放", v["t"] > 1 and pic[1] > 10, [v["t"], pic])
    ok("A3", "退出后没有残留进程", A.quit() and "captae" not in kit("procs").lower().replace("captae、", ""), kit("procs"))
serve(); step("A1", a1)
import lib; lib.FF = ROOT / "tools/ffmpeg"; step("A2", a2); finish()
