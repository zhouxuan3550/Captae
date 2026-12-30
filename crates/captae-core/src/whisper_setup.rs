//! 一键安装语音识别：
//! - 优先走原生 `whisper-cli`（whisper.cpp，macOS 默认启用 Metal GPU + Flash Attention 加速），
//!   直接通过 Rust HTTP 流式下载 GGML 模型到 `<数据目录>/models/whisper-cpp`，无需 Python / venv / pip。
//! - 机器上没有 `whisper-cli`（或手动指定了外部 Python）时，自动回退到独立 Python 虚拟环境里的 faster-whisper，
//!   不动系统 Python，卸载 Captae 时一起删掉。

use crate::queue::Core;
use crate::tools::Tool;
use crate::tr;
use anyhow::{anyhow, bail, Context, Result};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

/// whisper.cpp 官方 GGML 模型仓库前缀（可通过 `CAPTAE_WHISPER_MODEL_BASE` 替换 HTTPS 镜像）
const GGML_MODEL_BASE: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main";

/// 官方 whisper.cpp GGML 模型白名单与固定字节数、SHA-256（来自 ggerganov/whisper.cpp LFS OID）
#[derive(Debug, Clone, Copy)]
struct GgmlSpec {
    name: &'static str,
    size: u64,
    sha256: &'static str,
}

const GGML_SPECS: &[GgmlSpec] = &[
    GgmlSpec { name: "tiny", size: 77_691_713, sha256: "be07e048e1e599ad46341c8d2a135645097a538221678b7acdd1b1919c6e1b21" },
    GgmlSpec { name: "tiny.en", size: 77_704_715, sha256: "921e4cf8686fdd993dcd081a5da5b6c365bfde1162e72b08d75ac75289920b1f" },
    GgmlSpec { name: "tiny-q5_1", size: 32_152_673, sha256: "818710568da3ca15689e31a743197b520007872ff9576237bda97bd1b469c3d7" },
    GgmlSpec { name: "tiny-q8_0", size: 43_537_433, sha256: "c2085835d3f50733e2ff6e4b41ae8a2b8d8110461e18821b09a15c40c42d1cca" },
    GgmlSpec { name: "base", size: 147_951_465, sha256: "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe" },
    GgmlSpec { name: "base.en", size: 147_964_211, sha256: "a03779c86df3323075f5e796cb2ce5029f00ec8869eee3fdfb897afe36c6d002" },
    GgmlSpec { name: "base-q5_1", size: 59_707_625, sha256: "422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898" },
    GgmlSpec { name: "base-q8_0", size: 81_768_585, sha256: "c577b9a86e7e048a0b7eada054f4dd79a56bbfa911fbdacf900ac5b567cbb7d9" },
    GgmlSpec { name: "small", size: 487_601_967, sha256: "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b" },
    GgmlSpec { name: "small.en", size: 487_614_201, sha256: "c6138d6d58ecc8322097e0f987c32f1be8bb0a18532a3f88f734d1bbf9c41e5d" },
    GgmlSpec { name: "small-q5_1", size: 190_085_487, sha256: "ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb" },
    GgmlSpec { name: "small-q8_0", size: 264_464_607, sha256: "49c8fb02b65e6049d5fa6c04f81f53b867b5ec9540406812c643f177317f779f" },
    GgmlSpec { name: "medium", size: 1_533_763_059, sha256: "6c14d5adee5f86394037b4e4e8b59f1673b6cee10e3cf0b11bbdbee79c156208" },
    GgmlSpec { name: "medium.en", size: 1_533_774_781, sha256: "cc37e93478338ec7700281a7ac30a10128929eb8f427dda2e865faa8f6da4356" },
    GgmlSpec { name: "medium-q5_0", size: 539_212_467, sha256: "19fea4b380c3a618ec4723c3eef2eb785ffba0d0538cf43f8f235e7b3b34220f" },
    GgmlSpec { name: "medium-q8_0", size: 823_369_779, sha256: "42a1ffcbe4167d224232443396968db4d02d4e8e87e213d3ee2e03095dea6502" },
    GgmlSpec { name: "large-v1", size: 3_094_623_691, sha256: "7d99f41a10525d0206bddadd86760181fa920438b6b33237e3118ff6c83bb53d" },
    GgmlSpec { name: "large-v2", size: 3_094_623_691, sha256: "9a423fe4d40c82774b6af34115b8b935f34152246eb19e80e376071d3f999487" },
    GgmlSpec { name: "large-v2-q5_0", size: 1_080_732_091, sha256: "3a214837221e4530dbc1fe8d734f302af393eb30bd0ed046042ebf4baf70f6f2" },
    GgmlSpec { name: "large-v2-q8_0", size: 1_656_129_691, sha256: "fef54e6d898246a65c8285bfa83bd1807e27fadf54d5d4e81754c47634737e8c" },
    GgmlSpec { name: "large-v3", size: 3_095_033_483, sha256: "64d182b440b98d5203c4f9bd541544d84c605196c4f7b845dfa11fb23594d1e2" },
    GgmlSpec { name: "large-v3-q5_0", size: 1_081_140_203, sha256: "d75795ecff3f83b5faa89d1900604ad8c780abd5739fae406de19f23ecd98ad1" },
    GgmlSpec { name: "large-v3-turbo", size: 1_624_555_275, sha256: "1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69" },
    GgmlSpec { name: "large-v3-turbo-q5_0", size: 574_041_195, sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2" },
    GgmlSpec { name: "large-v3-turbo-q8_0", size: 874_188_075, sha256: "317eb69c11673c9de1e1f0d459b253999804ec71ac4c23c17ecf5fbe24e259a1" },
];

fn ggml_spec(model: &str) -> Result<&'static GgmlSpec> {
    let m = model.trim();
    GGML_SPECS
        .iter()
        .find(|s| s.name == m)
        .ok_or_else(|| anyhow!(tr!("下载识别模型失败：{error}", error = format!("invalid model name: {model}"))))
}

/// 校验模型名必须在官方白名单中，同时阻断路径穿越与 faster-whisper 任意 HF 仓库注入
pub(crate) fn valid_model_name(model: &str) -> Result<&'static str> {
    Ok(ggml_spec(model)?.name)
}

fn validate_model_base(base: &str) -> Result<&str> {
    let b = base.trim().trim_end_matches('/');
    if b.starts_with("https://") {
        return Ok(b);
    }
    #[cfg(any(debug_assertions, test))]
    if b.starts_with("http://127.0.0.1:") || b.starts_with("http://localhost:") || b == "http://127.0.0.1" || b == "http://localhost" {
        return Ok(b);
    }
    bail!(tr!("下载识别模型失败：{error}", error = format!("model base must use https://: {b}")));
}

