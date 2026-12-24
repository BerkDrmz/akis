import large from "../../src-tauri/icons/kaynak/simge.svg?raw";
import small from "../../src-tauri/icons/kaynak/simge-kucuk.svg?raw";

/** macOS kenar payı atılır; simge verilen kutuyu tam doldurur. */
const uri = (svg: string) =>
  `data:image/svg+xml,${encodeURIComponent(svg.replace('viewBox="0 0 1024 1024"', 'viewBox="100 100 824 824"'))}`;
const LARGE = uri(large);
const SMALL = uri(small);

/** Akış simgesi; adın yanında durduğundan ekran okuyucuya söylenmez. */
export function AppIcon({ className, detailed = false }: { className?: string; detailed?: boolean }) {
  return <img src={detailed ? LARGE : SMALL} alt="" draggable={false} className={className} />;
}
