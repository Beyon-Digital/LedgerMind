// Where the agent's browser may go and where it may only look (ADR-0016 §5).
// The server applies the same address rules; this is the device's own check,
// including after redirects.

import { BlockList, isIP } from "node:net";

const privateRanges = new BlockList();
for (const [net, prefix] of [
  ["0.0.0.0", 8],
  ["10.0.0.0", 8],
  ["100.64.0.0", 10],
  ["127.0.0.0", 8],
  ["169.254.0.0", 16],
  ["172.16.0.0", 12],
  ["192.0.0.0", 24],
  ["192.168.0.0", 16],
  ["198.18.0.0", 15],
  ["224.0.0.0", 3],
] as const)
  privateRanges.addSubnet(net, prefix, "ipv4");
for (const [net, prefix] of [
  ["::", 127],
  ["fc00::", 7],
  ["fe80::", 10],
  ["fec0::", 10],
  ["ff00::", 8],
  ["64:ff9b::", 96],
] as const) {
  privateRanges.addSubnet(net, prefix, "ipv6");
}

/** Whether a resolved IP address is on the public internet. */
export function isPublicAddress(address: string): boolean {
  const family = isIP(address);
  if (!family || address.toLowerCase().startsWith("::ffff:")) return false;
  return !privateRanges.check(address, family === 4 ? "ipv4" : "ipv6");
}

export type UrlCheck = { ok: true; host: string } | { ok: false; reason: string };

const LOCAL = "Addresses on this computer or network are not allowed.";

export function checkUrl(raw: string): UrlCheck {
  let url: URL;
  try {
    url = new URL(raw);
  } catch {
    return { ok: false, reason: "That is not a web address." };
  }
  if (url.protocol !== "http:" && url.protocol !== "https:") {
    return { ok: false, reason: "Only http and https addresses can be opened." };
  }
  if (url.username || url.password)
    return { ok: false, reason: "An address with a user name or password is not allowed." };
  const host = url.hostname.replace(/\.$/, "").toLowerCase();
  const literal = host.replace(/^\[|\]$/g, "");
  if (isIP(literal)) {
    return isPublicAddress(literal) ? { ok: true, host } : { ok: false, reason: LOCAL };
  }
  if (!host.includes(".") || /\.(localhost|local|internal|home\.arpa)$/.test(host))
    return { ok: false, reason: LOCAL };
  return { ok: true, host };
}

export function hostMatches(host: string, site: string): boolean {
  const wanted = site.trim().replace(/\.$/, "").toLowerCase();
  return wanted.includes(".") && (host === wanted || host.endsWith(`.${wanted}`));
}

/** Tax-filing portals, banking and payment sites: the agent may look, never
 * click or type. The list cannot be complete; the person can add to it, and
 * every click still asks. */
export const DEFAULT_VIEW_ONLY: readonly string[] = [
  "gst.gov.in",
  "incometax.gov.in",
  "tin-nsdl.com",
  "protean-tinpan.com",
  "epfindia.gov.in",
  "esic.gov.in",
  "mca.gov.in",
  "icegate.gov.in",
  "tax.service.gov.uk",
  "irs.gov",
  "eftps.gov",
  "onlinesbi.sbi",
  "hdfcbank.com",
  "icicibank.com",
  "axisbank.com",
  "kotak.com",
  "yesbank.in",
  "idfcfirstbank.com",
  "paypal.com",
  "razorpay.com",
  "paytm.com",
  "phonepe.com",
  "stripe.com",
  "wise.com",
  "payoneer.com",
];

export function isViewOnly(host: string, extra: readonly string[]): boolean {
  return [...DEFAULT_VIEW_ONLY, ...extra].some((site) => hostMatches(host, site));
}

/** A bare public host name the person can add to a site list. */
export function normaliseSite(input: string): string | null {
  const text = input.trim().toLowerCase();
  if (!text) return null;
  const check = checkUrl(/^[a-z]+:\/\//.test(text) ? text : `https://${text}`);
  return check.ok && !isIP(check.host.replace(/^\[|\]$/g, "")) ? check.host : null;
}
