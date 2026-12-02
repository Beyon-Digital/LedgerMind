import { memo } from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";

/**
 * The assistant's markdown. The source is model output, so it is parsed to React
 * elements only: raw HTML is skipped, script-capable URLs are dropped, and
 * external links open in a new tab without an opener.
 */

const SAFE_URL = /^(https?:|mailto:|tel:|#|\/|\.\/|\.\.\/)/i;

/** Drop non-web and script-capable URL schemes (`javascript:`, `data:`, …). */
export function safeUrl(url: string): string {
  const trimmed = url.trim();
  return SAFE_URL.test(trimmed) ? trimmed : "";
}

const COMPONENTS = {
  a: ({ href, children }: React.ComponentProps<"a">) => {
    const safe = href ? safeUrl(href) : "";
    // An untrusted scheme renders as its label, never as a link.
    if (!safe) return <span>{children}</span>;
    const external = /^https?:/i.test(safe);
    return (
      <a href={safe} {...(external ? { target: "_blank", rel: "noopener noreferrer" } : {})}>
        {children}
      </a>
    );
  },
  // A model reply cannot make the browser fetch a URL: images become their text.
  img: ({ alt }: React.ComponentProps<"img">) => <span>{alt}</span>,
};

export const Markdown = memo(function Markdown({ children }: { children: string }) {
  return (
    <div data-slot="markdown">
      <ReactMarkdown
        remarkPlugins={[remarkGfm]}
        skipHtml
        urlTransform={safeUrl}
        components={COMPONENTS}
      >
        {children}
      </ReactMarkdown>
    </div>
  );
});
