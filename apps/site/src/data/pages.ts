/**
 * Every page of the site: its address, its title and description, and whether
 * search engines may index it. The header, the sitemap and the Open Graph
 * images are all built from this list.
 */
export interface PageMeta {
  /** Key used for the Open Graph image file name. */
  slug: string;
  path: string;
  /** Browser title, without the site name. */
  title: string;
  description: string;
  /** Short line drawn on the Open Graph image. */
  ogLine: string;
  /** Label in the header; pages without one are not in the main navigation. */
  nav?: string;
  /** False keeps a page out of the sitemap and marks it noindex. */
  indexable: boolean;
}

export const pages = {
  home: {
    slug: "home",
    path: "/",
    title: "Accounting software for firms that keep many sets of books",
    description:
      "LedgerMind keeps exact books for every company your firm looks after. Its Copilot prepares the entries and a person approves them.",
    ogLine: "Good decisions start with clear books.",
    indexable: true,
  },
  firms: {
    slug: "firms",
    path: "/firms/",
    title: "For accounting firms",
    description:
      "One workspace per client. Your staff and the client’s own people work in the same books, each with their own role.",
    ogLine: "One sign-in. Every client’s books.",
    nav: "Firms",
    indexable: true,
  },
  product: {
    slug: "product",
    path: "/product/",
    title: "Product: Copilot, books, tax and banking",
    description:
      "A Copilot that proposes entries for approval, a full set of books, six tax packs and bank statement import, in one ledger.",
    ogLine: "Copilot, books, tax and banking in one ledger.",
    nav: "Product",
    indexable: true,
  },
  desktop: {
    slug: "desktop",
    path: "/desktop/",
    title: "Desktop app: Local books on your computer",
    description:
      "The free LedgerMind desktop app for macOS, Windows and Linux keeps Local books on your computer. A connected Copilot sends what it needs to the AI service.",
    ogLine: "Local books, kept on your computer.",
    nav: "Desktop",
    indexable: true,
  },
  mobile: {
    slug: "mobile",
    path: "/mobile/",
    title: "Mobile app",
    description:
      "Approve what the Copilot proposes, ask a question and record an invoice, bill or expense from your phone.",
    ogLine: "Approve, ask and record from your phone.",
    nav: "Mobile",
    indexable: true,
  },
  security: {
    slug: "security",
    path: "/security/",
    title: "Security and controls",
    description:
      "Separate books for every workspace, a policy check before every Copilot change to the ledger, and a record of who did what.",
    ogLine: "Controls you can check.",
    nav: "Security",
    indexable: true,
  },
  pricing: {
    slug: "pricing",
    path: "/pricing/",
    title: "Pricing",
    description:
      "Local books on the desktop app are free. Cloud is priced per firm, with AI credit packs for Copilot work. Talk to us for figures.",
    ogLine: "Free Local books. Cloud per firm.",
    nav: "Pricing",
    indexable: true,
  },
  contact: {
    slug: "contact",
    path: "/contact/",
    title: "Contact",
    description: "Talk to the LedgerMind team about your firm.",
    ogLine: "Talk to us.",
    indexable: true,
  },
  privacy: {
    slug: "privacy",
    path: "/privacy/",
    title: "Privacy",
    description: "The LedgerMind privacy notice.",
    ogLine: "Privacy",
    indexable: false,
  },
  terms: {
    slug: "terms",
    path: "/terms/",
    title: "Terms",
    description: "The LedgerMind terms of service.",
    ogLine: "Terms",
    indexable: false,
  },
} as const satisfies Record<string, PageMeta>;

export type PageKey = keyof typeof pages;
export const pageList: PageMeta[] = Object.values(pages);
export const navPages: PageMeta[] = pageList.filter((page) => page.nav !== undefined);
