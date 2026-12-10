import { Globe } from "lucide-react";
import { cn } from "@/lib/utils";

/**
 * Tarayıcı logoları (O06): ilk açılış penceresinde ve tarayıcı ayarlarında tanınabilir,
 * hafif vektör simgeler (dış görsel / ağ isteği yok).
 */
export function BrowserLogo({ id, className }: { id: string; className?: string }) {
  const key = id.toLowerCase();
  const cls = cn("size-4 shrink-0", className);

  switch (key) {
    case "chrome":
      return (
        <svg viewBox="0 0 24 24" className={cls} aria-hidden>
          <circle cx="12" cy="12" r="10" fill="#EA4335" />
          <path d="M12 12 L20.66 7 A10 10 0 0 1 12 22 Z" fill="#FBBC05" />
          <path d="M12 12 L12 22 A10 10 0 0 1 3.34 7 Z" fill="#34A853" />
          <circle cx="12" cy="12" r="4.8" fill="#ffffff" />
          <circle cx="12" cy="12" r="3.6" fill="#4285F4" />
        </svg>
      );
    case "chromium":
      return (
        <svg viewBox="0 0 24 24" className={cls} aria-hidden>
          <circle cx="12" cy="12" r="10" fill="#4587F3" />
          <path d="M12 12 L20.66 7 A10 10 0 0 1 12 22 Z" fill="#8AB4F8" />
          <path d="M12 12 L12 22 A10 10 0 0 1 3.34 7 Z" fill="#669DF6" />
          <circle cx="12" cy="12" r="4.8" fill="#ffffff" />
          <circle cx="12" cy="12" r="3.6" fill="#1A73E8" />
        </svg>
      );
    case "safari":
      return (
        <svg viewBox="0 0 24 24" className={cls} aria-hidden>
          <circle cx="12" cy="12" r="10" fill="#1B9CE5" />
          <circle cx="12" cy="12" r="8.4" fill="none" stroke="#ffffff" strokeOpacity="0.45" strokeWidth="1" />
          <polygon points="16.8,7.2 13.6,13.6 10.4,10.4" fill="#FF453A" />
          <polygon points="7.2,16.8 10.4,10.4 13.6,13.6" fill="#ffffff" />
        </svg>
      );
    case "firefox":
      return (
        <svg viewBox="0 0 24 24" className={cls} aria-hidden>
          <circle cx="12" cy="12" r="10" fill="#FF7139" />
          <path d="M18.5 8.5 A7.5 7.5 0 1 1 8.5 5.2 C7.8 8.2 9.5 10 12 10 C10.4 11.2 10.6 13.8 12.6 14.4 C15.2 15.1 18.2 12.2 18.5 8.5 Z" fill="#FFBD4F" />
          <circle cx="12.2" cy="12.4" r="3.8" fill="#592ACB" />
        </svg>
      );
    case "edge":
      return (
        <svg viewBox="0 0 24 24" className={cls} aria-hidden>
          <circle cx="12" cy="12" r="10" fill="#0078D4" />
          <path d="M4.2 14.5 C4.2 8.2 11.2 4.5 16.5 7.5 C19.5 9.2 19.6 13.4 16.2 14.2 C13.5 14.8 11.5 13 11.8 10.6 C8.4 11.4 7.4 15.6 10.2 18.4 C13.2 21.3 18.2 19.8 19.8 17.2 A10 10 0 0 1 4.2 14.5 Z" fill="#35C1F1" />
          <path d="M5.5 16.8 A9.8 9.8 0 0 0 19.2 18.2 C15.6 20.1 9.5 19.8 7.6 16.6 C6.9 15.4 7 13.7 7.8 12.6 C6.1 13.6 5.2 15.2 5.5 16.8 Z" fill="#46D17B" />
        </svg>
      );
    case "brave":
      return (
        <svg viewBox="0 0 24 24" className={cls} aria-hidden>
          <path d="M12 2.4 L19.6 6 L18 16.4 L12 21.6 L6 16.4 L4.4 6 Z" fill="#FB542B" />
          <path d="M12 6.2 L16.2 8.4 L15.2 15 L12 17.8 L8.8 15 L7.8 8.4 Z" fill="#ffffff" />
          <path d="M12 8.5 L14.1 10 L13.4 13.8 L12 15 L10.6 13.8 L9.9 10 Z" fill="#FB542B" />
        </svg>
      );
    case "opera":
      return (
        <svg viewBox="0 0 24 24" className={cls} aria-hidden>
          <circle cx="12" cy="12" r="10" fill="#FF1B2D" />
          <ellipse cx="12" cy="12" rx="4.2" ry="6.6" fill="#ffffff" />
        </svg>
      );
    case "vivaldi":
      return (
        <svg viewBox="0 0 24 24" className={cls} aria-hidden>
          <circle cx="12" cy="12" r="10" fill="#EF3939" />
          <path d="M7.6 8.2 L12 16.8 L16.4 8.2" fill="none" stroke="#ffffff" strokeWidth="2.4" strokeLinecap="round" strokeLinejoin="round" />
        </svg>
      );
    case "arc":
      return (
        <svg viewBox="0 0 24 24" className={cls} aria-hidden>
          <circle cx="12" cy="12" r="10" fill="#5B5BF7" />
          <path d="M6.8 16.2 A6.8 6.8 0 0 1 17.2 16.2" fill="none" stroke="#ffffff" strokeWidth="2.3" strokeLinecap="round" />
          <path d="M9.4 16.2 A3.6 3.6 0 0 1 14.6 16.2" fill="none" stroke="#A5B4FC" strokeWidth="2" strokeLinecap="round" />
        </svg>
      );
    default:
      return <Globe className={cn("size-4 shrink-0 text-muted-foreground", className)} aria-hidden />;
  }
}
