import { StrictMode, useEffect } from "react";
import { createRoot } from "react-dom/client";
import { MotionConfig } from "motion/react";
import { Panel } from "./Panel";
import { followRender, useLightEffects } from "@/lib/render";
import "../index.css";

function Root() {
  const light = useLightEffects();
  useEffect(followRender, []);
  return (
    <MotionConfig reducedMotion={light ? "always" : "user"}>
      <Panel />
    </MotionConfig>
  );
}

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <Root />
  </StrictMode>,
);
