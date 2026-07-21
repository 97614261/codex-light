#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::{Duration as ChronoDur, Local};
use serde_json::{json, Value};
use tauri::image::Image;
use tauri::menu::{Menu, MenuBuilder, MenuItemBuilder, SubmenuBuilder};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, WindowEvent};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use tauri_plugin_opener::OpenerExt;

// =============== 路径常量 ===============

fn home() -> PathBuf { dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")) }

/// 状态/主题/静音/样式文件的存放目录。
/// 三平台统一用 ~/.codex/，跟 Codex CLI 自己的配置同目录，也跟我们注入的
/// hook 脚本 `$HOME/.codex/codex_light_hook.sh` 完全对齐。
fn tmp_dir() -> PathBuf {
    home().join(".codex")
}

fn state_file()     -> PathBuf { tmp_dir().join("codex_traffic_light_state") }
fn push_json_file() -> PathBuf { tmp_dir().join("codex_light_push.json") }
/// 多会话状态目录：每个 Codex 会话一个文件（文件名 = session_id，内容 = "颜色|cwd|工具名"）
fn lights_dir()      -> PathBuf { tmp_dir().join("codex_lights") }
fn hook_script_sh()  -> PathBuf { tmp_dir().join("codex_light_hook.sh") }
fn hook_script_ps1() -> PathBuf { tmp_dir().join("codex_light_hook.ps1") }
fn theme_file()  -> PathBuf { tmp_dir().join("codex_traffic_light_theme") }
fn mute_file()   -> PathBuf { tmp_dir().join("codex_traffic_light_mute") }
fn style_file()  -> PathBuf { tmp_dir().join("codex_traffic_light_style") }
fn orient_file() -> PathBuf { tmp_dir().join("codex_traffic_light_orient") }
fn size_file()   -> PathBuf { tmp_dir().join("codex_traffic_light_size") }
/// 自动审批模式开关：开了之后 PermissionRequest 一律当黄灯，红灯彻底不出现
fn noperm_file() -> PathBuf { tmp_dir().join("codex_traffic_light_noperm") }
fn stats_file()  -> PathBuf { tmp_dir().join("codex_traffic_light_stats.json") }
fn pos_file()    -> PathBuf { std::env::temp_dir().join("codex_traffic_light_pos") }

const TRAY_PNG: &[u8] = include_bytes!("../icons/tray.png");

/// 原图标 RGBA 只解码一次（角标动画每 300ms 重画，不能每帧解码 PNG）
fn tray_base() -> &'static (Vec<u8>, u32, u32) {
    static B: std::sync::OnceLock<(Vec<u8>, u32, u32)> = std::sync::OnceLock::new();
    B.get_or_init(|| {
        let img = Image::from_bytes(TRAY_PNG).expect("内嵌 tray.png 解码失败");
        (img.rgba().to_vec(), img.width(), img.height())
    })
}

/// 原托盘图标做底，右下角按聚合色叠一个抗锯齿状态圆点（类似应用角标）。
/// intensity 0.0~1.0 控制角标透明度：闪烁/呼吸动画由轮询线程按相位传入。
fn tray_icon_for(color: &str, intensity: f32) -> Image<'static> {
    let (base, w32, h32) = tray_base();
    let (w, h) = (*w32 as usize, *h32 as usize);
    let mut buf = base.clone();
    if intensity > 0.0 {
        let (r, g, b) = match color {
            "red"    => (0xFFu8, 0x3Bu8, 0x30u8),
            "yellow" => (0xFF, 0x9F, 0x0A),
            _        => (0x30, 0xD1, 0x58),
        };
        // 圆点直径约 45% 边长，贴右下角
        let radius = w.min(h) as f32 * 0.225;
        let cx = w as f32 - radius - 1.0;
        let cy = h as f32 - radius - 1.0;
        for y in 0..h {
            for x in 0..w {
                let d = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt();
                let a = (radius - d + 0.5).clamp(0.0, 1.0) * intensity;
                if a > 0.0 {
                    let i = (y * w + x) * 4;
                    let blend = |dst: u8, src: u8| (src as f32 * a + dst as f32 * (1.0 - a)) as u8;
                    buf[i]     = blend(buf[i], r);
                    buf[i + 1] = blend(buf[i + 1], g);
                    buf[i + 2] = blend(buf[i + 2], b);
                    buf[i + 3] = buf[i + 3].max((a * 255.0) as u8);
                }
            }
        }
    }
    Image::new_owned(buf, *w32, *h32)
}

// =============== 配置 IO ===============

fn read_str(p: &Path) -> Option<String> {
    fs::read_to_string(p).ok().map(|s| s.trim().to_string())
}

fn read_theme() -> String {
    match read_str(&theme_file()).as_deref() {
        Some("light") => "light".into(),
        _ => "dark".into(),
    }
}

fn read_mute() -> bool {
    read_str(&mute_file()).as_deref() == Some("true")
}

/// 自动审批模式：开了之后权限请求不亮红灯（红当黄）
fn read_noperm() -> bool {
    read_str(&noperm_file()).as_deref() == Some("true")
}

// =============== 声音 ===============
// 用 Edge-TTS 预生成的中文语音 MP3，编译时嵌入二进制；
// 走 rodio + cpal，绕开浏览器自动播放策略，零交互即可发声。

const RED_MP3:      &[u8] = include_bytes!("../sounds/red.mp3");
const RED_PERM_MP3: &[u8] = include_bytes!("../sounds/red-perm.mp3");
const YELLOW_MP3:   &[u8] = include_bytes!("../sounds/yellow.mp3");
const GREEN_MP3:    &[u8] = include_bytes!("../sounds/green.mp3");

fn play_sound(state: &str) {
    if read_mute() { return; }
    let bytes: &'static [u8] = match state {
        "red"      => RED_MP3,
        "red-perm" => RED_PERM_MP3,  // 等你授权 → "点下授权"
        "yellow"   => YELLOW_MP3,
        "green"    => GREEN_MP3,
        _ => return,
    };
    // 单开线程：解码 + 播放都是同步阻塞操作，不能挡轮询
    std::thread::spawn(move || {
        use rodio::{Decoder, OutputStream, Sink};
        use std::io::Cursor;
        if let Ok((_stream, handle)) = OutputStream::try_default() {
            if let Ok(sink) = Sink::try_new(&handle) {
                if let Ok(src) = Decoder::new(Cursor::new(bytes)) {
                    sink.append(src);
                    sink.sleep_until_end();
                }
            }
        }
    });
}

// =============== 手机推送 ===============
// 通用 URL 模板：Bark / ntfy / Server酱 等"一个 URL 就能推"的服务都适用。
// 出站 HTTPS，无需内网穿透。默认推送内容不含会话名/路径，避免经第三方泄露信息。

#[derive(Clone)]
struct PushCfg {
    enabled: bool,
    url: String,
    detail: bool,     // 推送内容是否包含会话名
    on_red: bool,     // 变红立即推（等授权）
    on_green: bool,   // 完成推（全部会话变绿）
    on_yellow: bool,  // 开始运行推（变黄）
    on_timeout: bool, // 红灯持续 5 分钟无人处理（兜底）
    // 各事件自定义文案，空 = 用默认
    msg_timeout: String,
    msg_red: String,
    msg_green: String,
    msg_yellow: String,
}

impl Default for PushCfg {
    fn default() -> Self {
        PushCfg {
            enabled: false, url: String::new(), detail: false,
            on_red: false, on_green: false, on_yellow: false, on_timeout: false,
            msg_timeout: String::new(), msg_red: String::new(),
            msg_green: String::new(), msg_yellow: String::new(),
        }
    }
}

fn push_cfg() -> PushCfg {
    if let Some(v) = fs::read_to_string(push_json_file()).ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
    {
        let b = |k: &str, d: bool| v.get(k).and_then(|x| x.as_bool()).unwrap_or(d);
        let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
        return PushCfg {
            enabled: b("enabled", false),
            url: s("url"),
            detail: b("detail", false),
            on_red: b("onRed", false),
            on_green: b("onGreen", false),
            on_yellow: b("onYellow", false),
            on_timeout: b("onTimeout", false),
            msg_timeout: s("msgTimeout"),
            msg_red: s("msgRed"),
            msg_green: s("msgGreen"),
            msg_yellow: s("msgYellow"),
        };
    }
    PushCfg::default()
}

fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

/// 向指定模板发送（后台线程 fire-and-forget，5s 超时，失败不重试）
fn send_push_to(tpl: String, content: String) {
    std::thread::spawn(move || {
        let title = "Codex 红绿灯";
        let agent = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(5))
            .build();
        let _ = if tpl.contains("{title}") || tpl.contains("{content}") {
            let url = tpl
                .replace("{title}", &percent_encode(title))
                .replace("{content}", &percent_encode(&content));
            agent.get(&url).call().map(|_| ())
        } else {
            agent.post(&tpl).send_string(&format!("{}：{}", title, content)).map(|_| ())
        };
    });
}

