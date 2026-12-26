"use strict";

const TEAM = "crew";
const APPROVE_TEXT = "Approved. Carry out the plan.";
const DECLINED_PREFIX = "Plan declined";

// "simulate" (demo) or "auto". Older saved choices ("byoa", "gemini_api", "live") are now a
// model picked in the model menu, so they read as "auto".
function loadReplyMode() {
  return localStorage.getItem("saydo_reply_mode") === "simulate" ? "simulate" : "auto";
}

const state = {
  app: null,
  activeChannel: TEAM,
  workspaceOpen: false,
  activePanel: "canvas",
  replyMode: loadReplyMode(),
  apiEndpoint: localStorage.getItem("saydo_api_endpoint") || "interactions",
  viz: null,
  theme: "light",
  dirtyForms: new Set(),
  pendingConfirm: null,
  cmdkItems: [],
  cmdkIndex: 0,
  // Chats waiting for a reply: channel id -> text of the "working" row.
  busy: new Map(),
  // When each busy chat started, which are being stopped, and which were started in another
  // tab or before a reload.
  busySince: new Map(),
  // The steps each working chat has taken so far: channel id -> steps, oldest first.
  liveProgress: new Map(),
  // Trace lanes whose earlier actions are expanded: `${channelId}\0${actor}`.
  expandedLanes: new Set(),
  // Destructive commands each working chat holds for an answer: channel id -> cards.
  liveConsents: new Map(),
  voiceSpeakFn: null,
  // Chats whose running turn has already been read aloud.
  voiceSpoke: new Set(),
  voiceStopFn: null,
  voiceSyncFn: null,
  voiceInterruptFn: null,
  voiceClearDraftFn: null,
  voiceManualEditFn: null,
  voiceLangFn: null,
  voiceSpeaking: false,
  queuedCommands: new Map(),
  stopping: new Set(),
  remote: new Set(),
  // The event stream (see connectLive), and whether it is down right now.
  liveSource: null,
  liveSeen: false,
  offline: false,
  refreshTimer: 0,
  chatReloadTimer: 0,
  // The messages on screen and the chat they belong to, for the Copy and "Edit as new"
  // buttons and to tell a new message from one that is already shown.
  shown: [],
  shownChannel: "",
  // Files attached to the message being written, per chat.
  attachments: new Map(),
  editingAgentId: null,
  editingTeamId: null,
  library: [],
  libraryTab: "all",
  editingLibraryId: null,
  editingLibrarySnapshot: null,
  activeWorkflow: null,
  // Active mode for the embedded Coder agent (`code`, `ask`, `debug`, `review`).
  coderMode: localStorage.getItem("saydo_coder_mode") || "code",
  // `/api/models` as last listed, and the rows of the open model menu.
  models: null,
  modelRows: [],
  modelIndex: 0,
  toastTimer: null,
};

// The team-room tile icon (24x24). Agents show role mascots instead.
const ICONS = {
  users:
    '<circle cx="8.5" cy="8" r="2.7"/><path d="M3 19.5c0-3 2.5-5.3 5.5-5.3s5.5 2.3 5.5 5.3"/><circle class="nucleus" cx="17" cy="8.5" r="2.2"/><path d="M15.5 14c2.8.3 5.5 2.5 5.5 5.5"/>',
};

function hashOf(text) {
  let h = 0;
  for (const ch of String(text)) h = (h * 31 + ch.codePointAt(0)) >>> 0;
  return h;
}

function iconSvg(key) {
  return `<svg class="icon" viewBox="0 0 24 24" aria-hidden="true">${ICONS[key] || ""}</svg>`;
}

// Mascot roles. A role shows its WebP when the server embedded it (`state.app.avatars`); the
// collapsed summary strip (`avatar-badge`) and a missing file get a flat "S" badge in the role colour.
// Purple belongs to the listener avatar only, never to UI chrome.
const AVATAR_ROLES = {
  voice: { file: "s-voice.webp", color: "#FF2D38", bg: "rgba(255,45,56,0.14)" },
  "voice-full": { file: "s-voice-full.webp", color: "#FF2D38", bg: "rgba(255,45,56,0.14)" },
  analyst: { file: "s-analyst.webp", color: "#2563EB", bg: "rgba(37,99,235,0.14)" },
  explorer: { file: "s-explorer.webp", color: "#EA580C", bg: "rgba(234,88,12,0.14)" },
  listener: { file: "s-listener.webp", color: "#7C3AED", bg: "rgba(124,58,237,0.14)" },
  planner: { file: "s-planner.webp", color: "#16A34A", bg: "rgba(22,163,74,0.14)" },
  helper: { file: "s-helper.webp", color: "#F59E0B", bg: "rgba(245,158,11,0.14)" },
  shield: { file: "s-shield.webp", color: "#1E1E24", bg: "rgba(30,30,36,0.12)" },
  coder: { file: "s-coder.webp", color: "#334155", bg: "rgba(51,65,85,0.14)" },
  saydoclaw: { file: "s-saydoclaw.webp", color: "#DC2626", bg: "rgba(220,38,38,0.14)" },
  claw: { file: "s-claw.webp", color: "#EF4444", bg: "rgba(239,68,68,0.14)" },
  cushion: { file: "s-cushion.webp", color: "#FF5D73", bg: "rgba(255,93,115,0.14)" },
  cloud: { file: "s-cloud.webp", color: "#14B8A6", bg: "rgba(20,184,166,0.14)" },
  star: { file: "s-star.webp", color: "#FACC15", bg: "rgba(250,204,21,0.16)" },
  pill: { file: "s-pill.webp", color: "#06B6D4", bg: "rgba(6,182,212,0.14)" },
  n8n: { file: "s-n8n.webp", color: "#EA4B71", bg: "rgba(234,75,113,0.14)" },
  zapier: { file: "s-zapier.webp", color: "#FF4A00", bg: "rgba(255,74,0,0.14)" },
};
// Co-workers without a more specific match rotate through these, by agent id.
const COWORKER_ROLES = ["explorer", "cushion", "pill", "cloud", "star", "voice-full"];

function avatarEmbedded(role) {
  return (state.app?.avatars || []).includes(AVATAR_ROLES[role].file);
}

// The avatar chosen in the agent dialog, stored in the agent's `icon` as the file stem
// (`s-shield`). Older icon keys such as `shield` never match a stem, so they fall through.
function pinnedAvatarRole(agent) {
  const role = Object.keys(AVATAR_ROLES).find((r) => AVATAR_ROLES[r].file === `${agent?.icon}.webp`);
  return role && avatarEmbedded(role) ? role : null;
}

// A chosen avatar wins; otherwise the first rule that matches. Roles whose file the server
// did not embed fall back or are skipped.
function resolveAvatarRole(agent) {
  const pinned = pinnedAvatarRole(agent);
  if (pinned) return pinned;
  const key = `${agent?.role || ""} ${agent?.id || ""} ${agent?.name || ""}`.toLowerCase();
  if (/security|guard|shield|sentinel|policy|verif/.test(key)) return avatarEmbedded("shield") ? "shield" : "analyst";
  if (/listen|wake|audio/.test(key)) return "listener";
  if (/voice-full/.test(key) && avatarEmbedded("voice-full")) return "voice-full";
  if (/voice|tts|mic/.test(key)) return "voice";
  if (/star|lead|chief|primary|coordinat/.test(key) && avatarEmbedded("star")) return "star";
  if (/plan|architect/.test(key)) return "planner";
  if ((agent?.kind === "saydo_claw" || /saydoclaw|openclaw|\bclaw\b/.test(key)) && avatarEmbedded("saydoclaw")) return "saydoclaw";
  if ((agent?.kind === "coder" || /coder|builder|editor|embedded/.test(key)) && avatarEmbedded("coder")) return "coder";
  if (/(saydon8n|saydo-n8n|\bn8n\b)/.test(key)) return "n8n";
  if (/(saydoz|saydo-z|\bzapier\b)/.test(key)) return "zapier";
  if (/audit|analyst|review|code/.test(key)) return "analyst";
  if (/helper|assist|advisor/.test(key)) return "helper";
  if (/explorer|research|search/.test(key)) return "explorer";
  if (/cloud|sync|mcp|net|remote/.test(key) && avatarEmbedded("cloud")) return "cloud";
  if (/co-?worker|beta/.test(key) || agent?.kind === "coworker") {
    const pool = COWORKER_ROLES.filter(avatarEmbedded);
    if (pool.length) return pool[hashOf(agent?.id || agent?.name || "") % pool.length];
  }
  return "voice";
}

const AVATAR_BADGE = `<svg class="avatar-s" viewBox="0 0 32 32" aria-hidden="true"><text x="16" y="22.5" text-anchor="middle">S</text></svg>`;

function avatarHtml(agent, extraClass = "", team = null) {
  if (!agent) {
    const embedded = state.app?.avatars || [];
    const teamKey = `${team?.id || ""} ${team?.name || ""}`.toLowerCase();
    const isLeadTeam = /lead[\s-]?team/.test(teamKey);
    const teamFile = isLeadTeam && embedded.includes("lead-team.webp")
      ? "lead-team.webp"
      : embedded.includes("team-room.webp")
        ? "team-room.webp"
        : null;
    if (!/avatar-badge/.test(extraClass) && teamFile) {
      return `<span class="avatar tone-team has-img ${extraClass}"><img src="/assets/avatars/${teamFile}" alt="" decoding="async" /></span>`;
    }
    return `<span class="avatar tone-team ${extraClass}">${iconSvg("users")}</span>`;
  }
  const role = resolveAvatarRole(agent);
  const meta = AVATAR_ROLES[role];
  const kind = agent.kind === "advisor" ? "is-advisor" : "";
  const raster = !/avatar-badge/.test(extraClass) && avatarEmbedded(role);
  const face = raster ? `<img src="/assets/avatars/${meta.file}" alt="" decoding="async" />` : AVATAR_BADGE;
  return `<span class="avatar avatar-role ${raster ? "has-img" : ""} ${kind} ${extraClass}" data-role="${role}" style="--tone:${meta.color};--tone-bg:${meta.bg}">${face}</span>`;
}

// A WebP that fails to load turns back into the flat badge. `error` does not bubble, so capture it.
document.addEventListener(
  "error",
  (event) => {
    const img = event.target;
    if (!(img instanceof HTMLImageElement)) return;
    if (img.parentElement?.classList.contains("tone-team")) {
      img.parentElement.classList.remove("has-img");
      img.outerHTML = iconSvg("users");
      return;
    }
    if (!img.parentElement?.classList.contains("avatar-role")) return;
    img.parentElement.classList.remove("has-img");
    img.outerHTML = AVATAR_BADGE;
  },
  true,
);

function agents() {
  return (state.app && state.app.agents) || [];
}

function agentById(id) {
  return agents().find((a) => a.id === id) || null;
}

function agentByName(name) {
  return agents().find((a) => a.name === name) || null;
}

function teams() {
  const list = state.app && state.app.teams;
  return list && list.length ? list : [{ id: TEAM, name: "Team Room", description: "Ask several agents at once", member_ids: [] }];
}

function teamById(id) {
  return teams().find((t) => t.id === id) || null;
}

function defaultTeamId() {
  return teams()[0]?.id || TEAM;
}

// A team's members as they run in it: with the team's model in place of their own, as the server does.
function teamMembers(team) {
  const all = agents();
	const set = new Set(team?.member_ids || []);
	const selected = all.filter((a) => set.has(a.id));
	const members = selected.length ? selected : all;
	const c = team?.choice;
	if (!c || !(c.provider || c.model || c.effort)) return members;
	return members.map((a) => ({ ...a, provider: c.provider || null, model: c.model || null, effort: c.effort || null }));
}

const localeList = navigator.languages && navigator.languages.length ? navigator.languages : ["en-US"];
const fmtInt = new Intl.NumberFormat(localeList);
const fmtSecs = new Intl.NumberFormat(localeList, { minimumFractionDigits: 1, maximumFractionDigits: 1 });
const fmtPct = new Intl.NumberFormat(localeList, {
  style: "percent",
  minimumFractionDigits: 0,
  maximumFractionDigits: 1,
});
const fmtTime = new Intl.DateTimeFormat(localeList, { hour: "2-digit", minute: "2-digit" });
const fmtDay = new Intl.DateTimeFormat(localeList, { weekday: "long", month: "long", day: "numeric" });

function dayLabel(timestamp) {
  const midnight = (d) => new Date(d).setHours(0, 0, 0, 0);
  const days = Math.round((midnight(Date.now()) - midnight(timestamp)) / 86400000);
  return days === 0 ? "Today" : days === 1 ? "Yesterday" : fmtDay.format(new Date(timestamp));
}

function formatUsd(val, decimals = 4, prefix = "$") {
  const n = Number.isFinite(val) ? val : 0;
  return `${prefix}${n.toFixed(decimals)}`;
}

function getThemePalette() {
  const styles = getComputedStyle(document.documentElement);
  const pick = (name, fallback) => styles.getPropertyValue(name).trim() || fallback;
  return {
    ink: pick("--ink", "#111827"),
    muted: pick("--muted", "#6b7280"),
    border: pick("--border", "#e5e7eb"),
    surface: pick("--surface", "#ffffff"),
    bg: pick("--bg", "#f4f4f5"),
    accent: pick("--accent", "#dc2626"),
    ok: pick("--ok", "#15803d"),
    warn: pick("--warn", "#c2410c"),
    danger: pick("--danger", "#dc2626"),
    neon: pick("--neon", "#15803d"),
    uncached: pick("--viz-uncached", "#94a3b8"),
    cached: pick("--viz-cached", "#16a34a"),
    output: pick("--viz-output", "#2563eb"),
    node: pick("--viz-node", "#d4d4d8"),
    edge: pick("--viz-edge", "#cbd5e1"),
  };
}

function applyTheme(theme) {
  state.theme = theme === "dark" ? "dark" : "light";
  document.documentElement.dataset.theme = state.theme;
  localStorage.setItem("saydo_theme", state.theme);
  document
    .getElementById("theme-color-meta")
    .setAttribute("content", "#09090b");
  const btn = document.getElementById("theme-toggle-btn");
  const toLight = state.theme === "dark";
  // Sun in dark mode (go light), moon in light mode (go dark).
  btn.innerHTML = toLight
    ? `<svg class="nav-icon" viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4"/></svg>`
    : `<svg class="nav-icon" viewBox="0 0 24 24" aria-hidden="true"><path d="M20 14.5A8 8 0 0 1 9.5 4 8 8 0 1 0 20 14.5z"/></svg>`;
  btn.setAttribute("aria-label", toLight ? "Switch to light mode" : "Switch to dark mode");
  btn.title = toLight ? "Light mode" : "Dark mode";
  if (state.viz && state.workspaceOpen && state.activePanel === "map") {
    renderTopologySvg(state.viz);
    renderCacheChartSvg(state.viz);
  }
  syncExtensions();
}

function initTheme() {
  const saved = localStorage.getItem("saydo_theme");
  const prefersDark = window.matchMedia && window.matchMedia("(prefers-color-scheme: dark)").matches;
  applyTheme(saved || (prefersDark ? "dark" : "light"));
}

async function api(url, opts = {}) {
  const res = await fetch(url, {
    headers: { "Content-Type": "application/json", ...(opts.headers || {}) },
    ...opts,
  });
  const text = await res.text();
  let data = null;
  try {
    data = text ? JSON.parse(text) : null;
  } catch {
    data = text;
  }
  if (!res.ok) {
    const rawMsg = data && data.error ? String(data.error) : `HTTP ${res.status}`;
    if (rawMsg.includes("GEMINI_API_KEY")) {
      throw new Error("No API key yet. Add one in Settings, or set Replies to demo.");
    }
    throw new Error(rawMsg);
  }
  return data;
}

const SAYDO_MARK_SVG = `<svg viewBox="0 0 64 64" width="56" height="56" aria-hidden="true"><g fill="#FF2D38"><rect x="20" y="15" width="4" height="12" rx="2"/><rect x="28" y="9" width="4" height="19" rx="2"/><rect x="36" y="12" width="4" height="15" rx="2"/><rect x="44" y="16" width="4" height="8" rx="2"/></g><g fill="none" stroke="#FF2D38" stroke-width="5.2" stroke-linecap="round" stroke-linejoin="round"><path d="M13 21C13 30 20 34 35 34"/><path d="M15 43L28 54L53 29"/></g></svg>`;

/** The Coordinator avatar as an object URL, or null; fetched while the server still answers. */
async function preloadPowerAvatar() {
  try {
    const res = await fetch("/assets/avatars/s-star.webp");
    return res.ok ? URL.createObjectURL(await res.blob()) : null;
  } catch {
    return null;
  }
}

/** Replaces the page with a full-screen power screen: logo, avatar, title and note. */
function showPowerScreen(title, note, avatar, mood, actions = "") {
  document.body.innerHTML = `<main class="power-screen ${mood}">
    <div class="power-brand">${SAYDO_MARK_SVG}<span translate="no">Saydo</span></div>
    ${avatar ? `<img class="power-avatar" src="${avatar}" alt="" width="168" height="168" />` : ""}
    <h1>${escapeHtml(title)}</h1>
    <p>${escapeHtml(note)}</p>
    ${actions}
  </main>`;
}

/** Polls `/api/state` until the server answers; false after `ms`. */
async function waitForServer(ms) {
  const until = Date.now() + ms;
  while (Date.now() < until) {
    try {
      // A refused localhost connection can take about 2 s to fail on Windows: cap each try.
      const res = await fetch("/api/state", { cache: "no-store", signal: AbortSignal.timeout(1000) });
      if (res.ok) return true;
    } catch {
      // Not up yet.
    }
    await new Promise((r) => setTimeout(r, 500));
  }
  return false;
}

/** Stopped screen. With `startLink`, Start opens `saydo://start`, which Windows hands to saydo.exe. */
function showStoppedScreen(avatar, startLink) {
  const how = startLink ? "Press Start to run it again" : "Start saydo.exe again";
  showPowerScreen(
    "Saydo has stopped",
    `Chats, routines and agents are stopped, and the vault was emptied. ${how}: this page reconnects by itself.`,
    avatar,
    "is-asleep",
    `<div class="power-actions">
      ${startLink ? `<a class="btn btn-primary" id="start-btn" href="saydo://start">Start Saydo</a>` : ""}
      <button type="button" class="btn ${startLink ? "btn-secondary" : "btn-primary"}" id="reconnect-btn">Reconnect</button>
    </div>
    <p class="power-hint" id="reconnect-note" role="status"></p>`
  );
  const note = document.getElementById("reconnect-note");
  // Watch for the server in the background, so starting Saydo is all it takes.
  setInterval(async () => {
    if (await waitForServer(1)) location.reload();
  }, 3000);
  const start = document.getElementById("start-btn");
  if (start) {
    start.addEventListener("click", () => {
      note.textContent = "Starting Saydo… If your browser asks, allow it to open saydo.exe.";
    });
  }
  document.getElementById("reconnect-btn").addEventListener("click", async (e) => {
    const btn = e.currentTarget;
    btn.disabled = true;
    note.textContent = "Looking for Saydo…";
    if (await waitForServer(2500)) {
      location.reload();
      return;
    }
    btn.disabled = false;
    note.textContent = startLink
      ? "Saydo is not running. Press Start Saydo, or double-click saydo.exe."
      : "Saydo is not running. Double-click saydo.exe to start it; this page reconnects by itself.";
  });
}

function post(url, body) {
  return api(url, { method: "POST", body: JSON.stringify(body) });
}

function showToast(msg, isError = false) {
  const el = document.getElementById("toast");
  el.textContent = msg;
  el.classList.toggle("is-error", isError);
  el.classList.add("is-visible");
  clearTimeout(state.toastTimer);
  state.toastTimer = setTimeout(() => el.classList.remove("is-visible"), isError ? 8000 : 4000);
}

function setFieldError(id, msg, focusTargetId = null) {
  const el = document.getElementById(id);
  if (!el) return;
  el.textContent = msg || "";
  el.hidden = !msg;
  if (msg && focusTargetId) {
    document.getElementById(focusTargetId)?.focus();
  }
}

async function withBusyButton(btn, busyLabel, fn) {
  const prevLabel = btn.textContent;
  btn.disabled = true;
  btn.setAttribute("aria-busy", "true");
  btn.textContent = busyLabel;
  try {
    return await fn();
  } finally {
    btn.disabled = false;
    btn.removeAttribute("aria-busy");
    btn.textContent = prevLabel;
  }
}

function escapeHtml(str) {
  return String(str)
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
}

// Safe, rich Markdown renderer: all text is HTML-escaped first, then fenced code blocks,
// headings, lists, blockquotes, horizontal rules, inline code, bold, and italic are formatted.
function formatInlineMarkdown(raw) {
  // Code spans are set aside first, so nothing inside them is read as emphasis. An asterisk
  // is emphasis only when it hugs a word: `rm *.tmp *.log` and `2 * 3 * 4` keep theirs.
  return escapeHtml(raw)
    .split(/(`[^`\n]+`)/)
    .map((part, i) => {
      if (!(i % 2)) {
        return part
          .replace(/\*\*([^*\n]+)\*\*/g, "<strong>$1</strong>")
          .replace(/(^|[\s(])\*(?=\S)([^*\n]*\S)\*(?![\w*])/g, "$1<em>$2</em>");
      }
      const inner = part.slice(1, -1);
      const visualLen = inner.replace(/&[a-z#0-9]+;/gi, "_").length;
      return visualLen > 45
        ? `<code class="code-long">${inner}</code>`
        : `<code>${inner}</code>`;
    })
    .join("");
}

function renderMarkdownBlocks(raw) {
  const lines = String(raw).split("\n");
  const out = [];
  let para = [];
  let listType = null;
  let listItems = [];

  const flushPara = () => {
    if (!para.length) return;
    out.push(`<p class="md-p">${para.map(formatInlineMarkdown).join("<br>")}</p>`);
    para = [];
  };
  const flushList = () => {
    if (!listType || !listItems.length) {
      listType = null;
      listItems = [];
      return;
    }
    const tag = listType;
    out.push(`<${tag} class="md-list">${listItems.map((i) => `<li>${formatInlineMarkdown(i)}</li>`).join("")}</${tag}>`);
    listType = null;
    listItems = [];
  };

  for (const line of lines) {
    const trimmed = line.trim();
    if (!trimmed) {
      flushPara();
      flushList();
      continue;
    }
    if (/^(-{3,}|\*{3,})$/.test(trimmed)) {
      flushPara();
      flushList();
      out.push('<hr class="md-hr" />');
      continue;
    }
    const h = /^(#{1,3})\s+(.+)$/.exec(trimmed);
    if (h) {
      flushPara();
      flushList();
      const lvl = Math.min(3, h[1].length) + 1;
      out.push(`<h${lvl} class="md-h">${formatInlineMarkdown(h[2])}</h${lvl}>`);
      continue;
    }
    if (trimmed.startsWith("> ")) {
      flushPara();
      flushList();
      out.push(`<blockquote class="md-quote">${formatInlineMarkdown(trimmed.slice(2))}</blockquote>`);
      continue;
    }
    const ul = /^[-*]\s+(.+)$/.exec(trimmed);
    if (ul) {
      flushPara();
      if (listType && listType !== "ul") flushList();
      listType = "ul";
      listItems.push(ul[1]);
      continue;
    }
    const ol = /^\d+[.)]\s+(.+)$/.exec(trimmed);
    if (ol) {
      flushPara();
      if (listType && listType !== "ol") flushList();
      listType = "ol";
      listItems.push(ol[1]);
      continue;
    }
    flushList();
    para.push(line);
  }
  flushPara();
  flushList();
  return out.join("");
}

function renderText(text) {
  const parts = [];
  const src = String(text);
  const fence = /```([a-zA-Z0-9_-]*)\n?([\s\S]*?)```/g;
  let lastIdx = 0;
  let match;
  while ((match = fence.exec(src)) !== null) {
    if (match.index > lastIdx) {
      parts.push(renderMarkdownBlocks(src.slice(lastIdx, match.index)));
    }
    const lang = match[1] ? escapeHtml(match[1]) : "code";
    const body = match[2].replace(/\n$/, "");
    parts.push(
      `<div class="code-block-wrap">
        <div class="code-block-head"><span translate="no">${lang}</span><button type="button" class="link-btn code-copy-btn" data-copy-code>Copy</button></div>
        <pre class="code-block"><code>${escapeHtml(body)}</code></pre>
      </div>`
    );
    lastIdx = fence.lastIndex;
  }
  if (lastIdx < src.length) {
    parts.push(renderMarkdownBlocks(src.slice(lastIdx)));
  }
  return parts.join("") || `<p class="md-p"></p>`;
}

// ---- Models: what answers, the model menu under the message box, and Settings > Models ----

function providerCatalogList() {
  return (state.app && state.app.providers) || (state.models && state.models.providers) || [];
}
function providerMeta(id) {
  if (!id) return null;
  return (
    (state.models && state.models.providers.find((p) => p.id === id)) ||
    (state.app && state.app.providers && state.app.providers.find((p) => p.id === id)) ||
    null
  );
}
// Runs on the user's own plan: no per-call price.
const onUserPlan = (id) => Boolean(providerMeta(id)?.user_plan);

const providerLabel = (id) => providerMeta(id)?.label || id || "";
const isCliProvider = (id) => providerMeta(id)?.kind === "cli";

function populateProviderSelect(selectEl, emptyLabel, showStatus = false) {
  if (!selectEl) return;
  const current = selectEl.value;
  const live = state.models ? state.models.providers : [];
  selectEl.innerHTML =
    `<option value="">${escapeHtml(emptyLabel)}</option>` +
    providerCatalogList()
      .map((p) => {
        const base = p.select_label || p.label;
        const entry = showStatus ? live.find((m) => m.id === p.id) : null;
        const text = entry && !entry.connected ? `${base} · not connected` : base;
        return `<option value="${escapeHtml(p.id)}">${escapeHtml(text)}</option>`;
      })
      .join("");
  selectEl.value = current;
}

// ---- Model fit: a hint whether a model suits an agent's work, read from names only ----
// ponytail: keyword guesses on the agent's text and the model id; read capabilities from the
// providers' model lists if the guesses mislead.
const CODING_WORK = /\b(engineer|developer|dev|coder|coding|code|program|software|frontend|backend|full-?stack|devops|debug|refactor|bug|test|qa|diff|commit|script|api|architect)/i;
const NOT_CHAT = /embed|tts|whisper|transcri|audio|speech|dall-e|image|imagen|veo|moderation|guard|rerank/i;
const CODE_MODEL = /codex|coder|devstral|codestral/i;
const STRONG_CODER = /opus|sonnet|gpt-5|gpt-4\.1|\bo[34]\b|o[34]-|gemini-[\d.]+-pro|neon|carbon|deepseek|kimi|glm-4\.[5-9]|qwen3/i;
// Size words only as their own part of the id: "gemini" holds "mini".
const LIGHT_MODEL = /(^|[-_.:/])(mini|nano|lite|tiny|small)\b|haiku|hydrogen|gemma|[:-](0\.\d|[1-8])b\b/i;
const CODING_CLIS = ["agy", "gemini-cli", "claude-code", "codex-cli", "hermes", "openclaw"];

// What an agent mostly does, from its name, role and instructions: "coding" or "general".
function agentWork(agent) {
	return CODING_WORK.test(`${agent.name || ""} ${agent.role || ""} ${agent.system_focus || ""}`) ? "coding" : "general";
}

// Short hint for `model` of `provider` and an agent doing `work`, or "" when nothing is known.
function modelFit(work, provider, model) {
	if (model && NOT_CHAT.test(model)) return "✕ Not a chat model";
	if (work !== "coding") return "";
	if (CODING_CLIS.includes(provider)) return "✓ Fits: coding agent with tools";
	if (!model) return "";
	// A code model wins over a small size; a small size wins over a strong family (`gpt-5-mini`).
	if (CODE_MODEL.test(model)) return "✓ Fits: made for code";
	if (LIGHT_MODEL.test(model)) return "⚠ Light model: weak at coding";
	if (STRONG_CODER.test(model)) return "✓ Fits: strong at code";
	return "";
}
const markHtml = (id, big = false) =>
  `<span class="mark${big ? " mark-lg" : ""}" aria-hidden="true">${escapeHtml(providerMeta(id)?.mark || "·")}</span>`;

function activeByoaLabel() {
  return (state.app && state.app.config && state.app.config.byoa_preset) || "agy";
}

function hasByoaReady() {
  return Boolean(state.app && state.app.byoa_available);
}

function mainModel() {
  return (state.app && state.app.config && state.app.config.main_model) || {};
}

// Something real can answer: a Gemini key, the folder's CLI, a chosen main model, or agents
// that each bring their own provider.
function hasLiveModel() {
  return Boolean(
    (state.app && state.app.api_key_configured) || hasByoaReady() || mainModel().provider || channelBringsOwnProvider()
  );
}

function resolvedBackend() {
  if (state.replyMode === "simulate" || !hasLiveModel()) return "simulate";
  return "auto";
}

// True when every agent the open chat talks to has its own provider, so neither a key nor the
// Cell's CLI is needed.
function channelBringsOwnProvider() {
  const team = teamById(state.activeChannel);
  const members = team && team.member_ids ? team.member_ids : [];
  const targets = agents().filter((a) =>
    team ? members.length === 0 || members.includes(a.id) : a.id === state.activeChannel
  );
  return targets.length > 0 && targets.every((a) => a.provider);
}

// What the folder answers with when an agent picks nothing itself.
function currentSelection() {
  if (resolvedBackend() === "simulate") return { demo: true };
  const main = mainModel();
  if (main.provider) return { provider: main.provider, model: main.model || null };
  if (state.app && state.app.api_key_configured) return { provider: "gemini-api", model: null };
  if (hasByoaReady()) return { provider: activeByoaLabel(), model: null };
  return { provider: null, model: null };
}

function tierModelLabel(tier) {
  if (tier === "hydrogen") return "Gemini 4 Hydrogen";
  if (tier === "carbon") return "Gemini 4 Carbon";
  if (tier === "neon") return "Gemini 4 Neon";
  return "Gemini · Auto";
}

function listedModelLabel(provider, model) {
  const entry = state.models && state.models.providers.find((p) => p.id === provider);
  const found = entry && entry.models.find((m) => m.id === model);
	const label = shortModelName(found ? found.label : model);
	return isCliProvider(provider) ? `${providerLabel(provider)} · ${label}` : label;
}

// Dated Claude ids read as a name: claude-haiku-4-5-20251001 is "Haiku 4.5".
// Effort-suffixed ids read as "gemini-helium · Low". Others pass through.
function shortModelName(id) {
  const raw = String(id || "");
  const m = /^claude-(opus|sonnet|haiku)-(\d+)(?:-(\d{1,2}))?(?:-\d{8})?$/.exec(raw);
  if (m) return `${m[1][0].toUpperCase()}${m[1].slice(1)} ${m[2]}${m[3] ? `.${m[3]}` : ""}`;
  const eff = /^(.*)-(low|medium|high|xhigh|extra)$/.exec(raw);
  if (eff && eff[1]) {
    const label = EFFORT_LABELS[eff[2] === "xhigh" ? "extra" : eff[2]];
    return label ? `${eff[1]} · ${label}` : raw;
  }
  return raw;
}

function selectionLabel(sel, tier) {
  if (sel.demo) return "Demo (offline)";
  if (!sel.provider) return "No model";
  if (sel.model) return listedModelLabel(sel.provider, sel.model);
  if (isCliProvider(sel.provider)) return providerLabel(sel.provider);
  if (sel.provider === "gemini-api" && tier) return tierModelLabel(tier);
  return `${providerMeta(sel.provider)?.short_label || providerLabel(sel.provider)} · Auto`;
}

// The chip shows what this chat will use: an agent's own model wins over the folder's.
function activeModelIndicator() {
  const folder = currentSelection();
  if (folder.demo) {
    return { label: "Demo (offline)", title: "Replies are simulated. Choose a model.", state: "idle" };
  }
  const agent = agentById(state.activeChannel);
  const team = agent ? null : teamById(state.activeChannel);
  const members = agent ? [agent] : team ? teamMembers(team) : agents();
  const own = members[0] && members[0].provider ? members[0] : null;
  const shared = own && members.every((m) => m.provider === own.provider && (m.model || "") === (own.model || ""));
  const sel = shared ? { provider: own.provider, model: own.model || null } : folder;
  const tier = members.length && members.every((m) => m.default_tier === members[0].default_tier) ? members[0].default_tier : null;
  const effort = menuScope().effort;
  const label = selectionLabel(sel, tier) + (effort ? ` · ${EFFORT_LABELS[effort]}` : "");
  if (!sel.provider) {
    return { label, title: "Nothing connected. Choose or connect a model.", state: "warn" };
  }
  const via = providerLabel(sel.provider);
  const entry = state.models?.providers?.find((p) => p.id === sel.provider);
  if (entry?.key_missing) {
    return {
      provider: sel.provider,
      label: `${label} · No key`,
      title: `${via} points at a remote endpoint with no API key loaded. Add a key in Settings, Models.`,
      state: "warn",
    };
  }
  if (entry && !entry.connected) {
    return {
      provider: sel.provider,
      label,
      title: `${via} is not connected${entry.error ? `: ${entry.error}` : ""}. Open Settings, Models.`,
      state: "warn",
    };
  }
  return {
    provider: sel.provider,
    label,
    title: `${label}${sel.model ? ` (${sel.model})` : ""} via ${via}${shared ? " (set on the agent)" : ""}`,
    state: "live",
  };
}

function updateModeIndicators() {
  const info = activeModelIndicator();
  const dot = document.getElementById("composer-mode-dot");
  dot.className = "mode-dot";
  if (info.state === "live") {
    dot.classList.add("is-live");
  } else if (info.state === "warn") {
    dot.classList.add("is-warn");
  }
  const modeBtn = document.getElementById("composer-mode-btn");
  modeBtn.title = info.title;
  modeBtn.setAttribute("aria-label", `Model, ${info.label}`);
  document.getElementById("composer-mode-label").textContent = info.label;
  const usageUrl = providerMeta(info.provider)?.usage_url;
  const planLink = document.getElementById("chatgpt-plan-link");
  planLink.hidden = !usageUrl;
  if (usageUrl) planLink.href = usageUrl;
  const computerBtn = document.getElementById("computer-status-btn");
  const compMode = (state.app && state.app.config && state.app.config.computer_use) || "off";
  computerBtn.hidden = compMode === "off";
  computerBtn.classList.toggle("is-control", compMode === "control");
	computerBtn.classList.toggle("is-dry", compMode === "dry_run");
  if (compMode === "observe") {
    computerBtn.textContent = "Screen: Observe";
  } else if (compMode === "dry_run") {
    computerBtn.textContent = "Screen: Dry run";
  } else if (compMode === "control") {
    computerBtn.textContent = "Screen: Control · Disarm";
  }
  const folder = currentSelection();
  document.getElementById("stat-api-key").textContent = folder.demo ? "Demo mode" : selectionLabel(folder);
  document.getElementById("stat-api-key").title = folder.model ? `${providerLabel(folder.provider)} · ${folder.model}` : "";
  const anything = hasLiveModel() || ((state.app && state.app.keyed_providers) || []).length > 0;
  document.getElementById("setup-banner").classList.toggle("is-hidden", anything);
}

const EFFORT_LABELS = { low: "Low", medium: "Medium", high: "High", extra: "Extra high" };

// Who the model menu sets: the agent whose chat is open, else the folder's main model. An
// agent that names no provider follows the folder (rakazo: the default is saved as none).
function menuScope() {
  const agent = agentById(state.activeChannel);
  if (agent) {
    return {
      agent,
      sel: agent.provider ? { provider: agent.provider, model: agent.model || null } : { follow: true },
      effort: agent.effort || null,
    };
  }
  return { agent: null, sel: currentSelection(), effort: mainModel().effort || null };
}

// Effort levels the model of `sel` takes, lowest first (from `/api/models`).
function effortLevels(sel) {
  const target = sel.follow ? currentSelection() : sel;
  if (target.demo || !state.models) return [];
  const entry = state.models.providers.find((p) => p.id === (target.provider || "gemini-api"));
  if (!entry) return [];
  const row = target.model && entry.models.find((m) => m.id === target.model);
  return row ? row.efforts : entry.efforts;
}

// Saves a model and effort for the menu's scope. An effort the new model cannot take is dropped.
async function saveScopeChoice(sel, effort) {
  const scope = menuScope();
  const keep = effort && effortLevels(sel).includes(effort) ? effort : null;
  const choice = sel.follow ? { provider: null, model: null, effort: keep } : { provider: sel.provider, model: sel.model || null, effort: keep };
  if (scope.agent) {
    state.app.agents = await post(`/api/agents/${encodeURIComponent(scope.agent.id)}/model`, choice);
  } else {
    renderAppState(await post("/api/models/main", choice));
  }
  updateModeIndicators();
  return keep;
}

async function pickEffort(level) {
  const scope = menuScope();
  try {
    await saveScopeChoice(scope.sel, level);
    // An open menu shows the level itself; a toast there would cover the control.
    if (modelMenuOpen()) {
      renderModelMenu();
      return;
    }
    const who = scope.agent ? scope.agent.name : "Folder";
    showToast(`${who} effort: ${level ? EFFORT_LABELS[level] : "model default"}`);
  } catch (err) {
    showToast(err.message, true);
  }
}

// Ctrl+Shift+E: the next effort level, after the last one back to the model default.
function cycleEffort() {
  const scope = menuScope();
  if (scope.sel.demo) return;
  const levels = effortLevels(scope.sel);
  if (!levels.length) {
    showToast("This model has no effort setting");
    return;
  }
  const order = [null, ...levels];
  pickEffort(order[(order.indexOf(scope.effort) + 1) % order.length]);
}

// `/api/models` lists live; the answer is kept until a provider or the folder changes.
async function loadModels(force = false) {
  if (!state.models || force) {
    state.models = await api("/api/models");
    updateModeIndicators();
  }
  return state.models;
}

function sameSelection(item, sel) {
  if (item.demo || sel.demo) return Boolean(item.demo && sel.demo);
  if (item.follow || sel.follow) return Boolean(item.follow && sel.follow);
  return item.provider === sel.provider && (item.model || null) === (sel.model || null);
}

// Rows of the model menu, grouped by provider, filtered by every word of `filter`.
function modelMenuGroups(filter) {
  const words = filter.trim().toLowerCase().split(/\s+/).filter(Boolean);
  const matches = (group, item) => {
    const hay = `${item.title} ${item.model || ""} ${item.detail || ""} ${group}`.toLowerCase();
    return words.every((w) => hay.includes(w));
  };
  const scope = menuScope();
  const sel = scope.sel;
  const groups = [];
  if (scope.agent) {
    groups.push({
      id: "default",
      label: "Default",
      items: [{ follow: true, title: "Folder's main model", detail: selectionLabel(currentSelection()) }],
    });
  }
  const providers = state.models ? state.models.providers.filter((p) => p.connected) : [];
  for (const p of providers.filter((p) => p.kind !== "cli")) {
    const items = [];
    if (p.auto) items.push({ provider: p.id, model: null, title: "Automatic", detail: p.auto_detail || "" });
    for (const m of p.models) {
      items.push({ provider: p.id, model: m.id, title: m.label, detail: m.label !== m.id ? m.id : "" });
    }
    groups.push({ id: p.id, label: p.label, items });
  }
	for (const p of providers.filter((p) => p.kind === "cli" && p.models.length)) {
		groups.push({
			id: "cli",
			label: p.label,
			items: [
				{
					provider: p.id,
					model: null,
					title: "Automatic",
					detail: p.auto_detail || "The CLI's own default model · its own sign-in",
				},
				...p.models.map((m) => ({ provider: p.id, model: m.id, title: m.label, detail: "" })),
			],
		});
	}
	const clis = providers.filter((p) => p.kind === "cli" && !p.models.length);
  if (clis.length) {
    groups.push({
      id: "cli",
      label: "Local CLIs",
      items: clis.map((p) => ({ provider: p.id, model: null, title: p.label, detail: "Its own sign-in and plan" })),
    });
  }
  // A chosen model the provider no longer lists stays on top of the providers (after "Default" in an agent's chat).
  const all = groups.flatMap((g) => g.items);
  if (!sel.follow && sel.provider && state.models && !all.some((i) => sameSelection(i, sel))) {
    groups.splice(scope.agent ? 1 : 0, 0, {
      id: sel.provider,
      label: "Chosen",
      items: [{ provider: sel.provider, model: sel.model, title: selectionLabel(sel), detail: `${providerLabel(sel.provider)} · not listed now` }],
    });
  }
  if (!scope.agent) {
    groups.push({
      id: "demo",
      label: "Offline",
      items: [{ demo: true, title: "Demo (offline)", detail: "Simulated replies, no model" }],
    });
  }
	// For an agent's chat, each model says whether it fits that agent's work.
	const work = scope.agent && agentWork(scope.agent);
	const withFit = (i) => {
		const fit = work && i.provider ? modelFit(work, i.provider, i.model) : "";
		return fit ? { ...i, detail: i.detail ? `${fit} · ${i.detail}` : fit } : i;
	};
  return groups
    .map((g) => ({ ...g, items: g.items.map(withFit).filter((i) => matches(g.label, i)).map((i) => ({ ...i, chosen: sameSelection(i, sel) })) }))
    .filter((g) => g.items.length);
}

function modelMenuOpen() {
  return !document.getElementById("model-menu").hidden;
}

function renderModelMenu() {
  const input = document.getElementById("model-search");
  const list = document.getElementById("model-list");
  const groups = modelMenuGroups(input.value);
  state.modelRows = groups.flatMap((g) => g.items);
  if (state.modelIndex >= state.modelRows.length) state.modelIndex = 0;
  let idx = 0;
  const loading = !state.models;
  list.innerHTML =
    groups
      .map((g, gi) => {
        const rows = g.items
          .map((item) => {
            const i = idx++;
            return `<div class="model-row${i === state.modelIndex ? " is-active" : ""}" role="option" id="model-opt-${i}" data-model-idx="${i}" aria-selected="${item.chosen}">
              <span class="row-text"><span class="row-title" translate="no">${escapeHtml(item.title)}</span>${
                item.detail ? `<span class="row-detail">${escapeHtml(item.detail)}</span>` : ""
              }</span>
              <svg class="row-check" viewBox="0 0 24 24" aria-hidden="true"><path d="m5 12.5 4.5 4.5L19 7.5"/></svg>
            </div>`;
          })
          .join("");
        return `<div class="model-group" role="group" aria-labelledby="model-group-${gi}">
          <div class="model-group-head" id="model-group-${gi}">${["demo", "cli", "default"].includes(g.id) ? "" : markHtml(g.id)}<span>${escapeHtml(g.label)}</span></div>${rows}</div>`;
      })
      .join("") +
    (loading ? `<p class="model-menu-empty">Looking for models…</p>` : "") +
    (!loading && !state.modelRows.length ? `<p class="model-menu-empty">No matching models</p>` : "");
  renderEffortChoices();
  if (state.modelRows.length) {
    input.setAttribute("aria-activedescendant", `model-opt-${state.modelIndex}`);
    document.getElementById(`model-opt-${state.modelIndex}`)?.scrollIntoView({ block: "nearest" });
  } else {
    input.removeAttribute("aria-activedescendant");
  }
}

// The effort levels of the chosen model, as one row of buttons under the list.
function renderEffortChoices() {
  const box = document.getElementById("model-effort");
  const scope = menuScope();
  const levels = scope.sel.demo ? [] : effortLevels(scope.sel);
  box.hidden = !levels.length;
  if (!levels.length) return;
  const option = (level, title) =>
    `<button type="button" class="effort-opt" role="radio" aria-checked="${scope.effort === level}" data-effort="${level || ""}">${title}</button>`;
  box.innerHTML = `<span class="effort-label" id="model-effort-label">Effort</span>
    <div class="effort-seg" role="radiogroup" aria-labelledby="model-effort-label">${option(null, "Default")}${levels
      .map((level) => option(level, EFFORT_LABELS[level]))
      .join("")}</div>`;
}

function openModelMenu() {
  const menu = document.getElementById("model-menu");
  const input = document.getElementById("model-search");
  const agent = agentById(state.activeChannel);
  const note = document.getElementById("model-menu-note");
  // A leftover info toast would sit over the effort control; the menu shows the same state.
  const toast = document.getElementById("toast");
  if (!toast.classList.contains("is-error")) toast.classList.remove("is-visible");
  note.hidden = false;
  note.textContent = agent
    ? `For ${agent.name} only. Other agents keep their own choice.`
    : "The folder's main model. Agents with their own model keep it.";
  input.value = "";
  state.modelIndex = Math.max(0, modelMenuGroups("").flatMap((g) => g.items).findIndex((i) => i.chosen));
  menu.hidden = false;
  document.getElementById("composer-mode-btn").setAttribute("aria-expanded", "true");
  renderModelMenu();
  input.focus();
  // Show what is known at once, then the live list.
  loadModels(true)
    .then(() => {
      if (modelMenuOpen()) {
        state.modelIndex = Math.max(0, modelMenuGroups(input.value).flatMap((g) => g.items).findIndex((i) => i.chosen));
        renderModelMenu();
        updateModeIndicators();
      }
    })
    .catch((e) => showToast(e.message, true));
}

function closeModelMenu(returnFocus = true) {
  if (!modelMenuOpen()) return;
  document.getElementById("model-menu").hidden = true;
  document.getElementById("composer-mode-btn").setAttribute("aria-expanded", "false");
  if (returnFocus) document.getElementById("composer-mode-btn").focus();
}

async function chooseModel(item) {
  closeModelMenu();
  if (item.demo) {
    state.replyMode = "simulate";
    localStorage.setItem("saydo_reply_mode", "simulate");
    updateModeIndicators();
    showToast("Demo mode: replies are simulated");
    return;
  }
  state.replyMode = "auto";
  localStorage.setItem("saydo_reply_mode", "auto");
  const scope = menuScope();
  try {
    await saveScopeChoice(item, scope.effort);
    const name = item.follow ? "the folder's main model" : selectionLabel({ provider: item.provider, model: item.model });
    showToast(scope.agent ? `${scope.agent.name} now uses ${name}` : `Now using ${name}`);
  } catch (err) {
    showToast(err.message, true);
  }
}

function providerDetail(p) {
  if (p.error) return p.error;
  if (p.kind === "cli") return p.connected ? "Found on this computer" : "Not found on PATH";
  if (p.connected) {
    const count = p.models.length;
    const where = p.kind === "local" && p.base_url ? ` · ${p.base_url}` : "";
    if (p.user_plan) return `${count} ${count === 1 ? "model" : "models"} · Using ${p.label} plan`;
    if (p.key_missing) return `${count} ${count === 1 ? "model" : "models"} · no key loaded${where}`;
    return `${count} ${count === 1 ? "model" : "models"}${p.has_key ? " · key in memory" : ""}${where}`;
  }
  if (p.sign_in_label && !p.accepts_key) return `Sign in with your ${p.label} account`;
  if (p.kind === "local" && !p.has_default_url) return "Add the address of an endpoint";
  if (p.kind === "local") return "Not running on this computer";
  return "Add an API key";
}

function providerRowHtml(p) {
  const noKey = p.connected && p.key_missing;
  const status = p.error ? "Problem" : noKey ? "No key" : p.connected ? "Connected" : p.kind === "local" ? "Not running" : "Not connected";
  const statusClass = p.error || noKey ? "is-warn" : p.connected ? "is-ok" : "";
  const action = noKey ? "Add key" : p.kind === "local" ? (p.connected ? "Change address" : "Connect") : p.has_key ? "Change key" : "Connect";
  const removable = p.has_key || Boolean(p.has_custom_url);
  const testable = p.connected || p.has_key || Boolean(p.has_custom_url) || p.kind === "local";
  const keyField =
    p.accepts_key
      ? `<label class="field-label" for="pkey-${p.id}">API key${p.needs_key ? "" : " (optional)"}</label>
         <input class="input" id="pkey-${p.id}" name="api_key" type="password" autocomplete="off" spellcheck="false" placeholder="${p.has_key ? "Leave blank to keep the current key" : "Paste the key"}" />
         ${p.has_key && !p.needs_key ? `<label class="choice"><input type="checkbox" name="clear_key" /><span>Remove saved key</span></label>` : ""}`
      : "";
  const urlField =
    p.kind === "local"
      ? `<label class="field-label" for="purl-${p.id}">Address</label>
         <input class="input" id="purl-${p.id}" name="base_url" type="url" autocomplete="off" spellcheck="false" value="${escapeHtml(p.base_url || "")}" placeholder="${escapeHtml(p.url_placeholder || "http://127.0.0.1:1234/v1")}" data-has-custom-url="${p.has_custom_url ? "1" : ""}" data-has-default="${p.has_default_url ? "1" : ""}" />`
      : "";
  return `<div class="provider-row${p.connected && !noKey ? " is-connected" : ""}" data-provider="${p.id}">
    ${markHtml(p.id, true)}
    <div class="provider-main">
      <div class="provider-name"><span translate="no">${escapeHtml(p.label)}</span><span class="status-pill ${statusClass}">${status}</span></div>
      <p class="provider-detail${p.error ? " is-error" : ""}">${escapeHtml(providerDetail(p))}</p>
    </div>
    <div class="provider-actions">
      ${p.sign_in_label && !p.has_key ? `<button type="button" class="btn btn-primary btn-sm" data-provider-sign-in="${p.id}">${escapeHtml(p.sign_in_label)}</button>` : ""}
      ${p.usage_url && p.has_key ? `<a class="btn-ghost btn-sm" href="${escapeHtml(p.usage_url)}" target="_blank" rel="noopener">Manage usage</a>` : ""}
      ${testable ? `<button type="button" class="btn-ghost btn-sm" data-provider-test="${p.id}">Test</button>` : ""}
      ${p.accepts_key || p.kind === "local" ? `<button type="button" class="btn btn-secondary btn-sm" data-provider-open="${p.id}" aria-expanded="false" aria-controls="pform-${p.id}">${action}</button>` : ""}
      ${removable ? `<button type="button" class="btn-ghost btn-sm" data-provider-remove="${p.id}">Disconnect</button>` : ""}
    </div>
    <form class="provider-form" id="pform-${p.id}" data-provider-form="${p.id}" novalidate hidden>
      ${urlField}${keyField}
      <p class="setting-hint">${escapeHtml(p.key_help || "")}</p>
      <p class="field-error" role="alert" hidden></p>
      <div class="inline-actions">
        <button type="submit" class="btn btn-primary btn-sm">Check and save</button>
        <button type="button" class="btn-ghost btn-sm" data-provider-cancel="${p.id}">Cancel</button>
      </div>
    </form>
  </div>`;
}

function cliRowHtml(p) {
  return `<div class="provider-row is-compact${p.connected ? " is-connected" : ""}">
    ${markHtml(p.id, true)}
    <div class="provider-main">
      <div class="provider-name"><span translate="no">${escapeHtml(p.label)}</span><span class="status-pill ${p.connected ? "is-ok" : ""}">${p.connected ? "Found" : "Not found"}</span></div>
    </div>
  </div>`;
}

async function renderProviderSettings(force = false) {
  const list = document.getElementById("provider-list");
  const clis = document.getElementById("cli-list");
  list.setAttribute("aria-busy", "true");
  try {
    const data = await loadModels(force);
    list.innerHTML = data.providers.filter((p) => p.kind !== "cli").map(providerRowHtml).join("");
    clis.innerHTML = data.providers.filter((p) => p.kind === "cli").map(cliRowHtml).join("");
  } catch (err) {
    list.innerHTML = `<p class="field-error">${escapeHtml(err.message)}</p>`;
  } finally {
    list.setAttribute("aria-busy", "false");
  }
}

function toggleProviderForm(id, open) {
  const form = document.getElementById(`pform-${id}`);
  const btn = document.querySelector(`[data-provider-open="${id}"]`);
  if (!form) return;
  form.hidden = !open;
  btn?.setAttribute("aria-expanded", String(open));
  if (open) form.querySelector("input")?.focus();
  else btn?.focus();
}

async function testProvider(id, btn) {
  const row = btn.closest(".provider-row");
  try {
    await withBusyButton(btn, "Testing…", async () => {
      const result = await post(`/api/providers/${encodeURIComponent(id)}/test`, {});
      if (row) {
        row.classList.toggle("is-connected", Boolean(result.ok));
        const pill = row.querySelector(".status-pill");
        if (pill) {
          pill.textContent = result.ok ? "Connected" : "Problem";
          pill.className = `status-pill ${result.ok ? "is-ok" : "is-warn"}`;
        }
        const detail = row.querySelector(".provider-detail");
        if (detail) {
          detail.textContent = result.detail;
          detail.classList.toggle("is-error", !result.ok);
        }
      }
      showToast(result.detail, !result.ok);
    });
  } catch (err) {
    showToast(err.message, true);
  }
}

async function connectProvider(id, form) {
  const error = form.querySelector(".field-error");
  const key = form.querySelector('[name="api_key"]');
  const url = form.querySelector('[name="base_url"]');
  const clearKeyEl = form.querySelector('[name="clear_key"]');
  const rawKey = key ? key.value.trim() : "";
  const rawUrl = url ? url.value.trim() : "";
  const clearKey = Boolean(clearKeyEl?.checked) && !rawKey;
  const clearBaseUrl = Boolean(
    url && !rawUrl && url.dataset.hasCustomUrl === "1" && url.dataset.hasDefault === "1"
  );
  error.hidden = true;
  const wasDemo = resolvedBackend() === "simulate";
  const submit = form.querySelector('[type="submit"]');
  try {
    await withBusyButton(submit, "Checking…", async () => {
      const entry = await post("/api/providers", {
        provider: id,
        api_key: rawKey || null,
        base_url: rawUrl || null,
        clear_key: clearKey,
        clear_base_url: clearBaseUrl,
      });
      if (key) key.value = "";
      if (clearKeyEl) clearKeyEl.checked = false;
      // The first model connected becomes the folder's model, so the next message uses it.
      const model = entry.auto ? null : entry.models[0] && entry.models[0].id;
      if (wasDemo && !mainModel().provider && (entry.auto || model)) {
        state.replyMode = "auto";
        localStorage.setItem("saydo_reply_mode", "auto");
        renderAppState(await post("/api/models/main", { provider: id, model: model || null }));
      } else {
        await refreshState();
      }
      await renderProviderSettings(true);
      const count = entry.models.length;
      showToast(`${entry.label} connected · ${count} ${count === 1 ? "model" : "models"}`);
    });
  } catch (err) {
    error.textContent = err.message;
    error.hidden = false;
	}
}

// Shown once, after the first ChatGPT sign-in, as OpenAI's guidelines ask.
function showChatGptNotice() {
	if (localStorage.getItem("saydo_chatgpt_notice")) return;
	const dialog = document.getElementById("chatgpt-notice");
	dialog.addEventListener("close", () => localStorage.setItem("saydo_chatgpt_notice", "1"), { once: true });
	dialog.showModal();
}

// A browser sign-in (OpenRouter, ChatGPT): the server answers the sign-in page and takes the browser back on
// its own listener; the attempt's status is checked every 2 s until it is no longer waiting.
async function signInProvider(id, button) {
	// Opened before the request so the popup blocker sees the click.
	const win = window.open("", "_blank");
	const wasDemo = resolvedBackend() === "simulate";
	try {
		await withBusyButton(button, "Waiting for sign-in…", async () => {
			const { url } = await post(`/api/providers/${encodeURIComponent(id)}/sign-in`, {});
			if (win) {
				win.opener = null;
				win.location = url;
			} else {
				window.open(url, "_blank", "noopener");
			}
			let status = "waiting";
			while (status === "waiting") {
				await new Promise((r) => setTimeout(r, 2000));
				({ status } = await api(`/api/providers/${encodeURIComponent(id)}/sign-in`));
			}
			if (status !== "done") throw new Error(status || "Sign-in was not completed.");
			const entry = (await loadModels(true)).providers.find((p) => p.id === id);
			if (wasDemo && !mainModel().provider) {
				state.replyMode = "auto";
				localStorage.setItem("saydo_reply_mode", "auto");
				renderAppState(await post("/api/models/main", { provider: id, model: (entry && entry.models[0] && entry.models[0].id) || null }));
			} else {
				await refreshState();
			}
			await renderProviderSettings(true);
			showToast(`Signed in to ${providerLabel(id)}`);
			if (id === "chatgpt") showChatGptNotice();
		});
	} catch (err) {
		win?.close();
		showToast(err.message, true);
	}
}

async function disconnectProvider(id) {
  try {
    renderAppState(await api(`/api/providers/${encodeURIComponent(id)}`, { method: "DELETE" }));
    await renderProviderSettings(true);
    showToast(`${providerLabel(id)} disconnected`);
  } catch (err) {
    showToast(err.message, true);
  }
}

// Settings > Integrations: MCP servers of the active folder. A token typed here goes to the
// memory-only vault; the folder's config holds only its {{SECRET:mcp_<name>}} placeholder.
// Apps are remote servers checked to answer without an account, plus GitHub with a token.
const MCP_PRESETS = [
  { id: "context7", name: "Context7", url: "https://mcp.context7.com/mcp", desc: "Current docs for libraries and frameworks" },
  { id: "deepwiki", name: "DeepWiki", url: "https://mcp.deepwiki.com/mcp", desc: "Ask about public GitHub repositories" },
  { id: "microsoft-learn", name: "Microsoft Learn", url: "https://learn.microsoft.com/api/mcp", desc: "Microsoft and Azure documentation" },
  { id: "aws-knowledge", name: "AWS Knowledge", url: "https://knowledge-mcp.global.api.aws", desc: "AWS documentation and regional availability" },
  { id: "cloudflare-docs", name: "Cloudflare Docs", url: "https://docs.mcp.cloudflare.com/mcp", desc: "Cloudflare developer documentation" },
  { id: "exa", name: "Exa", url: "https://mcp.exa.ai/mcp", desc: "Web search and page reading" },
  { id: "firecrawl", name: "Firecrawl", url: "https://mcp.firecrawl.dev/mcp", desc: "Scrape and search web pages" },
  { id: "huggingface", name: "Hugging Face", url: "https://huggingface.co/mcp", desc: "Models, datasets and Spaces" },
  {
    id: "github",
    name: "GitHub",
    url: "https://api.githubcopilot.com/mcp/",
    desc: "Repositories, issues and pull requests",
    auth: "bearer",
    tokenLabel: "Personal access token",
    help: "https://github.com/settings/personal-access-tokens",
  },
  {
    id: "apify",
    name: "Apify",
    url: "https://mcp.apify.com/?tools=actors,docs,solutionssmart/turbo-google-map-scraper,solutionssmart/turbo-website-content-crawler,solutionssmart/fast-youtube-email-scraper,solutionssmart/fast-threads-scraper,solutionssmart/fast-instagram-scraper",
    desc: "Run Actors, web scrapers and Apify storage",
    auth: "bearer",
    tokenLabel: "API token",
    help: "https://console.apify.com/settings/integrations",
    examples: [
      {
        id: "goal-apify-google-maps",
        serverId: "apify-google-maps",
        label: "Turbo Google Map Scraper",
        url: "https://apify.com/solutionssmart/turbo-google-map-scraper",
        mcpUrl: "https://solutionssmart--turbo-google-map-scraper.apify.actor/mcp",
      },
      {
        id: "goal-apify-website-crawler",
        label: "Turbo Website Content Crawler",
        url: "https://apify.com/solutionssmart/turbo-website-content-crawler",
      },
      {
        id: "goal-apify-youtube-emails",
        serverId: "apify-youtube-emails",
        label: "Fast YouTube Email Scraper",
        url: "https://apify.com/solutionssmart/fast-youtube-email-scraper",
        mcpUrl: "https://solutionssmart--fast-youtube-email-scraper.apify.actor/mcp",
      },
      {
        id: "goal-apify-threads",
        serverId: "apify-threads",
        label: "Fast Threads Scraper",
        url: "https://apify.com/solutionssmart/fast-threads-scraper",
        mcpUrl: "https://solutionssmart--fast-threads-scraper.apify.actor/mcp",
      },
      {
        id: "goal-apify-instagram",
        serverId: "apify-instagram",
        label: "Fast Instagram Scraper",
        url: "https://apify.com/solutionssmart/fast-instagram-scraper",
        mcpUrl: "https://solutionssmart--fast-instagram-scraper.apify.actor/mcp",
      },
    ],
  },
  {
    id: "zapier",
    name: "Zapier",
    url: "https://mcp.zapier.com/api/v1/connect",
    desc: "Run Zapier actions across apps via Streamable HTTP",
    auth: "bearer",
    tokenLabel: "Connection token",
    help: "https://mcp.zapier.com",
    link: "https://mcp.zapier.com",
    hint: "Requires a Zapier MCP token. Note: Tokens are currently session-only and must be re-entered after restart.",
  },
  {
    id: "n8n",
    name: "n8n",
    url: "",
    urlPlaceholder: "https://<your-n8n-host>/mcp-server/http",
    desc: "Call n8n instance MCP or workflow MCP Server Trigger nodes",
    auth: "bearer",
    tokenLabel: "Bearer token",
    help: "https://docs.n8n.io/advanced-ai/accessing-n8n-mcp-server/",
    hint: "Provide your n8n MCP server URL and Bearer token. Note: Tokens are currently session-only.",
  },
];
const mcpTests = {};
let mcpToolsOpen = null;
let mcpEditing = null;
let mcpRendered = "";
let mcpCell = null;

// The code graph is switched under Behaviour, so it is not listed here.
const mcpServers = () => ((state.app && state.app.config.mcp_servers) || []).filter((s) => s.name !== "codegraph");

function mcpTokenMissing(server) {
  const have = new Set(((state.app && state.app.secrets) || []).map((s) => s.handle));
  return Object.values(server.headers || {}).some((v) =>
    [...String(v).matchAll(/\{\{SECRET:([^}]+)\}\}/g)].some((m) => !have.has(m[1]))
  );
}

// The header that carries the token typed into this form, if any.
function mcpAuthHeader(server) {
  const placeholder = `{{SECRET:mcp_${server.name}}}`;
  return Object.keys(server.headers || {}).find((k) => String(server.headers[k]).includes(placeholder));
}

function mcpToolsHtml(server, tools) {
  const readOnly = new Set(server.read_only_tools || []);
  const marked = tools.filter((t) => readOnly.has(t.name)).length;
  const rows = tools
    .map(
      (t) => `<label class="check-row"><input type="checkbox" value="${escapeHtml(t.name)}"${readOnly.has(t.name) ? " checked" : ""} />
        <span><code translate="no">${escapeHtml(t.name)}</code>${t.summary ? ` · ${escapeHtml(t.summary)}` : ""}${t.read_only_hint ? " · <em>the server says it only reads</em>" : ""}</span></label>`
    )
    .join("");
  return `<details class="mcp-tools"${mcpToolsOpen === server.name ? " open" : ""}>
    <summary>${tools.length} ${tools.length === 1 ? "tool" : "tools"} · ${marked} marked read-only</summary>
    <form data-mcp-tools="${escapeHtml(server.name)}">
      <p>Tick the tools that only read. In plan mode and for advisors, agents may call only these.</p>
      ${rows}
      <div class="inline-actions"><button type="submit" class="btn btn-secondary btn-sm">Save read-only tools</button></div>
    </form>
  </details>`;
}

function mcpExamplesHtml(preset) {
  if (!preset || !preset.examples || !preset.examples.length) return "";
  const addedUrls = new Set(mcpServers().map((s) => s.url));
  const items = preset.examples
    .map((ex) => {
      const serverAction = !ex.mcpUrl
        ? ""
        : addedUrls.has(ex.mcpUrl)
          ? `<span class="status-pill is-ok">Server added</span>`
          : `<button type="button" class="btn-ghost btn-sm" data-mcp-actor="${escapeHtml(ex.id)}" data-mcp-preset-id="${escapeHtml(preset.id)}">Connect server</button>`;
      return `<div class="inline-actions">
        <button type="button" class="btn btn-secondary btn-sm" data-mcp-template="${escapeHtml(ex.id)}">Use template</button>
        ${serverAction}
        <a href="${escapeHtml(ex.url)}" target="_blank" rel="noopener noreferrer">${escapeHtml(ex.label)}</a>
      </div>`;
    })
    .join("");
  return `<details class="mcp-tools">
    <summary>${preset.examples.length} example templates</summary>
    <div style="display:flex;flex-direction:column;gap:6px;margin-top:8px">${items}</div>
  </details>`;
}

function mcpServerRowHtml(server) {
  const test = mcpTests[server.name];
  const preset = MCP_PRESETS.find((p) => p.id === server.name || (server.url && p.url === server.url));
  const missing = mcpTokenMissing(server);
  const [status, statusClass] = missing
    ? ["Token needed", "is-warn"]
    : !test
      ? ["Not checked", ""]
      : test.ok
        ? ["Working", "is-ok"]
        : ["Not working", "is-warn"];
  const failed = test && !test.ok;
  const where = server.url || [server.command, ...(server.args || [])].join(" ");
  const name = escapeHtml(server.name);
  return `<div class="provider-row${test && test.ok ? " is-connected" : ""}">
    <span class="mark mark-lg" aria-hidden="true">${escapeHtml(server.name[0].toUpperCase())}</span>
    <div class="provider-main">
      <div class="provider-name"><span translate="no">${name}</span><span class="status-pill ${statusClass}">${status}</span></div>
      <p class="provider-detail${failed ? " is-error" : ""}">${escapeHtml(failed ? test.error : where)}</p>
    </div>
    <div class="provider-actions">
      <button type="button" class="btn btn-secondary btn-sm" data-mcp-test="${name}" aria-label="Test ${name}">Test</button>
      <button type="button" class="btn-ghost btn-sm" data-mcp-edit="${name}" aria-label="${missing ? "Add token for" : "Edit"} ${name}">${missing ? "Add token" : "Edit"}</button>
      <button type="button" class="btn-ghost btn-sm" data-mcp-remove="${name}" aria-label="Remove ${name}">Remove</button>
    </div>
    ${test && test.ok && test.tools.length ? mcpToolsHtml(server, test.tools) : ""}
    ${mcpExamplesHtml(preset)}
  </div>`;
}

function renderMcpCatalog() {
  const query = document.getElementById("mcp-search").value.trim().toLowerCase();
  const servers = mcpServers();
  const isAdded = (p) => servers.some((s) => s.name === p.id || (p.url && s.url === p.url));
  const rows = MCP_PRESETS.filter((p) => !query || `${p.name} ${p.desc}`.toLowerCase().includes(query));
  document.getElementById("mcp-catalog").innerHTML = rows.length
    ? rows
        .map(
          (p) => `<div class="provider-row is-compact${isAdded(p) ? " is-connected" : ""}">
    <span class="mark mark-lg" aria-hidden="true">${escapeHtml(p.name[0])}</span>
    <div class="provider-main">
      <div class="provider-name"><span translate="no">${escapeHtml(p.name)}</span>${p.auth ? `<span class="status-pill">Token</span>` : ""}</div>
      <p class="provider-detail">${escapeHtml(p.desc)}</p>
    </div>
    <div class="provider-actions">${
      isAdded(p)
        ? `<span class="status-pill is-ok">Added</span>`
        : `<button type="button" class="btn btn-secondary btn-sm" data-mcp-preset="${p.id}" aria-label="Add ${escapeHtml(p.name)}">Add</button>`
    }</div>
    ${isAdded(p) ? "" : mcpExamplesHtml(p)}
  </div>`
        )
        .join("")
    : `<p class="muted-line">No apps match your search.</p>`;
}

// Runs on every state refresh; the list is rebuilt only when something it shows changed, so
// ticks being made in a tool list survive.
function renderMcpSettings(force = false) {
  // Test results belong to the folder they were made in.
  const cell = state.app && state.app.active_cell;
  if (cell !== mcpCell) {
    mcpCell = cell;
    Object.keys(mcpTests).forEach((name) => delete mcpTests[name]);
    mcpToolsOpen = null;
  }
  const servers = mcpServers();
  const handles = ((state.app && state.app.secrets) || []).map((s) => s.handle);
  const signature = JSON.stringify([servers, handles, mcpTests, mcpToolsOpen]);
  if (!force && signature === mcpRendered) return;
  mcpRendered = signature;
  document.getElementById("mcp-server-list").innerHTML = servers.map(mcpServerRowHtml).join("");
  document.getElementById("mcp-empty").hidden = servers.length > 0;
  renderMcpCatalog();
}

function syncMcpForm() {
  const form = document.getElementById("mcp-form");
  const kind = form.querySelector('[name="mcp_kind"]:checked').value;
  const auth = kind === "url" ? form.mcp_auth.value : "none";
  form.querySelectorAll("[data-mcp-kind]").forEach((el) => (el.hidden = el.dataset.mcpKind !== kind));
  form.querySelector('[data-mcp-auth="header"]').hidden = auth !== "header";
  form.querySelector('[data-mcp-auth="token"]').hidden = auth === "none";
}

function openMcpForm(server = null, preset = null) {
  const form = document.getElementById("mcp-form");
  form.reset();
  setFieldError("mcp-error", "");
  mcpEditing = server;
  const authHeader = server && mcpAuthHeader(server);
  const bearer = authHeader && authHeader.toLowerCase() === "authorization" && server.headers[authHeader].startsWith("Bearer ");
  form.mcp_name.value = server ? server.name : preset ? preset.id : "";
  form.mcp_name.readOnly = Boolean(server);
  form.querySelector(`[name="mcp_kind"][value="${server && !server.url ? "command" : "url"}"]`).checked = true;
  form.mcp_url.value = (server && server.url) || (preset && preset.url) || "";
  form.mcp_url.placeholder = (preset && preset.urlPlaceholder) || "https://example.com/mcp";
  form.mcp_command.value = (server && server.command) || "";
  form.mcp_args.value = ((server && server.args) || []).join("\n");
  form.mcp_auth.value = preset ? preset.auth || "none" : !authHeader ? "none" : bearer ? "bearer" : "header";
  if (authHeader && !bearer) form.mcp_header.value = authHeader;
  form.mcp_token.placeholder = authHeader && !mcpTokenMissing(server) ? "Leave blank to keep the current token" : "Paste the token";
  document.getElementById("mcp-token-label").textContent = (preset && preset.tokenLabel) || "Token";
  const help = document.getElementById("mcp-token-help");
  help.hidden = !(preset && (preset.help || preset.link));
  if (preset && (preset.help || preset.link)) help.href = preset.help || preset.link;
  const hintEl = document.getElementById("mcp-form-hint");
  if (hintEl) {
    hintEl.textContent = (preset && preset.hint) || "";
    hintEl.hidden = !(preset && preset.hint);
  }
  document.getElementById("mcp-save-btn").textContent = server ? "Save and test" : "Add and test";
  syncMcpForm();
  form.hidden = false;
  document.getElementById("mcp-add-btn").setAttribute("aria-expanded", "true");
  form.scrollIntoView({ block: "nearest" });
  // The first visible field still empty, usually the token.
  [...form.querySelectorAll('input:not([type="radio"]):not([readonly])')]
    .find((el) => !el.closest("[hidden]") && !el.value)
    ?.focus();
}

function closeMcpForm() {
  document.getElementById("mcp-form").hidden = true;
  mcpEditing = null;
  const btn = document.getElementById("mcp-add-btn");
  btn.setAttribute("aria-expanded", "false");
  btn.focus();
}

async function testMcpServer(name) {
  const result = await post(`/api/mcp/servers/${encodeURIComponent(name)}/test`, {});
  mcpTests[name] = result;
  mcpToolsOpen = result.ok ? name : null;
  renderMcpSettings();
  const count = result.tools.length;
  showToast(result.ok ? `${name} is running · ${count} ${count === 1 ? "tool" : "tools"}` : `${name} is not working`, !result.ok);
}

// Builds the request from the form; returns an error message instead when something is missing.
function mcpRequestFromForm(form) {
  const editing = mcpEditing;
  const name = form.mcp_name.value.trim().toLowerCase();
  const kind = form.querySelector('[name="mcp_kind"]:checked').value;
  const auth = kind === "url" ? form.mcp_auth.value : "none";
  const header = auth === "bearer" ? "Authorization" : form.mcp_header.value.trim();
  const tokenValue = form.mcp_token.value.trim();
  if (!name) return ["Add a server name.", "mcp-name"];
  if (kind === "url" && !/^https?:\/\/\S+$/i.test(form.mcp_url.value.trim())) {
    return ["Add the server URL, starting with https://.", "mcp-url"];
  }
  if (kind === "command" && !form.mcp_command.value.trim()) return ["Add the program to start.", "mcp-command"];
  if (auth === "header" && !header) return ["Add the header name.", "mcp-header"];

  // The old token header goes; it comes back below only when the token is kept as it is.
  const headers = kind === "url" ? { ...((editing && editing.headers) || {}) } : {};
  const oldHeader = editing && mcpAuthHeader(editing);
  const oldValue = oldHeader && headers[oldHeader];
  if (oldHeader) delete headers[oldHeader];
  let token = null;
  if (auth !== "none" && tokenValue) {
    token = { header, prefix: auth === "bearer" ? "Bearer " : "", value: tokenValue };
  } else if (auth !== "none") {
    const keep = oldHeader && oldHeader.toLowerCase() === header.toLowerCase() && !mcpTokenMissing(editing);
    if (!keep) return ["Paste the token.", "mcp-token"];
    headers[oldHeader] = oldValue;
  }
  const where =
    kind === "url"
      ? { url: form.mcp_url.value.trim() }
      : {
          command: form.mcp_command.value.trim(),
          args: form.mcp_args.value.split("\n").map((a) => a.trim()).filter(Boolean),
        };
  return {
    name,
    replace: Boolean(editing),
    ...where,
    headers,
    read_only_tools: (editing && editing.read_only_tools) || [],
    token,
  };
}

async function saveMcpServer(form) {
  setFieldError("mcp-error", "");
  const body = mcpRequestFromForm(form);
  if (Array.isArray(body)) {
    setFieldError("mcp-error", body[0], body[1]);
    return;
  }
  try {
    await withBusyButton(document.getElementById("mcp-save-btn"), "Testing…", async () => {
      renderAppState(await post("/api/mcp/servers", body));
      closeMcpForm();
      await testMcpServer(body.name);
    });
  } catch (err) {
    setFieldError("mcp-error", err.message);
  }
}

async function addMcpPreset(btn) {
  const preset = MCP_PRESETS.find((p) => p.id === btn.dataset.mcpPreset);
  if (preset.auth) {
    openMcpForm(null, preset);
    return;
  }
  try {
    await withBusyButton(btn, "Adding…", async () => {
      renderAppState(await post("/api/mcp/servers", { name: preset.id, url: preset.url }));
      await testMcpServer(preset.id);
    });
  } catch (err) {
    showToast(err.message, true);
  }
}

async function saveMcpReadOnly(form) {
  const server = mcpServers().find((s) => s.name === form.dataset.mcpTools);
  const read_only_tools = [...form.querySelectorAll("input:checked")].map((input) => input.value);
  renderAppState(await post("/api/mcp/servers", { ...server, replace: true, read_only_tools }));
  showToast(`Saved · ${read_only_tools.length} read-only`);
}

// Settings > Integrations: Outbound & Inbound webhooks.
const WEBHOOK_PRESETS = {
  make: { name: "make", placeholder: "https://hook.eu1.make.com/...", desc: "Trigger a Make.com Custom Webhook scenario", auth: "none" },
  zapier: { name: "zapier", placeholder: "https://hooks.zapier.com/hooks/catch/...", desc: "Trigger a Zapier Catch Hook", auth: "none" },
  n8n: { name: "n8n", placeholder: "https://your-n8n.example.com/webhook/...", desc: "Trigger an n8n Webhook node", auth: "bearer" },
};
const webhookTests = {};
let webhookEditing = null;
let inhookEditing = null;
let webhooksRendered = "";
let webhooksCell = null;

const outboundWebhooks = () => (state.app && state.app.config.webhooks) || [];
const inboundWebhooks = () => (state.app && state.app.config.inbound_webhooks) || [];

function webhookSecretMissing(hook) {
  const have = new Set(((state.app && state.app.secrets) || []).map((s) => s.handle));
  const values = [...Object.values(hook.headers || {}), ...(hook.signing_secret ? [hook.signing_secret] : [])];
  return values.some((v) => [...String(v).matchAll(/\{\{SECRET:([^}]+)\}\}/g)].some((m) => !have.has(m[1])));
}

function webhookAuthHeader(hook) {
  const placeholder = `{{SECRET:webhook_${hook.name}}}`;
  return Object.keys(hook.headers || {}).find((k) => String(hook.headers[k]).includes(placeholder));
}

function inhookSecretMissing(hook) {
  const have = new Set(((state.app && state.app.secrets) || []).map((s) => s.handle));
  return !have.has(`inhook_${hook.id}`);
}

function webhookHostOf(url) {
  try {
    return new URL(url).host;
  } catch {
    return url;
  }
}

function renderWebhookSettings(force = false) {
  const cell = state.app && state.app.active_cell;
  if (cell !== webhooksCell) {
    webhooksCell = cell;
    Object.keys(webhookTests).forEach((name) => delete webhookTests[name]);
  }
  const out = outboundWebhooks();
  const inc = inboundWebhooks();
  const handles = ((state.app && state.app.secrets) || []).map((s) => s.handle);
  const sig = JSON.stringify([out, inc, handles, webhookTests]);
  if (!force && sig === webhooksRendered) return;
  webhooksRendered = sig;

  document.getElementById("webhook-list").innerHTML = out
    .map((w) => {
      const test = webhookTests[w.name];
      const missing = webhookSecretMissing(w);
      const [status, statusClass] = missing
        ? ["Secret needed", "is-warn"]
        : !test
          ? ["Not checked", ""]
          : test.ok
            ? ["Working", "is-ok"]
            : ["Not working", "is-warn"];
      const name = escapeHtml(w.name);
      const signed = w.signing_secret ? " · HMAC" : "";
      const detail = test && !test.ok ? test.error : `${webhookHostOf(w.url)}${signed}${w.description ? ` · ${w.description}` : ""}`;
      return `<div class="provider-row${test && test.ok ? " is-connected" : ""}">
        <span class="mark mark-lg" aria-hidden="true">W</span>
        <div class="provider-main">
          <div class="provider-name"><span translate="no">${name}</span><span class="status-pill ${statusClass}">${status}</span></div>
          <p class="provider-detail${test && !test.ok ? " is-error" : ""}">${escapeHtml(detail || "")}</p>
        </div>
        <div class="provider-actions">
          <button type="button" class="btn btn-secondary btn-sm" data-wh-test="${name}">Test</button>
          <button type="button" class="btn-ghost btn-sm" data-wh-edit="${name}">${missing ? "Add secret" : "Edit"}</button>
          <button type="button" class="btn-ghost btn-sm" data-wh-remove="${name}">Remove</button>
        </div>
      </div>`;
    })
    .join("");
  document.getElementById("webhook-empty").hidden = out.length > 0;

  document.getElementById("inhook-list").innerHTML = inc
    .map((h) => {
      const missing = inhookSecretMissing(h);
      const [status, statusClass] = missing
        ? ["Secret needed", "is-warn"]
        : h.enabled
          ? ["Enabled", "is-ok"]
          : ["Paused", ""];
      const id = escapeHtml(h.id);
      const path = `/api/webhooks/${id}`;
      return `<div class="provider-row${h.enabled && !missing ? " is-connected" : ""}">
        <span class="mark mark-lg" aria-hidden="true">H</span>
        <div class="provider-main">
          <div class="provider-name"><span translate="no">${escapeHtml(h.name || h.id)}</span><span class="status-pill ${statusClass}">${status}</span></div>
          <p class="provider-detail"><code translate="no">POST ${path}</code> → ${escapeHtml(h.target)}</p>
        </div>
        <div class="provider-actions">
          <button type="button" class="btn btn-secondary btn-sm" data-inh-copy="${id}">Copy URL</button>
          <button type="button" class="btn-ghost btn-sm" data-inh-edit="${id}">${missing ? "Add secret" : "Edit"}</button>
          <button type="button" class="btn-ghost btn-sm" data-inh-remove="${id}">Remove</button>
        </div>
      </div>`;
    })
    .join("");
  document.getElementById("inhook-empty").hidden = inc.length > 0;
}

function syncWebhookForm() {
  const form = document.getElementById("webhook-form");
  const auth = form.wh_auth.value;
  form.querySelector('[data-wh-auth="header"]').hidden = auth !== "header";
  form.querySelector('[data-wh-auth="secret"]').hidden = auth === "none";
}

function openWebhookForm(hook = null, preset = null) {
  const form = document.getElementById("webhook-form");
  form.reset();
  setFieldError("webhook-error", "");
  webhookEditing = hook;
  const authHeader = hook && webhookAuthHeader(hook);
  const bearer = authHeader && authHeader.toLowerCase() === "authorization" && String(hook.headers[authHeader]).startsWith("Bearer ");
  const isHmac = Boolean(hook && hook.signing_secret);
  form.wh_name.value = hook ? hook.name : preset ? preset.name : "";
  form.wh_name.readOnly = Boolean(hook);
  form.wh_url.value = (hook && hook.url) || "";
  form.wh_url.placeholder = (preset && preset.placeholder) || "https://hook.eu1.make.com/...";
  form.wh_desc.value = (hook && hook.description) || (preset && preset.desc) || "";
  form.wh_auth.value = hook ? (isHmac ? "hmac" : !authHeader ? "none" : bearer ? "bearer" : "header") : (preset && preset.auth) || "none";
  if (authHeader && !bearer) form.wh_header.value = authHeader;
  form.wh_secret.placeholder = hook && (isHmac || authHeader) && !webhookSecretMissing(hook) ? "Leave blank to keep current secret" : "Paste secret";
  document.getElementById("wh-save-btn").textContent = hook ? "Save webhook" : "Add webhook";
  syncWebhookForm();
  form.hidden = false;
  document.getElementById("webhook-add-btn").setAttribute("aria-expanded", "true");
  form.scrollIntoView({ block: "nearest" });
  (hook ? form.wh_secret : form.wh_url).focus();
}

function closeWebhookForm() {
  document.getElementById("webhook-form").hidden = true;
  webhookEditing = null;
  document.getElementById("webhook-add-btn").setAttribute("aria-expanded", "false");
}

async function saveOutboundWebhook(form) {
  setFieldError("webhook-error", "");
  const editing = webhookEditing;
  const name = form.wh_name.value.trim().toLowerCase();
  const url = form.wh_url.value.trim();
  const description = form.wh_desc.value.trim();
  const auth = form.wh_auth.value;
  const header = auth === "bearer" ? "Authorization" : form.wh_header.value.trim();
  const secretVal = form.wh_secret.value.trim();
  if (!name) return setFieldError("webhook-error", "Add a webhook name.", "wh-name");
  if (!/^https?:\/\/\S+$/i.test(url)) return setFieldError("webhook-error", "Add a full https:// URL.", "wh-url");
  if (auth === "header" && !header) return setFieldError("webhook-error", "Add the header name.", "wh-header");

  const headers = { ...((editing && editing.headers) || {}) };
  const oldHeader = editing && webhookAuthHeader(editing);
  const oldVal = oldHeader && headers[oldHeader];
  if (oldHeader) delete headers[oldHeader];
  let signing_secret = null;
  let token = null;

  if (auth !== "none" && secretVal) {
    token = {
      mode: auth,
      header: auth === "header" ? header : auth === "bearer" ? "Authorization" : null,
      prefix: auth === "bearer" ? "Bearer " : "",
      value: secretVal,
    };
  } else if (auth === "hmac") {
    if (editing && editing.signing_secret && !webhookSecretMissing(editing)) {
      signing_secret = editing.signing_secret;
    } else {
      return setFieldError("webhook-error", "Paste the HMAC signing secret.", "wh-secret");
    }
  } else if (auth !== "none") {
    if (oldHeader && oldHeader.toLowerCase() === header.toLowerCase() && !webhookSecretMissing(editing)) {
      headers[oldHeader] = oldVal;
    } else {
      return setFieldError("webhook-error", "Paste the secret.", "wh-secret");
    }
  }

  try {
    await withBusyButton(document.getElementById("wh-save-btn"), "Saving…", async () => {
      renderAppState(await post("/api/integrations/webhooks", { name, replace: Boolean(editing), url, description, headers, signing_secret, token }));
      closeWebhookForm();
      showToast(`Saved webhook ${name}`);
    });
  } catch (err) {
    setFieldError("webhook-error", err.message);
  }
}

async function testOutboundWebhook(name) {
  const result = await post(`/api/integrations/webhooks/${encodeURIComponent(name)}/test`, {});
  webhookTests[name] = result;
  renderWebhookSettings(true);
  showToast(result.ok ? `${name} responded HTTP ${result.status}` : `${name} failed: ${result.error}`, !result.ok);
}

function populateInhookTargets(selected = "") {
  const sel = document.getElementById("inh-target");
  const opts = [
    ...teams().map((t) => ({ id: t.id, label: `Team: ${t.name || t.id}` })),
    ...agents().map((a) => ({ id: a.id, label: `Agent: ${a.name || a.id}` })),
  ];
  sel.innerHTML = opts.map((o) => `<option value="${escapeHtml(o.id)}">${escapeHtml(o.label)}</option>`).join("");
  if (selected && opts.some((o) => o.id === selected)) sel.value = selected;
}

function openInhookForm(hook = null) {
  const form = document.getElementById("inhook-form");
  form.reset();
  setFieldError("inhook-error", "");
  inhookEditing = hook;
  populateInhookTargets(hook ? hook.target : defaultTeamId());
  form.inh_id.value = hook ? hook.id : "";
  form.inh_id.readOnly = Boolean(hook);
  form.inh_name.value = hook ? hook.name : "";
  form.inh_template.value = hook ? hook.task_template : "Process this incoming webhook event:\n{{payload}}";
  form.inh_budget.value = hook && hook.budget_usd ? hook.budget_usd : "";
  form.inh_enabled.checked = hook ? hook.enabled !== false : true;
  form.inh_secret.placeholder = hook && !inhookSecretMissing(hook) ? "Leave blank to keep current secret" : "At least 12 characters";
  document.getElementById("inh-save-btn").textContent = hook ? "Save inbound webhook" : "Add inbound webhook";
  form.hidden = false;
  document.getElementById("inhook-add-btn").setAttribute("aria-expanded", "true");
  form.scrollIntoView({ block: "nearest" });
  (hook ? form.inh_secret : form.inh_id).focus();
}

function closeInhookForm() {
  document.getElementById("inhook-form").hidden = true;
  inhookEditing = null;
  document.getElementById("inhook-add-btn").setAttribute("aria-expanded", "false");
}

async function saveInboundWebhook(form) {
  setFieldError("inhook-error", "");
  const editing = inhookEditing;
  const id = form.inh_id.value.trim().toLowerCase();
  const name = form.inh_name.value.trim() || id;
  const target = form.inh_target.value;
  const task_template = form.inh_template.value.trim();
  const budgetRaw = form.inh_budget.value.trim();
  const budget_usd = budgetRaw ? Number(budgetRaw) : null;
  const enabled = form.inh_enabled.checked;
  const secret = form.inh_secret.value.trim() || null;
  if (!id) return setFieldError("inhook-error", "Add a webhook ID.", "inh-id");
  if (!task_template) return setFieldError("inhook-error", "Add a prompt template.", "inh-template");
  if (!editing && (!secret || secret.length < 12)) {
    return setFieldError("inhook-error", "Use a secret of at least 12 characters.", "inh-secret");
  }
  try {
    await withBusyButton(document.getElementById("inh-save-btn"), "Saving…", async () => {
      renderAppState(await post("/api/integrations/inbound-webhooks", { id, replace: Boolean(editing), name, target, task_template, enabled, budget_usd, secret }));
      closeInhookForm();
      showToast(`Saved inbound webhook ${id}`);
    });
  } catch (err) {
    setFieldError("inhook-error", err.message);
  }
}

// Settings > Routines. The server keeps the times in this computer's local time; the picker
// writes and reads the cron forms it offers, and anything else stays Custom.
let routinesData = { zone: "", routines: [] };
let routineEditing = null;
let routinePreviewTimer = null;
const DAY_NAMES = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

const routineById = (id) => routinesData.routines.find((r) => r.id === id);
const pad2 = (n) => String(n).padStart(2, "0");

function cronFromPicker(form) {
  const [h, m] = (form.rt_time.value || "09:00").split(":").map(Number);
  switch (form.rt_when.value) {
    case "every15":
      return "*/15 * * * *";
    case "every30":
      return "*/30 * * * *";
    case "hourly":
      return "0 * * * *";
    case "daily":
      return `${m} ${h} * * *`;
    case "weekdays":
      return `${m} ${h} * * 1-5`;
    case "weekly":
      return `${m} ${h} * * ${form.rt_day.value}`;
    default:
      return form.rt_cron.value.trim();
  }
}

function pickerFromCron(cron) {
  const fixed = { "*/15 * * * *": "every15", "*/30 * * * *": "every30", "0 * * * *": "hourly" }[cron];
  if (fixed) return { when: fixed };
  const at = /^(\d{1,2}) (\d{1,2}) \* \* (\*|1-5|[0-6])$/.exec(cron);
  if (!at || Number(at[1]) > 59 || Number(at[2]) > 23) return { when: "custom" };
  const time = `${pad2(at[2])}:${pad2(at[1])}`;
  if (at[3] === "*") return { when: "daily", time };
  if (at[3] === "1-5") return { when: "weekdays", time };
  return { when: "weekly", time, day: at[3] };
}

function describeCron(cron) {
  const p = pickerFromCron(cron);
  return {
    every15: "Every 15 minutes",
    every30: "Every 30 minutes",
    hourly: "Every hour",
    daily: `Every day at ${p.time}`,
    weekdays: `Weekdays at ${p.time}`,
    weekly: `Every ${DAY_NAMES[Number(p.day)]} at ${p.time}`,
    custom: `Custom: ${cron}`,
  }[p.when];
}

// Local times from the server carry no zone; the browser reads them as local, which is the
// same clock when the page runs on this computer.
const fmtRoutineTime = (iso) =>
  new Date(iso).toLocaleString([], { weekday: "short", day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });

function chatName(id) {
  const team = ((state.app && state.app.teams) || []).find((t) => t.id === id);
  return team ? team.name : agentById(id)?.name || id;
}

const RUN_LABEL = { running: "Running…", done: "Done", failed: "Failed", missed: "Missed" };

function routineRunHtml(run, target) {
  const when = fmtRoutineTime(run.due || run.started_at);
  const cost = run.cost_usd ? ` · $${run.cost_usd.toFixed(3)}` : "";
  const note = run.note ? ` · ${escapeHtml(run.note)}` : "";
  const cls = run.status === "failed" || run.status === "missed" ? " is-warn" : run.status === "done" ? " is-ok" : "";
  const link = run.status === "missed" ? "" : ` · <button type="button" class="link-btn" data-rt-open="${escapeHtml(target)}">Open chat</button>`;
  return `<li><span class="status-pill${cls}">${RUN_LABEL[run.status]}</span> ${escapeHtml(when)}${run.due ? "" : " · Run now"}${cost}${note}${link}</li>`;
}

function routineRowHtml(r) {
  const id = escapeHtml(r.id);
  const name = escapeHtml(r.name);
  const running = r.runs[0] && r.runs[0].status === "running";
  const [status, cls] = running ? ["Running", "is-ok"] : r.enabled ? ["On", "is-ok"] : ["Paused", r.paused_reason ? "is-warn" : ""];
  const line = r.paused_reason || (r.enabled && r.next[0] ? `Next: ${fmtRoutineTime(r.next[0])}` : "");
  return `<div class="provider-row${r.enabled ? " is-connected" : ""}">
    <span class="mark mark-lg" aria-hidden="true">${escapeHtml(r.name[0].toUpperCase())}</span>
    <div class="provider-main">
      <div class="provider-name"><span>${name}</span><span class="status-pill ${cls}">${status}</span></div>
      <p class="provider-detail">${escapeHtml(describeCron(r.cron))} · <button type="button" class="link-btn" data-rt-open="${escapeHtml(r.target)}">${escapeHtml(chatName(r.target))}</button></p>
      ${line ? `<p class="provider-detail${r.paused_reason ? " is-error" : ""}">${escapeHtml(line)}</p>` : ""}
    </div>
    <div class="provider-actions">
      <input type="checkbox" class="switch" role="switch" data-rt-toggle="${id}"${r.enabled ? " checked" : ""} aria-label="${name} on" />
      <button type="button" class="btn btn-secondary btn-sm" data-rt-run="${id}" aria-label="Run ${name} now"${running ? " disabled" : ""}>Run now</button>
      <button type="button" class="btn-ghost btn-sm" data-rt-save-lib="${id}" aria-label="Save ${name} to library">Save to library</button>
      <button type="button" class="btn-ghost btn-sm" data-rt-edit="${id}" aria-label="Edit ${name}">Edit</button>
      <button type="button" class="btn-ghost btn-sm" data-rt-remove="${id}" aria-label="Remove ${name}">Remove</button>
    </div>
    ${
      r.runs.length
        ? `<details class="mcp-tools"><summary>Last runs (${r.runs.length})</summary><ul class="rt-runs">${r.runs.map((run) => routineRunHtml(run, r.target)).join("")}</ul></details>`
        : ""
    }
  </div>`;
}

function renderRoutines(data) {
  if (data) routinesData = data;
  document.getElementById("rt-zone").textContent = `Times are this computer's local time (${routinesData.zone}).`;
  document.getElementById("rt-list").innerHTML = routinesData.routines.map(routineRowHtml).join("");
  document.getElementById("rt-empty").hidden = routinesData.routines.length > 0;
  renderSummary();
}

async function loadRoutines() {
  renderRoutines(await api("/api/routines"));
}

function syncRoutineForm() {
  const form = document.getElementById("rt-form");
  const when = form.rt_when.value;
  form.querySelectorAll("[data-rt-when]").forEach((el) => (el.hidden = !el.dataset.rtWhen.split(" ").includes(when)));
  const cron = cronFromPicker(form);
  const preview = document.getElementById("rt-preview");
  clearTimeout(routinePreviewTimer);
  if (!cron) {
    preview.textContent = "Write five fields: minute hour day month weekday.";
    return;
  }
  routinePreviewTimer = setTimeout(async () => {
    try {
      const { next } = await post("/api/routines/preview", { cron });
      preview.textContent = `${describeCron(cron)} · next: ${next.map(fmtRoutineTime).join(", ") || "not within a year"}`;
    } catch (err) {
      preview.textContent = err.message;
    }
  }, 200);
}

function openRoutineForm(routine = null) {
  const form = document.getElementById("rt-form");
  form.reset();
  setFieldError("rt-error", "");
  routineEditing = routine;
  const agents = ((state.app && state.app.agents) || []).filter((a) => !a.parent_id);
  const teams = (state.app && state.app.teams) || [];
  const option = (x) => `<option value="${escapeHtml(x.id)}">${escapeHtml(x.name)}</option>`;
  form.rt_target.innerHTML =
    `<optgroup label="Agents">${agents.map(option).join("")}</optgroup>` +
    (teams.length ? `<optgroup label="Teams">${teams.map(option).join("")}</optgroup>` : "");
  if (routine) {
    const picked = pickerFromCron(routine.cron);
    form.rt_name.value = routine.name;
    form.rt_target.value = routine.target;
    form.rt_task.value = routine.task;
    form.rt_when.value = picked.when;
    if (picked.time) form.rt_time.value = picked.time;
    if (picked.day) form.rt_day.value = picked.day;
    form.rt_cron.value = picked.when === "custom" ? routine.cron : "";
    form.rt_budget.value = routine.budget_usd || "";
  } else if (agents.some((a) => a.id === state.activeChannel) || teams.some((t) => t.id === state.activeChannel)) {
    form.rt_target.value = state.activeChannel;
  }
  syncRoutineForm();
  form.hidden = false;
  document.getElementById("rt-add-btn").setAttribute("aria-expanded", "true");
  form.scrollIntoView({ block: "nearest" });
  form.rt_name.focus();
}

function closeRoutineForm() {
  document.getElementById("rt-form").hidden = true;
  routineEditing = null;
  const btn = document.getElementById("rt-add-btn");
  btn.setAttribute("aria-expanded", "false");
  btn.focus();
}

async function saveRoutine() {
  const form = document.getElementById("rt-form");
  setFieldError("rt-error", "");
  const cron = cronFromPicker(form);
  if (!form.rt_name.value.trim()) return setFieldError("rt-error", "Give the routine a name.", "rt-name");
  if (!form.rt_target.value) return setFieldError("rt-error", "Pick who does it.", "rt-target");
  if (!form.rt_task.value.trim()) return setFieldError("rt-error", "Say what the routine should do.", "rt-task");
  if (!cron) return setFieldError("rt-error", "Write the custom schedule.", "rt-cron");
  const budget = form.rt_budget.value.trim();
  try {
    await withBusyButton(document.getElementById("rt-save-btn"), "Saving…", async () => {
      renderRoutines(
        await post("/api/routines", {
          id: routineEditing ? routineEditing.id : "",
          name: form.rt_name.value.trim(),
          target: form.rt_target.value,
          task: form.rt_task.value.trim(),
          cron,
          enabled: routineEditing ? routineEditing.enabled : true,
          budget_usd: budget ? Number(budget) : null,
        })
      );
      closeRoutineForm();
      showToast("Routine saved");
    });
  } catch (err) {
    setFieldError("rt-error", err.message);
  }
}

async function runRoutineNow(id) {
  renderRoutines(await post(`/api/routines/${encodeURIComponent(id)}/run`, {}));
  const routine = routineById(id);
  showToast(`${routine.name} sent to ${chatName(routine.target)}`);
}

// Behaviour and Desktop settings save as they change.
async function saveConfig(patch, done = "Saved") {
  setFieldError("config-error", "");
  try {
    const data = await post("/api/config", {
      default_budget_usd: state.app.config.default_budget_usd,
      exec_allowlist: state.app.config.exec_allowlist || [],
      api_key: null,
      ...patch,
    });
    renderAppState(data);
    showToast(done);
  } catch (err) {
    setFieldError("config-error", err.message);
    showToast(err.message, true);
  }
}

function syncUrl(push = false) {
  const params = new URLSearchParams();
  params.set("channel", state.activeChannel);
  if (state.workspaceOpen) {
    params.set("panel", state.activePanel);
  }
  const target = `?${params.toString()}`;
  const historyPayload = {
    activeChannel: state.activeChannel,
    workspaceOpen: state.workspaceOpen,
    activePanel: state.activePanel,
  };
  if (window.location.search !== target) {
    if (push) {
      history.pushState(historyPayload, "", target);
    } else {
      history.replaceState(historyPayload, "", target);
    }
  }
}

function isCompactViewport() {
  return window.matchMedia && window.matchMedia("(max-width: 960px)").matches;
}

// Focus never stays inside something that was just hidden: it goes to the control that
// brings the thing back.
function moveFocusOut(container, to) {
  if (container.contains(document.activeElement)) document.getElementById(to).focus();
}

function setDesktopSidebarCollapsed(collapsed) {
  if (collapsed) moveFocusOut(document.getElementById("sidebar"), "mobile-menu-btn");
  document.getElementById("app-shell").classList.toggle("is-sidebar-collapsed", collapsed);
  localStorage.setItem("saydo_sidebar_collapsed", collapsed ? "1" : "0");
  if (!isCompactViewport()) {
    document.getElementById("mobile-menu-btn").setAttribute("aria-expanded", String(!collapsed));
  }
}

function setMobileSidebar(open) {
  const sidebar = document.getElementById("sidebar");
  // While the drawer is open the chat behind it takes no focus and no clicks. It is released
  // first on close, so focus can go back to the menu button inside it.
  document.querySelector(".center-stage").inert = open;
  if (!open && sidebar.classList.contains("is-open")) moveFocusOut(sidebar, "mobile-menu-btn");
  document.getElementById("sidebar").classList.toggle("is-open", open);
  document.getElementById("drawer-backdrop").classList.toggle("is-open", open);
  document.getElementById("mobile-menu-btn").setAttribute("aria-expanded", String(open));
  if (open) {
    document.getElementById("sidebar-close-btn").focus();
  }
}

function setWorkspaceMaximized(maximized) {
  state.workspaceMaximized = Boolean(maximized);
  const shell = document.getElementById("app-shell");
  if (shell) shell.classList.toggle("is-workspace-maximized", state.workspaceMaximized);
  const maxBtn = document.getElementById("workspace-maximize-btn");
  if (maxBtn) {
    maxBtn.setAttribute("aria-pressed", String(state.workspaceMaximized));
    maxBtn.title = state.workspaceMaximized ? "Restore size" : "Maximize panel";
    maxBtn.setAttribute("aria-label", state.workspaceMaximized ? "Restore panel size" : "Maximize panel");
  }
  if (state.viz) {
    renderTopologySvg(state.viz);
    renderCacheChartSvg(state.viz);
  }
}

function setWorkspaceDrawer(open, panel = state.activePanel, { pushHistory = true } = {}) {
  state.workspaceOpen = open;
  if (panel) state.activePanel = panel;
  if (!open) {
    setWorkspaceMaximized(false);
    moveFocusOut(document.getElementById("workspace-drawer"), "workspace-toggle-btn");
  }

  document.getElementById("app-shell").classList.toggle("has-workspace", open);
  document.getElementById("workspace-drawer").hidden = !open;
  document.getElementById("workspace-toggle-btn").setAttribute("aria-expanded", String(open));

  document.querySelectorAll("[data-panel]").forEach((btn) => {
    const active = btn.dataset.panel === state.activePanel;
    btn.classList.toggle("is-active", active);
    btn.setAttribute("aria-selected", String(active));
    btn.tabIndex = active ? 0 : -1;
  });
  document.querySelectorAll(".drawer-panel").forEach((sec) => {
    sec.classList.toggle("is-active", sec.id === `panel-${state.activePanel}`);
  });

  syncUrl(pushHistory);
  if (open) {
    refreshActiveWorkspacePanel().catch((e) => showToast(e.message, true));
  }
}

async function refreshActiveWorkspacePanel() {
  if (!state.workspaceOpen) return;
  if (state.activePanel === "agents") {
    renderAgentsHierarchy();
  } else if (state.activePanel === "canvas") {
    await loadCanvas();
  } else if (state.activePanel === "map") {
    await loadViz();
  } else if (state.activePanel === "activity") {
    await loadActivity();
  }
}

function openSettings(tab = "models") {
  closeModelMenu(false);
  document.querySelectorAll("[data-stab]").forEach((btn) => {
    const active = btn.dataset.stab === tab;
    btn.classList.toggle("is-active", active);
    btn.setAttribute("aria-selected", String(active));
    btn.tabIndex = active ? 0 : -1;
  });
  document.querySelectorAll(".stab").forEach((sec) => {
    sec.classList.toggle("is-active", sec.id === `stab-${tab}`);
  });

  if (tab === "skills") {
    loadSkillsTable().catch((e) => showToast(e.message, true));
  } else if (tab === "models") {
    renderProviderSettings(true);
  } else if (tab === "integrations") {
    renderMcpSettings(true);
    renderWebhookSettings(true);
  } else if (tab === "routines") {
    loadRoutines().catch((e) => showToast(e.message, true));
  } else if (tab === "about") {
    renderAbout(state.app);
  }
  const dlg = document.getElementById("settings-dialog");
  if (!dlg.open) {
    dlg.showModal();
  }
}

function renderAbout(data) {
  const about = data && data.about;
  if (!about) return;
  const ver = `v${about.version}`;
  const platform = `${about.os} / ${about.arch}`;
  const set = (id, text) => {
    const el = document.getElementById(id);
    if (el) el.textContent = text;
  };
  set("stat-version", ver);
  set("about-name", about.name || "Saydo");
  set("about-version-badge", ver);
  set("about-version", about.version);
  set("about-platform", `${platform} · ${about.license}`);
  set("about-os-arch", platform);
  set("about-scheme", about.version_scheme || "Semantic Versioning (MAJOR.MINOR.PATCH)");
  set("about-version-summary", about.version_summary || "");
  set("about-license", about.license || "Apache-2.0");
  set("about-host", location.host);
  set("about-cell", data.active_cell || "");
  const repoLink = document.getElementById("about-repo-link");
  if (repoLink && about.repository) repoLink.href = about.repository;
  const relLink = document.getElementById("about-releases-link");
  if (relLink && about.releases_url) relLink.href = about.releases_url;
}

function openFolderDialog() {
  setFieldError("cell-error", "");
  const dlg = document.getElementById("folder-dialog");
  if (!dlg.open) {
    dlg.showModal();
  }
}

function shortenFolderName(fullPath) {
  const parts = String(fullPath).split(/[\\/]+/).filter(Boolean);
  return parts.length ? parts[parts.length - 1] : fullPath;
}

function shortenCellPath(fullPath) {
  const parts = String(fullPath).split(/[\\/]+/).filter(Boolean);
  if (parts.length <= 2) return fullPath;
  return `${parts[parts.length - 1]} (${parts.slice(-2).join("/")})`;
}

// The pills above the chat show only what the server reports: plans waiting in any chat,
// the audit log check, and an enabled routine whose name mentions an audit.
function renderSummary() {
  const data = state.app;
  if (!data) return;
  const waiting = (data.plans_waiting || []).length;
  const count = document.getElementById("nav-plans-count");
  count.hidden = !waiting;
  count.textContent = String(waiting);
  const pills = [];
  if (waiting) {
    pills.push(`<button type="button" class="pill pill-warn" data-nav="plans">${waiting} ${waiting === 1 ? "plan" : "plans"} waiting for approval</button>`);
  }
  pills.push(
    data.ledger_verified
      ? `<button type="button" class="pill pill-ok" data-nav="audit">Audit log intact · ${fmtInt.format(data.ledger_entries)} events</button>`
      : `<button type="button" class="pill pill-danger" data-nav="audit">Audit log check failed</button>`
  );
  for (const r of routinesData.routines || []) {
    if (r.enabled && /audit/i.test(r.name || "")) {
      pills.push(`<span class="pill">Routine · ${escapeHtml(r.name)}</span>`);
    }
  }
  document.getElementById("summary-strip").innerHTML = pills.join("");
  document.getElementById("stage-date").textContent = new Intl.DateTimeFormat(localeList, {
    weekday: "short",
    day: "numeric",
    month: "short",
  }).format(new Date());
  const room = teams().some((t) => t.id === state.activeChannel);
  document.querySelector('[data-nav="team-room"]').classList.toggle("is-active", room);
  const coderActive = isCoderAgent(agentById(state.activeChannel));
  document.querySelector('[data-nav="coder"]')?.classList.toggle("is-active", coderActive);
}

// Voice state in the sidebar row and the side panel card: off, armed, listening, working,
// speaking or error. Driven by the voice session only; nothing reads the microphone level.
const VOICE_STATE_TEXT = {
  off: "Off",
  armed: "Waiting for wake word",
  listening: "Listening",
  working: "Working",
  speaking: "Speaking",
  error: "Unavailable",
};

function setVoiceIndicator(mode, detail = "") {
  document.getElementById("voice-row").dataset.voice = mode;
  document.getElementById("inspector-voice").dataset.voice = mode;
  document.getElementById("voice-row-state").textContent = VOICE_STATE_TEXT[mode];
  document.getElementById("inspector-voice-text").textContent =
    mode === "off" ? "Voice off" : detail || VOICE_STATE_TEXT[mode];
}

// The hint under the menu names the real trigger: the wake word when it is on, else the mic.
function syncVoiceHint() {
  const wakeOn = document.getElementById("opt-wake-word")?.checked;
  const word = (document.getElementById("voice-wake-word")?.value || "saydo").trim() || "saydo";
  // Only the wake word needs explaining; the mic button speaks for itself.
  document.getElementById("voice-hint").textContent = wakeOn ? `Wake: “${word}”` : "";
}

async function refreshState() {
  renderAppState(await api("/api/state"));
}

// Single entry point for a fresh `/api/state` payload: every caller goes through here, so
// `state.app` can never lag behind what is on screen.
let initialAgyWarmed = false;
function renderAppState(data) {
  state.app = data;
  syncRemoteWork();
  if (!initialAgyWarmed && data.byoa_available) {
    initialAgyWarmed = true;
    post("/api/voice/warm", {}).catch(() => {});
  }

  const cellSel = document.getElementById("cell-select");
  cellSel.title = data.active_cell;
  cellSel.innerHTML = data.known_cells
    .map(
      (c) =>
        `<option value="${escapeHtml(c)}" title="${escapeHtml(c)}" ${c === data.active_cell ? "selected" : ""}>${escapeHtml(shortenCellPath(c))}</option>`
    )
    .join("");
  const savedList = document.getElementById("saved-cells-list");
  if (savedList) {
    const canRemove = data.known_cells.length > 1;
    savedList.innerHTML = data.known_cells
      .map((c) => {
        const active = c === data.active_cell;
        return `<li class="saved-cell-row${active ? " is-active" : ""}">
          <button type="button" class="saved-cell-open" data-switch-cell="${escapeHtml(c)}" title="${escapeHtml(c)}">
            <span class="saved-cell-name">${escapeHtml(shortenFolderName(c))}</span>
            <span class="saved-cell-path">${escapeHtml(shortenCellPath(c))}</span>
          </button>
          ${active ? `<span class="badge badge-ok">Active</span>` : ""}
          <button type="button" class="btn-ghost btn-sm" data-remove-cell="${escapeHtml(c)}" ${canRemove ? "" : "disabled title=\"At least one folder must remain\""}>Remove</button>
        </li>`;
      })
      .join("");
  }

  document.getElementById("stat-folder").textContent = shortenFolderName(data.active_cell);
	document.getElementById("stat-folder-path").textContent = shortenFolderName(data.active_cell);
	// The address stays inspectable on hover; the row shows the folder only.
	document.getElementById("stat-folder-path").title = `${data.active_cell}
${location.host}`;
	const prefixes = (data.config.exec_allowlist || []).length;
	document.getElementById("stat-allowlist").textContent = `${prefixes} ${prefixes === 1 ? "rule" : "rules"}`;
	const servers = mcpServers().length;
	document.getElementById("stat-mcp").textContent = `${servers} ${servers === 1 ? "server" : "servers"}`;
	document.getElementById("stat-mcp").classList.toggle("sb-meta-ok", servers > 0);
	const libEl = document.getElementById("stat-library");
	if (libEl) {
		const total = data.library_templates || 0;
		const saved = data.saved_templates || 0;
		libEl.textContent = saved ? `${total} · ${saved} saved` : `${total} templates`;
	}
	renderSummary();
  document.getElementById("settings-folder").textContent = shortenFolderName(data.active_cell);
  document.getElementById("settings-folder").title = data.active_cell;
  renderAbout(data);
  document.getElementById("stat-ledger").textContent = `${fmtInt.format(data.ledger_entries)} events`;
  if (!document.getElementById("agent-dialog").open) {
    populateProviderSelect(document.getElementById("agent-provider-input"), "Folder's main model", false);
  }
  updateModeIndicators();

  // A field being edited keeps what the user typed.
  const setField = (id, prop, value) => {
    const el = document.getElementById(id);
    if (el !== document.activeElement) el[prop] = value;
  };
  setField("cfg-budget", "value", data.config.default_budget_usd);
  setField("cfg-advisor", "value", data.config.advisor || "auto");
  setField("cfg-byoa-preset", "value", data.config.byoa_preset || "agy");
  setField("cfg-byoa-bin", "value", data.config.byoa_binary || "");
  setField("cfg-codegraph", "checked", Boolean(data.code_graph_enabled));
  setField("cfg-computer-use", "value", data.config.computer_use || "off");
  setField(
    "cfg-desktop-only-apps",
    "value",
    Array.isArray(data.config.desktop_only_apps) ? data.config.desktop_only_apps.join(", ") : ""
  );
  setField("cfg-fast-decision", "checked", data.config.fast_decision !== false);
  setField("cfg-notify-sound", "value", data.config.notify_sound || "when_hidden");
  setField("cfg-notify-desktop", "value", data.config.notify_desktop || "when_hidden");
  updateNotifyPermissionHint();
  const graphBox = document.getElementById("cfg-codegraph");
  graphBox.disabled = !data.code_graph_available;
  document.getElementById("cfg-codegraph-hint").textContent = !data.code_graph_available
    ? "Install codebase-memory-mcp on this computer to switch this on."
    : data.code_graph_status ||
      "Uses codebase-memory-mcp installed on this computer. The folder is indexed when you switch this on.";
  document.getElementById("cfg-codegraph-index").hidden = !data.code_graph_enabled;
  // Indexing runs in the background: look again until it has finished.
  clearTimeout(state.indexPoll);
  if ((data.code_graph_status || "").startsWith("Indexing this")) {
    state.indexPoll = setTimeout(() => refreshState().catch(() => {}), 3000);
  }
  if (!state.dirtyForms.has("allowlist")) {
    document.getElementById("cfg-allowlist").value = (data.config.exec_allowlist || []).join("\n");
    const sbxEl = document.getElementById("cfg-os-sandbox");
    if (sbxEl) sbxEl.checked = Boolean(data.config.os_sandbox);
  }
  const threshEl = document.getElementById("cfg-skill-threshold");
  if (threshEl && document.activeElement !== threshEl) {
    threshEl.value = String(data.config.skill_block_threshold ?? 60);
  }

  const savedChars = data.saved_prompt_chars || 0;
  // About four characters per token: a rough guide, not a bill. Zero until a long tool
  // output or history is trimmed out of a prompt.
  const savedEl = document.getElementById("viz-saved-chars");
  savedEl.textContent = `${fmtInt.format(Math.round(savedChars / 4))} tokens`;
  savedEl.title = `About ${fmtInt.format(savedChars)} characters, at four characters per token`;
  document.getElementById("viz-advisor").textContent = fmtInt.format(data.advisor_consults || 0);

  renderSecretsTable(data.secrets || []);
  renderMcpSettings();
  renderWebhookSettings();
  const allAgents = agents();
  const subCount = allAgents.filter((a) => Boolean(a.parent_id)).length;
  const topCount = allAgents.length - subCount;
  const teamCount = teams().length;
  document.getElementById("stat-agents").textContent = `${teamCount}t · ${topCount}a${subCount ? ` · ${subCount}s` : ""}`;
  if (!teamById(state.activeChannel) && !agentById(state.activeChannel)) {
    state.activeChannel = defaultTeamId();
  }
  renderChannels();
  updateChannelHeader();
  if (state.workspaceOpen && state.activePanel === "agents") {
    renderAgentsHierarchy();
  }
}

// Turns started in another tab, or before a reload, show as working here too. While one
// runs the state is asked again every two seconds.
function syncQueuedBar() {
  const bar = document.getElementById("queued-bar");
  const textEl = document.getElementById("queued-bar-text");
  const sendNowBtn = document.getElementById("queued-send-now-btn");
  if (bar && textEl) {
    const channel = state.activeChannel;
    const queued = state.queuedCommands.get(channel);
    const stopping = state.stopping.has(channel);
    bar.hidden = !queued;
    textEl.textContent = queued ? queued.text.replace(/\s+/g, " ").trim() : "";
    if (sendNowBtn) {
      sendNowBtn.disabled = stopping;
      sendNowBtn.textContent = stopping ? "Stopping…" : "Send now";
    }
  }
  syncSendButton();
}

function syncSendButton() {
  const btn = document.getElementById("chat-send-btn");
  if (!btn) return;
  const label = document.getElementById("chat-send-label");
  const stopBtn = document.getElementById("chat-stop-btn");
  const stopLabel = document.getElementById("chat-stop-label");
  const sendNowBtn = document.getElementById("chat-send-now-btn");
  const actions = btn.closest(".composer-actions");
  const channel = state.activeChannel;
  const busy = state.busy.has(channel);
  const stopping = state.stopping.has(channel);
  const hasQueued = state.queuedCommands.has(channel);
  const hasDraft = Boolean(document.getElementById("chat-input")?.value.trim());

  actions?.classList.toggle("is-busy", busy);
  if (stopBtn) {
    stopBtn.hidden = !busy;
    stopBtn.disabled = stopping;
  }
  if (stopLabel) {
    stopLabel.textContent = stopping ? "Stopping…" : "Stop";
  }
  if (sendNowBtn) {
    sendNowBtn.hidden = !(busy && hasDraft);
    sendNowBtn.disabled = stopping;
    sendNowBtn.textContent = stopping ? "Stopping…" : "Send now";
  }

  let text = "Send";
  let title = "";
  let disabled = false;
  if (busy && hasQueued && !hasDraft) {
    text = stopping ? "Stopping…" : "Send now";
    title = "Stop the running turn and send the queued message now";
    disabled = stopping;
  } else if (busy) {
    text = "Queue";
    title = "Queue this message to run next as soon as the current turn finishes";
  }
  btn.disabled = disabled;
  if (label) {
    label.textContent = text;
  } else {
    btn.textContent = text;
  }
  btn.title = title;
  document.getElementById("chat-messages").setAttribute("aria-busy", String(busy));
}

function dispatchQueuedCommand(channel) {
  const queued = state.queuedCommands.get(channel);
  if (!queued) return;
  state.queuedCommands.delete(channel);
  syncQueuedBar();
  sendMessage(queued.text, {
    plan: queued.plan,
    review: queued.review,
    channel,
    voiceLang: queued.voiceLang,
  });
}

async function sendQueuedNow(channel = state.activeChannel) {
  if (!state.queuedCommands.has(channel)) return;
  if (channel === state.activeChannel) setFieldError("chat-error", "");
  if (!state.busy.has(channel)) {
    dispatchQueuedCommand(channel);
    return;
  }
  const stopped = await stopTurn(channel, { keepQueued: true });
  if (!stopped && !state.busy.has(channel) && state.queuedCommands.has(channel)) {
    dispatchQueuedCommand(channel);
  }
}

// The mic stays open while the agent speaks or works, but only a finished phrase that is not the
// agent's own voice from the speakers counts. "stop" ends the speech and the turn; other words
// queue behind a running turn, or cut the speech and become the next command.
function voiceBargeIn(finals, { busy, isEcho, wakeCommand, isInterrupt }) {
	const heard = finals
		.map((p) => String(p || "").trim())
		.filter((p) => p && !isEcho(p))
		.map(wakeCommand)
		.filter(Boolean)
		.pop();
	if (!heard) return { action: "ignore" };
	if (isInterrupt(heard)) return { action: "interrupt" };
	return { action: busy ? "queue" : "barge", heard };
}

function enqueueChannelCommand(
  channel,
  { text, plan = false, review = false, voiceLang = null } = {}
) {
  const cleanText = String(text || "").trim();
  if (!cleanText) return;
  const prev = state.queuedCommands.get(channel);
  const mergedText = prev && prev.text !== cleanText ? `${prev.text}\n${cleanText}` : cleanText;
  state.queuedCommands.set(channel, {
    text: mergedText,
    plan,
    review,
    voiceLang: voiceLang ?? prev?.voiceLang ?? null,
  });
  syncQueuedBar();
}

function syncRemoteWork() {
  const working = new Set(state.app.working || []);
  const reload = (id) => (id === state.activeChannel ? loadChat(id).catch(() => {}) : Promise.resolve());
  for (const id of [...state.remote]) {
    if (working.has(id)) continue;
    state.remote.delete(id);
    state.busy.delete(id);
    state.busySince.delete(id);
    state.stopping.delete(id);
    state.liveProgress.delete(id);
    const hasQueued = state.queuedCommands.has(id);
    const reloaded = reload(id);
    if (hasQueued) {
      reloaded.finally(() => {
        if (!state.busy.has(id)) dispatchQueuedCommand(id);
      });
    }
  }
  for (const id of working) {
    if (state.busy.has(id)) continue;
    state.remote.add(id);
    state.busy.set(id, "Working");
    state.busySince.set(id, state.liveProgress.get(id)?.[0]?.timestamp_ms ?? Date.now());
    reload(id);
  }
  syncSendButton();
  syncQueuedBar();
}

// One stream for the life of the page (GET /api/events): which chats are working, each step
// they take and each message that is stored. Nothing is polled. The browser reconnects by
// itself, and every new stream starts with the whole picture.
function connectLive() {
  state.liveSource?.close();
  state.liveSeen = false;
  state.liveSource = new EventSource("/api/events");
  state.liveSource.onmessage = (ev) => applyLiveUpdate(JSON.parse(ev.data));
  state.liveSource.onerror = () => {
    state.offline = true;
    renderActivity();
  };
}

function updateNotifyPermissionHint() {
  const hint = document.getElementById("cfg-notify-hint");
  if (!hint) return;
  if (typeof Notification === "undefined") {
    hint.textContent = "This browser does not support desktop notifications.";
    return;
  }
  if (Notification.permission === "denied") {
    hint.textContent = "Desktop notifications are blocked in browser site settings.";
  } else if (Notification.permission === "granted") {
    hint.textContent = "Uses browser/OS notifications when an agent, team, or routine finishes or waits for approval.";
  } else {
    hint.textContent = "Click Test notification or pick a mode to allow browser/OS notifications.";
  }
}

function shouldNotify(mode, backgroundChat = false) {
  if (mode === "never") return false;
  if (mode === "always") return true;
  const unfocused = document.hidden || (typeof document.hasFocus === "function" && !document.hasFocus());
  return unfocused || backgroundChat;
}

function playNotifyChime(kind = "done") {
  try {
    const AudioCtx = window.AudioContext || window.webkitAudioContext;
    if (!AudioCtx) return;
    const ctx = new AudioCtx();
    const notes =
      kind === "consent" ? [659.25, 880] : kind === "error" ? [440, 329.63] : [587.33, 880];
    notes.forEach((freq, idx) => {
      const osc = ctx.createOscillator();
      const gain = ctx.createGain();
      const start = ctx.currentTime + idx * 0.1;
      osc.type = "sine";
      osc.frequency.value = freq;
      gain.gain.setValueAtTime(0.06, start);
      gain.gain.exponentialRampToValueAtTime(0.001, start + 0.18);
      osc.connect(gain).connect(ctx.destination);
      osc.start(start);
      osc.stop(start + 0.19);
      if (idx === notes.length - 1) osc.onended = () => ctx.close();
    });
  } catch {
    // Ignore when audio output is unavailable or blocked before user gesture.
  }
}

function sendDesktopNotification(title, body, tag) {
  if (typeof Notification === "undefined" || Notification.permission !== "granted") return;
  try {
    const n = new Notification(title, { body, tag });
    n.onclick = () => {
      window.focus();
      n.close();
    };
  } catch {
    // Ignore environments that disallow the Notification constructor.
  }
}

function notifyAgentEvent(kind, title, body, channel) {
  const cfg = state.app?.config || {};
  const backgroundChat = Boolean(channel && channel !== state.activeChannel);
  const soundMode = cfg.notify_sound || "when_hidden";
  const desktopMode = cfg.notify_desktop || "when_hidden";
  if (shouldNotify(soundMode, backgroundChat)) playNotifyChime(kind);
  if (shouldNotify(desktopMode, backgroundChat)) {
    const tag = channel ? `saydo-${kind}-${channel}` : `saydo-${kind}`;
    sendDesktopNotification(title, body, tag);
  }
}

function clearExpandedLanes(channel) {
  const prefix = `${channel}\0`;
  for (const key of [...state.expandedLanes]) {
    if (key.startsWith(prefix)) state.expandedLanes.delete(key);
  }
}

function applyLiveUpdate(update) {
  if (!state.app) return;
  const { channel } = update;
  const working = new Set(state.app.working || []);
  if (update.type === "hello") {
    working.clear();
    for (const chat of update.working) {
      working.add(chat.channel);
      state.liveProgress.set(chat.channel, chat.steps);
      state.liveConsents.set(chat.channel, chat.consents || []);
    }
    state.offline = false;
    // After a reconnect: catch up on what was stored while the stream was down.
    if (state.liveSeen) {
      loadChat(state.activeChannel).catch(() => {});
      scheduleStateRefresh();
    }
    state.liveSeen = true;
  } else if (update.type === "started") {
    working.add(channel);
    state.liveProgress.set(channel, []);
    state.liveConsents.set(channel, []);
    clearExpandedLanes(channel);
    if (document.getElementById("roam-dialog")?.open) renderRoamRoster();
  } else if (update.type === "consent") {
    const cards = state.liveConsents.get(channel) ?? [];
    state.liveConsents.set(channel, cards);
    if (cards.some((card) => card.id === update.id)) return;
    cards.push(update);
    renderPending(channel);
    // A card waits as long as the turn: say so where the person is, not only in the chat.
    const actorName = agentById(update.actor)?.name || update.actor;
    if (channel !== state.activeChannel) {
      showToast(`${chatName(channel)} is waiting for your OK to run ${update.command}`);
    } else if (!state.remote.has(channel)) {
      state.voiceSpeakFn?.(`${actorName} asks to run ${update.command}. Allow once, or decline.`, { isThought: true });
    }
    notifyAgentEvent(
      "consent",
      `${chatName(channel)} needs approval`,
      `${actorName} asks to run ${update.command}`,
      channel,
    );
    return;
  } else if (update.type === "consent_answered") {
    state.liveConsents.set(channel, (state.liveConsents.get(channel) ?? []).filter((card) => card.id !== update.id));
    renderPending(channel);
    return;
  } else if (update.type === "step") {
    const steps = state.liveProgress.get(channel) ?? [];
    state.liveProgress.set(channel, steps);
    if (steps.length && steps[steps.length - 1].seq >= update.seq) return;
    // A draft replaces the agent's previous draft: it holds all the text written so far.
    if (update.kind === "draft") {
      const old = steps.findIndex((step) => step.kind === "draft" && step.actor === update.actor);
      if (old >= 0) steps.splice(old, 1);
    }
    steps.push(update);
    showLiveStep(channel, update);
    return;
  } else if (update.type === "message") {
    // Only the open chat is redrawn, and messages that are stored together (a room's
    // answers) cost one reload.
    if (channel === state.activeChannel) {
      clearTimeout(state.chatReloadTimer);
      state.chatReloadTimer = setTimeout(() => loadChat(channel).catch(() => {}), 60);
    }
    scheduleStateRefresh();
    return;
  } else if (update.type === "finished") {
    working.delete(channel);
    clearExpandedLanes(channel);
    notifyAgentEvent(
      "done",
      `${chatName(channel)} finished`,
      "Agent or team turn completed.",
      channel,
    );
    scheduleStateRefresh();
  } else if (update.type === "routine") {
    showToast(`Routine ${update.name} ${update.ok ? "finished in" : "failed in"} ${chatName(channel)}`, !update.ok);
    notifyAgentEvent(
      update.ok ? "done" : "error",
      `Routine ${update.name} ${update.ok ? "finished" : "failed"}`,
      `In ${chatName(channel)}`,
      channel,
    );
    if (document.getElementById("stab-routines").classList.contains("is-active")) {
      loadRoutines().catch(() => {});
    }
    return;
  } else if (update.type === "board") {
    if (document.getElementById("roam-dialog")?.open) {
      loadRoamBoard().catch(() => {});
    }
    if (update.author && update.author !== "human") {
      showToast(`${update.author} drew on the shared board`);
    }
    return;
  } else if (update.type === "plugins") {
    loadRoamPlugins().catch(() => {});
    return;
  } else if (update.type === "terminal") {
    appendTerminalEvent(update);
    return;
  }
  state.app.working = [...working];
  syncRemoteWork();
  renderChannels();
  renderActivity();
  // A page that opened while a turn runs: its working row gets the steps taken so far.
  if (update.type === "hello") renderPending(state.activeChannel);
  if (document.getElementById("roam-dialog")?.open) renderRoamRoster();
}

// One refresh of the sidebar, the waiting plans and the open side panel, shortly after the
// last change: messages that land together cost one request.
function scheduleStateRefresh() {
  clearTimeout(state.refreshTimer);
  state.refreshTimer = setTimeout(
    () =>
      refreshState()
        .then(refreshActiveWorkspacePanel)
        .catch((e) => showToast(e.message, true)),
    300
  );
}

function kindLabel(agent) {
  if (agent.kind === "advisor") return "Advisor";
  if (agent.kind === "coder") return "Coder";
  if (agent.kind === "saydo_claw") return "SaydoClaw";
  return "Co-worker";
}

function isCoderAgent(agent) {
  return Boolean(agent && (agent.kind === "coder" || agent.id === "coder" || agent.icon === "s-coder"));
}

function isSaydoClawAgent(agent) {
  return Boolean(agent && (agent.kind === "saydo_claw" || agent.id === "saydoclaw" || agent.icon === "s-saydoclaw"));
}

async function openOrCreateSaydoClaw() {
  const existing = agents().find(isSaydoClawAgent);
  if (existing) {
    selectChannel(existing.id);
    return;
  }
  try {
    await post("/api/agents", {
      id: "saydoclaw",
      name: "SaydoClaw",
      role: "Personal assistant",
      default_tier: "hydrogen",
      system_focus:
        "Act and speak like OpenClaw: direct, capable, crisp, zero filler. You are the user's personal autonomous workspace assistant—not a tool-catalog bot. Never dump raw tool names when asked what you can do; answer in 2–4 plain lines covering workspace help, persistent memory, recurring heartbeat checks, and Sentinel safety. Respect `.saydo/SOUL.md`, `RULES.md`, `IDENTITY.md`, `USER.md`, and `HEARTBEAT.md`. Inspect before changing, keep shell commands allowlisted, ask before destructive or out-of-scope actions, and never repeat an unchanged failing call.",
      budget_usd: 1.0,
      kind: "saydo_claw",
      icon: "s-saydoclaw",
    });
    await refreshState();
    selectChannel("saydoclaw");
  } catch (err) {
    showToast(err.message, true);
  }
}

async function openOrCreateCoder() {
  const existing = agents().find(isCoderAgent);
  if (existing) {
    selectChannel(existing.id);
    return;
  }
  try {
    await post("/api/agents", {
      id: "coder",
      name: "Coder",
      role: "Embedded coding agent: edits, runs, verifies",
      system_focus:
        "Explore with `fs` (`list`, `search`, `read` with line ranges). Make small, exact changes with `fs` (`edit` before `write`). Use `vcs` (`status`, `diff`, `log`, `restore`) for git inspection or single-file undo. After editing, run an allowlisted `shell` check or test to verify, or state plainly if no check is allowlisted. Never repeat an unchanged failing call; change approach. Report exact files changed and command results.",
      budget_usd: 1.0,
      kind: "coder",
      icon: "s-coder",
    });
    await refreshState();
    selectChannel("coder");
  } catch (err) {
    showToast(err.message, true);
  }
}

const CODER_MODE_META = {
  code: { label: "Write", readOnly: false, placeholder: "Ask Coder to edit a file or run a check…" },
  ask: { label: "Read-only", readOnly: true, placeholder: "Ask Coder about this folder (read-only)…" },
  debug: { label: "Write", readOnly: false, placeholder: "Paste an error or failing test to diagnose…" },
  review: { label: "Read-only", readOnly: true, placeholder: "Ask Coder to review a file or diff (read-only)…" },
};

function syncCoderBar(agent) {
  const bar = document.getElementById("coder-bar");
  if (!bar) return;
  const active = isCoderAgent(agent);
  bar.hidden = !active;
  if (!active) return;
  if (!CODER_MODE_META[state.coderMode]) state.coderMode = "code";
  const meta = CODER_MODE_META[state.coderMode];
  bar.querySelectorAll("[data-coder-mode]").forEach((btn) => {
    const on = btn.dataset.coderMode === state.coderMode;
    btn.classList.toggle("is-active", on);
    btn.setAttribute("aria-checked", on ? "true" : "false");
    btn.tabIndex = on ? 0 : -1;
  });
  const pill = document.getElementById("coder-access-pill");
  if (pill) {
    pill.textContent = meta.label;
    pill.classList.toggle("is-ro", meta.readOnly);
  }
  const rules = document.getElementById("coder-rules-pill");
  if (rules) rules.hidden = !state.app?.has_rules_md;
  const vcsBtn = document.getElementById("coder-vcs-pill");
  const vcs = state.app?.vcs;
  if (vcsBtn) {
    vcsBtn.hidden = !vcs;
    if (vcs) {
      const count = vcs.changed ? `${fmtInt.format(vcs.changed)} changed` : "clean";
      vcsBtn.textContent = `${vcs.kind} · ${vcs.head} · ${count}`;
    } else {
      closeCoderVcs();
    }
  }
}

function closeCoderVcs() {
  const panel = document.getElementById("coder-vcs-panel");
  const btn = document.getElementById("coder-vcs-pill");
  if (panel) panel.hidden = true;
  if (btn) btn.setAttribute("aria-expanded", "false");
}

function formatVcsDiff(text) {
  return String(text || "")
    .split("\n")
    .map((line) => {
      const cls =
        line.startsWith("+") && !line.startsWith("+++")
          ? "diff-add"
          : line.startsWith("-") && !line.startsWith("---")
            ? "diff-remove"
            : line.startsWith("@@") || line.startsWith("diff ")
              ? "diff-head"
              : "";
      return cls ? `<span class="${cls}">${escapeHtml(line)}</span>` : escapeHtml(line);
    })
    .join("\n");
}

async function toggleCoderVcs() {
  const panel = document.getElementById("coder-vcs-panel");
  const btn = document.getElementById("coder-vcs-pill");
  const body = document.getElementById("coder-vcs-body");
  const title = document.getElementById("coder-vcs-title");
  if (!panel || !btn || !body || !title) return;
  if (!panel.hidden) return closeCoderVcs();
  panel.hidden = false;
  btn.setAttribute("aria-expanded", "true");
  body.textContent = "Loading status and diff…";
  try {
    const data = await api("/api/vcs");
    if (!data) {
      closeCoderVcs();
      return;
    }
    const { summary } = data;
    title.textContent = `${summary.kind} · ${summary.head} · ${summary.changed ? `${fmtInt.format(summary.changed)} changed` : "clean"}`;
    const parts = [];
    if (data.status) parts.push(`# Status\n${escapeHtml(data.status)}`);
    if (data.diff) parts.push(`# Diff\n${formatVcsDiff(data.diff)}`);
    if (data.log) parts.push(`# Recent\n${escapeHtml(data.log)}`);
    body.innerHTML = parts.join("\n\n") || "Clean working tree.";
  } catch (err) {
    body.textContent = err.message;
  }
}

function renderChannels() {
  const list = document.getElementById("channel-list");
  const busyDot = `<span class="busy-dot" role="img" aria-label="Working"></span>`;
  const waiting = new Set(state.app?.plans_waiting || []);
  const status = (id) =>
    state.busy.has(id) ? busyDot : waiting.has(id) ? `<span class="badge badge-plan">Needs you</span>` : "";
  // Rows show the name only; the role and the last message sit in the tooltip.
  const previews = state.app?.previews || {};
  const tip = (id, sub) => (previews[id] ? `${sub}\nLast: ${previews[id]}` : sub);
  const filter = document.getElementById("channel-filter").value.trim().toLowerCase();
	// Under each name: the folders that chat reads and writes in. A team has one; an agent works
	// in the open folder and in the folder of every team it belongs to.
	const openFolder = plainPath(state.app?.active_cell || "");
	const teamWhere = (t) => ({ path: plainPath(t.worktree || t.folder) || openFolder, note: t.worktree ? " (worktree)" : "" });
	const row = (id, avatar, name, sub, badge, isSub = false, wheres = [{ path: openFolder, note: "" }]) => {
		const elsewhere = wheres.some((w) => w.path !== openFolder);
		const short = wheres.map((w) => shortenFolderName(w.path) + w.note).join(", ");
		const full = wheres.map((w) => w.path + w.note).join("\n  ");
		const subLine = elsewhere
			? `<span class="channel-where is-elsewhere" translate="no">${escapeHtml(short)}</span>`
			: "";
		return filter && !`${name} ${sub} ${short} ${previews[id] || ""}`.toLowerCase().includes(filter)
      ? ""
      : `
    <button type="button" class="channel-btn ${isSub ? "is-subagent" : ""} ${state.activeChannel === id ? "is-active" : ""}" data-channel="${escapeHtml(id)}" title="${escapeHtml(tip(id, `${sub}\nWorks in: ${full}`))}" ${state.activeChannel === id ? 'aria-current="page"' : ""}>
      ${avatar}
      <span class="channel-copy">
        <span class="channel-name" translate="no">${escapeHtml(name)}</span>
        ${subLine}
      </span>
      ${badge}
    </button>`;
	};
	// An agent shows the folders of the teams it belongs to; in no team, the open folder.
	const agentWheres = (a) => {
		const seen = new Map();
		for (const t of teams()) {
			if (!teamMembers(t).some((m) => m.id === a.id)) continue;
			const w = teamWhere(t);
			if (!seen.has(w.path)) seen.set(w.path, w);
		}
		return seen.size ? [...seen.values()] : [{ path: openFolder, note: "" }];
	};

  const allAgents = agents();
  const topAgents = allAgents.filter((a) => !a.parent_id);
  const topIds = new Set(topAgents.map((a) => a.id));
  const childrenByParent = new Map();
  const orphanSubs = [];
  for (const a of allAgents) {
    if (!a.parent_id) continue;
    if (topIds.has(a.parent_id)) {
      const bucket = childrenByParent.get(a.parent_id) || [];
      bucket.push(a);
      childrenByParent.set(a.parent_id, bucket);
    } else {
      orphanSubs.push(a);
    }
  }

  const agentRowHtml = (a, isSub) => {
    const roleBadges = [];
    if (status(a.id)) {
      roleBadges.push(status(a.id));
    } else {
      if (isSub) roleBadges.push(`<span class="badge badge-sub">Sub</span>`);
    }
    if (!roleBadges.length && a.kind === "advisor" && a.name.toLowerCase() !== "advisor") roleBadges.push(`<span class="role-tag">Advisor</span>`);
    return row(a.id, avatarHtml(a, isSub ? "avatar-sm" : ""), a.name, a.role, roleBadges.join(""), isSub, agentWheres(a));
  };

  let html = `<div class="roster-section-label">Teams</div>`;
  for (const t of teams()) {
    const members = teamMembers(t);
    const countText = !t.member_ids || !t.member_ids.length ? "All" : String(members.length);
    const teamBadge = status(t.id) || `<span class="badge">${escapeHtml(countText)}</span>`;
	const desc = t.description || `${members.length} ${members.length === 1 ? "agent" : "agents"}`;
    html += row(t.id, avatarHtml(null, "", t), t.name, desc, teamBadge, false, [teamWhere(t)]);
  }
	// Teams another folder holds that work here: a click opens that folder and the team.
	const linked = (state.app?.linked_teams || []).filter(
		(t) => !filter || `${t.name} ${t.home}`.toLowerCase().includes(filter)
	);
	if (linked.length) {
		html += `<div class="roster-section-label">From other folders</div>`;
		html += linked
			.map(
				(t) => `
    <button type="button" class="channel-btn" data-linked-home="${escapeHtml(t.home)}" data-linked-team="${escapeHtml(t.id)}" title="${escapeHtml(`Held by ${t.home}. Click to open that folder.`)}">
      ${avatarHtml(null)}
      <span class="channel-copy"><span class="channel-name" translate="no">${escapeHtml(t.name)}</span></span>
      <span class="badge">${escapeHtml(shortenFolderName(t.home))}</span>
    </button>`
			)
			.join("");
	}
  // One Agents list: co-workers first, then advisors, each advisor tagged on its row.
  const ordered = [...topAgents.filter((a) => a.kind !== "advisor"), ...topAgents.filter((a) => a.kind === "advisor")];
  if (ordered.length) {
    html += `<div class="roster-section-label">Agents</div>`;
    for (const parent of ordered) {
      html += agentRowHtml(parent, false);
      for (const child of childrenByParent.get(parent.id) || []) {
        html += agentRowHtml(child, true);
      }
    }
  }
  if (orphanSubs.length) {
    html += orphanSubs.map((child) => agentRowHtml(child, true)).join("");
  }
  if (!allAgents.some(isCoderAgent)) {
    html += `<button type="button" class="channel-btn" id="sidebar-add-coder-btn" title="Add the embedded Coder agent (Ctrl+Alt+C)">${avatarHtml({ id: "coder", name: "Coder", role: "coder", kind: "coder", icon: "s-coder" }, "avatar-sm")}<span class="channel-copy"><span class="channel-name">Add Coder</span><span class="channel-where">Ctrl+Alt+C</span></span><span class="badge">+</span></button>`;
  }
  if (!allAgents.some(isSaydoClawAgent)) {
    html += `<button type="button" class="channel-btn" id="sidebar-add-saydoclaw-btn" title="Add SaydoClaw (OpenClaw-style assistant)">${avatarHtml({ id: "saydoclaw", name: "SaydoClaw", role: "saydo_claw", kind: "saydo_claw", icon: "s-saydoclaw" }, "avatar-sm")}<span class="channel-copy"><span class="channel-name">Add SaydoClaw</span><span class="channel-where">Claw</span></span><span class="badge">+</span></button>`;
  }
  // The list is rebuilt whenever a chat starts or finishes: keyboard focus stays where it was.
  const focused = list.contains(document.activeElement) ? document.activeElement.dataset.channel : null;
  list.innerHTML = html || `<p class="muted-line roster-empty">No chat matches.</p>`;
  if (focused) list.querySelector(`[data-channel="${CSS.escape(focused)}"]`)?.focus();

  list.querySelectorAll("[data-channel]").forEach((btn) => {
    btn.addEventListener("click", () => {
      setMobileSidebar(false);
      selectChannel(btn.dataset.channel);
    });
  });
  document.getElementById("sidebar-add-coder-btn")?.addEventListener("click", () => {
    setMobileSidebar(false);
    openOrCreateCoder();
  });
  document.getElementById("sidebar-add-saydoclaw-btn")?.addEventListener("click", () => {
    setMobileSidebar(false);
    openOrCreateSaydoClaw();
  });
	list.querySelectorAll("[data-linked-team]").forEach((btn) => {
		btn.addEventListener("click", async () => {
			setMobileSidebar(false);
			try {
				await switchCell(btn.dataset.linkedHome);
				selectChannel(btn.dataset.linkedTeam);
			} catch (err) {
				showToast(err.message, true);
			}
		});
	});
  renderActivity();
}

function tierBadgeLabel(tier) {
  if (tier === "hydrogen") return "Hydrogen";
  if (tier === "carbon") return "Carbon";
  if (tier === "neon") return "Neon";
  return "Auto tier";
}

function renderAgentsHierarchy() {
  const all = agents();
  const teamList = teams();
  const subs = all.filter((a) => Boolean(a.parent_id));
  const tops = all.filter((a) => !a.parent_id);
  const advisors = all.filter((a) => a.kind === "advisor");

  document.getElementById("agents-kpi-team").textContent = fmtInt.format(all.length - advisors.length);
  document.getElementById("agents-kpi-subs").textContent = fmtInt.format(subs.length);
  document.getElementById("agents-kpi-advisors").textContent = fmtInt.format(advisors.length);

  const teamsHost = document.getElementById("teams-list");
  teamsHost.innerHTML = teamList
    .map((t) => {
      const roster = teamMembers(t);
      const rosterNote = !t.member_ids || !t.member_ids.length ? "All agents" : roster.map((m) => m.name).join(", ");
      const meta = [t.id, `${roster.length} ${roster.length === 1 ? "member" : "members"}`];
      if (t.created_by && t.created_by !== "operator") meta.push(`by ${t.created_by}`);
      return `
        <div class="team-card">
          <div class="agent-card-head">
            ${avatarHtml(null, "")}
            <div class="agent-card-title">
              <div class="agent-card-name-row">
                <strong translate="no">${escapeHtml(t.name)}</strong>
                ${state.busy.has(t.id) ? `<span class="busy-dot" role="img" aria-label="Working" title="Working"></span>` : ""}
              </div>
              <p class="agent-card-role">${escapeHtml(t.description || "Shared multi-agent room")}</p>
            </div>
          </div>
          <p class="agent-card-focus">Members: ${escapeHtml(rosterNote)}</p>
		<p class="agent-card-focus">Works in: ${escapeHtml(t.worktree ? `${plainPath(t.worktree)} (own worktree of ${teamFolder(t) || "this folder"})` : teamFolder(t) || "this folder")}</p>
          <div class="agent-card-foot">
            <span class="agent-card-meta">${escapeHtml(meta.join(" · "))}</span>
            <div class="agent-card-actions">
              <button type="button" class="link-btn" data-open-team="${escapeHtml(t.id)}">Open</button>
              <button type="button" class="link-btn" data-template-team="${escapeHtml(t.id)}">Save to library</button>
              <button type="button" class="link-btn" data-edit-team="${escapeHtml(t.id)}">Edit</button>
            </div>
          </div>
        </div>`;
    })
    .join("");
  teamsHost.querySelectorAll("[data-open-team]").forEach((btn) => {
    btn.addEventListener("click", () => selectChannel(btn.dataset.openTeam));
  });
  teamsHost.querySelectorAll("[data-edit-team]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const t = teamById(btn.dataset.editTeam);
      if (t) openTeamDialog(t);
    });
  });
  teamsHost.querySelectorAll("[data-template-team]").forEach((btn) => {
    btn.addEventListener("click", () => {
      withBusyButton(btn, "Saving…", async () => {
        state.library = await post(`/api/library/from-team/${encodeURIComponent(btn.dataset.templateTeam)}`, {});
        await refreshState();
        showToast("Team saved to library");
      }).catch((err) => showToast(err.message, true));
    });
  });

  const hintEl = document.getElementById("agents-hint");
  const hasCoder = all.some(isCoderAgent);
  hintEl.textContent = subs.length
    ? "Click + Sub-agent on any Team agent, or ask Coordinator in chat to create or manage agents."
    : "No sub-agents yet. Click + Sub-agent on a card below, or ask Coordinator in chat to add one.";
  if (!hasCoder) {
    hintEl.insertAdjacentHTML(
      "beforeend",
      ` <button type="button" class="link-btn" id="add-coder-preset-btn">Add Coder</button>`
    );
    document.getElementById("add-coder-preset-btn")?.addEventListener("click", (ev) => {
      withBusyButton(ev.currentTarget, "Adding…", openOrCreateCoder);
    });
  }
  if (!all.some(isSaydoClawAgent)) {
    hintEl.insertAdjacentHTML(
      "beforeend",
      ` <button type="button" class="link-btn" id="add-saydoclaw-preset-btn">Add SaydoClaw</button>`
    );
    document.getElementById("add-saydoclaw-preset-btn")?.addEventListener("click", (ev) => {
      withBusyButton(ev.currentTarget, "Adding…", openOrCreateSaydoClaw);
    });
  }

  const host = document.getElementById("agents-hierarchy");
  if (!all.length) {
    host.innerHTML = `<p class="muted-line">No agents in this folder yet.</p>`;
    return;
  }

  const topIds = new Set(tops.map((a) => a.id));
  const childrenMap = new Map();
  const orphanSubs = [];
  for (const sub of subs) {
    if (topIds.has(sub.parent_id)) {
      const bucket = childrenMap.get(sub.parent_id) || [];
      bucket.push(sub);
      childrenMap.set(sub.parent_id, bucket);
    } else {
      orphanSubs.push(sub);
    }
  }

  const renderCard = (agent, isSub) => {
    const busy = state.busy.has(agent.id);
    const kindPill =
      agent.kind === "advisor"
        ? `<span class="badge badge-advisor">Advisor · read-only</span>`
        : `<span class="badge badge-tier">${escapeHtml(kindLabel(agent))}</span>`;
    const meta = [tierBadgeLabel(agent.default_tier), formatUsd(agent.budget_usd)];
    meta.push(...[agent.provider, agent.model, agent.effort && `${agent.effort} effort`].filter(Boolean));
    if (agent.created_by && agent.created_by !== "operator") {
      meta.push(`by ${agent.created_by}`);
    }
    return `
      <div class="${isSub ? "subagent-card" : "agent-card"}">
        <div class="agent-card-head">
          ${avatarHtml(agent, isSub ? "avatar-sm" : "")}
          <div class="agent-card-title">
            <div class="agent-card-name-row">
              <strong translate="no">${escapeHtml(agent.name)}</strong>
              ${busy ? `<span class="busy-dot" role="img" aria-label="Working" title="Working"></span>` : ""}
              ${isSub ? `<span class="badge badge-sub">Sub-agent</span>` : ""}
              ${kindPill}
            </div>
            <p class="agent-card-role">${escapeHtml(agent.role)}</p>
          </div>
        </div>
        <div class="agent-card-foot">
          <span class="agent-card-meta">${escapeHtml(meta.join(" · "))}</span>
          <div class="agent-card-actions">
            <button type="button" class="link-btn" data-agent-chat="${escapeHtml(agent.id)}">Chat</button>
            ${isSub ? "" : `<button type="button" class="link-btn" data-add-subagent="${escapeHtml(agent.id)}">+ Sub-agent</button>`}
            <button type="button" class="link-btn" data-template-agent="${escapeHtml(agent.id)}">Save to library</button>
            <button type="button" class="link-btn" data-edit-agent="${escapeHtml(agent.id)}">Edit</button>
          </div>
        </div>
      </div>`;
  };

  let out = tops
    .map((parent) => {
      const children = childrenMap.get(parent.id) || [];
      const branch = children.length
        ? `<div class="subagent-branch">${children.map((c) => renderCard(c, true)).join("")}</div>`
        : "";
      return `<div class="agent-group">${renderCard(parent, false)}${branch}</div>`;
    })
    .join("");

  if (orphanSubs.length) {
    out += `<div class="agent-group"><h3>Unlinked sub-agents</h3><div class="subagent-branch">${orphanSubs
      .map((c) => renderCard(c, true))
      .join("")}</div></div>`;
  }
  host.innerHTML = out;

  host.querySelectorAll("[data-agent-chat]").forEach((btn) => {
    btn.addEventListener("click", () => selectChannel(btn.dataset.agentChat));
  });
  host.querySelectorAll("[data-add-subagent]").forEach((btn) => {
    btn.addEventListener("click", () => openAgentDialog(null, btn.dataset.addSubagent));
  });
  host.querySelectorAll("[data-edit-agent]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const target = agentById(btn.dataset.editAgent);
      if (target) openAgentDialog(target);
    });
  });
  host.querySelectorAll("[data-template-agent]").forEach((btn) => {
    btn.addEventListener("click", () => {
      withBusyButton(btn, "Saving…", async () => {
        state.library = await post(`/api/library/from-agent/${encodeURIComponent(btn.dataset.templateAgent)}`, {});
        await refreshState();
        showToast("Agent saved to library");
      }).catch((err) => showToast(err.message, true));
    });
  });
}

// Room activity: who is working, which plans wait for the person, who is idle.
function renderActivity() {
  const waiting = new Set(state.app?.plans_waiting || []);
  const teamRows = teams().map((t) => ({ id: t.id, name: t.name, agent: null }));
  const allRows = [...teamRows, ...agents().map((a) => ({ id: a.id, name: a.name, agent: a }))].map(
    (row) => ({
      ...row,
      text: state.busy.has(row.id)
        ? latestStep(row.id) || `${state.busy.get(row.id)}…`
        : waiting.has(row.id)
          ? "A plan waits for your approval"
          : "Idle",
      kind: state.busy.has(row.id) ? "busy" : waiting.has(row.id) ? "waiting" : "idle",
    })
  );
  // A room shows only while it works or waits; idle, it would read as a sixth agent.
  const rows = allRows.filter((r) => r.agent || r.kind !== "idle");
  const count = (kind) => rows.filter((r) => r.kind === kind).length;
  const parts = [];
  if (count("busy")) parts.push(`${count("busy")} working`);
  if (count("waiting")) parts.push(`${count("waiting")} ${count("waiting") === 1 ? "plan needs" : "plans need"} you`);
  if (state.offline) parts.unshift("Not connected, trying again");
  document.getElementById("activity-summary").textContent = parts.join(" · ") || "All idle";
  const activityEl = document.getElementById("room-activity");
  const isAllIdle = parts.length === 0;
  activityEl.classList.toggle("needs-you", count("waiting") > 0);
  activityEl.classList.toggle("is-idle", isAllIdle);
  const activeTeam = teamById(state.activeChannel);
  const stackAgents = activeTeam ? teamMembers(activeTeam) : agents();
  const anyTeamBusy = teams().some((t) => state.busy.has(t.id));
  document.getElementById("member-stack").innerHTML = stackAgents
    .slice(0, 6)
    .map((a) => avatarHtml(a, state.busy.has(a.id) || anyTeamBusy ? "avatar-sm avatar-badge is-working" : "avatar-sm avatar-badge"))
    .join("");
  const list = document.getElementById("activity-list");
  list.innerHTML = rows
    .map(
      (r) => `
      <li>
        <button type="button" class="activity-row is-${r.kind}" data-activity-channel="${escapeHtml(r.id)}">
          ${avatarHtml(r.agent, "avatar-sm")}
          <span class="activity-name" translate="no">${escapeHtml(r.name)}</span>
          ${r.kind === "idle" ? `<span class="idle-dot" title="Idle"></span><span class="sr-only">Idle</span>` : `<span class="activity-state">${escapeHtml(r.text)}</span>`}
        </button>
      </li>`
    )
    .join("");
  list.querySelectorAll("[data-activity-channel]").forEach((btn) => {
    btn.addEventListener("click", () => {
      document.getElementById("room-activity").open = false;
      selectChannel(btn.dataset.activityChannel);
    });
  });
}

// What became of each plan in a chat: its revision number and whether it still waits, was
// approved, carried out, declined, or replaced by a later request.
function planStates(messages) {
  const states = new Map();
  const revisions = new Map();
  const isPlan = (m) => m && m.sender_kind === "agent" && m.mode === "plan";
  messages.forEach((m, i) => {
    if (m.sender_kind === "system" && m.text.startsWith(DECLINED_PREFIX)) revisions.clear();
    if (m.sender_kind !== "agent" || m.mode === "review") return;
    if (m.mode !== "plan") {
      revisions.delete(m.sender_name);
      return;
    }
    const revision = (revisions.get(m.sender_name) || 0) + 1;
    revisions.set(m.sender_name, revision);
    let j = i + 1;
    while (isPlan(messages[j])) j++;
    const next = messages[j];
    const st = { revision, status: "waiting", events: [["Proposed", m.timestamp]] };
    if (next && next.sender_kind === "system" && next.text.startsWith(DECLINED_PREFIX)) {
      st.status = "declined";
      st.events.push(["Declined", next.timestamp]);
    } else if (next && next.sender_kind === "user" && next.text.trim() === APPROVE_TEXT) {
      st.status = "approved";
      st.events.push(["Approved", next.timestamp]);
      for (const later of messages.slice(j + 1)) {
        if (later.sender_kind === "user") break;
        if (later.sender_kind === "agent" && later.sender_name === m.sender_name && later.mode === "stopped") {
          st.status = "stopped";
          st.events.push(["Stopped by you", later.timestamp]);
          break;
        }
        if (later.sender_kind === "agent" && later.sender_name === m.sender_name && !later.mode) {
          st.status = "done";
          st.events.push(["Completed", later.timestamp]);
          break;
        }
      }
    } else if (next) {
      st.status = "replaced";
      st.events.push(["Followed by another message", next.timestamp]);
    }
    states.set(m.id, st);
  });
  return states;
}

const PLAN_STATUS = {
  waiting: ["badge-plan", "Waiting for you · nothing changed yet"],
  approved: ["badge-ok", "Approved"],
  running: ["badge-ok", "Approved · in progress"],
  stopped: ["badge-warn", "Approved, then stopped by you"],
  done: ["badge-ok", "Approved and carried out"],
  declined: ["badge-warn", "Declined"],
  replaced: ["", "Followed by your reply"],
};

function selectChannel(channelId, pushHistory = true) {
  state.activeChannel = teamById(channelId) || agentById(channelId) ? channelId : defaultTeamId();
  renderChannels();
  renderSummary();
  updateChannelHeader();
  updateModeIndicators();
  syncUrl(pushHistory);
  setFieldError("chat-error", "");
  syncSendButton();
  syncQueuedBar();
  renderAttachments();
  loadChat(state.activeChannel).catch((e) => showToast(e.message, true));
}

function updateChannelHeader() {
  const agent = agentById(state.activeChannel);
  const team = agent ? null : teamById(state.activeChannel) || teams()[0];
  const pill = document.getElementById("bot-pill-btn");
  document.getElementById("bot-pill-avatar").innerHTML = avatarHtml(agent, "", team);
  document.getElementById("active-channel-title").textContent = agent ? agent.name : team?.name || "Team Room";
  // "Advisor · …" under a heading that already says Advisor repeats itself.
  document.getElementById("active-channel-subtitle").textContent = agent
    ? agent.name.toLowerCase() === kindLabel(agent).toLowerCase()
      ? agent.role
      : `${kindLabel(agent)} · ${agent.role}`
    : "";
  // A team's line moves to the tooltip, so the room header stays one quiet row.
  pill.title = agent ? "" : team?.description || "Ask several agents at once";
  pill.disabled = !agent && !team;
  pill.setAttribute("aria-label", agent ? `Edit ${agent.name}` : `Edit ${team?.name || "Team"}`);

  syncCoderBar(agent);
  if (!isCoderAgent(agent)) closeCoderVcs();
  document.getElementById("chat-input").placeholder = agent
    ? isCoderAgent(agent)
      ? (CODER_MODE_META[state.coderMode] || CODER_MODE_META.code).placeholder
      : `Message ${agent.name}…`
    : `Message ${team?.name || "the team"}. Use @name to pick who answers…`;

  const strip = document.getElementById("crew-mentions");
  strip.classList.toggle("is-hidden", Boolean(agent));
  if (!agent) {
    const roster = teamMembers(team);
    strip.innerHTML =
      `<button type="button" class="mention-chip" data-mention="@all">@all</button>` +
      roster
        .map(
          (a) =>
            `<button type="button" class="mention-chip" data-mention="@${escapeHtml(a.id)}" data-role="${resolveAvatarRole(a)}" translate="no"><span class="mention-dot" style="--tone:${agentTone(a)}" aria-hidden="true"></span>@${escapeHtml(a.name)}</button>`
        )
        .join("");
  }
}

function emptyStateHtml(agent, team = null) {
  const roster = team ? teamMembers(team) : agents();
  const sampleTwo = roster
    .slice(0, 2)
    .map((a) => `@${a.name.replace(/ /g, "-")}`)
    .join(" ");
  const starters = agent
    ? isCoderAgent(agent)
      ? ["Find where a symbol is defined and explain it.", "Make a targeted edit with fs.edit and run a check."]
      : agent.kind === "advisor"
        ? ["Review my plan before I start: ", "What are the risks of this approach: "]
        : ["Look around this folder and summarise what is here.", "What do you remember about this project?"]
    : [
        "@all introduce yourselves in one line each",
        sampleTwo ? `${sampleTwo} check this folder together` : "Summarise what is in this folder",
      ];
  const title = agent ? `What should ${agent.name} work on?` : `What should ${team?.name || "the team"} work on?`;
  const faces = agent
    ? avatarHtml(agent, "avatar-lg hero-avatar-single")
    : roster.map((a) => avatarHtml(a, "avatar-lg hero-avatar-team")).join("");
  const blurb = agent
    ? agent.kind === "advisor"
      ? `${agent.name} is an advisor: it reads and gives a second opinion, and never changes files.`
      : `${agent.name} is a co-worker: it reads, writes and runs the commands you allow. Tick "Plan first" to approve its plan before anything changes.`
    : `${team?.description || "Shared room"}. Mention agents with @name (or @all for ${roster.map((a) => a.name).join(", ")}).`;
  return `
    <div class="empty-stage">
      <div class="hero-card">
        <div class="hero-copy">
          <h2>${escapeHtml(title)}</h2>
          <p class="muted-line">${escapeHtml(blurb)}</p>
          ${
            agent && agent.kind === "advisor"
              ? `<div class="inline-actions"><button type="button" class="btn btn-secondary" data-open-library="goal">From library</button></div>`
              : `<div class="inline-actions"><button type="button" class="btn btn-primary" data-plan-goal title="You describe the outcome and get a plan to approve. Nothing changes before that.">Plan a goal</button><button type="button" class="btn btn-secondary" data-open-library="goal">From library</button></div>`
          }
        </div>
        <div class="hero-faces" aria-hidden="true">${faces}</div>
      </div>
      <div class="starter-grid">
        ${starters
          .map(
            (s) =>
              `<button type="button" class="starter-btn" data-starter="${escapeHtml(s)}">${escapeHtml(s.replace(/[:\s]+$/, ""))}<span aria-hidden="true"> →</span></button>`
          )
          .join("")}
      </div>
    </div>`;
}

// The exact change of one file write: removed lines red, added lines green, as text that
// can be selected and copied.
function diffHtml(diff, sameBytes) {
  if (diff == null) return `<span>No diff: the file was not text before.</span>`;
  if (!diff) {
    return `<span>${sameBytes ? "Written again with the same content." : "Only line endings or the final newline changed."}</span>`;
  }
  const lines = diff.split("\n");
  const changed = lines.filter((l) => l[0] === "+" || l[0] === "-").length;
  const body = lines
    .map((l) => {
      const kind = l[0] === "+" ? "diff-add" : l[0] === "-" ? "diff-remove" : l[0] === "@" || l[0] === "…" ? "diff-head" : "";
      return `<span class="${kind}">${escapeHtml(l)}\n</span>`;
    })
    .join("");
  return `<details class="receipt-diff"><summary>Exact diff · ${fmtInt.format(changed)} changed ${changed === 1 ? "line" : "lines"}</summary><pre>${body}</pre></details>`;
}

// "claude-code:claude-opus-5-5" -> "Claude Code · Opus 5.5"; a plain id stays as it is.
function answeredByLabel(modelId) {
  const at = modelId.indexOf(":");
  const owner = at > 0 ? modelId.slice(0, at) : "";
  const meta = providerMeta(owner);
  if (!meta) return shortModelName(modelId);
  const model = modelId.slice(at + 1).replace(/^(claude|gemini|codex|agy|custom)(-default)?$/, "");
  return model ? `${meta.label} · ${shortModelName(model)}` : meta.label;
}

// The model part alone, for tight spots ("Haiku 4.5", "gemini-helium · Low"); a default model
// shows its maker ("Claude Code").
function modelShortLabel(modelId) {
  const at = modelId.indexOf(":");
  const meta = at > 0 ? providerMeta(modelId.slice(0, at)) : null;
  if (!meta) return shortModelName(modelId);
  const model = modelId.slice(at + 1).replace(/^(claude|gemini|codex|agy|custom)(-default)?$/, "");
  return model ? shortModelName(model) : meta.label;
}

function receiptHtml(m, plan) {
  const summary = [];
  const routeTag = (m.receipts || []).find((r) => r.route)?.route;
  const models = m.models || [];
  if (routeTag) {
    summary.push(routeTag);
  } else if (models.length) {
    summary.push(models.map(modelShortLabel).join(" → "));
  } else if (m.tier_trajectory && m.tier_trajectory.length) {
    summary.push([...new Set(m.tier_trajectory)].join(" → "));
  }
  // A local CLI runs on the user's own plan: no per-call price to show.
  const onPlan = models.length > 0 && models.every((id) => onUserPlan(id.split(":")[0]));
  if (onPlan) {
    summary.push("your plan");
  } else if (typeof m.cost_usd === "number") {
    summary.push(formatUsd(m.cost_usd));
  }
  if (m.tool_events && m.tool_events.length) {
    summary.push(`${m.tool_events.length} ${m.tool_events.length === 1 ? "step" : "steps"}`);
  }
  const files = (m.receipts || []).filter((r) => r.kind === "file");
  if (files.length) {
    summary.push(`${files.length} ${files.length === 1 ? "file changed" : "files changed"}`);
  }
  const shots = (m.receipts || []).filter((r) => r.kind === "screenshot");
  if (shots.length) {
    summary.push(`${shots.length} ${shots.length === 1 ? "screenshot" : "screenshots"}`);
  }
  if (m.advisor_calls) {
    summary.push("advisor");
  }
  if (!summary.length) return "";

  const details = (m.tool_events || []).map((ev) => `<li>${escapeHtml(ev)}</li>`);
  // What changed, with enough to check it later: hashes of the file and the ledger entry.
  const changes = (m.receipts || []).map((r) => {
    const entry = r.ledger_seq == null ? "" : ` · activity log entry ${fmtInt.format(r.ledger_seq)}`;
    if (r.kind === "file") {
      const revertLabel = r.before_sha256 ? "Revert" : "Delete created file";
      const revertBtn = r.after_sha256
        ? `<button type="button" class="link-btn receipt-revert-btn" data-revert-path="${escapeHtml(r.path)}" data-revert-before="${escapeHtml(r.before_sha256 || "")}" data-revert-after="${escapeHtml(r.after_sha256)}">${revertLabel}</button>`
        : "";
      return `<li class="receipt-change">
        <div class="receipt-change-head"><strong>${r.before_sha256 ? "Changed" : "Created"} ${escapeHtml(r.path)}</strong>${escapeHtml(entry)}${revertBtn}</div>
        <span>Before SHA-256 ${escapeHtml(r.before_sha256 || "(new file)")}</span>
        <span>After SHA-256 ${escapeHtml(r.after_sha256)}</span>
        ${diffHtml(r.diff, r.before_sha256 === r.after_sha256)}
      </li>`;
    }
    if (r.kind === "command") {
      return `<li class="receipt-change"><strong>Ran ${escapeHtml(r.command)}</strong> · exit ${escapeHtml(String(r.exit_code))}${escapeHtml(entry)}</li>`;
    }
    if (r.kind === "agent") {
      const verb = r.action === "create" ? "Created" : r.action === "update" ? "Updated" : "Removed";
      const scope = r.parent_id ? `sub-agent under ${r.parent_id}` : "Team agent";
      return `<li class="receipt-change"><strong>${verb} ${escapeHtml(r.name || r.id)}</strong> (${escapeHtml(r.agent_kind || "agent")} · ${escapeHtml(scope)})${escapeHtml(entry)}</li>`;
    }
    if (r.kind === "team") {
      const verb = r.action === "create" ? "Created" : r.action === "update" ? "Updated" : "Removed";
      return `<li class="receipt-change"><strong>${verb} team ${escapeHtml(r.name || r.id)}</strong> (${escapeHtml(String(r.member_count || 0))} members)${escapeHtml(entry)}</li>`;
    }
    if (r.kind === "screenshot") {
      const src = `/api/screenshots/${encodeURIComponent(r.file || "")}`;
      const dims = r.width && r.height ? `${r.width}×${r.height}` : "";
      return `<li class="receipt-change"><strong>Captured ${escapeHtml(r.label || "screen")}</strong>${dims ? ` (${escapeHtml(dims)})` : ""}${escapeHtml(entry)}<div class="receipt-shot-wrap"><img class="receipt-shot" src="${src}" alt="Desktop capture" loading="lazy" /></div></li>`;
    }
    if (r.kind === "computer") {
      const dry = r.dry_run ? '<span class="badge badge-plan">Dry run</span> ' : "";
      return `<li class="receipt-change">${dry}<strong>${escapeHtml(r.summary || r.action || "Desktop action")}</strong>${escapeHtml(entry)}</li>`;
    }
    return "";
  });
  if (typeof m.cache_hit_ratio === "number") {
    details.push(`<li>${fmtPct.format(m.cache_hit_ratio)} of the prompt came from cache</li>`);
  }
  if (m.saved_prompt_chars) {
    details.push(`<li>${fmtInt.format(m.saved_prompt_chars)} characters kept out of the prompt</li>`);
  }
  if (m.advisor_calls) {
    details.push(`<li>Advisor consulted ${fmtInt.format(m.advisor_calls)} time(s)</li>`);
  }
  const timeline = plan
    ? plan.events.map(([what, when]) => `<li>${escapeHtml(what)} ${escapeHtml(fmtTime.format(new Date(when)))}</li>`)
    : [];
  return `
    <details class="receipt">
      <summary translate="no"${models.length ? ` title="${escapeHtml(models.join(" → "))}"` : ""}>Receipt · ${escapeHtml(summary.join(" · "))}</summary>
      <ul class="receipt-detail" translate="no">${details.join("") || "<li>No tools used</li>"}${changes.join("")}${timeline.join("")}</ul>
    </details>`;
}

function isSubstantiveReply(m) {
  if (!m) return false;
  if (m.tool_events && m.tool_events.length > 0) return true;
  if ((m.receipts || []).some((r) => ["file", "command", "agent", "team", "computer"].includes(r.kind))) return true;
  const text = (m.text || "").trim();
  return text.length >= 160 || text.includes("\n");
}

function relativeLuminance(hex) {
  const clean = String(hex || "").trim().replace(/^#/, "");
  const full = clean.length === 3 ? clean.replace(/(.)/g, "$1$1") : clean;
  if (!/^[0-9a-f]{6}$/i.test(full)) return null;
  const ch = [0, 2, 4].map((i) => {
    const v = parseInt(full.slice(i, i + 2), 16) / 255;
    return v <= 0.03928 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4);
  });
  return 0.2126 * ch[0] + 0.7152 * ch[1] + 0.0722 * ch[2];
}

function blendHex(hex, targetHex, ratio) {
  const parse = (h) => {
    const c = String(h).replace(/^#/, "");
    const f = c.length === 3 ? c.replace(/(.)/g, "$1$1") : c;
    return [0, 2, 4].map((i) => parseInt(f.slice(i, i + 2), 16));
  };
  const a = parse(hex);
  const b = parse(targetHex);
  const out = a.map((v, i) => Math.round(v + (b[i] - v) * ratio));
  return `#${out.map((n) => n.toString(16).padStart(2, "0")).join("")}`;
}

function guardCustomAgentColor(hex) {
  const lum = relativeLuminance(hex);
  if (lum === null) return "var(--agent-default)";
  const isDark = document.documentElement.dataset.theme === "dark";
  if (isDark && lum < 0.25) return blendHex(hex, "#ffffff", 0.62);
  if (!isDark && lum > 0.72) return blendHex(hex, "#09090b", 0.55);
  return hex;
}

const ROLE_TONE = {
  star: "var(--agent-coordinator)",
  explorer: "var(--agent-researcher)",
  shield: "var(--agent-verifier)",
  planner: "var(--agent-architect)",
  helper: "var(--agent-advisor)",
  coder: "var(--agent-coder)",
  saydoclaw: "var(--agent-saydoclaw)",
  claw: "var(--agent-saydoclaw)",
};

function agentTone(agent) {
  if (!agent) return "var(--agent-default)";
  const custom = agent.color || agent.hex_color;
  if (typeof custom === "string" && /^#[0-9a-f]{3}([0-9a-f]{3})?$/i.test(custom.trim())) {
    return guardCustomAgentColor(custom.trim());
  }
  if (agent.kind === "advisor") return "var(--agent-advisor)";
  return ROLE_TONE[resolveAvatarRole(agent)] || "var(--agent-default)";
}

function agentRoleLabel(agent) {
  if (!agent) return "";
  const raw = String(agent.role || agent.title || agent.description || "").trim();
  if (!raw) return agent.kind === "advisor" ? "Advisor" : "";
  return raw.length > 48 ? `${raw.slice(0, 45).trimEnd()}…` : raw;
}

function messageHtml(m, isLastAgentMessage, plan, canSave, sameSender = false) {
  const time = escapeHtml(fmtTime.format(new Date(m.timestamp)));
  if (m.sender_kind === "system") {
    const note = m.text.startsWith(DECLINED_PREFIX) ? "msg-system is-note" : "msg-system";
    return `<div class="${note}" role="note">${escapeHtml(m.text)}</div>`;
  }
  const copy = `<button type="button" class="link-btn" data-copy-msg="${escapeHtml(m.id)}">Copy</button>`;
  if (m.sender_kind === "user") {
    return `
      <div class="msg-row is-user${sameSender ? " is-same-sender" : ""}" data-msg="${escapeHtml(m.id)}">
        <div class="msg-head">
          <span class="msg-tools">${copy}<button type="button" class="link-btn" data-edit-new="${escapeHtml(m.id)}" title="Put this message back in the box to change and send again">Edit as new</button><button type="button" class="link-btn" data-save-goal="${escapeHtml(m.id)}" title="Save this request as a reusable goal template in Library">Save as goal</button></span>
          <span>${escapeHtml(m.sender_name || "You")} · <span class="msg-time">${time}</span></span>
        </div>
        <div class="msg-bubble">
          <div class="msg-body">${renderText(m.text)}</div>
        </div>
      </div>`;
  }

  // Models copy the "[Name] " tag the room history puts on their earlier replies; the head already names them.
  const selfTag = `[${m.sender_name}]`;
  if (m.text.trimStart().startsWith(selfTag)) m = { ...m, text: m.text.trimStart().slice(selfTag.length).trimStart() };
  let badge = "";
  let actions = "";
  let planHead = "";
  let body = `<div class="msg-body">${renderText(m.text)}</div>`;
  if (m.mode === "plan" && plan) {
    const [tone, label] = PLAN_STATUS[plan.status];
    badge = `<span class="badge ${tone}">${escapeHtml(label)}</span>`;
    planHead = `<div class="plan-head"><strong>Plan · Revision ${fmtInt.format(plan.revision)}</strong><span translate="no">Owner: ${escapeHtml(m.sender_name)}</span></div>`;
    // A decided plan folds to its head and badge, so a long session stays readable. The steps
    // stay one click away.
    if (plan.status !== "waiting") body = `<details class="plan-fold"><summary>Show the plan</summary>${body}</details>`;
    if (isLastAgentMessage) {
      actions = `
        <div class="msg-actions">
          <button type="button" class="btn btn-primary" data-approve-plan>Approve &amp; run</button>
          <button type="button" class="btn btn-secondary" data-edit-plan>Edit plan</button>
          <button type="button" class="btn btn-danger" data-decline-plan>Decline</button>
        </div>`;
    }
  } else if (m.mode === "review") {
    const approved = /^\s*APPROVE/i.test(m.text);
    badge = `<span class="badge ${approved ? "badge-ok" : "badge-warn"}">Second opinion · ${approved ? "approved" : "changes asked"}</span>`;
  } else if (m.mode === "stopped") {
    badge = `<span class="badge badge-warn">Stopped</span>`;
  } else if (canSave && isSubstantiveReply(m)) {
    actions = `
      <div class="msg-actions msg-actions-subtle">
        <button type="button" class="link-btn" data-save-skill="${escapeHtml(m.id)}" title="Keep the way this was done as a skill the agents can reuse">Save as skill</button>
        <button type="button" class="link-btn" data-save-workflow="${escapeHtml(m.id)}" title="Save the steps from this chat as a workflow template in Library">Save as workflow</button>
      </div>`;
  }

  const senderProfile = agentByName(m.sender_name);
  const tone = agentTone(senderProfile);
  const roleLabel = agentRoleLabel(senderProfile);
  const roleBadges = [];
  if (senderProfile?.parent_id) {
    roleBadges.push(`<span class="badge badge-sub">Sub-agent</span>`);
  }
  if (senderProfile?.kind === "advisor") {
    roleBadges.push(`<span class="badge badge-advisor">Advisor</span>`);
  }
  if (badge) roleBadges.push(badge);

  return `
    <div class="msg-row is-agent${sameSender ? " is-same-sender" : ""} ${m.mode ? `is-${escapeHtml(m.mode)}` : ""}" data-msg="${escapeHtml(m.id)}">
      <div class="msg-main">
        <div class="msg-bubble msg-card">
          <div class="msg-head msg-card-head">
            ${avatarHtml(senderProfile, "msg-avatar")}
            <span class="msg-sender" translate="no"${tone ? ` style="--tone:${tone}"` : ""}>${escapeHtml(m.sender_name)}</span>
            ${roleLabel ? `<span class="msg-role">${escapeHtml(roleLabel)}</span>` : ""}
            ${roleBadges.join("")}
            <span class="msg-head-end">
              <span class="msg-tools">${copy}</span>
              <span class="msg-time">${time}</span>
            </span>
          </div>
          ${planHead}
          ${body}
          ${receiptHtml(m, plan)}
        </div>
        ${actions}
      </div>
    </div>`;
}

function scrollChatToEnd() {
  const scrollEl = document.getElementById("main-content");
  scrollEl.scrollTop = scrollEl.scrollHeight;
}

// True while the person is at the newest line. Live updates follow the chat only then, so
// reading further up is never interrupted.
function chatAtEnd() {
  const scrollEl = document.getElementById("main-content");
  return scrollEl.scrollHeight - scrollEl.scrollTop - scrollEl.clientHeight < 96;
}

// "Jump to latest" shows only while the person reads further up.
function syncJumpLatest() {
  document.getElementById("jump-latest-btn").hidden = chatAtEnd();
}

async function loadChat(channelId) {
  const messages = await api(`/api/chats/${encodeURIComponent(channelId)}`);
  if (channelId !== state.activeChannel) return;
  const container = document.getElementById("chat-messages");
  document.getElementById("clear-chat-btn").hidden = !messages.length;
  // A refresh of the chat that is already open keeps its place and shows only what is new.
  const known = state.shownChannel === channelId ? new Set(state.shown.map((m) => m.id)) : null;
  const follow = !known || chatAtEnd();
  // A receipt or diff the person has open stays open: "message id/kind/position among that kind".
  // The kind matters: a plan that is decided gains a fold ahead of its receipt.
  const detailsKey = (el) => {
    const row = el.closest(".msg-row[data-msg]");
    const same = [...row?.querySelectorAll("details") || []].filter((d) => d.className === el.className);
    return row && `${row.dataset.msg}/${el.className}/${same.indexOf(el)}`;
  };
  const opened = known ? new Set([...container.querySelectorAll("details[open]")].map(detailsKey)) : new Set();
  state.shown = messages;
  state.shownChannel = channelId;

  if (!messages.length && !state.busy.has(channelId)) {
    const ag = agentById(channelId);
    const tm = ag ? null : teamById(channelId);
    container.innerHTML = emptyStateHtml(ag, tm);
    container.querySelectorAll(".starter-btn").forEach((btn) => {
      btn.addEventListener("click", () => {
        const input = document.getElementById("chat-input");
        input.value = btn.dataset.starter;
        input.dispatchEvent(new Event("input"));
        input.focus();
      });
    });
    container.querySelector("[data-plan-goal]")?.addEventListener("click", () => {
      const input = document.getElementById("chat-input");
      document.getElementById("opt-plan").checked = true;
      input.placeholder = "Describe the outcome. You get a plan to approve before anything changes…";
      input.focus();
    });
    container.querySelector("[data-open-library]")?.addEventListener("click", (ev) => {
      openLibraryDialog(ev.currentTarget.dataset.openLibrary || "goal");
    });
    return;
  }

  const last = messages[messages.length - 1];
  const plans = planStates(messages);
  // An approved plan whose run has not answered yet is in progress.
  if (state.busy.has(channelId)) {
    for (const plan of plans.values()) if (plan.status === "approved") plan.status = "running";
  }
  let day = "";
  const daySeparator = (m) => {
    const label = dayLabel(m.timestamp);
    if (label === day) return "";
    day = label;
    return `<div class="day-sep" role="separator">${escapeHtml(label)}</div>`;
  };
  // The answer to the latest request (a review may follow it) can be kept as a skill.
  const answer = messages
    .slice(messages.map((m) => m.sender_kind).lastIndexOf("user") + 1)
    .filter((m) => m.sender_kind === "agent" && !m.mode)
    .pop();
  container.innerHTML = messages
    .map((m, idx) => {
      const sep = daySeparator(m);
      const prev = idx > 0 ? messages[idx - 1] : null;
      const sameSender =
        !sep &&
        prev &&
        prev.sender_kind !== "system" &&
        m.sender_kind !== "system" &&
        prev.sender_kind === m.sender_kind &&
        prev.sender_name === m.sender_name;
      return sep + messageHtml(m, m === last && m.sender_kind === "agent", plans.get(m.id), m === answer, Boolean(sameSender));
    })
    .join("");
  // Only what is new slides in. The person's own message was on screen since they sent it.
  container.querySelectorAll(".msg-row[data-msg]").forEach((row) => {
    const isNew = !known || (!known.has(row.dataset.msg) && !row.classList.contains("is-user"));
    row.classList.toggle("is-new", isNew);
  });
  if (opened.size) {
    container.querySelectorAll("details").forEach((el) => {
      if (opened.has(detailsKey(el))) el.open = true;
    });
  }
  container.querySelector("[data-approve-plan]")?.addEventListener("click", async () => {
    const resume = state.activeWorkflow?.waitingApproval && state.activeWorkflow.channel === channelId;
    if (resume) {
      state.activeWorkflow.waitingApproval = false;
      syncWorkflowBar();
    }
    await sendMessage(APPROVE_TEXT, { review: document.getElementById("opt-review").checked });
    if (resume && state.activeWorkflow && state.activeWorkflow.channel === channelId) {
      const lastMsg = state.shown[state.shown.length - 1];
      if (lastMsg?.mode === "stopped") {
        cancelWorkflow();
      } else {
        await advanceWorkflow();
      }
    }
  });
  // Edit: the person says what to change and gets a new revision, still as a plan.
  container.querySelector("[data-edit-plan]")?.addEventListener("click", () => {
    const input = document.getElementById("chat-input");
    document.getElementById("opt-plan").checked = true;
    input.value = "Change the plan: ";
    input.dispatchEvent(new Event("input"));
    input.focus();
  });
  container.querySelector("[data-decline-plan]")?.addEventListener("click", async (e) => {
    if (state.activeWorkflow?.channel === channelId) cancelWorkflow();
    try {
      await withBusyButton(e.currentTarget, "Declining…", () =>
        post(`/api/chats/${encodeURIComponent(channelId)}/decline`, {})
      );
      await refreshState();
      await loadChat(channelId);
    } catch (err) {
      setFieldError("chat-error", err.message);
    }
  });
  container.querySelector("[data-save-skill]")?.addEventListener("click", () => {
    // The request, not the approval of its plan.
    const asked = messages
      .slice(0, messages.indexOf(answer))
      .reverse()
      .find((m) => m.sender_kind === "user" && m.text.trim() !== APPROVE_TEXT);
    saveAsSkill(asked ? asked.text : "", answer.text);
  });
  container.querySelector("[data-save-workflow]")?.addEventListener("click", () => {
    const steps = messages
      .filter((m) => m.sender_kind === "user" && m.text.trim() && m.text.trim() !== APPROVE_TEXT)
      .slice(-8)
      .map((m, idx) => ({
        title: `Step ${idx + 1}`,
        actor: "",
        instruction: m.text.trim(),
        mode: "",
        review: false,
      }));
    openLibraryEditor(
      {
        title: "",
        summary: `Workflow saved from ${chatName(channelId)}`,
        category: "Saved workflows",
        kind: "workflow",
        skills: [],
        spec: { target: channelId, steps: steps.length ? steps : [{ title: "Step 1", actor: "", instruction: "", mode: "", review: false }] },
      },
      "workflow",
      true
    );
  });
  // Back in a chat that is still waiting for its reply: show the "working" row again.
  if (state.busy.has(channelId)) {
    container.querySelector(".msg-actions")?.remove();
    container.insertAdjacentHTML("beforeend", pendingRowHtml(channelId));
  }
  if (follow) scrollChatToEnd();
}

// Opens the skill form filled in from a finished run. It is saved as a draft: an agent only
// uses it after the person presses "Start using".
function saveAsSkill(request, answer) {
  openSettings("skills");
  const words = request.toLowerCase().match(/[a-z0-9]+/g) || [];
  document.getElementById("skill-name").value = words.slice(0, 4).join("-");
  document.getElementById("skill-desc").value = request.replace(/\s+/g, " ").trim().slice(0, 120);
  document.getElementById("skill-body").value = `When asked: ${request.trim()}\n\nDo it the way that worked:\n${answer.trim()}`;
  setFieldError("skill-error", "");
  const form = document.getElementById("skill-draft-form");
  form.scrollIntoView({ block: "nearest" });
  document.getElementById("skill-name").focus();
}

// ---- Library: reusable agent, team, goal, and workflow templates ----

const LIB_KIND_LABEL = {
  agent: "Agent",
  team: "Team",
  goal: "Goal",
  workflow: "Workflow",
  plugin: "Plugin",
};

function templateById(id) {
  return (state.library || []).find((t) => t.id === id) || null;
}

async function loadLibrary() {
  state.library = await api("/api/library");
  renderLibrary();
  return state.library;
}

function setLibraryTab(tab) {
  state.libraryTab = tab || "all";
  document.querySelectorAll("[data-lib-tab]").forEach((btn) => {
    const active = btn.dataset.libTab === state.libraryTab;
    btn.classList.toggle("is-active", active);
    btn.setAttribute("aria-selected", String(active));
    btn.tabIndex = active ? 0 : -1;
  });
  renderLibrary();
}

function openLibraryDialog(tab = "all") {
  closeModelMenu(false);
  document.getElementById("lib-import-form").hidden = true;
  document.getElementById("lib-import-btn").setAttribute("aria-expanded", "false");
  setFieldError("lib-import-error", "");
  setLibraryTab(tab);
  const dlg = document.getElementById("library-dialog");
  if (!dlg.open) dlg.showModal();
  loadLibrary().catch((e) => showToast(e.message, true));
}

function libraryMetaParts(t) {
  const parts = [];
  if (t.category) parts.push(t.category);
  if (t.kind === "agent" && t.spec) {
    parts.push(t.spec.kind === "advisor" ? "Advisor · read-only" : t.spec.kind === "coder" ? "Coder" : t.spec.kind === "saydo_claw" ? "SaydoClaw" : "Co-worker");
    if (t.spec.default_tier) parts.push(tierBadgeLabel(t.spec.default_tier));
  } else if (t.kind === "team" && t.spec) {
    const n = (t.spec.members || []).length;
    parts.push(`${n} ${n === 1 ? "member" : "members"}`);
  } else if (t.kind === "goal" && t.spec) {
    if (t.spec.plan_first) parts.push("Plan first");
    if (t.spec.second_opinion) parts.push("Second opinion");
  } else if (t.kind === "workflow" && t.spec) {
    const n = (t.spec.steps || []).length;
    parts.push(`${n} ${n === 1 ? "step" : "steps"}`);
  } else if (t.kind === "plugin" && t.spec) {
    parts.push(t.spec.mount || "panel");
    const n = Object.keys(t.spec.files || {}).length;
    if (n) parts.push(`${n} ${n === 1 ? "file" : "files"}`);
  }
  if ((t.skills || []).length) parts.push(`Skills: ${t.skills.join(", ")}`);
  if ((t.custom_skills || []).length) parts.push(`${t.custom_skills.length} draft skill(s)`);
  if (t.routine) parts.push(`Schedule: ${describeCron(t.routine.cron)}`);
  return parts;
}

function libraryDetailsHtml(t) {
  if (t.kind === "team" && (t.spec?.members || []).length) {
    const items = t.spec.members
      .map((m) => `<li><strong>${escapeHtml(m.name)}</strong> — ${escapeHtml(m.role)}</li>`)
      .join("");
    return `<details class="lib-details"><summary>Members</summary><ul class="lib-details-body">${items}</ul></details>`;
  }
  if (t.kind === "goal" && (t.spec?.success_criteria || []).length) {
    const items = t.spec.success_criteria.map((c) => `<li>${escapeHtml(c)}</li>`).join("");
    return `<details class="lib-details"><summary>Done when</summary><ul class="lib-details-body">${items}</ul></details>`;
  }
  if (t.kind === "workflow" && (t.spec?.steps || []).length) {
    const items = t.spec.steps
      .map((s) => `<li><strong>${escapeHtml(s.title)}</strong>${s.actor ? ` @${escapeHtml(s.actor)}` : ""}${s.mode === "plan" ? " (plan first)" : ""} — ${escapeHtml(s.instruction)}</li>`)
      .join("");
    return `<details class="lib-details"><summary>Steps</summary><ol class="lib-details-body">${items}</ol></details>`;
  }
  return "";
}

function libraryCardHtml(t) {
  const id = escapeHtml(t.id);
  const custom = t.origin === "custom";
  const badges = [`<span class="badge badge-tier">${escapeHtml(LIB_KIND_LABEL[t.kind] || t.kind)}</span>`];
  if (custom) badges.push(`<span class="badge">Saved</span>`);
  if (t.installed) badges.push(`<span class="badge badge-ok">Added</span>`);

  const primary = [];
  if (t.kind === "agent") {
    if (t.installed && t.installed_channel) {
      primary.push(`<button type="button" class="btn btn-secondary btn-sm" data-lib-open="${escapeHtml(t.installed_channel)}">Open chat</button>`);
    } else {
      primary.push(`<button type="button" class="btn btn-primary btn-sm" data-lib-apply="${id}">Add agent</button>`);
    }
    primary.push(`<button type="button" class="btn-ghost btn-sm" data-lib-customize="${id}">Customize…</button>`);
    if (t.routine && t.installed && t.installed_channel) {
      primary.push(`<button type="button" class="btn-ghost btn-sm" data-lib-routine="${id}">Add paused routine</button>`);
    }
  } else if (t.kind === "team") {
    if (t.installed && t.installed_channel) {
      primary.push(`<button type="button" class="btn btn-secondary btn-sm" data-lib-open="${escapeHtml(t.installed_channel)}">Open room</button>`);
    } else {
      primary.push(`<button type="button" class="btn btn-primary btn-sm" data-lib-apply="${id}">Add team</button>`);
    }
    primary.push(`<button type="button" class="btn-ghost btn-sm" data-lib-customize="${id}">Customize…</button>`);
  } else if (t.kind === "goal") {
    primary.push(`<button type="button" class="btn btn-primary btn-sm" data-lib-apply="${id}">Use goal</button>`);
  } else if (t.kind === "workflow") {
    primary.push(`<button type="button" class="btn btn-primary btn-sm" data-lib-run-wf="${id}">Run steps</button>`);
    primary.push(`<button type="button" class="btn btn-secondary btn-sm" data-lib-load-wf="${id}">Use in chat</button>`);
    primary.push(`<button type="button" class="btn-ghost btn-sm" data-lib-routine="${id}">Add paused routine</button>`);
  } else if (t.kind === "plugin") {
    if (t.installed && t.installed_channel) {
      primary.push(`<button type="button" class="btn btn-secondary btn-sm" data-lib-open-plugin="${escapeHtml(t.installed_channel)}">Open in Roam</button>`);
      primary.push(`<a class="btn-ghost btn-sm" href="/api/plugins/${encodeURIComponent(t.installed_channel)}/export" download="${escapeHtml(t.installed_channel)}.saydo-plugin.json">Download</a>`);
    } else {
      primary.push(`<button type="button" class="btn btn-primary btn-sm" data-lib-apply="${id}">Add plugin</button>`);
    }
    primary.push(`<button type="button" class="btn-ghost btn-sm" data-lib-customize="${id}">Customize…</button>`);
  }

  const secondary = [
    `<button type="button" class="link-btn" data-lib-copy="${id}">Copy JSON</button>`,
    `<button type="button" class="link-btn" data-lib-dup="${id}">Duplicate</button>`,
  ];
  if (custom) {
    secondary.push(`<button type="button" class="link-btn" data-lib-edit="${id}">Edit</button>`);
    secondary.push(`<button type="button" class="link-btn" data-lib-delete="${id}">Remove</button>`);
  }

  const meta = libraryMetaParts(t);
  return `
    <article class="library-card">
      <div class="library-card-head">
        <h3 class="library-card-title">${escapeHtml(t.title)}</h3>
        <div class="library-card-badges">${badges.join("")}</div>
      </div>
      ${t.summary ? `<p class="library-card-summary">${escapeHtml(t.summary)}</p>` : ""}
      ${meta.length ? `<div class="library-card-meta">${meta.map((p) => `<span>${escapeHtml(p)}</span>`).join("")}</div>` : ""}
      ${libraryDetailsHtml(t)}
      <div class="library-card-actions">${primary.join("")}${secondary.join("")}</div>
    </article>`;
}

function renderLibrary() {
  const list = document.getElementById("lib-list");
  const empty = document.getElementById("lib-empty");
  if (!list || !empty) return;
  const q = (document.getElementById("lib-search")?.value || "").trim().toLowerCase();
  const tab = state.libraryTab || "all";
  const rows = (state.library || []).filter((t) => {
    if (tab === "saved" && t.origin !== "custom") return false;
    if (tab !== "all" && tab !== "saved" && t.kind !== tab) return false;
    if (!q) return true;
    const hay = `${t.title} ${t.summary} ${t.category} ${t.id} ${(t.skills || []).join(" ")}`.toLowerCase();
    return hay.includes(q);
  });
  list.innerHTML = rows.map(libraryCardHtml).join("");
  empty.hidden = rows.length > 0;
}

function syncWorkflowBar() {
  const bar = document.getElementById("workflow-bar");
  const textEl = document.getElementById("workflow-bar-text");
  if (!bar || !textEl) return;
  const wf = state.activeWorkflow;
  bar.hidden = !wf;
  if (!wf) return;
  const stepNum = Math.min(wf.index + 1, wf.steps.length);
  const current = wf.steps[wf.index];
  if (wf.waitingApproval) {
    textEl.textContent = `${wf.title} — approve plan to continue to step ${stepNum} of ${wf.steps.length}`;
  } else if (current) {
    textEl.textContent = `${wf.title} — step ${stepNum} of ${wf.steps.length}: ${current.title}`;
  } else {
    textEl.textContent = wf.title;
  }
}

function cancelWorkflow() {
  state.activeWorkflow = null;
  syncWorkflowBar();
}

async function advanceWorkflow() {
  const wf = state.activeWorkflow;
  if (!wf) return;
  if (wf.index >= wf.steps.length) {
    const title = wf.title;
    cancelWorkflow();
    showToast(`Workflow “${title}” finished`);
    return;
  }
  const step = wf.steps[wf.index];
  const isTeam = Boolean(teamById(wf.channel));
  const actorPrefix = isTeam && step.actor ? `@${step.actor} ` : "";
  const prompt = `${actorPrefix}${step.title}: ${step.instruction}`;
  syncWorkflowBar();
  await sendMessage(prompt, {
    plan: step.mode === "plan",
    review: Boolean(step.review),
    channel: wf.channel,
  });
  if (state.activeWorkflow !== wf) return;
  const lastMsg = state.shownChannel === wf.channel ? state.shown[state.shown.length - 1] : null;
  if (lastMsg?.mode === "stopped") {
    cancelWorkflow();
    return;
  }
  wf.index += 1;
  if (step.mode === "plan" && wf.index < wf.steps.length) {
    wf.waitingApproval = true;
    syncWorkflowBar();
    return;
  }
  await advanceWorkflow();
}

async function runWorkflowSteps(title, channel, steps) {
  if (!steps || !steps.length) return;
  if (state.busy.has(channel)) {
    showToast("Wait for the current turn in that chat to finish first.", true);
    return;
  }
  state.activeWorkflow = { title, channel, steps: steps.slice(), index: 0, waitingApproval: false };
  selectChannel(channel);
  await advanceWorkflow();
}

function loadGoalIntoComposer(channelId, composer) {
  if (channelId) selectChannel(channelId);
  const input = document.getElementById("chat-input");
  input.value = composer.prompt;
  document.getElementById("opt-plan").checked = Boolean(composer.plan_first);
  document.getElementById("opt-review").checked = Boolean(composer.second_opinion);
  input.dispatchEvent(new Event("input"));
  input.focus();
  const match = /\{\{[^}]+\}\}/.exec(input.value);
  if (match) {
    input.setSelectionRange(match.index, match.index + match[0].length);
  }
}

async function applyLibraryTemplate(id, { mode = "apply", installRoutine = false } = {}) {
  const tpl = templateById(id);
  const res = await post(`/api/library/${encodeURIComponent(id)}/apply`, {
    install_routine: installRoutine,
  });
  await refreshState();
  await loadLibrary();
  if (res.drafted_skills && res.drafted_skills.length) {
    showToast(`Added with ${res.drafted_skills.length} draft skill(s) — review in Settings, Skills.`);
  } else {
    showToast(res.message);
  }
  if (installRoutine && (tpl?.kind === "workflow" || tpl?.kind === "agent")) {
    return res;
  }
  const dlg = document.getElementById("library-dialog");
  if (res.kind === "agent" || res.kind === "team") {
    if (dlg.open) dlg.close();
    if (res.channel_id) selectChannel(res.channel_id);
  } else if (res.kind === "goal" && res.composer) {
    if (dlg.open) dlg.close();
    loadGoalIntoComposer(res.channel_id, res.composer);
  } else if (res.kind === "workflow" && res.workflow) {
    if (dlg.open) dlg.close();
    const channel = res.channel_id || defaultTeamId();
    if (mode === "load") {
      selectChannel(channel);
      const input = document.getElementById("chat-input");
      input.value = res.workflow.compiled_prompt;
      input.dispatchEvent(new Event("input"));
      input.focus();
    } else {
      await runWorkflowSteps(tpl?.title || "Workflow", channel, res.workflow.steps);
    }
  } else if (res.kind === "plugin") {
    await loadRoamPlugins();
    if (dlg.open) dlg.close();
    await openRoamDialog({ openPlugins: true });
  }
  return res;
}

function populateTargetSelect(sel, includeEmpty = true) {
  const topAgents = agents().filter((a) => !a.parent_id);
  const teamList = teams();
  const opt = (x) => `<option value="${escapeHtml(x.id)}">${escapeHtml(x.name)}</option>`;
  sel.innerHTML =
    (includeEmpty ? `<option value="">Current chat</option>` : "") +
    (teamList.length ? `<optgroup label="Teams">${teamList.map(opt).join("")}</optgroup>` : "") +
    (topAgents.length ? `<optgroup label="Agents">${topAgents.map(opt).join("")}</optgroup>` : "");
}

function syncLibraryEditorKind() {
  const kind = document.getElementById("lib-ed-kind").value;
  document.querySelectorAll("[data-lib-kind]").forEach((sec) => {
    sec.hidden = sec.dataset.libKind !== kind;
  });
}

function renderWorkflowStepRows(steps) {
  const host = document.getElementById("lib-wf-steps");
  const rows = steps && steps.length ? steps : [{ title: "Step 1", actor: "", instruction: "", mode: "", review: false }];
  host.innerHTML = rows
    .map(
      (s, i) => `
      <div class="lib-wf-step-card" data-wf-step>
        <div class="lib-wf-step-head">
          <span class="field-label">Step ${i + 1}</span>
          ${rows.length > 1 ? `<button type="button" class="link-btn" data-wf-remove="${i}">Remove step</button>` : ""}
        </div>
        <div class="form-row">
          <input class="input" data-wf-title type="text" placeholder="Step title" value="${escapeHtml(s.title || "")}" />
          <input class="input" data-wf-actor type="text" placeholder="@agent id (optional)" value="${escapeHtml(s.actor || "")}" />
        </div>
        <textarea class="input" data-wf-instruction rows="2" placeholder="What should happen in this step?">${escapeHtml(s.instruction || "")}</textarea>
        <div class="lib-wf-step-opts">
          <label class="check-row"><input type="checkbox" data-wf-plan${s.mode === "plan" ? " checked" : ""} /><span>Plan first</span></label>
          <label class="check-row"><input type="checkbox" data-wf-review${s.review ? " checked" : ""} /><span>Second opinion</span></label>
        </div>
      </div>`
    )
    .join("");
}

function readWorkflowStepRows() {
  return [...document.querySelectorAll("[data-wf-step]")].map((card, i) => ({
    title: card.querySelector("[data-wf-title]").value.trim() || `Step ${i + 1}`,
    actor: card.querySelector("[data-wf-actor]").value.trim().replace(/^@/, "") || null,
    instruction: card.querySelector("[data-wf-instruction]").value.trim(),
    mode: card.querySelector("[data-wf-plan]").checked ? "plan" : "",
    review: card.querySelector("[data-wf-review]").checked,
  }));
}

function openLibraryEditor(template = null, presetKind = "agent", isNew = false) {
  const editing = template && !isNew && template.origin === "custom";
  state.editingLibraryId = editing ? template.id : null;
  state.editingLibrarySnapshot = template
    ? {
        custom_skills: template.custom_skills || [],
        starters: template.starters || [],
        teamMembers: template.kind === "team" ? template.spec?.members || [] : null,
        pluginFiles: template.kind === "plugin" ? template.spec?.files || {} : null,
        pluginSlug: template.kind === "plugin" ? template.spec?.slug || "" : "",
        budget_usd: template.routine?.budget_usd ?? null,
      }
    : null;
  const form = document.getElementById("lib-editor-form");
  form.reset();
  setFieldError("lib-editor-error", "");
  document.getElementById("lib-editor-title").textContent = editing ? `Edit ${template.title}` : "New template";

  const kind = template ? template.kind : presetKind;
  const kindSel = document.getElementById("lib-ed-kind");
  kindSel.value = kind;
  kindSel.disabled = editing;
  syncLibraryEditorKind();

  document.getElementById("lib-ed-title").value = template ? `${template.title}${isNew && template.id ? " (copy)" : ""}` : "";
  document.getElementById("lib-ed-summary").value = template?.summary || "";
  document.getElementById("lib-ed-category").value = template?.category || "";

  populateTargetSelect(document.getElementById("lib-gl-target"), true);
  populateTargetSelect(document.getElementById("lib-wf-target"), true);

  const memberHost = document.getElementById("lib-tm-members");
  const snapMembers = template?.kind === "team" ? template.spec?.members || [] : [];
  const snapSet = new Set(snapMembers.map((m) => m.slug));
  const noteEl = document.getElementById("lib-tm-note");
  if (editing && kind === "team" && snapMembers.length) {
    noteEl.hidden = false;
    noteEl.textContent = `Keeping snapshotted members (${snapMembers.map((m) => m.name).join(", ")}) unless you select agents below.`;
  } else {
    noteEl.hidden = true;
  }
  memberHost.innerHTML = agents()
    .map(
      (a) =>
        `<label class="choice"><input type="checkbox" name="lib_tm_member" value="${escapeHtml(a.id)}"${snapSet.has(a.id) ? " checked" : ""} /><span><strong translate="no">${escapeHtml(a.name)}</strong></span></label>`
    )
    .join("");

  const skillSet = new Set(template?.skills || []);
  form.querySelectorAll('input[name="lib_skill"]').forEach((box) => {
    box.checked = skillSet.has(box.value);
  });

  if (kind === "agent" && template?.spec) {
    document.getElementById("lib-ag-name").value = template.spec.name || "";
    document.getElementById("lib-ag-role").value = template.spec.role || "";
    document.getElementById("lib-ag-kind").value = template.spec.kind || "coworker";
    document.getElementById("lib-ag-tier").value = template.spec.default_tier || "";
    document.getElementById("lib-ag-effort").value = template.spec.effort || "";
    document.getElementById("lib-ag-budget").value = template.spec.budget_usd ?? 0.75;
    document.getElementById("lib-ag-focus").value = template.spec.system_focus || "";
  } else if (kind === "team" && template?.spec) {
    document.getElementById("lib-tm-name").value = template.spec.name || "";
    document.getElementById("lib-tm-desc").value = template.spec.description || "";
  } else if (kind === "goal" && template?.spec) {
    document.getElementById("lib-gl-prompt").value = template.spec.prompt || "";
    document.getElementById("lib-gl-criteria").value = (template.spec.success_criteria || []).join("\n");
    document.getElementById("lib-gl-target").value = template.spec.target || "";
    document.getElementById("lib-gl-plan").checked = template.spec.plan_first !== false;
    document.getElementById("lib-gl-review").checked = Boolean(template.spec.second_opinion);
  } else if (kind === "workflow" && template?.spec) {
    document.getElementById("lib-wf-target").value = template.spec.target || "";
    renderWorkflowStepRows(template.spec.steps || []);
  } else if (kind === "plugin" && template?.spec) {
    const entry = template.spec.entry || "index.html";
    document.getElementById("lib-pl-mount").value = template.spec.mount || "panel";
    document.getElementById("lib-pl-entry").value = entry;
    document.getElementById("lib-pl-html").value = (template.spec.files && template.spec.files[entry]) || "";
  }
  if (kind !== "workflow" || !template?.spec) {
    renderWorkflowStepRows([]);
  }

  const hasRt = Boolean(template?.routine);
  document.getElementById("lib-ed-has-routine").checked = hasRt;
  document.getElementById("lib-ed-routine-fields").hidden = !hasRt;
  document.getElementById("lib-rt-name").value = template?.routine?.name || "";
  document.getElementById("lib-rt-cron").value = template?.routine?.cron || "0 9 * * 1-5";
  document.getElementById("lib-rt-task").value = template?.routine?.task || "";

  const dlg = document.getElementById("library-editor-dialog");
  if (!dlg.open) dlg.showModal();
  document.getElementById("lib-ed-title").focus();
}

async function saveLibraryEditor() {
  const form = document.getElementById("lib-editor-form");
  setFieldError("lib-editor-error", "");
  const kind = document.getElementById("lib-ed-kind").value;
  const title = document.getElementById("lib-ed-title").value.trim();
  if (!title) return setFieldError("lib-editor-error", "Give the template a title.", "lib-ed-title");

  const skills = [...form.querySelectorAll('input[name="lib_skill"]:checked')].map((b) => b.value);
  const routine = document.getElementById("lib-ed-has-routine").checked
    ? {
        name: document.getElementById("lib-rt-name").value.trim() || title,
        cron: document.getElementById("lib-rt-cron").value.trim() || "0 9 * * 1-5",
        task: document.getElementById("lib-rt-task").value.trim(),
        budget_usd: state.editingLibrarySnapshot?.budget_usd ?? null,
      }
    : null;
  if (routine && !routine.task) {
    return setFieldError("lib-editor-error", "Say what the paused schedule should do.", "lib-rt-task");
  }

  let spec = null;
  if (kind === "agent") {
    const name = document.getElementById("lib-ag-name").value.trim() || title;
    const role = document.getElementById("lib-ag-role").value.trim();
    const system_focus = document.getElementById("lib-ag-focus").value.trim();
    const budget_usd = parseFloat(document.getElementById("lib-ag-budget").value);
    if (!role) return setFieldError("lib-editor-error", "Say in a few words what the agent does.", "lib-ag-role");
    if (!system_focus) return setFieldError("lib-editor-error", "Add instructions for the agent.", "lib-ag-focus");
    spec = {
      slug: "",
      name,
      role,
      system_focus,
      kind: document.getElementById("lib-ag-kind").value,
      default_tier: document.getElementById("lib-ag-tier").value || null,
      model: null,
      effort: document.getElementById("lib-ag-effort").value || null,
      budget_usd: Number.isFinite(budget_usd) && budget_usd > 0 ? budget_usd : 0.75,
      icon: "",
    };
  } else if (kind === "team") {
    const name = document.getElementById("lib-tm-name").value.trim() || title;
    const checkedIds = [...form.querySelectorAll('input[name="lib_tm_member"]:checked')].map((el) => el.value);
    const snap = state.editingLibrarySnapshot?.teamMembers || [];
    const members = checkedIds.length
      ? checkedIds
          .map((id) => {
            const live = agentById(id);
            if (live) {
              return {
                slug: live.id,
                name: live.name,
                role: live.role,
                system_focus: live.system_focus,
                kind: live.kind,
                default_tier: live.default_tier || null,
                model: live.model || null,
                effort: live.effort || null,
                budget_usd: live.budget_usd,
                icon: live.icon || "",
              };
            }
            return snap.find((m) => m.slug === id) || null;
          })
          .filter(Boolean)
      : snap;
    spec = {
      name,
      description: document.getElementById("lib-tm-desc").value.trim(),
      members,
    };
  } else if (kind === "goal") {
    const prompt = document.getElementById("lib-gl-prompt").value.trim();
    if (!prompt) return setFieldError("lib-editor-error", "Write the goal prompt.", "lib-gl-prompt");
    spec = {
      prompt,
      success_criteria: document
        .getElementById("lib-gl-criteria")
        .value.split(/\r?\n/)
        .map((s) => s.trim())
        .filter(Boolean),
      target: document.getElementById("lib-gl-target").value || null,
      plan_first: document.getElementById("lib-gl-plan").checked,
      second_opinion: document.getElementById("lib-gl-review").checked,
    };
  } else if (kind === "workflow") {
    const steps = readWorkflowStepRows();
    if (!steps.length || steps.some((s) => !s.instruction)) {
      return setFieldError("lib-editor-error", "Every workflow step needs an instruction.");
    }
    spec = {
      target: document.getElementById("lib-wf-target").value || null,
      steps,
    };
  } else if (kind === "plugin") {
    const entry = document.getElementById("lib-pl-entry").value.trim() || "index.html";
    const html = document.getElementById("lib-pl-html").value;
    const files = Object.assign({}, state.editingLibrarySnapshot?.pluginFiles || {});
    if (html.trim()) files[entry] = html;
    spec = {
      slug: state.editingLibrarySnapshot?.pluginSlug || "",
      entry,
      mount: document.getElementById("lib-pl-mount").value || "panel",
      files,
    };
  }

  const payload = {
    id: state.editingLibraryId || "",
    title,
    summary: document.getElementById("lib-ed-summary").value.trim(),
    category: document.getElementById("lib-ed-category").value.trim(),
    skills,
    custom_skills: state.editingLibrarySnapshot?.custom_skills || [],
    routine,
    starters: state.editingLibrarySnapshot?.starters || [],
    kind,
    spec,
  };
  if (state.editingLibraryId) payload.update_id = state.editingLibraryId;

  try {
    await withBusyButton(document.getElementById("lib-editor-save-btn"), "Saving…", async () => {
      state.library = await post("/api/library", payload);
      document.getElementById("library-editor-dialog").close();
      await refreshState();
      renderLibrary();
      showToast(state.editingLibraryId ? "Template updated" : "Template saved to library");
    });
  } catch (err) {
    setFieldError("lib-editor-error", err.message);
  }
}

function populateAgentTemplateSelect() {
  const sel = document.getElementById("agent-template-select");
  if (!sel) return;
  const fill = () => {
    const items = (state.library || []).filter((t) => t.kind === "agent");
    sel.innerHTML =
      `<option value="">Blank agent</option>` +
      items.map((t) => `<option value="${escapeHtml(t.id)}">${escapeHtml(t.title)}${t.origin === "custom" ? " (Saved)" : ""}</option>`).join("");
  };
  fill();
  loadLibrary().then(fill).catch(() => {});
}

function applyAgentTemplateToForm(id) {
  const tpl = templateById(id);
  if (!tpl || tpl.kind !== "agent" || !tpl.spec) return;
  const form = document.getElementById("agent-form");
  const bp = tpl.spec;
  document.getElementById("agent-name-input").value = bp.name || "";
  document.getElementById("agent-role-input").value = bp.role || "";
  document.getElementById("agent-focus-input").value = bp.system_focus || "";
  document.getElementById("agent-tier-input").value = bp.default_tier || "";
  document.getElementById("agent-budget-input").value = bp.budget_usd ?? 0.75;
  form.elements.agent_kind.value = bp.kind || "coworker";
  form.elements.agent_effort.value = bp.effort || "";
  if (bp.icon) {
    const radio = form.querySelector(`input[name="agent_icon"][value="${CSS.escape(bp.icon)}"]`);
    if (radio) radio.checked = true;
  }
  state.agentModelWanted = bp.model || "";
  syncAgentModelFields();
}

function populateTeamTemplateSelect() {
  const sel = document.getElementById("team-template-select");
  if (!sel) return;
  const fill = () => {
    const items = (state.library || []).filter((t) => t.kind === "team");
    sel.innerHTML =
      `<option value="">Blank team</option>` +
      items.map((t) => `<option value="${escapeHtml(t.id)}">${escapeHtml(t.title)}${t.origin === "custom" ? " (Saved)" : ""}</option>`).join("");
  };
  fill();
  loadLibrary().then(fill).catch(() => {});
}

function applyTeamTemplateToForm(id) {
  const tpl = templateById(id);
  if (!tpl || tpl.kind !== "team" || !tpl.spec) return;
  const bp = tpl.spec;
  document.getElementById("team-name-input").value = bp.name || "";
  document.getElementById("team-desc-input").value = bp.description || "";
  const wanted = new Set((bp.members || []).map((m) => m.slug));
  document.querySelectorAll('input[name="team_member"]').forEach((box) => {
    box.checked = wanted.has(box.value);
  });
}

async function saveCurrentAgentFormToLibrary() {
  const p = agentPayload();
  if (!p.name) return setFieldError("agent-error", "Give the agent a name before saving it as a template.", "agent-name-input");
  if (!p.role) return setFieldError("agent-error", "Say in a few words what it does.", "agent-role-input");
  if (!p.system_focus) return setFieldError("agent-error", "Add a line of instructions.", "agent-focus-input");
  setFieldError("agent-error", "");
  try {
    await withBusyButton(document.getElementById("agent-save-template-btn"), "Saving…", async () => {
      state.library = await post("/api/library", {
        title: p.name,
        summary: p.role,
        category: "Saved agents",
        skills: [],
        kind: "agent",
        spec: {
          slug: "",
          name: p.name,
          role: p.role,
          system_focus: p.system_focus,
          kind: p.kind,
          default_tier: p.default_tier,
          model: p.model,
          effort: p.effort,
          budget_usd: Number.isFinite(p.budget_usd) && p.budget_usd > 0 ? p.budget_usd : 0.75,
          icon: p.icon,
        },
      });
      await refreshState();
      populateAgentTemplateSelect();
      showToast(`Saved ${p.name} to library`);
    });
  } catch (err) {
    setFieldError("agent-error", err.message);
  }
}

async function saveCurrentTeamFormToLibrary() {
  const name = document.getElementById("team-name-input").value.trim();
  if (!name) return setFieldError("team-error", "Give the team a name before saving it as a template.", "team-name-input");
  setFieldError("team-error", "");
  const selectedIds = Array.from(document.querySelectorAll('input[name="team_member"]:checked')).map((el) => el.value);
  const memberProfiles = selectedIds.length ? selectedIds.map(agentById).filter(Boolean) : agents().filter((a) => !a.parent_id);
  const members = memberProfiles.map((a) => ({
    slug: a.id,
    name: a.name,
    role: a.role,
    system_focus: a.system_focus,
    kind: a.kind,
    default_tier: a.default_tier || null,
    model: a.model || null,
    effort: a.effort || null,
    budget_usd: a.budget_usd,
    icon: a.icon || "",
  }));
  const description = document.getElementById("team-desc-input").value.trim();
  try {
    await withBusyButton(document.getElementById("team-save-template-btn"), "Saving…", async () => {
      state.library = await post("/api/library", {
        title: name,
        summary: description || `${members.length} ${members.length === 1 ? "member" : "members"}`,
        category: "Saved teams",
        skills: [],
        kind: "team",
        spec: { name, description, members },
      });
      await refreshState();
      populateTeamTemplateSelect();
      showToast(`Saved team ${name} to library`);
    });
  } catch (err) {
    setFieldError("team-error", err.message);
  }
}

const MAX_ATTACH_FILES = 8;
const MAX_ATTACH_BYTES = 5 * 1024 * 1024;

function attached() {
  if (!state.attachments.has(state.activeChannel)) state.attachments.set(state.activeChannel, []);
  return state.attachments.get(state.activeChannel);
}

function renderAttachments() {
  const strip = document.getElementById("attach-strip");
  const files = attached();
  strip.classList.toggle("is-hidden", !files.length);
  strip.innerHTML = files
    .map(
      (f, i) =>
        `<span class="attach-chip" translate="no">${escapeHtml(f.path)} · ${fmtInt.format(Math.ceil(f.bytes / 1024))} KB<button type="button" class="link-btn" data-detach="${i}" aria-label="Leave ${escapeHtml(f.path)} out of this message" title="Leaves it out of this message. The file stays in the folder.">×</button></span>`
    )
    .join("");
}

// Copies files into the work folder, where the agents can read them, and lists them above
// the message box. The message then names their paths.
async function attachFiles(fileList) {
  const files = attached();
  for (const file of fileList) {
    if (files.length >= MAX_ATTACH_FILES) {
      showToast(`A message takes up to ${MAX_ATTACH_FILES} files.`, true);
      break;
    }
    if (!file.size || file.size > MAX_ATTACH_BYTES) {
      showToast(`${file.name}: a file must not be empty or over 5 MB.`, true);
      continue;
    }
    try {
      files.push(
		await api(`/api/files?${new URLSearchParams({ name: file.name, channel: state.activeChannel })}`, {
          method: "POST",
          headers: { "Content-Type": "application/octet-stream" },
          body: file,
        })
      );
    } catch (err) {
      showToast(`${file.name}: ${err.message}`, true);
    }
  }
  renderAttachments();
}

// Folds the raw steps of a turn into what the working row shows: the answers that are in, and
// for each agent its steps so far. A tool call and its result share one line.
function foldSteps(steps = []) {
  const answers = [];
  const lanes = new Map();
  for (const step of steps) {
    if (!lanes.has(step.actor)) lanes.set(step.actor, { lines: [], now: "", answered: false, draft: "" });
    const lane = lanes.get(step.actor);
    // What the model is writing now; any later step of the agent ends it.
    lane.draft = step.kind === "draft" ? step.summary : "";
    if (step.kind === "draft") {
      lane.now = "";
    } else if (step.kind === "answer") {
      answers.push(step);
      lane.answered = true;
      lane.now = "";
    } else if (step.kind === "thinking" || step.kind === "consent") {
      if (step.kind === "consent") {
        // The held command has not started running yet; remove its provisional "Running …" line.
        const openIdx = lane.lines.findLastIndex((line) => line.state === "run");
        if (openIdx >= 0) lane.lines.splice(openIdx, 1);
      }
      lane.now = step.summary;
      lane.answered = false;
    } else if (step.kind === "thought") {
      lane.lines.push({ state: "thought", text: step.summary });
    } else if (step.kind === "action") {
      lane.now = "";
      lane.lines.push({ state: "run", text: step.summary, at: step.timestamp_ms });
    } else if (step.kind === "action_done") {
      lane.now = "";
      const open = lane.lines.findLast((line) => line.state === "run");
      const failed = step.ok === false;
      const done = {
        state: failed ? "fail" : "ok",
        text: step.summary.replace(/ (ok|failed)$/, ""),
        detail: failed ? (step.detail || "failed") : "",
      };
      if (open) Object.assign(open, done, { ms: step.timestamp_ms - open.at });
      else lane.lines.push(done);
    }
  }
  return { answers, lanes };
}

// The latest thing a working chat did, for the activity list.
function latestStep(channel) {
  const last = state.liveProgress.get(channel)?.findLast((step) => step.kind !== "answer");
  if (!last) return "";
  return last.kind === "draft" ? "Writing…" : last.summary;
}

const STEP_ICONS = {
  ok: '<path d="M5 12.5l4.5 4.5L19 7.5"/>',
  fail: '<path d="M6.5 6.5l11 11M17.5 6.5l-11 11"/>',
  thought: '<path d="M5 7h14M5 12h14M5 17h8"/>',
};
// Steps of one agent shown at a time; older ones are counted in one line above them.
const LANE_TAIL = 5;

function stepIcon(kind) {
  return STEP_ICONS[kind]
    ? `<svg viewBox="0 0 24 24" aria-hidden="true">${STEP_ICONS[kind]}</svg>`
    : '<span class="step-dot" aria-hidden="true"></span>';
}

function lanesHtml(channelId, lanes) {
  // One agent working in its own chat needs no heading; a room names each of its agents.
  const solo = lanes.size === 1 && lanes.has(channelId);
  return [...lanes]
    .map(([actor, lane]) => {
      const agent = agentById(actor);
      const laneKey = `${channelId}\0${actor}`;
      const earlier = lane.lines.length - LANE_TAIL;
      const expanded = earlier > 0 && state.expandedLanes.has(laneKey);
      const visible = expanded ? lane.lines : lane.lines.slice(-LANE_TAIL);
      const lines = visible.map((line) => {
        const reason =
          line.state === "fail" && line.detail
            ? `<span class="step-reason">${escapeHtml(line.detail)}</span>`
            : "";
        return `<li class="step is-${line.state}">${stepIcon(line.state)}<span class="step-text">${escapeHtml(line.text)}${reason}</span>${
          line.ms >= 100 ? `<span class="step-time">${fmtSecs.format(line.ms / 1000)} s</span>` : ""
        }</li>`;
      });
      if (earlier > 0) {
        const actionWord = earlier === 1 ? "action" : "actions";
        const label = expanded
          ? `Hide ${fmtInt.format(earlier)} earlier ${actionWord}`
          : `Show ${fmtInt.format(earlier)} earlier ${actionWord}`;
        lines.unshift(
          `<li class="step is-more"><span></span><button type="button" class="step-more-btn" data-toggle-earlier="${escapeHtml(laneKey)}" aria-expanded="${expanded}">${label}</button></li>`
        );
      }
      if (lane.now) {
        lines.push(`<li class="step is-run">${stepIcon("run")}<span class="step-text">${escapeHtml(lane.now)}</span></li>`);
      }
      const head = solo
        ? ""
        : `<div class="lane-head">${avatarHtml(agent, "avatar-sm")}<span class="msg-sender" translate="no">${escapeHtml(agent ? agent.name : actor)}</span><span class="lane-state">${lane.answered ? "Answered" : "Working"}</span></div>`;
      if (!head && !lines.length) return "";
      return `<div class="live-lane${lane.answered ? " is-answered" : ""}">${head}<ol class="live-steps">${lines.join("")}</ol></div>`;
    })
    .join("");
}

// True once the open chat itself holds this answer (stored after the last request).
function answerIsStored(answer) {
  const name = agentById(answer.actor)?.name;
  const since = state.shown.slice(state.shown.map((m) => m.sender_kind).lastIndexOf("user") + 1);
  return since.some((m) => m.sender_name === name && m.text === answer.summary);
}

// An answer that is in while its turn still runs (a review or other agents may follow). The
// stored message with its receipt takes its place when it lands.
function liveAnswerHtml(answer) {
  const agent = agentById(answer.actor);
  const tone = agentTone(agent);
  const roleLabel = agentRoleLabel(agent);
  return `<div class="msg-row is-agent is-new" data-answer-seq="${escapeHtml(String(answer.seq))}">
       <div class="msg-main">
         <div class="msg-bubble msg-card">
           <div class="msg-head msg-card-head">
             ${avatarHtml(agent, "msg-avatar")}
             <span class="msg-sender" translate="no"${tone ? ` style="--tone:${tone}"` : ""}>${escapeHtml(agent ? agent.name : answer.actor)}</span>
             ${roleLabel ? `<span class="msg-role">${escapeHtml(roleLabel)}</span>` : ""}
             <span class="badge">Receipt follows</span>
           </div>
           <div class="msg-body">${renderText(answer.summary)}</div>
         </div>
       </div>
     </div>`;
}

// The text an agent is writing now, shown as it arrives.
function draftsHtml(lanes) {
  return [...lanes]
    .filter(([, lane]) => lane.draft)
    .map(([actor, lane]) => {
      const agent = agentById(actor);
      const tone = agentTone(agent);
      const roleLabel = agentRoleLabel(agent);
      return `<div class="msg-row is-agent is-draft" data-draft-actor="${escapeHtml(actor)}">
       <div class="msg-main">
         <div class="msg-bubble msg-card">
           <div class="msg-head msg-card-head">
             ${avatarHtml(agent, "msg-avatar")}
             <span class="msg-sender" translate="no"${tone ? ` style="--tone:${tone}"` : ""}>${escapeHtml(agent ? agent.name : actor)}</span>
             ${roleLabel ? `<span class="msg-role">${escapeHtml(roleLabel)}</span>` : ""}
             <span class="badge">Writing…</span>
           </div>
           <div class="msg-body">${renderText(lane.draft)}</div>
         </div>
       </div>
     </div>`;
    })
    .join("");
}

function pendingRowHtml(channelId, isNew = false) {
  const stopping = state.stopping.has(channelId);
  const { answers, lanes } = foldSteps(state.liveProgress.get(channelId));
  const trace = lanesHtml(channelId, lanes);
  const agent = agentById(channelId);
  return `<div class="pending-stack" data-pending="${escapeHtml(channelId)}">
     <div class="pending-stack" data-live-answers>${answers
       .filter((answer) => !answerIsStored(answer))
       .map(liveAnswerHtml)
       .join("")}</div>
     <div class="pending-stack" data-live-drafts aria-live="off">${draftsHtml(lanes)}</div>
     <div class="msg-row is-agent is-pending${isNew ? " is-new" : ""}">
       <div class="msg-main">
         <div class="msg-bubble msg-card">
           <div class="msg-head msg-card-head">
             ${avatarHtml(agent, "msg-avatar")}
             <span class="msg-sender" translate="no">${escapeHtml(agent ? agent.name : "Working")}</span>
             <span class="typing" aria-hidden="true"><i></i><i></i><i></i></span>
             <span class="muted-line" data-pending-text>${escapeHtml(pendingText(channelId))}</span>
             <span class="msg-head-end">
               <button type="button" class="link-btn" data-stop-turn ${stopping ? "disabled" : ""}>${stopping ? "Stopping…" : "Stop"}</button>
             </span>
           </div>
         </div>
         <div class="pending-stack" data-live-consents>${consentsHtml(channelId)}</div>
         <div class="live-trace" data-live-trace ${trace ? "" : "hidden"}>${trace}</div>
       </div>
     </div>
   </div>`;
}

// The destructive commands the turn in `channel` holds until a person answers. Only these
// buttons answer; nothing an agent says or writes does.
function consentsHtml(channelId) {
  return (state.liveConsents.get(channelId) ?? [])
    .map((card) => {
      const actorName = agentById(card.actor)?.name || card.actor;
      return `<div class="consent-card" data-consent="${card.id}">
      <div class="muted-line"><b>${escapeHtml(actorName)}</b> wants to run <code>${escapeHtml(card.command)}</code>. This can delete, replace, or stop something.</div>
      <div class="inline-actions">
        <button type="button" class="btn btn-danger btn-sm" data-consent-answer="allow">Allow once</button>
        <button type="button" class="btn-ghost btn-sm" data-consent-answer="decline">Decline</button>
      </div></div>`;
    })
    .join("");
}

// A step arrived for `channel`.
function showLiveStep(channel, step) {
  if (step.kind === "thought" && channel === state.activeChannel && !state.remote.has(channel)) {
    state.voiceSpeakFn?.(step.summary, { isThought: true });
  }
  // Voice speaks the first answer of a turn the moment it exists. A review, the activity log
  // and the reload of the chat still follow, but nobody has to wait for them to hear it.
  // Only the chat's own agent counts (in a team room: any of its agents), never a forked
  // worker or a reviewer ("id/advisor"), whose answer is not the reply.
  const replier = agentById(channel) ? step.actor === channel : Boolean(agentById(step.actor));
  if (step.kind === "answer" && replier && channel === state.activeChannel && !state.remote.has(channel) && !state.voiceSpoke.has(channel)) {
    state.voiceSpoke.add(channel);
    state.voiceSpeakFn?.(step.summary, { isThought: false });
  }
  if (document.getElementById("room-activity").open) renderActivity();
  if (document.getElementById("roam-dialog")?.open) renderRoamRoster();
  renderPending(channel);
}

// Brings the working row of `channel`, when it is on screen, up to date with the steps
// taken so far. Answers already shown stay in place, so each one slides in once.
function renderPending(channel) {
  const row = document.querySelector(`[data-pending="${CSS.escape(channel)}"]`);
  if (!row) return;
  const follow = chatAtEnd();
  const { answers, lanes } = foldSteps(state.liveProgress.get(channel));
  const box = row.querySelector("[data-live-answers]");
  const wanted = answers.filter((answer) => !answerIsStored(answer));
  for (const shown of [...box.children]) {
    if (!wanted.some((answer) => String(answer.seq) === shown.dataset.answerSeq)) shown.remove();
  }
  for (const answer of wanted) {
    if (!box.querySelector(`[data-answer-seq="${answer.seq}"]`)) box.insertAdjacentHTML("beforeend", liveAnswerHtml(answer));
  }
  row.querySelector("[data-live-drafts]").innerHTML = draftsHtml(lanes);
  row.querySelector("[data-live-consents]").innerHTML = consentsHtml(channel);
  const trace = row.querySelector("[data-live-trace]");
  trace.innerHTML = lanesHtml(channel, lanes);
  trace.hidden = !trace.innerHTML;
  row.querySelector("[data-pending-text]").textContent = pendingText(channel);
  if (follow) scrollChatToEnd();
}

// What the working row says: who is at work (the task first, in a room how many have
// answered), later how long it has been taking.
function pendingText(channelId) {
  const seconds = Math.round((Date.now() - (state.busySince.get(channelId) || Date.now())) / 1000);
  const lanes = [...foldSteps(state.liveProgress.get(channelId)).lanes];
  const atWork = lanes.filter(([, lane]) => !lane.answered).map(([actor]) => agentById(actor)?.name ?? actor);
  const started =
    lanes.length > 1 && atWork.length === 1
      ? `${atWork[0]} is working`
      : lanes.length > atWork.length && atWork.length
        ? `${fmtInt.format(lanes.length - atWork.length)} of ${fmtInt.format(lanes.length)} answered`
        : state.busy.get(channelId) || "Working";
  const what = state.stopping.has(channelId)
    ? "Stopping after the current step"
    : seconds < 15
      ? started
      : seconds < 45
        ? "Still working"
        : "Taking a while. Other chats stay usable";
  return seconds < 3 ? `${what}…` : `${what} · ${fmtInt.format(seconds)} s`;
}

// Asks the server to stop the turn of a chat. The waiting send request then answers with
// what was done before the stop. Plain Stop restores a queued message back into the input
// instead of sending it automatically; Send now passes `{ keepQueued: true }`.
async function stopTurn(channel, btnOrOpts = null) {
  const isBtn = btnOrOpts && typeof btnOrOpts.nodeType === "number";
  const btn = isBtn ? btnOrOpts : btnOrOpts?.btn ?? null;
  const keepQueued = isBtn ? false : Boolean(btnOrOpts?.keepQueued);
  const stopBtn =
    btn || document.querySelector(`[data-pending="${CSS.escape(channel)}"] [data-stop-turn]`);
  if (state.stopping.has(channel)) return true;
  if (!keepQueued && state.activeWorkflow?.channel === channel) {
    cancelWorkflow();
  }
  if (!keepQueued && state.queuedCommands.has(channel)) {
    const queued = state.queuedCommands.get(channel);
    state.queuedCommands.delete(channel);
    if (channel === state.activeChannel) {
      const input = document.getElementById("chat-input");
      if (input) {
        const current = input.value.trim();
        input.value = current ? `${queued.text}\n${current}` : queued.text;
        input.dispatchEvent(new Event("input"));
      }
    }
  }
  state.stopping.add(channel);
  if (stopBtn) {
    stopBtn.disabled = true;
    stopBtn.textContent = "Stopping…";
  }
  syncQueuedBar();
  try {
    await post(`/api/chats/${encodeURIComponent(channel)}/stop`, {});
    return true;
  } catch (err) {
    state.stopping.delete(channel);
    if (stopBtn) {
      stopBtn.disabled = false;
      stopBtn.textContent = "Stop";
    }
    syncQueuedBar();
    if (state.busy.has(channel)) {
      showToast(err.message, true);
    }
    return false;
  }
}

// Shows the person's message and a "working" row at once, then swaps in the stored chat.
// Each chat waits for its own reply; other chats stay usable meanwhile.
async function sendMessage(
  text,
  {
    plan = false,
    review = false,
    channel = state.activeChannel,
    voiceLang = state.voiceLangFn?.() ?? null,
  } = {}
) {
  // A chat that is already working takes the message as the next one; it is never dropped.
  if (state.busy.has(channel)) return enqueueChannelCommand(channel, { text, plan, review, voiceLang });
  const agent = agentById(channel);
  const container = document.getElementById("chat-messages");
  const who = agent ? agent.name : "The team";

  state.busy.set(channel, `${who} is ${plan ? "planning" : "working"}`);
  state.busySince.set(channel, Date.now());
  state.liveProgress.set(channel, []);
  state.voiceSpoke.delete(channel);
  syncSendButton();
  syncQueuedBar();
  state.voiceSyncFn?.();
  renderChannels();
  if (channel === state.activeChannel) {
    setFieldError("chat-error", "");
    container.querySelector(".empty-stage")?.remove();
    container.querySelector(".msg-actions")?.remove();
    if (text === APPROVE_TEXT) {
      container.querySelectorAll(".msg-head .badge-plan").forEach((badge) => {
        badge.className = `badge ${PLAN_STATUS.running[0]}`;
        badge.textContent = PLAN_STATUS.running[1];
      });
    }
    container.insertAdjacentHTML(
      "beforeend",
      `<div class="msg-row is-user is-new"><div class="msg-bubble"><div class="msg-body">${renderText(text)}</div></div></div>
     ${pendingRowHtml(channel, true)}`
    );
    scrollChatToEnd();
    document.getElementById("chat-live").textContent = `${who} is working`;
  }

  let replyTextToSpeak = "";
  try {
    const backend = resolvedBackend();
    const body = {
      message: text,
      simulate: backend === "simulate",
      backend,
      api_mode: state.apiEndpoint,
      mode: plan ? "plan" : isCoderAgent(agent) ? state.coderMode : "",
      review,
    };
    if (voiceLang && voiceLang !== "auto") {
      body.voice_lang = voiceLang;
    }
    const sent = await post(`/api/chats/${encodeURIComponent(channel)}/send`, body);
    const lastMsg = sent.messages[sent.messages.length - 1];
    const stopped = lastMsg?.mode === "stopped";
    if (!stopped && lastMsg?.sender_kind === "agent" && lastMsg.text) {
      replyTextToSpeak = lastMsg.text;
    }
    if (channel === state.activeChannel) {
      document.getElementById("chat-live").textContent = stopped ? `${who} stopped` : `${who} replied`;
    }
    if (plan && channel === state.activeChannel) document.getElementById("opt-plan").checked = false;
  } catch (err) {
    if (channel === state.activeChannel) setFieldError("chat-error", err.message);
    else showToast(`${who}: ${err.message}`, true);
    if (channel === state.activeChannel) {
      document.getElementById("chat-live").textContent = `No reply: ${err.message}`;
    }
  } finally {
    // The server ended the turn before it answered: the chat no longer works, whether or
    // not the stream has said so yet.
    if (state.app) state.app.working = (state.app.working || []).filter((id) => id !== channel);
    state.busy.delete(channel);
    state.busySince.delete(channel);
    state.liveProgress.delete(channel);
    state.stopping.delete(channel);
    syncSendButton();
    renderChannels();
    // A reply the live stream did not deliver (a desktop shortcut, a dropped stream) is read
    // out now, before the chat reloads. A queued message goes first instead.
    const spoke = state.voiceSpoke.delete(channel);
    if (!spoke && replyTextToSpeak && channel === state.activeChannel && !state.queuedCommands.has(channel)) {
      state.voiceSpeakFn?.(replyTextToSpeak, { isThought: false });
    }
    // The server stores the outcome either way (a failed turn leaves a "No reply" note).
    await loadChat(channel).catch((e) => {
      // The chat could not be read again: at least the working row must not stay behind.
      document.querySelector(`[data-pending="${CSS.escape(channel)}"]`)?.remove();
      showToast(e.message, true);
    });
    syncQueuedBar();
    state.voiceSyncFn?.();
    dispatchQueuedCommand(channel);
    scheduleStateRefresh();
  }
}

async function loadCanvas() {
  const mem = await api("/api/memory");
  if (!state.dirtyForms.has("memory")) {
    document.getElementById("soul-md").value = mem.soul_md || "";
    document.getElementById("mem-md").value = mem.memory_md || "";
    document.getElementById("user-md").value = mem.user_md || "";
    // Grow each box to fit its text, so no line is cut off; the user can still drag it taller.
    for (const id of ["soul-md", "mem-md", "user-md"]) {
      const box = document.getElementById(id);
      if (box.scrollHeight > box.clientHeight) box.style.height = `${box.scrollHeight + 2}px`;
    }
  }
  const episodes = mem.episodes || [];
  document.getElementById("episodes-list").innerHTML = episodes.length
    ? episodes
        .slice(-10)
        .reverse()
        .map(
          (e, i) =>
            `<div class="episode-item"><span><strong translate="no">${escapeHtml(e.topic)}:</strong> ${escapeHtml(e.fact)}</span>
             <button type="button" class="link-btn" data-forget-note="${i}" aria-label="Forget this note">Forget</button></div>`
        )
        .join("")
    : `<p class="muted-line">No agent notes yet.</p>`;
  const shown = episodes.slice(-10).reverse();
  document.querySelectorAll("[data-forget-note]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const note = shown[Number(btn.dataset.forgetNote)];
      try {
        await withBusyButton(btn, "Forgetting…", () =>
          post("/api/memory", { forget_topic: note.topic, forget_fact: note.fact })
        );
        await loadCanvas();
      } catch (err) {
        showToast(err.message, true);
      }
    });
  });
}

async function loadViz() {
  const viz = await api("/api/viz");
  state.viz = viz;

  const costEl = document.getElementById("viz-total-cost");
  const savedEl = document.getElementById("viz-total-saved");
  costEl.textContent = formatUsd(viz.total_cost_usd);
  costEl.title = formatUsd(viz.total_cost_usd, 6, "US$");
  savedEl.textContent = formatUsd(viz.total_saved_usd);
  savedEl.title = formatUsd(viz.total_saved_usd, 6, "US$");
  document.getElementById("viz-avg-cache").textContent = fmtPct.format(viz.avg_cache_hit_ratio);

  renderTopologySvg(viz);
  renderCacheChartSvg(viz);
  renderTierTable(viz.tier_summary || []);
}

function renderTopologySvg(viz) {
  const container = document.getElementById("viz-topology-svg");
  const pal = getThemePalette();
  const isDark = document.documentElement.dataset.theme === "dark";
  const isMax = Boolean(state.workspaceMaximized);
  const actors = viz.nodes.filter((n) => n.category === "orchestrator" || n.category === "actor");
  const tiers = viz.nodes.filter((n) => n.category === "tier");
  const sentinel = viz.nodes.filter((n) => n.category === "sentinel");
  const tools = viz.nodes.filter((n) => n.category === "tool");

  const colNodes = [
    { x: isMax ? 14 : 10, w: isMax ? 168 : 122, list: actors },
    { x: isMax ? 222 : 150, w: isMax ? 204 : 126, list: tiers },
    { x: isMax ? 466 : 294, w: isMax ? 184 : 138, list: sentinel },
    { x: isMax ? 690 : 450, w: isMax ? 156 : 122, list: tools },
  ];

  const maxRows = Math.max(actors.length, tiers.length, tools.length, 1);
  const height = Math.max(isMax ? 260 : 240, maxRows * 60 + 24);
  const width = isMax ? 860 : 582;
  const positions = new Map();

  colNodes.forEach(({ x, w, list }) => {
    const gap = height / (list.length + 1);
    list.forEach((node, idx) => {
      positions.set(node.id, { x, y: Math.round(gap * (idx + 1) - 22), w, h: 44, node });
    });
  });

  const pillFill = isDark ? "#18181d" : "#ffffff";
  const pillStroke = isDark ? "rgba(255,255,255,0.14)" : "#d4d4d8";
  const pillText = isDark ? "#e4e4ea" : "#27272a";

  const edgesSvg = (viz.edges || [])
    .map((e) => {
      const a = positions.get(e.from);
      const b = positions.get(e.to);
      if (!a || !b) return "";
      const x1 = a.x + a.w;
      const y1 = a.y + a.h / 2;
      const x2 = b.x;
      const y2 = b.y + b.h / 2;
      const mx = Math.round((x1 + x2) / 2);
      const my = Math.round((y1 + y2) / 2);
      const count = fmtInt.format(e.count);
      const pillW = Math.max(18, count.length * 6.5 + 10);
      return `
        <path d="M ${x1} ${y1} C ${mx} ${y1}, ${mx} ${y2}, ${x2} ${y2}" fill="none" stroke="${pal.edge}" stroke-width="1.5" />
        <rect x="${mx - pillW / 2}" y="${my - 8}" width="${pillW}" height="16" rx="8" fill="${pillFill}" stroke="${pillStroke}" stroke-width="1" />
        <text x="${mx}" y="${my + 3.5}" text-anchor="middle" font-size="10.5" font-weight="500" font-family="JetBrains Mono, monospace" fill="${pillText}">${count}</text>`;
    })
    .join("");

  const nodesSvg = Array.from(positions.values())
    .map(({ x, y, w, h, node }) => {
      const stroke = node.errors > 0 ? pal.danger : pal.node;
      const fill = node.hits > 0 ? pal.surface : pal.bg;
      const idle = node.category === "tool" && node.hits === 0 ? ` opacity="0.6"` : "";
      const label = node.category === "tier" ? modelShortLabel(node.label) : node.label;
      const fontSize = isMax ? 12 : 11.5;
      const charW = isMax ? 6.8 : 6.6;
      const maxChars = Math.floor((w - 16) / charW);
      const shown = label.length > maxChars ? `${label.slice(0, maxChars - 1)}…` : label;
      return `
        <g class="topo-node" tabindex="0" role="button"${idle} aria-label="${escapeHtml(`${label}: ${node.detail}`)}" data-node-id="${escapeHtml(node.id)}">
          <title>${escapeHtml(`${node.label}: ${node.detail}`)}</title>
          <rect x="${x}" y="${y}" width="${w}" height="${h}" rx="7" fill="${fill}" stroke="${stroke}" stroke-width="1.25" />
          <text x="${x + 9}" y="${y + 18}" font-size="${fontSize}" font-weight="600" fill="${pal.ink}">${escapeHtml(shown)}</text>
          <text x="${x + 9}" y="${y + 35}" font-size="10.5" font-family="JetBrains Mono, monospace" fill="${pal.muted}">${fmtInt.format(node.hits)} · ${formatUsd(node.cost_usd)}</text>
        </g>`;
    })
    .join("");

  container.innerHTML = `<svg viewBox="0 0 ${width} ${height}" role="group" aria-label="Who called what">${edgesSvg}${nodesSvg}</svg>`;

  const inspectNode = (nodeId) => {
    const found = viz.nodes.find((n) => n.id === nodeId);
    container.querySelectorAll(".topo-node").forEach((el) => el.classList.toggle("is-selected", el.dataset.nodeId === nodeId));
    if (found) {
      document.getElementById("viz-node-inspector").textContent = `${found.label}: ${found.detail}`;
    }
  };

  container.querySelectorAll(".topo-node").forEach((el) => {
    el.addEventListener("click", () => inspectNode(el.dataset.nodeId));
    el.addEventListener("keydown", (ev) => {
      if (ev.key === "Enter" || ev.key === " ") {
        ev.preventDefault();
        inspectNode(el.dataset.nodeId);
      }
    });
  });
}

function renderCacheChartSvg(viz) {
  const container = document.getElementById("viz-cache-svg");
  const pal = getThemePalette();
  const isDark = document.documentElement.dataset.theme === "dark";
  const series = (viz.cache_series || []).slice(-12);
  if (!series.length) {
    container.innerHTML = `<p class="muted-line">Send a message to see token use here.</p>`;
    return;
  }

  const width = 560;
  const height = 228;
  const padLeft = 52;
  const plotTop = 32;
  const padBottom = 28;
  const chartW = width - padLeft - 14;
  const chartH = height - padBottom - plotTop;
  const base = height - padBottom;
  const maxTokens = Math.max(...series.map((p) => p.input_tokens + p.output_tokens), 1000);
  const barW = Math.max(14, Math.min(32, Math.floor(chartW / series.length) - 6));

  const gridColor = isDark ? "rgba(255,255,255,0.06)" : "rgba(9,9,11,0.07)";
  const gridlines = [0.25, 0.5, 0.75, 1]
    .map((f) => {
      const y = Math.round(base - chartH * f);
      return `<line x1="${padLeft}" y1="${y}" x2="${width - 10}" y2="${y}" stroke="${gridColor}" stroke-dasharray="3 3" stroke-width="1" />`;
    })
    .join("");

  const bars = series
    .map((pt, idx) => {
      const x = padLeft + 8 + idx * (barW + 6);
      const uncached = Math.max(0, pt.input_tokens - pt.cached_tokens);
      const hCached = Math.round((pt.cached_tokens / maxTokens) * chartH);
      const hUncached = Math.round((uncached / maxTokens) * chartH);
      const hOut = Math.round((pt.output_tokens / maxTokens) * chartH);
      const yCached = base - hCached;
      const yUncached = yCached - hUncached;
      const yOut = yUncached - hOut;

      // The clip rounds the top of the stack; it runs past the axis so the bottom stays square.
      return `
        <clipPath id="bar-clip-${idx}"><rect x="${x}" y="${yOut}" width="${barW}" height="${base - yOut + 4}" rx="2.5" /></clipPath>
        <g clip-path="url(#bar-clip-${idx})">
          <rect x="${x}" y="${yCached}" width="${barW}" height="${hCached}" fill="${pal.cached}" />
          <rect x="${x}" y="${yUncached}" width="${barW}" height="${hUncached}" fill="${pal.uncached}" />
          <rect x="${x}" y="${yOut}" width="${barW}" height="${hOut}" fill="${pal.output}" />
        </g>
        <g>
          <text x="${x + barW / 2}" y="${height - 10}" text-anchor="middle" font-size="10.5" font-family="JetBrains Mono, monospace" fill="${pal.muted}">#${pt.seq}</text>
        </g>`;
    })
    .join("");

  // Legend: swatch, 4 px, label, then a 14 px gap; sits clearly above plotTop (14px+ margin).
  let legendX = padLeft;
  const legend = [
    ["Not cached", pal.uncached],
    ["Cached", pal.cached],
    ["Output", pal.output],
  ]
    .map(([label, color]) => {
      const x = legendX;
      legendX += 14 + label.length * 6.2 + 14;
      return `<rect x="${x}" y="4" width="10" height="10" rx="2" fill="${color}" /><text x="${x + 14}" y="13" font-size="11" fill="${pal.ink}">${label}</text>`;
    })
    .join("");

  container.innerHTML = `
    <svg viewBox="0 0 ${width} ${height}" role="img" aria-label="Tokens per model call: not cached, cached, output">
      ${gridlines}
      <line x1="${padLeft}" y1="${plotTop}" x2="${padLeft}" y2="${base}" stroke="${pal.border}" />
      <line x1="${padLeft}" y1="${base}" x2="${width - 10}" y2="${base}" stroke="${pal.border}" />
      <text x="${padLeft - 6}" y="${plotTop + 4}" text-anchor="end" font-size="10.5" font-family="JetBrains Mono, monospace" fill="${pal.muted}">${fmtInt.format(maxTokens)}</text>
      <text x="${padLeft - 6}" y="${base}" text-anchor="end" font-size="10.5" font-family="JetBrains Mono, monospace" fill="${pal.muted}">0</text>
      ${bars}
      ${legend}
    </svg>`;
}

function renderTierTable(rows) {
  const tbody = document.getElementById("viz-tier-tbody");
  tbody.innerHTML = rows
    .map((r) => {
      const at = String(r.model_id || "").indexOf(":");
      const owner = at > 0 ? r.model_id.slice(0, at) : "";
      const meta = owner ? providerMeta(owner) : null;
      const modelName = modelShortLabel(r.model_id);
      const provider = meta ? meta.label : "";
      return `
      <tr>
        <td class="model-cell" translate="no" title="${escapeHtml(r.model_id)}">
          <span class="model-name">${escapeHtml(modelName)}</span>${provider ? `<span class="model-provider">${escapeHtml(provider)}</span>` : ""}
        </td>
        <td class="num">${fmtInt.format(r.calls)}</td>
        <td class="num" title="${escapeHtml(formatUsd(r.cost_usd, 6, "US$"))}">${formatUsd(r.cost_usd)}</td>
        <td class="num ok-text" title="${escapeHtml(formatUsd(r.saved_usd, 6, "US$"))}">${formatUsd(r.saved_usd)}</td>
      </tr>`;
    })
    .join("");
}

async function loadActivity() {
  const [viz, ledger] = await Promise.all([api("/api/viz"), api("/api/ledger")]);
  state.viz = viz;
  const shown = (ledger.entries || []).length;
  const statusEl = document.getElementById("ledger-status-line");
  statusEl.textContent = ledger.verified
    ? `Log intact: ${fmtInt.format(ledger.total)} events, none altered.`
    : `Log check failed: ${ledger.message}`;
  statusEl.classList.toggle("danger-text", !ledger.verified);

  const lanes = viz.swimlanes || [];
  document.getElementById("viz-swimlanes").innerHTML = lanes.length
    ? lanes
        .map(
          (lane) => `
          <div class="swimlane-row">
            <div class="swimlane-actor" translate="no">${escapeHtml(lane.actor)}</div>
            <div class="swimlane-events">
              ${lane.events
                .map(
                  (ev) =>
                    `<span class="lane-step ${ev.status === "warn" ? "is-warn" : ev.status === "denied" ? "is-denied" : ""}" title="${escapeHtml(ev.summary)}" translate="no">#${ev.seq} ${escapeHtml(ev.kind)}</span>`
                )
                .join("")}
            </div>
          </div>`
        )
        .join("")
    : `<p class="muted-line">Nothing has happened yet. Send a message to see it here.</p>`;

  document.getElementById("audit-timeline").innerHTML =
    (ledger.entries || [])
      .slice(-8)
      .reverse()
      .map(
        (e) => `
      <li class="audit-item">
        <svg class="nav-icon" viewBox="0 0 24 24" aria-hidden="true"><rect x="4" y="11" width="16" height="10" rx="2"/><path d="M8 11V7a4 4 0 0 1 8 0v4"/></svg>
        <code class="audit-hash" translate="no" title="${escapeHtml(e.hash)}">#${escapeHtml(e.hash.slice(0, 6))}</code>
        <span class="audit-what" translate="no">${escapeHtml(e.kind)} · ${escapeHtml(e.actor)}</span>
        <time class="audit-time" datetime="${escapeHtml(e.timestamp)}">${fmtTime.format(new Date(e.timestamp))}</time>
      </li>`
      )
      .join("") || `<li class="muted-line">Nothing recorded yet.</li>`;

  document.getElementById("ledger-tbody").innerHTML =
    (ledger.entries || [])
      .slice()
      .reverse()
      .map(
        (e) => `
      <tr>
        <td>#${e.seq}</td>
        <td><code translate="no">${escapeHtml(e.actor)}</code></td>
        <td><code translate="no">${escapeHtml(e.kind)}</code></td>
        <td><code translate="no">${escapeHtml(e.hash.slice(0, 10))}</code></td>
      </tr>`
      )
      .join("") +
    (shown < ledger.total
      ? `<tr><td colspan="4" class="muted-line">Showing the newest ${fmtInt.format(shown)} of ${fmtInt.format(ledger.total)}.</td></tr>`
      : "");
}

async function loadSkillsTable() {
  const [skills, templates] = await Promise.all([api("/api/skills"), api("/api/skills/templates")]);
  const skBody = document.getElementById("skills-tbody");
  const renderScanCell = (scan) => {
    const verdict = scan?.verdict || "pass";
    const score = Number.isFinite(scan?.risk_score) ? scan.risk_score : 0;
    const findings = Array.isArray(scan?.findings) ? scan.findings : [];
    const cls = verdict === "block" ? "danger-text" : verdict === "warn" ? "warn-text" : "ok-text";
    const label = verdict.toUpperCase();
    const badge = `<span class="skill-scan-badge ${cls}" title="Risk score ${score}/100">${label} · ${score}</span>`;
    if (!findings.length) return badge;
    const items = findings
      .slice(0, 5)
      .map(
        (f) =>
          `<li><code>${escapeHtml(f.rule_id)}</code> (L${escapeHtml(String(f.line))}): ${escapeHtml(f.message)}</li>`
      )
      .join("");
    return `${badge}<details class="skill-scan-details"><summary>${findings.length} finding${findings.length === 1 ? "" : "s"}</summary><ul>${items}</ul></details>`;
  };
  const skillByName = new Map((skills || []).map((s) => [s.name, s]));
  const renderActionCell = (s) => {
    const delBtn = `<button type="button" class="btn btn-danger" data-del-skill="${escapeHtml(s.name)}" data-del-quarantined="${s.quarantined ? "1" : "0"}">${s.quarantined ? "Delete" : "Remove"}</button>`;
    if (!s.quarantined) {
      return `<div class="skill-action-row">${delBtn}</div>`;
    }
    const verdict = s.scan?.verdict || "pass";
    if (verdict === "block") {
      return `<div class="skill-action-row"><span class="danger-text skill-blocked-label" title="Blocked by security scan. Edit or delete this draft.">Blocked</span>${delBtn}</div>`;
    }
    const label = verdict === "warn" ? "Review &amp; start" : "Start using";
    return `<div class="skill-action-row"><button type="button" class="btn btn-secondary" data-promote="${escapeHtml(s.name)}">${label}</button>${delBtn}</div>`;
  };
  skBody.innerHTML = (skills || []).length
    ? skills
        .map(
          (s) => `
      <tr>
        <td><code translate="no">${escapeHtml(s.name)}</code></td>
        <td class="${s.quarantined ? "warn-text" : "ok-text"}">${s.quarantined ? "Draft" : "In use"}</td>
        <td>${renderScanCell(s.scan)}</td>
        <td>${escapeHtml(s.description)}</td>
        <td>${renderActionCell(s)}</td>
      </tr>`
        )
        .join("")
    : `<tr><td colspan="5" class="muted-line">No skills yet. Add a ready-made one below.</td></tr>`;

  skBody.querySelectorAll("[data-promote]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const skill = skillByName.get(btn.dataset.promote);
      const doPromote = async (acknowledgeWarn) => {
        try {
          await withBusyButton(btn, "Adding…", async () => {
            await post("/api/skills/promote", {
              name: btn.dataset.promote,
              acknowledge_warn: acknowledgeWarn,
            });
            await refreshState();
            await loadSkillsTable();
            showToast(acknowledgeWarn ? "Skill activated (warnings confirmed)" : "Skill is now in use");
          });
        } catch (e) {
          showToast(e.message, true);
        }
      };
      if (skill?.scan?.verdict === "warn") {
        const lines = (skill.scan.findings || [])
          .slice(0, 5)
          .map((f) => `• [${f.severity}] L${f.line} ${f.rule_id}: ${f.message}`)
          .join("\n");
        openConfirmDialog(
          `Security warnings on ${skill.name} (risk ${skill.scan.risk_score}/100)`,
          `Review these findings before activating this skill:\n\n${lines}\n\nActivate it anyway?`,
          "Confirm and activate",
          () => doPromote(true)
        );
        return;
      }
      await doPromote(false);
    });
  });

  skBody.querySelectorAll("[data-del-skill]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const name = btn.dataset.delSkill;
      const quarantined = btn.dataset.delQuarantined === "1";
      const doDelete = async () => {
        try {
          await withBusyButton(btn, "Removing…", async () => {
            await post("/api/skills/delete", { name, quarantined });
            await refreshState();
            await loadSkillsTable();
            showToast(quarantined ? `Deleted draft ${name}` : `Removed skill ${name}`);
          });
        } catch (e) {
          showToast(e.message, true);
        }
      };
      if (!quarantined) {
        openConfirmDialog(
          `Remove skill ${name}?`,
          `This removes skills/${name}/SKILL.md from this folder so agents can no longer load it.`,
          "Remove skill",
          doDelete
        );
        return;
      }
      await doDelete();
    });
  });

  const list = document.getElementById("templates-list");
  list.innerHTML = (templates || [])
    .map(
      (t) => `
      <div class="template-item">
        <div>
          <strong translate="no">${escapeHtml(t.slug)}</strong>
          <p class="muted-line">${escapeHtml(t.description)}</p>
        </div>
        ${
          t.installed
            ? `<span class="ok-text">Added</span>`
            : `<button type="button" class="btn btn-secondary" data-template="${escapeHtml(t.slug)}">Add</button>`
        }
      </div>`
    )
    .join("");
  list.querySelectorAll("[data-template]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      try {
        await withBusyButton(btn, "Adding…", async () => {
          await post("/api/skills/templates", { slug: btn.dataset.template });
          await refreshState();
          await loadSkillsTable();
          showToast(`Added skill ${btn.dataset.template}`);
        });
      } catch (e) {
        showToast(e.message, true);
      }
    });
  });
}

function openConfirmDialog(title, message, okLabel, onConfirm) {
  document.getElementById("confirm-title").textContent = title;
  document.getElementById("confirm-message").textContent = message;
  document.getElementById("confirm-ok-btn").textContent = okLabel;
  state.pendingConfirm = onConfirm;
  document.getElementById("confirm-dialog").showModal();
  document.getElementById("confirm-cancel-btn").focus();
}

function renderSecretsTable(secrets) {
  const tbody = document.getElementById("secrets-tbody");
  if (!secrets.length) {
    tbody.innerHTML = `<tr><td colspan="4" class="muted-line">No secrets yet.</td></tr>`;
    return;
  }
  tbody.innerHTML = secrets
    .map(
      (s) => `
      <tr>
        <td><code translate="no">{{SECRET:${escapeHtml(s.handle)}}}</code></td>
        <td>${escapeHtml((s.allowed_tools || []).join(", "))}</td>
        <td>${escapeHtml((s.allowed_targets || []).join(", "))}</td>
        <td><button type="button" class="btn btn-danger" data-del-secret="${escapeHtml(s.handle)}">Remove</button></td>
      </tr>`
    )
    .join("");

  tbody.querySelectorAll("[data-del-secret]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const handle = btn.dataset.delSecret;
      openConfirmDialog(
        "Remove this secret?",
        `Agents that use {{SECRET:${handle}}} will fail until you add it again.`,
        "Remove secret",
        async () => {
          renderAppState(await api(`/api/secrets/${encodeURIComponent(handle)}`, { method: "DELETE" }));
          showToast(`Removed secret ${handle}`);
        }
      );
    });
  });
}

// One dialog creates and edits agents. `agent` is null for a new one.
function openAgentDialog(agent = null, defaultParentId = null) {
  state.editingAgentId = agent ? agent.id : null;
  const form = document.getElementById("agent-form");
  form.reset();
  setFieldError("agent-error", "");
  document.getElementById("agent-dialog-title").textContent = agent
    ? `Edit ${agent.name}`
    : defaultParentId
      ? "New sub-agent"
      : "New agent";
  document.getElementById("agent-delete-btn").hidden = !agent;
  populateAgentTemplateSelect();

  const parentSel = document.getElementById("agent-parent-input");
  const candidates = agents().filter((a) => !agent || a.id !== agent.id);
  parentSel.innerHTML =
    `<option value="">None (top-level Team agent)</option>` +
    candidates
      .map(
        (a) =>
          `<option value="${escapeHtml(a.id)}">${escapeHtml(a.name)} (${escapeHtml(kindLabel(a))})</option>`
      )
      .join("");
  parentSel.value = agent ? agent.parent_id || "" : defaultParentId || "";

  // Auto keeps the role matching; any other choice pins that mascot.
  const pinned = agent ? pinnedAvatarRole(agent) : null;
  const avatarChoice = (value, face, label) => `
      <label class="icon-choice" title="${label}">
        <input type="radio" name="agent_icon" value="${value}" ${value === (pinned ? AVATAR_ROLES[pinned].file.slice(0, -5) : "") ? "checked" : ""} />
        ${face}
        <span class="sr-only">${label}</span>
      </label>`;
  document.getElementById("agent-icon-picker").innerHTML = [
    avatarChoice("", `<span class="avatar icon-choice-auto">Auto</span>`, "Auto: picked from the role"),
    ...Object.keys(AVATAR_ROLES)
      .filter(avatarEmbedded)
      .map((role) => {
        const meta = AVATAR_ROLES[role];
        const face = `<span class="avatar avatar-role has-img" data-role="${role}" style="--tone:${meta.color};--tone-bg:${meta.bg}"><img src="/assets/avatars/${meta.file}" alt="" decoding="async" /></span>`;
        return avatarChoice(meta.file.slice(0, -5), face, role[0].toUpperCase() + role.slice(1).replace("-", " "));
      }),
  ].join("");

  populateProviderSelect(document.getElementById("agent-provider-input"), "Folder's main model", false);
  if (agent) {
    document.getElementById("agent-name-input").value = agent.name;
    document.getElementById("agent-role-input").value = agent.role;
    document.getElementById("agent-focus-input").value = agent.system_focus;
    document.getElementById("agent-tier-input").value = agent.default_tier || "";
    document.getElementById("agent-provider-input").value = agent.provider || "";
    document.getElementById("agent-budget-input").value = agent.budget_usd;
    form.elements.agent_kind.value = agent.kind || "coworker";
    form.elements.agent_effort.value = agent.effort || "";
  }
  const initialSkills = agent && Array.isArray(agent.skills) ? agent.skills : null;
  const skillsMode = initialSkills === null ? "all" : initialSkills.length === 0 ? "none" : "selected";
  if (form.elements.agent_skills_mode) {
    form.elements.agent_skills_mode.value = skillsMode;
  }
  renderAgentSkillsPicker(initialSkills || []);
	// The model list is built from the provider, so the saved model is chosen after it exists.
	state.agentModelWanted = agent ? agent.model || "" : "";
  syncAgentModelFields();
	// Show what is known at once, then the live list.
	loadModels(true)
		.then(() => {
			state.agentModelWanted = agentModelValue();
			syncAgentModelFields();
		})
    .catch(() => {});
  document.getElementById("agent-dialog").showModal();
  document.getElementById("agent-name-input").focus();
}

const AGENT_MODEL_OTHER = "__other__";

// The model the dialog holds: a listed one, or the id typed under "Other model id".
function agentModelValue() {
	const sel = document.getElementById("agent-model-input");
	return sel.value === AGENT_MODEL_OTHER ? document.getElementById("agent-model-custom").value.trim() : sel.value;
}

// Provider, model and effort move together: the model list is the provider's own (with no
// provider, the folder's main provider), any other id can still be typed, and only the efforts
// that model takes can be picked.
function syncAgentModelFields() {
  const providerSel = document.getElementById("agent-provider-input");
	const modelSel = document.getElementById("agent-model-input");
	const custom = document.getElementById("agent-model-custom");
  const form = document.getElementById("agent-form");
  const providers = state.models ? state.models.providers : [];
  populateProviderSelect(providerSel, "Folder's main model", true);
  const provider = providerSel.value;
	const entry = providers.find((p) => p.id === (provider || state.models?.main?.provider));
	const models = entry ? entry.models : [];
	// Picking "Other model id…" keeps it open with the box empty.
	const keepOther = state.agentModelWanted == null && modelSel.value === AGENT_MODEL_OTHER;
	const wanted = state.agentModelWanted ?? agentModelValue();
	state.agentModelWanted = null;
	const automatic = !provider
		? "Folder's main model"
    : entry && entry.auto
      ? "Automatic: picked by task"
      : isCliProvider(provider)
        ? "The CLI's own default"
				: "Pick a model";
	const listed = models.some((m) => m.id === wanted);
	// Each option says whether it fits the work the role and instructions describe.
	const work = agentWork({
		name: document.getElementById("agent-name-input").value,
		role: document.getElementById("agent-role-input").value,
		system_focus: document.getElementById("agent-focus-input").value,
	});
	const fitted = (label, model) => {
		const fit = entry ? modelFit(work, entry.id, model) : "";
		return fit ? `${label}  ${fit}` : label;
	};
	modelSel.innerHTML =
		`<option value="">${escapeHtml(provider ? fitted(automatic, null) : automatic)}</option>` +
		models.map((m) => `<option value="${escapeHtml(m.id)}">${escapeHtml(fitted(m.label, m.id))}</option>`).join("") +
		`<option value="${AGENT_MODEL_OTHER}">Other model id…</option>`;
	modelSel.value = keepOther || (wanted && !listed) ? AGENT_MODEL_OTHER : wanted;
	if (wanted && !listed) custom.value = wanted;
	custom.hidden = modelSel.value !== AGENT_MODEL_OTHER;
	const row = entry && models.find((m) => m.id === agentModelValue());
	const levels = !entry ? ["low", "medium", "high", "extra"] : row ? row.efforts : entry.efforts;
	const efforts = [...form.elements.agent_effort];
	for (const radio of efforts) {
		radio.disabled = Boolean(radio.value) && !levels.includes(radio.value);
}
	if (efforts.find((r) => r.checked)?.disabled) efforts.find((r) => !r.value).checked = true;
	syncAgentPreview();
}

async function renderAgentSkillsPicker(selectedNames = []) {
  const listEl = document.getElementById("agent-skills-list");
  const form = document.getElementById("agent-form");
  if (!listEl || !form) return;
  const mode = form.elements.agent_skills_mode?.value || "all";
  listEl.hidden = mode !== "selected";
  const selectedSet = new Set(selectedNames);
  try {
    const skills = (await api("/api/skills")) || [];
    const active = skills.filter((s) => !s.quarantined);
    if (!active.length) {
      listEl.innerHTML = `<p class="muted-line">No active skills in this folder yet. Add or promote skills under Settings → Skills.</p>`;
    } else {
      listEl.innerHTML = active
        .map(
          (s) => `
          <label class="choice agent-skill-choice">
            <input type="checkbox" name="agent_skill_item" value="${escapeHtml(s.name)}" ${selectedSet.has(s.name) ? "checked" : ""} />
            <span><code translate="no">${escapeHtml(s.name)}</code> — ${escapeHtml(s.description)}</span>
          </label>`
        )
        .join("");
      listEl.querySelectorAll('input[name="agent_skill_item"]').forEach((cb) => {
        cb.addEventListener("change", () => syncAgentPreview());
      });
    }
  } catch {
    listEl.innerHTML = `<p class="muted-line">Could not load folder skills.</p>`;
  }
  syncAgentPreview();
}

// The fields Save sends, read from the dialog.
function agentPayload() {
	const form = document.getElementById("agent-form");
	const skillsMode = form.elements.agent_skills_mode?.value || "all";
	let skills = null;
	if (skillsMode === "none") {
		skills = [];
	} else if (skillsMode === "selected") {
		skills = [...document.querySelectorAll('#agent-skills-list input[name="agent_skill_item"]:checked')].map(
			(el) => el.value
		);
	}
	return {
        id: state.editingAgentId,
        name: document.getElementById("agent-name-input").value.trim(),
        role: document.getElementById("agent-role-input").value.trim(),
        system_focus: document.getElementById("agent-focus-input").value.trim(),
        default_tier: document.getElementById("agent-tier-input").value || null,
        provider: document.getElementById("agent-provider-input").value || null,
		model: agentModelValue() || null,
		effort: form.elements.agent_effort.value || null,
		budget_usd: parseFloat(document.getElementById("agent-budget-input").value),
        kind: form.elements.agent_kind.value,
        icon: form.elements.agent_icon.value,
        parent_id: document.getElementById("agent-parent-input").value || null,
        skills,
	};
}

function syncAgentPreview() {
	const p = agentPayload();
	const badge = document.getElementById("agent-kind-badge");
	badge.textContent =
		p.kind === "advisor"
			? "Advisor · Read-only"
			: p.kind === "coder"
				? "Coder · Read & Write"
				: p.kind === "saydo_claw"
					? "SaydoClaw · Supervised"
					: "Co-worker · Read & Write";
	badge.classList.toggle("is-advisor", p.kind === "advisor");
	const lines = Object.entries(p)
		.filter(([k]) => k !== "id")
		.map(([k, v]) => `${k} = ${v === null || v === "" || Number.isNaN(v) ? "(none)" : JSON.stringify(v)}`);
	document.getElementById("agent-preview").textContent = lines.join("\n");
}

async function saveAgent() {
  const required = [
    ["agent-name-input", "Give the agent a name."],
    ["agent-role-input", "Say in a few words what it does."],
    ["agent-focus-input", "Add a line of instructions."],
  ];
  for (const [id, msg] of required) {
    if (!document.getElementById(id).value.trim()) {
      setFieldError("agent-error", msg, id);
      return;
  }
  }
	const payload = agentPayload();
	if (!Number.isFinite(payload.budget_usd) || payload.budget_usd <= 0) {
    setFieldError("agent-error", "The spending limit must be above $0.", "agent-budget-input");
    return;
}
  setFieldError("agent-error", "");
  try {
    await withBusyButton(document.getElementById("agent-save-btn"), "Saving…", async () => {
			await post("/api/agents", payload);
      document.getElementById("agent-dialog").close();
      await refreshState();
      showToast(state.editingAgentId ? "Agent saved" : "Agent added to the team");
      });
  } catch (err) {
    setFieldError("agent-error", err.message, "agent-name-input");
    }
}

function openTeamDialog(team = null) {
  state.editingTeamId = team ? team.id : null;
  const form = document.getElementById("team-form");
  form.reset();
  setFieldError("team-error", "");
  document.getElementById("team-dialog-title").textContent = team ? `Edit ${team.name}` : "New team";
  document.getElementById("team-delete-btn").hidden = !team || teams().length <= 1;
  populateTeamTemplateSelect();

  const selected = new Set((team && team.member_ids) || []);
  document.getElementById("team-members-list").innerHTML = agents()
    .map(
      (a) => `
      <label class="choice">
        <input type="checkbox" name="team_member" value="${escapeHtml(a.id)}" ${selected.has(a.id) ? "checked" : ""} />
        <span><strong translate="no">${escapeHtml(a.name)}</strong> <span class="muted-line">${escapeHtml(kindLabel(a))}</span></span>
      </label>`
    )
    .join("");

  if (team) {
    document.getElementById("team-name-input").value = team.name;
    document.getElementById("team-desc-input").value = team.description || "";
  }
	const folders = new Set([...(state.app?.known_cells || []), ...teams().map(teamFolder).filter(Boolean)]);
	document.getElementById("team-folder-options").innerHTML = [...folders]
		.map((f) => `<option value="${escapeHtml(f)}"></option>`)
		.join("");
	document.getElementById("team-folder-input").value = team ? teamFolder(team) : "";
	document.getElementById("team-worktree-input").checked = Boolean(team && team.worktree);
	checkTeamFolder();
	// Rebuild options cleanly from server metadata so agent connection labels never leak.
	const providerSel = document.getElementById("team-provider-input");
	populateProviderSelect(providerSel, "Each agent's own model", false);
	providerSel.value = team?.choice?.provider || "";
	state.teamModelWanted = team?.choice?.model || "";
	syncTeamModelFields();
	loadModels(true)
		.then(() => {
			state.teamModelWanted = teamChoice().model || "";
			syncTeamModelFields();
		})
		.catch(() => {});
  document.getElementById("team-dialog").showModal();
  document.getElementById("team-name-input").focus();
}

// The team's model list follows its provider, like the agent dialog's; no provider is no override.
function syncTeamModelFields() {
	const provider = document.getElementById("team-provider-input").value;
	const modelSel = document.getElementById("team-model-input");
	const custom = document.getElementById("team-model-custom");
	const entry = (state.models?.providers || []).find((p) => p.id === provider);
	const models = entry ? entry.models : [];
	const keepOther = state.teamModelWanted == null && modelSel.value === AGENT_MODEL_OTHER;
	const wanted = state.teamModelWanted ?? teamChoice().model ?? "";
	state.teamModelWanted = null;
	const listed = models.some((m) => m.id === wanted);
	const automatic = !provider ? "Each agent's own" : isCliProvider(provider) ? "The CLI's own default" : "Provider's default";
	modelSel.innerHTML =
		`<option value="">${escapeHtml(automatic)}</option>` +
		models.map((m) => `<option value="${escapeHtml(m.id)}">${escapeHtml(m.label)}</option>`).join("") +
		`<option value="${AGENT_MODEL_OTHER}">Other model id…</option>`;
	modelSel.disabled = !provider;
	modelSel.value = keepOther || (wanted && !listed) ? AGENT_MODEL_OTHER : wanted;
	if (wanted && !listed) custom.value = wanted;
	custom.hidden = !provider || modelSel.value !== AGENT_MODEL_OTHER;
}

// The team's model override as the server stores it; {} keeps each member's own.
function teamChoice() {
	const provider = document.getElementById("team-provider-input").value;
	if (!provider) return {};
	const sel = document.getElementById("team-model-input");
	const model = sel.value === AGENT_MODEL_OTHER ? document.getElementById("team-model-custom").value.trim() : sel.value;
	return { provider, model: model || null };
}

// Folder picker: lists subfolders from the server, can create one, calls onPick(path).
const browser = { path: "", onPick: null };

async function showBrowseListing(data) {
	browser.path = data.path;
	document.getElementById("browse-path").textContent = data.path || "Drives";
	document.getElementById("browse-pick-btn").disabled = !data.path;
	setFieldError("browse-error", "");
	const rows = [];
	if (data.parent) rows.push({ label: "↑ Up", path: data.parent });
	for (const d of data.dirs) {
		rows.push({ label: d, path: data.path ? `${data.path.replace(/[\\/]$/, "")}${data.path.includes("\\") ? "\\" : "/"}${d}` : d });
	}
	const list = document.getElementById("browse-list");
	list.innerHTML = rows.length
		? rows.map((r, i) => `<li><button type="button" data-i="${i}" translate="no">${escapeHtml(r.label)}</button></li>`).join("")
		: `<li class="muted-line">No subfolders</li>`;
	list.querySelectorAll("button").forEach((b) => {
		b.addEventListener("click", () => browseTo(rows[Number(b.dataset.i)].path));
	});
}

async function browseTo(path) {
	try {
		await showBrowseListing(await api(`/api/dirs?${new URLSearchParams({ path })}`));
	} catch (err) {
		setFieldError("browse-error", err.message);
	}
}

async function openBrowser(start, onPick) {
	browser.onPick = onPick;
	document.getElementById("browse-new-input").value = "";
	document.getElementById("browse-dialog").showModal();
	try {
		await showBrowseListing(await api(`/api/dirs?${new URLSearchParams({ path: plainPath(start || "") })}`));
	} catch {
		await browseTo(""); // A typed path that does not exist: start in the open folder.
	}
}

// A path as people read it: Windows canonical paths come with a `\\?\` prefix.
function plainPath(path) {
	return (path || "").replace(/^\\\\\?\\/, "");
}

// The folder a team works in, as typed in the dialog; empty is the open folder.
function teamFolder(team) {
	return plainPath(team.folder);
}

// Tells whether other teams already work in the chosen folder, and offers an own worktree then.
async function checkTeamFolder() {
	const path = document.getElementById("team-folder-input").value.trim();
	const note = document.getElementById("team-folder-note");
	const choice = document.getElementById("team-worktree-choice");
	const box = document.getElementById("team-worktree-input");
	let info = { shared_with: [], git: false };
	try {
		const query = new URLSearchParams({ path, id: state.editingTeamId || "" });
		info = await api(`/api/teams/folder?${query}`);
	} catch (err) {
		note.textContent = err.message;
		note.hidden = false;
		choice.hidden = true;
		return;
	}
	const shared = info.shared_with.length > 0;
	note.hidden = !shared;
	note.textContent = !shared
		? ""
		: info.git
			? `${info.shared_with.join(", ")} already work${info.shared_with.length === 1 ? "s" : ""} in this repository.`
			: `${info.shared_with.join(", ")} already work${info.shared_with.length === 1 ? "s" : ""} here. This folder is not a git repository, so the teams share it.`;
	choice.hidden = !(info.git && (shared || box.checked));
	if (choice.hidden) box.checked = false;
}

async function saveTeam() {
  const name = document.getElementById("team-name-input").value.trim();
  if (!name) {
    setFieldError("team-error", "Give the team a name.", "team-name-input");
    return;
  }
  setFieldError("team-error", "");
  const memberIds = Array.from(document.querySelectorAll('input[name="team_member"]:checked')).map((el) => el.value);
  try {
    await withBusyButton(document.getElementById("team-save-btn"), "Saving…", async () => {
      const updated = await post("/api/teams", {
        id: state.editingTeamId,
        name,
        description: document.getElementById("team-desc-input").value.trim(),
        member_ids: memberIds,
		folder: document.getElementById("team-folder-input").value.trim(),
		own_worktree: document.getElementById("team-worktree-input").checked,
		choice: teamChoice(),
      });
      document.getElementById("team-dialog").close();
      await refreshState();
      if (!state.editingTeamId && updated.length) {
        selectChannel(updated[updated.length - 1].id);
      }
      showToast(state.editingTeamId ? "Team saved" : "Team created");
    });
  } catch (err) {
    setFieldError("team-error", err.message, "team-name-input");
  }
}

function buildCommandItems() {
  const items = [
    ...teams().map((t) => ({
      label: `Team: ${t.name}`,
      hint: "Team chat",
      run: () => selectChannel(t.id),
    })),
    ...agents().map((a) => ({
      label: `Chat with ${a.name}`,
      hint: kindLabel(a),
      run: () => selectChannel(a.id),
    })),
    { label: agents().some(isCoderAgent) ? "Open Coder" : "Add and open Coder", hint: "Ctrl+Alt+C", run: () => openOrCreateCoder() },
    { label: agents().some(isSaydoClawAgent) ? "Open SaydoClaw" : "Add and open SaydoClaw", hint: "Claw", run: () => openOrCreateSaydoClaw() },
    { label: "New team", hint: "Team", run: () => openTeamDialog() },
    { label: "New agent", hint: "Team", run: () => openAgentDialog() },
    { label: "Library: browse templates", hint: "Templates", run: () => openLibraryDialog("all") },
    { label: "Library: new template", hint: "Templates", run: () => openLibraryEditor(null, "agent") },
    { label: "Agents and sub-agents", hint: "Side panel", run: () => setWorkspaceDrawer(true, "agents") },
    { label: "Shared notes", hint: "Side panel", run: () => setWorkspaceDrawer(true, "canvas") },
    { label: "Activity map and costs", hint: "Side panel", run: () => setWorkspaceDrawer(true, "map") },
    { label: "Activity log", hint: "Side panel", run: () => setWorkspaceDrawer(true, "activity") },
    { label: "Folder: switch or create", hint: "Folder", run: () => openFolderDialog() },
    { label: "Choose a model", hint: "Ctrl+Shift+M", run: () => openModelMenu() },
    { label: "Next effort level", hint: "Ctrl+Shift+E", run: () => cycleEffort() },
    { label: "Settings: models and keys", hint: "Settings", run: () => openSettings("models") },
    { label: "Settings: spending limit and advisor", hint: "Settings", run: () => openSettings("behaviour") },
    { label: "Settings: desktop control", hint: "Settings", run: () => openSettings("desktop") },
    { label: "Settings: allowed commands", hint: "Settings", run: () => openSettings("safety") },
    { label: "Vault: secrets", hint: "Settings", run: () => openSettings("vault") },
    { label: "Settings: skills", hint: "Settings", run: () => openSettings("skills") },
    { label: "Settings: routines", hint: "Settings", run: () => openSettings("routines") },
    { label: "About Saydo (version & info)", hint: "About", run: () => openSettings("about") },
    {
      label: state.theme === "dark" ? "Switch to light mode" : "Switch to dark mode",
      hint: "Theme",
      run: () => applyTheme(state.theme === "dark" ? "light" : "dark"),
    },
  ];
  return items;
}

function openCommandPalette() {
  const input = document.getElementById("cmdk-input");
  input.value = "";
  state.cmdkIndex = 0;
  renderCommandPalette("");
  document.getElementById("cmdk-dialog").showModal();
  input.focus();
}

function renderCommandPalette(query) {
  const q = query.trim().toLowerCase();
  const all = buildCommandItems();
  state.cmdkItems = q ? all.filter((i) => i.label.toLowerCase().includes(q)) : all;
  if (state.cmdkIndex >= state.cmdkItems.length) {
    state.cmdkIndex = 0;
  }
  const list = document.getElementById("cmdk-list");
  // Focus stays in the filter box; this tells a screen reader which command is picked.
  const input = document.getElementById("cmdk-input");
  if (!state.cmdkItems.length) {
    input.removeAttribute("aria-activedescendant");
    list.innerHTML = `<p class="muted-line">Nothing matches.</p>`;
    return;
  }
  input.setAttribute("aria-activedescendant", `cmdk-opt-${state.cmdkIndex}`);
  list.innerHTML = state.cmdkItems
    .map(
      (item, idx) => `
      <button type="button" role="option" id="cmdk-opt-${idx}" aria-selected="${idx === state.cmdkIndex}" class="cmdk-item ${idx === state.cmdkIndex ? "is-selected" : ""}" data-cmdk-idx="${idx}">
        <span>${escapeHtml(item.label)}</span>
        <span class="cmdk-hint">${escapeHtml(item.hint)}</span>
      </button>`
    )
    .join("");

  list.querySelectorAll(".cmdk-item").forEach((btn) => {
    btn.addEventListener("click", () => {
      const target = state.cmdkItems[Number(btn.dataset.cmdkIdx)];
      document.getElementById("cmdk-dialog").close();
      if (target) target.run();
    });
  });
  list.querySelector(".is-selected")?.scrollIntoView({ block: "nearest" });
}

function wireTablistKeyboard(tablist) {
  const tabs = Array.from(tablist.querySelectorAll('[role="tab"]'));
  const vertical = tablist.getAttribute("aria-orientation") === "vertical";
  const [back, forward] = vertical ? ["ArrowUp", "ArrowDown"] : ["ArrowLeft", "ArrowRight"];
  tabs.forEach((tab, idx) => {
    tab.addEventListener("keydown", (ev) => {
      if (ev.key === forward || ev.key === back) {
        ev.preventDefault();
        const dir = ev.key === forward ? 1 : -1;
        const next = tabs[(idx + dir + tabs.length) % tabs.length];
        next.focus();
        next.click();
      }
    });
  });
}

// ponytail: plain `<pre>` ring buffer capped at 40 KB; switch to xterm.js only if full interactive TUIs are needed.
const TERM_MAX_CHARS = 40_000;
const ALLOWLIST_PRESETS = {
  rust: ["cargo check", "cargo test", "cargo fmt", "cargo clippy", "cargo build"],
  node: ["npm test", "npm run build", "npm run lint", "npx tsc --noEmit"],
  python: ["pytest", "python -m pytest", "ruff check"],
  git: ["git status", "git diff", "git log"],
};

function setChatTerminal(open) {
  const pane = document.getElementById("chat-terminal");
  const btn = document.getElementById("term-toggle-btn");
  if (!pane || !btn) return;
  pane.hidden = !open;
  btn.classList.toggle("is-active", open);
  btn.setAttribute("aria-expanded", String(open));
  if (open) {
    const out = document.getElementById("term-output");
    if (out) out.scrollTop = out.scrollHeight;
    document.getElementById("term-input")?.focus();
  } else {
    moveFocusOut(pane, "term-toggle-btn");
  }
}

function appendTerminalEvent(ev) {
  const el = document.getElementById("term-output");
  if (!el) return;
  const follow = el.scrollHeight - el.scrollTop - el.clientHeight < 24;
  const span = document.createElement("span");
  if (ev.stream === "start") {
    span.className = "term-line-cmd";
    const who = ev.source && ev.source !== "you" ? `[${ev.source}] ` : "";
    span.textContent = `${el.textContent ? "\n" : ""}${who}$ ${ev.command}\n`;
  } else if (ev.stream === "exit") {
    span.className = ev.exit_code === 0 ? "term-line-ok" : "term-line-err";
    const lead = el.textContent && !el.textContent.endsWith("\n") ? "\n" : "";
    span.textContent = `${lead}[exit ${ev.exit_code ?? -1}]\n`;
  } else {
    span.className = ev.stream === "stderr" ? "term-line-err" : "term-line-out";
    span.textContent = ev.chunk || "";
  }
  el.appendChild(span);
  while (el.textContent.length > TERM_MAX_CHARS && el.firstChild) {
    el.removeChild(el.firstChild);
  }
  if (follow) el.scrollTop = el.scrollHeight;
}

function readAllowlist() {
  return document
    .getElementById("cfg-allowlist")
    .value.split(/\r?\n/)
    .map((s) => s.trim())
    .filter(Boolean);
}

async function switchCell(path) {
  const data = await post("/api/cell/select", { path });
  // Another folder has its own settings and notes: unsaved edits belong to the old one.
  state.dirtyForms.clear();
  state.models = null;
  // So does everything kept per chat: the same chat id in the new folder is another chat.
  for (const perChat of [state.busy, state.busySince, state.liveProgress, state.expandedLanes, state.stopping, state.remote, state.queuedCommands, state.attachments]) {
    perChat.clear();
  }
  const termOut = document.getElementById("term-output");
  if (termOut) termOut.textContent = "";
  renderAttachments();
  renderAppState(data);
  // The stream follows one folder: start it again for this one.
  connectLive();
  await loadChat(state.activeChannel);
  await refreshActiveWorkspacePanel();
  setFieldError("cell-error", "");
  document.getElementById("folder-dialog").close();
  showToast(`Now working in ${shortenFolderName(data.active_cell)}`);
}

async function removeCell(path) {
  const prevActive = state.app?.active_cell;
  const data = await post("/api/cell/remove", { path });
  renderAppState(data);
  if (data.active_cell !== prevActive) {
    state.dirtyForms.clear();
    state.models = null;
    connectLive();
    await loadChat(state.activeChannel);
    await refreshActiveWorkspacePanel();
  }
  setFieldError("cell-error", "");
  showToast(`Removed ${shortenFolderName(path)} from saved folders`);
}

function wireEvents() {
  const on = (id, event, handler) => document.getElementById(id).addEventListener(event, handler);

  window.addEventListener("popstate", applyRouteFromUrl);
  window.addEventListener("beforeunload", (ev) => {
    if (state.dirtyForms.size > 0) {
      ev.preventDefault();
      ev.returnValue = "";
    }
  });

  on("theme-toggle-btn", "click", () => applyTheme(state.theme === "dark" ? "light" : "dark"));
  on("cmdk-open-btn", "click", openCommandPalette);
  on("cmdk-close-btn", "click", () => document.getElementById("cmdk-dialog").close());

  const cmdkInput = document.getElementById("cmdk-input");
  cmdkInput.addEventListener("input", () => {
    state.cmdkIndex = 0;
    renderCommandPalette(cmdkInput.value);
  });
  cmdkInput.addEventListener("keydown", (ev) => {
    const count = state.cmdkItems.length;
    if ((ev.key === "ArrowDown" || ev.key === "ArrowUp") && count) {
      ev.preventDefault();
      state.cmdkIndex = (state.cmdkIndex + (ev.key === "ArrowDown" ? 1 : count - 1)) % count;
      renderCommandPalette(cmdkInput.value);
    } else if (ev.key === "Enter") {
      ev.preventDefault();
      const target = state.cmdkItems[state.cmdkIndex];
      document.getElementById("cmdk-dialog").close();
      if (target) target.run();
    }
  });

  let lastEscAt = 0;
  document.addEventListener("keydown", (ev) => {
    if ((ev.ctrlKey || ev.metaKey) && ev.key.toLowerCase() === "k") {
      ev.preventDefault();
      openCommandPalette();
    } else if ((ev.ctrlKey || ev.metaKey) && ev.shiftKey && ev.key.toLowerCase() === "m") {
      ev.preventDefault();
      if (modelMenuOpen()) closeModelMenu();
      else if (!document.querySelector("dialog[open]")) openModelMenu();
    } else if ((ev.ctrlKey || ev.metaKey) && ev.altKey && ev.key.toLowerCase() === "c" && !document.querySelector("dialog[open]")) {
      ev.preventDefault();
      openOrCreateCoder();
    } else if ((ev.ctrlKey || ev.metaKey) && ev.shiftKey && ev.key.toLowerCase() === "e" && !document.querySelector("dialog[open]")) {
      ev.preventDefault();
      cycleEffort();
    } else if (ev.key === "Escape" && modelMenuOpen()) {
      // Closing the model menu is not a press toward the double-Esc stop.
      ev.preventDefault();
      closeModelMenu();
    } else if (ev.key === "Escape" && !ev.repeat) {
      setMobileSidebar(false);
      if (!document.querySelector("dialog[open]")) {
        if (state.voiceSpeaking) {
          state.voiceInterruptFn?.({ stopTts: true, stopAgent: false });
        }
        const now = Date.now();
        if (now - lastEscAt <= 600) {
          lastEscAt = 0;
          triggerComputerKill();
        } else {
          lastEscAt = now;
        }
      }
    }
  });

  on("mobile-menu-btn", "click", () => {
    if (isCompactViewport()) setMobileSidebar(true);
    else setDesktopSidebarCollapsed(false);
  });
  on("sidebar-close-btn", "click", () => {
    if (isCompactViewport()) setMobileSidebar(false);
    else setDesktopSidebarCollapsed(true);
  });
  on("drawer-backdrop", "click", () => setMobileSidebar(false));
  // A drawer left open while the window widens would keep the chat inert.
  matchMedia("(max-width: 960px)").addEventListener("change", () => {
    if (document.getElementById("sidebar").classList.contains("is-open")) setMobileSidebar(false);
  });

  const chatScroll = document.getElementById("main-content");
  chatScroll.addEventListener("scroll", syncJumpLatest, { passive: true });
  // New messages below the fold do not scroll the chat, so its growth is watched too.
  new ResizeObserver(syncJumpLatest).observe(document.getElementById("chat-messages"));
  on("jump-latest-btn", "click", () => {
    const smooth = !matchMedia("(prefers-reduced-motion: reduce)").matches;
    chatScroll.scrollTo({ top: chatScroll.scrollHeight, behavior: smooth ? "smooth" : "auto" });
  });
  // The toast sits just above the message box, whatever its height.
  const dock = document.querySelector(".composer-dock");
  new ResizeObserver(() => document.documentElement.style.setProperty("--dock-height", `${dock.offsetHeight}px`)).observe(dock);

  on("workspace-toggle-btn", "click", () => setWorkspaceDrawer(!state.workspaceOpen, state.activePanel));
  // Sidebar views and summary pills: each opens a view that already exists.
  const navActions = {
    "team-room": () => {
      selectChannel(defaultTeamId());
    },
    roam: () => {
      openRoamDialog();
    },
    plugins: () => {
      openLibraryDialog("plugin");
    },
    coder: () => {
      openOrCreateCoder();
    },
    plans: () => {
      const waiting = state.app?.plans_waiting || [];
      if (waiting.length) selectChannel(waiting[0]);
      else showToast("No plan is waiting for approval.");
    },
    library: () => openLibraryDialog("all"),
    audit: () => setWorkspaceDrawer(true, "activity"),
    mcp: () => openSettings("integrations"),
    routing: () => openSettings("models"),
    settings: () => openSettings("models"),
    vault: () => openSettings("vault"),
  };
  document.addEventListener("click", (ev) => {
    const btn = ev.target.closest("[data-nav]");
    if (!btn) return;
    setMobileSidebar(false);
    navActions[btn.dataset.nav]();
  });
  on("voice-row", "click", () => document.getElementById("voice-btn").click());
  syncVoiceHint();
  loadRoutines().catch(() => {});
  on("workspace-minimize-btn", "click", () => setWorkspaceDrawer(false));
  on("workspace-maximize-btn", "click", () => setWorkspaceMaximized(!state.workspaceMaximized));
  on("workspace-close-btn", "click", () => setWorkspaceDrawer(false));
  document.addEventListener("keydown", (ev) => {
    if (ev.key === "Escape" && state.workspaceMaximized && !document.querySelector("dialog[open]")) {
      setWorkspaceMaximized(false);
    }
  });
  on("open-agents-btn", "click", () => {
    setMobileSidebar(false);
    setWorkspaceDrawer(true, "agents");
  });
  on("open-library-btn", "click", () => {
    setMobileSidebar(false);
    openLibraryDialog("all");
  });
  on("open-plugins-btn", "click", () => {
    setMobileSidebar(false);
    openLibraryDialog("plugin");
  });
  on("panel-new-team-btn", "click", () => openTeamDialog());
  on("panel-new-agent-btn", "click", () => openAgentDialog());
  on("open-map-btn", "click", () => {
    setMobileSidebar(false);
    setWorkspaceDrawer(true, "map");
  });
  on("open-folder-settings-btn", "click", () => {
    setMobileSidebar(false);
    openFolderDialog();
  });
  on("folder-close-btn", "click", () => document.getElementById("folder-dialog").close());
  on("open-settings-btn", "click", () => {
    setMobileSidebar(false);
    openSettings("models");
  });
	for (const [id, tab] of [["open-routines-btn", "routines"], ["open-mcp-btn", "integrations"], ["open-safety-btn", "safety"], ["open-about-btn", "about"]]) {
		on(id, "click", () => {
			setMobileSidebar(false);
			openSettings(tab);
		});
	}
	on("about-copy-version-btn", "click", async () => {
		const about = state.app && state.app.about;
		if (!about) return;
		const text = `${about.name} ${about.version} (${about.os}/${about.arch})`;
		try {
			await navigator.clipboard.writeText(text);
			showToast(`Copied ${text}`);
		} catch {
			showToast("Could not copy version to clipboard", true);
		}
	});
	document.getElementById("stat-host").textContent = location.host;
	// Menu switcher: Chats | Tools | Cell. Arrow keys move between tabs.
	const sbTabs = [...document.querySelectorAll("[data-sb-panel]")];
	const showSbPanel = (tab) => {
		for (const t of sbTabs) {
			const active = t === tab;
			t.classList.toggle("is-active", active);
			t.setAttribute("aria-selected", String(active));
			t.tabIndex = active ? 0 : -1;
			document.getElementById(t.dataset.sbPanel).hidden = !active;
		}
	};
	sbTabs.forEach((tab, i) => {
		tab.addEventListener("click", () => showSbPanel(tab));
		tab.addEventListener("keydown", (e) => {
			const step = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
			if (!step) return;
			const next = sbTabs[(i + step + sbTabs.length) % sbTabs.length];
			showSbPanel(next);
			next.focus();
		});
	});
  on("setup-connect-btn", "click", () => openSettings("models"));
  on("settings-close-btn", "click", () => document.getElementById("settings-dialog").close());

  // The model menu: the chip opens it, typing filters, arrows move, Enter picks.
  on("composer-mode-btn", "click", () => (modelMenuOpen() ? closeModelMenu() : openModelMenu()));
  on("model-menu-manage", "click", () => openSettings("models"));
  const modelSearch = document.getElementById("model-search");
  modelSearch.addEventListener("input", () => {
    state.modelIndex = 0;
    renderModelMenu();
  });
  modelSearch.addEventListener("keydown", (ev) => {
    const count = state.modelRows.length;
    if ((ev.key === "ArrowDown" || ev.key === "ArrowUp") && count) {
      ev.preventDefault();
      state.modelIndex = (state.modelIndex + (ev.key === "ArrowDown" ? 1 : count - 1)) % count;
      renderModelMenu();
    } else if (ev.key === "Enter") {
      ev.preventDefault();
      const item = state.modelRows[state.modelIndex];
      if (item) chooseModel(item);
    } else if (ev.key === "Tab" && document.getElementById("model-effort").hidden) {
      closeModelMenu(false);
    }
  });
  document.getElementById("model-effort").addEventListener("click", (ev) => {
    const opt = ev.target.closest("[data-effort]");
    if (opt) pickEffort(opt.dataset.effort || null);
  });
  document.getElementById("model-list").addEventListener("click", (ev) => {
    const row = ev.target.closest("[data-model-idx]");
    const item = row && state.modelRows[Number(row.dataset.modelIdx)];
    if (item) chooseModel(item);
  });
  document.addEventListener("pointerdown", (ev) => {
    if (modelMenuOpen() && !ev.target.closest(".model-picker")) closeModelMenu(false);
  });

  // Settings > Models: each provider row opens its own small form.
  document.getElementById("provider-list").addEventListener("click", (ev) => {
    const open = ev.target.closest("[data-provider-open]");
    const cancel = ev.target.closest("[data-provider-cancel]");
    const remove = ev.target.closest("[data-provider-remove]");
    const test = ev.target.closest("[data-provider-test]");
		const signIn = ev.target.closest("[data-provider-sign-in]");
		if (signIn) {
			signInProvider(signIn.dataset.providerSignIn, signIn);
		} else if (test) {
      testProvider(test.dataset.providerTest, test);
    } else if (open) {
      const form = document.getElementById(`pform-${open.dataset.providerOpen}`);
      toggleProviderForm(open.dataset.providerOpen, form.hidden);
    } else if (cancel) {
      toggleProviderForm(cancel.dataset.providerCancel, false);
    } else if (remove) {
      disconnectProvider(remove.dataset.providerRemove);
    }
  });
  document.getElementById("provider-list").addEventListener("submit", (ev) => {
    const form = ev.target.closest("[data-provider-form]");
    if (!form) return;
    ev.preventDefault();
    connectProvider(form.dataset.providerForm, form);
  });

  // Settings > Integrations.
  on("mcp-add-btn", "click", () => (document.getElementById("mcp-form").hidden ? openMcpForm() : closeMcpForm()));
  on("mcp-cancel-btn", "click", closeMcpForm);
  on("mcp-search", "input", renderMcpCatalog);
  on("mcp-form", "change", syncMcpForm);
  on("mcp-form", "submit", (ev) => {
    ev.preventDefault();
    saveMcpServer(ev.currentTarget);
  });
  const runMcpTemplate = (btn) => {
    const settings = document.getElementById("settings-dialog");
    withBusyButton(btn, "Loading…", async () => {
      await applyLibraryTemplate(btn.dataset.mcpTemplate);
      if (settings && settings.open) settings.close();
    }).catch((e) => showToast(e.message, true));
  };
  const connectMcpActor = (btn) => {
    const preset = MCP_PRESETS.find((p) => p.id === btn.dataset.mcpPresetId);
    const ex = preset && (preset.examples || []).find((e) => e.id === btn.dataset.mcpActor);
    if (!ex || !ex.mcpUrl) return;
    openMcpForm(null, {
      id: ex.serverId,
      url: ex.mcpUrl,
      auth: preset.auth,
      tokenLabel: preset.tokenLabel,
      help: preset.help,
    });
  };
  on("mcp-catalog", "click", (ev) => {
    const actor = ev.target.closest("[data-mcp-actor]");
    if (actor) return connectMcpActor(actor);
    const tpl = ev.target.closest("[data-mcp-template]");
    if (tpl) return runMcpTemplate(tpl);
    const btn = ev.target.closest("[data-mcp-preset]");
    if (btn) addMcpPreset(btn);
  });
  on("mcp-server-list", "click", (ev) => {
    const actor = ev.target.closest("[data-mcp-actor]");
    if (actor) return connectMcpActor(actor);
    const tpl = ev.target.closest("[data-mcp-template]");
    if (tpl) return runMcpTemplate(tpl);
    const test = ev.target.closest("[data-mcp-test]");
    const edit = ev.target.closest("[data-mcp-edit]");
    const remove = ev.target.closest("[data-mcp-remove]");
    if (test) {
      withBusyButton(test, "Testing…", () => testMcpServer(test.dataset.mcpTest)).catch((e) => showToast(e.message, true));
    } else if (edit) {
      openMcpForm(mcpServers().find((s) => s.name === edit.dataset.mcpEdit));
    } else if (remove) {
      const name = remove.dataset.mcpRemove;
      openConfirmDialog(`Remove ${name}?`, "Agents can no longer use its tools, and its token is deleted.", "Remove server", async () => {
        delete mcpTests[name];
        renderAppState(await api(`/api/mcp/servers/${encodeURIComponent(name)}`, { method: "DELETE" }));
        showToast(`Removed ${name}`);
      });
    }
  });
  on("mcp-server-list", "submit", (ev) => {
    const form = ev.target.closest("[data-mcp-tools]");
    if (!form) return;
    ev.preventDefault();
    saveMcpReadOnly(form).catch((e) => showToast(e.message, true));
  });

  on("webhook-presets", "click", (ev) => {
    const presetBtn = ev.target.closest("[data-webhook-preset]");
    if (presetBtn) openWebhookForm(null, WEBHOOK_PRESETS[presetBtn.dataset.webhookPreset]);
  });
  on("webhook-add-btn", "click", () => openWebhookForm());
  on("wh-cancel-btn", "click", closeWebhookForm);
  on("webhook-form", "change", syncWebhookForm);
  on("webhook-form", "submit", (ev) => {
    ev.preventDefault();
    saveOutboundWebhook(ev.currentTarget);
  });
  on("webhook-list", "click", (ev) => {
    const test = ev.target.closest("[data-wh-test]");
    const edit = ev.target.closest("[data-wh-edit]");
    const remove = ev.target.closest("[data-wh-remove]");
    if (test) {
      withBusyButton(test, "Testing…", () => testOutboundWebhook(test.dataset.whTest)).catch((e) => showToast(e.message, true));
    } else if (edit) {
      openWebhookForm(outboundWebhooks().find((w) => w.name === edit.dataset.whEdit));
    } else if (remove) {
      const name = remove.dataset.whRemove;
      openConfirmDialog(`Remove webhook ${name}?`, "Agents can no longer send payloads to it, and its secret is deleted.", "Remove webhook", async () => {
        delete webhookTests[name];
        renderAppState(await api(`/api/integrations/webhooks/${encodeURIComponent(name)}`, { method: "DELETE" }));
        showToast(`Removed webhook ${name}`);
      });
    }
  });

  on("inhook-add-btn", "click", () => openInhookForm());
  on("inh-cancel-btn", "click", closeInhookForm);
  on("inhook-form", "submit", (ev) => {
    ev.preventDefault();
    saveInboundWebhook(ev.currentTarget);
  });
  on("inhook-list", "click", (ev) => {
    const copy = ev.target.closest("[data-inh-copy]");
    const edit = ev.target.closest("[data-inh-edit]");
    const remove = ev.target.closest("[data-inh-remove]");
    if (copy) {
      const fullUrl = `${window.location.origin}/api/webhooks/${encodeURIComponent(copy.dataset.inhCopy)}`;
      navigator.clipboard?.writeText(fullUrl).then(() => showToast("Webhook URL copied"), () => showToast(fullUrl));
    } else if (edit) {
      openInhookForm(inboundWebhooks().find((h) => h.id === edit.dataset.inhEdit));
    } else if (remove) {
      const id = remove.dataset.inhRemove;
      openConfirmDialog(`Remove inbound webhook ${id}?`, "External services can no longer trigger it, and its secret is deleted.", "Remove webhook", async () => {
        renderAppState(await api(`/api/integrations/inbound-webhooks/${encodeURIComponent(id)}`, { method: "DELETE" }));
        showToast(`Removed inbound webhook ${id}`);
      });
    }
  });

  document.querySelectorAll('[role="tablist"]').forEach(wireTablistKeyboard);
  document.querySelectorAll("[data-panel]").forEach((btn) => {
    btn.addEventListener("click", () => setWorkspaceDrawer(true, btn.dataset.panel));
  });
  document.querySelectorAll("[data-stab]").forEach((btn) => {
    btn.addEventListener("click", () => openSettings(btn.dataset.stab));
  });

  on("confirm-cancel-btn", "click", () => {
    state.pendingConfirm = null;
    document.getElementById("confirm-dialog").close();
  });
  on("confirm-ok-btn", "click", async () => {
    const fn = state.pendingConfirm;
    state.pendingConfirm = null;
    document.getElementById("confirm-dialog").close();
    if (fn) {
      try {
        await fn();
      } catch (err) {
        showToast(err.message, true);
      }
    }
  });

  // Teams & agents: create, edit, remove.
  on("new-team-btn", "click", () => {
    setMobileSidebar(false);
    openTeamDialog();
  });
  on("team-cancel-btn", "click", () => document.getElementById("team-dialog").close());
  on("team-template-select", "change", (e) => applyTeamTemplateToForm(e.target.value));
  on("team-browse-lib-btn", "click", () => {
    document.getElementById("team-dialog").close();
    openLibraryDialog("team");
  });
  on("team-save-template-btn", "click", saveCurrentTeamFormToLibrary);
	on("team-folder-input", "change", checkTeamFolder);
	on("team-provider-input", "change", () => {
		state.teamModelWanted = "";
		syncTeamModelFields();
	});
	on("team-model-input", "change", syncTeamModelFields);
	on("team-folder-browse-btn", "click", () => {
		const input = document.getElementById("team-folder-input");
		openBrowser(input.value.trim(), (path) => {
			input.value = path;
			checkTeamFolder();
		});
	});
	on("browse-close-btn", "click", () => document.getElementById("browse-dialog").close());
	on("browse-pick-btn", "click", async (e) => {
		if (!browser.path || !browser.onPick) return;
		try {
			await withBusyButton(e.currentTarget, "Opening…", () => browser.onPick(browser.path));
			document.getElementById("browse-dialog").close();
		} catch (err) {
			setFieldError("browse-error", err.message);
		}
	});
	on("browse-new-btn", "click", async () => {
		const input = document.getElementById("browse-new-input");
		const name = input.value.trim();
		if (!name) {
			setFieldError("browse-error", "Type a name for the new folder.", "browse-new-input");
			return;
		}
		try {
			await showBrowseListing(await post("/api/dirs", { path: browser.path, name }));
			input.value = "";
		} catch (err) {
			setFieldError("browse-error", err.message, "browse-new-input");
		}
	});
	on("browse-new-input", "keydown", (e) => {
		if (e.key === "Enter") {
			e.preventDefault();
			document.getElementById("browse-new-btn").click();
		}
	});
  on("team-form", "submit", (e) => {
    e.preventDefault();
    saveTeam();
  });
  on("team-delete-btn", "click", () => {
    const team = teamById(state.editingTeamId);
    if (!team) return;
    document.getElementById("team-dialog").close();
    openConfirmDialog(
      `Remove ${team.name}?`,
      "The team leaves the sidebar. Its chat history stays on disk.",
      "Remove team",
      async () => {
        await api(`/api/teams/${encodeURIComponent(team.id)}`, { method: "DELETE" });
        await refreshState();
        selectChannel(state.activeChannel, false);
        showToast(`Removed ${team.name}`);
      }
    );
  });
  on("new-agent-btn", "click", () => {
    setMobileSidebar(false);
    openAgentDialog();
  });
  on("bot-pill-btn", "click", () => {
    const agent = agentById(state.activeChannel);
    if (agent) return openAgentDialog(agent);
    const team = teamById(state.activeChannel);
    if (team) openTeamDialog(team);
  });
  on("agent-cancel-btn", "click", () => document.getElementById("agent-dialog").close());
  on("agent-template-select", "change", (e) => applyAgentTemplateToForm(e.target.value));
  on("agent-browse-lib-btn", "click", () => {
    document.getElementById("agent-dialog").close();
    openLibraryDialog("agent");
  });
  on("agent-save-template-btn", "click", saveCurrentAgentFormToLibrary);
	// A model belongs to its provider: switching provider starts from that provider's default.
	on("agent-provider-input", "change", () => {
		state.agentModelWanted = "";
		syncAgentModelFields();
	});
  on("agent-model-input", "change", syncAgentModelFields);
	// The fit hints follow what the agent is said to do.
	for (const id of ["agent-name-input", "agent-role-input", "agent-focus-input"]) on(id, "change", syncAgentModelFields);
	on("agent-skills-mode-group", "change", () => {
		const mode = document.getElementById("agent-form")?.elements.agent_skills_mode?.value || "all";
		const listEl = document.getElementById("agent-skills-list");
		if (listEl) listEl.hidden = mode !== "selected";
		syncAgentPreview();
	});
	on("agent-form", "input", syncAgentPreview);
	on("agent-form", "change", syncAgentPreview);
  on("agent-form", "submit", (e) => {
    e.preventDefault();
    saveAgent();
  });
  on("agent-delete-btn", "click", () => {
    const agent = agentById(state.editingAgentId);
    if (!agent) return;
    document.getElementById("agent-dialog").close();
    openConfirmDialog(
      `Remove ${agent.name}?`,
      "The agent leaves the team. Its chat history stays on disk.",
      "Remove agent",
      async () => {
        await api(`/api/agents/${encodeURIComponent(agent.id)}`, { method: "DELETE" });
        await refreshState();
        selectChannel(state.activeChannel, false);
        showToast(`Removed ${agent.name}`);
      }
    );
  });

  on("clear-chat-btn", "click", () => {
    openConfirmDialog(
      "Clear this chat?",
      "The messages are deleted and the agent forgets this conversation. The activity log keeps its record.",
      "Clear chat",
      async () => {
        await api(`/api/chats/${encodeURIComponent(state.activeChannel)}`, { method: "DELETE" });
        await loadChat(state.activeChannel);
      }
    );
  });

  // Mention chips are re-rendered with the team, so listen on the strip.
  on("crew-mentions", "click", (ev) => {
    const chip = ev.target.closest("[data-mention]");
    if (!chip) return;
    const input = document.getElementById("chat-input");
    const token = chip.dataset.mention;
    if (!input.value.split(/\s+/).includes(token)) {
      const spacer = input.value.length > 0 && !/\s$/.test(input.value) ? " " : "";
      input.value = `${input.value}${spacer}${token} `;
    }
    input.focus();
  });

  const chatInput = document.getElementById("chat-input");
  chatInput.addEventListener("input", (ev) => {
    chatInput.style.height = "auto";
    chatInput.style.height = `${Math.min(chatInput.scrollHeight, 160)}px`;
    if (chatInput.value.trim()) {
      setFieldError("chat-error", "");
    }
    syncSendButton();
    if (ev.isTrusted) {
      state.voiceManualEditFn?.(chatInput.value);
    }
  });
  chatInput.addEventListener("keydown", (ev) => {
    if ((ev.ctrlKey || ev.metaKey) && ev.key === "Enter" && !ev.shiftKey && !ev.isComposing) {
      if (state.busy.has(state.activeChannel)) {
        ev.preventDefault();
        sendNowFromComposer();
        return;
      }
    }
    if (ev.key === "Enter" && !ev.shiftKey && !ev.isComposing) {
      ev.preventDefault();
      document.getElementById("chat-form").requestSubmit();
    }
  });

  on("channel-filter", "input", renderChannels);

  const attachInput = document.getElementById("attach-input");
  on("attach-btn", "click", () => attachInput.click());

  on("computer-status-btn", "click", () => {
    const mode = state.app?.config?.computer_use || "off";
    if (mode === "control") {
      triggerComputerKill();
    } else {
      openSettings("desktop");
    }
  });

  const SpeechRec = window.SpeechRecognition || window.webkitSpeechRecognition;
  const voiceBtn = document.getElementById("voice-btn");
  const voiceLabel = document.getElementById("voice-btn-label");
  const voiceBar = document.getElementById("voice-bar");
  const voiceLiveText = document.getElementById("voice-live-text");
  // Announced to screen readers. The line above also shows what is being heard, which must
  // not be read back to the person who is saying it.
  const voiceStatus = document.getElementById("voice-status");
  const voiceLangSelect = document.getElementById("voice-lang-select");
  const voiceSelect = document.getElementById("voice-select");
  const voiceInterruptBtn = document.getElementById("voice-interrupt-btn");
  const voiceStopBtn = document.getElementById("voice-stop-btn");
  const optVoiceAuto = document.getElementById("opt-voice-auto");
  const optVoiceSpeak = document.getElementById("opt-voice-speak");
  const optCursorOrb = document.getElementById("opt-cursor-orb");
  const cfgCursorOrb = document.getElementById("cfg-cursor-orb");
  const cfgCursorOrbSize = document.getElementById("cfg-cursor-orb-size");
  const cfgCursorOrbSizeLabel = document.getElementById("cfg-cursor-orb-size-label");
  const optWakeWord = document.getElementById("opt-wake-word");
  const voiceWakeInput = document.getElementById("voice-wake-word");

  const WAKE_WINDOW_MS = 12_000;

  const VOICE_LANGUAGES = [
    ["auto", "Auto (Browser)"],
    ["en-US", "English (US)"],
    ["en-GB", "English (UK)"],
    ["ar-SA", "العربية"],
    ["ar-IQ", "العربية (العراق)"],
    ["ar-EG", "العربية (مصر)"],
    ["de-DE", "Deutsch"],
    ["fr-FR", "Français"],
    ["es-ES", "Español"],
    ["tr-TR", "Türkçe"],
    ["it-IT", "Italiano"],
    ["pt-BR", "Português"],
    ["nl-NL", "Nederlands"],
    ["ru-RU", "Русский"],
    ["zh-CN", "中文"],
    ["ja-JP", "日本語"],
    ["ko-KR", "한국어"],
    ["hi-IN", "हिन्दी"],
  ];

  const INTERRUPT_WORDS = new Set([
    "stop",
    "cancel",
    "wait",
    "hold on",
    "never mind",
    "nevermind",
    "quiet",
    "be quiet",
    "pause",
    "shut up",
    "توقف",
    "قف",
    "انتظر",
    "الغاء",
    "إلغاء",
    "اسكت",
    "بس",
    "stopp",
    "halt",
    "warte",
    "abbrechen",
    "ruhe",
    "arrête",
    "arrete",
    "attends",
    "annule",
    "silence",
    "para",
    "detente",
    "espera",
    "cancela",
    "silencio",
    "dur",
    "bekle",
    "iptal",
    "sus",
  ]);

  let voiceActive = false;
  let voiceSpeaking = false;
  let recognition = null;
  let baseText = "";
  let spokenBuffer = "";
  let interimBuffer = "";
  let silenceTimer = 0;
  let restartTimer = 0;
  let lastSpokenText = "";
  let lastSpokenNorm = "";
  let lastSpokenAt = 0;
  let lastDispatchedNorm = "";
  let lastDispatchedAt = 0;
  let voiceCooldownUntil = 0;
	let currentUtter = null;
	let lastSpeechEndAt = 0;
  let overlayTimer = 0;
  let lastOverlayMode = "idle";
  let lastOverlayListening = false;
  let lastOverlayActive = false;
  let wakeAwakeUntil = 0;
  let wakeSleepTimer = 0;

  const ORB_SIZE_NAMES = { 1: "Small", 2: "Medium", 3: "Large" };
  const clampOrbSize = (val) => {
    const n = Number(val);
    return n === 1 || n === 3 ? n : 2;
  };
  const readOrbSize = () => clampOrbSize(cfgCursorOrbSize ? cfgCursorOrbSize.value : localStorage.getItem("saydo_cursor_orb_size"));
  const syncOrbControls = (enabled, size) => {
    if (optCursorOrb) optCursorOrb.checked = enabled;
    if (cfgCursorOrb) cfgCursorOrb.checked = enabled;
    if (cfgCursorOrbSize) {
      cfgCursorOrbSize.value = String(size);
      cfgCursorOrbSize.disabled = !enabled;
      cfgCursorOrbSize.setAttribute("aria-valuetext", ORB_SIZE_NAMES[size]);
    }
    if (cfgCursorOrbSizeLabel) cfgCursorOrbSizeLabel.textContent = ORB_SIZE_NAMES[size];
  };
  syncOrbControls(
    localStorage.getItem("saydo_cursor_orb") !== "0",
    clampOrbSize(localStorage.getItem("saydo_cursor_orb_size"))
  );

  if (optWakeWord && voiceWakeInput) {
    optWakeWord.checked = localStorage.getItem("saydo_wake_enabled") === "1";
    const savedWord = localStorage.getItem("saydo_wake_word");
    if (savedWord) voiceWakeInput.value = savedWord;
    voiceWakeInput.hidden = !optWakeWord.checked;
  }

  const wakeEnabled = () => Boolean(optWakeWord?.checked);
  const wakeWordText = () => (voiceWakeInput?.value || "saydo").trim() || "saydo";
  const isAwakeNow = () => !wakeEnabled() || Date.now() < wakeAwakeUntil;
  const idleStatusLine = () =>
    isAwakeNow() ? "Listening continuously… speak anytime" : `Say "${wakeWordText()}" to wake…`;

  // A short tone when the name wakes voice mode, so the person knows when to speak.
  const wakeChime = () => {
    try {
      const ctx = new (window.AudioContext || window.webkitAudioContext)();
      const osc = ctx.createOscillator();
      const gain = ctx.createGain();
      osc.frequency.value = 880;
      gain.gain.value = 0.08;
      osc.connect(gain).connect(ctx.destination);
      osc.start();
      osc.stop(ctx.currentTime + 0.12);
      osc.onended = () => ctx.close();
    } catch {
      // No audio output; the status line still changes.
    }
  };

  const armWakeWindow = () => {
    if (wakeEnabled() && Date.now() >= wakeAwakeUntil) wakeChime();
    wakeAwakeUntil = Date.now() + WAKE_WINDOW_MS;
    clearTimeout(wakeSleepTimer);
    if (wakeEnabled()) {
      wakeSleepTimer = setTimeout(() => {
        if (voiceActive && wakeEnabled() && !state.busy.has(state.activeChannel) && !voiceSpeaking && Date.now() >= wakeAwakeUntil) {
          syncVoiceBarState(idleStatusLine());
        }
      }, WAKE_WINDOW_MS + 60);
    }
  };

  const extractWakeCommand = (rawText) => {
    const trimmed = String(rawText || "").trim();
    if (!trimmed) return { awake: isAwakeNow(), command: "" };
    if (!wakeEnabled() || Date.now() < wakeAwakeUntil) {
      return { awake: true, command: trimmed };
    }
    // The recognizer writes the name as words it knows: "say do", "say to", "Saito", "Seido".
    // So a run of one to three recognized words, joined, counts when it is the wake word, a
    // known mishearing of "saydo", or one letter away from either.
    const baseWord = normalizeTokens(wakeWordText()).replace(/\s+/g, "") || "saydo";
    const greetings = new Set(["hey", "ok", "hi", "hallo", "hello", "يا"]);
    const heardAs = new Set(["saydo", "sayto", "saito", "seido", "saido", "zaido", "saydoe", "saydough", "saythough", "sayedo", "سايدو", "سيدو"]);
    const soundsLikeWake = (joined) =>
      joined === baseWord ||
      heardAs.has(joined) ||
      (joined.length >= 4 && (editDistance(joined, baseWord) <= 1 || editDistance(joined, "saydo") <= 1));
    const norm = normalizeTokens(trimmed);
    const wordsRaw = trimmed.split(/\s+/);
    const wordsNorm = norm.split(" ").filter(Boolean);
    for (let i = 0; i < wordsNorm.length; i++) {
      for (let len = 1; len <= 3 && i + len <= wordsNorm.length; len++) {
        if (!soundsLikeWake(wordsNorm.slice(i, i + len).join(""))) continue;
        armWakeWindow();
        // "Saydo... saydo?" or "hey saydo, saydo": repeats of the name and greetings after it
        // are the person getting the system's attention, not the request.
        let cut = i + len;
        while (cut < wordsNorm.length) {
          if (greetings.has(wordsNorm[cut])) {
            cut += 1;
            continue;
          }
          const again = [1, 2, 3].find((l) => cut + l <= wordsNorm.length && soundsLikeWake(wordsNorm.slice(cut, cut + l).join("")));
          if (!again) break;
          cut += again;
        }
        const cutIdx = Math.min(wordsRaw.length, cut);
        const remainder = wordsRaw
          .slice(cutIdx)
          .join(" ")
          .replace(/^[,.:;!?،؛\s-]+/, "")
          .trim();
        return { awake: true, command: remainder };
      }
    }
    return { awake: false, command: "" };
  };

  const cursorOrbEnabled = () => (cfgCursorOrb ? cfgCursorOrb.checked : optCursorOrb ? optCursorOrb.checked : true);

  const sendOverlayPayload = (payload) => {
    post("/api/cursor/state", payload).catch(() => {});
  };

  const pushCursorOverlay = ({
    active = false,
    mode = "idle",
    listening = false,
    immediate = false,
  } = {}) => {
    clearTimeout(overlayTimer);
    if (!cursorOrbEnabled() && active) {
      if (lastOverlayActive) {
        lastOverlayActive = false;
        lastOverlayMode = "idle";
        lastOverlayListening = false;
        sendOverlayPayload({ active: false, mode: "idle", listening: false });
      }
      return;
    }
    const cleanMode = active ? mode || (listening ? "listening" : "working") : "idle";
    const stateChanged =
      active !== lastOverlayActive || cleanMode !== lastOverlayMode || listening !== lastOverlayListening;
    lastOverlayActive = active;
    lastOverlayMode = cleanMode;
    lastOverlayListening = Boolean(listening);
    const payload = {
      active: Boolean(active),
      mode: cleanMode,
      listening: Boolean(listening),
      size: readOrbSize(),
    };
    if (immediate || !active || stateChanged) {
      sendOverlayPayload(payload);
    } else {
      overlayTimer = setTimeout(() => sendOverlayPayload(payload), 120);
    }
  };

  const onCursorOrbToggle = (enabled) => {
    localStorage.setItem("saydo_cursor_orb", enabled ? "1" : "0");
    syncOrbControls(enabled, readOrbSize());
    if (!enabled) {
      pushCursorOverlay({ active: false, mode: "idle", listening: false, immediate: true });
    } else if (voiceActive || state.busy.has(state.activeChannel)) {
      const working = state.busy.has(state.activeChannel);
      const awake = isAwakeNow();
      pushCursorOverlay({
        active: true,
        mode: voiceSpeaking ? "speaking" : working ? "working" : awake ? "listening" : "armed",
        listening: voiceActive && awake && !voiceSpeaking && !working,
        immediate: true,
      });
    }
  };

  if (optCursorOrb) {
    optCursorOrb.addEventListener("change", () => onCursorOrbToggle(optCursorOrb.checked));
  }
  if (cfgCursorOrb) {
    cfgCursorOrb.addEventListener("change", () => onCursorOrbToggle(cfgCursorOrb.checked));
  }
  if (cfgCursorOrbSize) {
    cfgCursorOrbSize.addEventListener("input", () => {
      const size = readOrbSize();
      localStorage.setItem("saydo_cursor_orb_size", String(size));
      syncOrbControls(cursorOrbEnabled(), size);
      sendOverlayPayload({ active: false, size });
    });
  }

  if (optWakeWord && voiceWakeInput) {
    optWakeWord.addEventListener("change", () => {
      localStorage.setItem("saydo_wake_enabled", optWakeWord.checked ? "1" : "0");
      voiceWakeInput.hidden = !optWakeWord.checked;
      syncVoiceHint();
      wakeAwakeUntil = 0;
      clearTimeout(wakeSleepTimer);
      if (voiceActive) {
        syncVoiceBarState(idleStatusLine());
      }
    });
    voiceWakeInput.addEventListener("input", () => {
      const clean = voiceWakeInput.value.trim().toLowerCase() || "saydo";
      localStorage.setItem("saydo_wake_word", clean);
      syncVoiceHint();
      if (voiceActive && !isAwakeNow()) {
        syncVoiceBarState(idleStatusLine());
      }
    });
  }

  window.addEventListener("beforeunload", () => {
    if (lastOverlayActive && navigator.sendBeacon) {
      navigator.sendBeacon(
        "/api/cursor/state",
        new Blob([JSON.stringify({ active: false, mode: "idle", listening: false })], {
          type: "application/json",
        })
      );
    }
  });

  // Levenshtein distance; the strings here are one short word each.
  const editDistance = (a, b) => {
    let prev = Array.from({ length: b.length + 1 }, (_, j) => j);
    for (let i = 1; i <= a.length; i++) {
      const cur = [i];
      for (let j = 1; j <= b.length; j++) {
        cur[j] = Math.min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + (a[i - 1] === b[j - 1] ? 0 : 1));
      }
      prev = cur;
    }
    return prev[b.length];
  };

  const normalizeTokens = (txt) =>
    String(txt || "")
      .toLowerCase()
      .replace(/[^\p{L}\p{N}\s]+/gu, " ")
      .replace(/\s+/g, " ")
      .trim();

  const selectedVoiceLang = () => voiceLangSelect?.value || localStorage.getItem("saydo_voice_lang") || "auto";

  const getRecognitionLang = () => {
    const picked = selectedVoiceLang();
    return picked === "auto" ? navigator.language || "en-US" : picked;
  };

  const activeVoiceLangForRequest = () => {
    const picked = selectedVoiceLang();
    return picked !== "auto" ? picked : null;
  };

  const voiceLangDisplayLabel = (code) => {
    const match = VOICE_LANGUAGES.find(([tag]) => tag === code);
    return match ? match[1] : code;
  };

  const detectScriptBaseLang = (text) => {
    if (/[\u0600-\u06FF]/.test(text)) return "ar";
    if (/[\u0400-\u04FF]/.test(text)) return "ru";
    if (/[\u3040-\u30FF]/.test(text)) return "ja";
    if (/[\uAC00-\uD7AF]/.test(text)) return "ko";
    if (/[\u4E00-\u9FFF]/.test(text)) return "zh";
    if (/[\u0900-\u097F]/.test(text)) return "hi";
    return null;
  };

  const populateLangList = () => {
    if (!voiceLangSelect) return;
    const saved = localStorage.getItem("saydo_voice_lang") || "auto";
    voiceLangSelect.innerHTML = VOICE_LANGUAGES.map(
      ([code, label]) => `<option value="${escapeHtml(code)}">${escapeHtml(label)}</option>`
    ).join("");
    voiceLangSelect.value = VOICE_LANGUAGES.some(([code]) => code === saved) ? saved : "auto";
  };

  const isEchoOfAgent = (candidate) => {
		// The recogniser finalises the reply's tail after it ends, so the window runs from the end.
		const spokeAt = Math.max(lastSpokenAt, lastSpeechEndAt);
		if (!lastSpokenNorm || (!voiceSpeaking && Date.now() - spokeAt > 15_000)) return false;
    const cand = normalizeTokens(candidate);
    if (!cand || cand.length < 3) return false;
    if (lastSpokenNorm.includes(cand) || cand.includes(lastSpokenNorm)) return true;
    const a = new Set(cand.split(" ").filter((w) => w.length >= 2));
    const b = new Set(lastSpokenNorm.split(" ").filter((w) => w.length >= 2));
    if (!a.size || !b.size) return false;
    let shared = 0;
    for (const w of a) if (b.has(w)) shared += 1;
    return shared / Math.min(a.size, b.size) >= 0.55;
  };

  const isInterruptPhrase = (candidate) => {
    const clean = normalizeTokens(candidate);
    return Boolean(clean && INTERRUPT_WORDS.has(clean));
  };

  const stripLeadingInterrupt = (candidate) => {
    const trimmed = String(candidate || "").trim();
    if (!trimmed) return { preempt: false, remainder: "" };
    const norm = normalizeTokens(trimmed);
    for (const trigger of INTERRUPT_WORDS) {
      if (norm === trigger) return { preempt: true, remainder: "" };
      if (norm.startsWith(`${trigger} `)) {
        const triggerWords = trigger.split(" ").length;
        const rawWords = trimmed.split(/\s+/);
        if (rawWords.length > triggerWords) {
          const remainder = rawWords.slice(triggerWords).join(" ").replace(/^[,.:;!?،؛\s-]+/, "").trim();
          if (remainder) return { preempt: true, remainder };
        }
      }
    }
    return { preempt: false, remainder: trimmed };
  };

  const rankVoice = (v, targetLocale = getRecognitionLang()) => {
    const name = `${v.name || ""} ${v.voiceURI || ""}`;
    let score = 0;
    if (/Online \(Natural\)/i.test(name)) score += 120;
    else if (/\b(Neural|Natural|Enhanced)\b/i.test(name)) score += 80;
    else if (/Google\s+/i.test(name)) score += 65;
    else if (/\b(Samantha|Ava|Andrew|Aria|Emma|Jenny|Brian|Guy|Steffan|Sonia|Hamed|Zariyah|Salma|Shakir|Katja|Conrad|Amala|Denise|Henri|Elvira|Emel|Ahmet)\b/i.test(name)) {
      score += 55;
    }
    if (/^(Microsoft )?(David|Zira|Mark|Hazel)\b/i.test(v.name || "") || /eSpeak/i.test(name)) score -= 50;
    const normTarget = String(targetLocale || "en-US").toLowerCase();
    const targetBase = normTarget.split("-")[0];
    const vLang = (v.lang || "").toLowerCase();
    const vBase = vLang.split("-")[0];
    if (vLang === normTarget) score += 100;
    else if (vBase === targetBase) score += 70;
    else if (vBase === "en") score += 5;
    return score;
  };

  const shortVoiceLabel = (v) =>
    (v.name || v.voiceURI || "Voice")
      .replace(/^Microsoft\s+/i, "")
      .replace(/\s+Online\s+\(Natural\)\s+-\s+.*/i, " (Natural)")
      .replace(/\s+-\s+(English|Arabic|German|French|Spanish|Turkish).*$/i, "")
      .trim()
      .slice(0, 26);

  const populateVoiceList = () => {
    if (!voiceSelect || !window.speechSynthesis) return;
    const targetLocale = getRecognitionLang();
    const targetBase = targetLocale.split("-")[0].toLowerCase();
    const allVoices = window.speechSynthesis.getVoices().slice();
    if (!allVoices.length) {
      voiceSelect.innerHTML = `<option value="">Auto voice</option>`;
      return;
    }
    const langMatches = allVoices.filter((v) =>
      (v.lang || "").toLowerCase().startsWith(`${targetBase}-`) || (v.lang || "").toLowerCase() === targetBase
    );
    const pool = (langMatches.length ? langMatches : allVoices).sort(
      (a, b) => rankVoice(b, targetLocale) - rankVoice(a, targetLocale)
    );
    const storageKey = `saydo_tts_voice_${targetBase}`;
    const saved = localStorage.getItem(storageKey) || localStorage.getItem("saydo_tts_voice");
    const preferred = pool.find((v) => v.voiceURI === saved || v.name === saved) || pool[0];
    voiceSelect.innerHTML = pool
      .slice(0, 20)
      .map((v) => {
        const val = v.voiceURI || v.name;
        const langBadge = v.lang ? ` [${v.lang}]` : "";
        return `<option value="${escapeHtml(val)}">${escapeHtml(`${shortVoiceLabel(v)}${langMatches.length ? "" : langBadge}`)}</option>`;
      })
      .join("");
    if (preferred) {
      voiceSelect.value = preferred.voiceURI || preferred.name;
    }
  };

  populateLangList();
  if (window.speechSynthesis) {
    populateVoiceList();
    window.speechSynthesis.addEventListener?.("voiceschanged", populateVoiceList);
  }
  if (voiceLangSelect) {
    voiceLangSelect.addEventListener("change", () => {
      const code = voiceLangSelect.value || "auto";
      localStorage.setItem("saydo_voice_lang", code);
      populateVoiceList();
      if (voiceActive) {
        const rec = recognition;
        recognition = null;
        if (rec) {
          try {
            rec.abort?.();
          } catch {
            try {
              rec.stop();
            } catch {
              // Ignore stop errors.
            }
          }
        }
        syncVoiceBarState(`Listening in ${voiceLangDisplayLabel(code)}…`);
        scheduleVoiceRestart(80);
      }
    });
  }
  if (voiceSelect) {
    voiceSelect.addEventListener("change", () => {
      const base = getRecognitionLang().split("-")[0].toLowerCase();
      localStorage.setItem(`saydo_tts_voice_${base}`, voiceSelect.value);
      localStorage.setItem("saydo_tts_voice", voiceSelect.value);
    });
  }

  const clearVoiceDraftBuffers = () => {
    clearTimeout(silenceTimer);
    silenceTimer = 0;
    spokenBuffer = "";
    interimBuffer = "";
    baseText = "";
  };

  const syncVoiceBarState = (statusLine) => {
    const working = state.busy.has(state.activeChannel);
    const awake = isAwakeNow();
    state.voiceSpeaking = voiceSpeaking;
    voiceBtn.classList.toggle("is-armed", voiceActive && !awake);
    voiceBtn.classList.toggle("is-listening", voiceActive && awake);
    voiceLabel.textContent = voiceActive ? (awake ? "Listening" : "Armed") : "Voice";
    voiceBar.classList.toggle("is-hidden", !voiceActive);
    voiceBar.classList.toggle("is-listening", voiceActive && awake && !working && !voiceSpeaking);
    voiceBar.classList.toggle("is-working", voiceActive && working && !voiceSpeaking);
    voiceBar.classList.toggle("is-speaking", voiceActive && voiceSpeaking);
    if (voiceInterruptBtn) {
      voiceInterruptBtn.hidden = !(voiceActive && (voiceSpeaking || working));
    }
    if (statusLine !== undefined) {
      voiceLiveText.textContent = statusLine;
      voiceStatus.textContent = statusLine;
    }
    setVoiceIndicator(
      !voiceActive ? "off" : voiceSpeaking ? "speaking" : working ? "working" : awake ? "listening" : "armed",
      statusLine
    );
    syncVoiceHint();
    if (!voiceActive && !working) {
      pushCursorOverlay({ active: false, mode: "idle", listening: false, immediate: true });
    } else if (!voiceSpeaking) {
      const mode = working ? "working" : awake ? "listening" : "armed";
      pushCursorOverlay({
        active: true,
        mode,
        listening: !working && voiceActive && awake,
        immediate: true,
      });
    }
  };

  const scheduleVoiceRestart = (delayMs = 150) => {
    clearTimeout(restartTimer);
		if (!voiceActive) return;
    restartTimer = setTimeout(() => {
			if (voiceActive && !recognition) {
        startRecognitionSession();
      }
    }, delayMs);
  };

	// Clearing `currentUtter` first keeps the cancelled utterance's end handler from wiping the
	// words that interrupted it.
	const stopSpeaking = () => {
		currentUtter = null;
		if (voiceSpeaking) lastSpeechEndAt = Date.now();
		try {
			window.speechSynthesis?.cancel();
		} catch {
			// Ignore cancel errors.
		}
		voiceSpeaking = false;
		voiceCooldownUntil = 0;
	};

  const interruptActiveWork = ({ stopTts = true, stopAgent = true } = {}) => {
    clearVoiceDraftBuffers();
    chatInput.value = "";
    chatInput.dispatchEvent(new Event("input"));
    state.queuedCommands.delete(state.activeChannel);
    syncQueuedBar();
    const rec = recognition;
    recognition = null;
    if (rec) {
      try {
        rec.abort?.();
      } catch {
        try {
          rec.stop();
        } catch {
          // Ignore stop race.
        }
      }
    }
		if (stopTts) stopSpeaking();
    if (stopAgent && state.busy.has(state.activeChannel)) {
      stopTurn(state.activeChannel);
    }
    if (voiceActive) {
      syncVoiceBarState("Interrupted — listening…");
      scheduleVoiceRestart(120);
    } else {
      syncVoiceBarState();
    }
  };

  const stopVoiceSession = () => {
    voiceActive = false;
    voiceSpeaking = false;
    voiceCooldownUntil = 0;
    wakeAwakeUntil = 0;
    clearTimeout(wakeSleepTimer);
    wakeSleepTimer = 0;
    clearTimeout(restartTimer);
    restartTimer = 0;
    clearVoiceDraftBuffers();
    const rec = recognition;
    recognition = null;
    if (rec) {
      try {
        rec.stop();
      } catch {
        // Already stopped.
      }
    }
    if (window.speechSynthesis) {
      try {
        window.speechSynthesis.cancel();
      } catch {
        // Ignore synthesis cancel errors.
      }
    }
    syncVoiceBarState("Listening continuously… speak anytime");
  };

  const cleanForSpeech = (rawText) =>
    String(rawText)
      .replace(/```[\s\S]*?```/g, " ")
      .replace(/`([^`]*)`/g, "$1")
      .replace(/\[([^\]]+)\]\([^)]+\)/g, "$1")
      .replace(/https?:\/\/\S+/g, "link")
      .replace(/\\\\\.\\DISPLAY\d+/gi, "screen")
      .replace(/\b\d{3,4}x\d{3,4}\b/g, "")
      .replace(/\(\s*-?\d+\s*,\s*-?\d+\s*\)/g, "")
      .replace(/[*#_>~]+/g, " ")
      .replace(/\s+/g, " ")
      .trim()
      .slice(0, 260);

  const speakText = (rawText, { isThought = false } = {}) => {
    if (!voiceActive || !rawText) return;
    const cleaned = cleanForSpeech(rawText);
    if (!cleaned) return;
    if (isThought) {
      if (!spokenBuffer.trim() && !interimBuffer.trim()) {
        voiceLiveText.textContent = cleaned;
      }
      pushCursorOverlay({
        active: true,
        mode: "working",
        listening: voiceActive,
      });
      return;
    }
    if (!optVoiceSpeak.checked || !window.speechSynthesis) return;
    const now = Date.now();
    if (cleaned === lastSpokenText && now - lastSpokenAt < 5000) return;
    lastSpokenText = cleaned;
    lastSpokenNorm = normalizeTokens(cleaned);
    lastSpokenAt = now;
    try {
      window.speechSynthesis.cancel();
      clearTimeout(silenceTimer);
      silenceTimer = 0;
      const utter = new SpeechSynthesisUtterance(cleaned);
      const voices = window.speechSynthesis.getVoices();
      const targetLocale = getRecognitionLang();
      const scriptBase = detectScriptBaseLang(cleaned);
      const pickedId = voiceSelect?.value || localStorage.getItem(`saydo_tts_voice_${targetLocale.split("-")[0].toLowerCase()}`);
      let chosen =
        voices.find((v) => v.voiceURI === pickedId || v.name === pickedId) ||
        voices.slice().sort((a, b) => rankVoice(b, targetLocale) - rankVoice(a, targetLocale))[0];
      if (scriptBase && chosen && !(chosen.lang || "").toLowerCase().startsWith(scriptBase)) {
        const scriptVoice = voices
          .filter((v) => (v.lang || "").toLowerCase().startsWith(scriptBase))
          .sort((a, b) => rankVoice(b, scriptBase) - rankVoice(a, scriptBase))[0];
        if (scriptVoice) chosen = scriptVoice;
      }
      if (chosen) utter.voice = chosen;
      utter.lang = chosen?.lang || targetLocale;
      utter.rate = 1.0;
      utter.pitch = 1.0;
      voiceSpeaking = true;
      pushCursorOverlay({
        active: true,
        mode: "speaking",
        listening: false,
        immediate: true,
      });
      syncVoiceBarState();
			// Recognition keeps running so the user can talk over the reply (see `voiceBargeIn`).
			currentUtter = utter;
      const finishSpeak = () => {
				// A newer reply or a barge-in already replaced this utterance.
				if (currentUtter !== utter) return;
				currentUtter = null;
				lastSpeechEndAt = Date.now();
        voiceSpeaking = false;
        spokenBuffer = "";
        interimBuffer = "";
        voiceCooldownUntil = Date.now() + 700;
        if (voiceActive && wakeEnabled()) armWakeWindow();
        syncVoiceBarState(voiceActive ? idleStatusLine() : undefined);
        if (voiceActive) scheduleVoiceRestart(250);
      };
      utter.onend = finishSpeak;
      utter.onerror = finishSpeak;
      window.speechSynthesis.speak(utter);
    } catch {
      voiceSpeaking = false;
      syncVoiceBarState();
    }
  };

  state.voiceSpeakFn = speakText;
  state.voiceStopFn = stopVoiceSession;
  state.voiceSyncFn = syncVoiceBarState;
  state.voiceInterruptFn = interruptActiveWork;
  state.voiceClearDraftFn = clearVoiceDraftBuffers;
  state.voiceManualEditFn = (val) => {
    if (!voiceActive) return;
    baseText = String(val || "");
    spokenBuffer = "";
    interimBuffer = "";
  };
  state.voiceLangFn = activeVoiceLangForRequest;

  const dispatchSpokenUtterance = (utterance) => {
    const raw = String(utterance || "").trim();
    if (!raw || isEchoOfAgent(raw)) return;
    const { preempt, remainder } = stripLeadingInterrupt(raw);
    if (preempt && !remainder) {
      interruptActiveWork({ stopTts: true, stopAgent: true });
      return;
    }
    const cleanCmd = remainder || raw;
    if (isEchoOfAgent(cleanCmd)) return;
    const norm = normalizeTokens(cleanCmd);
    const now = Date.now();
    if (norm && norm === lastDispatchedNorm && now - lastDispatchedAt < 2200) {
      return;
    }
    lastDispatchedNorm = norm;
    lastDispatchedAt = now;

    const channel = state.activeChannel;
    // Voice approval shortcut for Human-as-Approver in Call Roam (consents & plugins).
    if (norm === "approve" || norm === "approve plugin" || norm === "decline") {
      const allow = norm !== "decline";
      const cards = state.liveConsents.get(channel) || [];
      if (cards.length) {
        post(`/api/chats/${encodeURIComponent(channel)}/consent`, {
          id: cards[0].id,
          allow,
          token: state.app?.consent_token || "",
        })
          .then(() => state.voiceSpeakFn?.(allow ? "Approved." : "Declined.", { isThought: true }))
          .catch(() => {});
        return;
      }
      const pendingPlugin = (roamState.plugins || []).find((p) => !p.approved);
      if (pendingPlugin && (allow || norm === "decline")) {
        post(`/api/plugins/${encodeURIComponent(pendingPlugin.id)}/approve`, { approved: allow })
          .then(() => {
            loadRoamPlugins().catch(() => {});
            state.voiceSpeakFn?.(
              allow ? `Approved plugin ${pendingPlugin.title}.` : `Declined plugin ${pendingPlugin.title}.`,
              { isThought: true }
            );
          })
          .catch(() => {});
        return;
      }
    }
    if (state.busy.has(channel)) {
      return;
    }
    if (wakeEnabled()) armWakeWindow();
    const plan = document.getElementById("opt-plan").checked;
    const review = document.getElementById("opt-review").checked;
    const voiceLang = activeVoiceLangForRequest();
    syncVoiceBarState("Working on it…");
    sendMessage(cleanCmd, { plan, review, channel, voiceLang });
  };

  let consumedResultIndex = 0;
  let maxResultIndex = 0;

  const isQuickVoiceCommand = (raw) => {
    const clean = normalizeTokens(raw);
    if (!clean) return false;
    const words = clean.split(" ");
    if (words.length > 4) return false;
    return /^(scroll (up|down)( more)?|move (mouse |cursor )?(left|right|up|down|center)|click( here)?|left click|double click|right click|pause( video)?|play( video)?|resume( video)?|mute|unmute|maxim(ize)?( window| video)?|minimi[sz]e( window)?|fullscreen|full screen|(open )?(a )?new (tab|window)|close (the |this )?tab|switch window|next window|go back|back|go forward|refresh|reload|copy|paste|cut|undo|redo|select all|save|escape|esc|enter|press enter|press escape|press tab|page up|page down)$/.test(
      clean
    );
  };

  const endsWithContinuationWord = (raw) => {
    const clean = normalizeTokens(raw);
    if (!clean) return false;
    const last = clean.split(" ").pop();
    return new Set([
      "and",
      "then",
      "or",
      "but",
      "to",
      "for",
      "of",
      "with",
      "about",
      "that",
      "which",
      "in",
      "on",
      "at",
      "from",
      "into",
      "the",
      "a",
      "an",
      "my",
      "this",
      "please",
      "و",
      "ثم",
      "أن",
      "في",
      "على",
      "من",
      "إلى",
      "und",
      "dann",
      "oder",
      "aber",
      "mit",
      "für",
      "über",
      "dass",
    ]).has(last);
  };

  // How long to wait after the last words before sending. A final result means the browser
  // already heard the pause, so it needs little extra; words still being recognised and a
  // sentence that ends on "and", "the"... get more room.
  const computeSilenceDelayMs = (preview, hasInterim) => {
    if (!hasInterim && isQuickVoiceCommand(preview)) return 360;
    if (endsWithContinuationWord(preview)) return 1600;
    if (hasInterim) return 1200;
    const wordCount = normalizeTokens(preview).split(" ").filter(Boolean).length;
    return wordCount >= 6 ? 750 : 600;
  };

  const flushVoiceDraft = (fromEnd = false) => {
    const hadInterim = Boolean(interimBuffer.trim());
    const rawSpoken = [spokenBuffer, interimBuffer].filter(Boolean).join(" ").trim();
    if (!rawSpoken) return false;
    const utterance = [baseText, rawSpoken].filter(Boolean).join(" ").trim();
    clearVoiceDraftBuffers();
    chatInput.value = "";
    chatInput.dispatchEvent(new Event("input"));
    if (hadInterim && !fromEnd && recognition) {
      const rec = recognition;
      recognition = null;
      try {
        rec.abort?.();
      } catch {
        try {
          rec.stop();
        } catch {
          // Ignore stop race.
        }
      }
      if (voiceActive && !voiceSpeaking) scheduleVoiceRestart(60);
    } else if (!fromEnd && recognition) {
      consumedResultIndex = Math.max(consumedResultIndex, maxResultIndex);
    }
    dispatchSpokenUtterance(utterance);
    return true;
  };

  const startRecognitionSession = () => {
    if (!SpeechRec || !voiceActive || recognition) return;
    const rec = new SpeechRec();
    rec.continuous = true;
    rec.interimResults = true;
    rec.lang = getRecognitionLang();
    consumedResultIndex = 0;
    maxResultIndex = 0;
    recognition = rec;

    rec.onresult = (event) => {
			if (recognition !== rec) return;
			const startIdx = Math.max(event.resultIndex, consumedResultIndex);
			const busy = state.busy.has(state.activeChannel);
			if (voiceSpeaking || busy || Date.now() < voiceCooldownUntil) {
				const finals = [];
				for (let i = startIdx; i < event.results.length; i++) {
					if (event.results[i].isFinal) finals.push(event.results[i][0]?.transcript);
				}
				const { action, heard } = voiceBargeIn(finals, {
					busy,
					isEcho: isEchoOfAgent,
					wakeCommand: (p) => extractWakeCommand(p).command,
					isInterrupt: isInterruptPhrase,
				});
				if (action === "interrupt") {
					interruptActiveWork({ stopTts: true, stopAgent: true });
					return;
				}
				if (action === "ignore") return;
				stopSpeaking();
				if (action === "queue") {
					consumedResultIndex = event.results.length;
					enqueueChannelCommand(state.activeChannel, {
						text: heard,
						plan: document.getElementById("opt-plan").checked,
						review: document.getElementById("opt-review").checked,
						voiceLang: activeVoiceLangForRequest(),
					});
					syncVoiceBarState("Queued — runs when this turn ends");
					return;
				}
				// "barge": the speech is cut and the phrase below becomes the next command.
				syncVoiceBarState("Listening — go ahead…");
			}
			let interim = "";
      maxResultIndex = Math.max(maxResultIndex, event.results.length);
      for (let i = startIdx; i < event.results.length; i++) {
        const transcript = event.results[i][0]?.transcript || "";
        if (event.results[i].isFinal) {
          const piece = transcript.trim();
          if (piece && !isEchoOfAgent(piece)) {
            const wakeCheck = extractWakeCommand(piece);
            if (!wakeCheck.awake) continue;
            if (!wakeCheck.command) {
              syncVoiceBarState("Yes? Listening — go ahead…");
              continue;
            }
            if (isInterruptPhrase(wakeCheck.command)) {
              interruptActiveWork({ stopTts: true, stopAgent: true });
              return;
            }
            spokenBuffer = [spokenBuffer, wakeCheck.command].filter(Boolean).join(" ");
          }
        } else {
          interim += transcript;
        }
      }
      const trimmedInterim = interim.trim();
      const wakeInterim = extractWakeCommand(trimmedInterim);
      if (!spokenBuffer && !wakeInterim.awake) {
        interimBuffer = "";
        voiceLiveText.textContent = idleStatusLine();
        pushCursorOverlay({ active: true, mode: "armed", listening: false });
        return;
      }
      interimBuffer = wakeInterim.awake ? wakeInterim.command : trimmedInterim;
      if (!spokenBuffer && interimBuffer && isInterruptPhrase(interimBuffer)) {
        interruptActiveWork({ stopTts: true, stopAgent: true });
        return;
      }
      const livePreview = [spokenBuffer, interimBuffer].filter(Boolean).join(" ");
      voiceLiveText.textContent = livePreview || idleStatusLine();
      chatInput.value = [baseText, livePreview].filter(Boolean).join(" ");
      chatInput.dispatchEvent(new Event("input"));
      pushCursorOverlay({
        active: true,
        mode: "listening",
        listening: true,
      });

      const delayMs = computeSilenceDelayMs(livePreview, Boolean(interimBuffer));
      clearTimeout(silenceTimer);
      silenceTimer = setTimeout(() => {
        silenceTimer = 0;
        if (
          voiceActive &&
          optVoiceAuto.checked &&
          !state.busy.has(state.activeChannel) &&
          (spokenBuffer.trim() || interimBuffer.trim())
        ) {
          flushVoiceDraft(false);
        }
      }, delayMs);
    };

    rec.onerror = (ev) => {
      if (recognition !== rec) return;
      const code = ev?.error;
      if (!code || code === "no-speech" || code === "aborted") return;
      if (code === "not-allowed" || code === "service-not-allowed" || code === "audio-capture") {
        stopVoiceSession();
        setVoiceIndicator("error", `Microphone blocked (${code})`);
        showToast(`Voice input blocked: ${code}`, true);
      }
    };

    rec.onend = () => {
      if (recognition !== rec) return;
      recognition = null;
			if (voiceActive && voiceSpeaking) scheduleVoiceRestart(120);
      if (voiceActive && !voiceSpeaking) {
        const pendingText = [spokenBuffer, interimBuffer].filter(Boolean).join(" ").trim();
        if (silenceTimer && pendingText) {
          // Browser chunk boundary hit mid-sentence: stitch interim audio and keep listening.
          spokenBuffer = pendingText;
          interimBuffer = "";
          clearTimeout(silenceTimer);
          const delayMs = computeSilenceDelayMs(spokenBuffer, false);
          silenceTimer = setTimeout(() => {
            silenceTimer = 0;
            if (
              voiceActive &&
              optVoiceAuto.checked &&
              !state.busy.has(state.activeChannel) &&
              (spokenBuffer.trim() || interimBuffer.trim())
            ) {
              flushVoiceDraft(true);
            }
          }, delayMs);
          scheduleVoiceRestart(40);
          return;
        }
        if (optVoiceAuto.checked && pendingText) {
          flushVoiceDraft(true);
          scheduleVoiceRestart(80);
          return;
        }
        scheduleVoiceRestart(120);
      }
    };

    try {
      rec.start();
    } catch {
      recognition = null;
      if (voiceActive) scheduleVoiceRestart(300);
    }
  };

  if (voiceInterruptBtn) {
    voiceInterruptBtn.addEventListener("click", () => interruptActiveWork());
  }
  on("queued-cancel-btn", "click", () => {
    state.queuedCommands.delete(state.activeChannel);
    syncQueuedBar();
  });
  on("queued-send-now-btn", "click", () => sendQueuedNow(state.activeChannel));
  on("chat-stop-btn", "click", () => stopTurn(state.activeChannel));
  on("chat-send-now-btn", "click", () => sendNowFromComposer());

  if (!SpeechRec) {
    setVoiceIndicator("error", "This browser has no speech recognition");
    voiceBtn.title = "Speech recognition is unavailable in this webview";
    voiceBtn.addEventListener("click", () => {
      if (!voiceBar.classList.contains("is-hidden")) {
        voiceBar.classList.add("is-hidden");
        voiceBtn.classList.remove("is-listening");
        voiceLabel.textContent = "Voice";
      } else {
        voiceLiveText.textContent = "Continuous microphone requires a browser with SpeechRecognition (e.g. Microsoft Edge or Chrome).";
        voiceStatus.textContent = voiceLiveText.textContent;
        voiceBar.classList.remove("is-hidden");
        voiceBar.classList.add("is-listening");
        voiceBtn.classList.add("is-listening");
        voiceLabel.textContent = "No microphone";
      }
    });
    voiceStopBtn.addEventListener("click", () => {
      voiceBar.classList.add("is-hidden");
      voiceBtn.classList.remove("is-listening");
      voiceLabel.textContent = "Voice";
    });
  } else {
    voiceBtn.addEventListener("click", () => {
      if (voiceActive) {
        stopVoiceSession();
        return;
      }
      baseText = chatInput.value.trimEnd();
      spokenBuffer = "";
      interimBuffer = "";
      wakeAwakeUntil = 0;
      voiceActive = true;
      syncVoiceBarState(idleStatusLine());
      post("/api/voice/warm", {}).catch(() => {});
      startRecognitionSession();
    });
    voiceStopBtn.addEventListener("click", stopVoiceSession);
  }
  on("attach-input", "change", async () => {
    await attachFiles(attachInput.files);
    attachInput.value = "";
  });
  on("attach-strip", "click", (ev) => {
    const btn = ev.target.closest("[data-detach]");
    if (!btn) return;
    attached().splice(Number(btn.dataset.detach), 1);
    renderAttachments();
  });
  const setCoderMode = (mode) => {
    if (!CODER_MODE_META[mode]) return;
    state.coderMode = mode;
    localStorage.setItem("saydo_coder_mode", mode);
    updateChannelHeader();
  };
  on("coder-bar", "click", (ev) => {
    const btn = ev.target.closest("[data-coder-mode]");
    if (btn) setCoderMode(btn.dataset.coderMode);
  });
  on("coder-bar", "keydown", (ev) => {
    if (ev.key !== "ArrowLeft" && ev.key !== "ArrowRight") return;
    const btns = [...ev.currentTarget.querySelectorAll("[data-coder-mode]")];
    const idx = btns.indexOf(document.activeElement);
    if (idx < 0) return;
    ev.preventDefault();
    const next = btns[(idx + (ev.key === "ArrowRight" ? 1 : btns.length - 1)) % btns.length];
    setCoderMode(next.dataset.coderMode);
    next.focus();
  });
  on("coder-vcs-pill", "click", () => toggleCoderVcs());
  on("coder-vcs-close", "click", () => closeCoderVcs());
  // Files dropped on or pasted into the message box are attached too.
  const takeFiles = (ev, list) => {
    if (!list || !list.length) return;
    ev.preventDefault();
    attachFiles(list);
  };
  on("chat-form", "dragover", (ev) => ev.dataTransfer.types.includes("Files") && ev.preventDefault());
  on("chat-form", "drop", (ev) => takeFiles(ev, ev.dataTransfer.files));
  on("chat-input", "paste", (ev) => takeFiles(ev, ev.clipboardData.files));

  // The working row counts up once a second.
  setInterval(() => {
    const row = document.querySelector("[data-pending]");
    if (row) row.querySelector("[data-pending-text]").textContent = pendingText(row.dataset.pending);
  }, 1000);

  on("chat-messages", "click", async (ev) => {
    const codeCopy = ev.target.closest("[data-copy-code]");
    if (codeCopy) {
      const code = codeCopy.closest(".code-block-wrap")?.querySelector("code")?.textContent || "";
      try {
        await navigator.clipboard.writeText(code);
        codeCopy.textContent = "Copied";
        setTimeout(() => (codeCopy.textContent = "Copy"), 1500);
      } catch {
        showToast("Copying needs a secure page: localhost or HTTPS.", true);
      }
      return;
    }
    const stopBtn = ev.target.closest("[data-stop-turn]");
    if (stopBtn) return stopTurn(stopBtn.closest("[data-pending]").dataset.pending, stopBtn);
    const toggleEarlier = ev.target.closest("[data-toggle-earlier]");
    if (toggleEarlier) {
      const key = toggleEarlier.dataset.toggleEarlier;
      if (state.expandedLanes.has(key)) state.expandedLanes.delete(key);
      else state.expandedLanes.add(key);
      const channel = toggleEarlier.closest("[data-pending]")?.dataset.pending;
      if (channel) renderPending(channel);
      return;
    }
    const consentBtn = ev.target.closest("[data-consent-answer]");
    if (consentBtn) {
      const card = consentBtn.closest("[data-consent]");
      const channel = consentBtn.closest("[data-pending]").dataset.pending;
      for (const button of card.querySelectorAll("button")) button.disabled = true;
      post(`/api/chats/${encodeURIComponent(channel)}/consent`, {
        id: Number(card.dataset.consent),
        allow: consentBtn.dataset.consentAnswer === "allow",
        token: state.app?.consent_token || "",
      }).catch((err) => showToast(err.message, true));
      return;
    }
    const revertBtn = ev.target.closest("[data-revert-path]");
    if (revertBtn) {
      const path = revertBtn.dataset.revertPath;
      const before = revertBtn.dataset.revertBefore || null;
      const after = revertBtn.dataset.revertAfter;
      revertBtn.disabled = true;
      post("/api/receipts/revert", {
        path,
        before_sha256: before,
        after_sha256: after,
      })
        .then((res) => {
          revertBtn.textContent = res.action === "deleted" ? "Deleted" : "Reverted";
          showToast(res.action === "deleted" ? `Deleted ${path}.` : `Reverted ${path}.`);
        })
        .catch((err) => {
          revertBtn.disabled = false;
          showToast(err.message, true);
        });
      return;
    }
    const copyBtn = ev.target.closest("[data-copy-msg]");
    const editBtn = ev.target.closest("[data-edit-new]");
    const saveGoalBtn = ev.target.closest("[data-save-goal]");
    const id = copyBtn?.dataset.copyMsg || editBtn?.dataset.editNew || saveGoalBtn?.dataset.saveGoal;
    const message = state.shown.find((m) => m.id === id);
    if (!message) return;
    if (saveGoalBtn) {
      openLibraryEditor(
        {
          title: message.text.trim().split("\n")[0].slice(0, 60),
          summary: `Goal saved from ${chatName(state.activeChannel)}`,
          category: "Saved goals",
          kind: "goal",
          skills: [],
          spec: {
            prompt: message.text.trim(),
            success_criteria: [],
            target: state.activeChannel,
            plan_first: true,
            second_opinion: false,
          },
        },
        "goal",
        true
      );
      return;
    }
    if (editBtn) {
      chatInput.value = message.text;
      chatInput.dispatchEvent(new Event("input"));
      chatInput.focus();
      return;
    }
    try {
      await navigator.clipboard.writeText(message.text);
      copyBtn.textContent = "Copied";
      setTimeout(() => (copyBtn.textContent = "Copy"), 1500);
    } catch {
      showToast("Copying needs a secure page: localhost or HTTPS.", true);
    }
  });

  function takeComposerMessage() {
    let msg = chatInput.value.trim();
    if (!msg) return null;
    const files = attached();
    if (files.length) {
      msg += `\n\nAttached in the work folder: ${files.map((f) => f.path).join(", ")}`;
      files.length = 0;
      renderAttachments();
    }
    state.voiceClearDraftFn?.();
    chatInput.value = "";
    chatInput.style.height = "auto";
    // "Plan a goal" changes the placeholder; put the usual one back.
    updateChannelHeader();
    syncSendButton();
    return {
      text: msg,
      plan: document.getElementById("opt-plan").checked,
      review: document.getElementById("opt-review").checked,
      voiceLang: state.voiceLangFn?.() ?? null,
    };
  }

  function sendNowFromComposer() {
    const channel = state.activeChannel;
    const taken = takeComposerMessage();
    if (taken) {
      if (!state.busy.has(channel)) {
        sendMessage(taken.text, {
          plan: taken.plan,
          review: taken.review,
          channel,
          voiceLang: taken.voiceLang,
        });
        return;
      }
      enqueueChannelCommand(channel, taken);
      sendQueuedNow(channel);
      return;
    }
    if (state.queuedCommands.has(channel)) {
      sendQueuedNow(channel);
      return;
    }
    setFieldError("chat-error", "Type a message first.", "chat-input");
  }

  on("chat-form", "submit", (e) => {
    e.preventDefault();
    const channel = state.activeChannel;
    if (!chatInput.value.trim() && state.busy.has(channel) && state.queuedCommands.has(channel)) {
      sendQueuedNow(channel);
      return;
    }
    const taken = takeComposerMessage();
    if (!taken) {
      setFieldError("chat-error", "Type a message first.", "chat-input");
      return;
    }
    if (state.busy.has(channel)) {
      enqueueChannelCommand(channel, taken);
      return;
    }
    sendMessage(taken.text, {
      plan: taken.plan,
      review: taken.review,
      channel,
      voiceLang: taken.voiceLang,
    });
  });

  on("viz-refresh-btn", "click", (e) => {
    withBusyButton(e.currentTarget, "Refreshing…", loadViz).catch((err) => showToast(err.message, true));
  });
  on("ledger-refresh-btn", "click", (e) => {
    withBusyButton(e.currentTarget, "Checking…", loadActivity).catch((err) => showToast(err.message, true));
  });

  ["soul-md", "mem-md", "user-md"].forEach((id) => on(id, "input", () => state.dirtyForms.add("memory")));

  on("memory-form", "submit", async (e) => {
    e.preventDefault();
    try {
      await withBusyButton(document.getElementById("memory-save-btn"), "Saving…", async () => {
        await post("/api/memory", {
          soul_md: document.getElementById("soul-md").value,
          memory_md: document.getElementById("mem-md").value,
          user_md: document.getElementById("user-md").value,
        });
        state.dirtyForms.delete("memory");
        showToast("Notes saved");
      });
    } catch (err) {
      showToast(err.message, true);
    }
  });

  on("quit-btn", "click", async () => {
    if (!confirm("Quit Saydo? Running chats and routines stop, and the vault is emptied.")) return;
    // The server is gone after quit: fetch the avatar now so the stopped screen can show it.
    const avatar = await preloadPowerAvatar();
    let reply;
    try {
      reply = await post("/api/quit", {});
    } catch (e) {
      showToast(e.message, true);
      return;
    }
    showStoppedScreen(avatar, Boolean(reply && reply.start_link));
  });
  on("restart-btn", "click", async () => {
    if (!confirm("Restart Saydo? Running chats and routines stop, and the vault is emptied: add your secrets again afterwards.")) return;
    const avatar = await preloadPowerAvatar();
    let reply;
    try {
      reply = await post("/api/restart", {});
    } catch (e) {
      showToast(e.message, true);
      return;
    }
    showPowerScreen("Saydo is restarting", "This page reloads by itself in a few seconds.", avatar, "is-waking");
    // The old server exits after 300 ms; the new one answers once it has the port.
    await new Promise((r) => setTimeout(r, 1000));
    if (await waitForServer(30000)) {
      location.reload();
    } else {
      showStoppedScreen(avatar, Boolean(reply && reply.start_link));
    }
  });
  on("dream-btn", "click", async (e) => {
    try {
      await withBusyButton(e.currentTarget, "Tidying…", async () => {
        const report = await api("/api/dream", { method: "POST" });
        const drafts = (report.drafted_skill_paths || []).length;
        const out = document.getElementById("dream-output");
        out.textContent = [
          `Read ${report.scanned_episodes} notes, kept ${report.unique_episodes} after removing repeats.`,
          `Moved ${(report.promoted_facts || []).length} facts into the team's memory.`,
          drafts ? `Drafted ${drafts} skill(s). Review them in Settings, Skills.` : "No new skill drafts.",
        ].join("\n");
        out.classList.remove("is-hidden");
        await refreshState();
        await loadCanvas();
        showToast("Notes tidied");
      });
    } catch (err) {
      showToast(err.message, true);
    }
  });

  on("cell-select", "change", (e) => {
    switchCell(e.target.value).catch((err) => setFieldError("cell-error", err.message, "cell-select"));
  });
  on("saved-cells-list", "click", (e) => {
    const sw = e.target.closest("[data-switch-cell]");
    if (sw) {
      const target = sw.dataset.switchCell;
      if (target && target !== state.app?.active_cell) {
        switchCell(target).catch((err) => setFieldError("cell-error", err.message));
      }
      return;
    }
    const rm = e.target.closest("[data-remove-cell]");
    if (rm && !rm.disabled) {
      removeCell(rm.dataset.removeCell).catch((err) => setFieldError("cell-error", err.message));
    }
  });
	on("cell-browse-btn", "click", () => {
		setFieldError("cell-error", "");
		const typed = document.getElementById("cell-path-input").value.trim();
		openBrowser(typed || state.app?.active_cell || "", async (path) => {
			await switchCell(path);
			document.getElementById("cell-path-input").value = "";
		});
	});
  on("cell-open-btn", "click", async (e) => {
    const input = document.getElementById("cell-path-input");
    const val = input.value.trim();
    if (!val) {
      setFieldError("cell-error", "Type the path of a folder to open or create.", "cell-path-input");
      return;
    }
    try {
      await withBusyButton(e.currentTarget, "Opening…", async () => {
        await switchCell(val);
        input.value = "";
      });
    } catch (err) {
      setFieldError("cell-error", err.message, "cell-path-input");
    }
  });

  const endpointSel = document.getElementById("cfg-api-endpoint");
  endpointSel.value = state.apiEndpoint;
  endpointSel.addEventListener("change", () => {
    state.apiEndpoint = endpointSel.value;
    localStorage.setItem("saydo_api_endpoint", state.apiEndpoint);
    showToast("Saved");
  });

  // Behaviour, Desktop and the CLI settings save on change.
  on("cfg-budget", "change", (e) => {
    const usd = parseFloat(e.currentTarget.value);
    if (!Number.isFinite(usd) || usd <= 0) {
      setFieldError("config-error", "The spending limit must be above $0.", "cfg-budget");
      return;
    }
    saveConfig({ default_budget_usd: usd }, "Spending limit saved");
  });
  on("cfg-advisor", "change", (e) => saveConfig({ advisor: e.currentTarget.value }));
  on("cfg-codegraph", "change", (e) => saveConfig({ code_graph: e.currentTarget.checked }));
  on("cfg-computer-use", "change", (e) => saveConfig({ computer_use: e.currentTarget.value }));
  on("cfg-desktop-only-apps", "change", (e) => {
    const apps = String(e.currentTarget.value || "")
      .split(",")
      .map((s) => s.trim())
      .filter(Boolean);
    saveConfig({ desktop_only_apps: apps }, apps.length ? `Confined desktop to ${apps.join(", ")}` : "Desktop app confinement cleared");
  });
  on("cfg-fast-decision", "change", (e) => saveConfig({ fast_decision: e.currentTarget.checked }));
  on("cfg-notify-sound", "change", (e) => {
    const mode = e.currentTarget.value;
    saveConfig({ notify_sound: mode }, "Sound setting saved");
    if (mode !== "never") playNotifyChime("done");
  });
  on("cfg-notify-desktop", "change", async (e) => {
    const mode = e.currentTarget.value;
    if (mode !== "never" && typeof Notification !== "undefined" && Notification.permission === "default") {
      try {
        await Notification.requestPermission();
      } catch {
        // User dismissed or browser blocked prompt.
      }
      updateNotifyPermissionHint();
    }
    saveConfig({ notify_desktop: mode }, "Notification setting saved");
  });
  on("cfg-notify-test", "click", async () => {
    playNotifyChime("done");
    if (typeof Notification === "undefined") {
      showToast("Played chime (desktop notifications are not supported here)");
      return;
    }
    if (Notification.permission === "default") {
      try {
        await Notification.requestPermission();
      } catch {
        // Ignore prompt errors.
      }
      updateNotifyPermissionHint();
    }
    if (Notification.permission === "granted") {
      sendDesktopNotification("Saydo test notification", "You will be notified when an agent or team finishes.", "saydo-test");
      showToast("Test notification sent");
    } else {
      showToast("Played chime (allow notifications in browser settings for desktop popups)");
    }
  });
  on("cfg-byoa-preset", "change", async (e) => {
    await saveConfig({ byoa_preset: e.currentTarget.value });
    renderProviderSettings(true);
  });
  on("cfg-byoa-bin", "change", async (e) => {
    await saveConfig({ byoa_binary: e.currentTarget.value.trim() });
    renderProviderSettings(true);
  });
  on("cfg-codegraph-index", "click", async () => {
    try {
      renderAppState(await post("/api/codegraph/index", {}));
    } catch (err) {
      showToast(err.message, true);
    }
  });
  on("cfg-allowlist", "input", () => state.dirtyForms.add("allowlist"));
  on("cfg-os-sandbox", "change", () => state.dirtyForms.add("allowlist"));

  document.querySelectorAll("[data-allowlist-preset]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const additions = ALLOWLIST_PRESETS[btn.dataset.allowlistPreset] || [];
      const current = readAllowlist();
      const merged = [...current];
      for (const cmd of additions) {
        if (!merged.includes(cmd)) merged.push(cmd);
      }
      const box = document.getElementById("cfg-allowlist");
      box.value = merged.join("\n");
      state.dirtyForms.add("allowlist");
      box.focus();
    });
  });

  on("term-toggle-btn", "click", () => {
    const pane = document.getElementById("chat-terminal");
    setChatTerminal(Boolean(pane?.hidden));
  });
  on("term-close-btn", "click", () => setChatTerminal(false));

  on("term-form", "submit", async (e) => {
    e.preventDefault();
    const input = document.getElementById("term-input");
    const command = input.value.trim();
    if (!command) return;
    input.value = "";
    try {
      const timeout_secs = Number(document.getElementById("term-timeout")?.value) || 600;
      await withBusyButton(document.getElementById("term-run-btn"), "Running…", async () => {
        await post("/api/terminal/run", { command, timeout_secs });
      });
    } catch (err) {
      showToast(err.message, true);
    } finally {
      input.focus();
    }
  });

  on("term-clear", "click", () => {
    const out = document.getElementById("term-output");
    if (out) out.textContent = "";
  });

  on("term-send-chat", "click", () => {
    const text = (document.getElementById("term-output")?.textContent || "").trim();
    if (!text) {
      showToast("Terminal output is empty", true);
      return;
    }
    const snippet = text.length > 8000 ? text.slice(-8000) : text;
    const chatInput = document.getElementById("chat-input");
    const prefix = chatInput.value.trim() ? `${chatInput.value.trim()}\n\n` : "";
    chatInput.value = `${prefix}Terminal output:\n\`\`\`text\n${snippet}\n\`\`\``;
    chatInput.dispatchEvent(new Event("input", { bubbles: true }));
    chatInput.focus();
    showToast("Terminal output added to message");
  });

  on("allowlist-form", "submit", async (e) => {
    e.preventDefault();
    try {
      await withBusyButton(document.getElementById("allowlist-save-btn"), "Saving…", async () => {
        const data = await post("/api/config", {
          default_budget_usd: state.app.config.default_budget_usd,
          exec_allowlist: readAllowlist(),
          os_sandbox: Boolean(document.getElementById("cfg-os-sandbox")?.checked),
          api_key: null,
        });
        state.dirtyForms.delete("allowlist");
        renderAppState(data);
        showToast("Allowed commands saved");
      });
    } catch (err) {
      showToast(err.message, true);
    }
  });

  on("canary-run-btn", "click", async () => {
    const badge = document.getElementById("canary-status-badge");
    const btn = document.getElementById("canary-run-btn");
    if (badge) badge.textContent = "Running escape probes…";
    try {
      await withBusyButton(btn, "Verifying…", async () => {
        const report = await post("/api/canary", {});
        const denied = (report.probes || []).filter((p) => p.denied).length;
        const total = (report.probes || []).length;
        if (badge) {
          badge.textContent = report.passed
            ? `Verified: ${denied}/${total} escape probes denied (${report.elapsed_ms} ms)`
            : `FAILED: ${denied}/${total} probes denied (${report.elapsed_ms} ms)`;
          badge.style.color = report.passed ? "var(--ok, #4ade80)" : "var(--danger, #ff2d38)";
        }
        showToast(
          report.passed
            ? `Sandbox verified: ${denied}/${total} escape probes denied`
            : "Sandbox canary FAILED — check audit log",
          !report.passed
        );
      });
    } catch (err) {
      if (badge) badge.textContent = `Error: ${err.message}`;
      showToast(err.message, true);
    }
  });

  on("doctor-run-btn", "click", async () => {
    const btn = document.getElementById("doctor-run-btn");
    const box = document.getElementById("doctor-report-box");
    try {
      await withBusyButton(btn, "Checking…", async () => {
        const report = await post("/api/doctor", {});
        const lines = (report.checks || []).map(
          (c) => `[${String(c.status || "").toUpperCase()}] ${c.name}: ${c.detail}`
        );
        if (report.privacy) {
          lines.push("");
          lines.push(`Telemetry: ${report.privacy.telemetry}`);
          lines.push(
            `Local storage: ${(report.privacy.local_files || []).length} file(s), ${report.privacy.total_bytes || 0} bytes`
          );
          const eps = report.privacy.endpoints || [];
          lines.push(`Configured endpoints (${eps.length}): ${eps.length ? eps.join(", ") : "none"}`);
        }
        if (box) {
          box.textContent = lines.join("\n");
          box.hidden = false;
        }
        const fails = (report.checks || []).filter((c) => c.status === "fail").length;
        showToast(
          fails === 0 ? "Setup and privacy check complete" : `Setup check found ${fails} issue(s)`,
          fails > 0
        );
      });
    } catch (err) {
      showToast(err.message, true);
    }
  });

  on("secret-form", "submit", async (e) => {
    e.preventDefault();
    const handleEl = document.getElementById("sec-handle");
    const valueEl = document.getElementById("sec-value");
    const targetsEl = document.getElementById("sec-targets");
    const splitList = (text) =>
      text
        .split(",")
        .map((s) => s.trim())
        .filter(Boolean);
    if (!handleEl.value.trim()) {
      setFieldError("secret-error", "Give the secret a name.", "sec-handle");
      return;
    }
    if (!valueEl.value) {
      setFieldError("secret-error", "Enter the secret value.", "sec-value");
      return;
    }
    if (!targetsEl.value.trim()) {
      setFieldError("secret-error", "Name at least one command that may receive it.", "sec-targets");
      return;
    }
    setFieldError("secret-error", "");
    try {
      await withBusyButton(document.getElementById("secret-save-btn"), "Adding…", async () => {
        const data = await post("/api/secrets", {
          handle: handleEl.value,
          value: valueEl.value,
          allowed_tools: splitList(document.getElementById("sec-tools").value),
          allowed_targets: splitList(targetsEl.value),
        });
        e.target.reset();
        document.getElementById("sec-tools").value = "shell";
        renderAppState(data);
        showToast("Secret added");
      });
    } catch (err) {
      setFieldError("secret-error", err.message, "sec-handle");
    }
  });

  on("cfg-skill-threshold", "change", async (e) => {
    const raw = Number.parseInt(e.target.value, 10);
    const clamped = Number.isFinite(raw) ? Math.min(100, Math.max(1, raw)) : 60;
    e.target.value = String(clamped);
    await saveConfig({ skill_block_threshold: clamped }, `Skill block threshold set to ${clamped}/100`);
    await loadSkillsTable();
  });

  on("skill-draft-form", "submit", async (e) => {
    e.preventDefault();
    const nameEl = document.getElementById("skill-name");
    const descEl = document.getElementById("skill-desc");
    const bodyEl = document.getElementById("skill-body");
    if (!nameEl.value.trim()) {
      setFieldError("skill-error", "Give the skill a short name.", "skill-name");
      return;
    }
    if (!bodyEl.value.trim()) {
      setFieldError("skill-error", "Write the steps.", "skill-body");
      return;
    }
    setFieldError("skill-error", "");
    try {
      await withBusyButton(document.getElementById("skill-save-btn"), "Saving…", async () => {
        await post("/api/skills/draft", {
          name: nameEl.value,
          description: descEl.value,
          instructions: bodyEl.value,
        });
        e.target.reset();
        await refreshState();
        await loadSkillsTable();
        showToast("Draft saved. Press Start using when it is ready.");
      });
    } catch (err) {
      setFieldError("skill-error", err.message, "skill-name");
    }
  });

  // Settings > Routines.
  on("rt-add-btn", "click", () => (document.getElementById("rt-form").hidden ? openRoutineForm() : closeRoutineForm()));
  on("rt-cancel-btn", "click", closeRoutineForm);
  on("rt-form", "change", syncRoutineForm);
  on("rt-cron", "input", syncRoutineForm);
  on("rt-form", "submit", (ev) => {
    ev.preventDefault();
    saveRoutine();
  });
  on("rt-list", "click", (ev) => {
    const run = ev.target.closest("[data-rt-run]");
    const saveLib = ev.target.closest("[data-rt-save-lib]");
    const edit = ev.target.closest("[data-rt-edit]");
    const remove = ev.target.closest("[data-rt-remove]");
    const open = ev.target.closest("[data-rt-open]");
    if (run) {
      withBusyButton(run, "Starting…", () => runRoutineNow(run.dataset.rtRun)).catch((e) => showToast(e.message, true));
    } else if (saveLib) {
      withBusyButton(saveLib, "Saving…", async () => {
        state.library = await post(`/api/library/from-routine/${encodeURIComponent(saveLib.dataset.rtSaveLib)}`, {});
        await refreshState();
        showToast("Routine saved to library as workflow");
      }).catch((e) => showToast(e.message, true));
    } else if (edit) {
      openRoutineForm(routineById(edit.dataset.rtEdit));
    } else if (remove) {
      const routine = routineById(remove.dataset.rtRemove);
      openConfirmDialog(`Remove ${routine.name}?`, "It stops running, and its run history is deleted. The chat keeps its messages.", "Remove routine", async () => {
        renderRoutines(await api(`/api/routines/${encodeURIComponent(routine.id)}`, { method: "DELETE" }));
        showToast(`Removed ${routine.name}`);
      });
    } else if (open) {
      document.getElementById("settings-dialog").close();
      selectChannel(open.dataset.rtOpen);
    }
  });
  on("rt-list", "change", (ev) => {
    const toggle = ev.target.closest("[data-rt-toggle]");
    if (!toggle) return;
    const routine = routineById(toggle.dataset.rtToggle);
    post("/api/routines", { ...routine, enabled: toggle.checked })
      .then((data) => {
        renderRoutines(data);
        showToast(`${routine.name} ${toggle.checked ? "is on" : "is paused"}`);
      })
      .catch((e) => {
        toggle.checked = !toggle.checked;
        showToast(e.message, true);
      });
  });

  // Library dialog and template editor.
  on("workflow-cancel-btn", "click", () => {
    cancelWorkflow();
    showToast("Workflow cancelled");
  });
  on("lib-close-btn", "click", () => document.getElementById("library-dialog").close());
  on("lib-new-btn", "click", () => {
    const tab = state.libraryTab;
    const preset = ["agent", "team", "goal", "workflow"].includes(tab) ? tab : "agent";
    openLibraryEditor(null, preset);
  });
  on("lib-import-btn", "click", () => {
    const form = document.getElementById("lib-import-form");
    const open = form.hidden;
    form.hidden = !open;
    document.getElementById("lib-import-btn").setAttribute("aria-expanded", String(open));
    setFieldError("lib-import-error", "");
    if (open) document.getElementById("lib-import-json").focus();
  });
  on("lib-import-cancel-btn", "click", () => {
    document.getElementById("lib-import-form").hidden = true;
    document.getElementById("lib-import-btn").setAttribute("aria-expanded", "false");
  });
  on("lib-import-form", "submit", async (ev) => {
    ev.preventDefault();
    setFieldError("lib-import-error", "");
    let parsed;
    try {
      parsed = JSON.parse(document.getElementById("lib-import-json").value);
    } catch (err) {
      return setFieldError("lib-import-error", `Invalid JSON: ${err.message}`, "lib-import-json");
    }
    try {
      await withBusyButton(document.getElementById("lib-import-submit-btn"), "Importing…", async () => {
        state.library = await post("/api/library/import", parsed);
        document.getElementById("lib-import-json").value = "";
        document.getElementById("lib-import-form").hidden = true;
        document.getElementById("lib-import-btn").setAttribute("aria-expanded", "false");
        await refreshState();
        renderLibrary();
        showToast("Imported into library");
      });
    } catch (err) {
      setFieldError("lib-import-error", err.message);
    }
  });
  on("lib-search", "input", renderLibrary);
  on("lib-tabs", "click", (ev) => {
    const tab = ev.target.closest("[data-lib-tab]");
    if (tab) setLibraryTab(tab.dataset.libTab);
  });
  on("lib-list", "click", (ev) => {
    const openBtn = ev.target.closest("[data-lib-open]");
    const openPluginBtn = ev.target.closest("[data-lib-open-plugin]");
    const applyBtn = ev.target.closest("[data-lib-apply]");
    const custBtn = ev.target.closest("[data-lib-customize]");
    const runWfBtn = ev.target.closest("[data-lib-run-wf]");
    const loadWfBtn = ev.target.closest("[data-lib-load-wf]");
    const rtBtn = ev.target.closest("[data-lib-routine]");
    const copyBtn = ev.target.closest("[data-lib-copy]");
    const dupBtn = ev.target.closest("[data-lib-dup]");
    const editBtn = ev.target.closest("[data-lib-edit]");
    const delBtn = ev.target.closest("[data-lib-delete]");
    if (openBtn) {
      document.getElementById("library-dialog").close();
      selectChannel(openBtn.dataset.libOpen);
    } else if (openPluginBtn) {
      document.getElementById("library-dialog").close();
      openRoamDialog({ openPlugins: true });
    } else if (applyBtn) {
      withBusyButton(applyBtn, "Adding…", () => applyLibraryTemplate(applyBtn.dataset.libApply)).catch((e) => showToast(e.message, true));
    } else if (custBtn) {
      const tpl = templateById(custBtn.dataset.libCustomize);
      if (!tpl) return;
      document.getElementById("library-dialog").close();
      if (tpl.kind === "agent") {
        openAgentDialog();
        applyAgentTemplateToForm(tpl.id);
      } else if (tpl.kind === "team") {
        openTeamDialog();
        applyTeamTemplateToForm(tpl.id);
      } else if (tpl.kind === "plugin") {
        openLibraryEditor(tpl, "plugin", tpl.origin !== "custom");
      }
    } else if (runWfBtn) {
      withBusyButton(runWfBtn, "Starting…", () => applyLibraryTemplate(runWfBtn.dataset.libRunWf, { mode: "run" })).catch((e) => showToast(e.message, true));
    } else if (loadWfBtn) {
      withBusyButton(loadWfBtn, "Loading…", () => applyLibraryTemplate(loadWfBtn.dataset.libLoadWf, { mode: "load" })).catch((e) => showToast(e.message, true));
    } else if (rtBtn) {
      withBusyButton(rtBtn, "Adding…", async () => {
        const tpl = templateById(rtBtn.dataset.libRoutine);
        if (tpl && (tpl.kind === "agent" || tpl.kind === "team") && tpl.installed && tpl.installed_channel && tpl.routine) {
          await post("/api/routines", {
            id: "",
            name: tpl.routine.name,
            cron: tpl.routine.cron,
            target: tpl.installed_channel,
            task: tpl.routine.task,
            enabled: false,
            budget_usd: tpl.routine.budget_usd ?? null,
          });
          showToast(`Added paused routine “${tpl.routine.name}” in Settings, Routines.`);
          return;
        }
        await applyLibraryTemplate(rtBtn.dataset.libRoutine, { installRoutine: true });
      }).catch((e) => showToast(e.message, true));
    } else if (copyBtn) {
      const tpl = templateById(copyBtn.dataset.libCopy);
      if (!tpl) return;
      const { installed, installed_channel, ...clean } = tpl;
      navigator.clipboard
        .writeText(JSON.stringify(clean, null, 2))
        .then(() => showToast("Template JSON copied"))
        .catch(() => showToast("Copying needs a secure page: localhost or HTTPS.", true));
    } else if (dupBtn) {
      const tpl = templateById(dupBtn.dataset.libDup);
      if (tpl) openLibraryEditor(tpl, tpl.kind, true);
    } else if (editBtn) {
      const tpl = templateById(editBtn.dataset.libEdit);
      if (tpl) openLibraryEditor(tpl, tpl.kind, false);
    } else if (delBtn) {
      const tpl = templateById(delBtn.dataset.libDelete);
      if (!tpl) return;
      openConfirmDialog(
        `Remove ${tpl.title}?`,
        "The saved template leaves your library. Agents and teams already added stay in their folders.",
        "Remove template",
        async () => {
          state.library = await api(`/api/library/${encodeURIComponent(tpl.id)}`, { method: "DELETE" });
          await refreshState();
          renderLibrary();
          showToast(`Removed ${tpl.title}`);
        }
      );
    }
  });
  on("lib-editor-close-btn", "click", () => document.getElementById("library-editor-dialog").close());
  on("lib-editor-cancel-btn", "click", () => document.getElementById("library-editor-dialog").close());
  on("lib-ed-kind", "change", syncLibraryEditorKind);
  on("lib-ed-has-routine", "change", (ev) => {
    document.getElementById("lib-ed-routine-fields").hidden = !ev.currentTarget.checked;
  });
  on("lib-wf-add-step-btn", "click", () => {
    const steps = readWorkflowStepRows();
    steps.push({ title: `Step ${steps.length + 1}`, actor: "", instruction: "", mode: "", review: false });
    renderWorkflowStepRows(steps);
  });
  on("lib-wf-steps", "click", (ev) => {
    const rm = ev.target.closest("[data-wf-remove]");
    if (!rm) return;
    const steps = readWorkflowStepRows();
    steps.splice(Number(rm.dataset.wfRemove), 1);
    renderWorkflowStepRows(steps);
  });
  on("lib-editor-form", "submit", (ev) => {
    ev.preventDefault();
    saveLibraryEditor();
  });
  initRoam(on);
}

// ---------------------------------------------------------------------------
// Roam: Shared Board (Scribl-style), Call Roam & Plugins
// ---------------------------------------------------------------------------
const roamState = {
  board: { version: 0, title: "Shared Board", items: [] },
  plugins: [],
  tool: "pen",
  color: "#ffffff",
  width: 4,
  zoom: 1,
  undoStack: [],
  redoStack: [],
  draft: null,
  selectedIds: [],
  drag: null,
  target: null,
  activeRunner: null,
  activeSidebarPluginId: null,
};

function pluginUrl(p) {
  const base = `/api/plugins/${encodeURIComponent(p.id)}/files/${encodeURIComponent(p.entry || "index.html")}`;
  if (p.mount === "overlay") {
    const scheme = state.theme === "light" ? "light" : "dark";
    return `${base}?theme=${scheme}`;
  }
  return base;
}

function openPluginPopup(p, mode) {
  const url = pluginUrl(p);
  if (mode === "tab") {
    window.open(url, "_blank", "noopener");
  } else {
    window.open(
      url,
      `saydo-plugin-${p.id}`,
      "width=460,height=680,resizable=yes,scrollbars=yes"
    );
  }
}

function roamRoomContext() {
  const activeAgent = agentById(state.activeChannel);
  if (activeAgent) {
    return { isTeam: false, channelId: activeAgent.id, members: [activeAgent], label: activeAgent.name };
  }
  const activeTeam = teamById(state.activeChannel) || teams()[0];
  const members = teamMembers(activeTeam);
  return {
    isTeam: true,
    channelId: activeTeam?.id || defaultTeamId(),
    members,
    label: activeTeam?.name || "Team",
  };
}

function activeActorsForChannel(channelId) {
  const active = new Set();
  const working = new Set(state.app?.working || []);
  if (working.has(channelId)) {
    const steps = state.liveProgress.get(channelId) || [];
    for (const s of steps) {
      if (s.actor) active.add(String(s.actor).toLowerCase());
    }
  }
  return active;
}

async function openRoamDialog(opts = {}) {
  const dlg = document.getElementById("roam-dialog");
  if (!dlg) return;
  const ctx = roamRoomContext();
  if (ctx.members.length === 1) {
    roamState.target = ctx.members[0].id;
  } else if (!roamState.target || (roamState.target !== "all" && !ctx.members.some((m) => m.id === roamState.target))) {
    roamState.target = ctx.isTeam ? "all" : (ctx.members[0]?.id || "all");
  }
  if (opts.openPlugins) {
    const drawer = document.getElementById("roam-plugins-drawer");
    if (drawer) drawer.hidden = false;
    document.getElementById("roam-plugins-toggle")?.setAttribute("aria-expanded", "true");
  }
  if (!dlg.open) dlg.showModal();
  resizeRoamCanvas();
  await Promise.all([loadRoamBoard(), loadRoamPlugins()]);
  renderRoamRoster();
}

async function loadRoamBoard() {
  const res = await fetch("/api/board");
  if (!res.ok) return;
  roamState.board = await res.json();
  document.getElementById("roam-board-title").textContent = roamState.board.title || "Shared Board";
  renderRoamBoard();
}

async function loadRoamPlugins() {
  const res = await fetch("/api/plugins");
  if (!res.ok) return;
  roamState.plugins = await res.json();
  const pendingCount = roamState.plugins.filter((p) => !p.approved).length;
  const railBadge = document.getElementById("nav-plugins-count");
  if (railBadge) {
    railBadge.hidden = pendingCount === 0;
    railBadge.textContent = pendingCount ? String(pendingCount) : "";
  }
  const statPlugins = document.getElementById("stat-plugins");
  if (statPlugins) {
    const onCount = roamState.plugins.filter((p) => p.approved && p.enabled).length;
    statPlugins.textContent = onCount ? `${onCount} active` : `${roamState.plugins.length} installed`;
  }
  syncExtensions();
  renderRoamPlugins();
  renderRoamRoster();
}

function syncExtensions() {
  const host = document.getElementById("saydo-extensions-host");
  const sidebarEl = document.getElementById("plugin-sidebar");
  const shell = document.getElementById("app-shell");
  if (!host) return;
  const theme = state.theme === "light" ? "light" : "dark";
  const active = (roamState.plugins || []).filter(
    (p) => p.approved && p.enabled && (p.mount === "overlay" || p.mount === "widget" || p.mount === "sidebar")
  );
  const overlays = active.filter((p) => p.mount === "overlay");
  const widgets = active.filter((p) => p.mount === "widget");
  const sidebars = active.filter((p) => p.mount === "sidebar");

  // 1. Real transparent overlays over the Saydo UI (matching color-scheme prevents white box in Chromium).
  const overlayKey = `${theme}|` + overlays.map((p) => `${p.id}:${p.updated_at_ms}`).join("|");
  let overlayWrap = host.querySelector("[data-ext-layer='overlays']");
  if (!overlayWrap) {
    overlayWrap = document.createElement("div");
    overlayWrap.dataset.extLayer = "overlays";
    host.appendChild(overlayWrap);
  }
  if (overlayWrap.dataset.extKey !== overlayKey) {
    overlayWrap.dataset.extKey = overlayKey;
    overlayWrap.innerHTML = overlays
      .map((p) => `<iframe class="saydo-ext-overlay" data-ext-id="${escapeHtml(p.id)}" src="${pluginUrl(p)}" sandbox="allow-scripts" title="${escapeHtml(p.title || p.id)}" aria-hidden="true"></iframe>`)
      .join("");
  }

  // 2. Floating corner widgets.
  const widgetKey = widgets.map((p) => `${p.id}:${p.updated_at_ms}`).join("|");
  let widgetWrap = host.querySelector(".saydo-ext-widgets");
  if (!widgetWrap) {
    widgetWrap = document.createElement("div");
    widgetWrap.className = "saydo-ext-widgets";
    host.appendChild(widgetWrap);
  }
  if (widgetWrap.dataset.extKey !== widgetKey) {
    widgetWrap.dataset.extKey = widgetKey;
    widgetWrap.innerHTML = widgets
      .map((p) => `<div class="saydo-ext-widget" data-ext-widget="${escapeHtml(p.id)}">
        <div class="saydo-ext-widget-head">
          <strong>${escapeHtml(p.title || p.id)}</strong>
          <div class="roam-bar-group">
            <button type="button" class="roam-pill" data-ext-collapse="${escapeHtml(p.id)}" title="Collapse/expand">−</button>
            <button type="button" class="roam-pill" data-ext-tab="${escapeHtml(p.id)}" title="Open in new tab">Tab</button>
            <button type="button" class="roam-pill" data-ext-win="${escapeHtml(p.id)}" title="Open in window">Win</button>
            <button type="button" class="roam-pill" data-ext-disable="${escapeHtml(p.id)}" title="Disable extension">×</button>
          </div>
        </div>
        <iframe class="saydo-ext-widget-frame" src="${pluginUrl(p)}" sandbox="allow-scripts allow-same-origin allow-downloads allow-popups" title="${escapeHtml(p.title || p.id)}"></iframe>
      </div>`)
      .join("");
  }

  // 3. Docked right-hand plugin sidebar (e.g. CodeBurn).
  if (sidebarEl && shell) {
    shell.classList.toggle("has-plugin-sidebar", sidebars.length > 0);
    sidebarEl.hidden = sidebars.length === 0;
    if (!sidebars.length) {
      sidebarEl.dataset.extKey = "";
      sidebarEl.innerHTML = "";
      roamState.activeSidebarPluginId = null;
    } else {
      if (!sidebars.some((p) => p.id === roamState.activeSidebarPluginId)) {
        roamState.activeSidebarPluginId = sidebars[0].id;
      }
      const current = sidebars.find((p) => p.id === roamState.activeSidebarPluginId) || sidebars[0];
      const sbKey = `${current.id}:${current.updated_at_ms}|` + sidebars.map((p) => p.id).join(",");
      if (sidebarEl.dataset.extKey !== sbKey) {
        sidebarEl.dataset.extKey = sbKey;
        const tabs = sidebars.length > 1
          ? `<div class="plugin-sidebar-tabs">${sidebars
              .map((p) => `<button type="button" class="plugin-sidebar-tab${p.id === current.id ? " is-active" : ""}" data-sb-plugin="${escapeHtml(p.id)}">${escapeHtml(p.title || p.id)}</button>`)
              .join("")}</div>`
          : "";
        sidebarEl.innerHTML = `<div class="plugin-sidebar-head">
            <strong>${escapeHtml(current.title || current.id)}</strong>
            <div class="roam-bar-group">
              <button type="button" class="roam-pill" data-ext-tab="${escapeHtml(current.id)}" title="Open in new tab">Tab</button>
              <button type="button" class="roam-pill" data-ext-win="${escapeHtml(current.id)}" title="Open in window">Win</button>
              <button type="button" class="roam-pill" data-ext-disable="${escapeHtml(current.id)}" title="Disable sidebar plugin">×</button>
            </div>
          </div>${tabs}
          <iframe class="plugin-sidebar-frame" src="${pluginUrl(current)}" sandbox="allow-scripts allow-same-origin allow-downloads allow-popups" title="${escapeHtml(current.title || current.id)}"></iframe>`;
      }
    }
  }
}

function renderRoamRoster() {
  const el = document.getElementById("roam-participants");
  const approvalsEl = document.getElementById("roam-approvals");
  const callBtn = document.getElementById("roam-call-btn");
  if (!el) return;
  const voiceOn = document.getElementById("voice-row")?.dataset.voice && document.getElementById("voice-row").dataset.voice !== "off";
  if (callBtn) {
    callBtn.classList.toggle("is-live", Boolean(voiceOn));
    callBtn.textContent = voiceOn ? "End Call" : "Call Roam";
  }
  const ctx = roamRoomContext();
  if (ctx.members.length === 1) {
    roamState.target = ctx.members[0].id;
  } else if (!roamState.target || (roamState.target !== "all" && !ctx.members.some((m) => m.id === roamState.target))) {
    roamState.target = ctx.isTeam ? "all" : (ctx.members[0]?.id || "all");
  }

  const working = new Set(state.app?.working || []);
  const teamActive = activeActorsForChannel(ctx.channelId);
  const chips = [
    `<span class="roam-chip is-human"><span class="roam-dot"></span>You · Approver</span>`,
  ];
  if (ctx.isTeam && ctx.members.length > 1) {
    chips.push(
      `<button type="button" class="roam-chip${roamState.target === "all" ? " is-selected" : ""}" data-roam-target="all" title="Ask all agents in ${escapeHtml(ctx.label)}">All (${ctx.members.length})</button>`
    );
  }
  for (const a of ctx.members) {
    const active =
      working.has(a.id) ||
      teamActive.has(a.id.toLowerCase()) ||
      teamActive.has((a.name || "").toLowerCase());
    const selected = roamState.target === a.id;
    chips.push(
      `<button type="button" class="roam-chip${active ? " is-active" : ""}${selected ? " is-selected" : ""}" data-roam-target="${escapeHtml(a.id)}" title="Target ${escapeHtml(a.name)} for Board &amp; Plugins"><span class="roam-dot"></span>${escapeHtml(a.name)}${active ? " · live" : ""}</button>`
    );
  }
  el.innerHTML = chips.join("");

  const targetAgent = roamState.target && roamState.target !== "all" ? ctx.members.find((m) => m.id === roamState.target) : null;
  const promptInput = document.getElementById("roam-plugin-prompt");
  if (promptInput) {
    promptInput.placeholder = targetAgent
      ? `Ask ${targetAgent.name} to build a plugin…`
      : `Ask ${ctx.label} to build a plugin…`;
  }
  const drawBtn = document.getElementById("roam-team-draw-btn");
  if (drawBtn) {
    drawBtn.textContent = targetAgent ? `Ask ${targetAgent.name} to Draw` : "Ask Team to Draw";
  }

  if (approvalsEl) {
    const pendingPlugins = roamState.plugins.filter((p) => !p.approved);
    const pendingPlans = state.app?.plans_waiting || [];
    const btns = [];
    for (const p of pendingPlugins) {
      btns.push(`<button type="button" class="roam-approve-pill" data-roam-approve-plugin="${escapeHtml(p.id)}">Approve: ${escapeHtml(p.title)}</button>`);
    }
    if (pendingPlans.length) {
      btns.push(`<button type="button" class="roam-approve-pill" data-roam-open-plan="${escapeHtml(pendingPlans[0])}">${pendingPlans.length} plan waiting</button>`);
    }
    approvalsEl.innerHTML = btns.join("");
  }
}

function renderRoamPlugins() {
  const list = document.getElementById("roam-plugins-list");
  if (!list) return;
  if (!roamState.plugins.length) {
    list.innerHTML = `<p class="roam-muted">No plugins yet. Click <strong>Examples</strong> or ask an agent to build one above.</p>`;
    return;
  }
  list.innerHTML = roamState.plugins
    .map((p) => {
      const badge = !p.approved
        ? `<span class="roam-badge roam-badge-wait">Needs approval</span>`
        : p.enabled
          ? `<span class="roam-badge roam-badge-ok">Enabled</span>`
          : `<span class="roam-badge roam-badge-ok">Approved</span>`;
      const mountTag = `<span class="roam-mount">${escapeHtml(p.mount || "panel")}</span>`;
      const collabs = (p.collaborators || []).join(", ") || p.created_by;
      const canEnable = p.mount === "overlay" || p.mount === "widget" || p.mount === "sidebar";
      return `<div class="roam-plugin-card">
        <div class="roam-plugin-card-head"><strong>${escapeHtml(p.title || p.id)}</strong><div class="roam-bar-group">${mountTag}${badge}</div></div>
        <div class="roam-muted">${escapeHtml(p.description || "Saydo plugin")} · by ${escapeHtml(collabs)}</div>
        <div class="roam-plugin-actions">
          ${p.approved
            ? `<button type="button" class="roam-pill roam-pill-accent" data-plugin-open="${escapeHtml(p.id)}">Open</button>
               <button type="button" class="roam-pill" data-plugin-tab="${escapeHtml(p.id)}" title="Open in new browser tab">Tab</button>
               <button type="button" class="roam-pill" data-plugin-win="${escapeHtml(p.id)}" title="Open in separate window">Window</button>
               ${canEnable ? `<button type="button" class="roam-pill${p.enabled ? " roam-pill-on" : ""}" data-plugin-toggle="${escapeHtml(p.id)}" data-plugin-next="${p.enabled ? "0" : "1"}">${p.enabled ? "Disable" : "Enable"}</button>` : ""}
               <button type="button" class="roam-pill" data-plugin-revoke="${escapeHtml(p.id)}">Revoke</button>`
            : `<button type="button" class="roam-pill roam-pill-accent" data-plugin-approve="${escapeHtml(p.id)}">Approve</button>`}
          <button type="button" class="roam-pill" data-plugin-save-lib="${escapeHtml(p.id)}" title="Save plugin as a reusable Library template">Save</button>
          <a class="roam-pill" href="/api/plugins/${encodeURIComponent(p.id)}/export" download="${escapeHtml(p.id)}.saydo-plugin.json" style="text-decoration:none" title="Download plugin JSON to share">Download</a>
          <button type="button" class="roam-pill" data-plugin-delete="${escapeHtml(p.id)}">Delete</button>
        </div>
      </div>`;
    })
    .join("");
}

function resizeRoamCanvas() {
  const canvas = document.getElementById("roam-canvas");
  if (!canvas) return;
  const rect = canvas.parentElement.getBoundingClientRect();
  const dpr = window.devicePixelRatio || 1;
  canvas.width = Math.max(1, Math.floor(rect.width * dpr));
  canvas.height = Math.max(1, Math.floor(rect.height * dpr));
  renderRoamBoard();
}

function drawRoamItem(ctx, item) {
  ctx.save();
  ctx.strokeStyle = item.color || "#ffffff";
  ctx.fillStyle = item.color || "#ffffff";
  ctx.lineWidth = item.width || 3;
  ctx.lineCap = "round";
  ctx.lineJoin = "round";
  let labelPt = null;

  if (item.kind === "stroke" && Array.isArray(item.points) && item.points.length) {
    ctx.beginPath();
    ctx.moveTo(item.points[0][0], item.points[0][1]);
    for (let i = 1; i < item.points.length; i++) ctx.lineTo(item.points[i][0], item.points[i][1]);
    ctx.stroke();
    labelPt = item.points[0];
  } else if (item.kind === "circle") {
    const x = item.x ?? 200, y = item.y ?? 200, r = item.r ?? 40;
    ctx.beginPath();
    ctx.arc(x, y, Math.max(4, r), 0, Math.PI * 2);
    ctx.stroke();
    if (item.text) {
      ctx.font = "600 22px system-ui, sans-serif";
      ctx.textAlign = "center";
      ctx.textBaseline = "middle";
      ctx.fillText(item.text, x, y);
    }
    labelPt = [x + r + 4, y - r];
  } else if (item.kind === "rect") {
    const x = item.x ?? 100, y = item.y ?? 100, w = item.w ?? 120, h = item.h ?? 70;
    ctx.strokeRect(x, y, w, h);
    if (item.text) {
      ctx.font = "500 15px system-ui, sans-serif";
      ctx.textAlign = "center";
      ctx.textBaseline = "middle";
      ctx.fillText(item.text, x + w / 2, y + h / 2);
    }
    labelPt = [x, y - 6];
  } else if (item.kind === "arrow") {
    const x1 = item.x ?? 100, y1 = item.y ?? 100, x2 = item.x2 ?? 200, y2 = item.y2 ?? 200;
    ctx.beginPath();
    ctx.moveTo(x1, y1);
    ctx.lineTo(x2, y2);
    ctx.stroke();
    const ang = Math.atan2(y2 - y1, x2 - x1);
    const head = 12;
    ctx.beginPath();
    ctx.moveTo(x2, y2);
    ctx.lineTo(x2 - head * Math.cos(ang - 0.5), y2 - head * Math.sin(ang - 0.5));
    ctx.moveTo(x2, y2);
    ctx.lineTo(x2 - head * Math.cos(ang + 0.5), y2 - head * Math.sin(ang + 0.5));
    ctx.stroke();
    labelPt = [(x1 + x2) / 2, (y1 + y2) / 2 - 8];
  } else if (item.kind === "text" && item.text) {
    const x = item.x ?? 120, y = item.y ?? 120;
    ctx.font = "500 18px system-ui, sans-serif";
    ctx.fillText(item.text, x, y);
    labelPt = [x, y - 18];
  }

  ctx.restore();
}

function roamItemBounds(item) {
  if (item.kind === "rect") {
    const x = item.x ?? 100, y = item.y ?? 100, w = item.w ?? 120, h = item.h ?? 70;
    return { x: Math.min(x, x + w), y: Math.min(y, y + h), w: Math.abs(w), h: Math.abs(h) };
  }
  if (item.kind === "circle") {
    const x = item.x ?? 200, y = item.y ?? 200, r = Math.max(4, item.r ?? 40);
    return { x: x - r, y: y - r, w: r * 2, h: r * 2 };
  }
  if (item.kind === "arrow") {
    const x1 = item.x ?? 100, y1 = item.y ?? 100, x2 = item.x2 ?? 200, y2 = item.y2 ?? 200;
    return {
      x: Math.min(x1, x2) - 6,
      y: Math.min(y1, y2) - 6,
      w: Math.max(12, Math.abs(x2 - x1) + 12),
      h: Math.max(12, Math.abs(y2 - y1) + 12),
    };
  }
  if (item.kind === "text") {
    const x = item.x ?? 120, y = item.y ?? 120;
    const w = Math.max(40, (item.text || "").length * 10.5);
    return { x: x - 4, y: y - 18, w: w + 8, h: 26 };
  }
  if (item.kind === "stroke" && Array.isArray(item.points) && item.points.length) {
    let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
    for (const [px, py] of item.points) {
      if (px < minX) minX = px;
      if (py < minY) minY = py;
      if (px > maxX) maxX = px;
      if (py > maxY) maxY = py;
    }
    return { x: minX - 6, y: minY - 6, w: Math.max(12, maxX - minX + 12), h: Math.max(12, maxY - minY + 12) };
  }
  return null;
}

function pointSegDist(px, py, x1, y1, x2, y2) {
  const dx = x2 - x1, dy = y2 - y1;
  const lenSq = dx * dx + dy * dy;
  if (lenSq < 1e-6) return Math.hypot(px - x1, py - y1);
  const t = Math.max(0, Math.min(1, ((px - x1) * dx + (py - y1) * dy) / lenSq));
  return Math.hypot(px - (x1 + t * dx), py - (y1 + t * dy));
}

function hitTestRoamItem(items, x, y) {
  for (let i = items.length - 1; i >= 0; i--) {
    const it = items[i];
    if (it.kind === "arrow") {
      if (pointSegDist(x, y, it.x ?? 100, it.y ?? 100, it.x2 ?? 200, it.y2 ?? 200) <= 10) return it;
      continue;
    }
    if (it.kind === "stroke" && Array.isArray(it.points)) {
      for (let j = 1; j < it.points.length; j++) {
        if (pointSegDist(x, y, it.points[j - 1][0], it.points[j - 1][1], it.points[j][0], it.points[j][1]) <= 10) {
          return it;
        }
      }
      continue;
    }
    const b = roamItemBounds(it);
    if (b && x >= b.x - 4 && x <= b.x + b.w + 4 && y >= b.y - 4 && y <= b.y + b.h + 4) {
      return it;
    }
  }
  return null;
}

function moveRoamItem(it, dx, dy) {
  if (it.kind === "stroke" && Array.isArray(it.points)) {
    it.points = it.points.map(([px, py]) => [px + dx, py + dy]);
  } else if (it.kind === "arrow") {
    it.x = (it.x ?? 100) + dx;
    it.y = (it.y ?? 100) + dy;
    it.x2 = (it.x2 ?? 200) + dx;
    it.y2 = (it.y2 ?? 200) + dy;
  } else {
    it.x = (it.x ?? 100) + dx;
    it.y = (it.y ?? 100) + dy;
  }
}

function renderRoamBoard() {
  const canvas = document.getElementById("roam-canvas");
  if (!canvas) return;
  const ctx = canvas.getContext("2d");
  const dpr = window.devicePixelRatio || 1;
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, canvas.width / dpr, canvas.height / dpr);
  ctx.save();
  ctx.scale(roamState.zoom, roamState.zoom);
  const items = roamState.board.items || [];
  for (const item of items) drawRoamItem(ctx, item);
  if (roamState.draft) drawRoamItem(ctx, roamState.draft);

  // Draw selection frame + bottom-right resize handle for selected items.
  const selected = items.filter((it) => roamState.selectedIds.includes(it.id));
  for (const it of selected) {
    const b = roamItemBounds(it);
    if (!b) continue;
    ctx.save();
    ctx.strokeStyle = "#60a5fa";
    ctx.lineWidth = 1.5 / roamState.zoom;
    ctx.setLineDash([5 / roamState.zoom, 4 / roamState.zoom]);
    ctx.strokeRect(b.x - 4, b.y - 4, b.w + 8, b.h + 8);
    ctx.setLineDash([]);
    if (selected.length === 1 && (it.kind === "rect" || it.kind === "circle")) {
      const hs = 8 / roamState.zoom;
      ctx.fillStyle = "#60a5fa";
      ctx.fillRect(b.x + b.w + 4 - hs / 2, b.y + b.h + 4 - hs / 2, hs, hs);
    }
    ctx.restore();
  }
  ctx.restore();

  // Show a single quiet contributor legend in the bottom-left instead of cluttering every item.
  const authors = [];
  for (const item of items) {
    if (item.author && item.author !== "human" && !authors.includes(item.author)) {
      authors.push(item.author);
    }
  }
  if (authors.length) {
    const label = `Drawn by: ${authors.join(", ")}`;
    ctx.save();
    ctx.font = "500 11px system-ui, sans-serif";
    const padX = 10;
    const textW = ctx.measureText(label).width;
    const w = textW + padX * 2;
    const h = 24;
    const x = 16;
    const y = canvas.height / dpr - h - 18;
    ctx.fillStyle = "rgba(15, 23, 42, 0.78)";
    ctx.strokeStyle = "rgba(148, 163, 184, 0.25)";
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.roundRect(x, y, w, h, 8);
    ctx.fill();
    ctx.stroke();
    ctx.fillStyle = "rgba(148, 163, 184, 0.92)";
    ctx.textBaseline = "middle";
    ctx.fillText(label, x + padX, y + h / 2);
    ctx.restore();
  }
}

function initRoam(on) {
  const dlg = document.getElementById("roam-dialog");
  const canvas = document.getElementById("roam-canvas");
  if (!dlg || !canvas) return;

  on("roam-close-btn", "click", () => dlg.close());
  on("roam-call-btn", "click", () => {
    document.getElementById("voice-btn")?.click();
    setTimeout(renderRoamRoster, 150);
  });
  on("roam-plugins-toggle", "click", () => {
    const drawer = document.getElementById("roam-plugins-drawer");
    drawer.hidden = !drawer.hidden;
    document.getElementById("roam-plugins-toggle").setAttribute("aria-expanded", String(!drawer.hidden));
  });
  on("roam-plugin-runner-close", "click", () => {
    roamState.activeRunner = null;
    document.getElementById("roam-plugin-runner").hidden = true;
    document.getElementById("roam-plugin-frame").src = "about:blank";
  });
  on("roam-plugin-open-tab", "click", () => {
    if (roamState.activeRunner) openPluginPopup(roamState.activeRunner, "tab");
  });
  on("roam-plugin-open-window", "click", () => {
    if (roamState.activeRunner) openPluginPopup(roamState.activeRunner, "window");
  });
  on("roam-plugins-upload-btn", "click", () => {
    document.getElementById("roam-plugins-upload-input")?.click();
  });
  on("roam-plugins-upload-input", "change", async (ev) => {
    const file = ev.target.files?.[0];
    ev.target.value = "";
    if (!file) return;
    try {
      const json = JSON.parse(await file.text());
      const manifest = await post("/api/plugins/import", json);
      await loadRoamPlugins();
      showToast(`Uploaded “${manifest.title || manifest.id}” — approve it before enabling`);
    } catch (err) {
      showToast(`Upload failed: ${err.message}`, true);
    }
  });
  on("roam-plugins-library-btn", "click", () => {
    dlg.close();
    openLibraryDialog("plugin");
  });
  on("roam-plugins-examples-btn", "click", async () => {
    const res = await post("/api/plugins/examples", {});
    await loadRoamPlugins();
    showToast(res.added ? `Added ${res.added} example plugin(s)` : "Example plugins already installed");
  });
  on("roam-export-btn", "click", () => {
    const a = document.createElement("a");
    a.href = canvas.toDataURL("image/png");
    a.download = "saydo-roam-board.png";
    a.click();
  });
  on("roam-zoom-in", "click", () => {
    roamState.zoom = Math.min(2.5, +(roamState.zoom + 0.15).toFixed(2));
    document.getElementById("roam-zoom-label").textContent = `${Math.round(roamState.zoom * 100)}%`;
    renderRoamBoard();
  });
  on("roam-zoom-out", "click", () => {
    roamState.zoom = Math.max(0.5, +(roamState.zoom - 0.15).toFixed(2));
    document.getElementById("roam-zoom-label").textContent = `${Math.round(roamState.zoom * 100)}%`;
    renderRoamBoard();
  });
  on("roam-undo-btn", "click", async () => {
    const items = roamState.board.items || [];
    if (!items.length) return;
    const popped = items[items.length - 1];
    roamState.redoStack.push(popped);
    roamState.board = await post("/api/board", { action: "replace", items: items.slice(0, -1) });
    renderRoamBoard();
  });
  on("roam-redo-btn", "click", async () => {
    const item = roamState.redoStack.pop();
    if (!item) return;
    roamState.board = await post("/api/board", { action: "append", items: [item] });
    renderRoamBoard();
  });
  on("roam-clear-btn", "click", async () => {
    roamState.redoStack = [];
    roamState.board = await post("/api/board", { action: "clear" });
    renderRoamBoard();
  });
  on("roam-team-draw-btn", "click", () => {
    const ctx = roamRoomContext();
    const single = roamState.target && roamState.target !== "all" ? ctx.members.find((m) => m.id === roamState.target) : null;
    const prompt = window.prompt(
      single ? `What should ${single.name} draw on the shared board?` : "What should the team draw together on the shared board?",
      "Draw a simple architecture diagram using the board tool."
    );
    if (!prompt) return;
    if (single) {
      sendMessage(`Use the \`board\` tool to draw on the shared board: ${prompt}`, {
        channel: single.id,
        plan: false,
        review: false,
      });
      showToast(`Asked ${single.name} to draw on the shared board`);
    } else {
      sendMessage(
        `@all Collaborate on the shared board for: ${prompt} — Follow your role: read-only agents (Advisor, Researcher) only read the board and reply with review/suggestions; Coordinator outlines the layout without redrawing the full diagram; Architect draws the core architecture cleanly (x: 80..760, y: 80..420); other co-workers who add details should call \`board.read\` first and place additions in free space without overlapping existing boxes.`,
        {
          channel: ctx.channelId,
          plan: false,
          review: false,
        }
      );
      showToast("Asked the team to collaborate on the shared board");
    }
  });
  on("roam-plugin-ask-form", "submit", (ev) => {
    ev.preventDefault();
    const input = document.getElementById("roam-plugin-prompt");
    const desc = input.value.trim();
    if (!desc) return;
    input.value = "";
    const ctx = roamRoomContext();
    const single = roamState.target && roamState.target !== "all" ? ctx.members.find((m) => m.id === roamState.target) : null;
    const guidance = "Build a real Saydo plugin using the `plugins` tool (do NOT simulate fake chat boxes or hardcode fake data; fetch live data from /api/ledger or /api/state; set mount='sidebar' for docked right-hand dashboards/tools like CodeBurn, mount='widget' for compact floating cards, or mount='overlay' with `background: transparent` and `color-scheme: light` for real transparent UI overlays).";
    if (single) {
      sendMessage(`${guidance} Request: ${desc}`, {
        channel: single.id,
        plan: false,
        review: false,
      });
      showToast(`Asked ${single.name} to build the plugin (will wait for your approval)`);
    } else {
      sendMessage(`@all ${guidance} Request: ${desc}`, {
        channel: ctx.channelId,
        plan: false,
        review: false,
      });
      showToast(`Asked ${ctx.label} to build the plugin (will wait for your approval)`);
    }
  });

  const handleExtClick = async (ev) => {
    const sbTab = ev.target.closest("[data-sb-plugin]");
    if (sbTab) {
      roamState.activeSidebarPluginId = sbTab.dataset.sbPlugin;
      syncExtensions();
      return;
    }
    const col = ev.target.closest("[data-ext-collapse]");
    if (col) {
      col.closest(".saydo-ext-widget")?.classList.toggle("is-collapsed");
      return;
    }
    const tab = ev.target.closest("[data-ext-tab]");
    if (tab) {
      const p = roamState.plugins.find((x) => x.id === tab.dataset.extTab);
      if (p) openPluginPopup(p, "tab");
      return;
    }
    const win = ev.target.closest("[data-ext-win]");
    if (win) {
      const p = roamState.plugins.find((x) => x.id === win.dataset.extWin);
      if (p) openPluginPopup(p, "window");
      return;
    }
    const dis = ev.target.closest("[data-ext-disable]");
    if (dis) {
      await post(`/api/plugins/${encodeURIComponent(dis.dataset.extDisable)}/enable`, { enabled: false });
      await loadRoamPlugins();
    }
  };
  document.getElementById("saydo-extensions-host")?.addEventListener("click", handleExtClick);
  document.getElementById("plugin-sidebar")?.addEventListener("click", handleExtClick);

  dlg.addEventListener("click", async (ev) => {
    const tgt = ev.target.closest("[data-roam-target]");
    if (tgt) {
      roamState.target = tgt.dataset.roamTarget;
      renderRoamRoster();
      return;
    }
    const sw = ev.target.closest("[data-color]");
    if (sw) {
      roamState.color = sw.dataset.color;
      dlg.querySelectorAll(".roam-swatch").forEach((b) => b.classList.toggle("is-active", b === sw));
      if (roamState.selectedIds.length) {
        const items = roamState.board.items || [];
        let changed = false;
        for (const it of items) {
          if (roamState.selectedIds.includes(it.id)) {
            it.color = roamState.color;
            changed = true;
          }
        }
        if (changed) {
          roamState.board = await post("/api/board", { action: "replace", items });
          renderRoamBoard();
        }
      }
      return;
    }
    const wb = ev.target.closest("[data-width]");
    if (wb) {
      roamState.width = Number(wb.dataset.width);
      dlg.querySelectorAll(".roam-wbtn").forEach((b) => b.classList.toggle("is-active", b === wb));
      if (roamState.selectedIds.length) {
        const items = roamState.board.items || [];
        let changed = false;
        for (const it of items) {
          if (roamState.selectedIds.includes(it.id)) {
            it.width = roamState.width;
            changed = true;
          }
        }
        if (changed) {
          roamState.board = await post("/api/board", { action: "replace", items });
          renderRoamBoard();
        }
      }
      return;
    }
    const tb = ev.target.closest("[data-roam-tool]");
    if (tb) {
      roamState.tool = tb.dataset.roamTool;
      if (roamState.tool !== "select") roamState.selectedIds = [];
      canvas.style.cursor = roamState.tool === "select" ? "default" : "crosshair";
      dlg.querySelectorAll("[data-roam-tool]").forEach((b) => b.classList.toggle("is-active", b === tb));
      renderRoamBoard();
      return;
    }
    const appr = ev.target.closest("[data-plugin-approve], [data-roam-approve-plugin]");
    if (appr) {
      const id = appr.dataset.pluginApprove || appr.dataset.roamApprovePlugin;
      await post(`/api/plugins/${encodeURIComponent(id)}/approve`, { approved: true });
      await loadRoamPlugins();
      showToast(`Approved plugin ${id}`);
      return;
    }
    const rev = ev.target.closest("[data-plugin-revoke]");
    if (rev) {
      const id = rev.dataset.pluginRevoke;
      await post(`/api/plugins/${encodeURIComponent(id)}/approve`, { approved: false });
      await loadRoamPlugins();
      return;
    }
    const op = ev.target.closest("[data-plugin-open]");
    if (op) {
      const p = roamState.plugins.find((x) => x.id === op.dataset.pluginOpen);
      if (!p) return;
      roamState.activeRunner = p;
      document.getElementById("roam-plugin-runner-title").textContent = p.title || p.id;
      document.getElementById("roam-plugin-frame").src = pluginUrl(p);
      document.getElementById("roam-plugin-runner").hidden = false;
      return;
    }
    const tabBtn = ev.target.closest("[data-plugin-tab]");
    if (tabBtn) {
      const p = roamState.plugins.find((x) => x.id === tabBtn.dataset.pluginTab);
      if (p) openPluginPopup(p, "tab");
      return;
    }
    const winBtn = ev.target.closest("[data-plugin-win]");
    if (winBtn) {
      const p = roamState.plugins.find((x) => x.id === winBtn.dataset.pluginWin);
      if (p) openPluginPopup(p, "window");
      return;
    }
    const tog = ev.target.closest("[data-plugin-toggle]");
    if (tog) {
      const next = tog.dataset.pluginNext === "1";
      await post(`/api/plugins/${encodeURIComponent(tog.dataset.pluginToggle)}/enable`, { enabled: next });
      await loadRoamPlugins();
      showToast(next ? "Extension enabled in Saydo UI" : "Extension disabled");
      return;
    }
    const saveLib = ev.target.closest("[data-plugin-save-lib]");
    if (saveLib) {
      if (saveLib.disabled) return;
      try {
        await withBusyButton(saveLib, "Saving…", async () => {
          state.library = await post(`/api/library/from-plugin/${encodeURIComponent(saveLib.dataset.pluginSaveLib)}`, {});
          await refreshState();
          renderLibrary();
        });
        showToast("Saved plugin to Library");
      } catch (err) {
        showToast(err.message, true);
      }
      return;
    }
    const del = ev.target.closest("[data-plugin-delete]");
    if (del) {
      await fetch(`/api/plugins/${encodeURIComponent(del.dataset.pluginDelete)}`, { method: "DELETE" });
      await loadRoamPlugins();
      return;
    }
    const planBtn = ev.target.closest("[data-roam-open-plan]");
    if (planBtn) {
      dlg.close();
      selectChannel(planBtn.dataset.roamOpenPlan);
    }
  });

  const pt = (ev) => {
    const r = canvas.getBoundingClientRect();
    return [(ev.clientX - r.left) / roamState.zoom, (ev.clientY - r.top) / roamState.zoom];
  };
  canvas.addEventListener("pointerdown", async (ev) => {
    const [x, y] = pt(ev);
    const items = roamState.board.items || [];
    if (roamState.tool === "select") {
      // Check resize handle on single selected rect/circle first.
      if (roamState.selectedIds.length === 1) {
        const sel = items.find((it) => it.id === roamState.selectedIds[0]);
        if (sel && (sel.kind === "rect" || sel.kind === "circle")) {
          const b = roamItemBounds(sel);
          if (b && Math.hypot(x - (b.x + b.w + 4), y - (b.y + b.h + 4)) <= 12 / roamState.zoom) {
            canvas.setPointerCapture(ev.pointerId);
            roamState.drag = { mode: "resize", id: sel.id, lastX: x, lastY: y, moved: false };
            return;
          }
        }
      }
      const hit = hitTestRoamItem(items, x, y);
      if (!hit) {
        roamState.selectedIds = [];
        renderRoamBoard();
        return;
      }
      if (ev.shiftKey) {
        if (roamState.selectedIds.includes(hit.id)) {
          roamState.selectedIds = roamState.selectedIds.filter((id) => id !== hit.id);
        } else {
          roamState.selectedIds = [...roamState.selectedIds, hit.id];
        }
      } else if (!roamState.selectedIds.includes(hit.id)) {
        // When selecting a rect, also grab any text labels positioned inside it so boxes + labels move together.
        const group = [hit.id];
        if (hit.kind === "rect") {
          const rb = roamItemBounds(hit);
          for (const other of items) {
            if (other.id !== hit.id && other.kind === "text") {
              const ox = other.x ?? -999, oy = other.y ?? -999;
              if (rb && ox >= rb.x && ox <= rb.x + rb.w && oy >= rb.y && oy <= rb.y + rb.h) {
                group.push(other.id);
              }
            }
          }
        }
        roamState.selectedIds = group;
      }
      canvas.setPointerCapture(ev.pointerId);
      roamState.drag = { mode: "move", ids: [...roamState.selectedIds], lastX: x, lastY: y, moved: false };
      renderRoamBoard();
      return;
    }
    if (roamState.tool === "text") {
      const text = window.prompt("Text label:");
      if (!text) return;
      roamState.board = await post("/api/board", {
        action: "append",
        items: [{ kind: "text", x, y, text, color: roamState.color, width: roamState.width }],
      });
      renderRoamBoard();
      return;
    }
    if (roamState.tool === "eraser") {
      const hit = hitTestRoamItem(items, x, y);
      if (hit) {
        const kept = items.filter((it) => it.id !== hit.id);
        roamState.selectedIds = roamState.selectedIds.filter((id) => id !== hit.id);
        roamState.board = await post("/api/board", { action: "replace", items: kept });
        renderRoamBoard();
      }
      return;
    }
    canvas.setPointerCapture(ev.pointerId);
    if (roamState.tool === "pen") {
      roamState.draft = { kind: "stroke", color: roamState.color, width: roamState.width, points: [[x, y]] };
    } else if (roamState.tool === "circle") {
      roamState.draft = { kind: "circle", color: roamState.color, width: roamState.width, x, y, r: 4 };
    } else if (roamState.tool === "arrow") {
      roamState.draft = { kind: "arrow", color: roamState.color, width: roamState.width, x, y, x2: x, y2: y };
    }
    renderRoamBoard();
  });
  canvas.addEventListener("dblclick", async (ev) => {
    if (roamState.tool !== "select") return;
    const [x, y] = pt(ev);
    const items = roamState.board.items || [];
    const hit = hitTestRoamItem(items, x, y);
    if (!hit || !["text", "rect", "circle"].includes(hit.kind)) return;
    const next = window.prompt("Edit label:", hit.text || "");
    if (next === null) return;
    hit.text = next;
    roamState.board = await post("/api/board", { action: "replace", items });
    renderRoamBoard();
  });
  canvas.addEventListener("pointermove", (ev) => {
    const [x, y] = pt(ev);
    if (roamState.drag) {
      const items = roamState.board.items || [];
      const dx = x - roamState.drag.lastX;
      const dy = y - roamState.drag.lastY;
      roamState.drag.lastX = x;
      roamState.drag.lastY = y;
      if (Math.abs(dx) > 0.1 || Math.abs(dy) > 0.1) roamState.drag.moved = true;
      if (roamState.drag.mode === "move") {
        for (const it of items) {
          if (roamState.drag.ids.includes(it.id)) moveRoamItem(it, dx, dy);
        }
      } else if (roamState.drag.mode === "resize") {
        const sel = items.find((it) => it.id === roamState.drag.id);
        if (sel?.kind === "rect") {
          sel.w = Math.max(24, (sel.w ?? 120) + dx);
          sel.h = Math.max(24, (sel.h ?? 70) + dy);
        } else if (sel?.kind === "circle") {
          sel.r = Math.max(12, Math.hypot(x - (sel.x ?? 200), y - (sel.y ?? 200)));
        }
      }
      renderRoamBoard();
      return;
    }
    if (!roamState.draft) return;
    if (roamState.draft.kind === "stroke") {
      roamState.draft.points.push([x, y]);
    } else if (roamState.draft.kind === "circle") {
      roamState.draft.r = Math.hypot(x - roamState.draft.x, y - roamState.draft.y);
    } else if (roamState.draft.kind === "arrow") {
      roamState.draft.x2 = x;
      roamState.draft.y2 = y;
    }
    renderRoamBoard();
  });
  canvas.addEventListener("pointerup", async () => {
    if (roamState.drag) {
      const wasMoved = roamState.drag.moved;
      roamState.drag = null;
      if (wasMoved) {
        roamState.board = await post("/api/board", { action: "replace", items: roamState.board.items || [] });
        renderRoamBoard();
      }
      return;
    }
    if (!roamState.draft) return;
    const item = roamState.draft;
    roamState.draft = null;
    roamState.redoStack = [];
    roamState.board = await post("/api/board", { action: "append", items: [item] });
    renderRoamBoard();
  });
  dlg.addEventListener("keydown", async (ev) => {
    if (["INPUT", "TEXTAREA", "SELECT"].includes(document.activeElement?.tagName)) return;
    if ((ev.key === "v" || ev.key === "V") && !ev.ctrlKey && !ev.metaKey) {
      dlg.querySelector('[data-roam-tool="select"]')?.click();
      return;
    }
    if ((ev.key === "Delete" || ev.key === "Backspace") && roamState.selectedIds.length) {
      ev.preventDefault();
      const kept = (roamState.board.items || []).filter((it) => !roamState.selectedIds.includes(it.id));
      roamState.selectedIds = [];
      roamState.board = await post("/api/board", { action: "replace", items: kept });
      renderRoamBoard();
    }
  });
  window.addEventListener("resize", () => {
    if (dlg.open) resizeRoamCanvas();
  });
}

async function triggerComputerKill() {
  state.voiceStopFn?.();
  try {
    const data = await post("/api/computer/kill", {});
    renderAppState(data);
    showToast("Stopped running tasks and disarmed live desktop control");
  } catch (err) {
    showToast(err.message, true);
  }
}

function applyRouteFromUrl() {
  const params = new URLSearchParams(window.location.search);
  const panel = params.get("panel");
  selectChannel(params.get("channel") || defaultTeamId(), false);
  if (panel && ["agents", "canvas", "map", "activity"].includes(panel)) {
    setWorkspaceDrawer(true, panel, { pushHistory: false });
  } else {
    setWorkspaceDrawer(false, state.activePanel, { pushHistory: false });
  }
}

(async function init() {
  initTheme();
  setDesktopSidebarCollapsed(localStorage.getItem("saydo_sidebar_collapsed") === "1");
  wireEvents();
  try {
    await refreshState();
    applyRouteFromUrl();
    loadRoamPlugins().catch(() => {});
    connectLive();
  } catch (err) {
    showToast(err.message, true);
  }
})();
