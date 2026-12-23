// 界面外观（浅色 / 深色 / 跟随系统）：桌面端、登录工具条、插件面板与过渡页共用。
// 在 <html> 上写 data-theme="light" | "dark" 和 color-scheme：affectUI 组件自带 :where(.dark, [data-theme="dark"]) 暗色规则，
// theme.css 也按 :root[data-theme="dark"] 切整套变量。
export type ThemePref = "system" | "light" | "dark";
export type ResolvedTheme = "light" | "dark";

const STORAGE_KEY = "captae3:theme";
const media = typeof matchMedia === "function" ? matchMedia("(prefers-color-scheme: dark)") : null;

let currentPref: ThemePref = "system";
let watching = false;

export function parseTheme(v?: string | null): ThemePref {
  if (v === "light" || v === "dark") return v;
  return "system";
}

export function resolveTheme(pref: ThemePref): ResolvedTheme {
  if (pref === "light" || pref === "dark") return pref;
  return media?.matches ? "dark" : "light";
}

function paint(pref: ThemePref) {
  const resolved = resolveTheme(pref);
  const el = document.documentElement;
  el.dataset.theme = resolved;
  el.style.colorScheme = resolved;
}

function ensureWatch() {
  if (watching || !media) return;
  watching = true;
  media.addEventListener("change", () => {
    if (currentPref === "system") paint("system");
  });
}

/** 立刻应用外观设置，并记住偏好供下次冷启动前首帧使用 */
export function applyTheme(v?: string | null, persist = true): ResolvedTheme {
  currentPref = parseTheme(v);
  ensureWatch();
  paint(currentPref);
  if (persist) {
    try {
      localStorage.setItem(STORAGE_KEY, currentPref);
    } catch {
      // 隐私模式或受限上下文忽略
    }
  }
  return resolveTheme(currentPref);
}

/** 启动快照到达之前先按上次缓存（或跟随系统）上色，避免首帧闪白 */
export function initTheme(fallback?: string | null): ResolvedTheme {
  let saved: string | null = null;
  if (fallback == null) {
    try {
      saved = localStorage.getItem(STORAGE_KEY);
    } catch {
      saved = null;
    }
  }
  return applyTheme(fallback ?? saved, false);
}