/// 按当前配置发送（总开关关闭或没填地址则静默跳过）
fn send_push(content: String) {
    let c = push_cfg();
    if c.enabled && !c.url.is_empty() {
        send_push_to(c.url, content);
    }
}

/// 红灯会话清单："「标题」等你授权"
fn red_session_names(sessions: &[SessionEntry]) -> String {
    sessions.iter()
        .filter(|(_, c, _, _, _, _)| c == "red")
        .map(|(id, _, reason, cwd, _, _)| {
            let mut n = session_title(id);
            if n.is_empty() { n = proj_name(cwd); }
            format!("「{}」{}", n, red_state_text("red", reason))
        })
        .collect::<Vec<_>>().join("；")
}

/// 推送文案组装：自定义文案（空则用默认）+ 可选的会话清单后缀
fn push_text(custom: &str, default_text: &str, names: Option<String>) -> String {
    let base = if custom.trim().is_empty() { default_text } else { custom.trim() };
    match names.filter(|n| !n.is_empty()) {
        Some(n) => format!("{}：{}", base, n),
        None => base.to_string(),
    }
}

#[tauri::command]
fn get_push_config() -> String {
    let c = push_cfg();
    json!({
        "enabled": c.enabled, "url": c.url, "detail": c.detail,
        "onRed": c.on_red, "onGreen": c.on_green,
        "onYellow": c.on_yellow, "onTimeout": c.on_timeout,
        "msgTimeout": c.msg_timeout, "msgRed": c.msg_red,
        "msgGreen": c.msg_green, "msgYellow": c.msg_yellow,
    }).to_string()
}

#[tauri::command]
fn set_push_config(cfg: String) {
    if let Ok(v) = serde_json::from_str::<Value>(&cfg) {
        if v.is_object() {
            let s = serde_json::to_string_pretty(&v).unwrap_or(cfg);
            let _ = fs::write(push_json_file(), s);
        }
    }
}

/// 测试推送：不看总开关（配置过程中就要能验证），只要求填了地址
#[tauri::command]
fn test_push() {
    let c = push_cfg();
    if !c.url.is_empty() {
        send_push_to(c.url, "测试推送：配置正常 ✅".into());
    }
}

// =============== 更新检查 ===============

/// GitHub 仓库 "用户名/仓库名"。留空则完全跳过更新检查。
const UPDATE_REPO: &str = "97614261/codex-light";

/// 后台查到的新版本号（None = 无新版/没查到），托盘菜单构建时读取
fn latest_version() -> &'static std::sync::Mutex<Option<String>> {
    static V: std::sync::OnceLock<std::sync::Mutex<Option<String>>> = std::sync::OnceLock::new();
    V.get_or_init(|| std::sync::Mutex::new(None))
}

/// 比较 "v1.5.0" / "1.5.0" 风格版本号（逐段数字比较）
fn version_newer(latest: &str, current: &str) -> bool {
    let parse = |s: &str| -> Vec<u64> {
        s.trim_start_matches(['v', 'V']).split('.')
            .map(|p| {
                p.chars().take_while(|c| c.is_ascii_digit())
                    .collect::<String>().parse().unwrap_or(0)
            })
            .collect()
    };
    parse(latest) > parse(current)
}

/// 启动时后台查一次 GitHub 最新 release；有新版就刷新托盘菜单显示入口。
/// 查询失败（断网/限流/仓库不存在）静默跳过，不打扰使用。
fn check_update(app: AppHandle) {
    if UPDATE_REPO.is_empty() { return; }
    std::thread::spawn(move || {
        let url = format!("https://api.github.com/repos/{}/releases/latest", UPDATE_REPO);
        let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(10)).build();
        let Ok(resp) = agent.get(&url).set("User-Agent", "codex-traffic-light").call() else { return };
        let Ok(body) = resp.into_string() else { return };
        let Ok(v) = serde_json::from_str::<Value>(&body) else { return };
        let Some(tag) = v.get("tag_name").and_then(|t| t.as_str()) else { return };
        if version_newer(tag, env!("CARGO_PKG_VERSION")) {
            if let Ok(mut l) = latest_version().lock() {
                *l = Some(tag.to_string());
            }
            let h = app.clone();
            let _ = app.run_on_main_thread(move || update_tray_menu(&h));
        }
    });
}

fn read_style() -> String {
    match read_str(&style_file()).as_deref() {
        Some("single") => "single".into(),
        _ => "triple".into(),
    }
}

fn read_orient() -> String {
    match read_str(&orient_file()).as_deref() {
        Some("horizontal") => "horizontal".into(),
        _ => "vertical".into(),
    }
}

fn read_size() -> String {
    match read_str(&size_file()).as_deref() {
        Some("small") => "small".into(),
        Some("large") => "large".into(),
        _ => "medium".into(),
    }
}

// =============== 使用统计 ===============

fn today_key() -> String { Local::now().format("%Y-%m-%d").to_string() }

fn read_stats() -> Value {
    fs::read_to_string(stats_file())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| json!({}))
}

fn save_stats(stats: &Value) {
    if let Some(p) = stats_file().parent() {
        let _ = fs::create_dir_all(p);
    }
    if let Ok(s) = serde_json::to_string_pretty(stats) {
        let _ = fs::write(stats_file(), s);
    }
}

/// 启动时清掉 30 天前的统计条目——时间线数组每天几百条切换记录，
/// 不清理的话 stats 文件会逐日膨胀
fn prune_stats() {
    let mut stats = read_stats();
    let Some(obj) = stats.as_object_mut() else { return };
    let cutoff = (Local::now().date_naive() - ChronoDur::days(30))
        .format("%Y-%m-%d").to_string();
    let before = obj.len();
    obj.retain(|k, _| k.as_str() >= cutoff.as_str());
    if obj.len() != before {
        save_stats(&stats);
    }
}

fn record_state_change(new_state: &str, prev_state: &str, red_start: Option<u128>) {
    let key = today_key();
    let mut stats = read_stats();
    let mut day = stats
        .get(&key)
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    let get_u = |day: &serde_json::Map<String, Value>, k: &str| -> u64 {
        day.get(k).and_then(|v| v.as_u64()).unwrap_or(0)
    };
    // 今日时间线：记录每次切换 [毫秒时间戳, 新状态]，统计页画成横向色带
    {
        let now_ms = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64;
        let mut tl = day.get("timeline").and_then(|v| v.as_array().cloned()).unwrap_or_default();
        tl.push(json!([now_ms, new_state]));
        day.insert("timeline".into(), Value::Array(tl));
    }
    if new_state == "red" {
        let c = get_u(&day, "redCount") + 1;
        day.insert("redCount".into(), json!(c));
    } else if new_state == "green" {
        let c = get_u(&day, "greenCount") + 1;
        day.insert("greenCount".into(), json!(c));
        if prev_state == "red" {
            if let Some(start) = red_start {
                let now_ms = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis();
                let dur = (now_ms.saturating_sub(start)) as u64;
                let d = get_u(&day, "redDuration") + dur;
                day.insert("redDuration".into(), json!(d));
            }
        }
    }
    stats[&key] = Value::Object(day);
    save_stats(&stats);
}

// ---- 官方 API 用量统计：扫 ~/.codex/sessions/**/*.jsonl 里的 token_count 事件 ----

#[derive(Default, Clone, Debug)]
struct TokenStats {
    calls: u32,        // token_count 事件次数 ≈ API 调用次数
    input: u64,        // 输入 token（含缓存命中）
    output: u64,       // 输出 token（含 reasoning_output_tokens）
    cache_hit: u64,    // 缓存命中（已计入 input）
    cache_create: u64, // Codex 不单列缓存写入，恒为 0（保留字段与前端结构对齐）
}

fn add_usage(s: &mut TokenStats, input: u64, output: u64, cache_read: u64, cache_create: u64) {
    s.calls += 1;
    s.input += input + cache_read + cache_create;
    s.output += output;
    s.cache_hit += cache_read;
    s.cache_create += cache_create;
}

/// 单个会话（= 一个 rollout jsonl 文件）近 7 天的用量
#[derive(Default, Clone)]
struct SessionUsage {
    title: String,   // 首条真实用户消息前 30 字（Codex 没有自动标题行）
    project: String, // cwd 末段
    stats: TokenStats,
    last: String,    // 最近活跃日期 YYYY-MM-DD
}

/// user_message 里混着环境包装/内部评审文本，挑"像人打的字"的那条做标题
fn pick_user_text(text: &str) -> Option<String> {
    let t = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.is_empty() || t.starts_with('<') { return None; }
    if t.starts_with("The following") || t.contains(">>> TRANSCRIPT") { return None; }
    let mut out: String = t.chars().take(30).collect();
    if t.chars().count() > 30 { out.push('…'); }
    Some(out)
}

