//! 性能基准测试：覆盖第一期（SQLite / Probe / HLS）、第二期（yt-dlp 常驻 Worker / 原生快路径）、第三期（whisper.cpp Metal GPU 语音转写）。
//! 用法：`cargo run --release -p captae-core --example perf_bench`

use axum::{extract::Path as AxPath, routing::get, Router};
use captae_core::config::{Paths, Settings};
use captae_core::engine::ytdlp::{probe_url, ProbeReq};
use captae_core::library::{Library, NewAsset, Query};
use captae_core::queue::{Core, Options};
use captae_core::tools::Toolbox;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    println!("=== Captae Phase 1 + Phase 2 + Phase 3 Performance Benchmark ===\n");
    bench_library()?;
    bench_desktop_probe().await?;
    bench_hls_pipeline().await?;
    bench_phase2_ytdlp_worker().await?;
    bench_phase2_fast_probe().await?;
    bench_phase3_whisper().await?;
    captae_core::engine::ytdlp_worker::shutdown_all();
    Ok(())
}

fn bench_library() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let lib = Library::open(&dir.path().join("library.sqlite"))?;
    let media_dir = dir.path().join("media");
    std::fs::create_dir_all(&media_dir)?;

    let n = 2000usize;
    let long_transcript = "这是一段用于测试全文检索与列表读取性能的长字幕文本 performance benchmark audio video ".repeat(500);
    let mut existing_paths = Vec::with_capacity(200);
    let t_seed = Instant::now();
    for i in 0..n {
        let p = media_dir.join(format!("video_{i:04}.mp4"));
        if i < 200 {
            std::fs::write(&p, b"mp4")?;
            existing_paths.push(p.clone());
        }
        let id = lib.add(&NewAsset {
            kind: if i % 5 == 0 { "audio".into() } else { "video".into() },
            title: format!("视频素材 #{i} - Rust 性能优化实战 {}", if i % 10 == 0 { "教程" } else { "演示" }),
            description: format!("第 {i} 个测试素材简介，包含视频下载、整理与本地字幕处理。"),
            source_url: format!("https://cdn.example.com/media/{i}.mp4"),
            page_url: format!("https://www.bilibili.com/video/BV1xx411c{i:04}"),
            site: match i % 4 {
                0 => "YouTube".into(),
                1 => "哔哩哔哩".into(),
                2 => "X".into(),
                _ => "抖音".into(),
            },
            uploader: format!("UP主_{}", i % 50),
            path: p,
            format: "MP4".into(),
            width: Some(1920),
            height: Some(1080),
            duration: Some(360.0),
            size: 120_000_000,
            tags: vec![format!("tag_{}", i % 20), "编程".into(), if i % 3 == 0 { "性能".into() } else { "设计".into() }],
            ..Default::default()
        })?;
        if i % 4 == 0 {
            lib.set_transcript(id, &long_transcript)?;
        }
    }
    println!("[Library] Seeded {n} assets (500 with ~40KB transcripts) in {:.1} ms", t_seed.elapsed().as_secs_f64() * 1000.0);

    // 1. Default page query (limit=200)
    let iters = 20;
    let t = Instant::now();
    let mut last_count = 0;
    for _ in 0..iters {
        let (rows, total) = lib.query(&Query { limit: Some(200), ..Default::default() })?;
        last_count = rows.len() + (total as usize * 0);
    }
    println!(
        "  query(default, limit=200)   : {:>7.2} ms/op  (rows={last_count})",
        t.elapsed().as_secs_f64() * 1000.0 / iters as f64
    );

    // 2. FTS5 search (>= 3 chars)
    let t = Instant::now();
    let mut hits = 0;
    for _ in 0..iters {
        let (_, total) = lib.query(&Query { q: Some("performance".into()), limit: Some(200), ..Default::default() })?;
        hits = total;
    }
    println!(
        "  query(fts='performance')    : {:>7.2} ms/op  (hits={hits})",
        t.elapsed().as_secs_f64() * 1000.0 / iters as f64
    );

    // 3. Short 2-char CJK search
    let t = Instant::now();
    for _ in 0..iters {
        let (_, total) = lib.query(&Query { q: Some("性能".into()), limit: Some(200), ..Default::default() })?;
        hits = total;
    }
    println!(
        "  query(cjk2='性能')          : {:>7.2} ms/op  (hits={hits})",
        t.elapsed().as_secs_f64() * 1000.0 / iters as f64
    );

    // 4. find_by_url dedup lookups (50 lookups: mix of hits & misses)
    let lookups = 50usize;
    let t = Instant::now();
    let mut found = 0usize;
    for i in 0..lookups {
        let u = if i % 2 == 0 {
            format!("https://www.bilibili.com/video/BV1xx411c{:04}", i * 2)
        } else {
            format!("https://www.bilibili.com/video/BV1notfound{i:04}")
        };
        if lib.find_by_url(&u, true)?.is_some() {
            found += 1;
        }
    }
    println!(
        "  find_by_url(50 lookups)     : {:>7.2} ms/op  (total={:.2} ms, found={found})",
        t.elapsed().as_secs_f64() * 1000.0 / lookups as f64,
        t.elapsed().as_secs_f64() * 1000.0
    );

    // 5. categories()
    let cat_iters = 50;
    let t = Instant::now();
    for _ in 0..cat_iters {
        let _ = lib.categories()?;
    }
    println!(
        "  categories()                : {:>7.2} ms/op\n",
        t.elapsed().as_secs_f64() * 1000.0 / cat_iters as f64
    );
    Ok(())
}

