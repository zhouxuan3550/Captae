//! yt-dlp 常驻后台 Worker（JSON-RPC over stdin/stdout）。
//!
//! 桌面端附带的 PyInstaller 版 yt-dlp 每次冷启动要耗时 200–700ms（Windows 上可达 1.5s），
//! 本模块通过 yt-dlp 官方的 `--plugin-dirs` 机制把当前 yt-dlp 进程直接变成常驻 Worker：
//! - 无需系统安装 Python，支持随包目录版、自动更新版与系统版 yt-dlp
//! - 首次启动后复用 Python 解释器、已导入的提取器模块与底层依赖，后续每次 probe 省去全部冷启动开销
//! - 内部调用官方 `yt_dlp.parse_options(args)` + `YoutubeDL(ydl_opts).extract_info(..., download=False)`，
//!   与命令行 `yt-dlp -J` 的参数（代理、cookies、js-runtimes、flat-playlist、extractor-args）完全对齐
//! - 任何启动失败、不支持（例如测试用假脚本）、超时或崩溃均无缝回退到传统子进程模式

use crate::tools::{Proc, Tool, Toolbox};
use serde_json::Value;
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, ChildStdout};

const MAX_IDLE_PER_KEY: usize = 2;
const IDLE_TTL: Duration = Duration::from_secs(300);
const BOOT_TIMEOUT: Duration = Duration::from_secs(15);
/// 启动超时（高负载/杀毒扫描）短暂冷却后允许自动恢复；非正常退出（不兼容版本）冷却更久但不永久拉黑
const TRANSIENT_COOLDOWN: Duration = Duration::from_secs(60);
const UNSUPPORTED_COOLDOWN: Duration = Duration::from_secs(600);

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

/// 私有插件目录：随机后缀 + 0700 目录 + 0600 原子落盘，避免 `/tmp` 可预测路径劫持。
static PLUGIN_DIR: LazyLock<Mutex<Option<PathBuf>>> = LazyLock::new(Default::default);

fn create_private_dir(path: &Path) -> std::io::Result<()> {
    let mut b = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        b.mode(0o700);
    }
    b.create(path)
}