/// 扫近 8 天的 Codex session 文件，返回（按日期分桶，按模型分桶，会话列表）。
/// 按 "时间戳|输入|输出" 去重：resume 会把历史行复制进新 rollout，避免重复计数。
fn collect_codex_token_usage() -> (
    std::collections::HashMap<String, TokenStats>,
    std::collections::HashMap<String, TokenStats>,
    Vec<SessionUsage>,
) {
    use std::collections::{HashMap, HashSet};
    let mut by_day: HashMap<String, TokenStats> = HashMap::new();
    let mut by_model: HashMap<String, TokenStats> = HashMap::new();
    let mut sessions: Vec<SessionUsage> = vec![];
    let mut seen: HashSet<String> = HashSet::new();
    let root = tmp_dir().join("sessions");
    if !root.exists() { return (by_day, by_model, sessions); }
    let cutoff = SystemTime::now().checked_sub(Duration::from_secs(8 * 86400));
    let week_start = (Local::now().date_naive() - ChronoDur::days(6))
        .format("%Y-%m-%d").to_string();

    let mut stack = vec![root];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() { stack.push(p); continue; }
            if p.extension().and_then(|x| x.to_str()) != Some("jsonl") { continue; }
            if let (Some(c), Ok(meta)) = (cutoff, e.metadata()) {
                if let Ok(mtime) = meta.modified() {
                    if mtime < c { continue; }
                }
            }
            let Ok(content) = fs::read_to_string(&p) else { continue };
            let mut sess = SessionUsage::default();
            let mut cur_model = String::from("unknown");
            for line in content.lines() {
                let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
                let Some(payload) = v.get("payload") else { continue };
                // cwd：session_meta / turn_context 里都有
                if sess.project.is_empty() {
                    if let Some(c) = payload.get("cwd").and_then(|c| c.as_str()) {
                        sess.project = proj_name(c);
                    }
                }
                // 当前模型：payload.model 或 payload.info.model，出现就更新
                if let Some(m) = payload.get("model").and_then(|m| m.as_str())
                    .or_else(|| payload.get("info").and_then(|i| i.get("model")).and_then(|m| m.as_str()))
                {
                    cur_model = m.to_string();
                }
                let pty = payload.get("type").and_then(|t| t.as_str());
                // 会话标题：第一条真实用户消息
                if sess.title.is_empty() && pty == Some("user_message") {
                    if let Some(t) = payload.get("message").and_then(|m| m.as_str()) {
                        if let Some(picked) = pick_user_text(t) { sess.title = picked; }
                    }
                    continue;
                }
                if pty != Some("token_count") { continue; }
                let Some(last) = payload.get("info").and_then(|i| i.get("last_token_usage")) else { continue };

                let input     = last.get("input_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
                let cached    = last.get("cached_input_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
                let output    = last.get("output_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
                let reasoning = last.get("reasoning_output_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
                if input + output + cached + reasoning == 0 { continue; }

                let Some(ts) = v.get("timestamp").and_then(|t| t.as_str()) else { continue };
                if !seen.insert(format!("{}|{}|{}", ts, input, output)) { continue; }
                let Ok(dt) = chrono::DateTime::parse_from_rfc3339(ts) else { continue };
                let key = dt.with_timezone(&Local).format("%Y-%m-%d").to_string();
                // 注意口径：input 已含缓存命中，这里传纯输入 = input - cached
                let plain_in = input.saturating_sub(cached);
                let out_all = output + reasoning;
                // 会话/模型汇总只算近 7 天窗口内的，和页面"近 7 天"口径一致
                if key.as_str() >= week_start.as_str() {
                    add_usage(&mut sess.stats, plain_in, out_all, cached, 0);
                    add_usage(by_model.entry(cur_model.clone()).or_default(), plain_in, out_all, cached, 0);
                    if key > sess.last { sess.last = key.clone(); }
                }
                add_usage(by_day.entry(key).or_default(), plain_in, out_all, cached, 0);
            }
            if sess.stats.calls > 0 { sessions.push(sess); }
        }
    }
    (by_day, by_model, sessions)
}

/// 统计页数据：近 7 天逐日用量 + 按模型/会话汇总 + 今日红绿灯计数
#[tauri::command]
fn get_usage_stats() -> String {
    let (by_day, by_model, mut sessions) = collect_codex_token_usage();

    let today = Local::now().date_naive();
    let days: Vec<Value> = (0..7).rev().map(|i| {
        let d = today - ChronoDur::days(i);
        let key = d.format("%Y-%m-%d").to_string();
        let s = by_day.get(&key).cloned().unwrap_or_default();
        json!({
            "date": key,
            "calls": s.calls, "input": s.input,
            "output": s.output, "cacheHit": s.cache_hit,
        })
    }).collect();

    let mut models: Vec<(&String, &TokenStats)> = by_model.iter().collect();
    models.sort_by(|a, b| b.1.output.cmp(&a.1.output));
    let models: Vec<Value> = models.into_iter().map(|(m, s)| {
        json!({
            "name": m, "calls": s.calls, "output": s.output,
            "input": s.input, "cacheHit": s.cache_hit, "cacheCreate": s.cache_create,
        })
    }).collect();

    sessions.sort_by(|a, b| b.stats.output.cmp(&a.stats.output));
    let sessions: Vec<Value> = sessions.iter().take(8).map(|s| json!({
        "title": s.title, "project": s.project, "last": s.last,
        "calls": s.stats.calls, "output": s.stats.output,
    })).collect();

    let lights = read_stats().get(&today_key()).cloned().unwrap_or_else(|| json!({}));
    json!({ "days": days, "models": models, "sessions": sessions, "lights": lights }).to_string()
}

// =============== Codex hooks 注入 ===============

/// Codex 的 hooks 配置标准位置：~/.codex/hooks.json
/// 跟 Claude 不同——这个文件整个就是 hooks 容器 { "hooks": {...} }。
fn codex_hooks_path() -> PathBuf {
    tmp_dir().join("hooks.json")
}

/// 我们的 hook 三元组 (event, matcher, color)
///
/// A 方案（符合交通灯标准）：
///   🟡 黄 = Codex 在思考/执行（运行中）
///   🔴 红 = 等你授权（PermissionRequest，真权限对话框）
///   🟢 绿 = 完成
///
/// 与 Claude 版的差异：
/// - 没有 AskUserQuestion → 红灯只有 red:perm 一种
/// - SessionEnd 是较新的 Codex 事件（旧版本 CLI 可能不触发，此时靠超时清理兜底）
fn hooks_spec() -> [(&'static str, Option<&'static str>, &'static str); 6] {
    [
        ("UserPromptSubmit",  None,       "yellow"),
        ("PreToolUse",        Some(".*"), "yellow"),
        ("PostToolUse",       Some(".*"), "yellow"),
        ("PermissionRequest", Some(".*"), "red:perm"),
        ("Stop",              None,       "green"),
        // 会话退出 → 删掉自己的状态文件，灯泡消失
        ("SessionEnd",        None,       "off"),
    ]
}

/// hook 统一走脚本：从 stdin 的 hook JSON 里抽 session_id/cwd/tool_name，
/// 按会话写 ~/.codex/codex_lights/<session_id>，多个 Codex 互不覆盖。
/// bash 版（macOS/Linux/Git Bash）：
const HOOK_SCRIPT_SH: &str = r#"#!/bin/sh
# Codex 红绿灯 hook（由 app 自动生成，勿手改——启动时会覆盖）
# 用法: codex_light_hook.sh <red:perm|yellow|green|off>
# 写入格式: 颜色|cwd|工具名；off = 会话退出，删文件
color="$1"
dir="$HOME/.codex/codex_lights"
mkdir -p "$dir"
input=$(cat)
sid=$(printf '%s' "$input" | sed -n 's/.*"session_id"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p')
cwd=$(printf '%s' "$input" | sed -n 's/.*"cwd"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p')
tool=$(printf '%s' "$input" | sed -n 's/.*"tool_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p')
mode=$(printf '%s' "$input" | sed -n 's/.*"permission_mode"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p')
[ -n "$sid" ] || sid="default"
# 自动允许模式（非 default）下 PermissionRequest 不会真弹窗给你 → 当黄灯（在干活），不闪红
case "$color" in
  red*) if [ -n "$mode" ] && [ "$mode" != "default" ]; then color="yellow"; fi ;;
esac
if [ "$color" = "off" ]; then
  rm -f "$dir/$sid"
else
  printf '%s|%s|%s' "$color" "$cwd" "$tool" > "$dir/$sid"
fi
"#;

/// PowerShell 版（Windows 上 Codex 用 cmd 执行 command_windows，
/// 批处理没法体面地解析 stdin JSON，转交给 powershell）。
/// 注释保持 ASCII：无 BOM 的 .ps1 在 Windows PowerShell 5.1 下按 ANSI 解析。
const HOOK_SCRIPT_PS1: &str = r#"# codex traffic light hook (auto-generated, do not edit - overwritten on app start)
# usage: codex_light_hook.ps1 <red:perm|yellow|green|off>  (off = session ended, remove file)
param([string]$color)
$dir = Join-Path $env:USERPROFILE ".codex\codex_lights"
New-Item -ItemType Directory -Force -Path $dir | Out-Null
# force UTF-8: console default codepage (GBK on zh-CN Windows) would garble Chinese cwd
$raw = [IO.StreamReader]::new([Console]::OpenStandardInput(), [Text.Encoding]::UTF8).ReadToEnd()
$sid = "default"; $cwd = ""; $tool = ""; $mode = ""
try {
  $j = $raw | ConvertFrom-Json
  if ($j.session_id) { $sid = $j.session_id }
  if ($j.cwd) { $cwd = $j.cwd }
  if ($j.tool_name) { $tool = $j.tool_name }
  if ($j.permission_mode) { $mode = $j.permission_mode }
} catch {}
# auto-approve modes (non-default): permission request won't actually prompt you -> keep yellow
if (($color -like "red*") -and ($mode -ne "") -and ($mode -ne "default")) { $color = "yellow" }
$file = Join-Path $dir $sid
if ($color -eq "off") {
  Remove-Item -Force $file -ErrorAction SilentlyContinue
} else {
  [IO.File]::WriteAllText($file, "$color|$cwd|$tool")
}
"#;

fn write_hook_scripts() {
    let _ = fs::create_dir_all(tmp_dir());
    let _ = fs::create_dir_all(lights_dir());
    let _ = fs::write(hook_script_sh(), HOOK_SCRIPT_SH);
    let _ = fs::write(hook_script_ps1(), HOOK_SCRIPT_PS1);
}

fn state_cmd_bash(color: &str) -> String {
    format!(r#"sh "$HOME/.codex/codex_light_hook.sh" {}"#, color)
}

fn state_cmd_windows(color: &str) -> String {
    format!(
        r#"cmd /c powershell -NoProfile -ExecutionPolicy Bypass -File "%USERPROFILE%\.codex\codex_light_hook.ps1" {}"#,
        color
    )
}

/// 构造单条 hook entry（bash 命令 + Windows 命令覆盖）
fn build_hook_entry(matcher: Option<&str>, color: &str) -> Value {
    let mut entry = json!({
        "hooks": [{
            "type": "command",
            "command": state_cmd_bash(color),
            "command_windows": state_cmd_windows(color)
        }]
    });
    if let Some(m) = matcher { entry["matcher"] = json!(m); }
    entry
}

/// hook 命令的魔法字符串：新版走脚本，旧版是 echo 直写状态文件
fn is_codex_cmd(c: &str) -> bool {
    c.contains("codex_light_hook") || c.contains("codex_traffic_light_state")
}

/// 检查某个事件下是否已经有任意含红绿灯魔法字符串的 hook
/// 同时检查 command 和 command_windows 两个字段
fn has_codex_hook(arr: &[Value]) -> bool {
    arr.iter().any(|h| {
        h.get("hooks").and_then(|h| h.as_array()).map_or(false, |inner| {
            inner.iter().any(|hh| {
                let chk = |key: &str| -> bool {
                    hh.get(key).and_then(|c| c.as_str()).map_or(false, is_codex_cmd)
                };
                chk("command") || chk("command_windows")
            })
        })
    })
}

/// 启动时调用：纯增量注入。只在某事件 *完全没有* 红绿灯 hook 时才加。
/// 例外：检测到旧版 echo 直写、或脚本版但还没有 red:perm 细分时做一次性升级。
/// ⚠️ Codex 对 hook 按哈希记录信任——任何改写后都需要用户在 CLI 里跑 /hooks 重新信任。
fn setup_codex_hooks() -> PathBuf {
    let path = codex_hooks_path();
    if fs::read_to_string(&path).map_or(false, |s| {
        s.contains("codex_traffic_light_state")
            || (s.contains("codex_light_hook") && !s.contains("red:perm"))
    }) {
        return rewrite_codex_hooks();
    }

    let mut root: Value = match fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()) {
        Some(v) if v.is_object() => v,
        _ => json!({}),
    };
    if !root.get("hooks").map(|h| h.is_object()).unwrap_or(false) {
        root["hooks"] = json!({});
    }

    let mut changed = false;
    {
        let hooks = root["hooks"].as_object_mut().unwrap();
        for (event, matcher, color) in hooks_spec().iter() {
            let already = hooks.get(*event).and_then(|v| v.as_array())
                .map_or(false, |arr| has_codex_hook(arr));
            if already { continue; }

            hooks.entry(event.to_string())
                .or_insert_with(|| json!([]))
                .as_array_mut().unwrap()
                .push(build_hook_entry(*matcher, color));
            changed = true;
        }
    }

    if changed {
        if let Some(parent) = path.parent() { let _ = fs::create_dir_all(parent); }
        if let Ok(s) = serde_json::to_string_pretty(&root) {
            let _ = fs::write(&path, s);
        }
    }
    path
}

/// 用户主动点"重新写入配置"时调用：先清掉所有红绿灯相关 hook，再写一份新的。
fn rewrite_codex_hooks() -> PathBuf {
    let path = codex_hooks_path();
    let events_to_clean = ["UserPromptSubmit", "Stop", "PreToolUse", "PostToolUse",
                           "PermissionRequest", "SubagentStop", "SessionStart", "SessionEnd"];

    let mut root: Value = match fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()) {
        Some(v) if v.is_object() => v,
        _ => json!({}),
    };
    if !root.get("hooks").map(|h| h.is_object()).unwrap_or(false) {
        root["hooks"] = json!({});
    }

    {
        let hooks = root["hooks"].as_object_mut().unwrap();
        for event in events_to_clean.iter() {
            if let Some(arr) = hooks.get(*event).and_then(|v| v.as_array()).cloned() {
                let filtered: Vec<Value> = arr.into_iter().filter(|h| {
                    !has_codex_hook(&[h.clone()])
                }).collect();
                if filtered.is_empty() { hooks.remove(*event); }
                else { hooks.insert(event.to_string(), Value::Array(filtered)); }
            }
        }
        for (event, matcher, color) in hooks_spec().iter() {
            hooks.entry(event.to_string())
                .or_insert_with(|| json!([]))
                .as_array_mut().unwrap()
                .push(build_hook_entry(*matcher, color));
        }
    }

    if let Some(parent) = path.parent() { let _ = fs::create_dir_all(parent); }
    if let Ok(s) = serde_json::to_string_pretty(&root) {
        let _ = fs::write(&path, s);
    }
    path
}

// =============== IPC 命令 ===============

#[tauri::command] fn get_theme() -> String { read_theme() }

#[tauri::command]
fn set_theme(app: AppHandle, theme: String) {
    let _ = fs::write(theme_file(), &theme);
    let _ = app.emit("theme-change", &theme);
}

#[tauri::command] fn get_style() -> String { read_style() }

#[tauri::command]
fn set_style(app: AppHandle, style: String) {
    let _ = fs::write(style_file(), &style);
    let _ = app.emit("style-change", &style);
    update_tray_menu(&app);
}

#[tauri::command] fn get_orient() -> String { read_orient() }

#[tauri::command]
fn set_orient(app: AppHandle, orient: String) {
    let _ = fs::write(orient_file(), &orient);
    let _ = app.emit("orient-change", &orient);
}

#[tauri::command] fn get_size() -> String { read_size() }

#[tauri::command]
fn set_size(app: AppHandle, size: String) {
    let _ = fs::write(size_file(), &size);
    let _ = app.emit("size-change", &size);
}

#[tauri::command] fn get_mute() -> bool { read_mute() }

#[tauri::command]
fn set_mute(muted: bool) {
    let _ = fs::write(mute_file(), if muted { "true" } else { "false" });
}

#[tauri::command]
fn set_state(state: String) { let _ = fs::write(state_file(), state); }

// =============== 多会话状态 ===============

fn is_color(s: &str) -> bool { matches!(s, "red" | "yellow" | "green") }

/// 一个会话灯泡：id、颜色、红灯原因（"perm"/""）、项目路径、正在跑的工具、状态持续秒数
type SessionEntry = (String, String, String, String, String, u64);

/// 红灯防抖窗口（毫秒）：PermissionRequest 在 guardian/用户审批之前就触发写红，
/// 自动放行时这抹红会持续到该命令执行完、下一个 PostToolUse 写黄为止。
/// 红写入不满这个时长时先当黄灯，撑过窗口还是红才确认。这是给"手动审批"用户的
/// 轻量平滑（滤掉偶发的信任命令自动放行）；纯自动审批用户请用托盘的"自动审批模式"
/// 开关（read_noperm），那个才是彻底关掉授权红灯的正解。
const RED_DEBOUNCE_MS: u128 = 3000;

/// 扫 codex_lights/ 目录，每个文件一个会话。
/// 文件内容 "颜色|cwd|工具名"，颜色可带原因后缀（red:perm）。
/// 会话退出由 SessionEnd hook 删文件；旧版 Codex CLI 不触发该事件时
/// 靠超时清理兜底：绿灯（已完成）2 小时后清掉，其余状态 24 小时。
fn scan_sessions() -> Vec<SessionEntry> {
    let mut v: Vec<(SessionEntry, SystemTime)> = vec![];
    let now = SystemTime::now();
    // 自动审批模式：整轮扫描只读一次开关，红灯全部当黄
    let noperm = read_noperm();
    if let Ok(rd) = fs::read_dir(lights_dir()) {
        for e in rd.flatten() {
            let p = e.path();
            if !p.is_file() { continue; }
            let meta = e.metadata().ok();
            let mtime = meta.as_ref().and_then(|m| m.modified().ok()).unwrap_or(now);
            let dur = now.duration_since(mtime).unwrap_or_default();
            let age = dur.as_secs();
            if age > 24 * 3600 {
                let _ = fs::remove_file(&p);
                continue;
            }
            let Some(s) = read_str(&p) else { continue };
            let mut it = s.splitn(3, '|');
            let colort = it.next().unwrap_or("");
            let cwd    = it.next().unwrap_or("");
            let tool   = it.next().unwrap_or("");
            let (mut color, mut reason) = {
                let (c, r) = colort.split_once(':').unwrap_or((colort, ""));
                (c.to_string(), r.to_string())
            };
            if !is_color(&color) { continue; }
            // 自动审批模式 → 红灯彻底不出现（授权红灯对纯自动审批用户无意义）；
            // 否则用防抖：刚写入不满 RED_DEBOUNCE_MS 的红先当黄，滤掉自动放行的红闪
            if color == "red" && (noperm || dur.as_millis() < RED_DEBOUNCE_MS) {
                color = "yellow".to_string();
                reason.clear();
            }
            // 无 SessionEnd 的替代：完成 2 小时后的灯泡自动消失
            if color == "green" && age > 2 * 3600 {
                let _ = fs::remove_file(&p);
                continue;
            }
            let created = meta.and_then(|m| m.created().ok()).unwrap_or(mtime);
            v.push((
                (
                    e.file_name().to_string_lossy().into_owned(),
                    color,
                    reason,
                    cwd.to_string(),
                    tool.to_string(),
                    age,
                ),
                created,
            ));
        }
    }
    v.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.0.cmp(&b.0.0)));
    v.into_iter().map(|(entry, _)| entry).collect()
}