async fn bench_desktop_probe() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let fake_ytdlp = dir.path().join("yt-dlp");
    std::fs::write(
        &fake_ytdlp,
        r#"#!/bin/sh
sleep 0.25
cat <<'EOF'
{"id":"abc12345","title":"Benchmark Video","duration":180,"webpage_url":"https://www.youtube.com/watch?v=abc12345","extractor_key":"Youtube","width":1920,"height":1080,"ext":"mp4","formats":[{"format_id":"137","height":1080,"vcodec":"avc1","acodec":"none","filesize":52428800},{"format_id":"140","vcodec":"none","acodec":"mp4a","filesize":4194304}]}
EOF
"#,
    )?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake_ytdlp, std::fs::Permissions::from_mode(0o755))?;
    }

    let mut s = Settings::default();
    s.ytdlp_path = fake_ytdlp.display().to_string();
    let tools = Toolbox::from_settings(&s, None, None);
    let http = reqwest::Client::new();
    let headers = BTreeMap::new();
    let note = |_: String| {};
    let req = ProbeReq {
        url: "https://example.com/watch/abc12345",
        headers: &headers,
        item: None,
        record_live: false,
        note: &note,
        auth: None,
        extra: vec![],
    };

    let t1 = Instant::now();
    let _ = probe_url(&tools, &http, &req).await.map_err(|f| anyhow::anyhow!(f.message))?;
    let d1 = t1.elapsed().as_secs_f64() * 1000.0;

    let t2 = Instant::now();
    let _ = probe_url(&tools, &http, &req).await.map_err(|f| anyhow::anyhow!(f.message))?;
    let d2 = t2.elapsed().as_secs_f64() * 1000.0;

    println!("[Desktop Probe Reuse] (simulated 250ms yt-dlp)");
    println!("  1st probe (cold)            : {:>7.2} ms", d1);
    println!("  2nd probe (warm/queue)      : {:>7.2} ms\n", d2);
    Ok(())
}

