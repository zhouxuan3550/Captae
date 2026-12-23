//! 高频站点纯 Rust 原生极速解析快路径（Bilibili、X/Twitter、YouTube）。
//!
//! 直接用 reqwest HTTP/2 调站点公开接口，构造与 yt-dlp `-J` 兼容的 JSON（`Value`），
//! 供 `probe.rs` 展示清晰度与 `queue.rs` 下载复用（`--load-info-json`），典型耗时 50–180 ms（比冷启动 yt-dlp + deno 快 20–50 倍）。
//! 任何风控、加密签名、登录受限、直播或结构变化都返回 `None`，调用方无缝回退到常驻 yt-dlp Worker。

use crate::engine::ytdlp::{bilibili_parts, youtube_id};
use crate::login::Auth;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::Duration;

const UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const FAST_TIMEOUT: Duration = Duration::from_secs(6);

/// 尝试用原生 Rust 快路径解析 `url`，返回与 `yt-dlp -J` 结构兼容的 JSON。
/// 不支持的站点或任何异常均返回 `None`，由调用方回退到 yt-dlp。
pub async fn try_probe(
    http: &reqwest::Client,
    url: &str,
    headers: &BTreeMap<String, String>,
    item: Option<u32>,
    auth: Option<&Auth>,
) -> Option<Value> {
    if std::env::var_os("CAPTAE_NO_FAST_PROBE").is_some() {
        return None;
    }
    if let Some((bvid, aid, p)) = parse_bilibili_url(url) {
        return probe_bilibili(http, url, bvid.as_deref(), aid, item.or(p), headers, auth).await;
    }
    if let Some(tid) = parse_x_status_id(url) {
        return probe_x(http, url, &tid, headers).await;
    }
    if let Some(vid) = youtube_id(url) {
        if item.is_none() && auth.is_none_or(|a| a.is_empty()) {
            return probe_youtube(http, url, &vid).await;
        }
    }
    None
}

// ------------------------------------------------------------------ Bilibili

pub fn parse_bilibili_url(url: &str) -> Option<(Option<String>, Option<u64>, Option<u32>)> {
    let u = url::Url::parse(url.trim()).ok()?;
    let host = u.host_str()?.to_ascii_lowercase();
    if !(host == "bilibili.com" || host.ends_with(".bilibili.com")) {
        return None;
    }
    let segs: Vec<&str> = u.path_segments()?.filter(|s| !s.is_empty()).collect();
    if segs.len() < 2 || segs[0] != "video" {
        return None;
    }
    let id = segs[1];
    let p = u.query_pairs().find(|(k, _)| k == "p").and_then(|(_, v)| v.parse::<u32>().ok());
    if (id.starts_with("BV") || id.starts_with("bv")) && id.len() >= 10 {
        return Some((Some(id.to_string()), None, p));
    }
    if let Some(num) = id.strip_prefix("av").or_else(|| id.strip_prefix("AV")) {
        if let Ok(aid) = num.parse::<u64>() {
            return Some((None, Some(aid), p));
        }
    }
    None
}

async fn probe_bilibili(
    http: &reqwest::Client,
    url: &str,
    bvid: Option<&str>,
    aid: Option<u64>,
    page_num: Option<u32>,
    headers: &BTreeMap<String, String>,
    auth: Option<&Auth>,
) -> Option<Value> {
    let view_url = match (bvid, aid) {
        (Some(bv), _) => format!("https://api.bilibili.com/x/web-interface/view?bvid={bv}"),
        (None, Some(a)) => format!("https://api.bilibili.com/x/web-interface/view?aid={a}"),
        _ => return None,
    };
    probe_bilibili_with_base(http, "https://api.bilibili.com", &view_url, url, page_num, headers, auth).await
}

