import { StrictMode, useEffect } from "react";
import { createRoot } from "react-dom/client";
import { MotionConfig } from "motion/react";
import { Panel } from "./Panel";
import { TextContextMenu } from "@/components/TextContextMenu";
import { followRender, useLightEffects } from "@/lib/render";
import { startAppearance, useAppearance } from "@/lib/appearance";
import { engine } from "@/lib/engine";
import { startLanguage } from "@/lib/i18n";
import "../index.css";

function Root() {
  // İki kanca da her çizimde çağrılır (kısa devre kanca sırasını bozardı).
  const hafif = useLightEffects();
  const light = useAppearance().reduce_motion || hafif;
  useEffect(followRender, []);
  return (
    <MotionConfig reducedMotion={light ? "always" : "user"}>
      <Panel />
      <TextContextMenu />
    </MotionConfig>
  );
}

await startLanguage(engine.getPreferences);
await startAppearance();
createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <Root />
  </StrictMode>,
);