/// 黄灯超过这个秒数没有任何 hook 心跳 → 疑似卡死（终端挂了/断网），前端显示灰灯。
/// Codex 的 hook 不拦截所有工具（unified_exec 长命令、WebSearch 等没有心跳），
/// 阈值放宽到 30 分钟，避免长任务被误判；红灯等人是合理的长时间静止，不算。
const STALL_SECS: u64 = 1800;

fn is_stalled(color: &str, age: u64) -> bool {
    color == "yellow" && age > STALL_SECS
}

/// 变化检测指纹（托盘用）：不含时长本身（每秒都在变），含"是否疑似卡死"；
/// 也不含工具名——工具几秒换一个，不值得为它重建托盘菜单
fn sessions_key(v: &[SessionEntry]) -> String {
    v.iter()
        .map(|(id, c, r, w, _, a)| format!("{}|{}|{}|{}|{}", id, c, r, w, is_stalled(c, *a)))
        .collect::<Vec<_>>().join("\n")
}

/// 完整指纹（前端事件用）：额外含工具名，黄灯 tooltip 的"正在跑 X"要跟得上
fn sessions_key_full(v: &[SessionEntry]) -> String {
    v.iter()
        .map(|(id, c, r, w, t, a)| format!("{}|{}|{}|{}|{}|{}", id, c, r, w, t, is_stalled(c, *a)))
        .collect::<Vec<_>>().join("\n")
}

