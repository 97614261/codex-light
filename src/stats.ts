// 使用统计窗口：数据由 Rust 现算（get_usage_stats），本页只负责渲染
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import "./styles/stats.css";

type Day = { date: string; calls: number; input: number; output: number; cacheHit: number };
type Model = {
  name: string; calls: number; output: number;
  input: number; cacheHit: number; cacheCreate: number;
};
type Sess = { title: string; project: string; last: string; calls: number; output: number };
type Lights = {
  redCount?: number; greenCount?: number; redDuration?: number;
  timeline?: [number, string][];
};
type Usage = { days: Day[]; models: Model[]; sessions: Sess[]; lights: Lights };

// ---- 费用估算价格表（美元 / 百万 token，短上下文标准价）----
// ⚠️ 调价后请对照官方定价页更新：https://platform.openai.com/pricing
// 正则首中即用：具体型号（-pro/-mini/-nano/-sol 等）必须排在基础型号前面。
// 缓存命中按输入价 0.1× 计（与官方 Cached input 比率一致）。
// 未匹配到的模型（如内部的 codex-auto-review）不估算，显示 "单价未知"。
// 注意：长上下文（>某阈值）官方按 2× 计费，这里统一按短上下文估算，会略偏低。
const PRICES: [RegExp, { inM: number; outM: number }][] = [
  [/gpt-5\.6-sol/i,   { inM: 5,    outM: 30   }],
  [/gpt-5\.6-terra/i, { inM: 2.5,  outM: 15   }],
  [/gpt-5\.6-luna/i,  { inM: 1,    outM: 6    }],
  [/gpt-5\.5-pro/i,   { inM: 30,   outM: 180  }],
  [/gpt-5\.5/i,       { inM: 5,    outM: 30   }],
  [/gpt-5\.4-pro/i,   { inM: 30,   outM: 180  }],
  [/gpt-5\.4-mini/i,  { inM: 0.75, outM: 4.5  }],
  [/gpt-5\.4-nano/i,  { inM: 0.2,  outM: 1.25 }],
  [/gpt-5\.4/i,       { inM: 2.5,  outM: 15   }],
];

function modelCost(m: Model): number | null {
  const p = PRICES.find(([re]) => re.test(m.name))?.[1];
  if (!p) return null;
  const plain = Math.max(0, m.input - m.cacheHit - m.cacheCreate);
  return (
    plain * p.inM + m.cacheHit * p.inM * 0.1 +
    m.cacheCreate * p.inM * 1.25 + m.output * p.outM
  ) / 1e6;
}

const app = document.getElementById("app") as HTMLDivElement;

// ---- 格式化 ----
const fmt = (n: number): string =>
  n >= 1e6 ? `${(n / 1e6).toFixed(1)}M`
  : n >= 1e3 ? `${(n / 1e3).toFixed(1)}k`
  : String(n);

const fmtMs = (ms: number): string => {
  const s = Math.round(ms / 1000);
  if (s < 60) return `${s} 秒`;
  if (s < 3600) return `${Math.round(s / 60)} 分`;
  return `${(s / 3600).toFixed(1)} 小时`;
};

const WEEKDAYS = ["日", "一", "二", "三", "四", "五", "六"];
const dayLabel = (date: string, isToday: boolean): string =>
  isToday ? "今天" : `周${WEEKDAYS[new Date(`${date}T00:00:00`).getDay()]}`;

// 模型 id 太长时去掉日期后缀
const modelLabel = (name: string): string =>
  name.replace(/-\d{8}$/, "");

const pct = (part: number, whole: number): number =>
  whole > 0 ? Math.round((part / whole) * 100) : 0;

// 会话标题是任意文本，插入 innerHTML 前必须转义
const esc = (s: string): string =>
  s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");