async fn bench_hls_pipeline() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let ffmpeg = find_ffmpeg()?;
    // 用真实 ffmpeg 生成一小段 H.264 视频 TS 和 AAC 音频 TS（各约 0.5 秒）作为分片负载
    let v_seg_path = dir.path().join("v.ts");
    let a_seg_path = dir.path().join("a.ts");
    let status_v = std::process::Command::new(&ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc2=size=640x360:rate=30:duration=0.5", "-c:v", "libx264", "-preset", "ultrafast", "-f", "mpegts"])
        .arg(&v_seg_path)
        .status()?;
    anyhow::ensure!(status_v.success(), "generate video ts failed");
    let status_a = std::process::Command::new(&ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "sine=frequency=440:duration=0.5", "-c:a", "aac", "-b:a", "128k", "-f", "mpegts"])
        .arg(&a_seg_path)
        .status()?;
    anyhow::ensure!(status_a.success(), "generate audio ts failed");

    let v_bytes = Arc::new(std::fs::read(&v_seg_path)?);
    let a_bytes = Arc::new(std::fs::read(&a_seg_path)?);
    let n_segs = 48usize;
    let seg_delay = Duration::from_millis(25);

    let mut v_m3u8 = String::from("#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:1\n");
    let mut a_m3u8 = String::from("#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:1\n");
    for i in 0..n_segs {
        v_m3u8.push_str(&format!("#EXTINF:0.5,\n/v/{i}.ts\n"));
        a_m3u8.push_str(&format!("#EXTINF:0.5,\n/a/{i}.ts\n"));
    }
    v_m3u8.push_str("#EXT-X-ENDLIST\n");
    a_m3u8.push_str("#EXT-X-ENDLIST\n");
    let v_m3u8 = Arc::new(v_m3u8);
    let a_m3u8 = Arc::new(a_m3u8);

    let app = Router::new()
        .route("/v.m3u8", get({ let m = v_m3u8.clone(); move || async move { m.as_str().to_string() } }))
        .route("/a.m3u8", get({ let m = a_m3u8.clone(); move || async move { m.as_str().to_string() } }))
        .route(
            "/v/{id}",
            get({
                let b = v_bytes.clone();
                move |AxPath(_id): AxPath<String>| async move {
                    tokio::time::sleep(seg_delay).await;
                    b.as_ref().clone()
                }
            }),
        )
        .route(
            "/a/{id}",
            get({
                let b = a_bytes.clone();
                move |AxPath(_id): AxPath<String>| async move {
                    tokio::time::sleep(seg_delay).await;
                    b.as_ref().clone()
                }
            }),
        );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let srv = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let root = dir.path().join("captae_home");
    let paths = Paths::portable(&root);
    paths.ensure()?;
    let mut settings = Settings::default();
    settings.ffmpeg_path = ffmpeg.display().to_string();
    settings.threads = 8;
    settings.save(&paths.settings())?;

    let core = Core::open(Options { paths: paths.clone(), sidecar_dir: None, restore: false }).await?;
    let v_url = format!("http://{addr}/v.m3u8");
    let a_url = format!("http://{addr}/a.m3u8");

    // 构造一个 JobHandle 和 Ctx 直接测 hls::download
    let job = core.add(captae_core::model::AddRequest { url: v_url.clone(), ..Default::default() })?;
    // 立刻取消自动队列任务，仅借用 JobHandle 测纯 HLS 下载 + 合并
    let _ = core.act(job.id, captae_core::model::JobAction::Pause);
    let out = dir.path().join("out.mp4");
    let ctx = captae_core::engine::Ctx {
        tools: core.toolbox(),
        http: reqwest::Client::new(),
        paths: paths.clone(),
        settings,
        h: core.job_handle_for_bench(job.id),
        auth: Default::default(),
        finish: tokio_util::sync::CancellationToken::new(),
    };
    let t = Instant::now();
    let _ = captae_core::engine::hls::download(&ctx, &v_url, Some(&a_url), &out).await?;
    let elapsed = t.elapsed().as_secs_f64() * 1000.0;
    let out_size = std::fs::metadata(&out)?.len();
    println!("[HLS Separate Video+Audio] ({n_segs}v + {n_segs}a segs, 25ms RTT, threads=8)");
    println!("  total download + merge      : {:>7.2} ms  (out={:.2} MB)\n", elapsed, out_size as f64 / 1e6);

    srv.abort();
    Ok(())
}

fn find_ffmpeg() -> anyhow::Result<PathBuf> {
    let bundled = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../apps/desktop/src-tauri/binaries/ffmpeg-aarch64-apple-darwin");
    if bundled.is_file() {
        return Ok(bundled);
    }
    captae_core::tools::which("ffmpeg").ok_or_else(|| anyhow::anyhow!("ffmpeg not found"))
}

fn find_ytdlp() -> Option<PathBuf> {
    let bundled = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../apps/desktop/src-tauri/binaries/yt-dlp/yt-dlp_macos");
    if bundled.is_file() {
        return Some(bundled);
    }
    captae_core::tools::which("yt-dlp")
}

