/** The LedgerMind mark: a ledger page with its margin rule. Drawn with currentColor. */
export function BrandMark() {
  return (
    <span className="brand-mark" aria-hidden="true">
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2">
        <path d="M6.5 4v16" strokeLinecap="round" />
        <path d="M11 8h7M11 12h7M11 16h4.5" strokeLinecap="round" />
      </svg>
    </span>
  );
}
