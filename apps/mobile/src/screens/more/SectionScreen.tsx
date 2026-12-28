//! One part of the business, opened from More: its pages, each with a line that
//! says what it is for.

import React from "react";
import { Redirect, useLocalSearchParams, useRouter } from "expo-router";
import { Card } from "@finops/ui-native";

import { PlaceRow } from "../../components/place-row";
import { ScreenShell } from "../../components/shell";
import { useMenuSections } from "./sections";

export function SectionScreen(): React.JSX.Element {
  const router = useRouter();
  const { section: id } = useLocalSearchParams<{ section: string }>();
  const section = useMenuSections().find((entry) => entry.id === id);
  if (!section) return <Redirect href={"/menu" as never} />;
  return (
    <ScreenShell route={`/menu/${section.id}`} title={section.label}>
      <Card style={{ paddingVertical: 8 }}>
        {section.pages.map((page) => (
          <PlaceRow
            key={page.id}
            icon={page.icon}
            area={section.id}
            name={page.name}
            about={page.about}
            onPress={() => router.push(page.route as never)}
          />
        ))}
      </Card>
    </ScreenShell>
  );
}
