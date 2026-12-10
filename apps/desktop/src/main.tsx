import { StrictMode, useEffect } from "react";
import { createRoot } from "react-dom/client";
import { MotionConfig } from "motion/react";
import App from "./App";
import { TextContextMenu } from "@/components/TextContextMenu";
import { startRender, useLightEffects } from "@/lib/render";
import { startAppearance, useAppearance } from "@/lib/appearance";
import { engine } from "@/lib/engine";
import { startLanguage } from "@/lib/i18n";
import "./index.css";

/** Hafif çizim kipinde (P08) Motion canlandırmaları azaltılmış harekete geçer. */
function Root() {
  // İki kanca da her çizimde çağrılır (kısa devre kanca sırasını bozardı).
  const hafif = useLightEffects();
  const light = useAppearance().reduce_motion || hafif;
  // İlk commit: arayüz çizildi, açılış başarılı sayılır.
  useEffect(startRender, []);
  return (
    <MotionConfig reducedMotion={light ? "always" : "user"}>
      <App />
      <TextContextMenu />
    </MotionConfig>
  );
}

// Yazı tipi ve boyutu ilk çizimden önce gelsin (O01); en çok 800 ms beklenir.
await startLanguage(engine.getPreferences);
await startAppearance();
createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <Root />
  </StrictMode>,
);
