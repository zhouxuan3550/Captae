"""Captae 1.0 发版实测（Devin 的 Windows、Ubuntu、macOS 虚拟机）用的测试素材、本机假服务和几个查结果的小命令。
只用 Python 标准库，Python 3.9 到 3.13 都能跑，三个系统通用。一律加 -I 跑（Windows 上 python -I，Linux、macOS 上 python3 -I）。
不联网（serve、llm 都只听 127.0.0.1），不碰真账号，不花钱。从 0.5.0 的 e2e050.py 改来：去掉了小红书、订阅那几样，加了 1.0 要的素材和检查。

用法（<T> 是放测试素材的目录，比如 C:\\e2e\\t 或 ~/e2e/t；<数据目录> 是 Captae 的数据目录）：
  prep <ffmpeg> <T>                    用 Captae 附带的 ffmpeg 做全部测试素材（见 prep 的说明），最后自己调一次 speech
  speech <ffmpeg> <T>                  用系统的语音合成做一段英文说话的视频（语音识别用）：<T>/site/speech.mp4。prep 没做成时装好语音合成再单跑
  serve <T> [端口=18834]               本机测试网站（另开 18844 当「别的网站」）：放 <T>/site 下的文件（支持 Range），feed.xml 按 <T>/site/episodes.txt 现做；请求记在 <T>/site.log
  llm [端口=18835] [日志文件] [strict]  假的 AI 模型（OpenAI 兼容）：字幕翻译按词表回，测试连接回 ok、看图回 red；
                                       加 strict 时学 gpt-6.1-terra：请求带 temperature（不是 1）就回 400（issue #24，看 Captae 去掉它再问）
  probe <ffprobe> <文件>...            每个文件一行：时长、视频编码和编码器标签、宽高、音频编码、字幕轨
  streams <ffprobe> <文件>             每条流一行：编号、种类、编码、宽高、语言、名字、是不是默认打开（看字幕轨）
  subdump <ffmpeg> <文件> [第几条字幕轨=0]  把视频里的一条字幕轨（从 0 数）转成 SRT 打印出来
  latest <ffprobe> <目录> [n=6]        这个目录（连子目录）里最新改过的 n 个文件，媒体文件带时长和编码
  frame <ffmpeg> <视频> <秒> <输出.png>  截一帧（看烧进画面的字幕）
  procs                                列出 Captae、yt-dlp、aria2c、ffmpeg、deno 的进程和完整命令行
  watch-procs <秒> [输出文件]           每秒看一次，记下这段时间里出现过的这些进程（同样的命令行只记一次）
  grep <正则> <日志文件>...             按 UTF-8 读、去掉颜色码，打印含这个正则的行（路径可以带 *）
  set <数据目录> <键> <值>              改 settings.json 里的一项（值按 JSON 读）。先完全退出 Captae
  lib <数据目录> [n=12]                 素材库一共几条、最新的 n 条（编号、种类、标题、文件在不在、路径）。只读
  edl <数据目录> <素材编号>             这条素材存着的剪辑方案（时间轴上标的段）。只读
  vision <数据目录>                    搜画面：模型目录里有什么、多大，selfcheck.json（模型自检）的内容，素材看了多少。只读
  leftovers <目录>...                  列出这些目录里（连子目录）剪辑、放字幕、识别留下的临时文件（edl-、embed-、subs- 开头的）
  trash-list                           列出废纸篓 / 回收站里的文件（看多选删除是不是真的移进去了）
  vcrt                                 （Windows）微软 VC++ 运行库在不在：System32 里那几个 DLL 和卸载登记
  ortload <ONNX Runtime 动态库>         用这台电脑加载这个库，打印它自己报的版本（加载不了时打印系统给的原因，比如缺 VC++ 运行库）
"""

import ctypes
import datetime
import email.utils
import json
import os
import re
import shutil
import sqlite3
import subprocess
import sys
import threading
import time
import urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

# Windows 上输出重定向到文件时默认是本地代码页，中文会报错：一律按 UTF-8 写
for _s in (sys.stdout, sys.stderr):
    try:
        _s.reconfigure(encoding="utf-8", errors="replace")
    except (AttributeError, ValueError):
        pass

SITE_PORT, LLM_PORT = 18834, 18835
BASE = f"http://127.0.0.1:{SITE_PORT}"

# rabbit.html 的字幕：四种语言，同样的三句、同样的时间（12 秒的视频）。英文界面上测双语字幕时原文选 zh、译文用网站上的 en 这一条
TIMES = [(1.0, 2.5), (5.0, 6.5), (9.0, 10.5)]
LINES = {
    "en": ["The big rabbit wakes up under the tree.", "A butterfly lands on his nose.", "The rabbit smiles and walks away."],
    "ja": ["大きなウサギが木の下で目を覚ます。", "チョウが彼の鼻にとまる。", "ウサギはほほえんで去っていく。"],
    "zh": ["大兔子在树下醒来。", "一只蝴蝶落在他的鼻子上。", "兔子跟着列奥纳多・达・芬奇走开了。"],
    "ko": ["큰 토끼가 나무 아래에서 깨어납니다.", "나비가 그의 코에 앉습니다.", "토끼가 웃으며 걸어갑니다."],
}
LABELS = {"en": "English", "ja": "日本語", "zh": "中文", "ko": "한국어"}

# duo.html（双语字幕，1.0 新加）：15 秒的视频，英文、中文两条字幕。原文英文、译文用网站上的中文那条（要中文界面）。
# 中文那条故意和英文分得不一样，看「按时间对到原文上」：
#   - 时间稍微错开（对得上：按中点归到原文的哪一句）
#   - 英文第 3 句在中文里拆成两句（两句都归到英文第 3 句，接起来；中日韩之间不加空格）
#   - 最后一句是译者署名，离英文最后一句的结尾 2.4 秒（超过 2 秒，不要）
DUO_EN = [(1.0, 3.0, "Welcome to the bilingual subtitle test."),
          (4.0, 6.0, "The rabbit opens a small red door."),
          (7.0, 9.0, "Inside, a butterfly is reading a book."),
          (10.0, 12.0, "They walk to the river together.")]
DUO_ZH = [(1.2, 3.1, "欢迎来到双语字幕测试。"),
          (4.1, 5.9, "兔子打开了一扇红色的小门。"),
          (7.0, 7.9, "在里面，"),
          (8.0, 9.0, "一只蝴蝶正在读书。"),
          (10.2, 12.1, "他们一起走到河边。"),
          (14.2, 14.6, "字幕：Captae 测试组")]
# 对好以后英文每一句对应的中文（看 SRT、字幕轨的时候对照）
DUO_PAIRED = ["欢迎来到双语字幕测试。", "兔子打开了一扇红色的小门。", "在里面，一只蝴蝶正在读书。", "他们一起走到河边。"]