pub(crate) async fn probe_bilibili_with_base(
    http: &reqwest::Client,
    api_base: &str,
    view_url: &str,
    webpage_url: &str,
    page_num: Option<u32>,
    headers: &BTreeMap<String, String>,
    auth: Option<&Auth>,
) -> Option<Value> {
    let jar = auth.map(|a| a.jar());
    let mut req = http.get(view_url).header("User-Agent", UA).header("Referer", "https://www.bilibili.com/").timeout(FAST_TIMEOUT);
    if let Some(j) = &jar {
        req = j.apply(req, view_url, headers);
    }
    let view: Value = req.send().await.ok()?.json().await.ok()?;
    if view.get("code").and_then(Value::as_i64) != Some(0) {
        return None;
    }
    let data = view.get("data")?;
    let bvid = data.get("bvid").and_then(Value::as_str)?;
    let title = data.get("title").and_then(Value::as_str).unwrap_or("");
    let desc = data.get("desc").and_then(Value::as_str).unwrap_or("");
    let uploader = data.pointer("/owner/name").and_then(Value::as_str).unwrap_or("");
    let pic = data.get("pic").and_then(Value::as_str).map(|s| s.replace("http://", "https://"));
    let pages = data.get("pages").and_then(Value::as_array);

    // 多 P 视频且未指定 ?p= 时返回播放列表结构，和 yt-dlp --flat-playlist 一致
    if bilibili_parts(webpage_url) && page_num.is_none() {
        if let Some(ps) = pages {
            if ps.len() > 1 {
                let entries: Vec<Value> = ps
                    .iter()
                    .enumerate()
                    .map(|(idx, p)| {
                        let pn = p.get("page").and_then(Value::as_u64).unwrap_or((idx + 1) as u64);
                        let part = p.get("part").and_then(Value::as_str).unwrap_or("");
                        let dur = p.get("duration").and_then(Value::as_f64);
                        let part_title = if part.is_empty() { format!("{title} P{pn}") } else { format!("P{pn} {part}") };
                        json!({
                            "id": format!("{bvid}_p{pn}"),
                            "title": part_title,
                            "duration": dur,
                            "thumbnail": pic,
                            "url": format!("https://www.bilibili.com/video/{bvid}?p={pn}"),
                        })
                    })
                    .collect();
                return Some(json!({
                    "_type": "playlist",
                    "id": bvid,
                    "title": title,
                    "webpage_url": webpage_url,
                    "extractor": "BiliBili",
                    "extractor_key": "BiliBili",
                    "entries": entries,
                }));
            }
        }
    }

    let chosen_p = page_num.unwrap_or(1).max(1) as usize;
    let page_obj = pages.and_then(|ps| ps.get(chosen_p.saturating_sub(1)).or_else(|| ps.first()));
    let cid = page_obj.and_then(|p| p.get("cid").and_then(Value::as_u64)).or_else(|| data.get("cid").and_then(Value::as_u64))?;
    let duration = page_obj.and_then(|p| p.get("duration").and_then(Value::as_f64)).or_else(|| data.get("duration").and_then(Value::as_f64))?;

    // 拉 DASH 媒体流列表（fnval=16 + fourk=1）
    let play_url = format!("{api_base}/x/player/playurl?bvid={bvid}&cid={cid}&qn=120&fnval=16&fourk=1");
    let mut preq = http.get(&play_url).header("User-Agent", UA).header("Referer", "https://www.bilibili.com/").timeout(FAST_TIMEOUT);
    if let Some(j) = &jar {
        preq = j.apply(preq, &play_url, headers);
    }
    let play: Value = preq.send().await.ok()?.json().await.ok()?;
    if play.get("code").and_then(Value::as_i64) != Some(0) {
        return None;
    }
    let dash = play.pointer("/data/dash")?;
    let videos = dash.get("video").and_then(Value::as_array)?;
    let audios = dash.get("audio").and_then(Value::as_array);
    if videos.is_empty() {
        return None;
    }

    let mut formats = Vec::with_capacity(videos.len() + audios.map(|a| a.len()).unwrap_or(0));
    let mut max_w = 0u64;
    let mut max_h = 0u64;
    for (idx, v) in videos.iter().enumerate() {
        let Some(u) = v.get("baseUrl").or_else(|| v.get("base_url")).and_then(Value::as_str).filter(|s| !s.is_empty()) else {
            continue;
        };
        let w = v.get("width").and_then(Value::as_u64).unwrap_or(0);
        let h = v.get("height").and_then(Value::as_u64).unwrap_or(0);
        let bw = v.get("bandwidth").and_then(Value::as_f64).unwrap_or(0.0);
        let codec = v.get("codecs").and_then(Value::as_str).unwrap_or("avc1");
        let fid = v.get("id").and_then(Value::as_u64).unwrap_or(idx as u64);
        max_w = max_w.max(w);
        max_h = max_h.max(h);
        let approx = if bw > 0.0 && duration > 0.0 { Some((bw * duration / 8.0) as u64) } else { None };
        formats.push(json!({
            "format_id": format!("{fid}-{idx}"),
            "url": u,
            "ext": "mp4",
            "vcodec": codec,
            "acodec": "none",
            "width": (w > 0).then_some(w),
            "height": (h > 0).then_some(h),
            "tbr": (bw > 0.0).then_some(bw / 1000.0),
            "filesize_approx": approx,
            "http_headers": { "Referer": "https://www.bilibili.com/", "User-Agent": UA },
        }));
    }
    if let Some(auds) = audios {
        for (idx, a) in auds.iter().enumerate() {
            let Some(u) = a.get("baseUrl").or_else(|| a.get("base_url")).and_then(Value::as_str).filter(|s| !s.is_empty()) else {
                continue;
            };
            let bw = a.get("bandwidth").and_then(Value::as_f64).unwrap_or(0.0);
            let codec = a.get("codecs").and_then(Value::as_str).unwrap_or("mp4a.40.2");
            let fid = a.get("id").and_then(Value::as_u64).unwrap_or(30280 + idx as u64);
            let approx = if bw > 0.0 && duration > 0.0 { Some((bw * duration / 8.0) as u64) } else { None };
            formats.push(json!({
                "format_id": format!("{fid}-{idx}"),
                "url": u,
                "ext": "m4a",
                "vcodec": "none",
                "acodec": codec,
                "tbr": (bw > 0.0).then_some(bw / 1000.0),
                "filesize_approx": approx,
                "http_headers": { "Referer": "https://www.bilibili.com/", "User-Agent": UA },
            }));
        }
    }
    if formats.is_empty() {
        return None;
    }

    let dim_w = data.pointer("/dimension/width").and_then(Value::as_u64).filter(|&w| w > 0).unwrap_or(max_w);
    let dim_h = data.pointer("/dimension/height").and_then(Value::as_u64).filter(|&h| h > 0).unwrap_or(max_h);
    let full_title = if pages.is_some_and(|ps| ps.len() > 1) {
        let part = page_obj.and_then(|p| p.get("part").and_then(Value::as_str)).unwrap_or("");
        if part.is_empty() || part == title { title.to_string() } else { format!("{title} - {part}") }
    } else {
        title.to_string()
    };

    Some(json!({
        "id": if page_num.is_some() { format!("{bvid}_p{chosen_p}") } else { bvid.to_string() },
        "title": full_title,
        "description": desc,
        "uploader": uploader,
        "duration": duration,
        "thumbnail": pic,
        "webpage_url": webpage_url,
        "extractor": "BiliBili",
        "extractor_key": "BiliBili",
        "width": (dim_w > 0).then_some(dim_w),
        "height": (dim_h > 0).then_some(dim_h),
        "ext": "mp4",
        "http_headers": { "Referer": "https://www.bilibili.com/", "User-Agent": UA },
        "formats": formats,
    }))
}

