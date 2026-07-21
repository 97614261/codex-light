import "./tauri-api";
import "./styles/index.css";

type Light = "red" | "yellow" | "green";
type Theme = "dark" | "light";
type Style = "triple" | "single";
type Orient = "vertical" | "horizontal";
type Size = "small" | "medium" | "large";

declare global {
  interface Window {
    electronAPI: {
      onStateChange: (cb: (s: string) => void) => () => void;
      onSessionsChange: (cb: (s: string) => void) => () => void;
      getSessions: () => Promise<string>;
      onThemeChange: (cb: (t: string) => void) => () => void;
      onStyleChange: (cb: (s: string) => void) => () => void;
      onOrientChange: (cb: (o: string) => void) => () => void;
      onSizeChange: (cb: (s: string) => void) => () => void;
      setState: (s: string) => void;
      getState: () => Promise<string>;
      quit: () => void;
      getTheme: () => Promise<string>;
      setTheme: (t: string) => void;
      getStyle: () => Promise<string>;
      setStyle: (s: string) => void;
      getOrient: () => Promise<string>;
      setOrient: (o: string) => void;
      getSize: () => Promise<string>;
      setSize: (s: string) => void;
      focusApp: () => void;
      focusSession: (cwd: string) => void;
      startDrag: () => void;
      getMute: () => Promise<boolean>;
      setMute: (m: boolean) => void;
      setWindowSize: (w: number, h: number) => void;
    };
  }
}

const ORDER: Light[] = ["red", "yellow", "green"];
const TIPS: Record<Light, string> = {
  red:    "红灯 · 等你回应",
  yellow: "黄灯 · 思考中",
  green:  "绿灯 · 已完成",
};
const isLight = (s: string): s is Light => s === "red" || s === "yellow" || s === "green";

const SIZE_SCALE: Record<Size, number> = { small: 0.75, medium: 1, large: 1.35 };
const SIZE_LABEL: Record<Size, string> = { small: "小", medium: "中", large: "大" };
const NEXT_SIZE: Record<Size, Size> = { small: "medium", medium: "large", large: "small" };

type Session = {
  id: string; color: Light; reason: string; cwd: string;
  tool: string; age: number; stalled: boolean; title: string;
};

// ============== state ==============
let active: Light = "yellow";
let sessions: Session[] = [];
let theme: Theme = "dark";
let style: Style = "triple";
let orient: Orient = "vertical";
let size: Size = "medium";
let greenSteady = false;
let muted = false;
let showSettings = false;
let timer: number | null = null;

// ============== DOM ==============
const root = document.getElementById("root") as HTMLDivElement;

const bulbHTML = (l: Light, tip?: string, cwd?: string, stalled?: boolean) =>
  `<div class="bulb${stalled ? " stalled" : ""}" data-light="${l}" data-cwd="${cwd ?? ""}" title="${tip ?? TIPS[l]}">
    <img class="dog" alt="" src="${l === "green" ? "dog-green.gif" : "dog.gif"}" />
    <div class="bulb-outer"><div class="bulb-inner"></div></div>
  </div>`;

// cwd 末段作为项目名（hook 写入的是 JSON 里的原始路径，反斜杠可能是双写的）
const projName = (cwd: string) => cwd.split(/[\\/]+/).filter(Boolean).pop() ?? "";

const sessionTip = (se: Session) => {
  const name = se.title || projName(se.cwd) || se.id.slice(0, 8);
  const addr = se.cwd.replace(/\\\\/g, "\\");  // 还原 JSON 双写的反斜杠
  // 红灯 = 等授权；黄灯附当前工具；久无心跳 → 疑似卡死
  const state = se.stalled ? "疑似卡死 · 30 分钟无心跳（长任务也可能仍在跑）"
    : se.color === "red"
    ? (se.reason === "perm" ? "红灯 · 等你授权" : TIPS.red)
    : se.color === "yellow" && se.tool
    ? `黄灯 · 正在跑 ${se.tool}`
    : TIPS[se.color];
  return `${addr ? `${name}（${addr}）` : name} — ${state}\n右键跳到会话窗口`;
};

// 多会话模式：一盏灯 = 一个会话；单会话退回经典红绿灯
const isMulti = () => sessions.length > 1;