/// GGML 模型的下载地址（支持 `CAPTAE_WHISPER_MODEL_BASE` 覆盖；发行版强制 HTTPS）
pub fn ggml_model_url(model: &str) -> Result<String> {
    let m = valid_model_name(model)?;
    let base = match std::env::var("CAPTAE_WHISPER_MODEL_BASE")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
    {
        Some(custom) => validate_model_base(&custom)?.to_string(),
        None => GGML_MODEL_BASE.to_string(),
    };
    Ok(format!("{base}/ggml-{m}.bin"))
}

/// faster-whisper 连同依赖的下载量（实测约 56 MB），pip 事先不告诉总量，用它当分母。
pub(crate) const PIP_EST: f64 = 60e6;

/// 各模型的大致体积，脚本报出真实总量之前先用它。
pub(crate) fn model_est(model: &str) -> f64 {
    match model {
        "tiny" => 78e6,
        "base" => 145e6,
        "small" => 484e6,
        "medium" => 1.53e9,
        _ => 3.1e9,
    }
}

pub(crate) fn mb(b: f64) -> String {
    let m = b / 1e6;
    if m >= 1000.0 {
        // 小数点跟着界面语言（德文、法文、西班牙文用逗号）
        format!("{} GB", crate::i18n::decimal(m / 1000.0, 1))
    } else {
        format!("{m:.0} MB")
    }
}

/// 下载速度 → 剩余秒数。速度取最近 10 秒的平均（比逐次加权稳，汇报间隔不规则也不会乱跳）；
/// 样本不到 3 秒时先不给。
pub(crate) struct Eta {
    samples: std::collections::VecDeque<(std::time::Instant, f64)>,
}

impl Eta {
    const WINDOW: f64 = 10.0;
    pub(crate) fn new() -> Self {
        Eta { samples: Default::default() }
    }
    pub(crate) fn push(&mut self, done: f64, total: f64) -> Option<u64> {
        let now = std::time::Instant::now();
        self.samples.push_back((now, done));
        while self.samples.len() > 2 && now.duration_since(self.samples[1].0).as_secs_f64() >= Self::WINDOW {
            self.samples.pop_front();
        }
        let (t0, d0) = *self.samples.front()?;
        let dt = now.duration_since(t0).as_secs_f64();
        let speed = (done - d0) / dt.max(1e-3);
        if dt < 3.0 || speed < 20e3 {
            return None;
        }
        Some(((total - done).max(0.0) / speed).ceil() as u64)
    }
}

/// Windows 上 onnxruntime 等组件要的微软 Visual C++ 运行库（x64）
pub const VC_REDIST_URL: &str = "https://aka.ms/vs/17/release/vc_redist.x64.exe";

/// 语音识别的 Python 进程失败了（装完试运行、转文字）：给人看的一句话。
/// Windows 上缺 VC++ 运行库时 import onnxruntime 报 `DLL load failed`，给出装运行库的下一步；其余带上 stderr 最后一行，没有就带退出码
pub fn whisper_failure(code: Option<i32>, stderr: &str) -> String {
    if cfg!(windows) && stderr.contains("DLL load failed") {
        return tr!("语音识别组件起不来：这台电脑缺少微软的 Visual C++ 运行库。装上以后重新打开 Captae 再试：{url}", url = VC_REDIST_URL);
    }
    let last = stderr
        .lines()
        .rev()
        .map(str::trim)
        // huggingface_hub 没设令牌时的提醒、numpy 的 RuntimeWarning 这类不是原因
        .find(|l| !l.is_empty() && !l.starts_with("Warning:") && !l.contains("Warning:") && !l.starts_with("warnings.warn"))
        .unwrap_or("");
    match (last.is_empty(), code) {
        (false, _) => tr!("语音识别没有完成：{reason}", reason = last),
        (true, Some(c)) => tr!("语音识别没有完成（退出码 {code}）", code = c),
        (true, None) => tr!("语音识别没有完成"),
    }
}

/// 系统里能用来建虚拟环境的 Python 3：按顺序试，跑得起来、是 3.x、带 venv 的第一个。
/// Windows 先试 py（python.org 装的启动器），再试 python、python3：没装 Python 时 `python.exe`、`python3.exe` 是微软商店的占位程序
/// （%LOCALAPPDATA%\Microsoft\WindowsApps 里，运行只会提示去商店装），跑一下才分得出来
///
/// 先找语音识别组件（faster-whisper 依赖的 av、ctranslate2、onnxruntime）一定有现成 wheel 的几个版本（`PREFERRED`），
/// 电脑上装了好几个 Python 时不挑最新的：2026-11-25 Devin 的 Windows 上 `py` 默认是 3.15，这几个包还没有 3.15 的 wheel，装不上。
/// 这几个版本都没有，再用默认的那个。返回 (程序, 启动参数)：Windows 的 py 启动器要带 `-3.12` 这样的参数选版本
pub(crate) async fn system_python() -> Option<(PathBuf, Vec<String>)> {
    let mut tries: Vec<(&str, Vec<String>)> = vec![];
    if cfg!(windows) {
        tries.extend(PREFERRED.iter().map(|v| ("py", vec![format!("-{v}")])));
        tries.extend([("py", vec![]), ("python", vec![]), ("python3", vec![])]);
    } else {
        // python3.12 这类带版本号的程序名（deadsnakes、Fedora 的并装版本）
        let named: Vec<String> = PREFERRED.iter().map(|v| format!("python{v}")).collect();
        for n in &named {
            if let Some(p) = crate::tools::which(n) {
                if python_ok(&p, &[]).await {
                    return Some((p, vec![]));
                }
            }
        }
        tries.extend([("python3", vec![]), ("python", vec![])]);
    }
    for (n, args) in tries {
        let Some(p) = crate::tools::which(n) else { continue };
        if python_ok(&p, &args).await {
            return Some((p, args));
        }
    }
    None
}

/// 语音识别组件一定有现成 wheel 的 Python 版本，按先后挑（「更准的对时间」也只认这几个，music/align.rs）
pub(crate) const PREFERRED: &[&str] = &["3.12", "3.13", "3.11", "3.10"];

/// faster-whisper 最低要的 Python 版本。更老的不拿来建环境（issue #23：老 Python 带的 pip 连 `--progress-bar` 都不认，
/// 就算装上 pip 也找不到组件），只在 [`old_python`] 里报出来
const MIN_PYTHON: (u32, u32) = (3, 9);

