//! yt-dlp 常驻后台 Worker（JSON-RPC over stdin/stdout）。
//!
//! 桌面端附带的 PyInstaller 版 yt-dlp 每次冷启动要耗时 200–700ms（Windows 上可达 1.5s），
//! 本模块通过 yt-dlp 官方的 `--plugin-dirs` 机制把当前 yt-dlp 进程直接变成常驻 Worker：
//! - 无需系统安装 Python，支持随包目录版、自动更新版与系统版 yt-dlp
//! - 首次启动后复用 Python 解释器、已导入的提取器模块与底层依赖，后续每次 probe 省去全部冷启动开销
//! - 内部调用官方 `yt_dlp.parse_options(args)` + `YoutubeDL(ydl_opts).extract_info(..., download=False)`，
//!   与命令行 `yt-dlp -J` 的参数（代理、cookies、js-runtimes、flat-playlist、extractor-args）完全对齐
//! - 任何启动失败、不支持（例如测试用假脚本）、超时或崩溃均无缝回退到传统子进程模式

use crate::tools::{Tool, Toolbox};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout};

const MAX_IDLE_PER_EXE: usize = 2;
const IDLE_TTL: Duration = Duration::from_secs(300);
const BOOT_TIMEOUT: Duration = Duration::from_secs(15);

/// 注入到 `<temp>/captae/yt_dlp_plugins/extractor/captae_worker.py` 的常驻插件。
/// 注册标准 `CaptaeWorkerIE`（匹配 `captae-worker://boot`），等 yt-dlp 完成模块导入后零网络开销进入 JSON-RPC 循环，
/// 彻底避免在 import lock 期间重入 `YoutubeDL`。
const WORKER_PLUGIN_PY: &str = r#"
import io
import json
import os
import sys

from yt_dlp.extractor.common import InfoExtractor


class CaptaeWorkerIE(InfoExtractor):
    _VALID_URL = r"^captae-worker://boot$"

    def _real_extract(self, url):
        if os.environ.pop("CAPTAE_YTDLP_WORKER", None) != "1":
            return {"id": "boot", "title": "boot"}

        import yt_dlp

        real_out = sys.stdout
        real_in = sys.stdin

        class _CaptaeLogger:
            def __init__(self, errs):
                self._errs = errs

            def debug(self, msg):
                pass

            def info(self, msg):
                pass

            def warning(self, msg):
                s = str(msg)
                if not s.startswith("WARNING:"):
                    s = "WARNING: " + s
                self._errs.append(s)

            def error(self, msg):
                s = str(msg)
                if not s.startswith("ERROR:"):
                    s = "ERROR: " + s
                self._errs.append(s)

        def _reply(obj):
            real_out.write(json.dumps(obj, ensure_ascii=False, separators=(",", ":"), default=str) + "\n")
            real_out.flush()

        _reply({"ready": True, "version": getattr(yt_dlp.version, "__version__", "")})

        while True:
            line = real_in.readline()
            if not line:
                break
            line = line.strip()
            if not line:
                continue
            try:
                req = json.loads(line)
            except Exception as e:
                _reply({"ok": False, "stderr": f"ERROR: invalid worker request: {e}"})
                continue
            op = req.get("op")
            if op == "ping":
                _reply({"ok": True})
                continue
            if op == "quit":
                break
            if op != "probe":
                _reply({"ok": False, "stderr": f"ERROR: unknown worker op: {op}"})
                continue

            args = req.get("args") or []
            errs = []
            sink_out = io.StringIO()
            sink_err = io.StringIO()
            old_out, old_err = sys.stdout, sys.stderr
            sys.stdout, sys.stderr = sink_out, sink_err
            try:
                _, _, urls, ydl_opts = yt_dlp.parse_options(args)
                if not urls:
                    raise RuntimeError("missing url in worker probe args")
                ydl_opts["quiet"] = True
                ydl_opts["no_warnings"] = False
                ydl_opts["simulate"] = True
                ydl_opts["skip_download"] = True
                ydl_opts["no_color"] = True
                ydl_opts["color"] = {"stderr": "no_color", "stdout": "no_color"}
                ydl_opts["plugin_dirs"] = []
                ydl_opts["logger"] = _CaptaeLogger(errs)
                with yt_dlp.YoutubeDL(ydl_opts) as ydl:
                    info = ydl.extract_info(urls[0], download=False)
                    data = ydl.sanitize_info(info)
                extra = sink_err.getvalue().strip()
                if extra:
                    errs.append(extra)
                _reply({"ok": True, "data": data, "stderr": "\n".join(errs)})
            except SystemExit as e:
                extra = sink_err.getvalue().strip()
                if extra:
                    errs.append(extra)
                errs.append(f"ERROR: yt-dlp exited with {e.code}")
                _reply({"ok": False, "stderr": "\n".join(errs)})
            except Exception as e:
                extra = sink_err.getvalue().strip()
                if extra:
                    errs.append(extra)
                msg = str(e)
                if msg and not any(msg in x for x in errs):
                    errs.append(msg if msg.startswith("ERROR:") else "ERROR: " + msg)
                _reply({"ok": False, "stderr": "\n".join(errs)})
            finally:
                sys.stdout, sys.stderr = old_out, old_err

        os._exit(0)