/// 聚合规则：红 > 黄 > 绿 —— 灯回答的是"有没有哪个 Codex 需要我"
fn aggregate(sessions: &[SessionEntry]) -> Option<String> {
    for want in ["red", "yellow", "green"] {
        if sessions.iter().any(|(_, c, _, _, _, _)| c.as_str() == want) { return Some(want.into()); }
    }
    None
}

/// 红灯原因 → 展示文案
fn red_state_text(color: &str, reason: &str) -> &'static str {
    match (color, reason) {
        ("red", "perm") => "等你授权",
        ("red", _)      => "等你回应",
        ("yellow", _)   => "运行中",
        _               => "已完成",
    }
}

/// 无会话文件时的回退：旧单文件（托盘测试灯效 / 未升级的旧 hooks）。
/// 忽略 24h 前的陈旧值，避免上古残留的 red 把灯永远卡红。
fn legacy_state() -> Option<String> {
    let p = state_file();
    let fresh = fs::metadata(&p).ok()
        .and_then(|m| m.modified().ok())
        .and_then(|mt| SystemTime::now().duration_since(mt).ok())
        .map_or(false, |d| d.as_secs() <= 24 * 3600);
    if fresh { read_str(&p).filter(|s| is_color(s)) } else { None }
}

fn current_aggregate() -> String {
    let sessions = scan_sessions();
    aggregate(&sessions)
        .or_else(legacy_state)
        .unwrap_or_else(|| "green".into())
}

fn sessions_json(v: &[SessionEntry]) -> String {
    let arr: Vec<Value> = v.iter()
        .map(|(id, c, r, w, t, a)| json!({
            "id": id, "color": c, "reason": r, "cwd": w, "tool": t, "age": a,
            "stalled": is_stalled(c, *a),
            "title": session_title(id),
        }))
        .collect();
    serde_json::to_string(&arr).unwrap_or_else(|_| "[]".into())
}

#[tauri::command]
fn get_sessions() -> String { sessions_json(&scan_sessions()) }

#[tauri::command]
fn get_state() -> String { current_aggregate() }

#[tauri::command]
fn focus_app(app: AppHandle) {
    if let Some(w) = app.get_webview_window("main") { let _ = w.set_focus(); }
}

/// 手动启动窗口拖动，替代 CSS 的 -webkit-app-region: drag
/// 主要好处：右键不再被 Windows 当标题栏处理、不弹系统菜单
#[tauri::command]
fn start_drag(app: AppHandle) {
    if let Some(w) = app.get_webview_window("main") { let _ = w.start_dragging(); }
}

#[tauri::command]
fn set_window_size(app: AppHandle, w: u32, h: u32) {
    if let Some(win) = app.get_webview_window("main") {
        // 必须用 LogicalSize：tauri.conf.json 里 width/height 是逻辑像素，
        // 用 PhysicalSize 会在高 DPI 屏（笔记本 125%/150%）上把窗口缩小
        let _ = win.set_size(LogicalSize::new(w, h));
        // 尺寸/朝向变化可能把窗口撑出屏幕（尤其横屏、放大时），钳回当前显示器内
        if let (Ok(pos), Ok(Some(mon)), Ok(scale)) =
            (win.outer_position(), win.current_monitor(), win.scale_factor())
        {
            let win_w = (w as f64 * scale).ceil() as i32;
            let win_h = (h as f64 * scale).ceil() as i32;
            let mp = mon.position();
            let ms = mon.size();
            let max_x = mp.x + ms.width as i32 - win_w - 4;
            let max_y = mp.y + ms.height as i32 - win_h - 4;
            let nx = pos.x.min(max_x).max(mp.x + 4);
            let ny = pos.y.min(max_y).max(mp.y + 4);
            if nx != pos.x || ny != pos.y {
                let _ = win.set_position(PhysicalPosition::new(nx, ny));
                write_pos(nx, ny);
            }
        }
    }
}

#[tauri::command] fn quit(app: AppHandle) { app.exit(0); }

// =============== 托盘菜单 ===============

/// cwd 末段作为项目名（hook 写入的是 JSON 里的原始路径，反斜杠可能是双写的）
fn proj_name(cwd: &str) -> String {
    cwd.split(['\\', '/']).filter(|s| !s.is_empty()).last().unwrap_or("").to_string()
}

/// 会话标题：Codex 没有自动标题行，用 rollout 里第一条真实用户消息前 30 字。
/// 文件按 sessions/YYYY/MM/DD/rollout-*-<session_id>.jsonl 存放，按文件名匹配；
/// 只读开头 64KB（首条用户消息在头部），大文件不整读。
fn session_title(session_id: &str) -> String {
    read_session_title(session_id).unwrap_or_default()
}

