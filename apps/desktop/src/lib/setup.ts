/** İlk açılış penceresini başka bir yerden (Genel ayarlar) açmak için (P10). */
const EVENT = "akis:ilk-acilis";

export const openSetup = () => window.dispatchEvent(new Event(EVENT));

export function onOpenSetup(f: () => void) {
  window.addEventListener(EVENT, f);
  return () => window.removeEventListener(EVENT, f);
}
