// 工具栏面板的入口：先装好和后台说话的通道（演示构建在普通浏览器里用假后台），再画界面。
// 面板是浏览器自己画的小窗口，打开时不加入场动画（配方 l4）。
// 界面语言由插件后台定（Captae 里选的语言，或者浏览器的界面语言，见 extension/background.js 的 syncLang），词表加载好了再画。
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "@/theme.css";
import { loadAndSetLang, parseLang, setCatalogs } from "@/i18n";
import { applyTheme } from "@/lib/theme";
import { inExtension, send, setup } from "./bridge";
import { Popup } from "./Popup";

// 先按系统主题上色，连上后台后若桌面端显式设了浅色/深色再切过来，不闪白
applyTheme(null, false);

// 只打进插件用得到的两个分册
setCatalogs(import.meta.glob("../i18n/locales/*/{common,popup}.json", { import: "default" }));

async function pickPrefs() {
  // 演示构建：&lang=en&theme=dark 之类
  const qs = new URLSearchParams(location.search);
  const [code, theme] = await Promise.all([
    inExtension ? send<string>({ t: "lang" }).catch(() => null) : Promise.resolve(qs.get("lang") || "zh-CN"),
    inExtension ? send<string>({ t: "theme" }).catch(() => null) : Promise.resolve(qs.get("theme")),
  ]);
  applyTheme(theme, false);
  await loadAndSetLang(parseLang(code) ?? parseLang(navigator.language) ?? "en");
}

setup()
  .then(pickPrefs)
  .catch((e) => console.error(e))
  .finally(() =>
    createRoot(document.getElementById("root")!).render(
      <StrictMode>
        <Popup />
      </StrictMode>,
    ),
  );