"#;

/// 插件目录：每个进程只落盘一次，复用同一目录。
static PLUGIN_DIR: LazyLock<Option<PathBuf>> = LazyLock::new(|| {
    let dir = std::env::temp_dir().join(format!("captae-ytdlp-worker-{}", std::process::id()));
    let mod_dir = dir.join("captae").join("yt_dlp_plugins").join("extractor");
    std::fs::create_dir_all(&mod_dir).ok()?;
    std::fs::write(mod_dir.join("captae_worker.py"), WORKER_PLUGIN_PY).ok()?;
    Some(dir)
});

struct Worker {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    last_used: Instant,
}

impl Worker {
    fn alive(&mut self) -> bool {
        self.last_used.elapsed() < IDLE_TTL && matches!(self.child.try_wait(), Ok(None))
    }
}

static POOL: LazyLock<Mutex<HashMap<PathBuf, Vec<Worker>>>> = LazyLock::new(Default::default);
/// 确认不支持常驻插件的 yt-dlp 路径（如单元测试里的假 shell 脚本），避免反复尝试启动
static UNSUPPORTED: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Default::default);

fn take_idle(exe: &Path) -> Option<Worker> {
    let mut pool = POOL.lock().unwrap();
    let list = pool.get_mut(exe)?;
    while let Some(mut w) = list.pop() {
        if w.alive() {
            return Some(w);
        }
        let _ = w.child.start_kill();
    }
    None
}

fn put_idle(exe: PathBuf, mut w: Worker) {
    w.last_used = Instant::now();
    let mut pool = POOL.lock().unwrap();
    let list = pool.entry(exe).or_default();
    list.retain_mut(|x| x.alive());
    if list.len() < MAX_IDLE_PER_EXE {
        list.push(w);
    } else {
        let _ = w.child.start_kill();
    }
}

async fn spawn_worker(tools: &Toolbox, exe: &Path) -> Option<Worker> {
    let plugin_dir = PLUGIN_DIR.as_ref()?;
    let mut c = tools.ytdlp_at(exe);
    c.env("CAPTAE_YTDLP_WORKER", "1")
        .arg("--quiet")
        .arg("--no-warnings")
        .arg("--plugin-dirs")
        .arg(plugin_dir)
        // 触发 CaptaeWorkerIE._real_extract，零网络请求直接进入常驻循环
        .arg("captae-worker://boot")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    let mut child = c.spawn().ok()?;
    let stdin = child.stdin.take()?;
    let stdout = child.stdout.take()?;
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let ok = match tokio::time::timeout(BOOT_TIMEOUT, reader.read_line(&mut line)).await {
        Ok(Ok(n)) if n > 0 => serde_json::from_str::<Value>(&line).ok().is_some_and(|v| v["ready"].as_bool() == Some(true)),
        _ => false,
    };
    if !ok {
        let _ = child.start_kill();
        UNSUPPORTED.lock().unwrap().insert(exe.to_path_buf());
        return None;
    }
    Some(Worker { child, stdin, stdout: reader, last_used: Instant::now() })
}