fn find_session_file(session_id: &str) -> Option<PathBuf> {
    let root = tmp_dir().join("sessions");
    let suffix = format!("{}.jsonl", session_id);
    let mut stack = vec![root];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() { stack.push(p); continue; }
            if p.file_name().and_then(|n| n.to_str()).map_or(false, |n| n.ends_with(&suffix)) {
                return Some(p);
            }
        }
    }
    None
}

fn read_session_title(session_id: &str) -> Option<String> {
    use std::io::Read;
    let path = find_session_file(session_id)?;
    let mut head = Vec::new();
    fs::File::open(&path).ok()?.take(64 * 1024).read_to_end(&mut head).ok()?;
    let head = String::from_utf8_lossy(&head);
    for line in head.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        let Some(payload) = v.get("payload") else { continue };
        if payload.get("type").and_then(|t| t.as_str()) != Some("user_message") { continue; }
        if let Some(t) = payload.get("message").and_then(|m| m.as_str()) {
            if let Some(picked) = pick_user_text(t) { return Some(picked); }
        }
    }
    None
}

/// 项目地址的展示形式：还原 JSON 双写的反斜杠，home 目录缩写成 ~
fn fmt_cwd(cwd: &str) -> String {
    let s = cwd.replace(r"\\", r"\");
    let h = home().display().to_string();
    if !h.is_empty() && s.starts_with(&h) {
        format!("~{}", &s[h.len()..])
    } else { s }
}

/// 托盘菜单。主题/横竖屏/尺寸已由齿轮面板覆盖，这里不再重复；
/// 手动切灯在多会话下会被聚合色盖掉，改成一键跑完整测试序列。
fn build_tray_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let style_label = if read_style() == "single" { "切换到三灯样式" } else { "切换到单灯样式" };
    let mut b = MenuBuilder::new(app);

    // 有新版时置顶显示更新入口
    if let Some(tag) = latest_version().lock().ok().and_then(|l| l.clone()) {
        b = b.text("update:open", format!("⬆  发现新版 {}（点击下载）", tag)).separator();
    }

    // 活动会话列表：主行只放「颜色 + 会话名」，悬停展开子菜单看详情（状态/路径）；
    // "移除灯泡"也在子菜单里，避免误点主行直接删掉
    let sessions = scan_sessions();
    if !sessions.is_empty() {
        for (id, color, reason, cwd, tool, age) in &sessions {
            let stalled = is_stalled(color, *age);
            let emoji = if stalled { "⚪" }
                else { match color.as_str() { "red" => "🔴", "yellow" => "🟡", _ => "🟢" } };
            let state_txt = if stalled { "疑似卡死（30 分钟无心跳）".to_string() }
                else if color == "yellow" && !tool.is_empty() { format!("运行中 · {}", tool) }
                else { red_state_text(color, reason).to_string() };
            // 会话名 = 首条用户消息摘要；没有时退回项目文件夹名 / id 前 8 位
            let mut name = session_title(id);
            if name.is_empty() { name = proj_name(cwd); }
            if name.is_empty() { name = format!("会话 {}", &id[..id.len().min(8)]); }
            if name.chars().count() > 24 {
                name = name.chars().take(24).collect::<String>() + "…";
            }

            let state = MenuItemBuilder::with_id(format!("noop:state:{}", id), format!("状态：{}", state_txt))
                .enabled(false).build(app)?;
            let path_txt = if cwd.is_empty() { "未知".to_string() } else { fmt_cwd(cwd) };
            let path = MenuItemBuilder::with_id(format!("noop:path:{}", id), format!("路径：{}", path_txt))
                .enabled(false).build(app)?;
            let focus = MenuItemBuilder::with_id(format!("focus:{}", id), "打开所在窗口")
                .build(app)?;
            let remove = MenuItemBuilder::with_id(format!("session:{}", id), "移除此灯泡")
                .build(app)?;
            let sub = SubmenuBuilder::new(app, format!("{}  {}", emoji, name))
                .item(&state)
                .item(&path)
                .separator()
                .item(&focus)
                .item(&remove)
                .build()?;
            b = b.item(&sub);
        }
        b = b.separator();
    }

    b = b.text("light:test", "🚦  测试灯效");
    if sessions.len() > 1 {
        // 多会话：一盏灯代表一个会话，单/三灯样式切换不生效，放禁用说明代替
        let hint = MenuItemBuilder::with_id("style:hint", "多会话中 · 仅支持单灯模式（一盏灯一个会话）")
            .enabled(false)
            .build(app)?;
        b = b.item(&hint);
    } else {
        b = b.text("style:toggle", style_label);
    }
    let noperm_label = if read_noperm() {
        "✓ 自动审批模式（授权红灯已关）"
    } else {
        "自动审批模式（关掉授权红灯）"
    };
    b.text("noperm:toggle", noperm_label)
        .separator()
        .text("config:view",    "查看配置路径")
        .text("config:rewrite", "重新写入配置")
        .text("config:copy",    "复制手动配置")
        .text("push:settings",  "手机推送设置")
        .separator()
        .text("report:week",   "使用统计")
        .text("window:reset",  "重置窗口位置")
        .separator()
        .text("help:usage",    "使用说明")
        .separator()
        .text("quit",          "退出")
        .build()
}

fn update_tray_menu(app: &AppHandle) {
    if let Some(tray) = app.tray_by_id("main") {
        if let Ok(menu) = build_tray_menu(app) {
            let _ = tray.set_menu(Some(menu));
        }
    }
}

// =============== 窗口位置持久化 ===============

fn read_pos() -> Option<(i32, i32)> {
    let s = fs::read_to_string(pos_file()).ok()?;
    let parts: Vec<&str> = s.trim().split(',').collect();
    if parts.len() != 2 { return None; }
    let x: i32 = parts[0].parse().ok()?;
    let y: i32 = parts[1].parse().ok()?;
    // 拒绝离谱坐标（Windows 最小化标记 -32000，或多屏负值过大）
    if x < -10000 || y < -10000 || x > 20000 || y > 20000 { return None; }
    Some((x, y))
}

fn write_pos(x: i32, y: i32) {
    let _ = fs::write(pos_file(), format!("{},{}", x, y));
}

/// 主显示器右上角，作为兜底/重置目标。
/// 按 DPI 缩放因子算窗口实际像素宽，避免 150%/175% 屏幕上跑出可见区。
fn default_window_pos(win: &tauri::WebviewWindow) -> (i32, i32) {
    if let Ok(Some(m)) = win.primary_monitor() {
        let pos = m.position();
        let size = m.size();
        let scale = win.scale_factor().unwrap_or(1.0);
        // 用窗口实际物理宽（随尺寸/朝向变化），右侧再留 20 物理像素余量；
        // 拿不到就退回旧的 76 逻辑宽估算
        let win_w_physical = win
            .outer_size()
            .map(|s| s.width as i32)
            .unwrap_or_else(|_| (76.0 * scale).ceil() as i32);
        let x = pos.x + size.width as i32 - win_w_physical - 20;
        let y = pos.y + 60;
        return (x, y);
    }
    (1800, 60)
}

/// 检查 (x, y) 是否落在任何一块当前可见的显示器内（多屏拔了后用来过滤无效位置）
fn pos_on_any_monitor(win: &tauri::WebviewWindow, x: i32, y: i32) -> bool {
    win.available_monitors().ok().map_or(false, |monitors| {
        monitors.iter().any(|m| {
            let pos = m.position();
            let size = m.size();
            // 容忍少量边界偏差，但要求至少 50 像素落在显示器范围内
            x >= pos.x - 10 && x < pos.x + size.width as i32 - 50 &&
            y >= pos.y - 10 && y < pos.y + size.height as i32 - 50
        })
    })
}

// =============== 会话窗口定位 ===============

/// 按标题子串找可见顶层窗口并拉到前台。两轮匹配：
/// 第一轮要求标题同时含项目名和编辑器/终端特征词（优先命中 VS Code / 终端），
/// 第二轮放宽为只含项目名（文件管理器等也接受，聊胜于无）。
#[cfg(windows)]
fn focus_window_by_title(needle: &str) -> bool {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextW, IsIconic, IsWindowVisible,
        SetForegroundWindow, ShowWindow, SW_RESTORE,
    };

    struct Search {
        needle: String,
        strict: bool,
        found: HWND,
    }
    const EDITOR_HINTS: [&str; 6] =
        ["visual studio code", "terminal", "powershell", "cmd", "wezterm", "alacritty"];

    unsafe extern "system" fn cb(hwnd: HWND, lp: LPARAM) -> BOOL {
        let s = &mut *(lp as *mut Search);
        if IsWindowVisible(hwnd) == 0 { return 1; }
        let mut buf = [0u16; 512];
        let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if n <= 0 { return 1; }
        let title = String::from_utf16_lossy(&buf[..n as usize]).to_lowercase();
        if !title.contains(&s.needle) { return 1; }
        if s.strict && !EDITOR_HINTS.iter().any(|h| title.contains(h)) { return 1; }
        s.found = hwnd;
        0 // 找到即停
    }

    for strict in [true, false] {
        let mut search = Search {
            needle: needle.to_lowercase(),
            strict,
            found: std::ptr::null_mut(),
        };
        unsafe {
            EnumWindows(Some(cb), &mut search as *mut Search as LPARAM);
            if !search.found.is_null() {
                if IsIconic(search.found) != 0 {
                    let _ = ShowWindow(search.found, SW_RESTORE);
                }
                let _ = SetForegroundWindow(search.found);
                return true;
            }
        }
    }
    false
}

