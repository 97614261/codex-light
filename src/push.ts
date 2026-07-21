// 手机推送设置窗口：读写 Rust 侧的 codex_light_push.json。
// 交互：所有改动即时自动保存；事件行开启后才展开它的自定义文案输入框。
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import "./styles/stats.css";
import "./styles/push.css";

type Cfg = {
  enabled: boolean; url: string; detail: boolean;
  onRed: boolean; onGreen: boolean; onYellow: boolean; onTimeout: boolean;
  msgTimeout: string; msgRed: string; msgGreen: string; msgYellow: string;
};
type BoolKey = "onTimeout" | "onRed" | "onGreen" | "onYellow";
type MsgKey = "msgTimeout" | "msgRed" | "msgGreen" | "msgYellow";

const EVENTS: { key: BoolKey; msg: MsgKey; dot: string; name: string; tag?: string; desc: string; ph: string }[] = [
  { key: "onTimeout", msg: "msgTimeout", dot: "red", name: "红灯超 5 分钟没人处理", tag: "推荐",
    desc: "兜底提醒，人走开也不错过", ph: "有会话在等你介入（已等 5 分钟）" },
  { key: "onRed", msg: "msgRed", dot: "red", name: "变红立即推",
    desc: "等授权时马上通知", ph: "有会话在等你介入" },
  { key: "onGreen", msg: "msgGreen", dot: "green", name: "完成时推",
    desc: "全部会话变绿触发；每轮答完都会推", ph: "任务完成 ✅" },
  { key: "onYellow", msg: "msgYellow", dot: "yellow", name: "开始运行时推",
    desc: "变黄触发；很频繁，慎开", ph: "开始运行" },
];

const app = document.getElementById("app") as HTMLDivElement;
let cfg: Cfg = {
  enabled: false, url: "", detail: false,
  onRed: false, onGreen: false, onYellow: false, onTimeout: false,
  msgTimeout: "", msgRed: "", msgGreen: "", msgYellow: "",
};

const escAttr = (s: string) =>
  s.replace(/&/g, "&amp;").replace(/"/g, "&quot;").replace(/</g, "&lt;");

const switchHTML = (on: boolean) =>
  `<div class="switch${on ? " on" : ""}"><div class="knob"></div></div>`;

function render() {
  app.innerHTML = `
    <header>
      <div class="head-text">
        <h1>手机推送设置</h1>
        <span class="sub">${cfg.enabled ? "推送已启用 · 改动自动保存" : "推送已关闭 · 配置会保留"}</span>
      </div>
      <div id="master">${switchHTML(cfg.enabled)}</div>
    </header>

    <section class="panel">
      <div class="panel-title">推送地址</div>
      <input type="text" id="url" spellcheck="false"
        placeholder="https://ntfy.sh/你的topic/publish?title={title}&message={content}"
        value="${escAttr(cfg.url)}">
      <div class="hint">
        Bark / ntfy / Server酱 通用：含 {title}/{content} 占位符走 GET 替换，不含则整条内容 POST。出站请求，无需内网穿透。
      </div>
    </section>

    <section class="panel">
      <div class="panel-title">推送事件</div>
      <div class="ev-list">
        ${EVENTS.map(ev => `
          <div class="ev">
            <div class="ev-head" data-key="${ev.key}">
              <span class="dot ${ev.dot}"></span>
              <div class="ev-text">
                <span class="ev-name">${ev.name}${ev.tag ? `<span class="tag">${ev.tag}</span>` : ""}</span>
                <span class="ev-desc">${ev.desc}</span>
              </div>
              ${switchHTML(cfg[ev.key])}
            </div>
            ${cfg[ev.key] ? `
              <input type="text" class="ev-msg" id="${ev.msg}" spellcheck="false"
                placeholder="自定义文案（默认：${ev.ph}）" value="${escAttr(cfg[ev.msg])}">` : ""}
          </div>`).join("")}
      </div>
    </section>

    <section class="panel">
      <div class="ev-head" id="detail-row">
        <span class="dot gray"></span>
        <div class="ev-text">
          <span class="ev-name">推送内容包含会话名</span>
          <span class="ev-desc">默认关闭：会话名和项目路径不经过第三方服务器</span>
        </div>
        ${switchHTML(cfg.detail)}
      </div>
    </section>

    <div class="actions">
      <button id="test" class="primary">发送测试</button>
      <span id="msg" class="hint"></span>
    </div>`;
  bind();
}

/** 把当前 DOM 里的文本输入收进 cfg（隐藏的输入框保持原值） */
function syncFromDom() {
  const url = document.getElementById("url") as HTMLInputElement | null;
  if (url) cfg.url = url.value.trim();
  for (const ev of EVENTS) {
    const el = document.getElementById(ev.msg) as HTMLInputElement | null;
    if (el) cfg[ev.msg] = el.value.trim();
  }
}

let msgTimer: number | null = null;
function say(text: string) {
  const el = document.getElementById("msg");
  if (!el) return;
  el.textContent = text;
  if (msgTimer !== null) clearTimeout(msgTimer);
  msgTimer = window.setTimeout(() => { el.textContent = ""; }, 2500);
}

async function persist(note = "已自动保存 ✅") {
  await invoke("set_push_config", { cfg: JSON.stringify(cfg) });
  say(note);
}

function bind() {
  document.getElementById("master")?.addEventListener("click", () => {
    syncFromDom();
    cfg.enabled = !cfg.enabled;
    render();
    persist();
  });
  document.querySelectorAll<HTMLDivElement>(".ev-head[data-key]").forEach(el => {
    el.addEventListener("click", () => {
      syncFromDom();
      const key = el.dataset.key as BoolKey;
      cfg[key] = !cfg[key];
      render();
      persist();
    });
  });
  document.getElementById("detail-row")?.addEventListener("click", () => {
    syncFromDom();
    cfg.detail = !cfg.detail;
    render();
    persist();
  });
  // 文本输入：失焦（change）时自动保存
  document.querySelectorAll<HTMLInputElement>('input[type="text"]').forEach(el => {
    el.addEventListener("change", () => { syncFromDom(); persist(); });
  });
  document.getElementById("test")?.addEventListener("click", async () => {
    syncFromDom();
    if (!cfg.url) { say("请先填推送地址"); return; }
    await persist("");
    await invoke("test_push");
    say("测试已发送，几秒内应到手机 📱");
  });
}

async function applyTheme(t?: string) {
  const theme = t ?? await invoke<string>("get_theme");
  document.body.className = theme === "light" ? "light" : "dark";
}

applyTheme();
invoke<string>("get_push_config").then(s => {
  try { cfg = { ...cfg, ...JSON.parse(s) }; } catch { /* 保持默认 */ }
  render();
});
listen<string>("theme-change", e => applyTheme(e.payload));