/// 判断可执行文件是否是真实的原生 yt-dlp（Mach-O / ELF / PE）或 Python 入口脚本；
/// 排除 `#!/bin/sh` / `#!/bin/bash` 等 shell 包装或测试替身，避免误注入 `--plugin-dirs`。
fn looks_like_ytdlp(exe: &Path) -> bool {
    let Ok(mut f) = std::fs::File::open(exe) else { return false };
    let mut head = [0u8; 64];
    let Ok(n) = std::io::Read::read(&mut f, &mut head) else { return false };
    let h = &head[..n];
    if h.len() < 4 {
        return false;
    }
    // Mach-O (64-bit / universal) / ELF / Windows PE
    if matches!(&h[..4], [0xCF, 0xFA, 0xED, 0xFE] | [0xFE, 0xED, 0xFA, 0xCF] | [0xCA, 0xFE, 0xBA, 0xBE] | [0x7F, b'E', b'L', b'F']) || h.starts_with(b"MZ") {
        return true;
    }
    // Python 脚本入口（`#!/usr/bin/env python3`、`#!/.../python3`）
    if h.starts_with(b"#!") {
        let first = String::from_utf8_lossy(h);
        let line = first.lines().next().unwrap_or("").to_ascii_lowercase();
        return line.contains("python");
    }
    false
}

/// 后台预热一个常驻 Worker（例如应用启动时调用），让用户的第一次解析也免除冷启动耗时。
pub async fn warmup(tools: &Toolbox) {
    if !tools.runner.spawns() || tools.block_internal {
        return;
    }
    let Ok(exe) = tools.path(Tool::YtDlp) else { return };
    if !looks_like_ytdlp(&exe) || UNSUPPORTED.lock().unwrap().contains(&exe) {
        return;
    }
    if let Some(w) = take_idle(&exe) {
        put_idle(exe, w);
        return;
    }
    if let Some(w) = spawn_worker(tools, &exe).await {
        tracing::info!("yt-dlp 常驻 Worker 预热就绪：{}", exe.display());
        put_idle(exe, w);
    }
}

/// 通过常驻 Worker 执行一次等价于 `yt-dlp -J <args>` 的探测。
/// - `Some(Ok(v))`：解析成功
/// - `Some(Err(stderr))`：yt-dlp 提取报错（交给 `errors::classify`）
/// - `None`：常驻 Worker 不可用或异常中断，调用方回退到传统子进程
pub async fn probe(tools: &Toolbox, args: &[String], timeout: Duration) -> Option<Result<Value, String>> {
    if !tools.runner.spawns() || tools.block_internal {
        return None;
    }
    let exe = tools.path(Tool::YtDlp).ok()?;
    if !looks_like_ytdlp(&exe) || UNSUPPORTED.lock().unwrap().contains(&exe) {
        return None;
    }
    let mut w = match take_idle(&exe) {
        Some(w) => w,
        None => spawn_worker(tools, &exe).await?,
    };

    let mut full_args = tools.ytdlp_base_args();
    full_args.extend(args.iter().cloned());
    let req = serde_json::json!({ "op": "probe", "args": full_args });
    let mut payload = serde_json::to_vec(&req).ok()?;
    payload.push(b'\n');

    let io_res = tokio::time::timeout(timeout, async {
        w.stdin.write_all(&payload).await?;
        w.stdin.flush().await?;
        let mut line = String::new();
        let n = w.stdout.read_line(&mut line).await?;
        if n == 0 {
            return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "worker eof"));
        }
        Ok::<String, std::io::Error>(line)
    })
    .await;

    let line = match io_res {
        Ok(Ok(l)) => l,
        _ => {
            // 超时或管道异常：直接杀掉该 Worker，不放回池中，避免帧错位
            let _ = w.child.start_kill();
            return None;
        }
    };

    let resp: Value = match serde_json::from_str(&line) {
        Ok(v) => v,
        Err(_) => {
            let _ = w.child.start_kill();
            return None;
        }
    };

    // 通信健康，放回空闲池供下一次复用来消除冷启动
    put_idle(exe, w);

    if resp["ok"].as_bool() == Some(true) {
        Some(Ok(resp["data"].clone()))
    } else {
        Some(Err(resp["stderr"].as_str().unwrap_or("").to_string()))
    }
}

/// 关闭并清理池中全部常驻 Worker（进程退出时调用）。
pub fn shutdown_all() {
    let mut pool = POOL.lock().unwrap();
    for (_, mut list) in pool.drain() {
        for mut w in list.drain(..) {
            let _ = w.child.start_kill();
        }
    }
    if let Some(dir) = PLUGIN_DIR.as_ref() {
        let _ = std::fs::remove_dir_all(dir);
    }
}
