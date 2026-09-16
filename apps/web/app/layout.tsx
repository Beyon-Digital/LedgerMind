import type { Metadata, Viewport } from "next";
import { Inter, JetBrains_Mono } from "next/font/google";

import "./globals.css";

/**
 * Self-hosted webfonts exposed as CSS variables. The Tailwind `font-sans` and
 * `font-mono` tokens reference these variables (after the literal family
 * names) so the Stripe-like typography is applied across the app.
 */
const inter = Inter({
  subsets: ["latin"],
  display: "swap",
  variable: "--font-inter",
});

const jetbrainsMono = JetBrains_Mono({
  subsets: ["latin"],
  display: "swap",
  variable: "--font-jetbrains-mono",
});

export const metadata: Metadata = {
  title: "Unified FinOps Engine",
  description: "Multi-tenant financial operations platform — frontend foundation.",
};

/**
 * The browser chrome (address bar, PWA surface) follows the auto light/dark
 * theme driven by `prefers-color-scheme` in app/globals.css.
 */
export const viewport: Viewport = {
  themeColor: [
    { media: "(prefers-color-scheme: light)", color: "#F7F9FC" },
    { media: "(prefers-color-scheme: dark)", color: "#0D101C" },
  ],
};

export default function RootLayout({ children }: { children: React.ReactNode }): React.JSX.Element {
  return (
    <html lang="en" className={`${inter.variable} ${jetbrainsMono.variable}`}>
      <body>{children}</body>
    </html>
  );
}