function render() {
  const bulbs = isMulti()
    ? sessions.map(se => bulbHTML(se.color, sessionTip(se), se.cwd, se.stalled)).join("")
    : style === "single" ? bulbHTML(active) : ORDER.map(l => bulbHTML(l)).join("");
  document.documentElement.style.setProperty("--scale", String(SIZE_SCALE[size]));
  root.innerHTML =
    `<div class="scaler">
      <div class="housing ${style} ${orient}">
        <div class="bulbs">${bulbs}</div>
        <button class="gear" title="设置">⚙</button>
      </div>
      <div class="settings${style === "triple" && orient === "horizontal" ? " horizontal" : ""}${showSettings ? " open" : ""}">
        <label class="row" data-act="mute" title="${muted ? "点击开启提示音" : "点击静音"}">
          <span class="icon">🔔</span>
          <span class="badge">${muted ? "静" : "响"}</span>
        </label>
        <label class="row" data-act="theme" title="${theme === "dark" ? "切换浅色模式" : "切换深色模式"}">
          <span class="icon">🌓</span>
          <span class="badge">${theme === "dark" ? "深" : "浅"}</span>
        </label>
        <label class="row" data-act="orient" title="${orient === "horizontal" ? "切换到竖屏" : "切换到横屏"}">
          <span class="icon">🧭</span>
          <span class="badge">${orient === "horizontal" ? "横" : "竖"}</span>
        </label>
        <label class="row" data-act="size" title="点击切换尺寸（小/中/大）">
          <span class="icon">📐</span>
          <span class="badge">${SIZE_LABEL[size]}</span>
        </label>
      </div>
    </div>`;
  bind();
  paintBulbs();
}

// render() 重建 DOM 后给刚点过的角标加弹跳动画（新节点上加类即可触发）
function popBadge(act: string) {
  root.querySelector(`.row[data-act="${act}"] .badge`)?.classList.add("pop");
}

function bind() {
  root.querySelector<HTMLButtonElement>(".gear")?.addEventListener("click", () => {
    showSettings = !showSettings;
    root.querySelector(".settings")?.classList.toggle("open", showSettings);
    syncWindow();
  });
  root.querySelector<HTMLLabelElement>('.row[data-act="mute"]')?.addEventListener("click", e => {
    e.preventDefault();
    muted = !muted;
    window.electronAPI.setMute(muted);
    render();  // redraw settings (badge + tooltip)
    popBadge("mute");
  });
  root.querySelector<HTMLLabelElement>('.row[data-act="theme"]')?.addEventListener("click", e => {
    e.preventDefault();
    theme = theme === "dark" ? "light" : "dark";
    window.electronAPI.setTheme(theme);
    document.body.className = theme;
    render();
    popBadge("theme");
  });
  root.querySelector<HTMLLabelElement>('.row[data-act="orient"]')?.addEventListener("click", e => {
    e.preventDefault();
    orient = orient === "horizontal" ? "vertical" : "horizontal";
    window.electronAPI.setOrient(orient);
    render();
    syncWindow();
    popBadge("orient");
  });
  root.querySelector<HTMLLabelElement>('.row[data-act="size"]')?.addEventListener("click", e => {
    e.preventDefault();
    size = NEXT_SIZE[size];
    window.electronAPI.setSize(size);
    render();
    syncWindow();
    popBadge("size");
  });
}

function paintBulbs() {
  // Only updates active/blink/breathe classes — no DOM rebuild
  const multi = isMulti();
  root.querySelectorAll<HTMLDivElement>(".bulb").forEach(el => {
    const light = el.dataset.light as Light;
    if (multi) {
      // 每盏灯是一个会话，全部常亮：红=闪（等你），黄=呼吸（在跑），绿=稳定
      el.classList.add("active");
      el.classList.toggle("blink", light === "red");
      el.classList.toggle("breathe", light === "yellow");
      return;
    }
    const isActive = style === "single" ? true : light === active;
    const effective = style === "single" ? active : light;
    // 单会话也做卡死显示：唯一会话疑似卡死时，黄灯灰掉
    const stalled = isActive && effective === "yellow"
      && sessions.length === 1 && !!sessions[0]?.stalled;
    // A 方案：红=等你介入 → 快闪+脉冲圈（更醒目）；黄=思考中 → 缓慢呼吸（柔和）
    const blink   = isActive && (effective === "red" || (effective === "green" && !greenSteady));
    const breathe = isActive && effective === "yellow" && !stalled;
    el.classList.toggle("active", isActive);
    el.classList.toggle("stalled", stalled);
    el.classList.toggle("blink", blink);
    el.classList.toggle("breathe", breathe);
  });
}

