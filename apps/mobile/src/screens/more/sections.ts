//! More's sections as this person sees them: in the workspace's own words, and
//! without a page that is not set up here.

import type { AreaName } from "@finops/design-tokens";

import {
  INNER_PAGES,
  MENU_SECTIONS,
  sectionLabel,
  type MenuItem,
} from "../../lib/nav";
import { isForbidden, useInboundEmail } from "../../lib/settings";
import { useTaxName } from "../../lib/standard-hooks";

export type MorePage = MenuItem & { name: string };

export interface MoreSection {
  id: AreaName;
  label: string;
  pages: MorePage[];
  /** Pages behind the section's own start page: found by name only. */
  inner: MorePage[];
}

export function useMenuSections(): MoreSection[] {
  const taxName = useTaxName();
  const emailIn = useInboundEmail();
  const noEmailIn =
    emailIn.data?.enabled === false || isForbidden(emailIn.error);
  const named = (page: MenuItem): MorePage => ({
    ...page,
    name: page.id === "tax" ? taxName : (page.name ?? page.label),
  });
  return MENU_SECTIONS.map((section) => ({
    id: section.id,
    label: sectionLabel(section, taxName),
    pages: section.items
      .filter((page) => page.id !== "email-in" || !noEmailIn)
      .map(named),
    inner: (INNER_PAGES[section.id] ?? [])
      .filter((page) => !page.indiaOnly || taxName === "GST")
      .map(named),
  }));
}