/// 把会话所在的编辑器/终端窗口拉到前台（按项目文件夹名匹配窗口标题）
#[tauri::command]
fn focus_session(cwd: String) {
    let name = proj_name(&cwd);
    if name.is_empty() { return; }
    #[cfg(windows)]
    { let _ = focus_window_by_title(&name); }
    #[cfg(not(windows))]
    { let _ = name; }
}

/// 手机推送设置窗口：已开着就聚焦，否则新建
fn open_push_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("push") {
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    let _ = tauri::WebviewWindowBuilder::new(app, "push", tauri::WebviewUrl::App("push.html".into()))
        .title("手机推送设置")
        .inner_size(420.0, 640.0)
        .resizable(false)
        .maximizable(false)
        .build();
}

/// 使用统计独立窗口：已开着就聚焦，否则新建（关掉即销毁，数据每次打开现算）
fn open_stats_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("stats") {
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    let _ = tauri::WebviewWindowBuilder::new(app, "stats", tauri::WebviewUrl::App("stats.html".into()))
        .title("使用统计")
        .inner_size(420.0, 680.0)
        .resizable(false)
        .maximizable(false)
        .build();
}

// =============== 托盘事件处理 ===============

fn handle_tray_event(app: &AppHandle, id: &str) {
    match id {
        // 红→黄→绿走一遍，测灯效和声音。
        // 注意：有活动会话时聚合色优先，测试写的旧单文件不可见（本来就只该在空闲时测）
        "light:test" => {
            std::thread::spawn(|| {
                for c in ["red", "yellow", "green"] {
                    let _ = fs::write(state_file(), c);
                    std::thread::sleep(Duration::from_millis(1800));
                }
            });
        }
        "style:toggle" => {
            let next = if read_style() == "single" { "triple" } else { "single" };
            let _ = fs::write(style_file(), next);
            let _ = app.emit("style-change", next);
            update_tray_menu(app);
        }
        "noperm:toggle" => {
            let next = if read_noperm() { "false" } else { "true" };
            let _ = fs::write(noperm_file(), next);
            update_tray_menu(app);
        }
        "config:view" => {
            let p = codex_hooks_path();
            let s = p.display().to_string();
            let app2 = app.clone();
            let s2 = s.clone();
            app.dialog()
                .message(format!(
                    "Hooks 已写入以下文件：\n{}\n\n⚠️ Codex 首次加载新 hook 需要你手动信任：\n在 Codex CLI 里运行 /hooks 命令，找到红绿灯相关条目并按提示信任。\n之后红绿灯才会跟随状态变化。",
                    s
                ))
                .title("Codex 红绿灯 — 配置路径")
                .kind(MessageDialogKind::Info)
                .buttons(MessageDialogButtons::OkCancelCustom("打开文件".into(), "关闭".into()))
                .show(move |ok| {
                    if ok { let _ = app2.opener().open_path(s2, None::<&str>); }
                });
        }
        "config:rewrite" => {
            let p = rewrite_codex_hooks();
            update_tray_menu(app);
            app.dialog()
                .message(format!(
                    "配置已重新写入\n{}\n\n⚠️ 改动了 hook 命令意味着 Codex 之前的信任已失效，需要在 Codex CLI 里跑一次 /hooks 重新信任。",
                    p.display()
                ))
                .title("Codex 红绿灯")
                .kind(MessageDialogKind::Info)
                .show(|_| {});
        }
        "config:copy" => {
            // 构造完整 hooks.json 片段：顶层 { "hooks": {...} }，正好就是
            // Codex 期待的 ~/.codex/hooks.json 内容，可直接替换
            let mut hooks_obj = serde_json::Map::new();
            for (event, matcher, color) in hooks_spec().iter() {
                hooks_obj.insert(event.to_string(), json!([build_hook_entry(*matcher, color)]));
            }
            let snippet_json = json!({ "hooks": Value::Object(hooks_obj) });
            let snippet = serde_json::to_string_pretty(&snippet_json).unwrap_or_default();

            let _ = app.clipboard().write_text(snippet);
            let p = codex_hooks_path();
            let s = p.display().to_string();
            let app2 = app.clone();
            let s2 = s.clone();
            app.dialog()
                .message(format!(
                    "已复制完整 hooks.json 内容到剪贴板。\n\n用法：把整个内容粘贴到 ~/.codex/hooks.json（覆盖原文件）。然后在 Codex CLI 跑 /hooks 信任红绿灯相关条目。\n\n配置文件路径：{}",
                    s
                ))
                .title("Codex 红绿灯")
                .kind(MessageDialogKind::Info)
                .buttons(MessageDialogButtons::OkCancelCustom("打开配置文件".into(), "关闭".into()))
                .show(move |ok| {
                    if ok { let _ = app2.opener().open_path(s2, None::<&str>); }
                });
        }
        "update:open" => {
            let url = format!("https://github.com/{}/releases/latest", UPDATE_REPO);
            let _ = app.opener().open_url(url, None::<&str>);
        }
        "push:settings" => open_push_window(app),
        "report:week" => open_stats_window(app),
        "window:reset" => {
            if let Some(win) = app.get_webview_window("main") {
                let (x, y) = default_window_pos(&win);
                let _ = win.set_position(PhysicalPosition::new(x, y));
                write_pos(x, y);
            }
        }
        "help:usage" => {
            app.dialog()
                .message(
                    "【第一次使用：信任 Hooks（必做，否则灯不会动）】\n\
                    本程序启动时已自动写好全部配置（~/.codex/hooks.json 和两个脚本），\n\
                    你不需要手工配任何东西，但 Codex 出于安全要求必须由你信任一次：\n\
                    1. 终端打开 Codex CLI：codex\n\
                    2. 输入 /hooks 回车\n\
                    3. 会列出 5~6 条红绿灯 hook（UserPromptSubmit / PreToolUse /\n\
                    PostToolUse / PermissionRequest / Stop，新版另有 SessionEnd），标记为待审查\n\
                    4. 逐条选 Trust（信任）\n\
                    5. 随便给 Codex 发一句话 → 灯变黄即成功\n\n\
                    【什么时候需要重新信任】\n\
                    hook 命令内容一变，旧信任就作废。只有两种情况会变：\n\
                    · 升级了红绿灯新版本（hook 脚本调用方式改了）\n\
                    · 你点了托盘的 \"重新写入配置\"\n\
                    日常使用、重启电脑、多开会话都不需要重新信任。\n\n\
                    【灯的含义】\n\
                    🟡 黄 = 运行中（思考/执行工具，悬停灯泡看正在跑什么）\n\
                    🔴 红 = 等你授权（权限对话框出现；2/5 分钟没处理会再次语音提醒）\n\
                    🟢 绿 = 已完成\n\
                    ⚪ 灰 = 疑似卡死（黄灯 30 分钟无心跳；长任务也可能仍在跑）\n\n\
                    【多会话】\n\
                    同时开 N 个 Codex 终端就有 N 盏灯，各显各的状态。\n\
                    悬停灯泡：看会话名、路径、状态；右键灯泡：跳回它所在的\n\
                    VS Code / 终端窗口。托盘右键也有会话列表（悬停展开详情，\n\
                    可打开所在窗口 / 移除灯泡）。新版 Codex 关终端灯泡自动消失\n\
                    （SessionEnd 事件）；不支持该事件的版本，完成的灯泡 2 小时后超时消失，\n\
                    也可随时手动移除。\n\n\
                    【日常操作】\n\
                    · 左键按住灯壳任意处拖动窗口，位置自动记忆\n\
                    · 右下角 ⚙ 齿轮：静音 / 深浅主题 / 横竖屏 / 尺寸（小中大）\n\
                    · 托盘 \"手机推送设置\"：红灯超时等事件推送到手机（Bark/ntfy 等）\n\
                    · 托盘 \"使用统计\"：近 7 天 token 用量 / 会话排行 / 今日时间线\n\
                    · 托盘 \"测试灯效\"：红→黄→绿走一遍，测灯和语音\n\n\
                    【自动审批总闪红灯？分两档看】\n\
                    · \"完全访问权限\"档：已自动识别，授权红灯永不出现，无需任何设置。\n\
                    · \"替我审批\"档：安全操作闪假红、风险操作是真红，Codex 在 hook 层面\n\
                    不区分二者。默认用防抖（红持续不满 3 秒当黄）滤掉安全操作的假红、\n\
                    保留风险操作的真红；若连风险提醒也不想要，托盘勾 \"自动审批模式\"\n\
                    彻底关掉授权红灯。\n\n\
                    【灯不动？按顺序排查】\n\
                    1. Codex 里跑 /hooks，确认列出的红绿灯 hook 都是已信任（Trusted）状态\n\
                    2. 给 Codex 发句话后，看 ~/.codex/codex_lights/ 里有没有\n\
                    出现以会话 id 命名的文件——没有 = hook 没执行，回到第 1 步\n\
                    3. 还不行就点托盘 \"重新写入配置\"，再 /hooks 信任一次\n\
                    4. 依旧不行：\"查看配置路径\" 打开 hooks.json 截图反馈"
                )
                .title("Codex 红绿灯 — 使用说明")
                .kind(MessageDialogKind::Info)
                .show(|_| {});
        }
        "quit" => app.exit(0),
        // 点击会话条目 → 移除它的状态文件（清掉卡死的灯泡；活会话会自动回来）
        id if id.starts_with("session:") => {
            let _ = fs::remove_file(lights_dir().join(&id["session:".len()..]));
            update_tray_menu(app);
        }
        // 打开会话所在的编辑器/终端窗口（cwd 从会话状态文件"颜色|cwd|工具"里取）
        id if id.starts_with("focus:") => {
            let sid = &id["focus:".len()..];
            if let Some(s) = read_str(&lights_dir().join(sid)) {
                if let Some(cwd) = s.split('|').nth(1) {
                    focus_session(cwd.to_string());
                }
            }
        }
        _ => {}
    }
}