/// 这个 Python 跑得起来、带 venv 时回它的版本 (主, 次)
async fn python_info(p: &std::path::Path, args: &[String]) -> Option<(u32, u32)> {
    let mut c = tokio::process::Command::new(p);
    c.args(args).args(["-c", "import sys, venv; print('%d.%d' % sys.version_info[:2])"]).kill_on_drop(true);
    crate::tools::no_window(&mut c);
    let r = crate::tools::run_full(c, std::time::Duration::from_secs(30)).await.ok().filter(|r| r.ok)?;
    parse_major_minor(String::from_utf8_lossy(&r.stdout).trim())
}

/// 「3.12」→ (3, 12)
fn parse_major_minor(s: &str) -> Option<(u32, u32)> {
    let (a, b) = s.split_once('.')?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

/// 跑得起来、带 venv、是 3.9 以上
async fn python_ok(p: &std::path::Path, args: &[String]) -> bool {
    python_info(p, args).await.is_some_and(|v| v.0 == 3 && v >= MIN_PYTHON)
}

/// 找不到能用的 Python 时，看看是不是只有太老的 Python 3：有就回它的版本（「3.6」），用来说清楚要装新的
pub(crate) async fn old_python() -> Option<String> {
    let names: &[(&str, &[&str])] = if cfg!(windows) { &[("py", &[]), ("python", &[]), ("python3", &[])] } else { &[("python3", &[]), ("python", &[])] };
    for (n, args) in names {
        let Some(p) = crate::tools::which(n) else { continue };
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        if let Some(v) = python_info(&p, &args).await.filter(|v| v.0 == 3 && *v < MIN_PYTHON) {
            return Some(format!("{}.{}", v.0, v.1));
        }
    }
    None
}

/// 没有能用的 Python 时怎么说：有太老的就说要装新的，什么都没有就说怎么装
pub(crate) async fn missing_python_hint() -> String {
    match old_python().await {
        Some(v) => tr!("这台电脑上的 Python {version} 太旧了，语音识别要 Python 3.9 或更新的版本。请装 Python 3.12（python.org），装好后再试", version = v),
        None => no_python_hint(),
    }
}

/// 试一下语音识别的几个组件起不起得来：起得来（或者试不出结果）回 None，起不来回 (退出码, stderr)
pub async fn import_check(py: &std::path::Path) -> Option<(Option<i32>, String)> {
    let mut t = tokio::process::Command::new(py);
    t.args(["-c", "import ctranslate2, onnxruntime, av, faster_whisper"]).kill_on_drop(true);
    crate::tools::no_window(&mut t);
    crate::tools::python_utf8(&mut t);
    match crate::tools::run_full(t, std::time::Duration::from_secs(180)).await {
        Ok(r) if r.ok => None,
        Ok(r) => Some((r.code, r.stderr)),
        Err(f) => {
            tracing::warn!("试运行语音识别组件没有结果：{}", f.raw);
            None
        }
    }
}

/// 这个 Python 能不能跑 pip
pub(crate) async fn has_pip(py: &std::path::Path) -> bool {
    let mut c = tokio::process::Command::new(py);
    c.args(["-m", "pip", "--version"]).kill_on_drop(true);
    crate::tools::no_window(&mut c);
    matches!(crate::tools::run_full(c, std::time::Duration::from_secs(60)).await, Ok(r) if r.ok)
}

/// 先把虚拟环境里的 pip 升到新版，返回 `--progress-bar` 用的值：pip 24.1 起有 raw（能按字节报进度），10 到 24.0 用 off；
/// 更老的 pip 根本没有这个参数（issue #23：很老的 Python 带的 pip 9，升级 pip 又没成时报「no such option: --progress-bar」），回 None 不带
pub(crate) async fn pip_progress_arg(py: &std::path::Path) -> Option<&'static str> {
    let mut c = tokio::process::Command::new(py);
    c.args(["-m", "pip", "install", "--disable-pip-version-check", "--quiet", "--upgrade", "pip"]).kill_on_drop(true).stdin(std::process::Stdio::null());
    crate::tools::no_window(&mut c);
    crate::tools::python_utf8(&mut c);
    match crate::tools::run_full(c, std::time::Duration::from_secs(300)).await {
        Ok(r) if r.ok => {}
        Ok(r) => tracing::warn!("升级 pip 失败：{}", r.stderr.trim()),
        Err(f) => tracing::warn!("升级 pip 失败：{}", f.raw),
    }
    let mut c = tokio::process::Command::new(py);
    c.args(["-m", "pip", "--version"]).kill_on_drop(true);
    crate::tools::no_window(&mut c);
    crate::tools::python_utf8(&mut c);
    let ver = crate::tools::run_full(c, std::time::Duration::from_secs(60)).await.ok().filter(|r| r.ok).map(|r| String::from_utf8_lossy(&r.stdout).to_string()).unwrap_or_default();
    tracing::info!("pip 版本：{}", ver.trim());
    progress_for(&ver)
}

/// `pip 24.1.2 from …` → `--progress-bar` 的值：24.1 及以上 raw，10 及以上 off，更老的、读不出版本的不带
fn progress_for(version_line: &str) -> Option<&'static str> {
    let v = version_line.split_whitespace().nth(1).unwrap_or("");
    let mut it = v.split('.').map(|x| x.parse::<u32>().unwrap_or(0));
    let (a, b) = (it.next().unwrap_or(0), it.next().unwrap_or(0));
    if (a, b) >= (24, 1) {
        Some("raw")
    } else if a >= 10 {
        Some("off")
    } else {
        None
    }
}

/// 这个 python 的版本（「3.14」），读不到是 None
pub(crate) async fn python_version(py: &std::path::Path) -> Option<String> {
    python_version_with(py, &[]).await
}

/// `make_venv` 会拿来建环境的那个系统 Python 是哪个版本；没有 Python 3、读不到是 None
pub(crate) async fn system_python_version() -> Option<String> {
    let (p, args) = system_python().await?;
    python_version_with(&p, &args).await
}

/// 同 `python_version`，带启动参数（Windows 的 py 启动器要 `-3.12` 这样的参数选版本）
async fn python_version_with(py: &std::path::Path, args: &[String]) -> Option<String> {
    let mut c = tokio::process::Command::new(py);
    c.args(args).args(["-c", "import sys; print('%d.%d' % sys.version_info[:2])"]).kill_on_drop(true);
    crate::tools::no_window(&mut c);
    let r = crate::tools::run_full(c, std::time::Duration::from_secs(30)).await.ok()?;
    r.ok.then(|| String::from_utf8_lossy(&r.stdout).trim().to_string())
}