/// 第二期基准 1：用随包真实 `yt-dlp_macos` 对比「每次冷启动子进程」vs「常驻 Worker」解析本地 HTML5 视频页（5 次平均）
async fn bench_phase2_ytdlp_worker() -> anyhow::Result<()> {
    let Some(ytdlp) = find_ytdlp() else {
        println!("[Phase 2 · yt-dlp Worker] skipped (yt-dlp not found)\n");
        return Ok(());
    };
    let app = Router::new()
        .route(
            "/page/{id}",
            get(|AxPath(id): AxPath<String>| async move {
                (
                    [(axum::http::header::CONTENT_TYPE, "text/html; charset=utf-8")],
                    format!(
                        "<!doctype html><html><head><title>Bench Video {id}</title></head><body><video src=\"/media/{id}.mp4\" type=\"video/mp4\"></video></body></html>"
                    ),
                )
            }),
        )
        .route("/media/{id}", get(|| async { ([(axum::http::header::CONTENT_TYPE, "video/mp4")], vec![0u8; 1024]) }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let srv = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let mut s = Settings::default();
    s.ytdlp_path = ytdlp.display().to_string();
    let tools = Toolbox::from_settings(&s, None, None);

    // A. 传统模式：每次拉起新进程 `yt-dlp_macos -J`
    let iters = 5usize;
    let t_cli = Instant::now();
    for i in 0..iters {
        let u = format!("http://{addr}/page/cli-{i}");
        let mut c = tools.command(captae_core::tools::Tool::YtDlp)?;
        c.args(["-J", "--no-playlist", &u]);
        let r = captae_core::tools::run_full(c, Duration::from_secs(30)).await?;
        anyhow::ensure!(r.ok, "cli yt-dlp failed: {}", r.stderr);
    }
    let cli_avg = t_cli.elapsed().as_secs_f64() * 1000.0 / iters as f64;

    // B. 常驻 Worker：预热 1 次后连续解析 5 个不同页面
    let t_warm = Instant::now();
    captae_core::engine::ytdlp_worker::warmup(&tools).await;
    let warm_ms = t_warm.elapsed().as_secs_f64() * 1000.0;

    let t_wrk = Instant::now();
    for i in 0..iters {
        let u = format!("http://{addr}/page/wrk-{i}");
        let args = vec!["--no-playlist".into(), u];
        let r = captae_core::engine::ytdlp_worker::probe(&tools, &args, Duration::from_secs(30))
            .await
            .ok_or_else(|| anyhow::anyhow!("worker unavailable"))?;
        let v = r.map_err(|e| anyhow::anyhow!("worker err: {e}"))?;
        anyhow::ensure!(v["title"].as_str().is_some());
    }
    let wrk_avg = t_wrk.elapsed().as_secs_f64() * 1000.0 / iters as f64;

    println!("[Phase 2 · Bundled yt-dlp_macos Worker] (5 distinct local pages)");
    println!("  classic subprocess -J       : {:>7.2} ms/op", cli_avg);
    println!("  persistent worker (warmup)  : {:>7.2} ms (one-time)", warm_ms);
    println!("  persistent worker (steady)  : {:>7.2} ms/op  ({:.1}x faster)\n", wrk_avg, cli_avg / wrk_avg);

    srv.abort();
    Ok(())
}

/// 第二期基准 2：纯 Rust 原生快路径解析（本地模拟 B站 / X / YouTube API，含 HTTP 往返 + JSON 组装，20 次平均）
async fn bench_phase2_fast_probe() -> anyhow::Result<()> {
    use axum::{routing::post, Json};
    use serde_json::json;

    let app = Router::new()
        .route(
            "/x/web-interface/view",
            get(|| async {
                Json(json!({
                    "code": 0,
                    "data": {
                        "bvid": "BV1xx411c7mD",
                        "cid": 123456,
                        "title": "Rust 极速解析基准",
                        "desc": "测试",
                        "duration": 180,
                        "pic": "https://i0.hdslb.com/cover.jpg",
                        "owner": { "name": "UP" },
                        "dimension": { "width": 1920, "height": 1080 },
                        "pages": [{ "page": 1, "cid": 123456, "part": "P1", "duration": 180 }]
                    }
                }))
            }),
        )
        .route(
            "/x/player/playurl",
            get(|| async {
                Json(json!({
                    "code": 0,
                    "data": {
                        "dash": {
                            "video": [{ "id": 80, "baseUrl": "https://cdn.bili/1080.m4s", "width": 1920, "height": 1080, "bandwidth": 4000000, "codecs": "avc1" }],
                            "audio": [{ "id": 30280, "baseUrl": "https://cdn.bili/a.m4s", "bandwidth": 192000, "codecs": "mp4a" }]
                        }
                    }
                }))
            }),
        )
        .route(
            "/youtubei/v1/player",
            post(|| async {
                Json(json!({
                    "playabilityStatus": { "status": "OK" },
                    "videoDetails": { "videoId": "aqz-KE-bpKQ", "title": "Big Buck Bunny", "author": "Blender", "lengthSeconds": "634", "isLiveContent": false },
                    "streamingData": {
                        "adaptiveFormats": [
                            { "itag": 137, "url": "https://rr1.googlevideo.com/v1080", "mimeType": "video/mp4; codecs=\"avc1\"", "width": 1920, "height": 1080, "bitrate": 4500000, "contentLength": "350000000" },
                            { "itag": 140, "url": "https://rr1.googlevideo.com/a128", "mimeType": "audio/mp4; codecs=\"mp4a\"", "bitrate": 128000, "contentLength": "10000000" }
                        ]
                    }
                }))
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let srv = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let http = reqwest::Client::new();
    let iters = 20usize;
    let base = format!("http://{addr}");
    // Bilibili 原生快路径
    let tb = Instant::now();
    for _ in 0..iters {
        let v = captae_core::engine::fast_probe::bench_bilibili(&http, &base).await;
        anyhow::ensure!(v.is_some());
    }
    let bili_ms = tb.elapsed().as_secs_f64() * 1000.0 / iters as f64;

    // YouTube InnerTube 原生快路径
    let ty = Instant::now();
    for _ in 0..iters {
        let v = captae_core::engine::fast_probe::bench_youtube(&http, &base).await;
        anyhow::ensure!(v.is_some());
    }
    let yt_ms = ty.elapsed().as_secs_f64() * 1000.0 / iters as f64;

    println!("[Phase 2 · Native Rust Fast-Path Extractor] (local API, 20 iters)");
    println!("  Bilibili native HTTP/2      : {:>7.2} ms/op", bili_ms);
    println!("  YouTube InnerTube native    : {:>7.2} ms/op\n", yt_ms);

    srv.abort();
    Ok(())
}

/// 第三期基准：whisper.cpp（Metal GPU + Flash Attention）vs whisper.cpp（CPU `-ng`）vs faster-whisper（可选）
/// 通过 `CAPTAE_BENCH_GGML` 与 `CAPTAE_BENCH_WAV` 传入模型与音频文件，走真实的 `subtitle::whisper` 全流程（含 ffmpeg 转 16k WAV + 识别 + JSON 解析）。
async fn bench_phase3_whisper() -> anyhow::Result<()> {
    let (Ok(ggml), Ok(wav)) = (std::env::var("CAPTAE_BENCH_GGML"), std::env::var("CAPTAE_BENCH_WAV")) else {
        println!("[Phase 3 · whisper.cpp Metal GPU] skipped (set CAPTAE_BENCH_GGML & CAPTAE_BENCH_WAV)\n");
        return Ok(());
    };
    let ggml_src = PathBuf::from(&ggml);
    let wav_src = PathBuf::from(&wav);
    if !ggml_src.is_file() || !wav_src.is_file() {
        println!("[Phase 3 · whisper.cpp Metal GPU] skipped (missing input files)\n");
        return Ok(());
    }
    let model = std::env::var("CAPTAE_BENCH_MODEL").unwrap_or_else(|_| "tiny".into());
    let dir = tempfile::tempdir()?;
    let paths = Paths::portable(dir.path());
    paths.ensure()?;
    let ggml_dir = paths.data.join("models/whisper-cpp");
    std::fs::create_dir_all(&ggml_dir)?;
    #[cfg(unix)]
    std::os::unix::fs::symlink(&ggml_src, ggml_dir.join(format!("ggml-{model}.bin")))?;
    #[cfg(not(unix))]
    std::fs::copy(&ggml_src, ggml_dir.join(format!("ggml-{model}.bin")))?;

    let core = Core::open(Options { paths: paths.clone(), sidecar_dir: None, restore: false }).await?;
    if !core.use_whisper_cpp() {
        println!("[Phase 3 · whisper.cpp Metal GPU] skipped (whisper-cli not available)\n");
        return Ok(());
    }
    let dur = captae_core::ffmpeg::probe(&core.toolbox(), &wav_src).await.ok().and_then(|p| p.duration).unwrap_or(0.0);

    // 预热一次（确保 Metal shader 缓存就绪）
    let _ = captae_core::subtitle::whisper(&core, &wav_src, Some("en"), &model, |_| {}).await?;

    // 1. whisper.cpp Metal GPU（默认路径）
    let t_gpu = Instant::now();
    let (cues_gpu, lang_gpu) = captae_core::subtitle::whisper(&core, &wav_src, Some("en"), &model, |_| {}).await?;
    let gpu_ms = t_gpu.elapsed().as_secs_f64() * 1000.0;

    // 2. whisper.cpp CPU（-ng）
    std::env::set_var("CAPTAE_WHISPER_NO_GPU", "1");
    let t_cpu = Instant::now();
    let (cues_cpu, _) = captae_core::subtitle::whisper(&core, &wav_src, Some("en"), &model, |_| {}).await?;
    let cpu_ms = t_cpu.elapsed().as_secs_f64() * 1000.0;
    std::env::remove_var("CAPTAE_WHISPER_NO_GPU");

    println!("[Phase 3 · Speech Transcription via subtitle::whisper] (model={model}, audio={dur:.1}s, cues={}/{}, lang={lang_gpu})", cues_gpu.len(), cues_cpu.len());
    println!("  whisper.cpp Metal GPU       : {:>7.2} ms  ({:.1}x realtime)", gpu_ms, if gpu_ms > 0.0 { dur * 1000.0 / gpu_ms } else { 0.0 });
    println!("  whisper.cpp CPU (-ng)       : {:>7.2} ms  ({:.1}x realtime, GPU is {:.1}x faster)", cpu_ms, if cpu_ms > 0.0 { dur * 1000.0 / cpu_ms } else { 0.0 }, cpu_ms / gpu_ms);

    // 3. 可选对比 Python faster-whisper（需本机 Python 装有 faster_whisper 且传入 CAPTAE_BENCH_FASTER_WHISPER=1）
    if std::env::var_os("CAPTAE_BENCH_FASTER_WHISPER").is_some_and(|v| v == "1") {
        if let Ok(fw_dir) = std::env::var("CAPTAE_BENCH_FW_MODELS") {
            let src = PathBuf::from(fw_dir);
            if src.is_dir() {
                for entry in std::fs::read_dir(&src)?.flatten() {
                    let dst = paths.data.join("models").join(entry.file_name());
                    if !dst.exists() {
                        #[cfg(unix)]
                        let _ = std::os::unix::fs::symlink(entry.path(), dst);
                    }
                }
            }
        }
        std::env::set_var("CAPTAE_FORCE_FASTER_WHISPER", "1");
        // 先跑一次确保模型已落盘
        let _ = captae_core::subtitle::whisper(&core, &wav_src, Some("en"), &model, |_| {}).await?;
        let t_fw = Instant::now();
        let (cues_fw, _) = captae_core::subtitle::whisper(&core, &wav_src, Some("en"), &model, |_| {}).await?;
        let fw_ms = t_fw.elapsed().as_secs_f64() * 1000.0;
        std::env::remove_var("CAPTAE_FORCE_FASTER_WHISPER");
        println!(
            "  faster-whisper Python CPU   : {:>7.2} ms  ({:.1}x realtime, Metal GPU is {:.1}x faster, cues={})",
            fw_ms,
            if fw_ms > 0.0 { dur * 1000.0 / fw_ms } else { 0.0 },
            fw_ms / gpu_ms,
            cues_fw.len()
        );
    }
    println!();
    Ok(())
}