// ------------------------------------------------------------------ X / Twitter

pub fn parse_x_status_id(url: &str) -> Option<String> {
    let u = url::Url::parse(url.trim()).ok()?;
    let host = u.host_str()?.to_ascii_lowercase();
    if !(host == "x.com" || host.ends_with(".x.com") || host == "twitter.com" || host.ends_with(".twitter.com")) {
        return None;
    }
    let segs: Vec<&str> = u.path_segments()?.filter(|s| !s.is_empty()).collect();
    let idx = segs.iter().position(|&s| s == "status" || s == "statuses")?;
    let id = segs.get(idx + 1)?;
    (id.len() >= 10 && id.chars().all(|c| c.is_ascii_digit())).then(|| (*id).to_string())
}

/// X syndication 公开接口所需的简单数字 token（与 extension/lib/xcard.js 的 synToken 算法一致）
fn x_syn_token(id: &str) -> String {
    let n: f64 = id.parse().unwrap_or(0.0);
    let x = (n / 1e15) * std::f64::consts::PI;
    // 转成 36 进制并去掉小数点与首尾 0
    let int_part = x.trunc() as u64;
    let mut frac = x.fract();
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut s = String::new();
    let mut v = int_part;
    if v == 0 {
        s.push('0');
    } else {
        let mut buf = Vec::new();
        while v > 0 {
            buf.push(DIGITS[(v % 36) as usize] as char);
            v /= 36;
        }
        s.extend(buf.into_iter().rev());
    }
    for _ in 0..10 {
        frac *= 36.0;
        let d = (frac.trunc() as usize).min(35);
        s.push(DIGITS[d] as char);
        frac = frac.fract();
    }
    s.trim_matches('0').to_string()
}