// 实测渲染尺寸来定窗口大小：getBoundingClientRect 已包含 zoom/transform 缩放，
// 布局改动（增删行、调 padding）不再需要手动重算常量。
// 余量给灯泡辉光和红/绿灯的脉冲圈（box-shadow 不计入 rect）
function syncWindow() {
  const scaler = root.querySelector(".scaler");
  if (!scaler) return;
  const r = scaler.getBoundingClientRect();
  const s = SIZE_SCALE[size];
  window.electronAPI.setWindowSize(Math.ceil(r.width + 12 * s), Math.ceil(r.height + 8 * s));
}

function apply(s: Light) {
  if (timer !== null) { clearTimeout(timer); timer = null; }
  greenSteady = false;
  active = s;
  // 多会话：灯泡由 sessions-change 驱动，聚合色只更新 active 供回退时用
  if (isMulti()) return;
  if (style === "single") {
    // single mode: bulb DOM is keyed by color — rebuild to switch
    render();
  } else {
    paintBulbs();
  }
  if (s === "green") {
    timer = window.setTimeout(() => { greenSteady = true; paintBulbs(); }, 2500);
  }
}

// 会话列表变化 → 重建灯泡（数量/颜色都可能变）
function applySessions(json: string) {
  let parsed: unknown;
  try { parsed = JSON.parse(json); } catch { return; }
  if (!Array.isArray(parsed)) return;
  const next = (parsed as Session[]).filter(se => se && isLight(se.color));
  const changed = JSON.stringify(next) !== JSON.stringify(sessions);
  const countChanged = next.length !== sessions.length;
  sessions = next;
  if (changed) {
    render();
    if (countChanged) syncWindow();
  }
}

// ============== init ==============
document.body.className = theme;
render();
syncWindow();

// 左键非交互区域 → 手动拖窗（替代 -webkit-app-region: drag）
// 右键无任何动作，且禁掉 WebView2 默认右键菜单
document.addEventListener("mousedown", e => {
  window.electronAPI.focusApp();
  if (e.button !== 0) return;
  const t = e.target as HTMLElement;
  // 命中齿轮 / 设置面板 / 开关 → 让它正常 click
  if (t.closest('.gear, .settings, .row')) return;
  window.electronAPI.startDrag();
});
// 右键灯泡 → 把对应会话的编辑器/终端窗口拉到前台（多会话按灯泡，单会话取唯一会话）
document.addEventListener("contextmenu", e => {
  e.preventDefault();
  const bulb = (e.target as HTMLElement).closest<HTMLElement>(".bulb");
  if (!bulb) return;
  const cwd = bulb.dataset.cwd || sessions[0]?.cwd || "";
  if (cwd) window.electronAPI.focusSession(cwd);
});

const { electronAPI } = window;
electronAPI.getTheme().then(t => {
  if ((t === "light" || t === "dark") && t !== theme) {
    theme = t;
    document.body.className = theme;
    render();
  }
});
electronAPI.getMute().then(m => { if (m !== muted) { muted = m; render(); } });
electronAPI.getStyle().then(s => {
  if ((s === "single" || s === "triple") && s !== style) {
    style = s;
    render();
    syncWindow();
  }
});
electronAPI.getOrient().then(o => {
  if ((o === "vertical" || o === "horizontal") && o !== orient) {
    orient = o;
    render();
    syncWindow();
  }
});
electronAPI.getSize().then(s => {
  if ((s === "small" || s === "medium" || s === "large") && s !== size) {
    size = s;
    render();
    syncWindow();
  }
});
// 同步真实状态，避免一直闪默认黄灯；不调 apply()，免得启动响一次声
electronAPI.getState().then(s => {
  if (isLight(s) && s !== active) {
    active = s;
    if (s === "green") greenSteady = true;  // 启动前的绿灯肯定已稳定
    if (isMulti()) return;
    if (style === "single") render(); else paintBulbs();
  }
});
electronAPI.getSessions().then(applySessions);

electronAPI.onThemeChange(t => {
  if ((t === "light" || t === "dark") && t !== theme) {
    theme = t as Theme;
    document.body.className = theme;
    render();
  }
});
electronAPI.onStyleChange(s => {
  if ((s === "single" || s === "triple") && s !== style) {
    style = s as Style;
    render();
    syncWindow();
  }
});
electronAPI.onOrientChange(o => {
  if ((o === "vertical" || o === "horizontal") && o !== orient) {
    orient = o as Orient;
    render();
    syncWindow();
  }
});
electronAPI.onSizeChange(s => {
  if ((s === "small" || s === "medium" || s === "large") && s !== size) {
    size = s as Size;
    render();
    syncWindow();
  }
});
electronAPI.onStateChange(s => { if (isLight(s)) apply(s); });
electronAPI.onSessionsChange(applySessions);
