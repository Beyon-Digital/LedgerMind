# AI Elements

Chat patterns from shadcn's AI Elements (<https://ui.shadcn.com/docs/ai-elements>,
Radix variant, MIT), copied into this package and restyled to the shared design
specification tokens (`../tailwind.css`). Differences from upstream:

- classes use only the token theme (no preflight, no arbitrary values);
- buttons come from `../primitives`; icons are Lucide at stroke 1.5;
- no Vercel AI SDK: components are presentational, the app feeds them from its
  own run event stream;
- no shimmer; a running step shows a spinner.

`Trace` is a quiet one-line step; `Tool` is the card for a call whose input and
result a person will want to read.

Web only. Import from `@finops/ui/ai-elements`.
