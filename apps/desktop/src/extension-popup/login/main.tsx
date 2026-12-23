// 「在浏览器里登录」的过渡页的入口（插件里的标签页 popup/login.html#<令牌>）。和工具栏面板一样：界面语言跟插件后台，词表加载好了再画。
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "@/theme.css";
import { loadAndSetLang, parseLang, setCatalogs } from "@/i18n";
import { applyTheme } from "@/lib/theme";
import { inExtension, send, setup } from "../bridge";
import { LoginHandoff } from "./LoginHandoff";
import "./login.css";

applyTheme(null, false);

setCatalogs(import.meta.glob("../../i18n/locales/*/{common,popup}.json", { import: "default" }));

async function pickPrefs() {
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
        <LoginHandoff />
      </StrictMode>,
    ),
  );