# Captae 翻译时提示词里写的目标语言名（core 的 translate_target）→ 词表里的语言
TARGETS = {"中文": "zh", "简体中文": "zh", "繁體中文": "zh", "English": "en", "日本語": "ja", "한국어": "ko"}
# 假 AI 模型的词表：rabbit 的四种语言，加上 duo 的英文 → 中文（网站上的中文下不来时退回 AI 翻译，看的是这一路）
DICT = [LINES, {"en": [x[2] for x in DUO_EN], "zh": DUO_PAIRED}]

SPEECH_TEXT = ("Hello from Captae. This is a speech recognition test. "
               "The quick brown fox jumps over the lazy dog. Thank you for listening.")

SHARE_TEXT = f"3.85 复制打开抖音，看看【测试的作品】一段样片 {BASE}/b.mp4 07/18 a@B.gO kcN:/ "
MEDIA_EXT = {".mp4", ".mov", ".mkv", ".webm", ".m4a", ".mp3", ".aac", ".flac", ".wav", ".jpg", ".jpeg", ".png", ".webp", ".heic", ".gif"}

# cookies.txt 样例：只放 Captae 认得的网站（X、Instagram；不放 YouTube、B 站这些后面要下载的网站，免得假 cookie 带进真下载），值都是假的。
# 预期导入：X 2 个、Instagram 2 个（两个都算「已登录」）；1 个过期的没导入；example.org 不认得、没导入
FAR = 1924992000  # 2031-01-01
COOKIES_OK = "\n".join([
    "# Netscape HTTP Cookie File",
    "# Captae 1.0 实测用的假 cookie，值都是假的，不能登录任何账号",
    f".x.com\tTRUE\t/\tTRUE\t{FAR}\tauth_token\tfake0e2e0000000000000000000000000000000",
    f".x.com\tTRUE\t/\tTRUE\t{FAR}\tct0\tfakect0e2e",
    f"#HttpOnly_.instagram.com\tTRUE\t/\tTRUE\t{FAR}\tsessionid\tfake0e2e0session",
    ".instagram.com\tTRUE\t/\tTRUE\t0\tcsrftoken\tfakecsrfe2e",
    ".x.com\tTRUE\t/\tTRUE\t1600000000\tguest_id\tfakeexpired",
    f".example.org\tTRUE\t/\tFALSE\t{FAR}\tsession\tfakeunknown",
    "",
])
# 第 3 行只有 5 列：整份不收，报第 3 行
COOKIES_BAD = "\n".join([
    "# Netscape HTTP Cookie File",
    f".x.com\tTRUE\t/\tTRUE\t{FAR}\tauth_token\tfake0e2e",
    ".instagram.com\tTRUE\t/\tTRUE\tsessionid",
    "",
])


# ---------------- 做测试素材 ----------------

OTHER = "http://127.0.0.1:18844"
LONG_TITLE = "很长的标题 long title " * 12 + "结尾"
# 复刻整站用：在真网站上，别的网站（另一个端口）的图片能显示、内容读不到；复刻以后回放应该一模一样（安全扫描 F5）
CLONE_PAGE = """<!doctype html><html><head><meta charset="utf-8"><title>Clone test</title></head><body style="font:18px sans-serif;padding:24px">
<h1>Clone test</h1><p><img id="im" src="%OTHER%/other.png" width="320" height="180" alt="orange"></p>
<p><video src="btn.mp4" controls muted width="320"></video></p><pre id="out"></pre><button id="go">Click me</button>
<script>
const out = document.getElementById('out'), say = t => { out.textContent += t + '\\n'; };
(async () => {
  try { say('1 same-origin JSON: ' + (await (await fetch('same.json')).json()).who); } catch (e) { say('1 same-origin JSON: FAILED ' + e); }
  try { const r = await fetch('%OTHER%/secret.json', { mode: 'no-cors' }); const t = await r.text(); say('2 other-site JSON (no-cors): ' + (t ? 'READABLE ' + t : 'not readable, type ' + r.type)); } catch (e) { say('2 other-site JSON (no-cors): not readable, ' + e.name); }
  try { const r = await fetch('%OTHER%/secret.json'); say('3 other-site JSON (cors): READABLE ' + await r.text()); } catch (e) { say('3 other-site JSON (cors): not readable, ' + e.name); }
  const im = document.getElementById('im'); try { await im.decode(); } catch (e) {}
  const c = document.createElement('canvas'); c.width = c.height = 4; const g = c.getContext('2d'); g.drawImage(im, 0, 0, 4, 4);
  try { g.getImageData(0, 0, 1, 1); say('4 other-site image: ' + im.naturalWidth + 'px, pixels READABLE'); } catch (e) { say('4 other-site image: ' + im.naturalWidth + 'px, pixels not readable'); }
  say('done');
})();
let n = 0; document.getElementById('go').onclick = e => { e.target.textContent = 'Clicked ' + ++n; };
</script></body></html>
"""


def ff(ffmpeg, args, out, timeout=900):
    """跑一次 ffmpeg 写出 out。不读标准输入；15 分钟还没完就当卡住了，报出是哪个文件"""
    out = Path(out)
    out.parent.mkdir(parents=True, exist_ok=True)
    try:
        subprocess.run([ffmpeg, "-hide_banner", "-loglevel", "error", "-nostdin", "-y", *args, str(out)], check=True,
                       stdin=subprocess.DEVNULL, timeout=timeout)
    except subprocess.TimeoutExpired:
        sys.exit(f"做 {out.name} 时 ffmpeg {timeout} 秒还没完，停了。把这句话和上面的输出贴进报告")


def ts(s, sep="."):
    ms = int(round(s * 1000))
    return f"{ms // 3600000:02d}:{ms // 60000 % 60:02d}:{ms // 1000 % 60:02d}{sep}{ms % 1000:03d}"


def vtt(cues):
    return "WEBVTT\n\n" + "\n".join(f"{ts(a)} --> {ts(b)}\n{t}\n" for a, b, t in cues)


def page(title, video, tracks):
    """一个带 <video> 和几条 <track> 的网页（yt-dlp 读网页时把 track 当成网站字幕）"""
    tr = "\n".join(f'<track kind="subtitles" srclang="{lang}" label="{label}" src="{BASE}/{src}">' for lang, label, src in tracks)
    return f"""<!doctype html><html><head><meta charset="utf-8"><title>{title}</title></head><body>
<h1>{title}</h1>
<video controls width="640" src="{BASE}/{video}">
{tr}
</video></body></html>
"""