// ---- 渲染 ----
function render(u: Usage) {
  const days = u.days;
  const today = days[days.length - 1] ?? { calls: 0, input: 0, output: 0, cacheHit: 0 };
  const week = days.reduce(
    (a, d) => ({
      calls: a.calls + d.calls,
      input: a.input + d.input,
      output: a.output + d.output,
      cacheHit: a.cacheHit + d.cacheHit,
    }),
    { calls: 0, input: 0, output: 0, cacheHit: 0 },
  );
  const maxOut = Math.max(1, ...days.map(d => d.output));
  const red = u.lights.redCount ?? 0;
  const avgWait = red > 0 ? (u.lights.redDuration ?? 0) / red : 0;

  const tlSegs = timelineSegs(u.lights.timeline ?? []);
  const costs = u.models.map(modelCost);
  const knownCost = costs.reduce<number>((a, c) => a + (c ?? 0), 0);
  const hasUnknown = costs.some(c => c === null);

  app.innerHTML = `
    <header>
      <h1>使用统计</h1>
      <span class="sub">近 7 天 · 数据来源 ~/.codex/sessions/</span>
      <button id="refresh" class="refresh" title="刷新数据">⟳</button>
    </header>

    <section class="cards">
      <div class="card">
        <span class="card-label">今日调用</span>
        <span class="card-value">${today.calls}<small> 次</small></span>
      </div>
      <div class="card">
        <span class="card-label">今日输出</span>
        <span class="card-value">${fmt(today.output)}<small> tokens</small></span>
      </div>
      <div class="card">
        <span class="card-label">今日输入</span>
        <span class="card-value">${fmt(today.input)}<small> tokens</small></span>
      </div>
      <div class="card">
        <span class="card-label">今日缓存命中</span>
        <span class="card-value">${pct(today.cacheHit, today.input)}<small> %</small></span>
      </div>
    </section>

    <section class="panel">
      <div class="panel-title">每日输出 tokens</div>
      <div class="chart">
        ${days.map((d, i) => {
          const isToday = i === days.length - 1;
          const h = Math.max(2, Math.round((d.output / maxOut) * 100));
          const tip = `${d.date}\n调用 ${d.calls} 次\n输出 ${fmt(d.output)} · 输入 ${fmt(d.input)}\n缓存命中 ${pct(d.cacheHit, d.input)}%`;
          return `
            <div class="col" title="${tip}">
              <span class="col-value">${d.output > 0 ? fmt(d.output) : ""}</span>
              <div class="bar-track"><div class="bar${isToday ? " today" : ""}" style="height:${h}%"></div></div>
              <span class="col-label${isToday ? " today" : ""}">${dayLabel(d.date, isToday)}</span>
            </div>`;
        }).join("")}
      </div>
      <div class="panel-foot">
        本周合计：调用 ${fmt(week.calls)} 次 · 输出 ${fmt(week.output)} · 输入 ${fmt(week.input)} · 缓存命中 ${pct(week.cacheHit, week.input)}%${knownCost > 0 ? ` · 费用 ≈ $${knownCost.toFixed(2)}${hasUnknown ? "（部分模型未知单价未计）" : ""}` : ""}
      </div>
    </section>

    ${tlSegs.length ? `
    <section class="panel">
      <div class="panel-title">今日时间线</div>
      <div class="tl">
        ${tlSegs.map(s => `<span class="tl-seg ${s.state}" style="width:${s.w}%" title="${s.tip}"></span>`).join("")}
      </div>
      <div class="panel-foot tl-foot">
        <span>${tlSegs[0].from}</span>
        <span>🔴 等你 · 🟡 运行 · 🟢 空闲</span>
        <span>现在</span>
      </div>
    </section>` : ""}

    ${u.sessions.length ? `
    <section class="panel">
      <div class="panel-title">会话（近 7 天，按输出前 ${u.sessions.length} 名）</div>
      <div class="sess-list">
        ${u.sessions.map(s => `
          <div class="sess-row" title="${esc(s.title || "未命名会话")}">
            <div class="sess-main">
              <span class="sess-title">${esc(s.title || "未命名会话")}</span>
              <span class="sess-meta">${esc(s.project || "—")}${s.last ? ` · ${s.last.slice(5)}` : ""}</span>
            </div>
            <span class="sess-value">${fmt(s.output)}<br>${s.calls} 次</span>
          </div>`).join("")}
      </div>
    </section>` : ""}

    ${u.models.length ? `
    <section class="panel">
      <div class="panel-title">模型分布（近 7 天，按输出）</div>
      <div class="models">
        ${u.models.map((m, i) => `
          <div class="model-row">
            <span class="model-name" title="${esc(m.name)}">${esc(modelLabel(m.name))}</span>
            <div class="model-track"><div class="model-bar" style="width:${pct(m.output, week.output)}%"></div></div>
            <span class="model-value">${fmt(m.output)} · ${costs[i] !== null ? `$${(costs[i] as number).toFixed(2)}` : "单价未知"}</span>
          </div>`).join("")}
      </div>
    </section>` : ""}

    <section class="panel">
      <div class="panel-title">今日红绿灯</div>
      <div class="lights-row">
        <span>🔴 等待介入 <b>${red}</b> 次</span>
        <span>🟢 完成 <b>${u.lights.greenCount ?? 0}</b> 次</span>
        <span>⏱ 平均等待 <b>${red > 0 ? fmtMs(avgWait) : "—"}</b></span>
      </div>
    </section>`;
}

// ---- 今日时间线：把 [时间戳, 状态] 序列切成占比色段 ----
const fmtHM = (ms: number) => {
  const d = new Date(ms);
  return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
};

function timelineSegs(tl: [number, string][]) {
  const events = tl.filter(e => Array.isArray(e) && typeof e[0] === "number");
  if (events.length === 0) return [];
  const now = Date.now();
  const start = events[0][0];
  const span = Math.max(1, now - start);
  const segs: { state: string; w: number; tip: string; from: string }[] = [];
  for (let i = 0; i < events.length; i++) {
    const [t, state] = events[i];
    const end = i + 1 < events.length ? events[i + 1][0] : now;
    if (end <= t) continue;
    segs.push({
      state,
      w: Math.max(0.5, ((end - t) / span) * 100),
      tip: `${fmtHM(t)}–${fmtHM(end)} ${state === "red" ? "等你介入" : state === "yellow" ? "运行中" : "空闲"}`,
      from: fmtHM(start),
    });
  }
  return segs;
}

// ---- 初始化 ----
async function load() {
  try {
    const u = JSON.parse(await invoke<string>("get_usage_stats")) as Usage;
    render(u);
    document.getElementById("refresh")?.addEventListener("click", load);
  } catch (err) {
    app.innerHTML = `<p class="error">统计数据加载失败：${String(err)}</p>`;
  }
}
// 窗口开着时每 60s 自动刷新（窗口关闭即销毁，定时器随之消失）
setInterval(load, 60_000);

async function applyTheme(t?: string) {
  const theme = t ?? await invoke<string>("get_theme");
  document.body.className = theme === "light" ? "light" : "dark";
}

applyTheme();
load();
// 主窗口切主题时跟着变（app.emit 是全窗口广播）
listen<string>("theme-change", e => applyTheme(e.payload));