// =============== main ===============

fn main() {
    // 先落 hook 脚本（hooks 配置引用它），再注入 hooks（含旧版 echo 直写的一次性升级）
    write_hook_scripts();
    let _ = setup_codex_hooks();
    prune_stats();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            get_theme, set_theme, get_style, set_style,
            get_orient, set_orient, get_size, set_size,
            get_mute, set_mute, get_state, set_state, get_sessions, get_usage_stats,
            get_push_config, set_push_config, test_push,
            focus_app, focus_session, start_drag, set_window_size, quit,
        ])
        .setup(|app| {
            let handle = app.handle().clone();

            // === 窗口位置 ===
            if let Some(win) = app.get_webview_window("main") {
                let default_xy = default_window_pos(&win);
                // 存的坐标必须落在当前任意一块显示器上，否则丢弃用默认值
                // （副屏拔掉的情形下，老坐标会指向不存在的显示器）
                let (x, y) = read_pos()
                    .filter(|(x, y)| pos_on_any_monitor(&win, *x, *y))
                    .unwrap_or(default_xy);
                let _ = win.set_position(PhysicalPosition::new(x, y));

                win.on_window_event(|evt| {
                    if let WindowEvent::Moved(pos) = evt {
                        // 过滤 Windows 最小化时的伪坐标 (-32000, -32000)
                        // 以及任何明显离谱的负值
                        if pos.x > -10000 && pos.y > -10000 {
                            write_pos(pos.x, pos.y);
                        }
                    }
                });
            }

            // === 托盘 ===
            let menu = build_tray_menu(app.handle())?;
            let icon = tray_icon_for(&current_aggregate(), 1.0);
            TrayIconBuilder::with_id("main")
                .icon(icon)
                .tooltip("Codex 红绿灯")
                .menu(&menu)
                .on_menu_event(|app, event| handle_tray_event(app, event.id.as_ref()))
                .build(app)?;

            // === 更新检查（后台一次，静默失败）===
            check_update(app.handle().clone());

            // === 状态轮询：扫 codex_lights/ 目录聚合多会话，旧单文件作回退 ===
            std::thread::spawn(move || {
                // 用当前状态做初值：避免启动时把已有状态再 emit 一次
                // （否则前端会因首次 state-change 而播放声音）
                let mut last = current_aggregate();
                let mut last_key_full = sessions_key_full(&scan_sessions());
                let mut last_key_core = sessions_key(&scan_sessions());
                let mut red_start: Option<u128> = None;
                let mut red_alerts: u8 = 0;
                let mut tray_frame: Option<(String, u8)> = None;
                loop {
                    let sessions = scan_sessions();
                    let kf = sessions_key_full(&sessions);
                    if kf != last_key_full {
                        last_key_full = kf;
                        let _ = handle.emit("sessions-change", sessions_json(&sessions));
                    }
                    // 托盘只在核心信息（会话/颜色/卡死）变化时重建；工具名几秒一换，不折腾菜单
                    let kc = sessions_key(&sessions);
                    if kc != last_key_core {
                        last_key_core = kc;
                        let h2 = handle.clone();
                        let _ = handle.run_on_main_thread(move || update_tray_menu(&h2));
                    }
                    // 聚合色驱动声音和统计；全部会话退出后保持最后的聚合色不回跳
                    let agg = aggregate(&sessions).or_else(legacy_state);
                    if let Some(s) = agg {
                        if s != last {
                            record_state_change(&s, &last, red_start);
                            red_start = if s == "red" {
                                Some(SystemTime::now()
                                    .duration_since(UNIX_EPOCH).unwrap().as_millis())
                            } else { None };
                            red_alerts = 0;
                            last = s.clone();
                            let _ = handle.emit("state-change", &s);
                            // 变红时按原因选语音：授权 → "点下授权"
                            let sound_key = if s == "red" {
                                match sessions.iter()
                                    .find(|(_, c, _, _, _, _)| c == "red")
                                    .map(|(_, _, r, _, _, _)| r.as_str())
                                {
                                    Some("perm") => "red-perm",
                                    _ => "red",
                                }
                            } else { s.as_str() };
                            play_sound(sound_key);
                            // 状态切换推送（按设置页勾选的时机）
                            {
                                let c = push_cfg();
                                let want = match last.as_str() {
                                    "red"    => c.on_red,
                                    "green"  => c.on_green,
                                    "yellow" => c.on_yellow,
                                    _ => false,
                                };
                                if want {
                                    let content = match last.as_str() {
                                        "red" => push_text(&c.msg_red, "有会话在等你介入",
                                            c.detail.then(|| red_session_names(&sessions))),
                                        "green" => push_text(&c.msg_green, "任务完成 ✅", None),
                                        _       => push_text(&c.msg_yellow, "开始运行", None),
                                    };
                                    send_push(content);
                                }
                            }
                        }
                    }
                    // 托盘角标动画：红=闪烁（0.6s 开关）、黄=呼吸（2.4s 正弦）、绿=常亮。
                    // 强度量化成 8 档，帧没变就不重画（绿灯稳定后零开销）
                    let ms = SystemTime::now()
                        .duration_since(UNIX_EPOCH).unwrap().as_millis() as u64;
                    let intensity: f32 = match last.as_str() {
                        "red" => if (ms / 600) % 2 == 0 { 1.0 } else { 0.0 },
                        "yellow" => {
                            let t = (ms % 2400) as f32 / 2400.0;
                            0.35 + 0.65 * (0.5 - 0.5 * (t * std::f32::consts::TAU).cos())
                        }
                        _ => 1.0,
                    };
                    let q = (intensity * 8.0).round() as u8;
                    if tray_frame.as_ref().map_or(true, |(c, l)| c != &last || *l != q) {
                        tray_frame = Some((last.clone(), q));
                        let h3 = handle.clone();
                        let c2 = last.clone();
                        let _ = handle.run_on_main_thread(move || {
                            if let Some(tray) = h3.tray_by_id("main") {
                                let _ = tray.set_icon(Some(tray_icon_for(&c2, q as f32 / 8.0)));
                            }
                        });
                    }
                    // 红灯超时升级提醒：持续 2 分钟再播一次语音，5 分钟再播最后一次
                    // （人走开错过第一声的兜底；静音时 play_sound 自己会跳过）
                    if last == "red" {
                        if let Some(start) = red_start {
                            let now_ms = SystemTime::now()
                                .duration_since(UNIX_EPOCH).unwrap().as_millis();
                            let due: u128 = match red_alerts {
                                0 => 120_000,
                                1 => 300_000,
                                _ => u128::MAX,
                            };
                            if now_ms.saturating_sub(start) >= due {
                                red_alerts += 1;
                                play_sound("red");
                                // 5 分钟档：语音之外再推手机（每次红灯只推一次）
                                if red_alerts == 2 {
                                    let c = push_cfg();
                                    if c.on_timeout {
                                        let names = c.detail.then(|| red_session_names(&sessions));
                                        send_push(push_text(&c.msg_timeout,
                                            "有会话在等你介入（已等 5 分钟）", names));
                                    }
                                }
                            }
                        }
                    }
                    std::thread::sleep(Duration::from_millis(300));
                }
            });

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