def prep(ffmpeg, root):
    """做全部测试素材：
    <T>/site/   测试网站：
                clip.mp4（12 秒）+ 4 种语言的字幕、rabbit.html（Rabbit test）；
                duo.mp4（15 秒）+ 英文、中文两条字幕、duo.html（Duo test，双语字幕用）；duo-broken.html（中文那条字幕的文件不在，看退回 AI 翻译）；
                vp9.webm（VP9 + Opus，6 秒，看「装进 MP4 照搬」）；hevc.mp4（HEVC）、h264.mkv（MKV）、src.mov（MJPEG）：看播放器放不放得了；
                tracks.mkv（两条音轨、两条字幕轨，看 macOS 播放器的字幕轨和音轨菜单）；
                long.mp4（12 分钟，画面上有秒数，剪辑用）；a~d.mp4（2 秒）、btn.mp4 和 button.html（插件网页按钮）；
                enc.m3u8（AES-128 加密的分段，60 秒）、long-title.html（标题很长，看文件名截断）；
                clone.html（复刻整站用：自己在网页上写出同源、跨域的内容读不读得到，跨域的从 18844 端口来）；
                ep1~ep4.mp3（纯音频）、feed.xml；speech.mp4（英文说话，语音识别用；要系统的语音合成，见 speech）
    <T>/long/   长片 测试 #2.mp4（和 long.mp4 一样，文件名带中文、空格、井号，拖进素材库后导出用）
    <T>/drop/   拖放用：a.mp4、sub/b.png、sub/notes.txt
    <T>/cookies/  cookies.txt（假的，导入用）、cookies-bad.txt（第 3 行格式不对）
    <T>/share.txt  分享文案（里面是 b.mp4 的链接）
    """
    root = Path(root).expanduser().resolve()
    site, drop = root / "site", root / "drop"
    for d in [site, drop / "sub", root / "long", root / "cookies"]:
        d.mkdir(parents=True, exist_ok=True)
    t0 = time.time()

    def av(secs, size="640x360", freq=440, src="testsrc2"):
        return ["-f", "lavfi", "-i", f"{src}=size={size}:rate=25:duration={secs}",
                "-f", "lavfi", "-i", f"sine=frequency={freq}:duration={secs}",
                "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest"]

    print("做视频……", flush=True)
    ff(ffmpeg, av(12, "1280x720"), site / "clip.mp4")
    ff(ffmpeg, av(15, "1280x720", 494), site / "duo.mp4")
    for i, n in enumerate("abcd"):
        ff(ffmpeg, av(2, freq=330 + 110 * i), site / f"{n}.mp4")
    ff(ffmpeg, av(8), site / "btn.mp4")
    ff(ffmpeg, ["-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=25:duration=3", "-c:v", "mjpeg", "-q:v", "3"], site / "src.mov")

    print("做 VP9 + Opus 的 WebM……", flush=True)
    ff(ffmpeg, ["-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=30:duration=6", "-f", "lavfi", "-i", "sine=frequency=523:duration=6",
                "-c:v", "libvpx-vp9", "-b:v", "1M", "-deadline", "realtime", "-cpu-used", "8", "-row-mt", "1",
                "-c:a", "libopus", "-b:a", "96k", "-shortest"], site / "vp9.webm")

    print("做 HEVC、MKV（看播放器放不放得了）……", flush=True)
    ff(ffmpeg, ["-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=25:duration=4", "-f", "lavfi", "-i", "sine=frequency=392:duration=4",
                "-c:v", "libx265", "-x265-params", "log-level=error", "-tag:v", "hvc1", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest"], site / "hevc.mp4")
    ff(ffmpeg, av(4, "1280x720", 349), site / "h264.mkv")
    # 两条音轨（英文 440 Hz、日文 660 Hz）、两条字幕轨（英文、中文）的 MKV：macOS 的播放器（libmpv）里看字幕轨、音轨菜单
    tw = root / "tracks-work"
    tw.mkdir(parents=True, exist_ok=True)
    srt = lambda lang: "\n".join(f"{k}\n{ts(a, ',')} --> {ts(b, ',')}\n{t}\n" for k, ((a, b), t) in enumerate(zip(TIMES, LINES[lang]), 1))  # noqa: E731
    (tw / "en.srt").write_text(srt("en"), encoding="utf-8")
    (tw / "zh.srt").write_text(srt("zh"), encoding="utf-8")
    ff(ffmpeg, ["-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=25:duration=12",
                "-f", "lavfi", "-i", "sine=frequency=440:duration=12", "-f", "lavfi", "-i", "sine=frequency=660:duration=12",
                "-i", str(tw / "en.srt"), "-i", str(tw / "zh.srt"),
                "-map", "0:v", "-map", "1:a", "-map", "2:a", "-map", "3:0", "-map", "4:0",
                "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-c:s", "srt",
                "-metadata:s:a:0", "language=eng", "-metadata:s:a:0", "title=English 440Hz",
                "-metadata:s:a:1", "language=jpn", "-metadata:s:a:1", "title=日本語 660Hz",
                "-metadata:s:s:0", "language=eng", "-metadata:s:s:0", "title=English",
                "-metadata:s:s:1", "language=chi", "-metadata:s:s:1", "title=中文"], site / "tracks.mkv")  # 不加 -shortest：字幕流先完，带它 ffmpeg 会一直等

    print("做 12 分钟的长片（剪辑用，要一两分钟）……", flush=True)
    secs = 720
    ff(ffmpeg, ["-f", "lavfi", "-i", f"testsrc=size=640x360:rate=25:duration={secs}",
                "-f", "lavfi", "-i", f"aevalsrc=0.4*sin(2*PI*330*t)*(0.55+0.45*sin(2*PI*t/7)):s=44100:d={secs}",
                "-c:v", "libx264", "-preset", "veryfast", "-crf", "30", "-g", "250", "-pix_fmt", "yuv420p",
                "-c:a", "aac", "-b:a", "96k", "-shortest"], site / "long.mp4")
    shutil.copyfile(site / "long.mp4", root / "long" / "长片 测试 #2.mp4")

    print("做字幕和网页……", flush=True)
    for lang in LINES:
        (site / f"clip.{lang}.vtt").write_text(vtt([(a, b, t) for (a, b), t in zip(TIMES, LINES[lang])]), encoding="utf-8")
    (site / "rabbit.html").write_text(page("Rabbit test", "clip.mp4", [(x, LABELS[x], f"clip.{x}.vtt") for x in LINES]), encoding="utf-8")
    (site / "duo.en.vtt").write_text(vtt(DUO_EN), encoding="utf-8")
    (site / "duo.zh.vtt").write_text(vtt(DUO_ZH), encoding="utf-8")
    (site / "duo.html").write_text(page("Duo test", "duo.mp4", [("en", "English", "duo.en.vtt"), ("zh", "中文", "duo.zh.vtt")]), encoding="utf-8")
    # 中文那条指向一个不存在的文件：列字幕时看得到，下的时候 404
    (site / "duo-broken.html").write_text(page("Duo broken", "duo.mp4", [("en", "English", "duo.en.vtt"), ("zh", "中文", "missing.zh.vtt")]), encoding="utf-8")
    (site / "button.html").write_text("""<!doctype html><html><head><meta charset="utf-8"><title>Captae test page</title></head><body>
<h1>Captae test page</h1><video src="btn.mp4" controls width="640" height="360"></video></body></html>
""", encoding="utf-8")
    # 加密的 M3U8：1.0 改成边下边解密边写盘（安全扫描 F4）
    enc = site / "enc"
    enc.mkdir(exist_ok=True)
    (enc / "k.key").write_bytes(bytes(range(16)))
    (root / "enc.keyinfo").write_text(f"{BASE}/enc/k.key\n{enc / 'k.key'}\n", encoding="utf-8")
    ff(ffmpeg, ["-f", "lavfi", "-i", "testsrc=size=1280x720:rate=25:duration=60", "-f", "lavfi", "-i", "sine=frequency=587:duration=60",
                "-c:v", "libx264", "-preset", "veryfast", "-g", "50", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest", "-f", "hls", "-hls_time", "4", "-hls_playlist_type", "vod",
                "-hls_key_info_file", str(root / "enc.keyinfo"), "-hls_base_url", f"{BASE}/enc/", "-hls_segment_filename", str(enc / "s%03d.ts")], site / "enc.m3u8")
    (site / "long-title.html").write_text(page(LONG_TITLE, "btn.mp4", []), encoding="utf-8")
    ff(ffmpeg, ["-f", "lavfi", "-i", "color=c=orange:s=320x180", "-frames:v", "1"], site / "other.png")
    (site / "same.json").write_text('{"who": "same-origin"}', encoding="utf-8")
    (site / "secret.json").write_text('{"who": "other site, private"}', encoding="utf-8")
    (site / "clone.html").write_text(CLONE_PAGE.replace("%OTHER%", OTHER), encoding="utf-8")
    links = ["rabbit.html", "clone.html", "enc.m3u8", "long-title.html", "duo.html", "duo-broken.html", "button.html", "vp9.webm", "long.mp4", "hevc.mp4", "h264.mkv", "tracks.mkv", "src.mov", "speech.mp4", "ep1.mp3", "feed.xml"]
    (site / "index.html").write_text("<!doctype html><html><head><meta charset=\"utf-8\"><title>Captae 1.0 e2e</title></head>"
                                     "<body style=\"font:18px sans-serif;padding:30px\"><ul>"
                                     + "".join(f'<li><a href="{x}">{x}</a></li>' for x in links) + "</ul></body></html>\n", encoding="utf-8")

    print("做纯音频……", flush=True)
    for k in range(1, 5):
        out = site / f"ep{k}.mp3"
        try:
            ff(ffmpeg, ["-f", "lavfi", "-i", f"sine=frequency={220 * k}:duration=5", "-c:a", "libmp3lame", "-b:a", "64k"], out)
        except subprocess.CalledProcessError:
            out.unlink(missing_ok=True)
            ff(ffmpeg, ["-f", "lavfi", "-i", f"sine=frequency={220 * k}:duration=5", "-c:a", "aac", "-b:a", "64k"], site / f"ep{k}.m4a")
    (site / "episodes.txt").write_text("2", encoding="utf-8")

    print("做拖放用的文件、cookies.txt……", flush=True)
    shutil.copyfile(site / "a.mp4", drop / "a.mp4")
    ff(ffmpeg, ["-f", "lavfi", "-i", "color=c=blue:s=640x480", "-frames:v", "1"], drop / "sub" / "b.png")
    (drop / "sub" / "notes.txt").write_text("这不是媒体文件，拖进来时应该跳过\n", encoding="utf-8")
    (root / "cookies" / "cookies.txt").write_text(COOKIES_OK, encoding="utf-8")
    (root / "cookies" / "cookies-bad.txt").write_text(COOKIES_BAD, encoding="utf-8")
    (root / "share.txt").write_text(SHARE_TEXT, encoding="utf-8")

    speech(ffmpeg, root, strict=False)
    print(f"做好了（{time.time() - t0:.0f} 秒）：{root}")
    for p in sorted(root.rglob("*")):
        if p.is_file() and p.name != "site.log":
            print(f"  {p.relative_to(root)}  {p.stat().st_size} 字节")


def speech(ffmpeg, root, strict=True):
    """用系统的语音合成念一段英文（SPEECH_TEXT），配上测试画面，做成 <T>/site/speech.mp4。
    Windows：System.Speech（PowerShell）；macOS：say；Linux：espeak-ng 或 espeak（没有就 sudo apt install -y espeak-ng）"""
    root = Path(root).expanduser().resolve()
    work = root / "speech-work"
    work.mkdir(parents=True, exist_ok=True)
    wav = work / ("speech.aiff" if sys.platform == "darwin" else "speech.wav")
    wav.unlink(missing_ok=True)
    try:
        if os.name == "nt":
            ps = ("Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; $s.Rate = -1; "
                  f"$s.SetOutputToWaveFile('{wav}'); $s.Speak('{SPEECH_TEXT}'); $s.Dispose()")
            subprocess.run(["powershell", "-NoProfile", "-NonInteractive", "-Command", ps], check=True, capture_output=True, timeout=120)
        elif sys.platform == "darwin":
            subprocess.run(["say", "-r", "170", "-o", str(wav), SPEECH_TEXT], check=True, capture_output=True, timeout=120)
        else:
            tts = shutil.which("espeak-ng") or shutil.which("espeak")
            if not tts:
                raise FileNotFoundError("没有 espeak-ng / espeak")
            subprocess.run([tts, "-s", "150", "-w", str(wav), SPEECH_TEXT], check=True, capture_output=True, timeout=120)
        if not wav.exists() or wav.stat().st_size < 1000:
            raise RuntimeError("语音合成没有写出声音文件")
    except (OSError, subprocess.SubprocessError, RuntimeError) as e:
        msg = getattr(e, "stderr", b"") or b""
        msg = msg.decode("utf-8", "replace").strip() if isinstance(msg, bytes) else str(msg)
        hint = "Linux 上先 sudo apt install -y espeak-ng，" if sys.platform.startswith("linux") else ""
        print(f"没做成 speech.mp4（语音合成不能用：{e} {msg[:200]}）。{hint}再单跑：e2e100.py speech <ffmpeg> <T>", flush=True)
        if strict:
            sys.exit(1)
        return
    ff(ffmpeg, ["-i", str(wav), "-f", "lavfi", "-i", "testsrc2=size=640x360:rate=25",
                "-map", "1:v", "-map", "0:a", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest"], root / "site" / "speech.mp4")
    print(f"做好了 speech.mp4（念的是：{SPEECH_TEXT}）", flush=True)


# ---------------- 本机测试网站 ----------------

CTYPES = {".mp4": "video/mp4", ".mov": "video/quicktime", ".webm": "video/webm", ".mkv": "video/x-matroska",
          ".vtt": "text/vtt; charset=utf-8", ".html": "text/html; charset=utf-8",
          ".mp3": "audio/mpeg", ".m4a": "audio/mp4", ".jpg": "image/jpeg", ".png": "image/png", ".txt": "text/plain; charset=utf-8",
          ".xml": "application/rss+xml; charset=utf-8", ".json": "application/json", ".m3u8": "application/vnd.apple.mpegurl", ".ts": "video/mp2t"}


def feed_xml(site):
    try:
        n = max(1, min(4, int((site / "episodes.txt").read_text(encoding="utf-8").strip())))
    except (OSError, ValueError):
        n = 2
    items = []
    for k in range(n, 0, -1):
        f = site / f"ep{k}.mp3"
        mime = "audio/mpeg"
        if not f.exists():
            f, mime = site / f"ep{k}.m4a", "audio/mp4"
        size = f.stat().st_size if f.exists() else 1000
        when = email.utils.format_datetime(datetime.datetime(2026, 12, k, 8, 0, tzinfo=datetime.timezone.utc))
        items.append(f"""<item><title>第 {k} 期：测试节目</title><guid isPermaLink="false">captae-e2e-ep{k}</guid><pubDate>{when}</pubDate>
<description>Captae 实测用的第 {k} 期</description><enclosure url="{BASE}/{f.name}" type="{mime}" length="{size}"/><itunes:duration>5</itunes:duration></item>""")
    return f"""<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd"><channel>
<title>Captae 测试播客</title><link>{BASE}/</link><description>Captae 1.0 实测用的本机播客</description><language>zh-cn</language>
{chr(10).join(items)}
</channel></rss>
""".encode("utf-8")


def send_body(h, data, ctype, head_only):
    """整段或者按 Range 给一段（yt-dlp、aria2c 都会带 Range）"""
    size = len(data)
    a, b, code = 0, size - 1, 200
    m = re.match(r"bytes=(\d*)-(\d*)", h.headers.get("Range") or "")
    if m and (m.group(1) or m.group(2)):
        if m.group(1):
            a = int(m.group(1))
            b = min(int(m.group(2)), size - 1) if m.group(2) else size - 1
        else:
            a = max(0, size - int(m.group(2)))
        if a >= size or a > b:
            h.send_response(416)
            h.send_header("Content-Range", f"bytes */{size}")
            h.send_header("Content-Length", "0")
            h.end_headers()
            return 416
        code = 206
    h.send_response(code)
    if code == 206:
        h.send_header("Content-Range", f"bytes {a}-{b}/{size}")
    h.send_header("Content-Type", ctype)
    h.send_header("Content-Length", str(b - a + 1))
    h.send_header("Accept-Ranges", "bytes")
    h.end_headers()
    if not head_only:
        try:
            h.wfile.write(data[a:b + 1])
        except (BrokenPipeError, ConnectionResetError):
            pass
    return code


def serve(root, port=SITE_PORT):
    root = Path(root).expanduser().resolve()
    site, log = root / "site", root / "site.log"

    class H(BaseHTTPRequestHandler):
        def note(self, code):
            line = f"{time.strftime('%H:%M:%S')} {self.command} {self.path} range={self.headers.get('Range')} ua={(self.headers.get('User-Agent') or '')[:80]} -> {code}"
            print(line, flush=True)
            with open(log, "a", encoding="utf-8") as f:
                f.write(line + "\n")

        def handle_any(self, head_only):
            path = urllib.parse.unquote(self.path.split("?")[0].split("#")[0])
            if path == "/":
                path = "/index.html"
            if path == "/feed.xml":
                return self.note(send_body(self, feed_xml(site), CTYPES[".xml"], head_only))
            # 只给 site 目录里的文件，不许 .. 跳出去
            rel = Path(*[p for p in path.split("/") if p and p != ".."]) if path.strip("/") else Path("index.html")
            f = (site / rel).resolve()
            if site not in f.parents or not f.is_file():
                self.send_response(404)
                self.send_header("Content-Length", "0")
                self.end_headers()
                return self.note(404)
            self.note(send_body(self, f.read_bytes(), CTYPES.get(f.suffix.lower(), "application/octet-stream"), head_only))

        def do_GET(self):
            self.handle_any(False)

        def do_HEAD(self):
            self.handle_any(True)

        def log_message(self, *a):
            pass

    print(f"测试网站：http://127.0.0.1:{port}/（rabbit.html、duo.html、duo-broken.html、button.html、vp9.webm、long.mp4……），文件在 {site}，请求记在 {log}", flush=True)
    # 另一个端口 = 另一个网站（clone.html 的跨域图片、JSON 从这里来）
    other = ThreadingHTTPServer(("127.0.0.1", int(OTHER.rsplit(":", 1)[1])), H)
    threading.Thread(target=other.serve_forever, daemon=True).start()
    ThreadingHTTPServer(("127.0.0.1", int(port)), H).serve_forever()


# ---------------- 假的 AI 模型 ----------------

def translate_line(text, target):
    lang = TARGETS.get(target)
    for d in DICT:
        for src in d.values():
            if text in src and lang in d:
                return d[lang][src.index(text)]
    return f"[{target}] {text}"


def llm(port=LLM_PORT, log=None, strict=False):
    """strict：学 OpenAI 的 gpt-6.1-terra 这类模型（issue #24），请求里带了 temperature 而且不是 1 就回 400，原文照 OpenAI 的写法"""
    log = Path(log or "llm.log").expanduser().resolve()

    def note(line):
        print(line, flush=True)
        with open(log, "a", encoding="utf-8") as f:
            f.write(line + "\n")

    class H(BaseHTTPRequestHandler):
        def reply(self, code, obj):
            data = json.dumps(obj, ensure_ascii=False).encode("utf-8")
            self.send_response(code)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def do_GET(self):
            if self.path.rstrip("/").endswith("/models"):
                return self.reply(200, {"object": "list", "data": [{"id": "fake", "object": "model", "owned_by": "captae-e2e"}]})
            self.reply(404, {"error": {"message": "not found"}})

        def do_POST(self):
            body = json.loads(self.rfile.read(int(self.headers.get("Content-Length") or 0)) or b"{}")
            if strict and "temperature" in body and body["temperature"] != 1:
                t = body["temperature"]
                note(f"{time.strftime('%H:%M:%S')} 回 400：不认 temperature={t}（strict，学 gpt-6.1-terra） | 模型={body.get('model')}")
                return self.reply(400, {"error": {"message": f"Unsupported value: 'temperature' does not support {t} with this model. Only the default (1) value is supported.",
                                                  "type": "invalid_request_error", "param": "temperature", "code": "unsupported_value"}})
            msgs = body.get("messages") or []
            system = next((m.get("content") for m in msgs if m.get("role") == "system"), "") or ""
            if isinstance(system, list):
                system = "\n".join(p.get("text", "") for p in system if isinstance(p, dict))
            user = msgs[-1].get("content") if msgs else ""
            has_image = isinstance(user, list) and any(p.get("type") == "image_url" for p in user)
            if isinstance(user, list):
                user = "\n".join(p.get("text", "") for p in user if p.get("type") == "text")
            user = user or ""
            m = re.search(r"into (.+?)\. Each line", system)
            if m:
                target = m.group(1)
                out = []
                for line in user.strip().splitlines():
                    n, _, s = line.partition("\t")
                    out.append(f"{n}\t{translate_line(s.strip(), target)}")
                text, kind = "\n".join(out), f"翻译成 {target}，{len(out)} 句"
            elif has_image or "main color" in system:
                text, kind = '{"color": "red"}', "测试连接：看图"
            elif "connection test" in system:
                text, kind = '{"ok": true}', "测试连接"
            else:
                text, kind = "{}", "别的请求"
            note(f"{time.strftime('%H:%M:%S')} {kind} | 模型={body.get('model')} | temperature={body.get('temperature')} | 收到：{user[:160]!r} | 回：{text[:200]!r}")
            self.reply(200, {"id": "chatcmpl-e2e", "object": "chat.completion", "model": body.get("model", "fake"),
                             "choices": [{"index": 0, "message": {"role": "assistant", "content": text}, "finish_reason": "stop"}],
                             "usage": {"prompt_tokens": 10, "completion_tokens": 10, "total_tokens": 20}})

        def log_message(self, *a):
            pass

    print(f"假的 AI 模型{'（strict：不认 temperature）' if strict else ''}：接口地址 http://127.0.0.1:{port}/v1，模型 fake，密钥随便填；请求记在 {log}", flush=True)
    ThreadingHTTPServer(("127.0.0.1", int(port)), H).serve_forever()


# ---------------- 查结果 ----------------

def run_text(cmd, timeout=60):
    r = subprocess.run(cmd, capture_output=True, timeout=timeout)
    return r.returncode, r.stdout.decode("utf-8", "replace"), r.stderr.decode("utf-8", "replace")


def ffprobe_json(ffprobe, f):
    code, out, err = run_text([ffprobe, "-v", "error", "-show_entries",
                               "format=duration:stream=index,codec_type,codec_name,width,height:stream_tags=encoder,language,title,handler_name:stream_disposition=default",
                               "-of", "json", str(f)])
    if code != 0:
        raise RuntimeError(err.strip()[:200])
    return json.loads(out or "{}")


def probe_one(ffprobe, f):
    try:
        d = ffprobe_json(ffprobe, f)
    except RuntimeError as e:
        return f"读不了（{e}）"
    parts = []
    dur = (d.get("format") or {}).get("duration")
    if dur:
        parts.append(f"时长 {float(dur):.2f} 秒")
    for s in d.get("streams") or []:
        tags = s.get("tags") or {}
        if s.get("codec_type") == "video":
            enc = tags.get("encoder", "")
            parts.append(f"视频 {s.get('codec_name')} {s.get('width')}x{s.get('height')}" + (f" 编码器「{enc}」" if enc else ""))
        elif s.get("codec_type") == "audio":
            parts.append(f"音频 {s.get('codec_name')}")
        elif s.get("codec_type") == "subtitle":
            parts.append(f"字幕 {s.get('codec_name')}" + (f"（{tags.get('language')}）" if tags.get("language") else ""))
    return "，".join(parts) or "没有流"


def probe(ffprobe, files):
    for f in files:
        print(f"{f}：{probe_one(ffprobe, f)}")


def streams(ffprobe, f):
    d = ffprobe_json(ffprobe, f)
    dur = (d.get("format") or {}).get("duration")
    print(f"{f}" + (f"（{float(dur):.2f} 秒）" if dur else ""))
    k = 0
    for s in d.get("streams") or []:
        tags = s.get("tags") or {}
        kind = s.get("codec_type")
        extra = f" {s.get('width')}x{s.get('height')}" if kind == "video" else ""
        sub = ""
        if kind == "subtitle":
            sub = f"  第 {k} 条字幕轨"
            k += 1
        default = "默认打开" if (s.get("disposition") or {}).get("default") else "默认不开"
        title = tags.get("title") or tags.get("handler_name") or ""
        print(f"  #{s.get('index')} {kind} {s.get('codec_name')}{extra}  语言={tags.get('language', '-')}  名字=「{title}」  {default}{sub}")


def subdump(ffmpeg, f, k=0):
    code, out, err = run_text([ffmpeg, "-hide_banner", "-loglevel", "error", "-i", str(f), "-map", f"0:s:{int(k)}", "-f", "srt", "pipe:1"])
    if code != 0:
        sys.exit(f"取不出第 {k} 条字幕轨：{err.strip()[:300]}")
    print(out.strip())


def latest(ffprobe, folder, n=6):
    files = [p for p in Path(folder).expanduser().rglob("*") if p.is_file() and not p.name.startswith(".")]
    files.sort(key=lambda p: p.stat().st_mtime, reverse=True)
    for p in files[: int(n)]:
        when = time.strftime("%m-%d %H:%M:%S", time.localtime(p.stat().st_mtime))
        info = probe_one(ffprobe, p) if p.suffix.lower() in MEDIA_EXT else f"{p.stat().st_size} 字节"
        print(f"{when}  {p}\n                {info}")


def frame(ffmpeg, video, sec, out):
    ff(ffmpeg, ["-ss", str(sec), "-i", str(video), "-frames:v", "1"], out)
    print(f"存好了：{Path(out).resolve()}")


# 按程序名认（不按命令行里有没有这几个字：路径里带 Captae 的终端、带着插件的浏览器都会被算进来）
PROC_NAME = re.compile(r"^(captae|captae-desktop|yt-dlp[\w.-]*|aria2c|ffmpeg|ffprobe|deno)(\.exe)?$", re.I)


def list_procs():
    """[(pid, 程序名, 命令行)]：Captae 自己的、它带的那几个程序"""
    rows = []
    if os.name == "nt":
        ps = ("[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-CimInstance Win32_Process | "
              "ForEach-Object { \"$($_.ProcessId)`t$($_.Name)`t$($_.CommandLine)\" }")
        _, out, _ = run_text(["powershell", "-NoProfile", "-Command", ps])
        for line in out.splitlines():
            pid, _, rest = line.partition("\t")
            name, _, cmd = rest.partition("\t")
            if pid.strip().isdigit() and PROC_NAME.match(name.strip()):
                rows.append((int(pid), name.strip(), cmd.strip() or name.strip()))
    else:
        # 先按程序名挑出来（macOS 的 comm 是完整路径，Linux 是程序名），再取这几个的完整命令行
        _, out, _ = run_text(["ps", "-axww", "-o", "pid=,comm="])
        names = {}
        for line in out.splitlines():
            pid, _, comm = line.strip().partition(" ")
            name = comm.strip().rsplit("/", 1)[-1]
            if pid.isdigit() and PROC_NAME.match(name):
                names[int(pid)] = name
        if names:
            _, out, _ = run_text(["ps", "-ww", "-o", "pid=,command=", "-p", ",".join(map(str, names))])
            for line in out.splitlines():
                pid, _, cmd = line.strip().partition(" ")
                if pid.isdigit() and int(pid) in names:
                    rows.append((int(pid), names[int(pid)], cmd.strip()))
    return [r for r in rows if r[0] != os.getpid()]


def procs():
    rows = list_procs()
    for pid, _, cmd in rows:
        print(f"{pid}\t{cmd}")
    print(f"（一共 {len(rows)} 个）")


def watch_procs(secs, out=None):
    seen, names, lines = set(), set(), []
    end = time.time() + float(secs)
    while time.time() < end:
        for _, name, cmd in list_procs():
            names.add(name)
            if cmd not in seen:
                seen.add(cmd)
                line = f"{time.strftime('%H:%M:%S')}  {cmd}"
                print(line, flush=True)
                lines.append(line)
        time.sleep(1)
    summary = f"这段时间出现过的程序：{', '.join(sorted(names)) or '没有'}"
    print(summary)
    if out:
        Path(out).write_text("\n".join(lines + [summary]) + "\n", encoding="utf-8")


ANSI = re.compile(r"\x1b\[[0-9;]*m")


def grep(pattern, paths):
    """按 UTF-8 读日志（去掉颜色码），打印含这个正则的行。路径可以带 *（Windows 的 PowerShell 不替你展开）"""
    import glob
    rx = re.compile(pattern)
    files = []
    for p in paths:
        hit = sorted(glob.glob(os.path.expanduser(p)))
        files.extend(hit or [p])
    n = 0
    for f in files:
        try:
            text = Path(f).read_bytes().decode("utf-8", "replace")
        except OSError as e:
            print(f"{f}：读不了（{e}）")
            continue
        for i, line in enumerate(ANSI.sub("", text).splitlines(), 1):
            if rx.search(line):
                print(f"{f}:{i}: {line}")
                n += 1
    print(f"（{len(files)} 个文件，{n} 行）")


def set_setting(data, key, value):
    f = Path(data).expanduser() / "settings.json"
    s = json.loads(f.read_text(encoding="utf-8-sig")) if f.exists() else {}
    try:
        v = json.loads(value)
    except ValueError:
        v = value
    print(f"{key}：{json.dumps(s.get(key), ensure_ascii=False)} → {json.dumps(v, ensure_ascii=False)}")
    s[key] = v
    f.write_text(json.dumps(s, ensure_ascii=False, indent=2), encoding="utf-8")


def db(data):
    f = Path(data).expanduser().resolve() / "library.sqlite"
    if not f.exists():
        sys.exit(f"没有素材库文件：{f}")
    return sqlite3.connect(f.as_uri() + "?mode=ro", uri=True, timeout=10)


def lib(data, n=12):
    c = db(data)
    total = c.execute("SELECT COUNT(*) FROM assets").fetchone()[0]
    print(f"素材库一共 {total} 条，最新的 {n} 条：")
    for aid, kind, title, path in c.execute("SELECT id, kind, title, path FROM assets ORDER BY created_at DESC, id DESC LIMIT ?", (int(n),)):
        there = "在" if path and Path(path).exists() else "不在"
        print(f"  {aid:>4}  {kind:<6} 文件{there}  {title[:60]}  |  {path}")
    c.close()


def edl(data, aid):
    c = db(data)
    try:
        row = c.execute("SELECT version, data, updated_at FROM edls WHERE asset_id = ?", (int(aid),)).fetchone()
    except sqlite3.OperationalError as e:
        sys.exit(f"读不了剪辑方案（{e}）")
    if not row:
        print(f"素材 {aid} 没有存着的剪辑方案")
        return
    when = time.strftime("%m-%d %H:%M:%S", time.localtime(row[2] / 1000))
    d = json.loads(row[1])
    print(f"素材 {aid} 的剪辑方案（第 {row[0]} 版，{when} 存的）：")
    # 结构见 crates/captae-core/src/edl.rs：{v, segments: [{id, start, end}], cut: [被删的句子的开始秒], pad}
    for k, s in enumerate(d.get("segments") or [], 1):
        a, b = s.get("start"), s.get("end")
        print(f"  第 {k} 段：{a} → {b}" + (f"（{b - a:.2f} 秒）" if isinstance(a, (int, float)) and isinstance(b, (int, float)) else ""))
    print("  原文：" + json.dumps(d, ensure_ascii=False)[:600])
    c.close()


def human(n):
    for u in ["字节", "KB", "MB", "GB"]:
        if n < 1024 or u == "GB":
            return f"{n:.0f} {u}" if u == "字节" else f"{n:.1f} {u}"
        n /= 1024


def vision(data):
    data = Path(data).expanduser().resolve()
    models = data / "models"
    vdir = models / "vision"
    print(f"模型目录：{vdir}（{'在' if vdir.exists() else '不在'}）")
    if vdir.exists():
        total = 0
        for p in sorted(vdir.rglob("*")):
            if p.is_file():
                total += p.stat().st_size
                rel = p.relative_to(vdir)
                if len(rel.parts) <= 4:
                    print(f"  {rel}  {human(p.stat().st_size)}")
        print(f"  一共 {human(total)}")
    found = list(models.rglob("selfcheck.json")) if models.exists() else []
    if not found:
        print("没有 selfcheck.json（模型还没下好，或者还没做过自检）")
    for f in found:
        print(f"自检记录 {f}：")
        try:
            print("  " + json.dumps(json.loads(f.read_text(encoding="utf-8")), ensure_ascii=False, indent=2).replace("\n", "\n  "))
        except (OSError, ValueError) as e:
            print(f"  读不了（{e}）")
    try:
        c = db(data)
        rows = c.execute("SELECT model, state, COUNT(*), SUM(frames) FROM frame_assets GROUP BY model, state").fetchall()
        print("素材看了多少（型号、状态、几条、几帧）：" + ("还没有" if not rows else ""))
        for m, st, k, fr in rows:
            print(f"  {m}  {st}  {k} 条  {fr or 0} 帧")
        for aid, st, note in c.execute("SELECT asset_id, state, note FROM frame_assets WHERE state != 'done' LIMIT 10"):
            print(f"  素材 {aid} {st}：{note}")
        print(f"记下的画面一共 {c.execute('SELECT COUNT(*) FROM frame_vecs').fetchone()[0]} 帧；vision_meta：{dict(c.execute('SELECT key, value FROM vision_meta').fetchall())}")
        c.close()
    except sqlite3.OperationalError as e:
        print(f"素材库里还没有搜画面的表（{e}）")


SCRATCH = re.compile(r"^(edl-|embed-|subs-)")


def leftovers(dirs):
    n = 0
    for d in dirs:
        d = Path(d).expanduser()
        if not d.exists():
            print(f"{d}：不在")
            continue
        for p in d.rglob("*"):
            if SCRATCH.match(p.name):
                print(f"  {p}  {'目录' if p.is_dir() else human(p.stat().st_size)}")
                n += 1
    print(f"（一共 {n} 个临时文件或目录）")


def trash_list():
    if os.name == "nt":
        ps = ("[Console]::OutputEncoding=[Text.Encoding]::UTF8; $sh = New-Object -ComObject Shell.Application; "
              "$sh.Namespace(10).Items() | ForEach-Object { \"$($_.Name)`t$($_.Path)\" }")
        code, out, err = run_text(["powershell", "-NoProfile", "-Command", ps])
        lines = [x for x in out.splitlines() if x.strip()]
        for x in lines:
            print("  " + x)
        print(f"（回收站里 {len(lines)} 项）" + (f" {err.strip()[:200]}" if code else ""))
        return
    d = Path.home() / (".Trash" if sys.platform == "darwin" else ".local/share/Trash/files")
    if not d.exists():
        print(f"{d} 不在：废纸篓是空的（从来没往里放过东西）")
        return
    try:
        items = sorted(d.iterdir(), key=lambda p: p.stat().st_mtime, reverse=True)
    except OSError as e:
        hint = "。macOS 上终端没有「完全磁盘访问权限」时读不了废纸篓，打开访达的废纸篓截图代替" if sys.platform == "darwin" else ""
        print(f"读不了 {d}（{e}）{hint}")
        return
    for p in items:
        print(f"  {time.strftime('%m-%d %H:%M:%S', time.localtime(p.stat().st_mtime))}  {p.name}")
    print(f"（{d} 里 {len(items)} 项）")


def vcrt():
    if os.name != "nt":
        sys.exit("只在 Windows 上用")
    sysdir = Path(os.environ.get("SystemRoot", r"C:\Windows")) / "System32"
    for n in ["vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll", "msvcp140_1.dll", "concrt140.dll", "onnxruntime.dll"]:
        p = sysdir / n
        print(f"  {p}：{'在 ' + human(p.stat().st_size) if p.exists() else '不在'}")
    import winreg
    for key in [r"SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\x64", r"SOFTWARE\WOW6432Node\Microsoft\VisualStudio\14.0\VC\Runtimes\x64"]:
        try:
            with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, key) as k:
                vals = {n: winreg.QueryValueEx(k, n)[0] for n in ["Installed", "Version"] if _has(k, n)}
                print(f"  HKLM\\{key}：{vals}")
        except OSError:
            print(f"  HKLM\\{key}：没有")


def _has(k, name):
    import winreg
    try:
        winreg.QueryValueEx(k, name)
        return True
    except OSError:
        return False


def ortload(path):
    """加载 ONNX Runtime 的动态库，调 OrtGetApiBase()->GetVersionString() 打印版本"""
    p = Path(path).expanduser().resolve()
    if not p.is_file():
        sys.exit(f"没有这个文件：{p}")
    try:
        lib_ = ctypes.WinDLL(str(p)) if os.name == "nt" else ctypes.CDLL(str(p))
    except OSError as e:
        sys.exit(f"加载不了 {p}：{e}")

    class ApiBase(ctypes.Structure):
        _fields_ = [("GetApi", ctypes.c_void_p), ("GetVersionString", ctypes.CFUNCTYPE(ctypes.c_char_p))]

    lib_.OrtGetApiBase.restype = ctypes.POINTER(ApiBase)
    base = lib_.OrtGetApiBase()
    ver = base.contents.GetVersionString()
    print(f"加载得了：{p}，ONNX Runtime 自己报的版本 {ver.decode() if ver else '（空）'}")


def main(a):
    cmd = a[0] if a else ""
    try:
        if cmd == "prep":
            prep(a[1], a[2])
        elif cmd == "speech":
            speech(a[1], a[2])
        elif cmd == "serve":
            serve(a[1], a[2] if len(a) > 2 else SITE_PORT)
        elif cmd == "llm":
            llm(a[1] if len(a) > 1 else LLM_PORT, a[2] if len(a) > 2 else None, len(a) > 3 and a[3] == "strict")
        elif cmd == "probe":
            probe(a[1], a[2:])
        elif cmd == "streams":
            streams(a[1], a[2])
        elif cmd == "subdump":
            subdump(a[1], a[2], a[3] if len(a) > 3 else 0)
        elif cmd == "latest":
            latest(a[1], a[2], a[3] if len(a) > 3 else 6)
        elif cmd == "frame":
            frame(a[1], a[2], a[3], a[4])
        elif cmd == "procs":
            procs()
        elif cmd == "watch-procs":
            watch_procs(a[1], a[2] if len(a) > 2 else None)
        elif cmd == "grep":
            grep(a[1], a[2:])
        elif cmd == "set":
            set_setting(a[1], a[2], a[3])
        elif cmd == "lib":
            lib(a[1], a[2] if len(a) > 2 else 12)
        elif cmd == "edl":
            edl(a[1], a[2])
        elif cmd == "vision":
            vision(a[1])
        elif cmd == "leftovers":
            leftovers(a[1:])
        elif cmd == "trash-list":
            trash_list()
        elif cmd == "vcrt":
            vcrt()
        elif cmd == "ortload":
            ortload(a[1])
        else:
            print(__doc__)
            sys.exit(2)
    except IndexError:
        print(__doc__)
        sys.exit(2)
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main(sys.argv[1:])