async fn probe_x(http: &reqwest::Client, webpage_url: &str, id: &str, _headers: &BTreeMap<String, String>) -> Option<Value> {
    let tok = x_syn_token(id);
    let api = format!("https://cdn.syndication.twimg.com/tweet-result?id={id}&lang=en&token={tok}");
    probe_x_with_url(http, &api, webpage_url, id).await
}

pub(crate) async fn probe_x_with_url(http: &reqwest::Client, api_url: &str, webpage_url: &str, id: &str) -> Option<Value> {
    let v: Value = http.get(api_url).header("User-Agent", UA).timeout(FAST_TIMEOUT).send().await.ok()?.json().await.ok()?;
    let media = v.get("mediaDetails").and_then(Value::as_array)?;
    let videos: Vec<&Value> = media
        .iter()
        .filter(|m| matches!(m.get("type").and_then(Value::as_str), Some("video" | "animated_gif")))
        .collect();
    // 只有单视频帖子走原生快路径；多视频或纯图帖退回既有流程
    if videos.len() != 1 {
        return None;
    }
    let m = videos[0];
    let vi = m.get("video_info")?;
    let variants = vi.get("variants").and_then(Value::as_array)?;
    let duration = vi.get("duration_millis").and_then(Value::as_f64).map(|ms| ms / 1000.0);

    let mut formats = Vec::new();
    let mut max_w = 0u64;
    let mut max_h = 0u64;
    for (idx, var) in variants.iter().enumerate() {
        if var.get("content_type").and_then(Value::as_str) != Some("video/mp4") {
            continue;
        }
        let Some(u) = var.get("url").and_then(Value::as_str) else { continue };
        let br = var.get("bitrate").and_then(Value::as_f64).unwrap_or(0.0);
        let (w, h) = parse_x_dims(u).unwrap_or((0, 0));
        max_w = max_w.max(w);
        max_h = max_h.max(h);
        let approx = duration.filter(|&d| d > 0.0 && br > 0.0).map(|d| (br * d / 8.0) as u64);
        formats.push(json!({
            "format_id": format!("http-{idx}"),
            "url": u,
            "ext": "mp4",
            "vcodec": "avc1",
            "acodec": "mp4a",
            "width": (w > 0).then_some(w),
            "height": (h > 0).then_some(h),
            "tbr": (br > 0.0).then_some(br / 1000.0),
            "filesize_approx": approx,
        }));
    }
    if formats.is_empty() {
        return None;
    }
    let user = v.pointer("/user/name").and_then(Value::as_str).unwrap_or("");
    let screen = v.pointer("/user/screen_name").and_then(Value::as_str).unwrap_or("");
    let text = v.get("text").and_then(Value::as_str).unwrap_or("").trim();
    let title = if text.is_empty() {
        format!("{user} - {id}")
    } else {
        let clean: String = text.split_whitespace().filter(|w| !w.starts_with("https://t.co/")).collect::<Vec<_>>().join(" ");
        if clean.is_empty() { format!("{user} - {id}") } else { format!("{user} - {clean}") }
    };
    let thumb = m.get("media_url_https").and_then(Value::as_str);

    Some(json!({
        "id": id,
        "title": title,
        "description": text,
        "uploader": if !user.is_empty() { user } else { screen },
        "duration": duration,
        "thumbnail": thumb,
        "webpage_url": webpage_url,
        "extractor": "twitter",
        "extractor_key": "Twitter",
        "width": (max_w > 0).then_some(max_w),
        "height": (max_h > 0).then_some(max_h),
        "ext": "mp4",
        "formats": formats,
    }))
}