/// 没有 Python 3 时怎么装（按系统说）
pub(crate) fn no_python_hint() -> String {
    if cfg!(target_os = "macos") {
        tr!("这台电脑上没有 Python 3。macOS 可以在终端运行 xcode-select --install，或者用 Homebrew 安装 python")
    } else if cfg!(windows) {
        tr!("这台电脑上没有 Python 3。可以从 python.org 下载安装（安装时勾选「Add python.exe to PATH」），装好后再试")
    } else {
        tr!("这台电脑上没有 Python 3。请用系统的软件包管理器安装 python3 和 python3-venv（Ubuntu、Debian：sudo apt install python3 python3-venv）")
    }
}

/// 用系统里的 Python 3 在 `venv` 建一个虚拟环境（语音识别、「更准的对时间」各一个）。建失败时删掉建了一半的环境。`what` 只用来写日志
pub(crate) async fn make_venv(venv: &std::path::Path, what: &str) -> Result<()> {
    // 找一个系统里的 python3 来建环境（设置里的 python_path 可能已经指向旧的虚拟环境）
    let Some((base, base_args)) = system_python().await else { bail!(missing_python_hint().await) };
    tracing::info!("用 {} {} 建{what}的 Python 环境", base.display(), base_args.join(" "));
    // tools::spawn：安装被取消时 Python 连同它起的进程一起结束
    let make = |exe: PathBuf| {
        let venv = venv.to_path_buf();
        let base_args = base_args.clone();
        async move {
            let mut c = tokio::process::Command::new(&exe);
            c.args(&base_args).arg("-m").arg("venv").arg(&venv).kill_on_drop(true).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
            crate::tools::no_window(&mut c);
            crate::tools::python_utf8(&mut c);
            crate::tools::spawn(&mut c).context(tr!("启动 Python 失败"))?.output().await.context(tr!("启动 Python 失败"))
        }
    };
    let mut out = make(base.clone()).await?;
    // 找到的是个链接、用它建失败了：换成它指向的真程序再试一次。uv 装的 Python 在 ~/.local/bin 放的 python3.12 是链接，
    // 用链接建出来的环境找不到标准库，ensurepip 报错（2026-11-30 维护者的 Mac 上实测）。不一律换成真路径：
    // Homebrew 的真路径在 Cellar/<版本号> 下，brew upgrade 以后就没了，环境会坏
    if !out.status.success() {
        if let Ok(real) = std::fs::canonicalize(&base) {
            if real != base {
                tracing::warn!("用 {} 建环境失败（{}），换成它指向的 {} 再试", base.display(), String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or(""), real.display());
                let _ = tokio::fs::remove_dir_all(venv).await;
                out = make(real).await?;
            }
        }
    }
    if !out.status.success() {
        // 建了一半的环境删掉：留着的话下次点安装会当成建好了（2026-11-30 Devin 的 Ubuntu 上实测：没装 python3-venv 时 venv 建失败、目录还在）
        let _ = tokio::fs::remove_dir_all(venv).await;
        // stdout、stderr 一起看：Debian、Ubuntu 的「ensurepip 不可用，请装 python3-venv」打在 stdout 上（2026-11-30 Docker 的 Ubuntu 22.04 实测），
        // 原来只看 stderr，第一次点安装只说「建 Python 环境失败：」后面是空的
        let err = format!("{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        tracing::warn!("建{what}的 Python 环境失败：{}", err.trim());
        // Debian、Ubuntu 的 python3 不带 venv（要另装 python3-venv），报的是 ensurepip 不可用
        if cfg!(target_os = "linux") && (err.contains("ensurepip") || err.contains("python3-venv")) {
            bail!(tr!("建 Python 环境失败：系统的 Python 没有 venv 组件，请先安装 python3-venv（Ubuntu、Debian：sudo apt install python3-venv）"));
        }
        bail!(tr!("建 Python 环境失败：{error}", error = err.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("")));
    }
    Ok(())
}

/// 环境里没有 pip：Debian、Ubuntu 没装 python3-venv 时 `python3 -m venv` 照样建出环境、退出码也是成功，只是没有 pip
/// （2026-11-30 Devin 的 Ubuntu 22.04 上实测，报「No module named pip」）；上次建坏的也一直留着，装好 python3-venv 以后还在用它。
/// 删掉，说清楚，下次点安装重建
pub(crate) async fn ensure_pip(venv: &std::path::Path, py: &std::path::Path, what: &str) -> Result<()> {
    if has_pip(py).await {
        return Ok(());
    }
    tracing::warn!("{what}的 Python 环境里没有 pip，删掉重建：{}", venv.display());
    let _ = tokio::fs::remove_dir_all(venv).await;
    if cfg!(target_os = "linux") {
        bail!(tr!("建 Python 环境失败：系统的 Python 没有 venv 组件，请先安装 python3-venv（Ubuntu、Debian：sudo apt install python3-venv）"));
    }
    bail!(tr!("建 Python 环境失败：环境里没有 pip。再点一次安装会重新建"));
}

/// [`pip_install`] 没装成
#[derive(Debug)]
pub(crate) enum PipError {
    /// 这个 Python 版本没有现成的 wheel（版本号，如「3.14」）
    NoWheel(String),
    /// 别的原因：pip 报错的那一行
    Other(String),
}

/// `python -m pip install <args>`，按字节报进度：`on(已下载的字节, 是不是已经下完、在安装)`。回下载了多少字节。
/// pip 的 raw 进度是「Progress 已下 of 本文件大小」，一个文件一个文件报；`progress` 是 [`pip_progress_arg`] 给的
pub(crate) async fn pip_install(py: &std::path::Path, progress: Option<&str>, args: &[&str], mut on: impl FnMut(f64, bool)) -> Result<f64, PipError> {
    let mut c = tokio::process::Command::new(py);
    c.args(["-m", "pip", "install", "--disable-pip-version-check"]);
    if let Some(p) = progress {
        c.args(["--progress-bar", p]);
    }
    c.args(args);
    c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
    crate::tools::no_window(&mut c);
    crate::tools::python_utf8(&mut c);
    let mut child = crate::tools::spawn(&mut c).map_err(|e| PipError::Other(format!("{}: {e}", tr!("启动 pip 失败"))))?;
    let err = child.stderr.take().unwrap();
    let err_task = tokio::spawn(async move {
        let mut s = String::new();
        let mut r = BufReader::new(err).lines();
        while let Ok(Some(l)) = r.next_line().await {
            s.push_str(&l);
            s.push('\n');
        }
        s
    });
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let (mut finished, mut cur) = (0.0_f64, (0.0_f64, 0.0_f64));
    while let Ok(Some(l)) = lines.next_line().await {
        if let Some((x, y)) = parse_pip_progress(&l) {
            if cur.1 > 0.0 && (y != cur.1 || x < cur.0) {
                finished += cur.1;
            }
            cur = (x, y);
            on(finished + x, false);
        } else if !l.trim().is_empty() {
            // 不是进度的行记进日志（卡住、失败时看得出卡在哪一步）
            tracing::info!("pip：{}", l.trim());
        }
        if l.starts_with("Installing collected packages") {
            on(finished + cur.1, true);
        }
    }
    let st = child.wait().await.map_err(|e| PipError::Other(e.to_string()))?;
    let stderr = err_task.await.unwrap_or_default();
    if !st.success() {
        tracing::warn!("pip 失败：{}", stderr.trim());
        if stderr.contains("No matching distribution") || stderr.contains("Could not find a version") || stderr.contains("ResolutionImpossible") {
            return Err(PipError::NoWheel(python_version(py).await.unwrap_or_default()));
        }
        // pip 的报错大多以 ERROR 开头；参数不认这类是 optparse 打印的一行，没有 ERROR，退回最后一行非空的
        let last = stderr
            .lines()
            .rev()
            .find(|l| l.contains("ERROR"))
            .or_else(|| stderr.lines().rev().find(|l| !l.trim().is_empty()))
            .map(|l| l.trim().to_string())
            .unwrap_or_else(|| tr!("安装失败"));
        return Err(PipError::Other(last));
    }
    Ok(finished + cur.1)
}

impl Core {
    pub fn whisper_venv(&self) -> PathBuf {
        self.paths.data.join("venv")
    }

    /// whisper.cpp GGML 模型目录：`<数据目录>/models/whisper-cpp`
    pub fn ggml_models_dir(&self) -> PathBuf {
        self.paths.data.join("models").join("whisper-cpp")
    }

    /// 指定模型对应的 GGML 文件路径（`ggml-{model}.bin`）
    pub fn ggml_model_path(&self, model: &str) -> PathBuf {
        let name = valid_model_name(model).unwrap_or("small");
        self.ggml_models_dir().join(format!("ggml-{name}.bin"))
    }

    /// 当前是否走 whisper.cpp 加速路径：
    /// - 未设置 `CAPTAE_FORCE_FASTER_WHISPER=1`
    /// - 能找到 `whisper-cli`（sidecar / Homebrew / PATH）
    /// - 设置里没有显式指向外部 Python（Captae 自己建好并写进设置的 `<data>/venv` 会自动升级到 whisper.cpp；
    ///   若 `<data>/venv` 目录存在但尚未写进设置，说明正处于旧 venv 修复/测试场景，不拦截）
    pub fn use_whisper_cpp(&self) -> bool {
        if crate::tools::whisper_cpp_disabled() {
            return false;
        }
        if self.toolbox().path(Tool::WhisperCli).is_err() {
            return false;
        }
        let py = self.settings().python_path;
        let py = py.trim();
        if py.is_empty() && self.whisper_venv().exists() {
            return false;
        }
        if !py.is_empty() && !Path::new(py).starts_with(self.whisper_venv()) {
            return false;
        }
        true
    }

    /// 当前所选语音识别引擎是否已就绪（whisper.cpp 检查 `whisper-cli`，faster-whisper 检查 Python 模块）
    pub async fn whisper_engine_ready(&self) -> bool {
        let tb = self.toolbox();
        if self.use_whisper_cpp() {
            return tb.whisper_cli_version().await.is_some();
        }
        // 已存在未完成初始化的 `<data>/venv`（未写入 pythonPath）时视为未就绪，交由 `install_whisper` 检查与重建
        if self.settings().python_path.trim().is_empty() && self.whisper_venv().exists() {
            return false;
        }
        match tb.command(Tool::Python) {
            Ok(mut c) => crate::tools::output(c.args(["-c", "import faster_whisper"])).await.map(|o| o.status.success()).unwrap_or(false),
            Err(_) => false,
        }
    }

    fn venv_python(&self) -> PathBuf {
        let v = self.whisper_venv();
        if cfg!(windows) {
            v.join("Scripts").join("python.exe")
        } else {
            v.join("bin").join("python3")
        }
    }

    /// 装好后返回引擎可执行文件路径（whisper.cpp 返回 `whisper-cli`，faster-whisper 返回虚拟环境 python）。
    /// `on(进度 0–1, 现在在做什么, 估计还要几秒)`
    pub async fn install_whisper(&self, model: &str, on: impl Fn(f64, String, Option<u64>)) -> Result<PathBuf> {
        if self.use_whisper_cpp() && !self.whisper_venv().exists() {
            let cli = self.toolbox().path(Tool::WhisperCli)?;
            self.fetch_whisper_model(model, &on).await?;
            on(1.0, tr!("语音转文字可以用了"), Some(0));
            return Ok(cli);
        }
        let py = self.venv_python();
        let mut total = PIP_EST + model_est(model);
        let mut eta = Eta::new();

        // ---- 1. Python 环境 ----
        if !py.exists() {
            on(0.0, tr!("准备 Python 环境（1/2）"), None);
            make_venv(&self.whisper_venv(), "语音识别").await?;
        }
        ensure_pip(&self.whisper_venv(), &py, "语音识别").await?;

        // ---- 2. 组件：pip 的 raw 进度是「Progress 已下 of 本文件大小」，一个文件一个文件报 ----
        on(0.0, tr!("下载组件（1/2）"), None);
        // raw 进度是 pip 24.1 才有的。Ubuntu 22.04 的 python3-venv 建出来的环境里是 pip 22.0.2，不认 raw，一上来就报错退出
        // （2026-11-24 Devin 的 Ubuntu 上实测）。先把环境里的 pip 升到新版；升不了（离线、镜像没有）就按版本退回不报进度
        let progress = pip_progress_arg(&py).await;
        // av<19：faster-whisper 1.2.1 传给 av.open 的 metadata_errors 在 PyAV 19 里删了，转文字会报 TypeError（识别脚本里另有兜底）。
        // --only-binary：只装现成的 wheel。系统的 Python 太新、某个依赖（ctranslate2、av……）还没有这个版本的 wheel 时，
        // pip 默认会下源码自己编（要编译器、要很久，进度一直停在 0%，2026-11-24 Devin 的 Windows 上碰到），这样会马上报「没有对应的版本」。
        // zhconv（GPLv2+，纯 Python，0.2 MB）：加入 Apple Music 在本机对歌词时间时把识别出的繁体转成简体再和歌词比（music/align.rs）
        let pip = pip_install(&py, progress, &["--only-binary", ":all:", "--upgrade", "faster-whisper", "av<19", "zhconv"], |got, installing| {
            total = total.max(got + model_est(model));
            if installing {
                on((got / total).min(0.99), tr!("安装组件（1/2）"), None);
            } else {
                // 剩余时间只估这一步：pip 镜像和模型服务器速度差很多，拿这一步的速度去猜模型要多久会差出好几倍
                let left = eta.push(got, PIP_EST.max(got * 1.02));
                on((got / total).min(0.99), tr!("下载组件（1/2）· {done} / 约 {total}", done = mb(got), total = mb(PIP_EST.max(got))), left);
            }
        })
        .await;
        let pip_bytes = match pip {
            Ok(b) => b,
            Err(PipError::NoWheel(ver)) => {
                // 这个环境的 Python 用不了：删掉，装好合适的 Python 以后再点安装会用它重建（不然一直用这个装不上的环境）
                let _ = tokio::fs::remove_dir_all(self.whisper_venv()).await;
                bail!(tr!("没有装好语音识别组件：这台电脑上的 Python {version} 还没有现成的语音识别组件。请装 Python 3.12（python.org），装好后再试", version = ver));
            }
            Err(PipError::Other(last)) => bail!(tr!("没有装好语音识别组件：{error}", error = last)),
        };
        // 装完先试一下几个组件起不起得来：Windows 上缺微软 VC++ 运行库时 onnxruntime（识别前找有声段落用的）加载不了，
        // 不在这里查出来的话会说「可以用了」，一转文字就失败（2026-11-30 Devin 的 Windows Server 2022 上实测）
        if let Some((code, stderr)) = import_check(&py).await {
            tracing::warn!("语音识别组件装好了但起不来（{code:?}）：{}", stderr.trim());
            bail!(whisper_failure(code, &stderr));
        }
        self.patch_settings(&serde_json::json!({"pythonPath": py.display().to_string(), "whisperModel": model}))?;

        // ---- 3. 模型 ----（中间安装组件那十几秒没有下载，重新开始测速）
        let mut eta = Eta::new();
        self.download_whisper_model(model, |done, model_total| {
            let all = pip_bytes + model_total;
            let left = eta.push(done, model_total);
            on(((pip_bytes + done) / all).min(0.99), tr!("下载模型（2/2）· {done} / {total}", done = mb(done), total = mb(model_total)), left);
        })
        .await?;
        on(1.0, tr!("语音转文字可以用了"), Some(0));
        Ok(py)
    }

    /// 已经下载好的模型：small、medium …
    /// 走 whisper.cpp 时扫描 `models/whisper-cpp/ggml-*.bin`；回退 faster-whisper 时扫描 huggingface 缓存的 `model.bin`。
    pub fn whisper_models(&self) -> Vec<String> {
        if self.use_whisper_cpp() {
            let dir = self.ggml_models_dir();
            let Ok(rd) = std::fs::read_dir(&dir) else { return vec![] };
            let mut out: Vec<String> = rd
                .flatten()
                .filter_map(|e| {
                    let meta = e.metadata().ok()?;
                    if !meta.is_file() || meta.len() == 0 {
                        return None;
                    }
                    let name = e.file_name().to_string_lossy().to_string();
                    let m = name.strip_prefix("ggml-")?.strip_suffix(".bin")?;
                    valid_model_name(m).ok().map(str::to_string)
                })
                .collect();
            out.sort();
            return out;
        }
        let dir = self.paths.data.join("models");
        let Ok(rd) = std::fs::read_dir(&dir) else { return vec![] };
        let mut out: Vec<String> = rd
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().to_string();
                let m = name.strip_prefix("models--Systran--faster-whisper-")?.to_string();
                let snaps = std::fs::read_dir(e.path().join("snapshots")).ok()?;
                snaps.flatten().any(|s| s.path().join("model.bin").exists()).then_some(m)
            })
            .collect();
        out.sort();
        out
    }

    pub fn whisper_model_ready(&self, model: &str) -> bool {
        self.whisper_models().iter().any(|m| m == model)
    }

    /// 只下载模型（组件已经装好、换了一个模型时用）。进度同安装。
    pub async fn fetch_whisper_model(&self, model: &str, on: impl Fn(f64, String, Option<u64>)) -> Result<()> {
        let mut eta = Eta::new();
        self.download_whisper_model(model, |done, total| {
            let left = eta.push(done, total);
            on((done / total).min(0.99), tr!("下载模型 · {done} / {total}", done = mb(done), total = mb(total)), left);
        })
        .await?;
        self.patch_settings(&serde_json::json!({"whisperModel": model}))?;
        on(1.0, tr!("识别模型下载好了"), Some(0));
        Ok(())
    }

    /// 纯 Rust 流式下载 whisper.cpp GGML 模型，写入 `.part` 后校验精确字节数与 SHA-256 再原子重命名，取消时自动清理半成品。
    pub async fn download_ggml_model(&self, model: &str, on: impl FnMut(f64, f64)) -> Result<PathBuf> {
        let spec = ggml_spec(model)?;
        let url = ggml_model_url(spec.name)?;
        self.download_ggml_model_verified(spec.name, &url, spec.size, spec.sha256, on).await
    }

    async fn download_ggml_model_verified(
        &self,
        model: &str,
        url: &str,
        expected_size: u64,
        expected_sha256: &str,
        mut on: impl FnMut(f64, f64),
    ) -> Result<PathBuf> {
        let dir = self.ggml_models_dir();
        tokio::fs::create_dir_all(&dir).await?;
        let dest = dir.join(format!("ggml-{model}.bin"));
        if tokio::fs::metadata(&dest).await.is_ok_and(|m| m.is_file() && m.len() == expected_size) {
            let sz = expected_size as f64;
            on(sz, sz.max(1.0));
            return Ok(dest);
        }
        let est = expected_size as f64;
        on(0.0, est);
        let resp = self.http().get(url).send().await.map_err(|e| {
            tracing::warn!("下载 GGML 模型连接失败（{url}）：{e}");
            anyhow!(tr!("下载识别模型时连不上网络（huggingface.co），可以稍后再试，或者第一次识别时会自动再下"))
        })?;
        if !resp.status().is_success() {
            bail!(tr!("下载识别模型失败：{error}", error = format!("HTTP {}", resp.status())));
        }
        let total_hdr = resp.content_length().map(|n| n as f64).filter(|t| *t > 0.0);
        let part = dir.join(format!("ggml-{model}.bin.part"));
        let _guard = crate::tasks::Scratch::new(&part);
        let mut file = tokio::io::BufWriter::with_capacity(256 * 1024, tokio::fs::File::create(&part).await?);
        let mut hasher = Sha256::new();
        let mut resp = resp;
        let mut done_bytes = 0u64;
        let mut last_report = std::time::Instant::now() - std::time::Duration::from_secs(1);
        while let Some(chunk) = resp.chunk().await.map_err(|e| {
            tracing::warn!("下载 GGML 模型中断（{url}）：{e}");
            anyhow!(tr!("下载识别模型时连不上网络（huggingface.co），可以稍后再试，或者第一次识别时会自动再下"))
        })? {
            done_bytes = done_bytes.saturating_add(chunk.len() as u64);
            if done_bytes > expected_size {
                bail!(tr!("下载识别模型失败：{error}", error = format!("size mismatch: > {expected_size}")));
            }
            hasher.update(&chunk);
            file.write_all(&chunk).await?;
            let done = done_bytes as f64;
            let total = total_hdr.unwrap_or(est).max(done);
            if last_report.elapsed() >= std::time::Duration::from_millis(80) {
                on(done, total);
                last_report = std::time::Instant::now();
            }
        }
        file.flush().await?;
        drop(file);
        if done_bytes != expected_size {
            bail!(tr!("下载识别模型失败：{error}", error = format!("size mismatch: got {done_bytes}, expected {expected_size}")));
        }
        let got_sha = hex::encode(hasher.finalize());
        if got_sha != expected_sha256 {
            bail!(tr!("下载识别模型失败：{error}", error = format!("sha256 mismatch: got {got_sha}")));
        }
        tokio::fs::rename(&part, &dest).await?;
        let final_total = expected_size as f64;
        on(final_total, final_total);
        tracing::info!("GGML 识别模型下载并校验完成：{} ({})", dest.display(), mb(final_total));
        Ok(dest)
    }

    /// 下载识别模型（whisper.cpp 走纯 Rust HTTP 下载 GGML，faster-whisper 走 Python 脚本）。
    /// `on(已下载字节, 总字节)`，总字节在拿到之前用估计值。
    pub async fn download_whisper_model(&self, model: &str, mut on: impl FnMut(f64, f64)) -> Result<()> {
        let model = valid_model_name(model)?;
        if self.use_whisper_cpp() {
            self.download_ggml_model(model, on).await?;
            return Ok(());
        }
        let script = self.paths.data.join("captae_whisper.py");
        if tokio::fs::read_to_string(&script).await.ok().as_deref() != Some(crate::subtitle::WHISPER_SCRIPT) {
            tokio::fs::write(&script, crate::subtitle::WHISPER_SCRIPT).await?;
        }
        let mut c = self.toolbox().command(crate::tools::Tool::Python)?;
        c.arg("-u").arg(&script).args(["--download", "--model", model, "--models-dir"]).arg(self.paths.data.join("models"));
        c.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
        let mut child = crate::tools::spawn(&mut c).context(tr!("启动 Python 失败"))?;
        let err = child.stderr.take().unwrap();
        let err_task = tokio::spawn(async move {
            let mut s = String::new();
            let mut r = BufReader::new(err).lines();
            while let Ok(Some(l)) = r.next_line().await {
                s.push_str(&l);
                s.push('\n');
            }
            s
        });
        let est = model_est(model);
        on(0.0, est);
        let mut failed: Option<String> = None;
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        while let Some(l) = lines.next_line().await? {
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&l) else { continue };
            match v["type"].as_str() {
                Some("download") => {
                    let done = v["done"].as_f64().unwrap_or(0.0);
                    // 刚开始可能只有几 KB 的配置文件在报进度，比模型估计小很多的不当作总量
                    let total = v["total"].as_f64().filter(|t| *t >= est * 0.5).unwrap_or(est).max(done);
                    on(done, total);
                }
                Some("error") => failed = Some(v["message"].as_str().unwrap_or("").to_string()),
                _ => {}
            }
        }
        let st = child.wait().await?;
        let stderr = err_task.await.unwrap_or_default();
        if st.success() && failed.is_none() {
            return Ok(());
        }
        let msg = failed.unwrap_or_else(|| stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string());
        let low = msg.to_ascii_lowercase();
        if ["connection", "max retries", "resolve", "timed out", "timeout", "network"].iter().any(|k| low.contains(k)) {
            bail!(tr!("下载识别模型时连不上网络（huggingface.co），可以稍后再试，或者第一次识别时会自动再下"));
        }
        bail!(tr!("下载识别模型失败：{error}", error = msg));
    }
}

