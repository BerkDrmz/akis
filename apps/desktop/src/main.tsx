import { StrictMode, useEffect } from "react";
import { createRoot } from "react-dom/client";
import { MotionConfig } from "motion/react";
import App from "./App";
import { startRender, useLightEffects } from "@/lib/render";
import "./index.css";

/** Hafif çizim kipinde (P08) Motion canlandırmaları azaltılmış harekete geçer. */
function Root() {
  const light = useLightEffects();
  // İlk commit: arayüz çizildi, açılış başarılı sayılır.
  useEffect(startRender, []);
  return (
    <MotionConfig reducedMotion={light ? "always" : "user"}>
      <App />
    </MotionConfig>
  );
}

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <Root />
  </StrictMode>,
);