fn parse_x_dims(url: &str) -> Option<(u64, u64)> {
    for seg in url.split('/') {
        if let Some((a, b)) = seg.split_once('x') {
            if let (Ok(w), Ok(h)) = (a.parse::<u64>(), b.parse::<u64>()) {
                if w >= 64 && h >= 64 {
                    return Some((w, h));
                }
            }
        }
    }
    None
}

// ------------------------------------------------------------------ YouTube InnerTube Fast Path

async fn probe_youtube(http: &reqwest::Client, webpage_url: &str, vid: &str) -> Option<Value> {
    probe_youtube_with_url(http, "https://www.youtube.com/youtubei/v1/player?prettyPrint=false", webpage_url, vid).await
}

pub(crate) async fn probe_youtube_with_url(http: &reqwest::Client, api_url: &str, webpage_url: &str, vid: &str) -> Option<Value> {
    let body = json!({
        "videoId": vid,
        "context": {
            "client": {
                "clientName": "IOS",
                "clientVersion": "20.10.4",
                "deviceMake": "Apple",
                "deviceModel": "iPhone16,2",
                "osName": "iPhone",
                "osVersion": "18.3.2.22D82",
                "hl": "en",
                "gl": "US",
            }
        },
        "contentCheckOk": true,
        "racyCheckOk": true,
    });
    let v: Value = http
        .post(api_url)
        .header("User-Agent", "com.google.ios.youtube/20.10.4 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X;)")
        .header("X-YouTube-Client-Name", "5")
        .header("X-YouTube-Client-Version", "20.10.4")
        .json(&body)
        .timeout(FAST_TIMEOUT)
        .send()
        .await
        .ok()?
        .json()
        .await
        .ok()?;

    if v.pointer("/playabilityStatus/status").and_then(Value::as_str) != Some("OK") {
        return None;
    }
    let details = v.get("videoDetails")?;
    // 直播流退回 yt-dlp 统一处理
    if details.get("isLive").and_then(Value::as_bool) == Some(true) || details.get("isLiveContent").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let sd = v.get("streamingData")?;
    let mut formats = Vec::new();
    let mut max_w = 0u64;
    let mut max_h = 0u64;
    let mut has_direct_video = false;
    let mut has_direct_audio = false;

    for key in ["formats", "adaptiveFormats"] {
        if let Some(arr) = sd.get(key).and_then(Value::as_array) {
            for f in arr {
                // 只接受直接带明文 url 的格式；若需要 signatureCipher / n-challenge 解密，直接回退 yt-dlp + deno
                let Some(u) = f.get("url").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
                    continue;
                };
                let mime = f.get("mimeType").and_then(Value::as_str).unwrap_or("");
                let (ext, vcodec, acodec) = parse_yt_mime(mime);
                let w = f.get("width").and_then(Value::as_u64);
                let h = f.get("height").and_then(Value::as_u64);
                if let Some(ww) = w {
                    max_w = max_w.max(ww);
                }
                if let Some(hh) = h {
                    max_h = max_h.max(hh);
                }
                if vcodec != "none" {
                    has_direct_video = true;
                }
                if acodec != "none" {
                    has_direct_audio = true;
                }
                let filesize = f.get("contentLength").and_then(Value::as_str).and_then(|s| s.parse::<u64>().ok());
                let tbr = f.get("bitrate").and_then(Value::as_f64).map(|b| b / 1000.0);
                let itag = f.get("itag").and_then(Value::as_u64).map(|x| x.to_string()).unwrap_or_default();
                formats.push(json!({
                    "format_id": itag,
                    "url": u,
                    "ext": ext,
                    "vcodec": vcodec,
                    "acodec": acodec,
                    "width": w,
                    "height": h,
                    "tbr": tbr,
                    "filesize": filesize,
                }));
            }
        }
    }
    if !(has_direct_video && has_direct_audio) {
        return None;
    }

    let title = details.get("title").and_then(Value::as_str).unwrap_or("");
    let desc = details.get("shortDescription").and_then(Value::as_str).unwrap_or("");
    let uploader = details.get("author").and_then(Value::as_str).unwrap_or("");
    let duration = details.get("lengthSeconds").and_then(Value::as_str).and_then(|s| s.parse::<f64>().ok());
    let thumb = details
        .pointer("/thumbnail/thumbnails")
        .and_then(Value::as_array)
        .and_then(|a| a.last())
        .and_then(|t| t.get("url"))
        .and_then(Value::as_str);

    // 字幕轨道（与 subtitle::tracks_from_info 格式对齐）
    let mut subtitles = serde_json::Map::new();
    let mut auto_caps = serde_json::Map::new();
    if let Some(tracks) = v.pointer("/captions/playerCaptionsTracklistRenderer/captionTracks").and_then(Value::as_array) {
        for tr in tracks {
            let Some(code) = tr.get("languageCode").and_then(Value::as_str) else { continue };
            let Some(base_url) = tr.get("baseUrl").and_then(Value::as_str) else { continue };
            let name = tr
                .pointer("/name/simpleText")
                .or_else(|| tr.pointer("/name/runs/0/text"))
                .and_then(Value::as_str)
                .unwrap_or(code);
            let is_auto = tr.get("kind").and_then(Value::as_str) == Some("asr");
            let entry = json!([{"url": base_url, "ext": "srv3", "name": name}]);
            if is_auto {
                auto_caps.insert(format!("{code}-orig"), entry);
            } else {
                subtitles.insert(code.to_string(), entry);
            }
        }
    }

    Some(json!({
        "id": vid,
        "title": title,
        "description": desc,
        "uploader": uploader,
        "duration": duration,
        "thumbnail": thumb,
        "webpage_url": webpage_url,
        "extractor": "youtube",
        "extractor_key": "Youtube",
        "width": (max_w > 0).then_some(max_w),
        "height": (max_h > 0).then_some(max_h),
        "ext": "mp4",
        "formats": formats,
        "subtitles": subtitles,
        "automatic_captions": auto_caps,
    }))
}

