import { useEffect, useRef, useState, type ReactNode } from "react";

export function Icon({
  children,
  label,
}: {
  children: ReactNode;
  label?: string;
}): React.JSX.Element {
  return (
    <span className="icon" aria-label={label} aria-hidden={!label}>
      {children}
    </span>
  );
}

export function Button({
  children,
  variant = "primary",
  type = "button",
  className = "",
  disabled,
  onClick,
}: {
  children: ReactNode;
  variant?: "primary" | "quiet" | "outline" | "danger";
  type?: "button" | "submit";
  className?: string;
  disabled?: boolean;
  onClick?: () => void;
}): React.JSX.Element {
  return (
    <button
      type={type}
      className={`button button-${variant} ${className}`}
      disabled={disabled}
      onClick={onClick}
    >
      {children}
    </button>
  );
}

export function Badge({
  children,
  tone = "neutral",
}: {
  children: ReactNode;
  tone?: "neutral" | "positive" | "warning" | "danger";
}): React.JSX.Element {
  return <span className={`badge badge-${tone}`}>{children}</span>;
}

export function ResponsiveModal({
  open,
  title,
  description,
  children,
  onClose,
  footer,
}: {
  open: boolean;
  title: string;
  description?: string;
  children: ReactNode;
  onClose: () => void;
  footer?: ReactNode;
}): React.JSX.Element | null {
  const closeRef = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (!open) return;
    const previous = document.activeElement as HTMLElement | null;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") onClose();
    };
    document.addEventListener("keydown", onKey);
    closeRef.current?.focus();
    return () => {
      document.removeEventListener("keydown", onKey);
      previous?.focus();
    };
  }, [onClose, open]);
  if (!open) return null;
  return (
    <div
      className="modal-backdrop"
      role="presentation"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <section
        className="responsive-modal"
        role="dialog"
        aria-modal="true"
        aria-labelledby="responsive-modal-title"
      >
        <div className="modal-handle" />
        <header className="modal-header">
          <div>
            <h2 id="responsive-modal-title">{title}</h2>
            {description && <p>{description}</p>}
          </div>
          <button ref={closeRef} className="icon-button" aria-label="Close" onClick={onClose}>
            ×
          </button>
        </header>
        <div className="modal-body">{children}</div>
        {footer && <footer className="modal-footer">{footer}</footer>}
      </section>
    </div>
  );
}

export interface EntityOption {
  id: string;
  label: string;
  description?: string;
  status?: "active" | "inactive";
  metadata?: string;
}
export interface EntityPage {
  items: EntityOption[];
  nextCursor?: string | null;
}

export function EntityPicker({
  open,
  title,
  options,
  value,
  onSelect,
  onClose,
  onCreate,
  loadOptions,
}: {
  open: boolean;
  title: string;
  options: EntityOption[];
  value?: string;
  onSelect: (option: EntityOption) => void;
  onClose: () => void;
  onCreate?: () => void;
  loadOptions?: (query: string, cursor?: string) => Promise<EntityPage>;
}): React.JSX.Element | null {
  const [query, setQuery] = useState("");
  const [remote, setRemote] = useState<EntityOption[]>([]);
  const [nextCursor, setNextCursor] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);
  useEffect(() => {
    if (!open || !loadOptions) return;
    let cancelled = false;
    const timer = window.setTimeout(async () => {
      setLoading(true);
      setLoadError(null);
      try {
        const page = await loadOptions(query);
        if (cancelled) return;
        setRemote(page.items);
        setNextCursor(page.nextCursor ?? null);
      } catch {
        if (!cancelled) setLoadError("Could not load matches. Try again.");
      } finally {
        if (!cancelled) setLoading(false);
      }
    }, 220);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [loadOptions, open, query]);
  const source = loadOptions && remote.length > 0 ? remote : options;
  const filtered = source.filter((option) =>
    `${option.label} ${option.description ?? ""} ${option.metadata ?? ""}`
      .toLowerCase()
      .includes(query.toLowerCase()),
  );
  const loadMore = async () => {
    if (!loadOptions || !nextCursor || loading) return;
    setLoading(true);
    setLoadError(null);
    try {
      const page = await loadOptions(query, nextCursor);
      setRemote((current) => [
        ...current,
        ...page.items.filter((item) => !current.some((existing) => existing.id === item.id)),
      ]);
      setNextCursor(page.nextCursor ?? null);
    } catch {
      setLoadError("Could not load more matches.");
    } finally {
      setLoading(false);
    }
  };
  return (
    <ResponsiveModal
      open={open}
      title={title}
      description="Search by name, number, or context."
      onClose={onClose}
      footer={
        onCreate ? (
          <Button variant="quiet" onClick={onCreate}>
            ＋ Create new
          </Button>
        ) : undefined
      }
    >
      <label className="search-field">
        <span aria-hidden>⌕</span>
        <input
          autoFocus
          value={query}
          onChange={(event) => setQuery(event.target.value)}
          placeholder={`Search ${title.toLowerCase()}`}
          aria-label={`Search ${title.toLowerCase()}`}
        />
      </label>
      <div className="picker-list" role="listbox" aria-label={title}>
        {loading && (
          <div className="picker-status" role="status">
            Searching authorized records…
          </div>
        )}
        {loadError && (
          <div className="picker-status error" role="alert">
            {loadError}
          </div>
        )}
        {!loading && filtered.length === 0 ? (
          <div className="empty-state compact">
            <strong>No matches</strong>
            <span>Try a different name or create a new record.</span>
          </div>
        ) : (
          filtered.map((option) => (
            <button
              key={option.id}
              className={`picker-option ${value === option.id ? "selected" : ""}`}
              role="option"
              aria-selected={value === option.id}
              onClick={() => {
                onSelect(option);
                onClose();
              }}
            >
              <span className="picker-avatar">{option.label.slice(0, 1).toUpperCase()}</span>
              <span className="picker-copy">
                <strong>{option.label}</strong>
                <small>
                  {option.description ?? option.metadata ?? ""}
                  {option.status === "inactive" ? " · Inactive" : ""}
                </small>
              </span>
              {value === option.id && <span className="check">✓</span>}
            </button>
          ))
        )}
        {nextCursor && (
          <button className="picker-load-more" onClick={() => void loadMore()} disabled={loading}>
            Load more
          </button>
        )}
      </div>
    </ResponsiveModal>
  );
}

export function Stat({
  label,
  value,
  detail,
  tone = "neutral",
}: {
  label: string;
  value: string;
  detail: string;
  tone?: "neutral" | "positive" | "warning" | "danger";
}): React.JSX.Element {
  return (
    <div className="stat">
      <div className="stat-top">
        <span>{label}</span>
        <Badge tone={tone}>{detail}</Badge>
      </div>
      <strong className="money">{value}</strong>
    </div>
  );
}