/// "Progress 3145728 of 21545313" → (3145728, 21545313)
fn parse_pip_progress(l: &str) -> Option<(f64, f64)> {
    let rest = l.trim().strip_prefix("Progress ")?;
    let (a, b) = rest.split_once(" of ")?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn venv_without_pip_is_rebuilt() {
        // Ubuntu 没装 python3-venv 时建出来的环境没有 pip：装的时候说清楚、把环境删掉（下次重建），不报「No module named pip」、不一直用这个坏环境
        let Some(base) = crate::tools::which("python3") else { return eprintln!("skip: no python3") };
        let dir = tempfile::tempdir().unwrap();
        let paths = crate::config::Paths::portable(dir.path());
        paths.ensure().unwrap();
        std::fs::write(paths.settings(), br#"{"autoUpdate": false}"#).unwrap();
        let core = Core::open(crate::queue::Options { paths: paths.clone(), sidecar_dir: None, restore: false }).await.unwrap();
        let venv = core.whisper_venv();
        let ok = std::process::Command::new(&base).args(["-m", "venv", "--without-pip"]).arg(&venv).status().map(|s| s.success()).unwrap_or(false);
        if !ok {
            return eprintln!("skip: python3 -m venv not available");
        }
        assert!(core.venv_python().exists());
        let e = core.install_whisper("tiny", |_, _, _| {}).await.unwrap_err().to_string();
        assert!(e.contains(if cfg!(target_os = "linux") { "python3-venv" } else { "pip" }), "{e}");
        assert!(!venv.exists(), "没有 pip 的环境删掉了，下次重建");
    }

    #[tokio::test]
    async fn failed_venv_leaves_nothing_behind() {
        // 系统的 Python 没有 ensurepip（Ubuntu、Debian 没装 python3-venv）：点安装说清楚要装 python3-venv，连点几次都不留下建了一半的环境
        let Some(base) = crate::tools::which("python3") else { return eprintln!("skip: no python3") };
        let has_ensurepip = std::process::Command::new(&base).args(["-c", "import ensurepip"]).status().map(|s| s.success()).unwrap_or(true);
        if has_ensurepip || !cfg!(target_os = "linux") {
            return eprintln!("skip: 这台的 python3 有 ensurepip（在没装 python3-venv 的 Ubuntu 上跑，比如 Docker 的 captae-linux-build:22.04）");
        }
        let dir = tempfile::tempdir().unwrap();
        let paths = crate::config::Paths::portable(dir.path());
        paths.ensure().unwrap();
        std::fs::write(paths.settings(), br#"{"autoUpdate": false}"#).unwrap();
        let core = Core::open(crate::queue::Options { paths: paths.clone(), sidecar_dir: None, restore: false }).await.unwrap();
        for _ in 0..2 {
            let e = core.install_whisper("tiny", |_, _, _| {}).await.unwrap_err().to_string();
            assert!(e.contains("python3-venv"), "{e}");
            assert!(!core.whisper_venv().exists(), "建了一半的环境删掉了");
        }
    }

    #[test]
    fn whisper_failure_says_why() {
        // 最后一行是原因；huggingface_hub 的提醒、numpy 的 RuntimeWarning 跳过
        let err = "Traceback (most recent call last):\n  File \"x.py\", line 3\nRuntimeError: Library cublas64_12.dll is not found\nWarning: You are sending unauthenticated requests to the HF Hub.\n";
        assert!(whisper_failure(Some(1), err).ends_with("Library cublas64_12.dll is not found"), "{}", whisper_failure(Some(1), err));
        // 什么都没打印就崩了：带上退出码
        assert!(whisper_failure(Some(-1073741819), "").contains("-1073741819"));
        assert!(!whisper_failure(None, "  \n").is_empty());
        // 缺 VC++ 运行库：Windows 上给出装运行库的下一步，别的系统照常带原文
        let dll = "ImportError: DLL load failed while importing onnxruntime_pybind11_state: The specified module could not be found.";
        assert_eq!(whisper_failure(Some(1), dll).contains(VC_REDIST_URL), cfg!(windows));
    }

    use super::*;
    #[test]
    fn pip_raw_by_version() {
        assert_eq!(progress_for("pip 22.0.2 from /x/site-packages/pip (python 3.10)"), Some("off"));
        assert_eq!(progress_for("pip 24.0 from /x (python 3.12)"), Some("off"));
        assert_eq!(progress_for("pip 24.1 from /x (python 3.12)"), Some("raw"));
        assert_eq!(progress_for("pip 25.3 from /x (python 3.14)"), Some("raw"));
        // issue #23：pip 9（Python 3.6 以前带的）没有 --progress-bar，不带
        assert_eq!(progress_for("pip 9.0.1 from /x (python 3.6)"), None);
        assert_eq!(progress_for(""), None);
        assert_eq!(parse_major_minor("3.12"), Some((3, 12)));
        assert!(parse_major_minor("3.8").unwrap() < MIN_PYTHON && parse_major_minor("3.9").unwrap() >= MIN_PYTHON);
        assert_eq!(parse_major_minor("x"), None);
    }

    #[test]
    fn pip_progress() {
        assert_eq!(parse_pip_progress("Progress 3145728 of 21545313"), Some((3145728.0, 21545313.0)));
        assert_eq!(parse_pip_progress("Collecting tqdm"), None);
    }
    #[test]
    fn sizes() {
        assert_eq!(mb(484e6), "484 MB");
        assert_eq!(mb(1.53e9), "1.5 GB");
    }

    #[test]
    fn ggml_model_validation() {
        assert!(valid_model_name("tiny").is_ok());
        assert!(valid_model_name("large-v3-turbo").is_ok());
        assert!(valid_model_name("../evil").is_err());
        assert!(valid_model_name("attacker/evil-whisper").is_err());
        assert!(valid_model_name("unknown-model").is_err());
        assert!(valid_model_name("").is_err());
        assert!(validate_model_base("https://hf-mirror.com/ggerganov/whisper.cpp/resolve/main").is_ok());
        assert!(validate_model_base("http://evil.example.com/models").is_err());
    }

    #[tokio::test]
    async fn ggml_download_and_discovery() {
        use axum::{routing::get, Router};
        let payload = vec![0x5Au8; 128 * 1024];
        let want_sha = hex::encode(Sha256::digest(&payload));
        let payload_srv = payload.clone();
        let app = Router::new().route("/ggml-tiny.bin", get(move || {
            let body = payload_srv.clone();
            async move { body }
        }));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });

        let dir = tempfile::tempdir().unwrap();
        let paths = crate::config::Paths::portable(&dir.path().join("home"));
        paths.ensure().unwrap();
        let sidecar = dir.path().join("bin");
        std::fs::create_dir_all(&sidecar).unwrap();
        std::fs::write(sidecar.join(if cfg!(windows) { "whisper-cli.exe" } else { "whisper-cli" }), b"stub").unwrap();
        let core = Core::open(crate::queue::Options { paths, sidecar_dir: Some(sidecar), restore: false }).await.unwrap();
        core.patch_settings(&serde_json::json!({"proxyMode": "none"})).unwrap();
        assert!(core.use_whisper_cpp());
        assert!(core.whisper_models().is_empty());

        let url = format!("http://127.0.0.1:{port}/ggml-tiny.bin");
        // 篡改的 SHA-256 必须被拒绝且不落盘
        let bad = core
            .download_ggml_model_verified("tiny", &url, payload.len() as u64, "0000000000000000000000000000000000000000000000000000000000000000", |_, _| {})
            .await;
        assert!(bad.is_err());
        assert!(!core.ggml_model_path("tiny").exists());

        // 匹配字节数与 SHA-256 时落盘成功
        let mut last = (0.0, 0.0);
        let dest = core
            .download_ggml_model_verified("tiny", &url, payload.len() as u64, &want_sha, |d, t| last = (d, t))
            .await
            .unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), payload);
        assert_eq!(last.0 as usize, payload.len());
        assert_eq!(core.whisper_models(), vec!["tiny"]);
        assert!(core.whisper_model_ready("tiny"));
    }
}