fn parse_yt_mime(mime: &str) -> (&'static str, String, String) {
    let lower = mime.to_ascii_lowercase();
    let is_video = lower.starts_with("video/");
    let is_audio = lower.starts_with("audio/");
    let ext = if lower.contains("webm") {
        "webm"
    } else if is_audio && lower.contains("mp4") {
        "m4a"
    } else {
        "mp4"
    };
    let codecs = lower
        .split("codecs=\"")
        .nth(1)
        .and_then(|s| s.split('"').next())
        .unwrap_or("");
    let parts: Vec<&str> = codecs.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
    if is_video && parts.len() >= 2 {
        (ext, parts[0].to_string(), parts[1].to_string())
    } else if is_video {
        (ext, parts.first().copied().unwrap_or("avc1").to_string(), "none".to_string())
    } else if is_audio {
        (ext, "none".to_string(), parts.first().copied().unwrap_or("mp4a").to_string())
    } else {
        (ext, "none".to_string(), "none".to_string())
    }
}

#[doc(hidden)]
pub async fn bench_bilibili(http: &reqwest::Client, api_base: &str) -> Option<Value> {
    probe_bilibili_with_base(
        http,
        api_base,
        &format!("{api_base}/x/web-interface/view?bvid=BV1xx411c7mD"),
        "https://www.bilibili.com/video/BV1xx411c7mD",
        None,
        &BTreeMap::new(),
        None,
    )
    .await
}

