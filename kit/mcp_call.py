"""像 AI 助手那样调一次 Captae 的 MCP 工具，打印结果。只用 Python 标准库，三个系统通用。

用法：python -I mcp_call.py <captae 命令行程序的完整路径> <工具名> '<参数 JSON>' [最多等几秒，默认 600]
     参数也可以写成 @文件名（从文件读 JSON；Windows 的 PowerShell 里引号难写时用）。（1.0 实测加的）
例子：python -I mcp_call.py "C:\\Users\\me\\AppData\\Local\\Captae\\captae.exe" download '{"url": "https://...", "start": "0:10", "end": "0:20"}'
     Set-Content C:\\e2e\\q.json '{"q": "a dragon"}'; python -I mcp_call.py $CLI search_frames '@C:\\e2e\\q.json'
"""
import json
import subprocess
import sys
import threading
import time

for _s in (sys.stdout, sys.stderr):
    try:
        _s.reconfigure(encoding="utf-8", errors="replace")
    except (AttributeError, ValueError):
        pass


def load_args(s):
    if s.startswith("@"):
        with open(s[1:], encoding="utf-8-sig") as f:
            return json.load(f)
    return json.loads(s)


def main():
    exe, tool, args = sys.argv[1], sys.argv[2], load_args(sys.argv[3])
    wait = float(sys.argv[4]) if len(sys.argv) > 4 else 600
    p = subprocess.Popen([exe, "mcp", "--stdio"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                         text=True, encoding="utf-8")
    replies = {}

    def read():
        for line in p.stdout:
            line = line.strip()
            if not line:
                continue
            try:
                m = json.loads(line)
            except ValueError:
                print("（不是 JSON 的输出）", line, flush=True)
                continue
            if "id" in m:
                replies[m["id"]] = m
            else:
                print("通知：", json.dumps(m, ensure_ascii=False)[:300], flush=True)

    threading.Thread(target=read, daemon=True).start()

    def send(obj):
        p.stdin.write(json.dumps(obj) + "\n")
        p.stdin.flush()

    def call(i, method, params, secs):
        send({"jsonrpc": "2.0", "id": i, "method": method, "params": params})
        t0 = time.time()
        while i not in replies:
            if time.time() - t0 > secs or p.poll() is not None:
                print(f"{method} 没有回应（{secs} 秒）；stderr：", p.stderr.read()[-2000:] if p.poll() is not None else "", flush=True)
                sys.exit(1)
            time.sleep(0.2)
        return replies[i]

    r = call(1, "initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "captae-e2e", "version": "1"}}, 30)
    print("initialize：", r.get("result", {}).get("serverInfo"), flush=True)
    send({"jsonrpc": "2.0", "method": "notifications/initialized"})
    t0 = time.time()
    r = call(2, "tools/call", {"name": tool, "arguments": args}, wait)
    print(f"{tool} 用了 {time.time() - t0:.1f} 秒，结果：", flush=True)
    print(json.dumps(r, ensure_ascii=False, indent=2), flush=True)
    p.stdin.close()
    try:
        p.wait(10)
    except subprocess.TimeoutExpired:
        p.kill()


if __name__ == "__main__":
    main()