fn ensure_plugin_dir(tools: &Toolbox) -> Option<PathBuf> {
    let mut slot = PLUGIN_DIR.lock().unwrap();
    if let Some(dir) = slot.as_ref() {
        if dir.join("captae").join("yt_dlp_plugins").join("extractor").join("captae_worker.py").is_file() {
            return Some(dir.clone());
        }
    }
    let parent = match tools.data_dir.as_ref() {
        Some(d) => {
            let work = d.join("work");
            let _ = std::fs::create_dir_all(&work);
            if work.is_dir() { work } else { std::env::temp_dir() }
        }
        None => std::env::temp_dir(),
    };
    let mut root = None;
    for _ in 0..4 {
        let token = hex::encode(rand::random::<[u8; 16]>());
        let cand = parent.join(format!("captae-ytdlp-worker-{}-{token}", std::process::id()));
        match create_private_dir(&cand) {
            Ok(()) => {
                root = Some(cand);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    }
    let root = root?;
    let p1 = root.join("captae");
    let p2 = p1.join("yt_dlp_plugins");
    let p3 = p2.join("extractor");
    for d in [&p1, &p2, &p3] {
        if create_private_dir(d).is_err() {
            let _ = std::fs::remove_dir_all(&root);
            return None;
        }
    }
    let script = p3.join("captae_worker.py");
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let ok = opts.open(&script).and_then(|mut f| f.write_all(WORKER_PLUGIN_PY.as_bytes())).is_ok();
    if !ok {
        let _ = std::fs::remove_dir_all(&root);
        return None;
    }
    *slot = Some(root.clone());
    Some(root)
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct PoolKey {
    exe: PathBuf,
    /// 纳入有效代理配置，防止切换代理后复用到旧代理环境变量的常驻 Worker
    proxy: String,
    /// 严格隔离 block_internal 边界与本地 net::gate 地址，防止桌面端与插件/服务器串池绕过内网拦截
    block_internal: bool,
    gate_url: Option<String>,
}

impl PoolKey {
    fn of(tools: &Toolbox, exe: PathBuf) -> Self {
        let eff = tools.proxy();
        let proxy = format!(
            "{}|{}|{}|{}",
            eff.mode,
            eff.http.as_deref().unwrap_or(""),
            eff.https.as_deref().unwrap_or(""),
            eff.no_proxy.join(","),
        );
        let gate_url = if tools.block_internal { crate::net::gate::url_for(&eff) } else { None };
        Self { exe, proxy, block_internal: tools.block_internal, gate_url }
    }
}

struct Worker {
    /// 经由 `tools::spawn` 托管：纳入 `tools::LIVE` 与 Windows Job，Drop 和 `kill_all` 时连同 `deno` 子孙树一并清理
    child: Proc,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    last_used: Instant,
}

impl Worker {
    fn alive(&mut self) -> bool {
        self.last_used.elapsed() < IDLE_TTL && matches!(self.child.try_wait(), Ok(None))
    }
}

static POOL: LazyLock<Mutex<HashMap<PoolKey, Vec<Worker>>>> = LazyLock::new(Default::default);
/// 启动失败/超时冷却表（带 TTL，避免单次超时导致整个进程生命周期永久降级）
static COOLDOWN: LazyLock<Mutex<HashMap<PathBuf, Instant>>> = LazyLock::new(Default::default);

fn in_cooldown(exe: &Path) -> bool {
    let mut map = COOLDOWN.lock().unwrap();
    let now = Instant::now();
    map.retain(|_, until| *until > now);
    map.contains_key(exe)
}

fn mark_cooldown(exe: &Path, dur: Duration) {
    COOLDOWN.lock().unwrap().insert(exe.to_path_buf(), Instant::now() + dur);
}

fn take_idle(key: &PoolKey) -> Option<Worker> {
    let mut pool = POOL.lock().unwrap();
    let list = pool.get_mut(key)?;
    while let Some(mut w) = list.pop() {
        if w.alive() {
            return Some(w);
        }
        // Drop(Proc) 会通过 kill_tree 清理进程树
    }
    None
}

fn put_idle(key: PoolKey, mut w: Worker) {
    w.last_used = Instant::now();
    let mut pool = POOL.lock().unwrap();
    let list = pool.entry(key).or_default();
    list.retain_mut(|x| x.alive());
    if list.len() < MAX_IDLE_PER_KEY {
        list.push(w);
    }
    // 超过上限时 w 在此 drop，自动 kill_tree
}

async fn spawn_worker(tools: &Toolbox, exe: &Path) -> Option<Worker> {
    let plugin_dir = ensure_plugin_dir(tools)?;
    let mut c = tools.ytdlp_at(exe);
    c.env("CAPTAE_YTDLP_WORKER", "1")
        .arg("--quiet")
        .arg("--no-warnings")
        .arg("--plugin-dirs")
        .arg(&plugin_dir)
        // 触发 CaptaeWorkerIE._real_extract，零网络请求直接进入常驻循环
        .arg("captae-worker://boot")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    let mut child = crate::tools::spawn(&mut c).ok()?;
    let stdin = child.stdin.take()?;
    let stdout = child.stdout.take()?;
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    match tokio::time::timeout(BOOT_TIMEOUT, reader.read_line(&mut line)).await {
        Ok(Ok(n)) if n > 0 && serde_json::from_str::<Value>(&line).ok().is_some_and(|v| v["ready"].as_bool() == Some(true)) => {
            Some(Worker { child, stdin, stdout: reader, last_used: Instant::now() })
        }
        Err(_) => {
            // 启动超时多半由高负载或杀毒扫描导致：短暂冷却后自动恢复，不永久拉黑
            drop(child);
            mark_cooldown(exe, TRANSIENT_COOLDOWN);
            None
        }
        Ok(_) => {
            drop(child);
            mark_cooldown(exe, UNSUPPORTED_COOLDOWN);
            None
        }
    }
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
    if !tools.runner.spawns() {
        return;
    }
    let Ok(exe) = tools.path(Tool::YtDlp) else { return };
    if !looks_like_ytdlp(&exe) || in_cooldown(&exe) {
        return;
    }
    let key = PoolKey::of(tools, exe.clone());
    if let Some(w) = take_idle(&key) {
        put_idle(key, w);
        return;
    }
    if let Some(w) = spawn_worker(tools, &exe).await {
        tracing::info!("yt-dlp 常驻 Worker 预热就绪：{}", exe.display());
        put_idle(key, w);
    }
}

/// 通过常驻 Worker 执行一次等价于 `yt-dlp -J <args>` 的探测。
/// - `Some(Ok(v))`：解析成功
/// - `Some(Err(stderr))`：yt-dlp 提取报错（交给 `errors::classify`）
/// - `None`：常驻 Worker 不可用或异常中断，调用方回退到传统子进程
pub async fn probe(tools: &Toolbox, args: &[String], timeout: Duration) -> Option<Result<Value, String>> {
    if !tools.runner.spawns() {
        return None;
    }
    let exe = tools.path(Tool::YtDlp).ok()?;
    if !looks_like_ytdlp(&exe) || in_cooldown(&exe) {
        return None;
    }
    let key = PoolKey::of(tools, exe.clone());
    let mut w = match take_idle(&key) {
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
            // 超时或管道异常：直接丢弃该 Worker，Proc::drop 会连同 deno 子进程树一并杀掉，不放回池中
            drop(w);
            return None;
        }
    };

    let resp: Value = match serde_json::from_str(&line) {
        Ok(v) => v,
        Err(_) => {
            drop(w);
            return None;
        }
    };

    // 通信健康，放回空闲池供下一次复用来消除冷启动
    put_idle(key, w);

    if resp["ok"].as_bool() == Some(true) {
        Some(Ok(resp["data"].clone()))
    } else {
        Some(Err(resp["stderr"].as_str().unwrap_or("").to_string()))
    }
}

/// 关闭并清理池中全部常驻 Worker 与临时插件目录（进程退出及 `tools::kill_all` 时调用）。
pub fn shutdown_all() {
    let mut pool = POOL.lock().unwrap();
    // drain 时逐个 drop(Worker) -> Proc::drop -> kill_tree
    pool.clear();
    if let Some(dir) = PLUGIN_DIR.lock().unwrap().take() {
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pool_key_isolates_proxy_settings() {
        let mut tb1 = Toolbox::default();
        tb1.proxy_mode = "none".into();
        let mut tb2 = Toolbox::default();
        tb2.proxy_mode = "manual".into();
        tb2.proxy_url = "http://127.0.0.1:7890".into();
        let mut tb3 = tb1.clone();
        tb3.block_internal = true;
        let exe = PathBuf::from("/usr/local/bin/yt-dlp");
        assert_ne!(PoolKey::of(&tb1, exe.clone()), PoolKey::of(&tb2, exe.clone()));
        assert_ne!(PoolKey::of(&tb1, exe.clone()), PoolKey::of(&tb3, exe));
        // block_internal + 不支持 gate 的代理协议（https://）时 ytdlp_base_args 应保留 --proxy，与 prepare() 一致
        let mut tb_https = Toolbox::default();
        tb_https.proxy_mode = "manual".into();
        tb_https.proxy_url = "https://proxy.example:8443".into();
        tb_https.block_internal = true;
        let args = tb_https.ytdlp_base_args();
        assert!(args.windows(2).any(|w| w[0] == "--proxy" && w[1] == "https://proxy.example:8443"), "{args:?}");
    }

    #[test]
    fn cooldown_expires_instead_of_permanent_ban() {
        let p = PathBuf::from(format!("/nonexistent/yt-dlp-cooldown-{}", std::process::id()));
        mark_cooldown(&p, Duration::from_millis(20));
        assert!(in_cooldown(&p));
        std::thread::sleep(Duration::from_millis(35));
        assert!(!in_cooldown(&p));
    }

    #[cfg(unix)]
    #[test]
    fn plugin_dir_is_private_0700_and_script_0600() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let mut tb = Toolbox::default();
        tb.data_dir = Some(tmp.path().to_path_buf());
        // 清理全局槽位，验证在本测试私有 data_dir 下建出随机 0700 目录
        shutdown_all();
        let dir = ensure_plugin_dir(&tb).expect("create plugin dir");
        assert!(dir.starts_with(tmp.path().join("work")));
        let dmode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(dmode, 0o700, "plugin dir mode should be 0700, got {:o}", dmode);
        let script = dir.join("captae/yt_dlp_plugins/extractor/captae_worker.py");
        let smode = std::fs::metadata(&script).unwrap().permissions().mode() & 0o777;
        assert_eq!(smode, 0o600, "worker script mode should be 0600, got {:o}", smode);
        shutdown_all();
        assert!(!dir.exists());
    }
}