#[doc(hidden)]
pub async fn bench_youtube(http: &reqwest::Client, api_base: &str) -> Option<Value> {
    probe_youtube_with_url(http, &format!("{api_base}/youtubei/v1/player"), "https://www.youtube.com/watch?v=aqz-KE-bpKQ", "aqz-KE-bpKQ").await
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{routing::get, routing::post, Json, Router};

    #[test]
    fn url_parsers_work() {
        assert_eq!(parse_bilibili_url("https://www.bilibili.com/video/BV1xx411c7mD?p=2"), Some((Some("BV1xx411c7mD".into()), None, Some(2))));
        assert_eq!(parse_bilibili_url("https://www.bilibili.com/video/av170001"), Some((None, Some(170001), None)));
        assert_eq!(parse_x_status_id("https://x.com/user/status/1847291047291047291"), Some("1847291047291047291".into()));
        assert_eq!(parse_x_status_id("https://twitter.com/i/status/1847291047291047291"), Some("1847291047291047291".into()));
    }

    #[tokio::test]
    async fn fast_probe_bilibili_x_and_youtube_produce_ytdlp_compatible_json() {
        let app = Router::new()
            .route(
                "/x/web-interface/view",
                get(|| async {
                    Json(json!({
                        "code": 0,
                        "data": {
                            "bvid": "BV1xx411c7mD",
                            "cid": 123456,
                            "title": "Rust 极速解析测试",
                            "desc": "简介",
                            "duration": 180,
                            "pic": "http://i0.hdslb.com/cover.jpg",
                            "owner": { "name": "测试UP" },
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
                                "video": [{ "id": 80, "baseUrl": "https://cdn.bili/1080.m4s", "width": 1920, "height": 1080, "bandwidth": 4000000, "codecs": "avc1.640028" }],
                                "audio": [{ "id": 30280, "baseUrl": "https://cdn.bili/audio.m4s", "bandwidth": 192000, "codecs": "mp4a.40.2" }]
                            }
                        }
                    }))
                }),
            )
            .route(
                "/tweet-result",
                get(|| async {
                    Json(json!({
                        "text": "Hello fast X video https://t.co/abc",
                        "user": { "name": "Alice", "screen_name": "alice" },
                        "mediaDetails": [{
                            "type": "video",
                            "media_url_https": "https://pbs.twimg.com/thumb.jpg",
                            "video_info": {
                                "duration_millis": 15000,
                                "variants": [
                                    { "content_type": "video/mp4", "bitrate": 2176000, "url": "https://video.twimg.com/ext_tw_video/1/pu/vid/avc1/1280x720/x.mp4" }
                                ]
                            }
                        }]
                    }))
                }),
            )
            .route(
                "/youtubei/v1/player",
                post(|| async {
                    Json(json!({
                        "playabilityStatus": { "status": "OK" },
                        "videoDetails": {
                            "videoId": "aqz-KE-bpKQ",
                            "title": "Big Buck Bunny",
                            "author": "Blender",
                            "lengthSeconds": "634",
                            "shortDescription": "Open movie",
                            "isLiveContent": false,
                            "thumbnail": { "thumbnails": [{ "url": "https://i.ytimg.com/vi/aqz-KE-bpKQ/maxresdefault.jpg" }] }
                        },
                        "streamingData": {
                            "adaptiveFormats": [
                                { "itag": 137, "url": "https://rr1.googlevideo.com/v1080", "mimeType": "video/mp4; codecs=\"avc1.640028\"", "width": 1920, "height": 1080, "bitrate": 4500000, "contentLength": "350000000" },
                                { "itag": 140, "url": "https://rr1.googlevideo.com/a128", "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"", "bitrate": 128000, "contentLength": "10000000" }
                            ]
                        }
                    }))
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let http = reqwest::Client::new();
        let base = format!("http://{addr}");

        let bili = probe_bilibili_with_base(&http, &base, &format!("{base}/x/web-interface/view?bvid=BV1xx411c7mD"), "https://www.bilibili.com/video/BV1xx411c7mD", None, &BTreeMap::new(), None)
            .await
            .expect("bili fast probe");
        assert_eq!(bili["title"], "Rust 极速解析测试");
        assert_eq!(bili["formats"].as_array().unwrap().len(), 2);

        let xv = probe_x_with_url(&http, &format!("{base}/tweet-result"), "https://x.com/alice/status/1847291047291047291", "1847291047291047291")
            .await
            .expect("x fast probe");
        assert_eq!(xv["title"], "Alice - Hello fast X video");
        assert_eq!(xv["width"], 1280);

        let yt = probe_youtube_with_url(&http, &format!("{base}/youtubei/v1/player"), "https://www.youtube.com/watch?v=aqz-KE-bpKQ", "aqz-KE-bpKQ")
            .await
            .expect("yt fast probe");
        assert_eq!(yt["title"], "Big Buck Bunny");
        assert_eq!(yt["formats"].as_array().unwrap().len(), 2);

        srv.abort();
    }
}
