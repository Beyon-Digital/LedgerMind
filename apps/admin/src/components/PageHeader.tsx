import type { ReactNode } from "react";

import { Button } from "@astryxdesign/core/Button";
import { Heading } from "@astryxdesign/core/Heading";
import { HStack, VStack } from "@astryxdesign/core/Stack";
import { Text } from "@astryxdesign/core/Text";
import { ChevronLeft } from "lucide-react";

import { useBreakpoint } from "@/lib/breakpoint";
import { ROUTE_ICONS } from "@/lib/nav-icons";
import { matchRoute, useLocation } from "@/lib/router";

import { IconChip } from "./Visual";

interface PageHeaderProps {
  title: string;
  description?: string;
  /** One primary action per view; secondary actions may sit beside it. */
  actions?: ReactNode;
  /**
   * Where actions go on phones. `sticky` pins them above the bottom navigation so the
   * primary action is always one tap away; `inline` keeps them under the title (for
   * controls such as a range selector).
   */
  actionsPlacement?: "sticky" | "inline";
  back?: { href: string; label: string };
}

export function PageHeader({
  title,
  description,
  actions,
  actionsPlacement = "sticky",
  back,
}: PageHeaderProps) {
  const phone = useBreakpoint() === "phone";
  const sticky = phone && actions && actionsPlacement === "sticky";
  const { pathname } = useLocation();
  const icon = ROUTE_ICONS[matchRoute(pathname)?.name ?? ""];

  return (
    <VStack gap={2}>
      {back ? (
        <div className="page-back">
          <Button
            label={back.label}
            variant="ghost"
            size={phone ? "lg" : "md"}
            href={back.href}
            icon={<ChevronLeft aria-hidden="true" />}
          />
        </div>
      ) : null}
      <HStack gap={3} hAlign="between" vAlign="center" wrap="wrap">
        <div className="page-title">
          {icon ? <IconChip icon={icon} /> : null}
          <VStack gap={1}>
            <Heading level={1}>{title}</Heading>
            {description ? (
              <Text type="supporting" display="block">
                {description}
              </Text>
            ) : null}
          </VStack>
        </div>
        {actions && !sticky ? (
          <HStack gap={2} wrap="wrap">
            {actions}
          </HStack>
        ) : null}
      </HStack>
      {sticky ? (
        <div className="sticky-actions" role="region" aria-label="Page actions">
          <HStack gap={2} hAlign="end">
            {actions}
          </HStack>
        </div>
      ) : null}
    </VStack>
  );
}
